use std::path::Path;

use crate::config::{filter_ignored_dependencies, filter_ignored_dependency_overrides};
use crate::generated::is_generated_dart_path;
use crate::output::{AnalysisResults, ReportCommand};
use crate::scan::ScannedProject;
use crate::{
    SymbolAnalysisOptions, analyze_dependency_hygiene, analyze_health, analyze_security,
    analyze_widgets, check_architecture_boundaries, detect_boundary_call_violations,
    detect_boundary_coverage, detect_cycles, detect_duplicates, detect_feature_flags,
    detect_policy_violations, detect_re_export_cycles, detect_route_collisions, find_dead_code,
    load_policy_pack, missing_suppression_reasons_enabled,
};

use super::entry_points::{entry_points_for_check, entry_points_for_dead_code};
use super::{CliError, CommandRequest};

fn has_package(project: &ScannedProject, request: &CommandRequest) -> Result<bool, CliError> {
    if project
        .root
        .ancestors()
        .any(|folder| folder.join("pubspec.yaml").is_file())
    {
        return Ok(true);
    }
    Ok(
        !crate::local_pub_packages(&project.root, &request.scan_options.ignore_patterns)?
            .is_empty(),
    )
}

fn scanned_files_under(project: &ScannedProject, scope: &Path) -> Vec<std::path::PathBuf> {
    project
        .files
        .iter()
        .map(|file| crate::graph::normalize_against(&project.root, &file.path))
        .filter(|path| path.starts_with(scope))
        .collect()
}

pub(super) fn analyze_project(
    project: &ScannedProject,
    request: &CommandRequest,
) -> Result<AnalysisResults, CliError> {
    if request.command == ReportCommand::Check && !has_package(project, request)? {
        return Err(CliError::NoPackage {
            path: project.root.clone(),
        });
    }
    let dead_code = analyze_project_dead_code(project, request)?;
    let policy_violations = analyze_project_policy(project, request)?;
    let (
        (
            (symbols, (cycles, re_export_cycles)),
            (boundary_violations, boundary_coverage, boundary_call_violations),
        ),
        ((dependency_hygiene, duplicates, health), (feature_flags, security, routes, widgets)),
    ) = rayon::join(
        || {
            rayon::join(
                || {
                    rayon::join(
                        || analyze_project_symbols(project, request, dead_code.as_ref()),
                        || {
                            rayon::join(
                                || analyze_project_cycles(project, request.command),
                                || analyze_project_re_export_cycles(project, request.command),
                            )
                        },
                    )
                },
                || {
                    let boundaries = analyze_project_boundaries(project, request);
                    let coverage = analyze_project_boundary_coverage(project, request);
                    let calls = analyze_project_boundary_calls(project, request);
                    (boundaries, coverage, calls)
                },
            )
        },
        || {
            rayon::join(
                || {
                    let (dependency_hygiene, (duplicates, health)) = rayon::join(
                        || analyze_project_dependencies(project, request),
                        || {
                            rayon::join(
                                || analyze_project_duplicates(project, request),
                                || analyze_project_health(project, request),
                            )
                        },
                    );
                    (dependency_hygiene, duplicates, health)
                },
                || {
                    let ((feature_flags, security), (routes, widgets)) = rayon::join(
                        || {
                            rayon::join(
                                || analyze_project_flags(project, request),
                                || analyze_project_security(project, request, dead_code.as_ref()),
                            )
                        },
                        || {
                            rayon::join(
                                || analyze_project_routes(project, request.command),
                                || {
                                    analyze_project_widgets(
                                        project,
                                        request.command,
                                        dead_code.as_ref(),
                                    )
                                },
                            )
                        },
                    );
                    (feature_flags, security, routes, widgets)
                },
            )
        },
    );

    Ok(AnalysisResults {
        command: request.command,
        symbols,
        cycles,
        re_export_cycles,
        boundary_violations,
        boundary_coverage,
        boundary_call_violations: boundary_call_violations?,
        policy_violations,
        dependency_hygiene: dependency_hygiene?,
        duplicates: duplicates?,
        health: health?,
        feature_flags: feature_flags?,
        security: security?,
        routes,
        widgets: widgets?,
        file_scope: project
            .scope
            .as_ref()
            .map(|scope| scanned_files_under(project, scope)),
        require_suppression_reasons: missing_suppression_reasons_enabled(&request.rules),
        dead_code,
    })
}

