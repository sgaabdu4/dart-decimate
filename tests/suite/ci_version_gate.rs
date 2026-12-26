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

#[test]
fn pull_request_ci_requires_bumped_unpublished_versions() -> Result<(), Box<dyn std::error::Error>>
{
    let project = fs::read_to_string(".github/workflows/project.yml")?;
    let ci = fs::read_to_string(".github/workflows/ci.yml")?;
    let package = fs::read_to_string("package.json")?;
    let template = fs::read_to_string(".github/pull_request_template.md")?;
    let trigger = section_between(&project, "on:\n", "\npermissions:")?;
    let checkout = section_between(&project, "      - name: Checkout", "\n\n")?;
    let guards = section_between(
        &project,
        "      - name: Check version sync and the previous names",
        "      - name: Check the package contents",
    )?;
    let pre_commit = fs::read_to_string(".githooks/pre-commit")?;

    assert!(trigger.contains("  pull_request:\n    branches: [main]"));
    assert!(trigger.contains("  push:\n    branches: [main]"));
    assert!(checkout.contains("fetch-depth: 0"));
    assert!(ci.contains("  pull_request:\n"));
    assert!(ci.contains("run: .he/hard-eng \"$COMMAND\" --base \"$BASE_SHA\""));
    assert!(guards.contains("if: github.event_name == 'pull_request'\n"));
    assert!(guards.contains("BASE_SHA: ${{ github.event.pull_request.base.sha }}"));
    let mut previous = 0;
    for command in [
        "node scripts/check-version-sync.mjs",
        "node scripts/check-dart-decimate-migration.mjs",
        "node scripts/check-pr-version-bump.mjs",
        "node scripts/check-release-version.mjs",
    ] {
        let position = index_of(guards, command)?;
        assert!(position > previous);
        previous = position;
    }
    let workflow: noyalib::Value = noyalib::from_str(&project)?;
    let job = &workflow["jobs"]["project"];
    assert_eq!(job["name"].as_str(), Some("Rust and npm checks"));
    assert!(job.get("if").is_none());
    assert!(job.get("continue-on-error").is_none());
    for command in [
        "cargo fmt --check",
        "cargo clippy --all-targets -- -D warnings",
        "cargo test --all-targets",
        "bun pm pack --dry-run",
        "bun run test:performance",
        "node tests/npm/test-postinstall-prebuilt.js",
        "node tests/npm/test-npx-prebuilt.js",
        "node tests/npm/test-npx-local.js",
        "bun run typecheck",
        "shellcheck -- .githooks/pre-commit",
    ] {
        assert!(project.contains(command), "{command}");
    }
    assert!(!project.contains("continue-on-error"));
    assert!(pre_commit.contains("bun run version:check\nbun run migration:check"));
    assert!(!pre_commit.contains("bun run release:check"));
    assert!(package.contains("\"version:bump:check\": \"node scripts/check-pr-version-bump.mjs\""));
    assert!(!project.contains("Package versions unchanged; skipping release version check."));
    assert!(template.contains(
        "This PR bumps both `Cargo.toml` and `package.json` to an unpublished `dart-decimate` version"
    ));
    assert!(template.contains("unless it changes nothing that a release publishes"));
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

    write_versions(root, "1.2.3", "1.2.3")?;
    fs::write(root.join("README.md"), "text only\n")?;
    let output = run_pr_bump_script(root)?;
    assert!(output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stdout)
            .contains("version bump ok: nothing to release against origin/main")
    );

    fs::create_dir(root.join("src"))?;
    fs::write(root.join("src/lib.rs"), "// a program change\n")?;
    let output = run_pr_bump_script(root)?;
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr)
            .contains("Cargo.toml version must be bumped: 1.2.3 -> 1.2.3")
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
    let proof_index = index_of(
        &release,
        "      - name: Find whether there is something to release",
    )?;
    let state_index = index_of(&release, "      - name: Check existing release state")?;
    let validate_index = index_of(&release, "      - name: Validate release candidate")?;
    let validate = section_between(
        &release,
        "      - name: Validate release candidate",
        "  build-assets:",
    )?;
    let checkout = section_between(&release, "    steps:\n      - name: Checkout", "  prepare:")?;
    let prepare = &release[index_of(&release, "  prepare:")?..];
    let prepare_checkout = section_between(prepare, "      - name: Checkout", "\n\n")?;

    assert!(release.contains("  push:\n    branches: [main]"));
    assert!(checkout.contains("persist-credentials: false"));
    assert!(prepare_checkout.contains("fetch-depth: 0"));
    let reject_index = index_of(&release, "      - name: Reject reused release tag")?;
    let state = section_between(
        &release,
        "      - name: Check existing release state",
        "      - name: Find whether there is something to release",
    )?;
    assert!(state_index < proof_index);
    assert!(proof_index < reject_index);
    assert!(reject_index < validate_index);
    assert!(!state.contains("if: steps."));
    assert!(validate.contains("steps.state.outputs.npm_exists == 'true'"));
    assert!(validate.contains("steps.state.outputs.tag_points_at_head == 'true'"));
    assert!(validate.contains("BASE_SHA: ${{ github.event.before }}"));
    assert!(validate.contains("export BASE_SHA=\"${BASE_SHA:-$(git rev-parse HEAD^)}\""));
    assert!(validate.contains("if: steps.release.outputs.release_needed != 'false'"));
    let mut previous = 0;
    for command in [
        "node scripts/check-version-sync.mjs",
        "node scripts/check-pr-version-bump.mjs",
        "node scripts/check-release-version.mjs",
    ] {
        let position = index_of(validate, command)?;
        assert!(position > previous);
        previous = position;
    }
    assert!(validate_index < index_of(&release, "      - name: Create and push verified tag")?);

    Ok(())
}

