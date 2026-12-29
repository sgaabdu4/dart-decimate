# Dart Decimate Product Contract

Dart Decimate is a Rust-native codebase intelligence tool for Dart and Flutter.
It analyzes repositories as module graphs, not as a linter or type checker.

## Users

- Dart and Flutter developers and reviewers who run `pnpm dlx dart-decimate@latest`
  locally or in CI to find code to delete, untangle, or review before a PR
  lands.
- AI coding agents that read the JSON output, traces, schemas, and MCP tools
  before proposing cleanup.

## Problem

AI and fast iteration create Dart code quickly. Teams need deterministic
evidence to review it, remove what is dead or duplicated, and keep architecture
from drifting.

## Product Purpose

It parses Dart files into a module graph and reports dead code, cycles,
duplication, complexity, dependency hygiene, architecture drift, Flutter graph
issues, security candidates, and PR risk as human text, JSON, SARIF, HTML, and
MCP responses. It ships as a Rust crate and as the `dart-decimate` npm package,
whose install downloads a prebuilt binary or builds one with Cargo.

[README.md](README.md) says what each check covers. The program lists the rest:
`dart-decimate schema` (commands, issue types, schema versions), `<command>
--help` (flags), `config-schema` (settings), and `explain <issue type>`.

## Boundaries

- It is not a formatter, a replacement for `dart analyze`, or a Flutter style
  guide, and it does not enforce team-specific choices such as generated
  Riverpod ownership.
- It is not a type checker. It reads types and constants only where the local
  Dart graph, or the sources that `.dart_tool/package_config.json` names, prove
  them.
- JavaScript-specific or hosted-backend Fallow features return clear
  unsupported JSON instead of pretending to work.

## Principles

- Treat Dart code as graph data: files, declarations, imports, exports, parts,
  and library augmentations.
- Keep outputs deterministic and agent-readable.
- Prefer fast structural parsing over semantic analysis.
- When semantic identity can be reconciled from the local Dart graph, enrich
  syntactic candidates without removing unresolved findings.
- Scoping (`--file`, `--workspace`, `--changed-since`, `audit --base`) filters
  the report. The analysis always covers the full graph.

## Fallow Parity Target

Dart Decimate aims to be Fallow-equivalent for Dart and Flutter, adapted to Dart
semantics: libraries are the privacy boundary, `pubspec.yaml` owns the
dependencies, and pub workspaces share one resolution. Cloud and runtime-agent
capture of coverage remains future work; coverage comes from local files.

## Report Contract

- Analysis JSON is `dart-decimate.report.v1`; each other command has its own
  versioned schema. A failed command with `--format json` prints
  `{"error":true,"message":"...","exit_code":2}` on stdout.
- `review`, `decision-surface`, and `audit --brief` are advisory: they give the
  same envelope and always exit 0.
- `audit --gate new-only` fails only on introduced error findings and keeps
  related pre-existing findings visible.
- Only `fix --yes`, `fix --apply --confirm`, and the MCP tool `fix_apply` with
  `yes: true` change source files. `init`, `hooks`, and `ci-template gitlab --vendor` write their own
  files and overwrite others only with `--force`.
- Safe fixes cover simple cases only. A multi-line declaration stays
  trace-only, and a dead file found in `--production` mode is not auto-fixable.
- Human output strips terminal control characters and HTML output escapes
  user-derived content.
- Git-backed commands ignore repository-local `GIT_*` variables inherited from
  hooks, so a hook cannot redirect them.

## Analysis Limits

- `unused-class-member` skips the whole class when a supertype cannot be read,
  and counts it in `outside_types_unread`. The verdict and exit code do not
  change. `dart-decimate explain unused-class-member` has the full rule.
- Members and operators are matched by name or symbol, not by receiver type. A
  common name such as `empty` or a common operator such as `+` hides an unused
  one.
- `package-cycle` counts only `dependencies` entries that a `lib/` import backs.
- `unrendered-widget` ignores type-only references, generated, test and dead
  files, unrelated classes with the same name, and explicit package exports.
- Large functions and Flutter style evidence are advisory. They never change
  complexity or CRAP gates.
- Security results are review candidates, never verified vulnerabilities. Zero
  candidates with nonzero `security_blind_spots` is not proof of clean security.
- In process calls a variable argument is a finding, also after a `--` or in an
  attached `--option=$value`. An executable or list that is a non-final field, a
  top-level variable or a changed list is not trusted. A local `var` is trusted
  only when its name appears nowhere else in its function than its declaration
  and the one use judged.
- Known gap: a local `final` list built with a cascade on creation, such as
  `final args = ['log']..add(v)`, passes as fixed process arguments.
