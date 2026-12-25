use crate::common;

use std::fs;
use std::path::Path;

fn missing(needle: &str) -> std::io::Error {
    std::io::Error::other(format!("missing {needle}"))
}

fn index_of(contents: &str, needle: &str) -> Result<usize, Box<dyn std::error::Error>> {
    contents.find(needle).ok_or_else(|| missing(needle).into())
}

fn section_between<'a>(
    contents: &'a str,
    start: &str,
    end: &str,
) -> Result<&'a str, Box<dyn std::error::Error>> {
    let start_index = index_of(contents, start)?;
    let tail = &contents[start_index..];
    let end_index = index_of(tail, end)?;
    Ok(&tail[..end_index])
}

fn write_versions(
    root: &Path,
    cargo_version: &str,
    package_version: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    fs::write(
        root.join("Cargo.toml"),
        format!("[package]\nname = \"dart-decimate\"\nversion = \"{cargo_version}\"\n"),
    )?;
    fs::write(
        root.join("package.json"),
        format!("{{\"name\":\"dart-decimate\",\"version\":\"{package_version}\"}}\n"),
    )?;
    Ok(())
}

fn run_git(root: &Path, args: &[&str]) -> Result<(), Box<dyn std::error::Error>> {
    let output = common::isolated_git_command()
        .args(args)
        .current_dir(root)
        .output()?;
    if output.status.success() {
        return Ok(());
    }

    Err(std::io::Error::other(format!(
        "git {} failed: {}",
        args.join(" "),
        String::from_utf8_lossy(&output.stderr)
    ))
    .into())
}

fn write_lockfiles(
    root: &Path,
    package_lock_version: &str,
    cargo_lock_version: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    fs::write(
        root.join("package-lock.json"),
        format!(
            "{{\"name\":\"dart-decimate\",\"version\":\"{package_lock_version}\",\
\"packages\":{{\"\":{{\"name\":\"dart-decimate\",\"version\":\"{package_lock_version}\"}}}}}}\n"
        ),
    )?;
    // A decoy entry ahead of ours, as in a real lock.
    fs::write(
        root.join("Cargo.lock"),
        format!(
            "[[package]]\nname = \"serde\"\nversion = \"9.9.9\"\n\n\
[[package]]\nname = \"dart-decimate\"\nversion = \"{cargo_lock_version}\"\n"
        ),
    )?;
    Ok(())
}

fn run_version_sync_script(
    root: &Path,
) -> Result<std::process::Output, Box<dyn std::error::Error>> {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts/check-version-sync.mjs");
    Ok(common::isolated_command("node")
        .arg(script)
        .current_dir(root)
        .output()?)
}

#[test]
fn version_sync_script_rejects_lockfiles_left_behind() -> Result<(), Box<dyn std::error::Error>> {
    let fixture = tempfile::tempdir()?;
    let root = fixture.path();

    write_versions(root, "1.2.3", "1.2.3")?;
    write_lockfiles(root, "1.2.3", "1.2.3")?;
    let output = run_version_sync_script(root)?;
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );

    // The drift that actually shipped: manifests bumped, npm lock left behind.
    write_lockfiles(root, "1.2.2", "1.2.3")?;
    let output = run_version_sync_script(root)?;
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr)
            .contains("version mismatch: package-lock.json=1.2.2 expected=1.2.3")
    );

    write_lockfiles(root, "1.2.3", "1.2.2")?;
    let output = run_version_sync_script(root)?;
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr)
            .contains("version mismatch: Cargo.lock=1.2.2 expected=1.2.3")
    );

    Ok(())
}

