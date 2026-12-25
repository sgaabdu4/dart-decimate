use crate::common;

use std::fs;

use dart_decimate::cli::run_from;
use serde_json::Value;
use tempfile::TempDir;

#[test]
fn audit_ignores_unchanged_existing_findings() -> Result<(), Box<dyn std::error::Error>> {
    let fixture = git_fixture()?;
    write(&fixture, "pubspec.yaml", "name: app\n")?;
    write(
        &fixture,
        "lib/main.dart",
        "import 'live.dart';\nvoid main() { Live(); }\n",
    )?;
    write(&fixture, "lib/live.dart", "class Live {}\n")?;
    write(&fixture, "lib/dead.dart", "class Dead {}\n")?;
    commit_all(&fixture)?;
    write(
        &fixture,
        "lib/live.dart",
        "class Live {\n  void touched() {}\n}\n",
    )?;
    let mut output = Vec::new();

    let code = run_from(
        [
            "dart-decimate",
            "audit",
            fixture.path().to_str().unwrap_or("."),
            "--format",
            "json",
            "--base",
            "HEAD",
            "--entry",
            "lib/main.dart",
        ],
        &mut output,
    )?;

    let json = serde_json::from_slice::<Value>(&output)?;
    assert_eq!(code, 0);
    assert_eq!(json["command"], "audit");
    assert_eq!(json["verdict"], "pass");
    assert_eq!(json["summary"]["risk_score"], 0);
    assert_eq!(json["summary"]["risk_level"], "pass");
    assert_eq!(json["summary"]["attribution"]["introduced"]["findings"], 0);
    assert_eq!(
        json["summary"]["attribution"]["pre_existing"]["findings"],
        0
    );
    assert_eq!(json["summary"]["dead_files"], 0);
    assert_eq!(json["summary"]["findings"], 0);
    assert!(json["findings"].as_array().is_some_and(Vec::is_empty));
    assert!(json["next_steps"].as_array().is_some_and(Vec::is_empty));

    Ok(())
}

#[test]
fn audit_reports_findings_on_changed_files() -> Result<(), Box<dyn std::error::Error>> {
    let fixture = git_fixture()?;
    write(&fixture, "pubspec.yaml", "name: app\n")?;
    write(&fixture, "lib/main.dart", "void main() {}\n")?;
    commit_all(&fixture)?;
    write(&fixture, "lib/new_dead.dart", "class NewDead {}\n")?;
    let mut output = Vec::new();

    let code = run_from(
        [
            "dart-decimate",
            "audit",
            fixture.path().to_str().unwrap_or("."),
            "--format",
            "json",
            "--base",
            "HEAD",
            "--entry",
            "lib/main.dart",
        ],
        &mut output,
    )?;

    let json = serde_json::from_slice::<Value>(&output)?;
    assert_eq!(code, 1);
    assert_eq!(json["command"], "audit");
    assert_eq!(json["verdict"], "fail");
    assert_eq!(json["summary"]["risk_score"], 40);
    assert_eq!(json["summary"]["risk_level"], "fail");
    assert_eq!(json["summary"]["attribution"]["introduced"]["findings"], 1);
    assert_eq!(
        json["summary"]["attribution"]["introduced"]["error_findings"],
        1
    );
    assert_eq!(
        json["summary"]["attribution"]["pre_existing"]["findings"],
        0
    );
    assert_eq!(json["summary"]["dead_files"], 1);
    assert_eq!(json["summary"]["findings"], 1);
    assert_eq!(json["findings"][0]["rule_id"], "dart-decimate/dead-file");
    assert_eq!(json["findings"][0]["path"], "lib/new_dead.dart");

    let mut new_only_output = Vec::new();
    let new_only_code = run_from(
        [
            "dart-decimate",
            "audit",
            fixture.path().to_str().unwrap_or("."),
            "--format",
            "json",
            "--base",
            "HEAD",
            "--gate",
            "new-only",
            "--entry",
            "lib/main.dart",
        ],
        &mut new_only_output,
    )?;
    let new_only_json = serde_json::from_slice::<Value>(&new_only_output)?;
    assert_eq!(new_only_code, 1);
    assert_eq!(new_only_json["summary"]["risk_level"], "fail");

    Ok(())
}

