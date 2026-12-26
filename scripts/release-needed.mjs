#!/usr/bin/env node

import { resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { installedManifestChanged, knownCommit, publishedPathsChanged } from "./released-head.mjs";

/**
 * Says if the checkout differs from `base` in anything that a release publishes. An unknown base needs a release, and a Git failure never answers "no".
 * @param {string} base
 */
export function releaseNeeded(base) {
  return !knownCommit(base) || publishedPathsChanged(base) || installedManifestChanged(base);
}

if (resolve(process.argv[1] ?? "") === fileURLToPath(import.meta.url)) {
  const base = process.argv[2];
  if (!base) {
    console.error("usage: release-needed.mjs <base-ref>");
    process.exit(1);
  }
  console.log(releaseNeeded(base));
}