#[test]
fn version_sync_script_reads_the_crate_entry_not_the_npm_name()
-> Result<(), Box<dyn std::error::Error>> {
    let fixture = tempfile::tempdir()?;
    let root = fixture.path();

    // A dotted npm name would be a metacharacter if the lookup were a regex.
    fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"crate-name\"\nversion = \"1.2.3\"\n",
    )?;
    fs::write(
        root.join("package.json"),
        "{\"name\":\"@scope/npm.name\",\"version\":\"1.2.3\"}\n",
    )?;
    fs::write(
        root.join("package-lock.json"),
        "{\"name\":\"@scope/npm.name\",\"version\":\"1.2.3\",\
\"packages\":{\"\":{\"name\":\"@scope/npm.name\",\"version\":\"1.2.3\"}}}\n",
    )?;
    // CRLF, as a Windows checkout would produce.
    fs::write(
        root.join("Cargo.lock"),
        "[[package]]\r\nname = \"crate-name\"\r\nversion = \"1.2.3\"\r\n",
    )?;

    let output = run_version_sync_script(root)?;
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );

    fs::write(
        root.join("Cargo.lock"),
        "[[package]]\r\nname = \"crate-name\"\r\nversion = \"1.2.2\"\r\n",
    )?;
    let output = run_version_sync_script(root)?;
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr)
            .contains("version mismatch: Cargo.lock=1.2.2 expected=1.2.3")
    );

    Ok(())
}

fn run_pr_bump_script(root: &Path) -> Result<std::process::Output, Box<dyn std::error::Error>> {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts/check-pr-version-bump.mjs");
    Ok(common::isolated_command("node")
        .arg(script)
        .arg("origin/main")
        .current_dir(root)
        .output()?)
}

fn shared_gate_command(
    gates: &serde_json::Value,
    name: &str,
) -> Result<Vec<String>, Box<dyn std::error::Error>> {
    let gate = gates["shared"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|gate| gate["name"] == name)
        .ok_or_else(|| missing(name))?;
    Ok(serde_json::from_value(gate["command"].clone())?)
}

#[test]
fn pull_request_ci_requires_bumped_unpublished_versions() -> Result<(), Box<dyn std::error::Error>>
{
    let ci = fs::read_to_string(".github/workflows/ci.yml")?;
    let gates: serde_json::Value =
        serde_json::from_str(&fs::read_to_string("hard-eng.gates.json")?)?;
    let package = fs::read_to_string("package.json")?;
    let template = fs::read_to_string(".github/pull_request_template.md")?;
    let trigger = section_between(&ci, "on:\n", "\npermissions:")?;
    let checkout = section_between(&ci, "      - name: Checkout", "\n\n")?;
    let hard_eng_check = &ci[index_of(&ci, "      - name: Run Hard Eng checks")?..];
    let docs_check = section_between(
        &ci,
        "      - name: Check release guards and secrets for docs-only changes",
        "      - name: Run Hard Eng checks",
    )?;
    let pre_commit = fs::read_to_string(".githooks/pre-commit")?;

    assert!(trigger.contains("  pull_request:\n    branches: [main]"));
    assert!(checkout.contains("fetch-depth: 0"));
    assert!(hard_eng_check.contains(".hooks/hard-eng.py check --base \"$BASE_SHA\""));
    assert!(docs_check.contains("if: steps.impact.outputs.docs_only == 'true'"));
    assert!(docs_check.contains("BASE_SHA: ${{ github.event.pull_request.base.sha }}"));
    let mut previous = 0;
    for command in [
        "node scripts/check-version-sync.mjs",
        "node scripts/check-pr-version-bump.mjs",
        "node scripts/check-release-version.mjs",
        ".hooks/hard-eng.py check --base \"$BASE_SHA\"",
    ] {
        let position = index_of(docs_check, command)?;
        assert!(position > previous);
        previous = position;
    }
    assert!(pre_commit.contains("bun run version:check\nbun run migration:check"));
    assert!(!pre_commit.contains("bun run release:check"));
    assert_eq!(
        shared_gate_command(&gates, "version-bump")?,
        ["node", "scripts/check-pr-version-bump.mjs"]
    );
    assert_eq!(
        shared_gate_command(&gates, "release-version")?,
        ["node", "scripts/check-release-version.mjs"]
    );
    assert!(package.contains("\"version:bump:check\": \"node scripts/check-pr-version-bump.mjs\""));
    assert!(!ci.contains("Package versions unchanged; skipping release version check."));
    assert!(template.contains(
        "This PR bumps both `Cargo.toml` and `package.json` to an unpublished `dart-decimate` version"
    ));
    assert!(
        template.contains(
            "unless native Hard Eng verification proves a canonical scaffold-only update"
        )
    );
    assert!(!template.contains("Version is intentionally unchanged"));

    Ok(())
}

