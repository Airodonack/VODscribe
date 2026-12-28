// Comparing and judging runs' timings (perf-compare.mjs), run as it is on
// perf.json files made here: its words and its exit code.

import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { after, test } from "node:test";
import { fileURLToPath } from "node:url";

const work = mkdtempSync(path.join(tmpdir(), "vodscribe-perf-compare-test-"));
after(() => rmSync(work, { recursive: true, force: true }));

let files = 0;
const json = (value) => {
  const file = path.join(work, `${++files}.json`);
  writeFileSync(file, JSON.stringify(value));
  return file;
};
const step = (...runs) => {
  const sorted = [...runs].sort((a, b) => a - b);
  return { median: sorted[Math.floor(sorted.length / 2)], least: sorted[0], most: sorted.at(-1), runs };
};
/** A run's perf.json with these scenarios. */
const perf = (scenarios) => json({ repeat: 3, on: { platform: "linux 6.12" }, scenarios });
const budgets = json({
  linux: { machine: "a test computer", scenarios: { "perf-player": { seek: { budget: 190 }, open: { budget: 200 } } } },
});

/** Runs perf-compare.mjs: { code, said }. */
function compare(...args) {
  const program = fileURLToPath(new URL("./perf-compare.mjs", import.meta.url));
  const env = { ...process.env };
  delete env.E2E_BUDGET_SCALE;
  const done = spawnSync(process.execPath, [program, ...args], { encoding: "utf8", env });
  return { code: done.status, said: `${done.stdout}${done.stderr}` };
}

test("budgets kept: exit 0, and a budget with no number named", () => {
  const run = perf({ "perf-player": { runs: 3, failed: 0, timings: { seek: step(180, 170, 175) } } });
  const { code, said } = compare(run, "--budgets", budgets);
  assert.equal(code, 0, said);
  assert.match(said, /budgets: 1 of 1 within$/m);
  assert.match(said, /a budget, and no number: perf-player: open$/m);
});

test("a step over its budget in every run: exit 1, with its median", () => {
  const timings = { seek: step(900, 880, 910), open: step(100, 90, 95) };
  const run = perf({ "perf-player": { runs: 3, failed: 3, overBudget: 3, timings } });
  const { code, said } = compare(run, "--budgets", budgets);
  assert.equal(code, 1, said);
  assert.match(said, /perf-player +seek +900 ms +190 ms +OVER/);
  assert.match(said, /budgets: 1 of 2 within, 1 over$/m);
  assert.doesNotMatch(said, /FAILED/);
  assert.equal(compare(run, "--budgets", budgets, "--scale", "5").code, 0, "within five times the budgets");
});

test("a budgeted scenario with failed runs isn't a run within its budgets", () => {
  // As run.mjs leaves it: the runs that failed for anything else have no numbers.
  const all = compare(perf({ "perf-player": { runs: 3, failed: 3, timings: {} } }), "--budgets", budgets);
  assert.equal(all.code, 1, all.said);
  assert.match(all.said, /FAILED, not timed: perf-player \(3 of 3 runs\)/);
  const timings = { seek: step(120), open: step(100) };
  const two = compare(perf({ "perf-player": { runs: 3, failed: 2, timings } }), "--budgets", budgets);
  assert.equal(two.code, 1, two.said);
  // One with no budgets of its own is no matter of theirs.
  const other = { clip: { runs: 1, failed: 1, timings: {} }, "perf-player": { runs: 1, failed: 0, timings } };
  assert.equal(compare(perf(other), "--budgets", budgets).code, 0);
});

test("two runs: slower beyond the spread is worse, and so is a scenario that fails now", () => {
  const before = perf({ clip: { runs: 3, failed: 0, timings: { made: step(100, 105, 98) } } });
  const same = perf({ clip: { runs: 3, failed: 0, timings: { made: step(104, 99, 110) } } });
  assert.equal(compare(before, same).code, 0);
  const slower = perf({ clip: { runs: 3, failed: 0, timings: { made: step(200, 205, 198) } } });
  const { code, said } = compare(before, slower);
  assert.equal(code, 1, said);
  assert.match(said, /clip +made .* \+100% +WORSE/);
  const failed = compare(before, perf({ clip: { runs: 3, failed: 3, timings: {} } }));
  assert.equal(failed.code, 1, failed.said);
  assert.match(failed.said, /only before: clip: made\nFAILED, not timed: clip \(3 of 3 runs\)/);
});

test("a threshold or a scale that isn't a number is refused", () => {
  const before = perf({ clip: { runs: 1, failed: 0, timings: { made: step(100) } } });
  const after = perf({ clip: { runs: 1, failed: 0, timings: { made: step(500) } } });
  assert.match(compare(before, after, "--threshold", "10%").said, /--threshold 10%: a number above 0/);
  const over = perf({ "perf-player": { runs: 1, failed: 1, overBudget: 1, timings: { seek: step(900) } } });
  assert.match(compare(over, "--budgets", budgets, "--scale", "1,5").said, /--scale 1,5: a number above 0/);
  assert.notEqual(compare(before, after, "--threshold", "10%").code, 0);
  assert.notEqual(compare(over, "--budgets", budgets, "--scale", "1,5").code, 0);
});