fn analyze_project_dead_code(
    project: &ScannedProject,
    request: &CommandRequest,
) -> Result<Option<crate::DeadCodeReport>, CliError> {
    match request.command {
        ReportCommand::Check | ReportCommand::Audit => {
            let entries =
                entry_points_for_check(project, &request.entry_points, request.entry_point_mode());
            Ok((!entries.is_empty()).then(|| find_project_dead_code(project, entries, request)))
        }
        ReportCommand::DeadCode => {
            let entries = entry_points_for_dead_code(
                project,
                &request.entry_points,
                request.entry_point_mode(),
            )?;
            Ok(Some(find_project_dead_code(project, entries, request)))
        }
        ReportCommand::Cycles
        | ReportCommand::Dupes
        | ReportCommand::Health
        | ReportCommand::Flags
        | ReportCommand::Security => Ok(None),
        ReportCommand::TraceFile
        | ReportCommand::TraceSymbol
        | ReportCommand::TraceDependency
        | ReportCommand::TraceClone
        | ReportCommand::Inspect => unreachable!("trace commands do not use AnalysisResults"),
    }
}

fn analyze_project_symbols(
    project: &ScannedProject,
    request: &CommandRequest,
    dead_code: Option<&crate::DeadCodeReport>,
) -> Option<crate::SymbolReport> {
    match request.command {
        ReportCommand::Check | ReportCommand::Audit | ReportCommand::DeadCode => {
            Some(crate::analyze_symbols_with_options(
                project,
                dead_code,
                SymbolAnalysisOptions {
                    include_entry_exports: request.symbol_options.include_entry_exports,
                    private_type_leaks: request.symbol_options.private_type_leaks,
                },
            ))
        }
        ReportCommand::Cycles
        | ReportCommand::Dupes
        | ReportCommand::Health
        | ReportCommand::Flags
        | ReportCommand::Security => None,
        ReportCommand::TraceFile
        | ReportCommand::TraceSymbol
        | ReportCommand::TraceDependency
        | ReportCommand::TraceClone
        | ReportCommand::Inspect => unreachable!("trace commands do not use AnalysisResults"),
    }
}

fn analyze_project_cycles(
    project: &ScannedProject,
    command: ReportCommand,
) -> Vec<crate::DependencyCycle> {
    match command {
        ReportCommand::Check | ReportCommand::Audit | ReportCommand::Cycles => {
            detect_project_cycles(project)
        }
        ReportCommand::DeadCode
        | ReportCommand::Dupes
        | ReportCommand::Health
        | ReportCommand::Flags
        | ReportCommand::Security => Vec::new(),
        ReportCommand::TraceFile
        | ReportCommand::TraceSymbol
        | ReportCommand::TraceDependency
        | ReportCommand::TraceClone
        | ReportCommand::Inspect => unreachable!("trace commands do not use AnalysisResults"),
    }
}

fn analyze_project_re_export_cycles(
    project: &ScannedProject,
    command: ReportCommand,
) -> Vec<crate::ReExportCycle> {
    match command {
        ReportCommand::Check | ReportCommand::Audit | ReportCommand::Cycles => {
            detect_project_re_export_cycles(project)
        }
        ReportCommand::DeadCode
        | ReportCommand::Dupes
        | ReportCommand::Health
        | ReportCommand::Flags
        | ReportCommand::Security => Vec::new(),
        ReportCommand::TraceFile
        | ReportCommand::TraceSymbol
        | ReportCommand::TraceDependency
        | ReportCommand::TraceClone
        | ReportCommand::Inspect => unreachable!("trace commands do not use AnalysisResults"),
    }
}