#[test]
fn audit_attributes_existing_changed_file_findings_as_pre_existing()
-> Result<(), Box<dyn std::error::Error>> {
    let fixture = git_fixture()?;
    write(&fixture, "pubspec.yaml", "name: app\n")?;
    write(&fixture, "lib/main.dart", "void main() {}\n")?;
    write(&fixture, "lib/dead.dart", "class Dead {}\n")?;
    commit_all(&fixture)?;
    write(&fixture, "lib/dead.dart", "// touched\nclass Dead {}\n")?;
    let mut output = Vec::new();

    let code = run_from(
        [
            "dart-decimate",
            "audit",
            fixture.path().to_str().unwrap_or("."),
            "--format",
            "json",
            "--base",
            "HEAD",
            "--entry",
            "lib/main.dart",
        ],
        &mut output,
    )?;

    let json = serde_json::from_slice::<Value>(&output)?;
    assert_eq!(code, 1);
    assert_eq!(json["verdict"], "fail");
    assert_eq!(json["summary"]["risk_score"], 12);
    assert_eq!(json["summary"]["risk_level"], "warn");
    assert_eq!(json["summary"]["attribution"]["introduced"]["findings"], 0);
    assert_eq!(
        json["summary"]["attribution"]["pre_existing"]["findings"],
        1
    );
    assert_eq!(
        json["summary"]["attribution"]["pre_existing"]["error_findings"],
        1
    );
    assert_eq!(
        json["summary"]["attribution"]["pre_existing"]["safe_to_delete"],
        1
    );
    assert_eq!(json["findings"][0]["path"], "lib/dead.dart");

    let mut new_only_output = Vec::new();
    let new_only_code = run_from(
        [
            "dart-decimate",
            "audit",
            fixture.path().to_str().unwrap_or("."),
            "--format",
            "json",
            "--base",
            "HEAD",
            "--gate",
            "new-only",
            "--entry",
            "lib/main.dart",
        ],
        &mut new_only_output,
    )?;
    let new_only_json = serde_json::from_slice::<Value>(&new_only_output)?;
    assert_eq!(new_only_code, 0);
    assert_eq!(new_only_json["summary"]["risk_level"], "warn");
    assert_eq!(
        new_only_json["summary"]["attribution"]["introduced"]["findings"],
        0
    );

    Ok(())
}

#[test]
fn audit_dead_code_baseline_suppresses_known_changed_findings()
-> Result<(), Box<dyn std::error::Error>> {
    let fixture = git_fixture()?;
    write(&fixture, "pubspec.yaml", "name: app\n")?;
    write(&fixture, "lib/main.dart", "void main() {}\n")?;
    commit_all(&fixture)?;
    write(&fixture, "lib/new_dead.dart", "class NewDead {}\n")?;
    let baseline = fixture.path().join("dead-code-baseline.json");
    let baseline_arg = baseline.display().to_string();
    let mut baseline_output = Vec::new();

    let baseline_code = run_from(
        [
            "dart-decimate",
            "dead-code",
            fixture.path().to_str().unwrap_or("."),
            "--format",
            "json",
            "--entry",
            "lib/main.dart",
            "--save-baseline",
            baseline_arg.as_str(),
        ],
        &mut baseline_output,
    )?;
    let mut output = Vec::new();
    let code = run_from(
        [
            "dart-decimate",
            "audit",
            fixture.path().to_str().unwrap_or("."),
            "--format",
            "json",
            "--base",
            "HEAD",
            "--entry",
            "lib/main.dart",
            "--dead-code-baseline",
            baseline_arg.as_str(),
        ],
        &mut output,
    )?;

    let json = serde_json::from_slice::<Value>(&output)?;
    assert_eq!(baseline_code, 1);
    assert_eq!(code, 0);
    assert_eq!(json["command"], "audit");
    assert_eq!(json["verdict"], "pass");
    assert_eq!(json["summary"]["findings"], 0);
    assert!(json["findings"].as_array().is_some_and(Vec::is_empty));

    Ok(())
}

