import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync, unlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import test, { after } from "node:test";
import { cleanEnv, runNode, withServer } from "./child-process.mjs";

const releaseNeededScript = resolve("scripts/release-needed.mjs");
const versionBump = resolve("scripts/check-pr-version-bump.mjs");
const releaseVersion = resolve("scripts/check-release-version.mjs");

const manifest = {
  name: "dart-decimate",
  version: "1.2.3",
  bin: { "dart-decimate": "npm/bin/cli.js" },
  files: ["src", "npm"],
  scripts: { postinstall: "node npm/install.js", test: "bun test" },
  devDependencies: { "@types/node": "1.0.0" },
};

const released = {
  "Cargo.toml": '[package]\nname = "dart-decimate"\nversion = "1.2.3"\n',
  "Cargo.lock": '[[package]]\nname = "dart-decimate"\nversion = "1.2.3"\n',
  "src/main.rs": "fn main() {}\n",
  "npm/bin/cli.js": "module.exports = 1;\n",
  "assets/logo.svg": "<svg/>\n",
  LICENSE: "MIT\n",
  "README.md": "Read me\n",
  "package.json": JSON.stringify(manifest),
};

/** @param {string} root @param {Record<string, string>} files */
function write(root, files) {
  for (const [path, contents] of Object.entries(files)) {
    mkdirSync(dirname(join(root, path)), { recursive: true });
    writeFileSync(join(root, path), contents);
  }
}

/** @param {string} root @param {string[]} args */
function git(root, args) {
  const result = spawnSync(
    "git",
    ["-c", "user.name=Test", "-c", "user.email=test@example.com", ...args],
    { cwd: root, encoding: "utf8", env: cleanEnv },
  );
  assert.equal(result.status, 0, result.stderr);
}

/** A directory holding the released files, committed and tagged v1.2.3. */
function releasedRepository() {
  const root = mkdtempSync(join(tmpdir(), "dart-decimate-release-needed-"));
  after(() => rmSync(root, { recursive: true, force: true }));
  write(root, released);
  git(root, ["init", "-q"]);
  git(root, ["add", "."]);
  git(root, ["commit", "-q", "-m", "release"]);
  git(root, ["tag", "-a", "v1.2.3", "-m", "v1.2.3"]);
  return root;
}

/** @param {string} root */
function commit(root) {
  git(root, ["add", "-A"]);
  git(root, ["commit", "-q", "-m", "change"]);
}

/** @param {string} root @param {string} [base] */
async function answer(root, base = "v1.2.3") {
  const result = await runNode([releaseNeededScript, base], { cwd: root });
  assert.equal(result.status, 0, result.stderr);
  return result.stdout;
}

for (const path of [
  "Cargo.toml",
  "Cargo.lock",
  "src/main.rs",
  "npm/bin/cli.js",
  "assets/logo.svg",
  "LICENSE",
]) {
  test(`a committed change of ${path} needs a release`, async () => {
    const root = releasedRepository();
    write(root, { [path]: "changed\n" });
    commit(root);

    assert.equal(await answer(root), "true\n");
  });
}

test("a new or removed published file needs a release", async () => {
  const added = releasedRepository();
  write(added, { "src/new.rs": "// new\n" });
  const removed = releasedRepository();
  unlinkSync(join(removed, "assets/logo.svg"));
  commit(removed);

  assert.equal(await answer(added), "true\n");
  assert.equal(await answer(removed), "true\n");
});

test("changes outside the published files need no release", async () => {
  const root = releasedRepository();
  write(root, {
    "README.md": "New text\n",
    "docs/ci.md": "CI\n",
    "scripts/tool.mjs": "export {};\n",
    ".github/workflows/project.yml": "name: project\n",
  });
  commit(root);

  assert.equal(await answer(root), "false\n");
});

test("scripts and development dependencies need no release", async () => {
  const root = releasedRepository();
  write(root, {
    "package.json": JSON.stringify({
      ...manifest,
      scripts: { postinstall: manifest.scripts.postinstall, lint: "biome" },
      devDependencies: { "@types/node": "2.0.0" },
    }),
  });
  commit(root);

  assert.equal(await answer(root), "false\n");
});

test("another packageManager needs no release, because installers do not read it", async () => {
  const root = releasedRepository();
  write(root, {
    "package.json": JSON.stringify({ ...manifest, packageManager: "bun@9.9.9" }),
  });
  commit(root);

  assert.equal(await answer(root), "false\n");
});

