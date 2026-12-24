use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Write as _;
use std::path::{Component, Path, PathBuf};
use std::process::Stdio;
use std::time::{SystemTime, UNIX_EPOCH};

use clap::{Arg, ArgMatches};

use crate::changed_scope::{
    ChangedScopeError, RefSuggestions, changed_file_scope_from_changed, changed_files,
    deleted_files,
};
use crate::config::apply_rules_to_report;
use crate::finding_identity::finding_identity;
use crate::graph::normalize_against;
use crate::health::default_coverage_file;
use crate::output::{
    AnalysisResults, Finding, FindingKind, JsonReport, ReportCommand, apply_audit_risk,
    build_json_report, filter_report_findings,
};
use crate::scan::{ScannedProject, scan_project_with_options};
use crate::semantic::display_path;
use crate::{BoundaryCallRule, BoundaryRule, DependencyIssue, HealthOptions};

use super::{CliError, CommandRequest, analyze::analyze_project, scope_args::narrow_scope};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum AuditGate {
    NewOnly,
    #[default]
    All,
}

pub(super) fn gate_arg() -> Arg {
    Arg::new("gate")
        .long("gate")
        .value_name("MODE")
        .value_parser(["new-only", "all"])
        .default_value("all")
        .help("Audit gate mode: all visible findings or only findings introduced by changed files")
}

pub(super) fn gate(command: ReportCommand, subcommand: &ArgMatches) -> AuditGate {
    if command != ReportCommand::Audit {
        return AuditGate::All;
    }
    match subcommand.get_one::<String>("gate").map(String::as_str) {
        Some("new-only") => AuditGate::NewOnly,
        _ => AuditGate::All,
    }
}

#[derive(Debug, Default)]
pub(super) struct AuditContext {
    pub(super) changed_files: Vec<PathBuf>,
    pub(super) base_finding_identities: BTreeSet<String>,
    pub(super) lost_uses: BTreeSet<String>,
}

pub(super) fn prepare_context(
    project: &ScannedProject,
    request: &CommandRequest,
    results: &mut AnalysisResults,
) -> Result<AuditContext, CliError> {
    if request.command != ReportCommand::Audit {
        return Ok(AuditContext::default());
    }

    let Some(base) = request.audit_base.as_deref() else {
        unreachable!("clap requires --base for audit");
    };
    let changed = changed_files(&project.root, base)?;
    let snapshot = GitSnapshot::create(&project.root, base)?;
    let base_state = SnapshotState::load(project, request, &snapshot)?;
    results.lost_uses = lost_uses(project, request, results, &base_state, || {
        snapshot.apply_change(&project.root, base, &changed)?;
        SnapshotState::load(project, request, &snapshot)
    })?;
    let requested_scope = results.file_scope.take();
    results.file_scope = Some(changed_file_scope_from_changed(project, &changed));
    if let Some(requested) = requested_scope {
        narrow_scope(results, requested);
    }

    Ok(AuditContext {
        changed_files: changed,
        base_finding_identities: base_state.findings.into_keys().collect(),
        lost_uses: results.lost_uses.keys().cloned().collect(),
    })
}

pub(super) fn apply_risk(root: &Path, context: &AuditContext, report: &mut JsonReport) {
    apply_audit_risk(
        root,
        &context.changed_files,
        &context.base_finding_identities,
        &context.lost_uses,
        report,
    );
}

/// Both snapshots lack the same inputs, so only the change can add a finding to the second one.
fn lost_uses(
    project: &ScannedProject,
    request: &CommandRequest,
    results: &AnalysisResults,
    base_state: &SnapshotState,
    load_changed_state: impl FnOnce() -> Result<SnapshotState, CliError>,
) -> Result<BTreeMap<String, PathBuf>, CliError> {
    if !base_state.has_dead_code_report {
        return Ok(BTreeMap::new());
    }
    let mut lost = visible_findings(project, request, results)?;
    lost.retain(|identity, finding| {
        reports_lost_use(finding.kind)
            && !base_state.findings.contains_key(identity)
            && !base_state.had_no_use(finding)
    });
    if lost.is_empty() {
        return Ok(BTreeMap::new());
    }
    let changed_state = load_changed_state()?;
    Ok(lost
        .into_iter()
        .filter(|(identity, _)| changed_state.findings.contains_key(identity))
        .map(|(identity, finding)| {
            let path = normalize_against(&project.root, Path::new(&finding.path));
            (identity, path)
        })
        .collect())
}