#[test]
fn audit_keeps_related_findings_when_changed_file_participates()
-> Result<(), Box<dyn std::error::Error>> {
    let fixture = git_fixture()?;
    write(&fixture, "pubspec.yaml", "name: app\n")?;
    write(
        &fixture,
        "lib/main.dart",
        "import 'a.dart';\nvoid main() {}\n",
    )?;
    write(&fixture, "lib/a.dart", "import 'b.dart';\nclass A {}\n")?;
    write(&fixture, "lib/b.dart", "import 'a.dart';\nclass B {}\n")?;
    commit_all(&fixture)?;
    write(
        &fixture,
        "lib/a.dart",
        "import 'b.dart';\nclass A {\n  void touched() {}\n}\n",
    )?;
    let mut output = Vec::new();

    let code = run_from(
        [
            "dart-decimate",
            "audit",
            fixture.path().to_str().unwrap_or("."),
            "--format",
            "json",
            "--base",
            "HEAD",
            "--entry",
            "lib/main.dart",
        ],
        &mut output,
    )?;

    let json = serde_json::from_slice::<Value>(&output)?;
    assert_eq!(code, 1);
    assert_eq!(json["summary"]["cycles"], 1);
    assert_eq!(json["summary"]["risk_score"], 10);
    assert_eq!(json["summary"]["risk_level"], "warn");
    assert_eq!(json["summary"]["attribution"]["introduced"]["findings"], 0);
    assert_eq!(
        json["summary"]["attribution"]["pre_existing"]["findings"],
        1
    );
    assert_eq!(
        json["findings"][0]["rule_id"],
        "dart-decimate/circular-dependency"
    );
    assert_eq!(json["findings"][0]["files"][0], "lib/a.dart");
    assert_eq!(json["findings"][0]["files"][1], "lib/b.dart");

    Ok(())
}

#[test]
fn audit_expands_scope_to_one_hop_related_files() -> Result<(), Box<dyn std::error::Error>> {
    let fixture = git_fixture()?;
    write(&fixture, "pubspec.yaml", "name: app\n")?;
    write(
        &fixture,
        "lib/main.dart",
        "import 'a.dart';\nvoid main() {}\n",
    )?;
    write(&fixture, "lib/a.dart", "import 'b.dart';\nclass A {}\n")?;
    write(
        &fixture,
        "lib/b.dart",
        "int related(int value) {\n  if (value > 0) return 1;\n  return 0;\n}\n",
    )?;
    commit_all(&fixture)?;
    write(
        &fixture,
        "lib/a.dart",
        "import 'b.dart';\nclass A {\n  void touched() {}\n}\n",
    )?;
    let mut output = Vec::new();

    let code = run_from(
        [
            "dart-decimate",
            "audit",
            fixture.path().to_str().unwrap_or("."),
            "--format",
            "json",
            "--base",
            "HEAD",
            "--max-cyclomatic",
            "1",
            "--max-cognitive",
            "99",
        ],
        &mut output,
    )?;

    let json = serde_json::from_slice::<Value>(&output)?;
    assert_eq!(code, 1);
    assert_eq!(json["summary"]["complex_functions"], 1);
    assert_eq!(json["summary"]["risk_score"], 10);
    assert_eq!(json["summary"]["risk_level"], "warn");
    assert_eq!(json["summary"]["attribution"]["introduced"]["findings"], 0);
    assert_eq!(
        json["summary"]["attribution"]["pre_existing"]["findings"],
        1
    );
    assert_eq!(
        json["summary"]["attribution"]["pre_existing"]["error_findings"],
        1
    );
    assert_eq!(
        json["findings"][0]["rule_id"],
        "dart-decimate/high-cyclomatic-complexity"
    );
    assert_eq!(json["findings"][0]["path"], "lib/b.dart");

    let mut new_only_output = Vec::new();
    let new_only_code = run_from(
        [
            "dart-decimate",
            "audit",
            fixture.path().to_str().unwrap_or("."),
            "--format",
            "json",
            "--base",
            "HEAD",
            "--gate",
            "new-only",
            "--max-cyclomatic",
            "1",
            "--max-cognitive",
            "99",
        ],
        &mut new_only_output,
    )?;
    let new_only_json = serde_json::from_slice::<Value>(&new_only_output)?;
    assert_eq!(new_only_code, 0);
    assert_eq!(new_only_json["verdict"], "fail");
    assert_eq!(new_only_json["summary"]["risk_level"], "warn");
    assert_eq!(
        new_only_json["summary"]["attribution"]["pre_existing"]["findings"],
        1
    );

    assert_new_only_strict_ignores_pre_existing(&fixture)?;

    Ok(())
}

fn assert_new_only_strict_ignores_pre_existing(
    fixture: &TempDir,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut output = Vec::new();
    let code = run_from(
        [
            "dart-decimate",
            "audit",
            fixture.path().to_str().unwrap_or("."),
            "--format",
            "json",
            "--base",
            "HEAD",
            "--gate",
            "new-only",
            "--strict",
            "--threshold",
            "100",
            "--max-cyclomatic",
            "1",
            "--max-cognitive",
            "99",
        ],
        &mut output,
    )?;
    let json = serde_json::from_slice::<Value>(&output)?;
    assert_eq!(code, 0);
    assert_eq!(json["summary"]["attribution"]["introduced"]["findings"], 0);
    assert_eq!(
        json["summary"]["attribution"]["pre_existing"]["findings"],
        1
    );
    Ok(())
}

