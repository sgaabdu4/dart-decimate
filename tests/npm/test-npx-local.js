#!/usr/bin/env node

const { mkdtempSync, readFileSync, rmSync } = require("node:fs");
const { tmpdir } = require("node:os");
const { join } = require("node:path");
const { spawnSync } = require("node:child_process");
const { packWithNpm, packedFilename, property } = require("./support.js");

const tempDir = mkdtempSync(join(tmpdir(), "dart-decimate-npx-"));
process.once("exit", () => rmSync(tempDir, { recursive: true, force: true }));
const npmEnv = {
  ...process.env,
  npm_config_cache: join(tempDir, "npm-cache"),
};

const pack = packWithNpm(tempDir, npmEnv);
if (pack.error) {
  process.stderr.write(`failed to execute npm: ${pack.error.message}\n`);
  process.exit("code" in pack.error && pack.error.code === "ENOENT" ? 127 : 1);
}
if (pack.status !== 0) {
  process.stderr.write(pack.stderr || "");
  process.exit(pack.status || 1);
}
const tarball = join(tempDir, packedFilename(pack.stdout));
readFileSync(tarball);

const initialize =
  '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25"}}\n';
const result = spawnSync(
  "npx",
  [
    "--yes",
    "--package",
    tarball,
    "--call",
    "dart-decimate-mcp > mcp.json && dart-decimate --help > cli.txt",
  ],
  {
    cwd: tempDir,
    input: initialize,
    encoding: "utf8",
    env: {
      ...npmEnv,
      CARGO_PROFILE_RELEASE_OPT_LEVEL: "0",
      DART_DECIMATE_SKIP_DOWNLOAD: "1",
    },
  },
);
if (result.stderr) {
  process.stderr.write(result.stderr);
}
if (result.error) {
  process.stderr.write(`failed to execute npx: ${result.error.message}\n`);
  process.exit(
    "code" in result.error && result.error.code === "ENOENT" ? 127 : 1,
  );
}
if (result.status !== 0) {
  process.exit(result.status || 1);
}
if (result.stdout !== "") {
  throw new Error("npx emitted unexpected installation output on stdout");
}
const mcpOutput = readFileSync(join(tempDir, "mcp.json"), "utf8");
if (!negotiatedProtocol(JSON.parse(mcpOutput.trim()))) {
  process.stderr.write("dart-decimate-mcp did not negotiate MCP 2025-11-25\n");
  process.exit(1);
}
process.stdout.write(mcpOutput);
const cliOutput = readFileSync(join(tempDir, "cli.txt"), "utf8");
if (!cliOutput.includes("Usage: dart-decimate")) {
  process.stderr.write(
    "dart-decimate --help did not print the expected usage\n",
  );
  process.exit(1);
}
process.stdout.write(cliOutput);

/** @param {unknown} response */
function negotiatedProtocol(response) {
  return (
    property(property(response, "result"), "protocolVersion") === "2025-11-25"
  );
}
