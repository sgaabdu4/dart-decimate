# Release 0.0.84: build less in the pull request check

Status: Complete

## Outcome + scope

The pull request check builds one test program instead of 84 and builds test code without debug data. The install test builds without optimization. The Security workflow downloads a finished cargo-audit instead of building it. Every test stays. The program, its options and its reports stay the same. Non-goals: the performance test, a stored build between runs.

## Sources + coverage

Sources: N/A — the owner's request for faster checks is the only source.
Deliverables: None

## Repository context

Owners: `tests/suite/` (Rust tests of the command line), `Cargo.toml` (build settings, version), `tests/npm/test-npx-local.js` (install test), `.github/workflows/security.yml` (audit).
Same cause: N/A — no bug. The other build steps were measured; the release build of the performance test must stay optimized.
Single source: `tests/suite/main.rs` lists the test files. The compiler reads only files in that list, so a new file needs a line there; a test names a file without one.

## Decisions + authorization

Blockers: None
Handoff: Approval
Authority: The owner asked on 25 December 2026 for faster checks in every project. A merge publishes 0.0.84, so the merge waits for the owner's yes.

## Acceptance + steps

- [x] The Rust tests count 1,123 before and 1,124 after, one of them new → N/A — `cargo test --all-targets` prints the count.
- [x] A test file that is not in the list stops the check → `tests/suite/main.rs::every_test_file_is_listed`.
- [x] The packed program still installs from source and answers → N/A — `tests/npm/test-npx-local.js` is itself the proof.
- [x] The audit still reads the advisories → N/A — the Security workflow runs it.
- [x] Version 0.0.84 is the same in all version files → `tests/js/release-guards.test.mjs::version sync accepts matching manifests and lockfile`.

## Baseline + execution

Result: Passed
Evidence: On a machine with four cores the build of all tests took 142 s and 18 GB. In the check of 24 December the Rust tests took 121 s, the install test 78 s, and building cargo-audit in the Security workflow about 170 s.
Execution: Single builder, separate reviewer.

## Risks + recovery

All command line tests share one process now, so a test that changes the working folder or the environment of its process could disturb another. None does that today. Recovery: revert the commit and ship the next patch version.

## ux_reference

N/A — command-line tool with no visual surface.

## Verification

Result: Passed
Evidence: `cargo test --all-targets` passes with 1,124 tests, and its build took 64 s on the machine of the baseline. With a test file that is not in the list the new test failed and named it. The Security workflow passed in 10 s.
E2E: Passed — `tests/npm/test-npx-local.js` packs the program, installs it from source and gets the MCP answer and the help text, in 42 s.
Real service: N/A — no changed code calls an outside service.
Retro: No repeated failure.

Delivery target: Merge
Delivery: Pending — PR checks green, owner's yes, merge, Release run publishes 0.0.84.