#[test]
fn audit_expands_scope_through_augment_edges() -> Result<(), Box<dyn std::error::Error>> {
    let fixture = git_fixture()?;
    write(&fixture, "pubspec.yaml", "name: app\n")?;
    write(&fixture, "lib/main.dart", "void main() {}\n")?;
    write(
        &fixture,
        "lib/base.dart",
        "int related(int value) {\n  if (value > 0) return 1;\n  return 0;\n}\n",
    )?;
    commit_all(&fixture)?;
    write(
        &fixture,
        "lib/base_augment.dart",
        "library augment 'base.dart';\n",
    )?;
    let mut output = Vec::new();

    let code = run_from(
        [
            "dart-decimate",
            "audit",
            fixture.path().to_str().unwrap_or("."),
            "--format",
            "json",
            "--base",
            "HEAD",
            "--max-cyclomatic",
            "1",
            "--max-cognitive",
            "99",
        ],
        &mut output,
    )?;

    let json = serde_json::from_slice::<Value>(&output)?;
    assert_eq!(code, 1);
    assert_eq!(json["summary"]["complex_functions"], 1);
    assert_eq!(json["findings"][0]["path"], "lib/base.dart");

    Ok(())
}

#[test]
fn audit_errors_for_invalid_base() -> Result<(), Box<dyn std::error::Error>> {
    let fixture = git_fixture()?;
    write(&fixture, "pubspec.yaml", "name: app\n")?;
    write(&fixture, "lib/main.dart", "void main() {}\n")?;
    commit_all(&fixture)?;
    let mut output = Vec::new();

    let error = match run_from(
        [
            "dart-decimate",
            "audit",
            fixture.path().to_str().unwrap_or("."),
            "--format",
            "json",
            "--base",
            "missing-ref",
        ],
        &mut output,
    ) {
        Ok(code) => panic!("invalid git base should fail, got exit code {code}"),
        Err(error) => error,
    };

    assert!(error.to_string().contains("bad revision"));
    assert!(error.to_string().contains("missing-ref"));

    Ok(())
}

#[test]
fn audit_new_only_still_fails_the_default_duplication_gate()
-> Result<(), Box<dyn std::error::Error>> {
    let fixture = git_fixture()?;
    write(&fixture, "pubspec.yaml", "name: app\n")?;
    let duplicate = "void shared() {\n  final values = [1, 2, 3];\n  final active = values.where((value) => value > 1);\n  print(active.length);\n}\n";
    write(&fixture, "lib/a.dart", duplicate)?;
    write(&fixture, "lib/b.dart", duplicate)?;
    commit_all(&fixture)?;
    write(&fixture, "lib/a.dart", &format!("// changed\n{duplicate}"))?;
    let mut output = Vec::new();

    let code = run_from(
        [
            "dart-decimate",
            "audit",
            fixture.path().to_str().unwrap_or("."),
            "--format",
            "json",
            "--base",
            "HEAD",
            "--gate",
            "new-only",
            "--min-lines",
            "5",
            "--min-tokens",
            "10",
        ],
        &mut output,
    )?;

    let json = serde_json::from_slice::<Value>(&output)?;
    assert_eq!(code, 1);
    assert_eq!(json["verdict"], "fail");
    assert_eq!(json["summary"]["code_duplications"], 1);
    assert_eq!(json["summary"]["duplication_threshold_exceeded"], true);

    Ok(())
}

#[test]
fn audit_brief_rejects_strict_instead_of_ignoring_it() -> Result<(), Box<dyn std::error::Error>> {
    let error = run_from(
        [
            "dart-decimate",
            "audit",
            ".",
            "--base",
            "HEAD",
            "--brief",
            "--strict",
        ],
        &mut Vec::new(),
    )
    .err()
    .ok_or("expected --brief and --strict conflict")?;

    assert!(error.to_string().contains("cannot be used with"));
    Ok(())
}

