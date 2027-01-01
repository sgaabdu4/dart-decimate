use crate::cli_issue_60_typed_go_router_cycles::{
    MIXED_ROUTING_RULE, finding, run_json, typed_fixture, write,
};
use crate::common;

use dart_decimate::cli::run_from;
use serde_json::Value;
use tempfile::TempDir;

#[test]
fn audit_reports_new_raw_navigation_against_existing_typed_routes()
-> Result<(), Box<dyn std::error::Error>> {
    let fixture = typed_fixture()?;
    git_commit_all(&fixture)?;
    write(
        &fixture,
        "lib/navigation.dart",
        r"import 'package:flutter/widgets.dart';
import 'package:go_router/go_router.dart';
void open(BuildContext context) => context.go('/legacy');
",
    )?;

    let (code, json) = run_audit_json(&fixture)?;

    assert_eq!(code, 1);
    assert_eq!(json["command"], "audit");
    assert_eq!(
        finding(&json, MIXED_ROUTING_RULE)["path"],
        "lib/navigation.dart"
    );
    Ok(())
}

#[test]
fn check_mixed_fingerprint_is_independent_of_checkout_path()
-> Result<(), Box<dyn std::error::Error>> {
    let first = typed_fixture()?;
    let second = typed_fixture()?;
    for fixture in [&first, &second] {
        write(
            fixture,
            "lib/navigation.dart",
            r"import 'package:flutter/widgets.dart';
import 'package:go_router/go_router.dart';
void open(BuildContext context) => context.go('/legacy');
",
        )?;
    }

    let (_, first_json) = run_json(&first, "check")?;
    let (_, second_json) = run_json(&second, "check")?;

    assert_eq!(
        finding(&first_json, MIXED_ROUTING_RULE)["fingerprint"],
        finding(&second_json, MIXED_ROUTING_RULE)["fingerprint"]
    );
    Ok(())
}

fn run_audit_json(fixture: &TempDir) -> Result<(i32, Value), Box<dyn std::error::Error>> {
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
        ],
        &mut output,
    )?;
    Ok((code, serde_json::from_slice(&output)?))
}

fn git_commit_all(fixture: &TempDir) -> Result<(), Box<dyn std::error::Error>> {
    for args in [
        vec!["init", "-q"],
        vec!["config", "user.email", "tests@example.com"],
        vec!["config", "user.name", "Tests"],
        vec!["config", "commit.gpgsign", "false"],
        vec!["add", "."],
        vec!["commit", "-q", "-m", "baseline"],
    ] {
        let status = common::isolated_git_command()
            .args(args)
            .current_dir(fixture.path())
            .status()?;
        assert!(status.success(), "git fixture command failed");
    }
    Ok(())
}