#[test]
fn pr_version_bump_script_rejects_unchanged_or_downgraded_versions()
-> Result<(), Box<dyn std::error::Error>> {
    let fixture = tempfile::tempdir()?;
    let root = fixture.path();

    run_git(root, &["init"])?;
    run_git(root, &["config", "user.email", "test@example.com"])?;
    run_git(root, &["config", "user.name", "Test User"])?;
    write_versions(root, "1.2.3", "1.2.3")?;
    run_git(root, &["add", "Cargo.toml", "package.json"])?;
    run_git(root, &["commit", "-m", "base"])?;
    run_git(root, &["update-ref", "refs/remotes/origin/main", "HEAD"])?;

    write_versions(root, "1.2.4", "1.2.4")?;
    let output = run_pr_bump_script(root)?;
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );

    write_versions(root, "1.2.3", "1.2.4")?;
    let output = run_pr_bump_script(root)?;
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr)
            .contains("Cargo.toml version must be bumped: 1.2.3 -> 1.2.3")
    );

    write_versions(root, "1.2.2", "1.2.4")?;
    let output = run_pr_bump_script(root)?;
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr)
            .contains("Cargo.toml version must be bumped: 1.2.3 -> 1.2.2")
    );

    write_versions(root, "1.2.4", "1.2.3")?;
    let output = run_pr_bump_script(root)?;
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr)
            .contains("package.json version must be bumped: 1.2.3 -> 1.2.3")
    );

    write_versions(root, "not-semver", "1.2.3")?;
    run_git(root, &["add", "Cargo.toml", "package.json"])?;
    run_git(root, &["commit", "-m", "invalid base"])?;
    run_git(root, &["update-ref", "refs/remotes/origin/main", "HEAD"])?;
    write_versions(root, "1.2.4", "1.2.4")?;
    let output = run_pr_bump_script(root)?;
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr)
            .contains("base Cargo.toml has invalid semver: not-semver")
    );

    Ok(())
}

#[test]
fn release_workflow_checks_existing_state_before_release_version()
-> Result<(), Box<dyn std::error::Error>> {
    let release = fs::read_to_string(".github/workflows/release.yml")?;
    let state_index = index_of(&release, "      - name: Check existing release state")?;
    let validate_index = index_of(&release, "      - name: Validate release candidate")?;
    let validate = section_between(
        &release,
        "      - name: Validate release candidate",
        "  build-assets:",
    )?;
    let scaffold = section_between(
        &release,
        "      - name: Verify scaffold-only maintenance",
        "      - name: Install Rust",
    )?;

    assert!(index_of(&release, "      - name: Verify scaffold-only maintenance")? < state_index);
    assert!(scaffold.contains("BASE_SHA: ${{ github.event.before }}"));
    assert!(scaffold.contains("export BASE_SHA=\"${BASE_SHA:-$(git rev-parse HEAD^)}\""));
    assert!(!scaffold.contains("if:"));
    assert!(state_index < validate_index);
    assert!(release.contains("name: Rust and npm checks"));
    assert!(validate.contains(".hooks/hard-eng.py check --base \"$BASE_SHA\""));
    assert!(validate.contains("steps.state.outputs.npm_exists == 'true'"));
    assert!(validate.contains("steps.state.outputs.tag_points_at_head == 'true'"));
    assert!(validate.contains("BASE_SHA: ${{ github.event.before }}"));
    assert!(validate.contains("if: steps.scaffold.outputs.scaffold_only != 'true'"));
    assert!(!validate.contains("mise --no-config install"));
    assert!(validate_index < index_of(&release, "      - name: Create and push verified tag")?);

    Ok(())
}

