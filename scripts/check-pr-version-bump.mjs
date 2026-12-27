#!/usr/bin/env node

import { execFileSync } from "node:child_process";
import fs from "node:fs";
import { releaseNeeded } from "./release-needed.mjs";
import { commandOutput, gitEnv, property, releasedFromHead } from "./released-head.mjs";

const cargoVersionPattern = /^version\s*=\s*"([^"]+)"/m;
const semverPattern =
  /^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(?:-((?:0|[1-9]\d*|[A-Za-z-][0-9A-Za-z-]*)(?:\.(?:0|[1-9]\d*|[A-Za-z-][0-9A-Za-z-]*))*))?(?:\+[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?$/;
const numericIdentifierPattern = /^(0|[1-9]\d*)$/;

/** @param {string} message @returns {never} */
function exitWithError(message) {
  console.error(message);
  process.exit(1);
}

/** @param {string} baseRef @param {string} path */
function readBaseFile(baseRef, path) {
  try {
    return execFileSync("git", ["show", `${baseRef}:${path}`], {
      encoding: "utf8",
      env: gitEnv,
      stdio: ["ignore", "pipe", "pipe"],
    });
  } catch (error) {
    reportBaseFileError(error, baseRef, path);
  }
}

/** @param {unknown} error @param {string} baseRef @param {string} path @returns {never} */
function reportBaseFileError(error, baseRef, path) {
  const output = commandOutput(error).trim();
  if (output) {
    console.error(output);
  }
  exitWithError(`could not read ${path} from ${baseRef}`);
}

/** @param {string} contents @param {string} label */
function readCargoVersion(contents, label) {
  const match = contents.match(cargoVersionPattern);
  if (!match) {
    exitWithError(`${label} is missing package version`);
  }
  return match[1];
}

/** @param {string} contents @param {string} label @returns {string} */
function readPackageVersion(contents, label) {
  let pkg;
  try {
    pkg = JSON.parse(contents);
  } catch {
    exitWithError(`${label} is invalid JSON`);
  }

  const version = property(pkg, "version");
  if (typeof version !== "string" || version.length === 0) {
    exitWithError(`${label} is missing package version`);
  }
  return version;
}

/** @param {string} version @param {string} label */
function parseSemver(version, label) {
  const match = version.match(semverPattern);
  if (!match) {
    exitWithError(`${label} has invalid semver: ${version}`);
  }

  return {
    major: BigInt(match[1]),
    minor: BigInt(match[2]),
    patch: BigInt(match[3]),
    prerelease: match[4] ? match[4].split(".") : [],
  };
}

/** @template {bigint | number | string} T @param {T} left @param {T} right */
function compareNumber(left, right) {
  if (left < right) {
    return -1;
  }
  if (left > right) {
    return 1;
  }
  return 0;
}

/** @param {string} value */
function isNumericIdentifier(value) {
  return numericIdentifierPattern.test(value);
}

/** @param {string[]} left @param {string[]} right */
function comparePrerelease(left, right) {
  const presence = comparePrereleasePresence(left, right);
  if (presence !== 0 || left.length === 0) {
    return presence;
  }
  return comparePrereleaseParts(left, right);
}

/** @param {string[]} left @param {string[]} right */
function comparePrereleaseParts(left, right) {
  const length = Math.max(left.length, right.length);
  for (let index = 0; index < length; index += 1) {
    const compared = comparePrereleaseIdentifier(left[index], right[index]);
    if (compared !== 0) {
      return compared;
    }
  }

  return 0;
}

/** @param {string[]} left @param {string[]} right */
function comparePrereleasePresence(left, right) {
  return Number(left.length === 0) - Number(right.length === 0);
}

/** @param {string} left @param {string} right */
function comparePrereleaseIdentifier(left, right) {
  if (left === right) {
    return 0;
  }
  const kindComparison = compareNumber(identifierKind(left), identifierKind(right));
  if (kindComparison !== 0) {
    return kindComparison;
  }
  return comparePresentPrereleaseIdentifier(left, right);
}

/** @param {string} value */
function identifierKind(value) {
  if (value === undefined) {
    return 0;
  }
  return isNumericIdentifier(value) ? 1 : 2;
}

/** @param {string} left @param {string} right */
function comparePresentPrereleaseIdentifier(left, right) {
  if (isNumericIdentifier(left)) {
    return compareNumber(BigInt(left), BigInt(right));
  }
  return compareNumber(left, right);
}

/** @param {string} left @param {string} right @param {string} leftLabel @param {string} rightLabel */
function compareSemver(left, right, leftLabel, rightLabel) {
  const parsedLeft = parseSemver(left, leftLabel);
  const parsedRight = parseSemver(right, rightLabel);

  for (const key of /** @type {const} */ (["major", "minor", "patch"])) {
    const compared = compareNumber(parsedLeft[key], parsedRight[key]);
    if (compared !== 0) {
      return compared;
    }
  }

  return comparePrerelease(parsedLeft.prerelease, parsedRight.prerelease);
}

/** @param {string} label @param {string} current @param {string} base @param {string[]} failures */
function requireBumped(label, current, base, failures) {
  if (compareSemver(current, base, label, `base ${label}`) <= 0) {
    failures.push(`${label} version must be bumped: ${base} -> ${current}`);
  }
}

const baseRef =
  process.argv[2] ??
  process.env.BASE_SHA ??
  (process.env.GITHUB_BASE_REF ? `origin/${process.env.GITHUB_BASE_REF}` : "origin/main");
if (!baseRef) {
  exitWithError("usage: check-pr-version-bump.mjs <base-ref>");
}

const currentCargoVersion = readCargoVersion(fs.readFileSync("Cargo.toml", "utf8"), "Cargo.toml");
const currentPackageVersion = readPackageVersion(
  fs.readFileSync("package.json", "utf8"),
  "package.json",
);
if (currentCargoVersion === currentPackageVersion && releasedFromHead(currentCargoVersion)) {
  console.log(`version bump ok: v${currentCargoVersion} was released from HEAD`);
  process.exit(0);
}

const baseCargoVersion = readCargoVersion(readBaseFile(baseRef, "Cargo.toml"), "base Cargo.toml");
const basePackageVersion = readPackageVersion(
  readBaseFile(baseRef, "package.json"),
  "base package.json",
);

if (currentCargoVersion === currentPackageVersion && !releaseNeeded(baseRef)) {
  console.log(`version bump ok: nothing to release against ${baseRef}`);
  process.exit(0);
}

/** @type {string[]} */
const failures = [];
if (currentCargoVersion !== currentPackageVersion) {
  failures.push(
    `version mismatch: Cargo.toml=${currentCargoVersion} package.json=${currentPackageVersion}`,
  );
}
requireBumped("Cargo.toml", currentCargoVersion, baseCargoVersion, failures);
requireBumped("package.json", currentPackageVersion, basePackageVersion, failures);

if (failures.length > 0) {
  for (const failure of failures) {
    console.error(failure);
  }
  process.exit(1);
}

console.log(
  `version bump ok: Cargo.toml ${baseCargoVersion} -> ${currentCargoVersion}; package.json ${basePackageVersion} -> ${currentPackageVersion}`,
);