const fn reports_lost_use(kind: FindingKind) -> bool {
    matches!(
        kind,
        FindingKind::DeadFile
            | FindingKind::UnusedExport
            | FindingKind::UnusedType
            | FindingKind::UnusedEnumMember
            | FindingKind::UnusedClassMember
            | FindingKind::UnrenderedWidget
            | FindingKind::UnusedDependency
            | FindingKind::UnusedDevDependency
            | FindingKind::TestOnlyDependency
    )
}

fn visible_findings(
    project: &ScannedProject,
    request: &CommandRequest,
    results: &AnalysisResults,
) -> Result<BTreeMap<String, Finding>, CliError> {
    let mut report = build_json_report(project, results);
    apply_rules_to_report(&mut report, &request.rules)?;
    filter_report_findings(&mut report, &request.issue_filters.kinds);
    Ok(report
        .findings
        .into_iter()
        .map(|finding| (finding_identity(&finding), finding))
        .collect())
}

struct SnapshotState {
    findings: BTreeMap<String, Finding>,
    dead_files: BTreeSet<String>,
    unused_dependencies: BTreeSet<(String, String)>,
    has_dead_code_report: bool,
}

impl SnapshotState {
    fn load(
        project: &ScannedProject,
        request: &CommandRequest,
        snapshot: &GitSnapshot,
    ) -> Result<Self, CliError> {
        let request = request_for_snapshot(project, request, snapshot.root());
        let project = scan_project_with_options(&request.root, &request.scan_options)?;
        let results = analyze_project(&project, &request)?;
        let dead_files = results
            .dead_code
            .iter()
            .flat_map(|report| &report.dead_files);
        let dependencies = results
            .dependency_hygiene
            .iter()
            .flat_map(|report| &report.unused_dependencies)
            .filter(|dependency| dependency.issue == DependencyIssue::UnusedRuntimeDependency);
        Ok(Self {
            findings: visible_findings(&project, &request, &results)?,
            has_dead_code_report: results.dead_code.is_some(),
            dead_files: dead_files
                .map(|file| display_path(&project.root, &file.path))
                .collect(),
            unused_dependencies: dependencies
                .map(|dependency| {
                    (
                        display_path(&project.root, &dependency.pubspec_path),
                        dependency.dependency.clone(),
                    )
                })
                .collect(),
        })
    }

    fn had_no_use(&self, finding: &Finding) -> bool {
        self.dead_files.contains(&finding.path)
            || finding.actions.iter().any(|action| {
                action.target_dependency.as_ref().is_some_and(|name| {
                    self.unused_dependencies
                        .contains(&(finding.path.clone(), name.clone()))
                })
            })
    }
}

fn request_for_snapshot(
    project: &ScannedProject,
    request: &CommandRequest,
    snapshot_root: &Path,
) -> CommandRequest {
    let original_root = project.root.clone();
    let mut snapshot_request = request.clone();
    snapshot_request.root = snapshot_root.to_path_buf();
    snapshot_request.entry_points =
        rebase_project_paths(&original_root, snapshot_root, &request.entry_points);
    snapshot_request.boundaries =
        rebase_boundary_rules(&original_root, snapshot_root, &request.boundaries);
    snapshot_request.boundary_calls =
        rebase_boundary_calls(&original_root, snapshot_root, &request.boundary_calls);
    snapshot_request.policy_packs = absolutize_project_paths(&original_root, &request.policy_packs);
    snapshot_request.health_options =
        rebase_health_options(&original_root, &request.health_options);
    snapshot_request
}

fn rebase_project_paths(
    original_root: &Path,
    snapshot_root: &Path,
    paths: &[PathBuf],
) -> Vec<PathBuf> {
    paths
        .iter()
        .map(|path| rebase_project_path(original_root, snapshot_root, path))
        .collect()
}

fn absolutize_project_paths(original_root: &Path, paths: &[PathBuf]) -> Vec<PathBuf> {
    paths
        .iter()
        .map(|path| {
            if path.is_absolute() {
                path.clone()
            } else {
                original_root.join(path)
            }
        })
        .collect()
}

