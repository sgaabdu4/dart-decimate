import { execFileSync } from "node:child_process";
import fs from "node:fs";

const gitEnvironmentVariables = [
  "GIT_ALTERNATE_OBJECT_DIRECTORIES",
  "GIT_COMMON_DIR",
  "GIT_CONFIG",
  "GIT_CONFIG_COUNT",
  "GIT_CONFIG_PARAMETERS",
  "GIT_DIR",
  "GIT_GRAFT_FILE",
  "GIT_IMPLICIT_WORK_TREE",
  "GIT_INDEX_FILE",
  "GIT_INDEX_VERSION",
  "GIT_NAMESPACE",
  "GIT_NO_REPLACE_OBJECTS",
  "GIT_OBJECT_DIRECTORY",
  "GIT_PREFIX",
  "GIT_QUARANTINE_PATH",
  "GIT_REPLACE_REF_BASE",
  "GIT_SHALLOW_FILE",
  "GIT_WORK_TREE",
];

function sanitizedGitEnv() {
  const env = { ...process.env };
  removeGitEnvironmentVariables(env, gitEnvironmentVariables);
  try {
    const reported = execFileSync("git", ["rev-parse", "--local-env-vars"], {
      encoding: "utf8",
      env,
      stdio: ["ignore", "pipe", "ignore"],
    });
    removeGitEnvironmentVariables(env, parseGitEnvironmentVariables(reported));
  } catch {
    // The baseline still covers Git's hook-scoped repository variables.
  }
  return env;
}

/** @param {string} output */
function parseGitEnvironmentVariables(output) {
  return output
    .split("\n")
    .map((value) => value.trim())
    .filter(Boolean);
}

/** @param {NodeJS.ProcessEnv} env @param {string[]} names */
function removeGitEnvironmentVariables(env, names) {
  for (const name of names) {
    delete env[name];
  }
}

export const gitEnv = sanitizedGitEnv();

/** @param {string[]} args */
function git(args) {
  return execFileSync("git", args, {
    encoding: "utf8",
    env: gitEnv,
    stdio: ["ignore", "pipe", "ignore"],
  }).trim();
}

// What the registry and the release archives are built from. README.md is in the npm package and left out on purpose:
// a change of only its text reaches npm with the next release.
const publishedPaths = ["Cargo.toml", "Cargo.lock", "src", "npm", "assets", "LICENSE"];
// package.json fields that only work on this repository. The install scripts are compared apart.
const repositoryFields = ["scripts", "devDependencies", "packageManager"];
// The scripts that run on the machine of a person who installs the package.
const installScripts = ["preinstall", "install", "postinstall"];

/** @param {string} base */
export function knownCommit(base) {
  try {
    git(["rev-parse", "--verify", "--quiet", `${base}^{commit}`]);
    return true;
  } catch {
    return false;
  }
}

/** @param {string} base */
export function publishedPathsChanged(base) {
  return (
    git(["diff", "--name-only", "--no-renames", base, "--", ...publishedPaths]) !== "" ||
    git(["ls-files", "--others", "--exclude-standard", "--", ...publishedPaths]) !== ""
  );
}

/** package.json as an installer sees it: without the package manager of this repository, its development dependencies and its own scripts. @param {string} contents */
function installedManifest(contents) {
  const pkg = JSON.parse(contents);
  const scripts = property(pkg, "scripts");
  return JSON.stringify([
    Object.entries(pkg).filter(([key]) => !repositoryFields.includes(key)),
    installScripts.map((name) => property(scripts, name)),
  ]);
}

/** @param {string} base */
export function installedManifestChanged(base) {
  return (
    installedManifest(git(["show", `${base}:package.json`])) !==
    installedManifest(fs.readFileSync("package.json", "utf8"))
  );
}

/** Mirrors release.yml, which accepts an existing version when its tag points at HEAD. @param {string} version */
export function releasedFromHead(version) {
  try {
    return (
      git(["rev-parse", "--verify", "--quiet", `refs/tags/v${version}^{commit}`]) ===
        git(["rev-parse", "HEAD"]) && git(["status", "--porcelain", "--untracked-files=no"]) === ""
    );
  } catch {
    return false;
  }
}

/** @param {unknown} value @param {string} key @returns {unknown} */
export function property(value, key) {
  return typeof value === "object" && value !== null
    ? new Map(Object.entries(value)).get(key)
    : undefined;
}

/** @param {unknown} error */
export function commandOutput(error) {
  return `${property(error, "stdout") ?? ""}\n${property(error, "stderr") ?? ""}`;
}
