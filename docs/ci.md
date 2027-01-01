# CI

Add Dart Decimate to CI so every PR gets the same repo health check:

```yaml
- uses: pnpm/setup@703c52620218391530e48b9e8870d5c0082e1b9b # v2.1.0
  with:
    version: latest
    runtime: node@latest
    install: false
- name: Dart Decimate
  run: pnpm dlx dart-decimate@0.0.87 --strict
```

That runs every enabled check, uses the default zero duplication threshold, and
fails for warnings as well as errors.

For PR-only regression checks, use:

```bash
pnpm dlx dart-decimate@0.0.87 audit . --base origin/main --format json --summary --gate new-only
```

`--gate new-only` limits the finding gate to issues introduced by the change.
The zero duplication threshold remains an absolute repository rule, including
inside the audit scope. Use a reviewed duplication baseline when adopting the
gate in a repository that already contains known clones:
`--save-baseline PATH` on `dupes`, then `--dupes-baseline PATH` on `audit`.

You can also put the full check in a git hook:

```bash
mkdir -p .git/hooks
cat > .git/hooks/pre-commit <<'SH'
#!/usr/bin/env sh
pnpm dlx dart-decimate@0.0.87 --strict
SH
chmod +x .git/hooks/pre-commit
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

## This repository

Three workflows check each pull request and each push to `main`:

- `ci.yml` is written by Hard Eng. Its `check` job runs format, lint, type,
  secret, package, dead-code, duplicate and workflow checks on the change, and
  its `verify` job runs the tests that the change reaches. Do not edit it;
  `hard-eng.json` holds the settings.
- `project.yml` runs the `Rust and npm checks` job: Rust format, clippy and
  tests, the version guards, the check that blocks previous package, command,
  schema and MCP names, the package contents, the performance tests, the npm and
  npx install paths, the JavaScript types, and shellcheck. A pull request must
  raise both package files to an unpublished version, except when there is
  nothing to release.
- `security.yml` audits the Cargo and Bun packages and runs OpenSSF Scorecard,
  also once a week.

There is nothing to release when the published files are the same as in the base;
[Release Flow](../README.md#release-flow) names them.
`scripts/release-needed.mjs <base>` answers `true` or `false`, and `true` for an
unknown base. The release workflow asks it against the tag of the current
version after `ci.yml` and `project.yml` passed for the pushed commit. It
releases without asking when that version is not on npm or the tag is on the
pushed commit. It rejects a reused npm version or a tag on a different commit.

Run the checks locally:

```bash
.he/hard-eng check --base origin/main
.he/hard-eng verify --base origin/main
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test --all-targets
```