#[test]
fn release_workflow_builds_and_publishes_the_verified_tag() -> Result<(), Box<dyn std::error::Error>>
{
    let release = fs::read_to_string(".github/workflows/release.yml")?;
    let build = section_between(&release, "  build-assets:", "  release:")?;
    let publish = section_between(&release, "  release:", "      - name: Publish to npm")?;
    let workflow: noyalib::Value = noyalib::from_str(&release)?;
    let checks = &workflow["jobs"]["checks"];

    assert_eq!(
        checks["name"].as_str(),
        Some("Wait for the checks of this commit")
    );
    assert!(checks.get("if").is_none());
    assert!(checks.get("continue-on-error").is_none());
    assert_eq!(checks["permissions"]["actions"].as_str(), Some("read"));
    assert_eq!(checks["permissions"]["contents"].as_str(), Some("read"));
    assert!(release.contains("run: .github/scripts/wait_for_checks.sh"));
    assert_eq!(
        workflow["jobs"]["prepare"]["needs"].as_str(),
        Some("checks")
    );
    assert!(build.contains("needs: prepare"));
    assert!(build.contains("if: needs.prepare.outputs.release_needed != 'false'"));
    assert!(build.contains("windows-latest"));
    assert!(build.contains("    defaults:\n      run:\n        shell: bash\n"));
    assert!(build.contains("ref: ${{ github.sha }}"));
    assert!(build.contains("git rev-parse HEAD"));
    assert!(publish.contains("needs: [prepare, build-assets]"));
    assert!(publish.contains("if: needs.prepare.outputs.release_needed != 'false'"));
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

/// The script of one step of the prepare job, as the workflow has it.
fn prepare_script(id: &str) -> Result<String, Box<dyn std::error::Error>> {
    let release: noyalib::Value =
        noyalib::from_str(&fs::read_to_string(".github/workflows/release.yml")?)?;
    let prepare = &release["jobs"]["prepare"];
    assert!(prepare.get("if").is_none());
    assert_eq!(
        prepare["outputs"]["release_needed"].as_str(),
        Some("${{ steps.release.outputs.release_needed }}")
    );
    let step = prepare["steps"]
        .as_sequence()
        .ok_or_else(|| missing("steps"))?
        .iter()
        .find(|step| step.get("id").and_then(noyalib::Value::as_str) == Some(id))
        .ok_or_else(|| missing(id))?;
    assert!(step.get("if").is_none());
    assert!(step.get("continue-on-error").is_none());
    if id == "release" {
        for (name, output) in [
            ("NPM_EXISTS", "npm_exists"),
            ("TAG_AT_HEAD", "tag_points_at_head"),
        ] {
            assert_eq!(
                step["env"][name].as_str(),
                Some(format!("${{{{ steps.state.outputs.{output} }}}}").as_str())
            );
        }
    }
    Ok(step["run"]
        .as_str()
        .ok_or_else(|| missing("step script"))?
        .to_owned())
}

/// A repository with every published file, tagged as its released version.
fn released_fixture() -> Result<tempfile::TempDir, Box<dyn std::error::Error>> {
    let fixture = tempfile::tempdir()?;
    let root = fixture.path();
    for directory in ["src", "npm", "assets", "scripts"] {
        fs::create_dir(root.join(directory))?;
    }
    for script in ["release-needed.mjs", "released-head.mjs"] {
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts");
        fs::copy(source.join(script), root.join("scripts").join(script))?;
    }
    write_versions(root, "1.2.3", "1.2.3")?;
    for file in [
        "Cargo.lock",
        "src/lib.rs",
        "npm/cli.js",
        "assets/a",
        "LICENSE",
    ] {
        fs::write(root.join(file), "released\n")?;
    }
    run_git(root, &["init", "-q"])?;
    run_git(root, &["config", "user.email", "test@example.com"])?;
    run_git(root, &["config", "user.name", "Test User"])?;
    run_git(root, &["remote", "add", "origin", "."])?;
    run_git(root, &["add", "."])?;
    run_git(root, &["commit", "-qm", "release"])?;
    run_git(root, &["tag", "-a", "v1.2.3", "-m", "v1.2.3"])?;
    Ok(fixture)
}

/// Answers as `bun pm view` does, for each thing that a registry can say.
const REGISTRY_STAND_IN: &str = r#"bun() {
  case "$REGISTRY" in
    published) echo 1.2.3 ;;
    without-version) echo 'error: No version of "dart-decimate" satisfying "1.2.3" found' >&2; return 1 ;;
    without-package) echo '404 Not Found: https://registry.npmjs.org/dart-decimate' >&2; return 1 ;;
    *) echo 'error: 401 Unauthorized' >&2; return 1 ;;
  esac
}
"#;