for (const [label, change] of Object.entries({
  "a new postinstall": { scripts: { postinstall: "node other.js" } },
  "a removed postinstall": { scripts: { test: "bun test" } },
  "a new preinstall": {
    scripts: { ...manifest.scripts, preinstall: "node pre.js" },
  },
  "a new install script": {
    scripts: { ...manifest.scripts, install: "node install.js" },
  },
  "a new dependency": { dependencies: { left: "1.0.0" } },
  "another bin": { bin: { other: "npm/bin/cli.js" } },
  "other published files": { files: ["src"] },
  "another version": { version: "1.2.4" },
})) {
  test(`package.json with ${label} needs a release`, async () => {
    const root = releasedRepository();
    write(root, {
      "package.json": JSON.stringify({ ...manifest, ...change }),
    });
    commit(root);

    assert.equal(await answer(root), "true\n");
  });
}

test("an unknown base needs a release", async () => {
  assert.equal(await answer(releasedRepository(), "v9.9.9"), "true\n");
});

test("a directory without Git history needs a release", async () => {
  const root = mkdtempSync(join(tmpdir(), "dart-decimate-no-history-"));
  after(() => rmSync(root, { recursive: true, force: true }));
  write(root, released);

  assert.equal(await answer(root), "true\n");
});

test("an unreadable manifest is an error, never an answer", async () => {
  const root = releasedRepository();
  write(root, { "package.json": "{" });

  const result = await runNode([releaseNeededScript, "v1.2.3"], { cwd: root });

  assert.notEqual(result.status, 0);
  assert.equal(result.stdout, "");
});

test("the script needs a base", async () => {
  const result = await runNode([releaseNeededScript], {
    cwd: releasedRepository(),
  });

  assert.equal(result.status, 1);
  assert.equal(result.stdout, "");
  assert.match(result.stderr, /usage: release-needed.mjs <base-ref>/);
});

test("version bump accepts unchanged versions with nothing to release", async () => {
  const root = releasedRepository();
  write(root, { "README.md": "New text\n" });
  commit(root);

  const result = await runNode([versionBump, "v1.2.3"], { cwd: root });

  assert.equal(result.status, 0, result.stderr);
  assert.match(result.stdout, /version bump ok: nothing to release against v1.2.3/);
});

test("version bump rejects unchanged versions of a changed program", async () => {
  const root = releasedRepository();
  write(root, { "src/main.rs": "fn main() { todo!() }\n" });
  commit(root);

  const result = await runNode([versionBump, "v1.2.3"], { cwd: root });

  assert.equal(result.status, 1);
  assert.match(result.stderr, /Cargo.toml version must be bumped: 1.2.3 -> 1.2.3/);
});

/** @param {string} root @param {string} base */
function checkPublished(root, base) {
  const cache = mkdtempSync(join(tmpdir(), "dart-decimate-bun-cache-"));
  after(() => rmSync(cache, { recursive: true, force: true }));
  return withServer(
    (_request, response) => {
      response.writeHead(200, { "content-type": "application/json" });
      response.end(
        JSON.stringify({
          name: "dart-decimate",
          "dist-tags": { latest: "1.2.3" },
          versions: {
            "1.2.3": {
              name: "dart-decimate",
              version: "1.2.3",
              dist: { tarball: "http://127.0.0.1/dart-decimate.tgz" },
            },
          },
        }),
      );
    },
    (baseUrl) =>
      runNode([releaseVersion], {
        cwd: root,
        env: {
          ...cleanEnv,
          BASE_SHA: base,
          DART_DECIMATE_ALLOW_EXISTING_VERSION: "0",
          BUN_INSTALL_CACHE_DIR: cache,
          BUN_CONFIG_REGISTRY: `${baseUrl}/`,
        },
      }),
  );
}

test("release check accepts a published version with nothing to release", async () => {
  const root = releasedRepository();
  write(root, { "README.md": "New text\n" });
  commit(root);

  const result = await checkPublished(root, "v1.2.3");

  assert.equal(result.status, 0, result.stderr);
  assert.match(
    result.stdout,
    /release version ok: dart-decimate@1.2.3 is published and there is nothing to release against v1.2.3/,
  );
});

test("release check compares with origin/main without a base", async () => {
  const root = releasedRepository();
  git(root, ["update-ref", "refs/remotes/origin/main", "HEAD"]);
  write(root, { "README.md": "New text\n" });
  commit(root);

  const result = await checkPublished(root, "");

  assert.equal(result.status, 0, result.stderr);
  assert.match(result.stdout, /nothing to release against origin\/main/);
});

for (const [label, base] of [
  ["a changed program", "v1.2.3"],
  ["an unknown base", "v9.9.9"],
]) {
  test(`release check rejects a published version with ${label}`, async () => {
    const root = releasedRepository();
    write(root, { "src/main.rs": "fn main() { todo!() }\n" });
    commit(root);

    const result = await checkPublished(root, base);

    assert.equal(result.status, 1);
    assert.match(result.stderr, /dart-decimate@1.2.3 is already published/);
  });
}
