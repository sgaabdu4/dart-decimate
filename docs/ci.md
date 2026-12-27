# CI

Add Dart Decimate to CI so every PR gets the same repo health check:

```yaml
- uses: pnpm/setup@703c52620218391530e48b9e8870d5c0082e1b9b # v2.1.0
  with:
    version: latest
    runtime: node@latest
    install: false
- name: Dart Decimate
  run: pnpm dlx dart-decimate@0.0.84 --strict
```

That is the easiest CI command. It checks everything Dart Decimate knows how to
check in one pass, uses the default zero duplication threshold, and fails for
warnings as well as errors.

For PR-only regression checks, use:

```bash
pnpm dlx dart-decimate@0.0.84 audit . --base origin/main --format json --summary --gate new-only
```

`--gate new-only` limits the finding gate to issues introduced by the change.
The zero duplication threshold remains an absolute repository rule, including
inside the audit scope. Use a reviewed duplication baseline when adopting the
gate in a repository that already contains known clones.

You can also put the full check in a git hook:

```bash
mkdir -p .git/hooks
cat > .git/hooks/pre-commit <<'SH'
#!/usr/bin/env sh
pnpm dlx dart-decimate@0.0.84 --strict
SH
chmod +x .git/hooks/pre-commit
```

This repository already runs:

- Rust format, clippy, and tests
- npm package checks
- version sync between `Cargo.toml` and `package.json`
- a PR version-bump gate requiring both package files to increase to an
  unpublished version, except when there is nothing to release
- release guards that reject reused npm versions or tags on different commits
- migration checks that block previous package, command, schema, and MCP names
- dead-code and duplicate checks by Hard Eng
- Dependabot and weekly dependency/security audits

Two workflows check each pull request and each push to `main`:

- `ci.yml` is written by Hard Eng. Its `check` job runs format, lint, type,
  secret, package and workflow checks on the change, and its `verify` job runs
  the tests that the change reaches. Do not edit it; `hard-eng.json` holds the
  settings.
- `project.yml` runs the `Rust and npm checks` job: Rust format, clippy and
  tests, the version, migration and release guards, the package contents, the
  performance tests, the npm and npx install paths, and shellcheck. Registry
  package names and npm/npx consumer compatibility tests remain supported;
  repository tooling uses Bun.

There is nothing to release when the published files are the same as in the base:
`Cargo.toml`, `Cargo.lock`, `src`, `npm`, `assets`, `LICENSE`, and
`package.json` apart from `packageManager`, its development dependencies and the
scripts that an installer does not run. `scripts/release-needed.mjs <base>` answers `true` or
`false`, and `true` for an unknown base. The release workflow asks it against the
tag of the current version after both workflows passed for the pushed commit. It
releases without asking when that version is not on npm or the tag is on the
pushed commit.

Run the checks locally:

```bash
.he/hard-eng check --base origin/main
.he/hard-eng verify --base origin/main
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test --all-targets
```

Generate CI templates:

```bash
dart-decimate ci-template github --format yaml
dart-decimate ci-template gitlab --format yaml
```

Generated templates intentionally use `--strict`: any visible warning in the
changed-code audit scope fails CI, alongside errors and the zero duplication
threshold.

Preview review-thread reconciliation without changing GitHub or GitLab:

```bash
dart-decimate ci reconcile-review \
  --provider github \
  --repo owner/repo \
  --pr 123 \
  --envelope review-github.json \
  --dry-run \
  --format json
```