fn run_step(
    root: &Path,
    script: &str,
    environment: &[(&str, &str)],
) -> Result<(bool, String), Box<dyn std::error::Error>> {
    let github_output = root.join(".git/output");
    fs::write(&github_output, "")?;
    let mut command = common::isolated_command("bash");
    command
        .args(["-e", "-c", script])
        .current_dir(root)
        .env("GITHUB_OUTPUT", &github_output);
    for (name, value) in environment {
        command.env(name, value);
    }
    let output = command.output()?;
    Ok((output.status.success(), fs::read_to_string(github_output)?))
}

fn head_of(root: &Path) -> Result<String, Box<dyn std::error::Error>> {
    let output = common::isolated_git_command()
        .args(["rev-parse", "HEAD"])
        .current_dir(root)
        .output()?;
    Ok(String::from_utf8(output.stdout)?.trim().to_owned())
}

/// Runs the state step and then the proof, with the outputs of the first as the workflow passes them.
fn run_release_proof(
    root: &Path,
    registry: &str,
) -> Result<(bool, String), Box<dyn std::error::Error>> {
    let state_script = format!("{REGISTRY_STAND_IN}{}", prepare_script("state")?);
    let head = head_of(root)?;
    let (passed, state) = run_step(
        root,
        &state_script,
        &[
            ("REGISTRY", registry),
            ("TAG", "v1.2.3"),
            ("VERSION", "1.2.3"),
            ("GITHUB_SHA", &head),
        ],
    )?;
    if !passed {
        return Ok((false, state));
    }
    let value = |name: &str| {
        state
            .lines()
            .find_map(|line| line.strip_prefix(name)?.strip_prefix('='))
            .unwrap_or_default()
    };
    run_step(
        root,
        &prepare_script("release")?,
        &[
            ("VERSION", "1.2.3"),
            ("NPM_EXISTS", value("npm_exists")),
            ("TAG_AT_HEAD", value("tag_points_at_head")),
        ],
    )
}