fn rebase_project_path(original_root: &Path, snapshot_root: &Path, path: &Path) -> PathBuf {
    if path.is_absolute() {
        return path.strip_prefix(original_root).map_or_else(
            |_| path.to_path_buf(),
            |relative| snapshot_root.join(relative),
        );
    }
    path.to_path_buf()
}

fn rebase_boundary_rules(
    original_root: &Path,
    snapshot_root: &Path,
    rules: &[BoundaryRule],
) -> Vec<BoundaryRule> {
    rules
        .iter()
        .map(|rule| BoundaryRule {
            from: rebase_project_path(original_root, snapshot_root, &rule.from),
            disallow: rebase_project_path(original_root, snapshot_root, &rule.disallow),
        })
        .collect()
}

fn rebase_boundary_calls(
    original_root: &Path,
    snapshot_root: &Path,
    rules: &[BoundaryCallRule],
) -> Vec<BoundaryCallRule> {
    rules
        .iter()
        .map(|rule| BoundaryCallRule {
            from: rebase_project_path(original_root, snapshot_root, &rule.from),
            forbidden: rule.forbidden.clone(),
        })
        .collect()
}

fn rebase_health_options(original_root: &Path, options: &HealthOptions) -> HealthOptions {
    let mut options = options.clone();
    let default_coverage_file = default_coverage_file(original_root, &options);
    // The base revision holds no coverage data, so both states read the data of the project.
    options.coverage_path = options
        .coverage_path
        .map(|path| absolutize_project_path(original_root, path))
        .or(default_coverage_file);
    options.runtime_coverage_path = options
        .runtime_coverage_path
        .map(|path| absolutize_project_path(original_root, path));
    options
}

fn absolutize_project_path(original_root: &Path, path: PathBuf) -> PathBuf {
    if path.is_absolute() {
        path
    } else {
        original_root.join(path)
    }
}

struct GitSnapshot {
    root: PathBuf,
}

impl GitSnapshot {
    fn create(project_root: &Path, base: &str) -> Result<Self, CliError> {
        let snapshot = Self {
            root: create_temp_dir()?,
        };
        snapshot.materialize(project_root, base)?;
        Ok(snapshot)
    }

    fn root(&self) -> &Path {
        &self.root
    }

    fn materialize(&self, project_root: &Path, base: &str) -> Result<(), CliError> {
        let blobs = git_tree_blobs(project_root, base)?
            .into_iter()
            .filter(|blob| should_materialize(&blob.path))
            .filter_map(|blob| Some((snapshot_target(&self.root, &blob.path)?, blob.object)))
            .collect::<Vec<_>>();
        let objects = blobs
            .iter()
            .map(|(_, object)| object.as_str())
            .collect::<Vec<_>>();
        let contents = git_blob_contents(project_root, base, &objects)?;
        for ((target, _), content) in blobs.iter().zip(contents) {
            write_file(target, &content)?;
        }
        Ok(())
    }
}

impl GitSnapshot {
    /// Moves the snapshot from the base revision to the working tree.
    fn apply_change(
        &self,
        project_root: &Path,
        base: &str,
        changed: &[PathBuf],
    ) -> Result<(), CliError> {
        let deleted = deleted_files(project_root, base)?;
        for path in deleted.iter().chain(changed) {
            let Some(relative) = path.strip_prefix(project_root).ok().and_then(Path::to_str) else {
                continue;
            };
            let Some(target) = snapshot_target(&self.root, relative) else {
                continue;
            };
            if fs::symlink_metadata(path).is_ok_and(|metadata| metadata.is_file()) {
                if target.is_dir() {
                    fs::remove_dir_all(&target)?;
                }
                if should_materialize(relative) {
                    write_file(&target, &fs::read(path)?)?;
                }
            } else if target.is_file() {
                fs::remove_file(target)?;
            }
        }
        Ok(())
    }
}

fn write_file(target: &Path, content: &[u8]) -> Result<(), std::io::Error> {
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(target, content)
}