fn analyze_project_boundaries(
    project: &ScannedProject,
    request: &CommandRequest,
) -> Vec<crate::BoundaryViolation> {
    match request.command {
        ReportCommand::Check | ReportCommand::Audit => {
            check_architecture_boundaries(&project.graph, &request.boundaries)
        }
        ReportCommand::DeadCode
        | ReportCommand::Cycles
        | ReportCommand::Dupes
        | ReportCommand::Health
        | ReportCommand::Flags
        | ReportCommand::Security => Vec::new(),
        ReportCommand::TraceFile
        | ReportCommand::TraceSymbol
        | ReportCommand::TraceDependency
        | ReportCommand::TraceClone
        | ReportCommand::Inspect => unreachable!("trace commands do not use AnalysisResults"),
    }
}

fn analyze_project_boundary_coverage(
    project: &ScannedProject,
    request: &CommandRequest,
) -> Vec<crate::BoundaryCoverageGap> {
    match request.command {
        ReportCommand::Check | ReportCommand::Audit if request.boundary_coverage => {
            detect_boundary_coverage(
                project,
                &request.boundaries,
                &request.boundary_allow_unmatched,
            )
        }
        ReportCommand::Check
        | ReportCommand::Audit
        | ReportCommand::DeadCode
        | ReportCommand::Cycles
        | ReportCommand::Dupes
        | ReportCommand::Health
        | ReportCommand::Flags
        | ReportCommand::Security => Vec::new(),
        ReportCommand::TraceFile
        | ReportCommand::TraceSymbol
        | ReportCommand::TraceDependency
        | ReportCommand::TraceClone
        | ReportCommand::Inspect => unreachable!("trace commands do not use AnalysisResults"),
    }
}

fn analyze_project_boundary_calls(
    project: &ScannedProject,
    request: &CommandRequest,
) -> Result<Vec<crate::BoundaryCallViolation>, CliError> {
    match request.command {
        ReportCommand::Check | ReportCommand::Audit => Ok(detect_boundary_call_violations(
            project,
            &request.boundary_calls,
        )?),
        ReportCommand::DeadCode
        | ReportCommand::Cycles
        | ReportCommand::Dupes
        | ReportCommand::Health
        | ReportCommand::Flags
        | ReportCommand::Security => Ok(Vec::new()),
        ReportCommand::TraceFile
        | ReportCommand::TraceSymbol
        | ReportCommand::TraceDependency
        | ReportCommand::TraceClone
        | ReportCommand::Inspect => unreachable!("trace commands do not use AnalysisResults"),
    }
}

fn analyze_project_policy(
    project: &ScannedProject,
    request: &CommandRequest,
) -> Result<Vec<crate::PolicyViolation>, CliError> {
    match request.command {
        ReportCommand::Check | ReportCommand::Audit => {
            let packs = request
                .policy_packs
                .iter()
                .map(|path| load_policy_pack(&project.root, path))
                .collect::<Result<Vec<_>, _>>()?;
            Ok(detect_policy_violations(project, &packs)?)
        }
        ReportCommand::DeadCode
        | ReportCommand::Cycles
        | ReportCommand::Dupes
        | ReportCommand::Health
        | ReportCommand::Flags
        | ReportCommand::Security => Ok(Vec::new()),
        ReportCommand::TraceFile
        | ReportCommand::TraceSymbol
        | ReportCommand::TraceDependency
        | ReportCommand::TraceClone
        | ReportCommand::Inspect => unreachable!("trace commands do not use AnalysisResults"),
    }
}

