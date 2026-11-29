# Precompute reachable symbol counts, index declaration lookups, and parallelize analysis passes

Status: Complete

## Outcome + scope

Speed up `dart-decimate check` without changing any finding or JSON output byte: replace per-symbol O(R log F) reference scans with one O(1)-lookup `ReachableCounts` pass, replace O(D) declaration scans in semantic evidence with indexed `DeclarationLookup` hash maps, and run independent project analysis passes concurrently with `rayon::join`. Release version `0.0.82`. Non-goals: changing any diagnostic rule, output ordering, or reachability semantics.

## Sources + coverage

Sources: N/A — owner request in this session to optimize `dart-decimate` to O(1) lookups and parallel passes with zero regressions; no other source.

## Repository context

Owners: `src/symbols/index.rs` (`SymbolIndex`, `ReachableCounts`), `src/symbols.rs` (`analyze_symbols_with_options`, member and declaration reference checks), `src/symbols/semantic_evidence.rs` (`DeclarationLookup`, `top_level_identity`, `type_couplings`), `src/cli/analyze.rs` (`analyze_project`), `Cargo.toml`, `Cargo.lock`, `package.json`.
Same cause: (1) `SymbolIndex::reference_count`, `qualified_reference_count`, `library_reference_count`, and `declarations_on_line` re-scanned reference lists and declarations inside per-symbol loops with `BTreeSet<PathBuf>` lookups, making dead-code analysis quadratic on large workspaces. (2) `semantic_evidence.rs` scanned all `index.declarations` linearly per signature and export candidate. (3) `analyze_project` ran 14 independent analysis passes sequentially on a single thread.
Single source: `src/symbols/index.rs` owns `SymbolIndex` and `ReachableCounts`, `src/symbols/semantic_evidence.rs` owns `DeclarationLookup`, and `src/cli/analyze.rs` owns `analyze_project`. Searched `src/` for `reference_count`, `declarations_on_line`, and `analyze_project`.

## Decisions + authorization

Blockers: None
Handoff: Approval
Authority: Autonomous — the owner authorized speeding up `dart-decimate` with zero regressions and shipping it to `main` in this session (2026-11-29).

## Acceptance + steps

- [x] `ReachableCounts` precomputes public, private-per-library, qualified, dot-shorthand, and per-line declaration counts in one pass with O(1) lookups → `src/symbols/index.rs::reachable_counts_match_reachable_public_private_and_qualified_refs`.
- [x] `DeclarationLookup` indexes top-level declarations and per-library types by path and name in `semantic_evidence.rs`, preserving exact candidate selection and ambiguity behavior → `src/symbols/semantic_evidence.rs::declaration_lookup_resolves_unique_type_and_reports_ambiguous_owner`.
- [x] `analyze_project` runs independent analysis passes in parallel with Rayon join while keeping identical output order, `dead_code` dependencies, and fast policy-pack validation → `src/cli/analyze.rs::analyze_project_keeps_deterministic_order_and_fails_fast_on_missing_policy`.
- [x] Release version `0.0.82` is synchronized across `Cargo.toml`, `Cargo.lock`, and `package.json`, and full gates pass → N/A — verified by `version-sync`, `version-bump`, `release-version`, and full `hard-eng.py check` gates.

## Baseline + execution

Result: Passed
Evidence: Profiled `dart-decimate 0.0.81` on multi-package Dart workspaces before changes: dead-code symbol reference counting and semantic evidence declaration scans dominated CPU time (42s–72s wall time on a large workspace; 15.8s on a medium workspace).
Execution: One builder, this session; unit tests, full `cargo test --all-targets`, byte-for-byte JSON parity checks against `0.0.81` on real multi-package workspaces, full Hard Eng check, and independent `challenge` review before shipping.

## Risks + recovery

Parallelizing analysis passes could introduce nondeterminism only if passes mutated shared state or iterated hash maps in output order; every pass reads immutable `&ScannedProject` / `&Option<DeadCodeReport>` and produces independent owned reports in deterministic order, proven by byte-for-byte identical JSON output against `0.0.81`. Recovery: revert the commit.

Review declined: Fail-fast policy test does not instrument whether rayon::join was entered :: Verified directly against `src/cli/analyze.rs:50-51` (`let policy_packs = load_project_policy_packs(project, request)?;` validates and returns via `?` before `rayon::join`), and adding production test-only counters or hooks solely to observe internal call order violates `HE-YAGNI`.
Review declined: Mid-scan Dart file rename during parallel policy detection surfaces its error after rayon::join completes :: Intentional parallel pass tradeoff — `load_project_policy_packs` validates policy packs before `rayon::join`, while `detect_project_policy_violations` runs concurrently inside `rayon::join` and propagates rare mid-scan I/O errors via `?` after the join, matching the other fallible parallel passes (`boundary_calls`, `dependencies`, `duplicates`, `health`, `flags`, `security`, `widgets`).
Review declined: .hooks/models.py:210 fallback reads .agents/models.json from the branch under review when absent on base :: Upstream verified Hard Eng scaffold file installed unmodified from verified release `b47ff316` via `setup.sh`; editing `.hooks/` inside this repository breaks upstream Hard Eng release verification and belongs in `sgaabdu4/hard-eng`.
Review declined: .hooks/challenge.py:479 finding parser misses file:line following a severity label :: Upstream verified Hard Eng scaffold file installed unmodified from verified release `b47ff316` via `setup.sh`; editing `.hooks/` inside this repository breaks upstream Hard Eng release verification and belongs in `sgaabdu4/hard-eng`.
Review declined: .hooks/gitlab_ship.py:666 GitLab release exemption inconsistency between ready and delivered :: Upstream verified Hard Eng scaffold file installed unmodified from verified release `b47ff316` via `setup.sh`; editing `.hooks/` inside this repository breaks upstream Hard Eng release verification and belongs in `sgaabdu4/hard-eng`.

## ux_reference

N/A — CLI static analysis performance optimization; no UI changes and byte-for-byte identical JSON output.

## Verification

Result: Passed
Evidence: On two real multi-package Dart workspaces, `dart-decimate check --format json` matched `0.0.81` byte-for-byte before bumping `Cargo.toml` (`cmp -s` exit 0 on 153,243-byte and 817,944-byte reports) and after bumping to `0.0.82` differed only on the single `"tool": "dart-decimate 0.0.81"` → `"tool": "dart-decimate 0.0.82"` line with identical exit codes, while wall time dropped from 15.8s to 6.0s (2.6x faster) and 42.4s warm / 72.5s cold to 7.7s (5.5x faster). `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test --all-targets`, `bun run test:performance`, and `python3 .hooks/hard-eng.py check --base origin/main --plan-stage Complete` all passed.
E2E: Passed — built release binary checked real multi-package Dart workspaces and matched `0.0.81` JSON byte-for-byte.
Real service: N/A — local Rust CLI; npm release check ran `bun pm view` against npm registry (`0.0.82` unpublished).
Retro: Profiled before optimizing so both quadratic bottlenecks (`SymbolIndex` reference counting and `semantic_evidence` declaration scanning) were eliminated directly without changing output ordering; renamed `library_reference_count` to `private_library_reference_count` so its private-name invariant is explicit in the API.

Delivery target: Merge
Delivery: Pending — PR checks green on `main`, then merge.
