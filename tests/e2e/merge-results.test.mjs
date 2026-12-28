import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import test, { after } from "node:test";
import { fileURLToPath } from "node:url";

import { findResults, summarize } from "./merge-results.mjs";

const work = mkdtempSync(path.join(tmpdir(), "vodscribe-merge-test-"));
after(() => rmSync(work, { recursive: true, force: true }));

const ok = (name, seconds = 60) => ({ name, ok: true, seconds });

test("a run with failures and a flaky pass", () => {
  const shards = [
    { label: "e2e-a-1", results: [ok("one"), { name: "two", ok: false, error: "boom", seconds: 5 }] },
    { label: "e2e-a-2", results: [{ ...ok("three"), flaky: true, attempts: 2, firstError: "focus" }, ok("four")] },
  ];
  const { lines, ok: passed } = summarize(shards, 2);
  assert.equal(passed, false);
  assert.equal(lines[0], "e2e: 2 of 4 passed, 1 flaky, in 2 shards");
  assert.ok(lines.includes("  FAIL two [e2e-a-1] (5 s): boom"));
  assert.ok(lines.includes("  flaky three [e2e-a-2] (60 s): failed first: focus"));
});

test("all passing, with every shard there", () => {
  const { lines, ok: passed } = summarize([{ label: "s", results: [ok("one")] }], 1);
  assert.equal(passed, true);
  assert.equal(lines[0], "e2e: 1 of 1 passed, in 1 shard");
});

test("a skipped scenario isn't counted as passed, and is named with why", () => {
  const skipped = { ...ok("drag-out", 0), skipped: "needs Accessibility" };
  const { lines, ok: passed } = summarize([{ label: "mac-1", results: [ok("one"), skipped] }], 1);
  assert.equal(passed, true);
  assert.equal(lines[0], "e2e: 1 of 2 passed, 1 skipped, in 1 shard");
  assert.ok(lines.includes("  skip drag-out [mac-1]: needs Accessibility"));
});

test("a pass with steps left out is counted apart, and says which", () => {
  const leftOut = ["the drop: no GTK 3", "the portal: none"];
  const { lines, ok } = summarize([
    {
      label: "linux-1",
      results: [
        { name: "a", ok: true, seconds: 5 },
        { name: "part", ok: true, seconds: 7, leftOut },
        { name: "late", ok: true, seconds: 9, flaky: true, firstError: "late", leftOut: ["the portal: none"] },
      ],
    },
  ]);
  assert.equal(ok, true);
  assert.match(lines[0], /^e2e: 1 of 3 passed, 1 flaky, 1 in part, in 1 shard$/);
  assert.ok(lines.includes("  part part [linux-1] (7 s): left out: the drop: no GTK 3; the portal: none"));
  assert.ok(lines.includes("  flaky late [linux-1] (9 s): failed first: late; left out: the portal: none"));
});

test("a missing shard fails the run, and so does none at all", () => {
  assert.equal(summarize([{ label: "s", results: [ok("one")] }], 2).ok, false);
  assert.equal(summarize([], 0).ok, false);
});

test("findResults reads a folder of shard folders", () => {
  const dir = mkdtempSync(path.join(work, "folders-"));
  for (const name of ["b-2", "a-1"]) {
    mkdirSync(path.join(dir, name));
    writeFileSync(path.join(dir, name, "results.json"), "[]");
  }
  mkdirSync(path.join(dir, "empty"));
  const file = (name) => path.join(dir, name, "results.json");
  const both = ["a-1", "b-2"].map((label) => ({ label, file: file(label) }));
  assert.deepEqual(findResults([dir]), both);
  // A shard's own folder, and its results.json itself.
  assert.deepEqual(findResults([path.join(dir, "b-2"), file("a-1")]), both.toReversed());
});

test("a shard that ran no scenario fails the run", () => {
  const { lines, ok: passed } = summarize([
    { label: "a", results: [ok("one")] },
    { label: "b", results: [] },
  ]);
  assert.equal(passed, false);
  assert.ok(lines.includes("  FAIL b: it ran no scenario"));
});

/** Runs the program as CI does, over shards' folders ({ label: results }): { code, said, page }. */
function merged(shards, ...args) {
  const dir = mkdtempSync(path.join(work, "run-"));
  for (const [label, results] of Object.entries(shards)) {
    mkdirSync(path.join(dir, "results", label), { recursive: true });
    writeFileSync(path.join(dir, "results", label, "results.json"), JSON.stringify(results));
  }
  const page = path.join(dir, "page.md");
  writeFileSync(page, "above\n");
  const program = fileURLToPath(new URL("./merge-results.mjs", import.meta.url));
  const done = spawnSync(process.execPath, [program, ...args, path.join(dir, "results")], {
    encoding: "utf8",
    env: { ...process.env, GITHUB_STEP_SUMMARY: page },
  });
  return { code: done.status, said: `${done.stdout}${done.stderr}`, page: readFileSync(page, "utf8") };
}

test("run as CI runs it: every shard there and passing is a pass, on the run's page too", () => {
  const { code, said, page } = merged({ "e2e-1": [ok("one")], "e2e-2": [ok("two")] }, "--expect", "2");
  assert.equal(code, 0, said);
  assert.match(said, /^e2e: 2 of 2 passed, in 2 shards\n {2}ok {3}e2e-1: 1 scenarios, 1 min\n/);
  assert.equal(page, `above\n\`\`\`\n${said}\`\`\`\n`);
});

test("run as CI runs it: a shard missing, or a scenario failed, is a failure", () => {
  const missing = merged({ "e2e-1": [ok("one")], "e2e-2": [ok("two")] }, "--expect", "3");
  assert.equal(missing.code, 1);
  assert.match(missing.said, /^ {2}FAIL 2 of 3 shards reported \(one crashed or was cancelled/m);
  const failed = merged(
    { "e2e-1": [ok("one"), { name: "two", ok: false, error: "boom", seconds: 5 }] },
    "--expect",
    "1",
  );
  assert.equal(failed.code, 1);
  assert.match(failed.said, /^ {2}FAIL e2e-1: 2 scenarios, 1 min, 1 failed\n {2}FAIL two \[e2e-1\] \(5 s\): boom$/m);
});

test("an --expect that isn't a number is refused, not taken for none", () => {
  const { code, said } = merged({ "e2e-1": [ok("one")] }, "--expect", "two");
  assert.notEqual(code, 0);
  assert.match(said, /--expect two: how many shards/);
});