fn analyze_project_dependencies(
    project: &ScannedProject,
    request: &CommandRequest,
) -> Result<Option<crate::DependencyHygieneReport>, CliError> {
    match request.command {
        ReportCommand::Check | ReportCommand::Audit | ReportCommand::DeadCode => {
            let mut report = analyze_dependency_hygiene(project)?;
            filter_ignored_dependencies(&mut report, &request.ignore_dependencies);
            filter_ignored_dependency_overrides(&mut report, &request.ignore_dependency_overrides);
            Ok(Some(report))
        }
        ReportCommand::Cycles
        | ReportCommand::Dupes
        | ReportCommand::Health
        | ReportCommand::Flags
        | ReportCommand::Security => Ok(None),
        ReportCommand::TraceFile
        | ReportCommand::TraceSymbol
        | ReportCommand::TraceDependency
        | ReportCommand::TraceClone
        | ReportCommand::Inspect => unreachable!("trace commands do not use AnalysisResults"),
    }
}

fn analyze_project_duplicates(
    project: &ScannedProject,
    request: &CommandRequest,
) -> Result<Option<crate::DuplicateCodeReport>, CliError> {
    match request.command {
        ReportCommand::Check | ReportCommand::Audit | ReportCommand::Dupes => {
            // Apply the detail limit only after suppression and threshold accounting saw all groups.
            let mut options = request.duplicate_options.clone();
            options.top = None;
            let mut report = detect_duplicates(project, &options)?;
            report.options.top = request.duplicate_options.top;
            Ok(Some(report))
        }
        ReportCommand::DeadCode
        | ReportCommand::Cycles
        | ReportCommand::Health
        | ReportCommand::Flags
        | ReportCommand::Security => Ok(None),
        ReportCommand::TraceFile
        | ReportCommand::TraceSymbol
        | ReportCommand::TraceDependency
        | ReportCommand::TraceClone
        | ReportCommand::Inspect => unreachable!("trace commands do not use AnalysisResults"),
    }
}

fn analyze_project_health(
    project: &ScannedProject,
    request: &CommandRequest,
) -> Result<Option<crate::HealthReport>, CliError> {
    match request.command {
        ReportCommand::Check | ReportCommand::Audit | ReportCommand::Health => {
            Ok(Some(analyze_health(project, &request.health_options)?))
        }
        ReportCommand::DeadCode
        | ReportCommand::Cycles
        | ReportCommand::Dupes
        | ReportCommand::Flags
        | ReportCommand::Security => Ok(None),
        ReportCommand::TraceFile
        | ReportCommand::TraceSymbol
        | ReportCommand::TraceDependency
        | ReportCommand::TraceClone
        | ReportCommand::Inspect => unreachable!("trace commands do not use AnalysisResults"),
    }
}

fn analyze_project_flags(
    project: &ScannedProject,
    request: &CommandRequest,
) -> Result<Option<crate::FeatureFlagReport>, CliError> {
    match request.command {
        ReportCommand::Check | ReportCommand::Audit | ReportCommand::Flags => Ok(Some(
            detect_feature_flags(project, &request.feature_flag_options)?,
        )),
        ReportCommand::DeadCode
        | ReportCommand::Cycles
        | ReportCommand::Dupes
        | ReportCommand::Health
        | ReportCommand::Security => Ok(None),
        ReportCommand::TraceFile
        | ReportCommand::TraceSymbol
        | ReportCommand::TraceDependency
        | ReportCommand::TraceClone
        | ReportCommand::Inspect => unreachable!("trace commands do not use AnalysisResults"),
    }
}

fn analyze_project_security(
    project: &ScannedProject,
    request: &CommandRequest,
    dead_code: Option<&crate::DeadCodeReport>,
) -> Result<Option<crate::SecurityReport>, CliError> {
    match request.command {
        ReportCommand::Check | ReportCommand::Audit => Ok(Some(analyze_security(
            project,
            &request.security_options,
            dead_code,
        )?)),
        ReportCommand::Security => {
            let entries =
                entry_points_for_check(project, &request.entry_points, request.entry_point_mode());
            let reachability =
                (!entries.is_empty()).then(|| find_project_dead_code(project, entries, request));
            Ok(Some(analyze_security(
                project,
                &request.security_options,
                reachability.as_ref(),
            )?))
        }
        ReportCommand::DeadCode
        | ReportCommand::Cycles
        | ReportCommand::Dupes
        | ReportCommand::Health
        | ReportCommand::Flags => Ok(None),
        ReportCommand::TraceFile
        | ReportCommand::TraceSymbol
        | ReportCommand::TraceDependency
        | ReportCommand::TraceClone
        | ReportCommand::Inspect => unreachable!("trace commands do not use AnalysisResults"),
    }
}