impl Drop for GitSnapshot {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn snapshot_target(root: &Path, path: &str) -> Option<PathBuf> {
    let relative = Path::new(path);
    if relative.is_absolute()
        || relative
            .components()
            .any(|component| !matches!(component, Component::Normal(_)))
    {
        return None;
    }
    Some(root.join(relative))
}

struct GitBlob {
    object: String,
    path: String,
}

fn git_tree_blobs(project_root: &Path, base: &str) -> Result<Vec<GitBlob>, CliError> {
    let output = git_output(project_root, base, ["ls-tree", "-r", "-z", base, "--"])?;
    Ok(output
        .split(|byte| *byte == b'\0')
        .filter_map(|entry| std::str::from_utf8(entry).ok())
        .filter_map(parse_tree_entry)
        .collect())
}

/// Reads one `<mode> <type> <object>\t<path>` entry of a regular file.
fn parse_tree_entry(entry: &str) -> Option<GitBlob> {
    let (details, path) = entry.split_once('\t')?;
    let mut details = details.split(' ');
    let regular = details.next()?.starts_with("100");
    regular.then_some(GitBlob {
        object: details.nth(1)?.to_owned(),
        path: path.to_owned(),
    })
}

/// Reads all objects with one Git process. The result has the order of `objects`.
fn git_blob_contents(
    project_root: &Path,
    base: &str,
    objects: &[&str],
) -> Result<Vec<Vec<u8>>, CliError> {
    let mut child = crate::git_command::for_repository(project_root)
        .args(["cat-file", "--batch"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|source| ChangedScopeError::Git { source })?;
    let mut request = objects.join("\n");
    request.push('\n');
    let stdin = child.stdin.take();
    // Git writes while it still reads, so one thread must not do both.
    let (written, output) = std::thread::scope(|scope| {
        let writer = scope
            .spawn(move || stdin.map_or(Ok(()), |mut stdin| stdin.write_all(request.as_bytes())));
        let output = child.wait_with_output();
        (writer.join(), output)
    });
    let output = output.map_err(|source| ChangedScopeError::Git { source })?;
    let contents = parse_batch(&output.stdout, objects.len());
    match contents {
        Some(contents) if output.status.success() && matches!(written, Ok(Ok(()))) => Ok(contents),
        _ => Err(git_failure(base, &output.stderr)),
    }
}

/// Splits `<object> <type> <size>\n<content>\n` records.
fn parse_batch(mut output: &[u8], count: usize) -> Option<Vec<Vec<u8>>> {
    let mut contents = Vec::with_capacity(count);
    for _ in 0..count {
        let end = output.iter().position(|byte| *byte == b'\n')?;
        let header = std::str::from_utf8(&output[..end]).ok()?;
        let size = header.rsplit(' ').next()?.parse::<usize>().ok()?;
        let body = &output[end + 1..];
        contents.push(body.get(..size)?.to_vec());
        output = body.get(size + 1..)?;
    }
    Some(contents)
}

fn git_output<'a, I>(project_root: &Path, base: &str, args: I) -> Result<Vec<u8>, CliError>
where
    I: IntoIterator<Item = &'a str>,
{
    let output = crate::git_command::for_repository(project_root)
        .args(args)
        .output()
        .map_err(|source| ChangedScopeError::Git { source })?;
    if output.status.success() {
        return Ok(output.stdout);
    }
    Err(git_failure(base, &output.stderr))
}

fn git_failure(base: &str, stderr: &[u8]) -> CliError {
    ChangedScopeError::GitDiff {
        base: base.to_owned(),
        stderr: String::from_utf8_lossy(stderr).trim().to_owned(),
        suggestions: RefSuggestions::default(),
    }
    .into()
}

fn should_materialize(path: &str) -> bool {
    let path = Path::new(path);
    path.extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("dart"))
        || path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| {
                matches!(
                    name,
                    "pubspec.yaml" | "pubspec_overrides.yaml" | "pubspec.lock"
                )
            })
        || path.ends_with(Path::new(".dart_tool/package_config.json"))
}

fn create_temp_dir() -> Result<PathBuf, std::io::Error> {
    let base = std::env::temp_dir();
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_nanos());
    for attempt in 0..100u8 {
        let path = base.join(format!(
            "dart-decimate-audit-base-{}-{nanos}-{attempt}",
            std::process::id()
        ));
        match fs::create_dir(&path) {
            Ok(()) => return Ok(path),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        "could not create unique Dart Decimate audit temp directory",
    ))
}