/// Commits `main -> a -> b -> c`, where only `b` uses the package `http`.
fn chain_fixture() -> Result<TempDir, Box<dyn std::error::Error>> {
    let fixture = git_fixture()?;
    write(
        &fixture,
        "pubspec.yaml",
        "name: app\ndependencies:\n  http: ^1.0.0\n",
    )?;
    write(
        &fixture,
        "lib/main.dart",
        "import 'a.dart';\nvoid main() { a(); }\n",
    )?;
    write(
        &fixture,
        "lib/a.dart",
        "import 'b.dart';\nvoid a() { b(); }\n",
    )?;
    write(
        &fixture,
        "lib/b.dart",
        "import 'package:http/http.dart';\nimport 'c.dart';\nvoid b() { c(); get(); }\n",
    )?;
    write(&fixture, "lib/c.dart", "void c() {}\n")?;
    write(&fixture, "lib/old_dead.dart", "class OldDead {}\n")?;
    commit_all(&fixture)?;
    Ok(fixture)
}

fn run_audit(root: &str, extra: &[&str]) -> Result<(i32, Value), Box<dyn std::error::Error>> {
    let mut args = vec![
        "dart-decimate",
        "audit",
        root,
        "--format",
        "json",
        "--base",
        "HEAD",
        "--entry",
        "lib/main.dart",
    ];
    args.extend(extra);
    let mut output = Vec::new();
    let code = run_from(args, &mut output)?;
    Ok((code, serde_json::from_slice(&output)?))
}

fn finding_keys(json: &Value) -> Vec<String> {
    let mut keys = json["findings"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|finding| {
            format!(
                "{} {}",
                finding["rule_id"].as_str().unwrap_or_default(),
                finding["path"].as_str().unwrap_or_default()
            )
        })
        .collect::<Vec<_>>();
    keys.sort();
    keys
}

#[test]
fn audit_reports_files_that_the_change_makes_unused() -> Result<(), Box<dyn std::error::Error>> {
    let fixture = chain_fixture()?;
    write(&fixture, "lib/a.dart", "void a() {}\n")?;
    let root = fixture.path().to_str().unwrap_or(".");

    for gate in ["all", "new-only"] {
        let (code, json) = run_audit(root, &["--gate", gate])?;
        assert_eq!(
            finding_keys(&json),
            [
                "dart-decimate/dead-file lib/b.dart",
                "dart-decimate/dead-file lib/c.dart"
            ],
            "gate {gate}"
        );
        assert_eq!(code, 1, "gate {gate}");
        assert_eq!(json["verdict"], "fail");
        let attribution = &json["summary"]["attribution"];
        assert_eq!(attribution["introduced"]["findings"], 2);
        assert_eq!(attribution["pre_existing"]["findings"], 0);
    }
    Ok(())
}

#[test]
fn audit_reports_files_that_a_deletion_makes_unused() -> Result<(), Box<dyn std::error::Error>> {
    let fixture = chain_fixture()?;
    write(&fixture, "lib/a.dart", "void a() {}\n")?;
    fs::remove_file(fixture.path().join("lib/b.dart"))?;

    let (code, json) = run_audit(fixture.path().to_str().unwrap_or("."), &[])?;

    assert_eq!(code, 1);
    assert_eq!(
        finding_keys(&json),
        [
            "dart-decimate/dead-file lib/c.dart",
            "dart-decimate/unused-dependency pubspec.yaml"
        ]
    );
    Ok(())
}

#[test]
fn audit_ignores_an_unused_file_that_git_does_not_track() -> Result<(), Box<dyn std::error::Error>>
{
    let fixture = chain_fixture()?;
    write(&fixture, ".gitignore", "lib/local.dart\n")?;
    commit_all(&fixture)?;
    write(&fixture, "lib/local.dart", "class Local {}\n")?;
    write(
        &fixture,
        "lib/a.dart",
        "import 'b.dart';\nvoid a() { b(); b(); }\n",
    )?;

    let (code, json) = run_audit(fixture.path().to_str().unwrap_or("."), &[])?;

    assert_eq!(finding_keys(&json), Vec::<String>::new());
    assert_eq!(code, 0);
    Ok(())
}

#[test]
fn audit_reads_the_default_coverage_file_for_both_states() -> Result<(), Box<dyn std::error::Error>>
{
    let fixture = chain_fixture()?;
    write(&fixture, ".gitignore", "coverage/\n")?;
    commit_all(&fixture)?;
    write(
        &fixture,
        "coverage/lcov.info",
        "SF:lib/a.dart\nDA:2,0\nend_of_record\n",
    )?;
    write(
        &fixture,
        "lib/a.dart",
        "import 'b.dart';\nvoid a() { b(); b(); }\n",
    )?;

    let (code, json) = run_audit(
        fixture.path().to_str().unwrap_or("."),
        &["--gate", "new-only", "--coverage-gaps"],
    )?;

    assert_eq!(code, 0);
    assert_eq!(json["summary"]["attribution"]["introduced"]["findings"], 0);
    assert!(finding_keys(&json).contains(&"dart-decimate/coverage-gap lib/a.dart".to_owned()));
    Ok(())
}