fn analyze_project_routes(
    project: &ScannedProject,
    command: ReportCommand,
) -> Option<crate::RouteCollisionReport> {
    match command {
        ReportCommand::Check | ReportCommand::Audit => Some(detect_route_collisions(project)),
        ReportCommand::DeadCode
        | ReportCommand::Cycles
        | ReportCommand::Dupes
        | ReportCommand::Health
        | ReportCommand::Flags
        | ReportCommand::Security => None,
        ReportCommand::TraceFile
        | ReportCommand::TraceSymbol
        | ReportCommand::TraceDependency
        | ReportCommand::TraceClone
        | ReportCommand::Inspect => unreachable!("trace commands do not use AnalysisResults"),
    }
}

fn analyze_project_widgets(
    project: &ScannedProject,
    command: ReportCommand,
    dead_code: Option<&crate::DeadCodeReport>,
) -> Result<Option<crate::WidgetReport>, CliError> {
    match command {
        ReportCommand::Check | ReportCommand::Audit => {
            Ok(Some(analyze_widgets(project, dead_code)?))
        }
        ReportCommand::DeadCode
        | ReportCommand::Cycles
        | ReportCommand::Dupes
        | ReportCommand::Health
        | ReportCommand::Flags
        | ReportCommand::Security => Ok(None),
        ReportCommand::TraceFile
        | ReportCommand::TraceSymbol
        | ReportCommand::TraceDependency
        | ReportCommand::TraceClone
        | ReportCommand::Inspect => unreachable!("trace commands do not use AnalysisResults"),
    }
}

fn find_project_dead_code<I, P>(
    project: &ScannedProject,
    entry_points: I,
    request: &CommandRequest,
) -> crate::DeadCodeReport
where
    I: IntoIterator<Item = P>,
    P: AsRef<Path>,
{
    let mut report = find_dead_code(&project.graph, entry_points);
    report.dead_files.retain(|dead_file| {
        is_project_path(project, &dead_file.path) && !is_generated_dart_path(&dead_file.path)
    });
    report
        .reachable_files
        .retain(|path| is_project_path(project, path));
    if request.production {
        for dead_file in &mut report.dead_files {
            dead_file.safe_to_delete = false;
        }
    }
    report
}

fn detect_project_cycles(project: &ScannedProject) -> Vec<crate::DependencyCycle> {
    detect_cycles(&project.graph)
        .into_iter()
        .filter(|cycle| {
            cycle
                .files
                .iter()
                .any(|path| is_project_path(project, path))
                && !cycle.files.iter().all(|path| is_generated_dart_path(path))
        })
        .collect()
}

fn detect_project_re_export_cycles(project: &ScannedProject) -> Vec<crate::ReExportCycle> {
    detect_re_export_cycles(&project.graph)
        .into_iter()
        .filter(|cycle| {
            cycle
                .files
                .iter()
                .any(|path| is_project_path(project, path))
                && !cycle.files.iter().all(|path| is_generated_dart_path(path))
        })
        .collect()
}

fn is_project_path(project: &ScannedProject, path: &Path) -> bool {
    path.starts_with(&project.root)
}

#[cfg(test)]
mod tests {
    use super::analyze_project;
    use crate::cli::{command, request_from_matches, run_from};
    use crate::scan_project;