#[test]
fn release_workflow_builds_and_publishes_the_verified_tag() -> Result<(), Box<dyn std::error::Error>>
{
    let release = fs::read_to_string(".github/workflows/release.yml")?;
    let build = section_between(&release, "  build-assets:", "  release:")?;
    let publish = section_between(&release, "  release:", "      - name: Publish to npm")?;

    assert!(build.contains("needs: prepare"));
    assert!(build.contains("if: needs.prepare.outputs.scaffold_only != 'true'"));
    assert!(build.contains("windows-latest"));
    assert!(build.contains("    defaults:\n      run:\n        shell: bash\n"));
    assert!(build.contains("ref: ${{ github.sha }}"));
    assert!(build.contains("git rev-parse HEAD"));
    assert!(publish.contains("needs: [prepare, build-assets]"));
    assert!(publish.contains("if: needs.prepare.outputs.scaffold_only != 'true'"));
    assert!(publish.contains("ref: ${{ github.sha }}"));
    assert!(publish.contains("Verify Cargo and npm install parity"));
    assert!(publish.contains("DART_DECIMATE_CARGO_REV: ${{ github.sha }}"));
    assert!(publish.contains("node tests/npm/test-release-install-parity.js"));
    assert!(release.contains("id-token: write"));
    assert!(release.contains(
        "bun x npm@12.2.0 publish --access public --provenance --registry https://registry.npmjs.org"
    ));
    assert!(
        index_of(publish, "      - name: Verify Cargo and npm install parity")?
            < index_of(publish, "      - name: Create and push verified tag")?
    );
    assert!(
        index_of(publish, "      - name: Create and push verified tag")?
            < index_of(publish, "      - name: Create or update GitHub release")?
    );

    Ok(())
}

#[test]
fn scaffold_release_proof_requires_an_explicit_native_success()
-> Result<(), Box<dyn std::error::Error>> {
    let release: noyalib::Value =
        noyalib::from_str(&fs::read_to_string(".github/workflows/release.yml")?)?;
    let prepare = &release["jobs"]["prepare"];
    assert!(prepare.get("if").is_none());
    assert_eq!(
        prepare["outputs"]["scaffold_only"].as_str(),
        Some("${{ steps.scaffold.outputs.scaffold_only }}")
    );
    let steps = prepare["steps"]
        .as_sequence()
        .ok_or_else(|| missing("steps"))?;
    let proof = steps
        .iter()
        .find(|step| step.get("id").and_then(noyalib::Value::as_str) == Some("scaffold"))
        .ok_or_else(|| missing("scaffold"))?;
    assert!(proof.get("if").is_none());
    let run = proof["run"]
        .as_str()
        .ok_or_else(|| missing("proof script"))?;
    let script = section_between(run, "import os\n", "\nPY\n")?;

    for (result, expected) in [
        ("return True", Some("true")),
        ("return False", Some("false")),
        ("return None", Some("false")),
        ("return 'true'", Some("false")),
        ("raise ValueError('verification unavailable')", None),
    ] {
        let fixture = tempfile::tempdir()?;
        let root = fixture.path();
        fs::create_dir(root.join(".hooks"))?;
        fs::write(
            root.join(".hooks/update.py"),
            format!(
                "def check_scaffold_update(root, base):\n    assert root.is_dir()\n    assert base == 'fixture-base'\n    print('native proof diagnostic')\n    {result}\n"
            ),
        )?;
        let github_output = fixture.path().join("output");
        fs::write(&github_output, "")?;
        let output = common::isolated_command("python3")
            .args(["-B", "-c", script])
            .current_dir(root)
            .env("BASE_SHA", "fixture-base")
            .env("GITHUB_OUTPUT", &github_output)
            .output()?;
        let contents = fs::read_to_string(&github_output)?;
        assert_eq!(output.status.success(), expected.is_some(), "{result}");
        assert!(String::from_utf8_lossy(&output.stdout).contains("native proof diagnostic"));
        if let Some(expected) = expected {
            assert_eq!(contents, format!("scaffold_only={expected}\n"));
        } else {
            assert_eq!(contents, "");
            assert!(String::from_utf8_lossy(&output.stderr).contains("verification unavailable"));
        }
    }
    Ok(())
}

