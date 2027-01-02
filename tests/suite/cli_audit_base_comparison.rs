use std::fs;

use dart_decimate::cli::run_from;
use serde_json::Value;
use tempfile::TempDir;

use crate::cli_audit::{commit_all, git_fixture, write};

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
