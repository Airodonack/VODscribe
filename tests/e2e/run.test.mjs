// The runner itself (run.mjs), run as it is on scenarios of the test's own
// and a stand-in driver: a copy of the harness, whose lib/drivers.mjs drives
// no app. What a scenario did to it is told through `globalThis.fake`, since
// the runner, the scenarios and the driver share a process.

import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { chmodSync, cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { after, describe, test } from "node:test";
import { fileURLToPath } from "node:url";

import { loadBudgets } from "./lib/budgets.mjs";
import { pinned } from "./lib/ownTools.mjs";

const here = path.dirname(fileURLToPath(import.meta.url));
const work = mkdtempSync(path.join(tmpdir(), "vodscribe-run-test-"));
after(() => rmSync(work, { recursive: true, force: true }));

const DRIVER = `
import { writeFileSync } from "node:fs";
import path from "node:path";
const fake = (globalThis.fake = { end: null, core: null });
export const cores = () => (fake.core ? [fake.core] : []);
export const describeCore = (name) => name + " (from vodscribe)";
export class SessionLost extends Error {}
export async function webdriver() {
  // What the real one started is ended as the process exits.
  process.once("exit", () => writeFileSync(path.join(process.env.E2E_OUT, "ended"), ""));
  return {
    // A page with everything there and nothing wrong.
    run: async (body) => {
      // The failure's dump (lib/dump.mjs): no answer.
      if (body.includes("e2e_player_state")) return null;
      if (body.includes(".error-text")) return body.includes("join(") ? "" : [];
      return /innerText\\.trim|readyState/.test(body) && !body.includes("getEntries") ? true : null;
    },
    screenshot: async () => null,
    focus: async () => {},
    resize: async () => {},
    close: async () => {
      const { end } = fake;
      fake.end = null;
      return end;
    },
    proc: { pid: null },
  };
}
`;

/**
 * Runs run.mjs on `scenarios` (name: the body of its `run(app, ctx)`, or
 * { file } for the whole file), with `ledger` as flaky.json. Returns its
 * exit code, output, and E2E_OUT's results.json.
 */
function run(scenarios, { args = [], ledger = {}, env = {}, out = mkdtempSync(path.join(work, "out-")) } = {}) {
  const root = mkdtempSync(path.join(work, "tree-"));
  const e2e = path.join(root, "tests", "e2e");
  mkdirSync(path.join(e2e, "scenarios"), { recursive: true });
  cpSync(path.join(here, "lib"), path.join(e2e, "lib"), { recursive: true });
  cpSync(path.join(here, "run.mjs"), path.join(e2e, "run.mjs"));
  cpSync(path.join(here, "budgets.json"), path.join(e2e, "budgets.json"));
  const media = path.join("apps", "desktop", "src", "lib", "media.ts");
  const deps = path.join("crates", "core", "src", "deps.rs");
  for (const file of [media, deps]) cpSync(path.join(here, "..", "..", file), path.join(root, file));
  writeFileSync(path.join(e2e, "lib", "drivers.mjs"), DRIVER);
  writeFileSync(path.join(e2e, "flaky.json"), JSON.stringify(ledger));
  for (const [name, body] of Object.entries(scenarios))
    writeFileSync(
      path.join(e2e, "scenarios", `${name}.mjs`),
      typeof body === "string"
        ? `export default { name: "${name}", async run(app, ctx) { const { fake } = globalThis; ${body} } };\n`
        : body.file,
    );
  const done = spawnSync(process.execPath, [path.join(e2e, "run.mjs"), process.execPath, ...args], {
    encoding: "utf8",
    env: {
      PATH: process.env.PATH,
      HOME: path.join(work, "home"),
      XDG_DATA_HOME: path.join(work, "data"),
      E2E_RESET_DATA: "1",
      E2E_OUT: out,
      ...env,
    },
  });
  const file = path.join(out, "results.json");
  return {
    code: done.status,
    said: `${done.stdout}${done.stderr}`,
    out,
    results: existsSync(file) ? JSON.parse(readFileSync(file, "utf8")) : null,
  };
}

describe("the runner", { skip: process.platform !== "linux" }, () => {
  test("scenarios that hold pass, and the run with them", () => {
    const { code, said, results } = run({ one: "", two: `ctx.skip("not here")` });
    assert.equal(code, 0, said);
    assert.deepEqual(
      results.map((r) => [r.name, r.ok, r.skipped, "badEnds" in r]),
      [
        ["one", true, undefined, false],
        ["two", true, "not here", false],
      ],
    );
  });

  test("a scenario that leaves steps out goes on, and passes in part", () => {
    const { code, said, results } = run(
      {
        part: `ctx.leftOut("the drop: no GTK 3"); ctx.leftOut("the portal: none");`,
        // Retried, it's counted once: as flaky.
        retried: `if (!fake.again) { fake.again = true; throw new Error("the drop came late"); }
          ctx.leftOut("the portal: none");`,
        skips: `ctx.leftOut("the drop: no GTK 3"); ctx.skip("not here");`,
        whole: "",
      },
      { ledger: { retried: { on: "linux", says: "the drop came late", why: "a test's" } } },
    );
    assert.equal(code, 0, said);
    assert.deepEqual(
      results.map((r) => [r.name, r.ok, r.flaky, r.leftOut]),
      [
        ["part", true, undefined, ["the drop: no GTK 3", "the portal: none"]],
        ["retried", true, true, ["the portal: none"]],
        ["skips", true, undefined, ["the drop: no GTK 3"]],
        ["whole", true, undefined, undefined],
      ],
    );
    assert.match(said, /^e2e: \d of 4 passed, 1 flaky, (?:\d skipped, )?1 in part$/m);
    assert.match(said, /^ {2}part part \(\d+ s\): left out: the drop: no GTK 3; the portal: none$/m);
    assert.match(said, /^ {2}flaky retried \(\d+ s\): failed first: the drop came late; left out: the portal: none$/m);
    assert.match(said, /^ {2}ok {3}whole \(\d+ s\)$/m);
  });

  test("an app that had to be killed fails its scenario, whatever that checked", () => {
    const hung = "the app (pid 7) still ran 5 s after its session closed: killed";
    const { code, said, results } = run({
      // At its end, at a restart half way, and one that skips.
      end: `fake.end = "${hung}";`,
      restart: `fake.end = "${hung}"; await ctx.restart();`,
      skips: `fake.end = "${hung}"; ctx.skip("not here");`,
    });
    assert.equal(code, 1, said);
    assert.deepEqual(
      results.map((r) => [r.name, r.ok, r.error, r.badEnds, r.skipped]),
      ["end", "restart", "skips"].map((name) => [name, false, hung, [hung], undefined]),
    );
    assert.match(said, /e2e: 0 of 3 passed/);
    assert.match(said, /FAIL end \(\d+ s\): the app \(pid 7\) still ran/);
  });

  test("a crash that left a core fails the scenario it was in, and that one alone", () => {
    const { code, results } = run({ a: `fake.core = "core.4711";`, b: "" });
    assert.equal(code, 1);
    assert.deepEqual(
      results.map((r) => [r.ok, r.error]),
      [
        [false, "a crash left core.4711 (from vodscribe)"],
        [true, undefined],
      ],
    );
  });

  test("a scenario that doesn't load fails alone: the others run, and the results are written", () => {
    const { code, said, results } = run({
      a: "",
      b: {
        file: `import { nothing } from "../lib/data.mjs";\nexport default { name: "b", async run() { nothing(); } };\n`,
      },
      c: "",
    });
    assert.equal(code, 1, said);
    assert.deepEqual(
      results.map((r) => [r.name, r.ok]),
      [
        ["a", true],
        ["b", false],
        ["c", true],
      ],
    );
    assert.match(results[1].error, /does not provide an export named 'nothing'/);
  });

  test("a run cut off leaves no results, not the last run's", () => {
    const { code, out, results } = run({ a: "" });
    assert.deepEqual([code, results.length, existsSync(path.join(out, "perf.json"))], [0, 1, true]);
    const cut = run({ a: "process.exit(9);" }, { out });
    assert.deepEqual([cut.code, cut.results, existsSync(path.join(out, "perf.json"))], [9, null, false]);
  });

  test("a step over its budget fails its scenario, and its numbers are kept", () => {
    const { code, out, results } = run({
      "perf-page": {
        file: `import { loadBudgets, Measures } from "../lib/budgets.mjs";
          export default { name: "perf-page", async run(app, ctx) {
            const measures = new Measures(ctx, "perf-page");
            for (const step of Object.keys(loadBudgets().linux.scenarios["perf-page"])) measures.add(step, 99999, 0, 1);
            measures.check();
          } };`,
      },
      other: `ctx.timing("a step", 5, 0, 1); throw new Error("no clip");`,
    });
    assert.equal(code, 1);
    assert.deepEqual(
      results.map((r) => [r.name, r.ok, r.overBudget]),
      [
        ["other", false, undefined],
        ["perf-page", false, true],
      ],
    );
    const { scenarios } = JSON.parse(readFileSync(path.join(out, "perf.json"), "utf8"));
    assert.deepEqual(scenarios.other.timings, {});
    const { runs, failed, overBudget, timings } = scenarios["perf-page"];
    assert.deepEqual([runs, failed, overBudget], [1, 1, 1]);
    for (const step of Object.keys(loadBudgets().linux.scenarios["perf-page"]))
      assert.equal(timings[step]?.median, 99999, step);
  });

  test("a failure the ledger names gets a second try, and no other does", () => {
    const ledger = { a: { on: "linux", says: "fetch failed", why: "the network" } };
    // How it goes the first time, then the second.
    const twice = (first, second = "") => ({
      a: `fake.runs = (fake.runs ?? 0) + 1; if (fake.runs === 1) { ${first} } ${second}`,
    });
    const of = ({ code, results: [r] }) => [code, r.ok, r.error, r.flaky, r.attempts, r.firstError];
    const known = `throw new Error("POST /session: fetch failed");`;
    const said = "POST /session: fetch failed";
    assert.deepEqual(of(run(twice(known), { ledger })), [0, true, undefined, true, 2, said]);
    assert.deepEqual(of(run(twice(known, `throw new Error("no clip")`), { ledger })), [
      1,
      false,
      "no clip",
      undefined,
      2,
      said,
    ]);
    // Another failure, or the same one with a crash beside it: once.
    const other = run(twice(`throw new Error("no clip")`), { ledger });
    assert.deepEqual(of(other), [1, false, "no clip", undefined, undefined, undefined]);
    const crashed = run(twice(`fake.core = "core.1"; ${known}`), { ledger });
    assert.deepEqual(of(crashed), [1, false, said, undefined, undefined, undefined]);
    // Failed, then not run: a failure, not a flake.
    assert.deepEqual(of(run(twice(known, `ctx.skip("not here")`), { ledger })), [
      1,
      false,
      said,
      undefined,
      2,
      undefined,
    ]);
  });

  test("a stand-in a killed run left for a tool is gone before anything runs", () => {
    const bin = path.join(work, "data", "app.vodscribe", "bin");
    mkdirSync(bin, { recursive: true });
    writeFileSync(path.join(bin, "ffmpeg"), "#!/bin/sh\nexit 1\n");
    writeFileSync(path.join(bin, "ffmpeg.e2e-real"), "the real one");
    // (The one pinned: another build would go too, lib/ownTools.mjs.)
    writeFileSync(path.join(bin, "ffmpeg.json"), JSON.stringify({ sha256: pinned("ffmpeg"), size: 12 }));
    const { said } = run({ a: "" });
    assert.match(said, /preflight: put the real ffmpeg back over a test's stand-in/);
    assert.equal(readFileSync(path.join(bin, "ffmpeg"), "utf8"), "the real one");
    rmSync(bin, { recursive: true });
  });

  test("an ffmpeg kept from before its pin moved is gone before anything runs, and a run without the one pinned fails where that's asked", () => {
    const bin = path.join(work, "data", "app.vodscribe", "bin");
    const older = () => {
      mkdirSync(bin, { recursive: true });
      writeFileSync(path.join(bin, "ffmpeg"), "x".repeat(2 << 20));
      writeFileSync(
        path.join(bin, "ffmpeg.json"),
        JSON.stringify({ sha256: "0".repeat(64), size: 2 << 20, version: "0.7.5" }),
      );
    };
    older();
    const env = { E2E_PINNED_FFMPEG: "1" };
    const gone = `if (process.getBuiltinModule("node:fs").existsSync(${JSON.stringify(path.join(bin, "ffmpeg"))})) throw new Error("kept");`;
    const noTool = run({ a: gone }, { env });
    assert.match(noTool.said, /preflight: deleted the ffmpeg in/);
    assert.deepEqual([noTool.code, noTool.results[0].ok], [1, true], noTool.said);
    assert.match(noTool.said, /didn't run with the ffmpeg pinned in deps\.rs/);
    // The app's setup downloads the one pinned, in the run.
    const setsUp = `const fs = process.getBuiltinModule("node:fs");
      const { pinned } = await import("../lib/ownTools.mjs");
      fs.writeFileSync(${JSON.stringify(path.join(bin, "ffmpeg"))}, "new");
      fs.writeFileSync(${JSON.stringify(path.join(bin, "ffmpeg.json"))}, JSON.stringify({ sha256: pinned("ffmpeg"), size: 3 }));`;
    const had = run({ a: setsUp }, { env });
    assert.equal(had.code, 0, had.said);
    assert.match(had.said, /^ {2}ffmpeg: the one pinned$/m);
    // One of another build in any scenario is what the run says.
    older();
    const other = run(
      { a: setsUp, b: `process.getBuiltinModule("node:fs").rmSync(${JSON.stringify(path.join(bin, "ffmpeg.json"))});` },
      { env },
    );
    assert.match(other.said, /^ {2}ffmpeg: another build than the one pinned$/m);
    assert.equal(other.code, 1);
    rmSync(bin, { recursive: true });
  });

  test("what a scenario left the file host serving isn't there for the next", () => {
    const asks = `const at = process.env.VODSCRIBE_ANNOTATIONS_URL;
      const { serveFiles } = await import("../lib/fileHost.mjs");`;
    const { results } = run({
      a: `${asks} serveFiles(() => ({ status: 200 })); throw new Error("failed first");`,
      b: `${asks} await fetch(at).then(() => { throw new Error("answered by the one before"); }, () => {});`,
      c: `${asks} serveFiles(() => undefined); const { status } = await fetch(at);
        if (status !== 500) throw new Error("status " + status);`,
      d: "",
    });
    assert.deepEqual(
      results.map((r) => r.error?.replace(/failed: .*/, "failed")),
      ["failed first", undefined, "the file host's answer to GET / failed", undefined],
    );
  });

  /** For --parallel's `env`: stand-ins for what gives a worker its bus and its display, each running what it's given. */
  function forWorkers() {
    const bin = path.join(work, "bin");
    mkdirSync(bin, { recursive: true });
    for (const [name, script] of [
      ["dbus-run-session", 'shift; exec "$@"'],
      ["xvfb-run", 'shift 4; exec "$@"'],
      ["openbox", "exit 0"],
    ]) {
      writeFileSync(path.join(bin, name), `#!/bin/sh\n${script}\n`);
      chmodSync(path.join(bin, name), 0o755);
    }
    return { PATH: `${bin}:${process.env.PATH}` };
  }

  test("what workers say of their files names them where the run leaves them", () => {
    const leaves = `const { writeFileSync } = await import("node:fs");
      const file = process.env.E2E_OUT + "/core.4711"; writeFileSync(file, "a core"); fake.core = file;`;
    const { code, said, out, results } = run(
      { a: leaves, b: `throw new Error("no")` },
      { args: ["--parallel", "2"], env: forWorkers() },
    );
    assert.equal(code, 1, said);
    assert.ok(results, said);
    assert.equal(results[0].error, `a crash left ${out}/core.4711 (from vodscribe)`);
    assert.match(said, new RegExp(`^\\[w2\\]   page: ${out}/b\\.txt$`, "m"));
    for (const [file] of said.matchAll(new RegExp(`${out}/[\\w./-]*\\w`, "g"))) assert.ok(existsSync(file), file);
  });

  test("a worker that's killed fails its scenarios, and what it left isn't waited for", () => {
    const dies = `const { spawn } = await import("node:child_process");
      spawn("sleep", ["60"], { stdio: "inherit" }); process.kill(process.pid, "SIGKILL"); await new Promise(() => {});`;
    const begun = Date.now();
    const { code, results } = run({ a: dies, b: "" }, { args: ["--parallel", "2"], env: forWorkers() });
    assert.ok(Date.now() - begun < 50_000, `ended after ${Date.now() - begun} ms`);
    assert.equal(code, 1);
    assert.deepEqual(
      results.map((r) => r.error),
      ["worker 1 left no result for it (exit SIGKILL)", undefined],
    );
  });

  test("a run told to end ends what it started", () => {
    for (const signal of ["SIGTERM", "SIGINT"]) {
      const { code, out } = run({
        a: `process.kill(process.pid, "${signal}"); await new Promise(() => setInterval(() => {}, 1000));`,
      });
      assert.equal(code, 130, signal);
      assert.ok(existsSync(path.join(out, "ended")), `${signal}: the driver was left`);
    }
  });

  test("a scenario that failed keeps its own words, the bad end beside them", () => {
    const { results } = run({ a: `fake.end = "the app hung"; throw new Error("no clip");` });
    assert.deepEqual([results[0].error, results[0].badEnds], ["no clip", ["the app hung"]]);
  });
});