#[test]
fn scaffold_release_proof_keeps_unverified_changes_on_the_full_path()
-> Result<(), Box<dyn std::error::Error>> {
    let release = fs::read_to_string(".github/workflows/release.yml")?;
    let script = section_between(&release, "          import os\n", "          PY\n")?
        .lines()
        .map(|line| line.strip_prefix("          ").unwrap_or(line))
        .collect::<Vec<_>>()
        .join("\n");
    let hooks = Path::new(env!("CARGO_MANIFEST_DIR")).join(".hooks");

    for extra in [
        "package.json",
        "hard-eng.gates.json",
        "dirty",
        "unknown-base",
    ] {
        let fixture = tempfile::tempdir()?;
        let root = fixture.path();
        fs::create_dir(root.join(".hooks"))?;
        let marker = root.join(".hooks/hard-eng-source.json");
        fs::write(&marker, format!("{{\"revision\":\"{}\"}}", "a".repeat(40)))?;
        run_git(root, &["init", "-q"])?;
        run_git(root, &["config", "user.email", "test@example.com"])?;
        run_git(root, &["config", "user.name", "Test User"])?;
        run_git(root, &["add", "."])?;
        run_git(root, &["commit", "-qm", "base"])?;
        fs::write(&marker, format!("{{\"revision\":\"{}\"}}", "b".repeat(40)))?;
        if extra != "dirty" {
            if extra != "unknown-base" {
                fs::write(root.join(extra), "{}\n")?;
            }
            run_git(root, &["add", "."])?;
            run_git(root, &["commit", "-qm", "mixed change"])?;
        }
        let github_output = root.join(".git/output");
        let output = common::isolated_command("python3")
            .args([
                "-B",
                "-c",
                "from unittest.mock import patch\nimport sys\nwith patch('update.verified_revision', side_effect=AssertionError('unverified input reached upstream lookup')):\n    exec(sys.argv[1])",
                &script,
            ])
            .current_dir(root)
            .env("PYTHONPATH", &hooks)
            .env(
                "BASE_SHA",
                if extra == "unknown-base" {
                    "missing"
                } else if extra == "dirty" {
                    "HEAD"
                } else {
                    "HEAD^"
                },
            )
            .env("GITHUB_OUTPUT", &github_output)
            .output()?;
        assert!(
            output.status.success(),
            "{extra}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            fs::read_to_string(github_output)?,
            "scaffold_only=false\n",
            "{extra}"
        );
    }
    Ok(())
}

#[test]
fn release_workflow_rejects_fresh_reused_versions_but_allows_repairs()
-> Result<(), Box<dyn std::error::Error>> {
    let release = fs::read_to_string(".github/workflows/release.yml")?;
    let state = section_between(
        &release,
        "      - name: Check existing release state",
        "      - name: Reject reused release tag",
    )?;
    let reused_version = section_between(
        &release,
        "      - name: Reject reused package version",
        "      - name: Validate release candidate",
    )?;

    assert!(state.contains("tag_points_at_head=true"));
    assert!(state.contains("tag_points_at_head=false"));
    assert!(state.contains("npm_exists=true"));
    assert!(state.contains("npm_exists=false"));

    assert!(reused_version.contains("steps.state.outputs.npm_exists == 'true'"));
    assert!(reused_version.contains("steps.state.outputs.tag_points_at_head == 'false'"));
    assert!(!reused_version.contains("github.event_name == 'push'"));
    assert!(!reused_version.contains("github.run_attempt"));
    assert!(
        reused_version.contains(
            "dart-decimate@$VERSION is already published; bump Cargo.toml and package.json"
        )
    );

    Ok(())
}