type Layout = (
    &'static str,
    &'static str,
    Vec<(&'static str, &'static str)>,
);

/// Layouts whose findings depend on files that a snapshot of the base cannot hold.
fn partial_base_layouts() -> Vec<Layout> {
    vec![
        (
            "a member of a class with a supertype outside the package",
            "app",
            vec![
                (
                    "shared/pubspec.yaml",
                    "name: shared\nenvironment:\n  sdk: ^3.0.0\n",
                ),
                ("shared/lib/shared.dart", "class Base {}\n"),
                (
                    "app/pubspec.yaml",
                    "name: app\npublish_to: none\nenvironment:\n  sdk: ^3.0.0\ndependencies:\n  shared:\n    path: ../shared\n",
                ),
                (
                    "app/lib/main.dart",
                    "import 'mid.dart';\nimport 'other.dart';\nvoid main() { mid(); other(); }\n",
                ),
                (
                    "app/lib/mid.dart",
                    "import 'service.dart';\nvoid mid() { Service().used(); }\n",
                ),
                (
                    "app/lib/service.dart",
                    "import 'package:shared/shared.dart';\nclass Service extends Base {\n  void used() {}\n  void spare() {}\n}\n",
                ),
            ],
        ),
        (
            "a package that only a settings file uses",
            "app",
            vec![
                (
                    "app/pubspec.yaml",
                    "name: app\npublish_to: none\ndependencies:\n  flutter_lints: ^4.0.0\n",
                ),
                (
                    "app/analysis_options.yaml",
                    "include: package:flutter_lints/flutter.yaml\n",
                ),
                (
                    "app/lib/main.dart",
                    "import 'other.dart';\nvoid main() { other(); }\n",
                ),
            ],
        ),
        (
            "a file that only a sibling package uses",
            "app",
            vec![
                (
                    "helper/pubspec.yaml",
                    "name: helper\ndependencies:\n  app:\n    path: ../app\n",
                ),
                (
                    "helper/lib/helper.dart",
                    "import 'package:app/src/deep.dart';\nvoid helper() { used(); }\n",
                ),
                (
                    "app/pubspec.yaml",
                    "name: app\ndev_dependencies:\n  helper:\n    path: ../helper\n",
                ),
                ("app/lib/app.dart", "export 'other.dart';\n"),
                ("app/lib/src/deep.dart", "void used() {}\nvoid spare() {}\n"),
            ],
        ),
        (
            "a package that the ignored package config does not list",
            ".",
            vec![
                (".gitignore", ".dart_tool/\n"),
                ("pubspec.yaml", "name: root\n"),
                (
                    ".dart_tool/package_config.json",
                    r#"{"configVersion":2,"packages":[{"name":"root","rootUri":"../","packageUri":"lib/"}]}"#,
                ),
                ("ui/pubspec.yaml", "name: ui\n"),
                ("ui/lib/ui.dart", "void ui() {}\n"),
                ("ui/lib/src/deep.dart", "void deep() {}\n"),
                (
                    "app/pubspec.yaml",
                    "name: app\ndependencies:\n  ui: ^1.0.0\n",
                ),
                (
                    "app/lib/main.dart",
                    "import 'package:ui/src/deep.dart';\nimport 'other.dart';\nvoid main() { deep(); other(); }\n",
                ),
            ],
        ),
    ]
}

#[test]
fn audit_blames_a_change_only_for_what_it_causes() -> Result<(), Box<dyn std::error::Error>> {
    for (name, package, files) in partial_base_layouts() {
        let fixture = git_fixture()?;
        for (path, source) in files {
            write(&fixture, path, source)?;
        }
        write(&fixture, "app/lib/other.dart", "void other() {}\n")?;
        commit_all(&fixture)?;
        write(
            &fixture,
            "app/lib/other.dart",
            "void other() { print(1); }\n",
        )?;
        let root = fixture.path().join(package);
        let root = root.to_str().unwrap_or(".");

        let mut output = Vec::new();
        let check = run_from(["dart-decimate", "check", root], &mut output)?;
        assert_eq!(check, 1, "{name}: the project has an old finding");

        let mut output = Vec::new();
        let code = run_from(
            [
                "dart-decimate",
                "audit",
                root,
                "--base",
                "HEAD",
                "--gate",
                "new-only",
                "--format",
                "json",
            ],
            &mut output,
        )?;
        let json = serde_json::from_slice::<Value>(&output)?;
        let introduced = &json["summary"]["attribution"]["introduced"]["findings"];
        assert_eq!(introduced, 0, "{name}: {:?}", finding_keys(&json));
        assert_eq!(code, 0, "{name}");
    }
    Ok(())
}

