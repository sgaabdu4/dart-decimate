import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { chmodSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { delimiter, join, resolve } from "node:path";
import test, { after } from "node:test";
import { cleanEnv } from "./child-process.mjs";

const script = resolve(".github/scripts/wait_for_checks.sh");
const commit = "1".repeat(40);
// A stand-in for `gh` that gives the next answer of the asked workflow.
const gh = `#!/bin/sh
echo "$2" >> "$WORK/asked"
file="\${2#*workflows/}"
file="$WORK/\${file%%/*}"
head -n 1 "$file"
sed -i.old 1d "$file"
`;

/** @param {string[]} ci @param {string[]} project */
function wait(ci, project) {
  const work = mkdtempSync(join(tmpdir(), "dart-decimate-wait-"));
  after(() => rmSync(work, { recursive: true, force: true }));
  writeFileSync(join(work, "gh"), gh);
  chmodSync(join(work, "gh"), 0o755);
  writeFileSync(join(work, "ci.yml"), `${ci.join("\n")}\n`);
  writeFileSync(join(work, "project.yml"), `${project.join("\n")}\n`);
  writeFileSync(join(work, "asked"), "");
  const result = spawnSync("bash", [script], {
    encoding: "utf8",
    env: {
      ...cleanEnv,
      PATH: `${work}${delimiter}${cleanEnv.PATH}`,
      WORK: work,
      GITHUB_REPOSITORY: "owner/app",
      GITHUB_SHA: commit,
      CHECKS_SECONDS_BETWEEN: "0",
      CHECKS_TRIES: "3",
    },
  });
  return {
    status: result.status,
    output: result.stdout + result.stderr,
    asked: readFileSync(join(work, "asked"), "utf8").trim().split("\n"),
  };
}

const passed = "completed success";

test("the release waits until both workflows of its commit passed", () => {
  const result = wait(["no run yet", passed, passed], ["no run yet", "in_progress null", passed]);

  assert.equal(result.status, 0, result.output);
  assert.equal(result.asked.length, 6);
  for (const [index, workflow] of ["ci.yml", "project.yml"].entries()) {
    assert.ok(
      result.asked[index]?.includes(
        `workflows/${workflow}/runs?head_sha=${commit}&event=push&branch=main`,
      ),
      result.asked[index],
    );
  }
});

for (const state of [
  "completed failure",
  "completed cancelled",
  "in_progress null",
  "no run yet",
]) {
  const states = [state, state, state];
  const green = [passed, passed, passed];

  test(`the release stops when ci.yml stays ${state}`, () => {
    const result = wait(states, green);

    assert.equal(result.status, 1, result.output);
    assert.ok(result.output.includes(`ci.yml: ${state}`), result.output);
  });

  test(`the release stops when project.yml stays ${state}`, () => {
    const result = wait(green, states);

    assert.equal(result.status, 1, result.output);
    assert.ok(result.output.includes(`project.yml: ${state}`), result.output);
  });
}
