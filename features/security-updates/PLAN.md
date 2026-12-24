# Release 0.0.83: close the serde_json advisories and repair the audit

Status: Complete

## Outcome + scope

Release 0.0.83 builds with crates that have no known vulnerability. The finished plans are gone. `audit --base` reports a file that the change leaves unused, works for a package below the repository root and works with a coverage rule. The Linux program needs glibc 2.28 only. The options, the settings and the report format stay the same. Non-goals: the tree-sitter-dart 0.3 grammar port, new rules.

## Sources + coverage

Sources: N/A — the owner's request is the only source.
Deliverables: None

## Repository context

Owners: `Cargo.toml` + `Cargo.lock`, `package.json` + `bun.lock`, `.github/workflows/security.yml` (action pins), `features/` + `PLAN.md` (plans), `src/cli/audit_run.rs` (audit scope and base state), `src/changed_scope.rs` (changed files), `.github/workflows/release.yml` (release archives). The Security workflow on main fails on RUSTSEC-2026-0649 and RUSTSEC-2026-0659.
Same cause: The audit read the base revision file by file with paths from the repository root and kept only findings one import away from the change. `changed_files` had the same root fault, so `--changed-since` gets the same repair.
Single source: The version lives in `Cargo.toml`, `Cargo.lock`, `package.json`, `README.md` and `docs/ci.md`; `scripts/check-version-sync.mjs` compares them.

## Decisions + authorization

Blockers: None
Handoff: Approval
Authority: The owner asked for the Flutter tool repositories to work, to be current and to hold no old files. A merge publishes 0.0.83, so the merge waits for the owner's yes.

## Acceptance + steps

- [x] `cargo audit` reports no vulnerability → N/A — a locked version has no behavior to test; the Security workflow runs the audit.
- [x] The report of the new program equals the report of 0.0.82 on real Dart projects, apart from the version → `tests/cli_release_parity.rs::report_identifies_version_without_changing_the_v1_topology`.
- [x] A change that removes `a -> b` from `main -> a -> b -> c` reports `b` and `c` as introduced → `tests/cli_audit.rs::audit_reports_files_that_the_change_makes_unused`.
- [x] A deleted file reports the file and the package that only it used → `tests/cli_audit.rs::audit_reports_files_that_a_deletion_makes_unused`.
- [x] An unused file that Git ignores is not a finding of the change → `tests/cli_audit.rs::audit_ignores_an_unused_file_that_git_does_not_track`.
- [x] The audit works for a package below the repository root and for a folder in it → `tests/cli_audit.rs::audit_works_for_a_package_below_the_repository_root`.
- [x] The audit works with a coverage rule and the default coverage file → `tests/cli_audit.rs::audit_reads_the_default_coverage_file_for_both_states`.
- [x] An edit elsewhere introduces nothing when the base lacks a package config, a sibling package or a settings file → `tests/cli_audit.rs::audit_blames_a_change_only_for_what_it_causes`.
- [x] An unchanged file shows only the finding that the change causes → `tests/cli_audit.rs::audit_reports_only_the_lost_use_of_an_unchanged_file`.
- [x] A new package, named by one of its folders, does not stop the audit → `tests/cli_audit.rs::audit_accepts_a_new_package_when_only_a_folder_of_it_is_named`.
- [x] A change that adds the first use of a file or package is not blamed, also with rules off → `tests/cli_audit.rs::audit_does_not_blame_a_change_that_adds_a_first_use`.
- [x] The audit reads changed files with any name → `tests/cli_audit.rs::audit_reads_a_changed_file_with_a_name_outside_ascii`.
- [x] A folder can take the name of a file → `tests/cli_audit.rs::audit_follows_a_folder_that_takes_the_name_of_a_file`.
- [x] A symbolic link in the base does not stop the audit → `tests/cli_audit.rs::audit_skips_a_symbolic_link_in_the_base`.
- [x] The Linux archive needs glibc 2.28 at most and holds only the two programs → N/A — the Release workflow checks the built archive before it uploads it.
- [x] Version 0.0.83 is the same in all version files → `tests/js/release-guards.test.mjs::version sync accepts matching manifests and lockfile`.

## Baseline + execution

Result: Passed
Evidence: Before the change, `cargo test` on main 5b932ee passed 1111 tests, and `cargo audit` failed on serde_json 1.0.154. The four new audit tests that need a repair failed before it.
Execution: Single builder, separate reviewer: one commit each for the plans, the packages, the audit and the archives.

## Risks + recovery

A published npm version cannot be reused. Recovery: revert and ship a fix as the next patch version. thiserror stays at 2.0.21 and rustix at 1.1.6, because their newest releases are not two days old yet.

## ux_reference

N/A — command-line tool with no visual surface.

## Verification

Result: Passed
Evidence: The full `python3 .hooks/hard-eng.py check --base origin/main` passes, with all Rust, Bun, packaging and performance tests. The lock holds serde_json 1.0.157, the release that both advisories name as repaired.
E2E: Passed — the built program and the published 0.0.82 ran `check` (two forms), `health`, `config` and `workspaces` on seven public Dart packages: 35 of 35 reports, exit codes included, are the same apart from the version. `audit` on the public shelf repository gives the same findings for three real bases in 1.2 s instead of 5.2 s, and names both files when two exports are removed; 0.0.82 names none.
Real service: N/A — no changed code calls an outside service.
Review: three rounds by a separate reviewer found false alarms from files that the base snapshot lacks. The audit now compares two snapshots that lack the same files; a test holds the four layouts. The last round compared 1,429 random changes with full checks and named three rare faults, repaired with tests.
Retro: The advisories stayed open on main because the grouped crate update also held the breaking tree-sitter-dart 0.3 → port the grammar in its own change.

Delivery target: Merge
Delivery: Pending — PR checks green, owner's yes, merge, Release run publishes 0.0.83.