#[test]
fn audit_reports_only_the_lost_use_of_an_unchanged_file() -> Result<(), Box<dyn std::error::Error>>
{
    let fixture = git_fixture()?;
    write(&fixture, "pubspec.yaml", "name: app\npublish_to: none\n")?;
    write(
        &fixture,
        "lib/main.dart",
        "import 'a.dart';\nimport 'keep.dart';\nvoid main() { a(); keep(); }\n",
    )?;
    write(
        &fixture,
        "lib/a.dart",
        "import 'src/service.dart';\nvoid a() { lost(); }\n",
    )?;
    write(
        &fixture,
        "lib/keep.dart",
        "import 'src/service.dart';\nvoid keep() { used(); }\n",
    )?;
    write(
        &fixture,
        "lib/src/service.dart",
        "void used() {}\nvoid lost() {}\nvoid oldSpare() {}\n",
    )?;
    commit_all(&fixture)?;
    write(&fixture, "lib/a.dart", "void a() {}\n")?;

    let (code, json) = run_audit(fixture.path().to_str().unwrap_or("."), &[])?;

    assert_eq!(code, 1);
    let messages = json["findings"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|finding| finding["message"].as_str())
        .collect::<Vec<_>>();
    assert_eq!(messages.len(), 1, "{messages:?}");
    assert!(messages[0].contains("lost"), "{messages:?}");
    assert_eq!(json["summary"]["attribution"]["introduced"]["findings"], 1);

    let (code, json) = run_audit(
        fixture.path().to_str().unwrap_or("."),
        &["--file", "lib/a.dart"],
    )?;
    assert_eq!(finding_keys(&json), Vec::<String>::new());
    assert_eq!(code, 0);
    Ok(())
}

#[test]
fn audit_accepts_a_new_package_when_only_a_folder_of_it_is_named()
-> Result<(), Box<dyn std::error::Error>> {
    let fixture = git_fixture()?;
    write(&fixture, "README.md", "Hello\n")?;
    commit_all(&fixture)?;
    write(&fixture, "app/pubspec.yaml", "name: app\n")?;
    write(&fixture, "app/lib/main.dart", "void main() {}\n")?;
    let folder = fixture.path().join("app/lib");

    let (code, json) = run_audit(folder.to_str().unwrap_or("."), &[])?;

    assert_eq!(finding_keys(&json), Vec::<String>::new());
    assert_eq!(code, 0);
    Ok(())
}

#[test]
fn audit_does_not_blame_a_change_that_adds_a_first_use() -> Result<(), Box<dyn std::error::Error>> {
    let fixture = git_fixture()?;
    write(
        &fixture,
        ".dart-decimaterc.json",
        r#"{"rules":{"dead-file":"off","unused-dependency":"off"}}"#,
    )?;
    write(
        &fixture,
        "pubspec.yaml",
        "name: app\npublish_to: none\ndependencies:\n  http: ^1.0.0\n",
    )?;
    write(
        &fixture,
        "lib/main.dart",
        "import 'a.dart';\nvoid main() { a(); }\n",
    )?;
    write(&fixture, "lib/a.dart", "void a() {}\n")?;
    write(
        &fixture,
        "lib/src/c.dart",
        "enum E { used, spare }\nvoid z() {}\n",
    )?;
    commit_all(&fixture)?;
    write(
        &fixture,
        "lib/a.dart",
        "import 'src/c.dart';\nvoid a() { print(E.used); }\n",
    )?;
    write(
        &fixture,
        "test/a_test.dart",
        "import 'package:http/http.dart';\nvoid main() { get(); }\n",
    )?;

    let (code, json) = run_audit(
        fixture.path().to_str().unwrap_or("."),
        &["--gate", "new-only"],
    )?;

    assert_eq!(
        json["summary"]["attribution"]["introduced"]["findings"],
        0,
        "{:?}",
        finding_keys(&json)
    );
    assert!(json["summary"]["attribution"]["pre_existing"]["findings"] != 0);
    assert_eq!(code, 0);
    Ok(())
}