fn needed(answer: bool) -> (bool, String) {
    (true, format!("release_needed={answer}\n"))
}

/// A released repository with one later commit that changes only text.
fn text_change_after_release() -> Result<tempfile::TempDir, Box<dyn std::error::Error>> {
    let fixture = released_fixture()?;
    fs::write(fixture.path().join("README.md"), "text only\n")?;
    run_git(fixture.path(), &["add", "README.md"])?;
    run_git(fixture.path(), &["commit", "-qm", "text"])?;
    Ok(fixture)
}

#[test]
fn release_proof_requires_an_explicit_answer() -> Result<(), Box<dyn std::error::Error>> {
    let unchanged = text_change_after_release()?;
    assert_eq!(
        run_release_proof(unchanged.path(), "published")?,
        needed(false)
    );

    // A run that pushed the tag and then failed leaves the version missing on npm.
    for registry in ["without-version", "without-package"] {
        assert_eq!(
            run_release_proof(unchanged.path(), registry)?,
            needed(true),
            "{registry}"
        );
    }
    // A lookup that fails for another reason is an error, never an answer.
    let (passed, outputs) = run_release_proof(unchanged.path(), "unreachable")?;
    assert!(!passed);
    assert!(!outputs.contains("npm_exists"));
    assert!(!outputs.contains("release_needed"));

    // A rerun of the released commit still repairs its release.
    let rerun = released_fixture()?;
    assert_eq!(run_release_proof(rerun.path(), "published")?, needed(true));

    let unknown_base = text_change_after_release()?;
    run_git(unknown_base.path(), &["tag", "-d", "v1.2.3"])?;
    assert_eq!(
        run_release_proof(unknown_base.path(), "published")?,
        needed(true)
    );

    // A failing proof writes no answer, and an absent answer releases nothing unchecked.
    let broken = text_change_after_release()?;
    let root = broken.path();
    run_git(root, &["rm", "-q", "--cached", "package.json"])?;
    run_git(root, &["commit", "-qm", "no manifest"])?;
    run_git(root, &["tag", "-f", "-a", "v1.2.3", "-m", "v1.2.3"])?;
    run_git(root, &["commit", "-qm", "later", "--allow-empty"])?;
    assert_eq!(
        run_release_proof(root, "published")?,
        (false, String::new())
    );

    Ok(())
}

#[test]
fn release_proof_keeps_every_published_change_on_the_full_path()
-> Result<(), Box<dyn std::error::Error>> {
    for changed in [
        "Cargo.toml",
        "Cargo.lock",
        "src/lib.rs",
        "npm/cli.js",
        "assets/a",
        "LICENSE",
        "package.json",
    ] {
        for committed in [true, false] {
            // HEAD is past the tag, so only the change itself can ask for the release.
            let fixture = text_change_after_release()?;
            let root = fixture.path();
            if changed == "package.json" {
                fs::write(
                    root.join(changed),
                    "{\"name\":\"dart-decimate\",\"version\":\"1.2.3\",\
\"scripts\":{\"postinstall\":\"node npm/cli.js\"}}\n",
                )?;
            } else {
                let mut contents = fs::read_to_string(root.join(changed))?;
                contents.push_str("# changed\n");
                fs::write(root.join(changed), contents)?;
            }
            // Documents beside it never turn a program change into nothing to release.
            fs::write(root.join("README.md"), "more text\n")?;
            if committed {
                run_git(root, &["add", "."])?;
                run_git(root, &["commit", "-qm", "mixed change"])?;
            }
            assert_eq!(
                run_release_proof(root, "published")?,
                needed(true),
                "{changed} committed={committed}"
            );
        }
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
