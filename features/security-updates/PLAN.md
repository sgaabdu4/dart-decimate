# Close the serde_json advisories and remove the finished plans

Status: Complete

## Outcome + scope

Release 0.0.83 builds with crates that have no known vulnerability. The finished plans are gone. The command, its options, its settings and its report stay the same. Non-goals: the tree-sitter-dart 0.3 grammar port, new rules, source changes.

## Sources + coverage

Sources: N/A — the owner's request is the only source.
Deliverables: None

## Repository context

Owners: `Cargo.toml` + `Cargo.lock`, `package.json` + `bun.lock`, `.github/workflows/security.yml` (action pins), `features/` + `PLAN.md` (plans). The Security workflow on main fails on RUSTSEC-2026-0649 and RUSTSEC-2026-0659.
Same cause: N/A — published advisories, not a fault in this code.
Single source: The version lives in `Cargo.toml`, `Cargo.lock`, `package.json`, `README.md` and `docs/ci.md`; `scripts/check-version-sync.mjs` compares them.

## Decisions + authorization

Blockers: None
Handoff: Approval
Authority: The owner asked for the Flutter tool repositories to work, to be current and to hold no old files. A merge publishes 0.0.83, so the merge waits for the owner's yes.

## Acceptance + steps

- [x] `cargo audit` reports no vulnerability → N/A — a locked version has no behavior to test; the Security workflow runs the audit.
- [x] The report of the new program equals the report of 0.0.82 on real Dart projects, apart from the version → `tests/cli_release_parity.rs::report_identifies_version_without_changing_the_v1_topology`.
- [x] Version 0.0.83 is the same in all version files → `tests/js/release-guards.test.mjs::version sync accepts matching manifests and lockfile`.

## Baseline + execution

Result: Passed
Evidence: Before the change, `cargo test` on main 5b932ee passed 1111 tests, and `cargo audit` failed on serde_json 1.0.154.
Execution: Single builder, separate reviewer: one commit each for the plans and the packages.

## Risks + recovery

A published npm version cannot be reused. Recovery: revert and ship a fix as the next patch version. thiserror stays at 2.0.21 and rustix at 1.1.6, because their newest releases are not two days old yet.

## ux_reference

N/A — command-line tool with no visual surface.

## Verification

Result: Passed
Evidence: The full `python3 .hooks/hard-eng.py check --base origin/main` passes, with all Rust, Bun, packaging and performance tests. The lock holds serde_json 1.0.157, the release that both advisories name as repaired.
E2E: Passed — the built program and the published 0.0.82 ran `check` (two forms), `health`, `config` and `workspaces` on seven public Dart packages: 35 of 35 reports, exit codes included, are the same apart from the version.
Real service: N/A — no changed code calls an outside service.
Retro: The advisories stayed open on main because the grouped crate update also held the breaking tree-sitter-dart 0.3 → port the grammar in its own change.

Delivery target: Merge
Delivery: Pending — PR checks green, owner's yes, merge, Release run publishes 0.0.83.