#[test]
fn audit_reads_a_changed_file_with_a_name_outside_ascii() -> Result<(), Box<dyn std::error::Error>>
{
    let fixture = git_fixture()?;
    write(&fixture, "pubspec.yaml", "name: app\n")?;
    write(
        &fixture,
        "lib/main.dart",
        "import 'é.dart';\nvoid main() { e(); }\n",
    )?;
    write(
        &fixture,
        "lib/é.dart",
        "import 'b.dart';\nvoid e() { b(); }\n",
    )?;
    write(&fixture, "lib/b.dart", "void b() {}\n")?;
    commit_all(&fixture)?;
    write(&fixture, "lib/é.dart", "void e() {}\n")?;

    let (code, json) = run_audit(fixture.path().to_str().unwrap_or("."), &[])?;

    assert_eq!(finding_keys(&json), ["dart-decimate/dead-file lib/b.dart"]);
    assert_eq!(code, 1);
    Ok(())
}

#[test]
fn audit_follows_a_folder_that_takes_the_name_of_a_file() -> Result<(), Box<dyn std::error::Error>>
{
    let fixture = chain_fixture()?;
    write(
        &fixture,
        "lib/a.dart",
        "import 'c.dart/d.dart';\nvoid a() { d(); }\n",
    )?;
    fs::remove_file(fixture.path().join("lib/c.dart"))?;
    write(&fixture, "lib/c.dart/d.dart", "void d() {}\n")?;

    let (code, json) = run_audit(fixture.path().to_str().unwrap_or("."), &[])?;

    assert!(finding_keys(&json).contains(&"dart-decimate/dead-file lib/b.dart".to_owned()));
    assert_eq!(code, 1);
    Ok(())
}

#[cfg(unix)]
#[test]
fn audit_skips_a_symbolic_link_in_the_base() -> Result<(), Box<dyn std::error::Error>> {
    let fixture = chain_fixture()?;
    std::os::unix::fs::symlink("c.dart", fixture.path().join("lib/link.dart"))?;
    commit_all(&fixture)?;
    write(
        &fixture,
        "lib/a.dart",
        "import 'b.dart';\nvoid a() { b(); b(); }\n",
    )?;

    let (code, _) = run_audit(
        fixture.path().to_str().unwrap_or("."),
        &["--gate", "new-only"],
    )?;

    assert_eq!(code, 0);
    Ok(())
}

#[test]
fn audit_works_for_a_package_below_the_repository_root() -> Result<(), Box<dyn std::error::Error>> {
    let fixture = git_fixture()?;
    write(&fixture, "packages/app/pubspec.yaml", "name: app\n")?;
    write(
        &fixture,
        "packages/app/lib/main.dart",
        "import 'a.dart';\nvoid main() { a(); }\n",
    )?;
    write(&fixture, "packages/app/lib/a.dart", "void a() {}\n")?;
    commit_all(&fixture)?;
    write(&fixture, "packages/app/lib/main.dart", "void main() {}\n")?;
    let root = fixture.path().join("packages/app");

    let (code, json) = run_audit(root.to_str().unwrap_or("."), &[])?;

    assert_eq!(code, 1);
    assert_eq!(finding_keys(&json), ["dart-decimate/dead-file lib/a.dart"]);
    Ok(())
}

fn git_fixture() -> Result<TempDir, Box<dyn std::error::Error>> {
    let fixture = tempfile::tempdir()?;
    git(&fixture, ["init", "-q"])?;
    git(
        &fixture,
        ["config", "user.email", "dart-decimate@example.com"],
    )?;
    git(&fixture, ["config", "user.name", "Dart Decimate Tests"])?;
    Ok(fixture)
}

fn commit_all(fixture: &TempDir) -> Result<(), Box<dyn std::error::Error>> {
    git(fixture, ["add", "."])?;
    git(fixture, ["commit", "-m", "initial", "-q"])
}

fn git<const N: usize>(
    fixture: &TempDir,
    args: [&str; N],
) -> Result<(), Box<dyn std::error::Error>> {
    let output = common::isolated_git_command()
        .args(args)
        .current_dir(fixture.path())
        .output()?;
    if output.status.success() {
        return Ok(());
    }
    Err(format!(
        "git failed: {}",
        String::from_utf8_lossy(&output.stderr).trim()
    )
    .into())
}

fn write(fixture: &TempDir, path: &str, source: &str) -> Result<(), std::io::Error> {
    let path = fixture.path().join(path);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, source)
}