    fn assert_expected_report(
        parsed: &serde_json::Value,
    ) -> Result<(), Box<dyn std::error::Error>> {
        assert_eq!(parsed["schema_version"], "dart-decimate.report.v1");
        assert_eq!(parsed["kind"], "combined");
        assert_eq!(parsed["command"], "check");
        assert_eq!(parsed["verdict"], "fail");
        assert_eq!(parsed["summary"]["files"], 3);
        assert_eq!(parsed["summary"]["dead_files"], 1);
        assert_eq!(parsed["summary"]["unused_exports"], 1);
        assert_eq!(parsed["summary"]["cycles"], 0);
        assert_eq!(parsed["summary"]["code_duplications"], 0);
        assert_eq!(parsed["summary"]["findings"], 2);
        assert_eq!(parsed["clone_groups"], serde_json::json!([]));
        assert_eq!(parsed["semantic"]["completeness"], "partial");
        assert_eq!(parsed["semantic"]["candidate_count"], 1);
        assert_eq!(parsed["semantic"]["processed_candidates"], 1);

        let findings = parsed["findings"]
            .as_array()
            .ok_or("missing findings array")?;
        assert_eq!(findings.len(), 2);
        assert_eq!(findings[0]["rule_id"], "dart-decimate/dead-file");
        assert_eq!(findings[0]["kind"], "dead-file");
        assert_eq!(findings[0]["severity"], "error");
        assert_eq!(findings[0]["path"], "lib/src/dead.dart");
        assert_eq!(findings[0]["safe_to_delete"], true);
        assert_eq!(findings[0]["actions"].as_array().map(Vec::len), Some(1));
        assert_eq!(findings[1]["rule_id"], "dart-decimate/unused-export");
        assert_eq!(findings[1]["kind"], "unused-export");
        assert_eq!(findings[1]["severity"], "error");
        assert_eq!(findings[1]["path"], "lib/src/used.dart");
        assert_eq!(findings[1]["line"], 2);
        assert!(
            findings[1]["message"]
                .as_str()
                .is_some_and(|message| message.contains("unusedFn"))
        );
        assert_eq!(findings[1]["actions"].as_array().map(Vec::len), Some(2));
        Ok(())
    }

    #[test]
    fn analyze_project_keeps_deterministic_order_and_fails_fast_on_missing_policy()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = std::env::temp_dir().join(format!(
            "dart-decimate-analyze-parallel-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("lib/src"))?;
        std::fs::write(dir.join("pubspec.yaml"), "name: sample\n")?;
        std::fs::write(
            dir.join("lib/main.dart"),
            "import 'src/used.dart';\nvoid main() { usedFn(); }\n",
        )?;
        std::fs::write(
            dir.join("lib/src/used.dart"),
            "void usedFn() {}\nvoid unusedFn() {}\n",
        )?;
        std::fs::write(dir.join("lib/src/dead.dart"), "void orphan() {}\n")?;

        let root = dir.to_string_lossy().into_owned();
        let entry = dir.join("lib/main.dart").to_string_lossy().into_owned();
        let mut first = Vec::new();
        let mut second = Vec::new();
        let code_first = run_from(
            [
                "dart-decimate",
                "check",
                "--format",
                "json",
                "--entry",
                &entry,
                &root,
            ],
            &mut first,
        )?;
        let code_second = run_from(
            [
                "dart-decimate",
                "check",
                "--format",
                "json",
                "--entry",
                &entry,
                &root,
            ],
            &mut second,
        )?;
        assert_eq!(code_first, 1);
        assert_eq!(code_first, code_second);
        assert_eq!(first, second);
        let parsed: serde_json::Value = serde_json::from_slice(&first)?;
        assert_expected_report(&parsed)?;

        let project = scan_project(&dir)?;
        std::fs::remove_file(dir.join("lib/main.dart"))?;
        let missing_policy = dir
            .join("missing-policy.json")
            .to_string_lossy()
            .into_owned();
        let matches = command().try_get_matches_from([
            "dart-decimate",
            "check",
            "--boundary-call",
            "lib:forbidden",
            "--policy-pack",
            &missing_policy,
            &root,
        ])?;
        let request = request_from_matches(&matches)?;
        let Err(err) = analyze_project(&project, &request) else {
            return Err("missing policy pack should fail before parallel passes".into());
        };
        assert!(err.to_string().contains("missing-policy.json"));
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }
}
