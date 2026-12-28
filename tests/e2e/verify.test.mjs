// verify.mjs: its own parts (checkpoints paired with expectations, the
// model's answer read, the model picked from OpenRouter's list, the summary
// line), then the command itself on small runs, judged by an agent's file or
// by a server here in OpenRouter's place. Nothing here asks OpenRouter.

import { execFile, execFileSync, spawnSync } from "node:child_process";
import assert from "node:assert/strict";
import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  readdirSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from "node:fs";
import { createServer } from "node:http";
import os from "node:os";
import path from "node:path";
import { test } from "node:test";
import { fileURLToPath, pathToFileURL } from "node:url";

import { checkpointsOf, jpeg } from "./contact-sheet.mjs";
import { ANSWER_FORMAT, RUBRIC, messages, pair, parseVerdict, pickModel, summary } from "./verify.mjs";

const run = (name, list) => ({
  name,
  dir: `/out/${name}`,
  list: list.map(([scenario, label], i) => ({ file: `${i + 1}-${scenario}-${label}.png`, scenario, label })),
});

test("a run's index names only pictures in its own checkpoints folder", () => {
  // An out dir can come back from a runner: a name in its index that leads
  // elsewhere would have put any picture on this computer in the sheet,
  // and sent it to the model.
  const dir = mkdtempSync(path.join(os.tmpdir(), "verify-index-"));
  try {
    mkdirSync(path.join(dir, "checkpoints"));
    const entry = (file) => ({ file, scenario: "s", label: "l" });
    const files = ["01-s-l.png", "../../secret.png", "/etc/secret.png", "sub/02-s-l.png", "..", ".", "", 3];
    writeFileSync(path.join(dir, "checkpoints", "index.json"), JSON.stringify(files.map(entry)));
    const { list, refused } = checkpointsOf(dir);
    assert.deepEqual(
      list.map((c) => c.file),
      ["01-s-l.png"],
    );
    assert.equal(refused.length, files.length - 1);
    assert.match(refused[0], /secret\.png/);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("checkpoints with an expectation are judged, the rest listed", () => {
  const runs = [
    run("a", [
      ["settings", "settings"],
      ["settings", "settings-dark"],
      ["clip", "clip-bar"],
    ]),
  ];
  const expects = { settings: { settings: "The dialog.", "settings-help": "Help." } };
  const { judged, unpaired, missing } = pair(runs, expects);
  assert.deepEqual(judged, [
    {
      run: "a",
      scenario: "settings",
      label: "settings",
      file: path.join("/out/a", "checkpoints", "1-settings-settings.png"),
      expectation: "The dialog.",
    },
  ]);
  assert.deepEqual(
    unpaired.map((u) => `${u.scenario}/${u.label}`),
    ["settings/settings-dark", "clip/clip-bar"],
  );
  // settings ran without its Help checkpoint: said, so a renamed label isn't silently unjudged.
  assert.deepEqual(missing, [{ run: "a", scenario: "settings", label: "settings-help" }]);
});

test("each run's checkpoints are paired; --only keeps those scenarios", () => {
  const runs = [
    run("a", [["search", "search-or"]]),
    run("b", [
      ["search", "search-or"],
      ["edits", "edit-view"],
    ]),
  ];
  const expects = { search: { "search-or": "Chips." }, edits: { "edit-clip-bar": "A pill." } };
  const all = pair(runs, expects);
  assert.deepEqual(
    all.judged.map((j) => j.run),
    ["a", "b"],
  );
  assert.deepEqual(
    all.missing.map((m) => `${m.run}:${m.label}`),
    ["b:edit-clip-bar"],
  );
  const only = pair(runs, expects, ["edits"]);
  assert.equal(only.judged.length, 0);
  assert.deepEqual(
    only.unpaired.map((u) => u.label),
    ["edit-view"],
  );
  // A scenario that didn't run isn't missing its expectations.
  assert.deepEqual(pair([run("c", [["clip", "clip-bar"]])], expects).missing, []);
});

test("an answer is read with or without a fence and around prose", () => {
  const want = { verdict: "pass", reason: "The chips show.", concerns: [] };
  assert.deepEqual(parseVerdict('{"verdict":"pass","reason":"The chips show.","concerns":[]}'), want);
  assert.deepEqual(
    parseVerdict('```json\n{"verdict": "pass", "reason": "The chips show.", "concerns": []}\n```'),
    want,
  );
  assert.deepEqual(parseVerdict('Here it is: {"verdict":"PASS","reason":" The chips show. "} Done.'), want);
  assert.deepEqual(parseVerdict('{"verdict":"fail","reason":"No OR.","concerns":["text cut off", ""]}'), {
    verdict: "fail",
    reason: "No OR.",
    concerns: ["text cut off"],
  });
});

test("an answer of the wrong shape is refused", () => {
  assert.throws(() => parseVerdict("It looks fine."), /no JSON object/);
  assert.throws(() => parseVerdict('{"verdict":"maybe","reason":"x"}'), /verdict/);
  assert.throws(() => parseVerdict('{"verdict":"pass"}'), /no reason/);
  assert.throws(() => parseVerdict('{"verdict":"pass","reason":"x","concerns":"none"}'), /concerns/);
  assert.throws(() => parseVerdict('{"verdict":"pass", reason}'), SyntaxError);
});

test("the request: the rubric, then the expectation and the picture", () => {
  const [system, user] = messages("Two chips.", "QUJD");
  assert.equal(system.role, "system");
  assert.equal(system.content, RUBRIC);
  assert.match(RUBRIC, /Judge only what is visible/);
  assert.match(RUBRIC, /"unsure": the picture can't tell/);
  assert.match(RUBRIC, /"verdict": "pass" \| "fail" \| "unsure"/);
  for (const word of ["broken", "cropped", "overlapping", "unreadable", "off-theme"])
    assert.match(RUBRIC, new RegExp(word));
  assert.deepEqual(user.content, [
    { type: "text", text: "Expectation: Two chips." },
    { type: "image_url", image_url: { url: "data:image/jpeg;base64,QUJD" } },
  ]);
});

test("a prefix picks the cheapest model with it that takes pictures", () => {
  const models = [
    { id: "vendor/small-2", pricing: { prompt: "0.000002", completion: "0.00001" } },
    { id: "vendor/small-1", pricing: { prompt: "0.0000008", completion: "0.000004" } },
    {
      id: "vendor/small-text",
      pricing: { prompt: "0.0000001", completion: "0.0000001" },
      architecture: { input_modalities: ["text"] },
    },
    { id: "vendor/small-1:batch", pricing: { prompt: "0.0000004", completion: "0.000002" } },
    { id: "other/tiny", pricing: { prompt: "0", completion: "0" } },
  ];
  assert.deepEqual(pickModel("vendor/small*", models), {
    id: "vendor/small-1",
    prompt: 0.0000008,
    completion: 0.000004,
  });
  assert.equal(pickModel("vendor/small-2", models).id, "vendor/small-2");
  assert.ok(Number.isNaN(pickModel("vendor/unlisted", models).prompt));
  assert.throws(() => pickModel("nobody/*", models), /no model/);
});

test("the summary line counts verdicts and tokens", () => {
  const verdicts = [
    { verdict: "pass", tokens: { prompt: 1000, completion: 50 } },
    { verdict: "fail", tokens: { prompt: 900, completion: 40 } },
    { verdict: "unsure", tokens: null },
  ];
  assert.equal(summary(verdicts, 7), "verify: 1 pass, 1 fail, 1 unsure, 7 without expectation; ~1990 tokens");
});

test("every scenario's expectations are one or two sentences, keyed by a label", async () => {
  const dir = path.join(path.dirname(fileURLToPath(import.meta.url)), "scenarios");
  let count = 0;
  for (const file of readdirSync(dir).filter((f) => f.endsWith(".mjs"))) {
    const { default: scenario } = await import(pathToFileURL(path.join(dir, file)));
    for (const [label, text] of Object.entries(scenario.expects ?? {})) {
      count += 1;
      assert.match(label, /^[\w.-]+$/, `${file}: label ${label}`);
      assert.equal(typeof text, "string", `${file}/${label}`);
      const sentences = text.split(/(?<=[.!?])\s+(?=[A-Z])/).length;
      assert.ok(sentences <= 2, `${file}/${label}: ${sentences} sentences`);
    }
  }
  assert.ok(count >= 10, `${count} expectations`);
});

test("every checkpoint has an expectation, and every expectation a checkpoint", async () => {
  const dir = path.join(path.dirname(fileURLToPath(import.meta.url)), "scenarios");
  // Labels built as a scenario runs, that no expectation can name yet.
  const unseen = {
    // Taken where the test video's chat has messages in it: none of the sites' has.
    "platforms.mjs": ["${site}-edit-chat"],
  };
  for (const file of readdirSync(dir).filter((f) => f.endsWith(".mjs"))) {
    const own = readFileSync(path.join(dir, file), "utf8");
    // Some are made by a module in fixtures/, which takes their pictures.
    const from = [...own.matchAll(/ from "(\.\.\/fixtures\/[\w-]+\.mjs)"/g)].map((m) => path.join(dir, m[1]));
    const text = [own, ...from.map((f) => readFileSync(f, "utf8"))].join("\n");
    const calls = [...text.matchAll(/\bcheckpoint\(\s*(?:"([^"]+)"|`([^`]+)`|(\w+))\s*\)/g)];
    const { default: scenario } = await import(pathToFileURL(path.join(dir, file)));
    const expected = Object.keys(scenario.expects ?? {});
    const literal = calls.map((c) => c[1]).filter(Boolean);
    const built = calls.map((c) => c[2]).filter(Boolean);
    assert.deepEqual(
      literal.filter((label) => !expected.includes(label)),
      [],
      `${file}: no expectation`,
    );
    const fits = (template, label) =>
      new RegExp(
        `^${template
          .split(/\$\{.*?\}+/)
          .map(RegExp.escape)
          .join(".+")}$`,
      ).test(label);
    assert.deepEqual(
      built.filter((template) => !expected.some((label) => fits(template, label))),
      unseen[file] ?? [],
      `${file}: no expectation`,
    );
    // A label kept in a variable is a string elsewhere in the file (not a key, as it is in expects).
    const named = (label) => calls.some((c) => c[3]) && new RegExp(`"${RegExp.escape(label)}"(?!:)`).test(text);
    assert.deepEqual(
      expected.filter((l) => !literal.includes(l) && !built.some((template) => fits(template, l)) && !named(l)),
      [],
      `${file}: no checkpoint`,
    );
  }
});

// The agent path, through the command line: a real out dir with two pictures of
// the legend scenario (whose expectations are real), judged without a key.
const VERIFY = path.join(path.dirname(fileURLToPath(import.meta.url)), "verify.mjs");

const HERE = path.dirname(VERIFY);

/** A small PNG all of one colour. */
const png = (colour) =>
  execFileSync(
    "ffmpeg",
    ["-loglevel", "error", "-f", "lavfi", "-i", `color=c=${colour}:s=64x48`, "-frames:v", "1"].concat([
      "-c:v",
      "png",
      "-f",
      "image2pipe",
      "-",
    ]),
  );
const GRAY = png("gray");

/** An out dir's checkpoints: a gray picture of the legend scenario for each label, and the index of them. */
function take(dir, labels) {
  mkdirSync(path.join(dir, "checkpoints"), { recursive: true });
  for (const label of labels) writeFileSync(path.join(dir, "checkpoints", `${label}.png`), GRAY);
  index(
    dir,
    labels.map((label) => ({ file: `${label}.png`, scenario: "legend", label })),
  );
}

const index = (dir, entries) => writeFileSync(path.join(dir, "checkpoints", "index.json"), JSON.stringify(entries));

/** `body(root, ...dirs)` with an out dir of `labels` for each of `names`, in a folder of its own. */
async function withRuns(names, labels, body) {
  const root = mkdtempSync(path.join(os.tmpdir(), "verify-runs-"));
  try {
    const dirs = names.map((name) => path.join(root, name));
    for (const dir of dirs) take(dir, labels);
    return await body(root, ...dirs);
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
}

/** For a test that makes links: Windows lets only an administrator. */
const linked = { skip: process.platform === "win32" && "no links without rights" };

const withOutDir = (body) => withRuns(["run"], ["legend-vod", "legend-edit", "legend-other"], (_, dir) => body(dir));

/** The agent's file: `list` of { file, verdict } and what else a test says. */
function answers(root, list) {
  const file = path.join(root, "verdicts.jsonl");
  writeFileSync(file, list.map((a) => JSON.stringify({ reason: "Said so.", concerns: [], ...a })).join("\n"));
  return file;
}

const verify = (...args) =>
  spawnSync(process.execPath, [VERIFY, ...args], { encoding: "utf8", env: { ...process.env, OPENROUTER_API_KEY: "" } });

test("--manifest writes the rubric, the answer format and the pairs, and judges nothing", () =>
  withOutDir((dir) => {
    const file = path.join(dir, "manifest.json");
    const r = verify(dir, "--manifest", file);
    assert.equal(r.status, 0, r.stderr);
    assert.match(r.stdout, /2 to judge, 1 without expectation/);
    const manifest = JSON.parse(readFileSync(file, "utf8"));
    assert.equal(manifest.rubric, RUBRIC);
    assert.equal(manifest.answer, ANSWER_FORMAT);
    assert.deepEqual(
      manifest.pairs.map((p) => [p.scenario, p.label, p.file, p.outDir]),
      ["legend-vod", "legend-edit"].map((l) => ["legend", l, path.join(dir, "checkpoints", `${l}.png`), dir]),
    );
    for (const p of manifest.pairs) assert.ok(path.isAbsolute(p.file) && p.expectation.length > 20);
    // --only narrows it as it does the other paths: with none left, there's nothing to hand on.
    const none = path.join(dir, "none.json");
    assert.equal(verify(dir, "--manifest", none, "--only", "legend").status, 0);
    assert.equal(JSON.parse(readFileSync(none, "utf8")).pairs.length, 2);
    rmSync(none);
    assert.equal(verify(dir, "--manifest", none, "--only", "settings").status, 2);
    assert.ok(!existsSync(none));
  }));

test("--verdicts: a fail exits 1, an unmatched pair is unsure, the sheet lists the concerns", () =>
  withOutDir((dir) => {
    const lines = [
      { file: "legend-vod.png", verdict: "fail", reason: "The columns are missing.", concerns: ["text cut off"] },
    ];
    const verdicts = path.join(dir, "verdicts.jsonl");
    writeFileSync(verdicts, lines.map((l) => JSON.stringify(l)).join("\n") + "\n");
    const r = verify(dir, "--verdicts", verdicts);
    assert.equal(r.status, 1, r.stdout + r.stderr);
    assert.match(r.stdout, /^ {6}concern: text cut off$/m);
    assert.match(r.stdout, /^ {2}no expectation: legend\/legend-other \(run\)$/m);
    assert.match(r.stdout, /verify: 0 pass, 1 fail, 1 unsure, 1 without expectation; ~0 tokens/);
    const json = JSON.parse(readFileSync(path.join(dir, "verify.json"), "utf8"));
    assert.deepEqual(
      json.map((v) => [v.label, v.verdict, v.reason]),
      [
        ["legend-vod", "fail", "The columns are missing."],
        ["legend-edit", "unsure", "no verdict"],
      ],
    );
    const html = readFileSync(path.join(dir, "verify.html"), "utf8");
    assert.match(html, /text cut off/);
  }));

test("--verdicts matches an absolute path, passes exit 0, and refuses a line that isn't a verdict", () =>
  withOutDir((dir) => {
    const verdicts = path.join(dir, "verdicts.jsonl");
    const both = ["legend-vod", "legend-edit"].map((l, i) => ({
      file: i ? `${l}.png` : path.join(dir, "checkpoints", `${l}.png`),
      verdict: "pass",
      reason: "Fine.",
      concerns: [],
    }));
    writeFileSync(verdicts, both.map((l) => JSON.stringify(l)).join("\n"));
    const ok = verify(dir, "--verdicts", verdicts);
    assert.equal(ok.status, 0, ok.stdout + ok.stderr);
    assert.match(ok.stdout, /verify: 2 pass, 0 fail, 0 unsure/);
    writeFileSync(verdicts, '{"file":"legend-vod.png","verdict":"maybe","reason":"x"}\n');
    const bad = verify(dir, "--verdicts", verdicts);
    assert.equal(bad.status, 2);
    assert.match(bad.stderr, /line 1/);
  }));

test("the sheet: fails, then unsure, then passes, then those not judged, whatever order they were taken in", () =>
  withRuns(["a", "b"], ["legend-other", "legend-vod", "legend-edit"], (root, a, b) => {
    // Taken in the order pass, unsure, unsure, fail.
    const said = [
      { file: path.join(a, "checkpoints", "legend-vod.png"), verdict: "pass" },
      { file: path.join(b, "checkpoints", "legend-edit.png"), verdict: "fail", reason: '<b>No</b> lane & "none"' },
    ];
    const out = path.join(root, "sheets", "judged.html");
    const r = verify(a, b, "--verdicts", answers(root, said), "--out", out);
    assert.equal(r.status, 1, r.stdout + r.stderr);
    const html = readFileSync(out, "utf8");
    const rows = html.matchAll(/<tr class="(\w+)"><th class="row">([^<]*)<span class="from">(\w+)/g);
    assert.deepEqual(
      [...rows].map((m) => m.slice(1).join(" ")),
      [
        "fail legend/legend-edit b",
        "unsure legend/legend-edit a",
        "unsure legend/legend-vod b",
        "pass legend/legend-vod a",
        "none legend/legend-other a",
        "none legend/legend-other b",
      ],
    );
    // What was said is text; each row has its picture, and what was expected of it.
    assert.match(html, /&lt;b&gt;No&lt;\/b&gt; lane &amp; &quot;none&quot;/);
    assert.equal(
      html.split(`src="data:image/jpeg;base64,${jpeg(path.join(a, "checkpoints", "legend-vod.png"))}"`).length,
      7,
    );
    assert.equal([...html.matchAll(/Expected: \S/g)].length, 4);
    // Beside the sheet, each verdict with what it's of.
    const json = JSON.parse(readFileSync(path.join(root, "sheets", "verify.json"), "utf8"));
    const { expectation, ...first } = json[0];
    assert.deepEqual(first, {
      ...{ scenario: "legend", label: "legend-vod", run: "a", model: "agent", tokens: null },
      ...{ judged: true, verdict: "pass", reason: "Said so.", concerns: [] },
    });
    assert.match(expectation, /\S.{20}/);
    assert.ok(!existsSync(path.join(a, "verify.html")));
  }));

// A run whose pictures nobody judged, or judged as something else, isn't a pass.

test("--verdicts: a line that fits no picture, or a picture's second, is said and exits 2", () =>
  withRuns(["run"], ["legend-vod", "legend-edit"], (root, dir) => {
    for (const [list, said] of [
      [[{ file: "checkpoints/legend-vod.png", verdict: "fail" }], /line 1: no picture to judge is checkpoints/],
      [
        [
          { file: "legend-vod.png", verdict: "pass" },
          { file: path.join(dir, "checkpoints", "legend-vod.png"), verdict: "fail" },
        ],
        /line 2: .*legend-vod\.png has its verdict on line 1/,
      ],
    ]) {
      const r = verify(dir, "--verdicts", answers(root, list));
      assert.equal(r.status, 2, r.stdout + r.stderr);
      assert.match(r.stderr, said);
      assert.ok(!existsSync(path.join(dir, "verify.json")));
    }
  }));

test("--verdicts: a name two runs share is neither's; the path is its own run's", () =>
  withRuns(["linux", "win"], ["legend-vod"], (root, linux, win) => {
    const byName = verify(linux, win, "--verdicts", answers(root, [{ file: "legend-vod.png", verdict: "fail" }]));
    assert.equal(byName.status, 2, byName.stdout + byName.stderr);
    assert.match(byName.stderr, /line 1: 2 pictures are legend-vod\.png: give its absolute path/);
    const file = path.join(win, "checkpoints", "legend-vod.png");
    const byPath = verify(linux, win, "--verdicts", answers(root, [{ file, verdict: "fail" }]));
    assert.equal(byPath.status, 1, byPath.stdout + byPath.stderr);
    assert.match(byPath.stdout, /fail: legend\/legend-vod \(win\)/);
    assert.match(byPath.stdout, /unsure: legend\/legend-vod \(linux\): no verdict/);
  }));

test("an unsure alone exits 0", () =>
  withRuns(["run"], ["legend-vod", "legend-edit"], (root, dir) => {
    const r = verify(dir, "--verdicts", answers(root, [{ file: "legend-vod.png", verdict: "pass" }]));
    assert.equal(r.status, 0, r.stdout + r.stderr);
    assert.match(r.stdout, /1 pass, 0 fail, 1 unsure/);
  }));

test("nothing judged isn't a pass: no such folder, no checkpoints, an --only of none, no answers", () =>
  withRuns(["run", "bare"], ["legend-vod"], (root, dir, bare) => {
    const pass = answers(root, [{ file: path.join(dir, "checkpoints", "legend-vod.png"), verdict: "pass" }]);
    const ends = (r, said) => {
      assert.equal(r.status, 2, r.stdout + r.stderr);
      assert.match(r.stderr, said);
    };
    const typo = path.join(root, "rnu");
    ends(verify(typo, "--verdicts", pass), /there's no .*rnu/);
    assert.ok(!existsSync(typo));
    ends(verify(dir, "--verdicts", pass, "--only", "legend,serch"), /--only: no checkpoints of serch/);
    ends(verify(dir, "--verdicts", path.join(root, "none.jsonl")), /there's no .*none\.jsonl/);
    index(dir, [{ file: "legend-vod.png", scenario: "legend", label: "renamed" }]);
    ends(verify(dir, "--dry-run"), /nothing to judge/);
    take(dir, ["legend-vod"]);
    // What an earlier run judged isn't written over by one that judges nothing.
    writeFileSync(path.join(dir, "verify.json"), "earlier");
    const empty = path.join(root, "empty.jsonl");
    writeFileSync(empty, "\n");
    ends(verify(dir, "--verdicts", empty), /nothing was judged/);
    assert.equal(readFileSync(path.join(dir, "verify.json"), "utf8"), "earlier");
    // One run of two without any: the other is judged, and it's said.
    rmSync(path.join(bare, "checkpoints"), { recursive: true });
    const r = verify(dir, bare, "--verdicts", pass);
    ends(r, /bare has no checkpoints/);
    assert.match(r.stdout, /1 pass, 0 fail, 0 unsure/);
  }));

test("a picture that can't be read is said in its cell and ends in 2, not in a crash", () =>
  withRuns(["run"], ["legend-vod", "legend-edit", "legend-other"], (root, dir) => {
    const picture = (label) => path.join(dir, "checkpoints", `${label}.png`);
    const pass = answers(
      root,
      ["legend-vod", "legend-edit"].map((l) => ({ file: `${l}.png`, verdict: "pass" })),
    );
    // One nobody judges: only its cell says so.
    writeFileSync(picture("legend-other"), "");
    const other = verify(dir, "--verdicts", pass);
    assert.equal(other.status, 0, other.stdout + other.stderr);
    const cells = () =>
      readFileSync(path.join(dir, "verify.html"), "utf8").split("the picture can't be read").length - 1;
    assert.equal(cells(), 1);
    // Cut short, and not there at all.
    writeFileSync(picture("legend-vod"), GRAY.subarray(0, 60));
    rmSync(picture("legend-edit"));
    const r = verify(dir, "--verdicts", pass);
    assert.equal(r.status, 2, r.stdout + r.stderr);
    assert.match(r.stderr, /^verify: the picture of legend\/legend-vod \(run\) can't be read$/m);
    assert.match(r.stderr, /^verify: the picture of legend\/legend-edit \(run\) can't be read$/m);
    assert.match(r.stdout, /verify: 2 pass/);
    assert.equal(cells(), 3);
  }));

test("without ffmpeg, or with --manifest and --verdicts at once, it ends in 2 and says why", () =>
  withRuns(["run"], ["legend-vod"], (root, dir) => {
    const pass = answers(root, [{ file: "legend-vod.png", verdict: "pass" }]);
    const bare = { encoding: "utf8", env: { ...process.env, PATH: root, Path: root } };
    const r = spawnSync(process.execPath, [VERIFY, dir, "--verdicts", pass], bare);
    assert.equal(r.status, 2, r.stdout + r.stderr);
    assert.match(r.stderr, /^verify: ffmpeg isn't on the PATH/m);
    const both = verify(dir, "--verdicts", pass, "--manifest", path.join(root, "m.json"));
    assert.equal(both.status, 2);
    assert.match(both.stderr, /two steps; give one/);
  }));

test("a scenario that can't load is said and ends in 2; the others are gone on with", () =>
  withRuns(["run"], ["legend-vod", "settings-dark"], (_, dir) => {
    index(dir, [
      { file: "legend-vod.png", scenario: "legend", label: "legend-vod" },
      { file: "settings-dark.png", scenario: "settings", label: "settings-dark" },
    ]);
    const breaks = `import { registerHooks } from "node:module";
      registerHooks({ load(url, context, next) {
        if (url.endsWith("/scenarios/legend.mjs")) throw new Error("broken here");
        return next(url, context);
      } });`;
    const load = ["--import", `data:text/javascript,${encodeURIComponent(breaks)}`];
    const r = spawnSync(process.execPath, [...load, VERIFY, dir, "--dry-run"], { encoding: "utf8" });
    assert.equal(r.status, 2, r.stdout + r.stderr);
    assert.match(r.stderr, /legend: can't read its expectations \(broken here\)/);
    assert.match(r.stderr, /^verify: legend's expectations can't be read$/m);
    assert.match(r.stdout, /^settings\/settings-dark \(run\): \S/m);
    // What settings expects and this run didn't take.
    assert.match(r.stdout, /expected, not taken: settings\/settings-help \(run\)/);
    assert.match(r.stdout, /1 to judge, 1 without expectation/);
  }));

test("the contact sheet: a row for each time a checkpoint was taken, a cell for each run", () =>
  withRuns(["linux", "win"], ["legend-vod", "legend-edit"], (root, linux, win) => {
    const entry = (label, file = `${label}.png`) => ({
      file,
      scenario: "legend",
      label,
      from: "page",
      platform: "<os>",
    });
    index(linux, [entry("legend-vod"), entry("legend-vod", "legend-edit.png"), entry('"<b>"', "odd.png")]);
    index(win, [entry("legend-vod"), entry("legend-edit")]);
    writeFileSync(path.join(linux, "checkpoints", "legend-edit.png"), png("red"));
    rmSync(path.join(win, "checkpoints", "legend-vod.png"));
    rmSync(path.join(linux, "checkpoints", "legend-vod.png"));
    writeFileSync(path.join(linux, "checkpoints", "odd.png"), GRAY);
    const file = path.join(root, "sheet.html");
    const sheet = [path.join(HERE, "contact-sheet.mjs"), linux, win, "--out", file, "--title", "Two & two"];
    const r = spawnSync(process.execPath, sheet, { encoding: "utf8" });
    assert.equal(r.status, 0, r.stdout + r.stderr);
    assert.match(r.stdout, /^4 checkpoints from 2 runs: /);
    const html = readFileSync(file, "utf8");
    assert.match(html, /<h1>Two &amp; two<\/h1>/);
    const gray = jpeg(path.join(win, "checkpoints", "legend-edit.png"));
    const red = jpeg(path.join(linux, "checkpoints", "legend-edit.png"));
    const shows = (cell) =>
      ["not taken", "can't be read", gray, red].find((what) => cell.includes(what)) ?? "something else";
    const rows = [...html.matchAll(/<tr><th class="row">(.*?)<\/th>(.*?)<\/tr>/gs)].map(([, name, cells]) => [
      name,
      ...cells.split("<td").slice(1).map(shows),
    ]);
    assert.deepEqual(rows, [
      ["legend/legend-vod", "can't be read", "can't be read"],
      ["legend/legend-vod, time 2", red, "not taken"],
      ["legend/&quot;&lt;b&gt;&quot;", gray, "not taken"],
      ["legend/legend-edit", "not taken", gray],
    ]);
    assert.ok(html.includes("page · &lt;os&gt;"));
    assert.ok(!html.includes("<b>") && !html.includes("<os>"));
  }));

// An out dir comes back from another computer: nothing in it may lead to code
// here, to another file of this computer, or to the key.

test("a scenario an index names is looked up, never loaded from where its name leads", () =>
  withRuns(["run"], ["legend-vod"], (root, dir) => {
    const ran = path.join(root, "ran");
    const code = path.join(dir, "from-the-runner.mjs");
    writeFileSync(code, `import { writeFileSync } from "node:fs"; writeFileSync(${JSON.stringify(ran)}, "");`);
    const scenario = path.relative(path.join(HERE, "scenarios"), code.replace(/\.mjs$/, ""));
    index(dir, [
      { file: "legend-vod.png", scenario: "legend", label: "legend-vod" },
      { file: "legend-vod.png", scenario, label: "l" },
      { file: "legend-vod.png", scenario: "constructor", label: "name" },
    ]);
    const r = verify(dir, "--dry-run");
    assert.ok(!existsSync(ran), "code in the out dir ran");
    // Said, and no pass; the rest is gone on with.
    assert.equal(r.status, 2, r.stdout + r.stderr);
    assert.match(r.stderr, /run's index names a scenario there isn't: .*from-the-runner/);
    assert.match(r.stderr, /a scenario there isn't: constructor/);
    assert.match(r.stdout, /1 to judge, 0 without expectation/);
  }));

test("a label that's no expectation of the scenario's own is only listed", () => {
  const { judged, unpaired } = pair([run("a", [["legend", "constructor"]])], { legend: {} });
  assert.deepEqual([judged.length, unpaired.length], [0, 1]);
});

test("a link in an out dir isn't followed: not to a picture, nor to what a sheet is written over", linked, () =>
  withRuns(["run"], ["legend-edit"], (root, dir) => {
    const secret = path.join(root, "secret.png");
    writeFileSync(secret, png("red"));
    symlinkSync(secret, path.join(dir, "checkpoints", "legend-vod.png"));
    index(
      dir,
      ["legend-vod", "legend-edit"].map((label) => ({ file: `${label}.png`, scenario: "legend", label })),
    );
    const kept = ["verify.html", "verify.json", "contact-sheet.html"].map((name) => {
      const file = path.join(root, `kept-${name}`);
      writeFileSync(file, "kept");
      symlinkSync(file, path.join(dir, name));
      return file;
    });
    const manifest = path.join(root, "manifest.json");
    assert.equal(verify(dir, "--manifest", manifest).status, 2);
    assert.deepEqual(
      JSON.parse(readFileSync(manifest, "utf8")).pairs.map((p) => p.label),
      ["legend-edit"],
    );
    const r = verify(dir, "--verdicts", answers(root, [{ file: "legend-edit.png", verdict: "pass" }]));
    assert.equal(r.status, 2, r.stdout + r.stderr);
    assert.match(r.stderr, /not a picture of run's own: .*legend-vod\.png/);
    spawnSync(process.execPath, [path.join(HERE, "contact-sheet.mjs"), dir]);
    for (const name of ["verify.html", "contact-sheet.html"]) {
      const html = readFileSync(path.join(dir, name), "utf8");
      assert.ok(html.includes(jpeg(path.join(dir, "checkpoints", "legend-edit.png"))), name);
      assert.ok(!html.includes(jpeg(secret)), `${name} has a picture from outside the out dir`);
    }
    for (const file of kept) assert.equal(readFileSync(file, "utf8"), "kept", file);
  }),
);

test("an index that's a link, or no list, is refused without a word of what it holds", linked, () =>
  withRuns(["run"], [], (root, dir) => {
    const file = path.join(dir, "checkpoints", "index.json");
    writeFileSync(file, "root:x:0:0");
    const text = verify(dir, "--dry-run");
    rmSync(file);
    const outside = path.join(root, "outside.json");
    writeFileSync(outside, JSON.stringify([{ file: "root.png", scenario: "legend", label: "legend-vod" }]));
    symlinkSync(outside, file);
    for (const r of [text, verify(dir, "--dry-run")]) {
      assert.equal(r.status, 2, r.stdout + r.stderr);
      assert.match(r.stderr, /^verify: .*index\.json isn't a list of checkpoints$/m);
      assert.ok(!(r.stdout + r.stderr).includes("root"), r.stderr);
    }
  }),
);

test("a picture that's a list of files for ffmpeg opens none of them", () =>
  withRuns(["run"], ["legend-vod"], (_, dir) => {
    const list = path.join(dir, "checkpoints", "list.png");
    writeFileSync(list, "ffconcat version 1.0\nfile legend-vod.png\n");
    assert.equal(jpeg(list), null);
  }));

test("what an index or an answer says is printed on one line, without control characters", () =>
  withRuns(["run"], ["legend-vod"], (root, dir) => {
    const told = "\n::error::told\u001b[2J\u009b2J";
    index(dir, [
      { file: "legend-vod.png", scenario: "legend", label: "legend-vod" },
      { file: "legend-vod.png", scenario: "legend", label: `other${told}` },
      { file: "legend-vod.png", scenario: `none${told}`, label: "l" },
    ]);
    const said = { verdict: "pass", reason: `Fine.${told}`, concerns: [`small${told}`] };
    const r = verify(
      dir,
      "--verdicts",
      answers(root, [{ file: path.join(dir, "checkpoints", "legend-vod.png"), ...said }]),
    );
    const lines = (r.stdout + r.stderr).split("\n");
    assert.equal(lines.filter((l) => l.includes("told")).length, 4, r.stdout + r.stderr);
    for (const l of lines) assert.doesNotMatch(l, /^\s*::|\p{Cc}/u);
  }));

/**
 * verify.mjs judging `dir` through a server here in OpenRouter's place
 * (openrouter-stand-in.mjs), one picture at a time: `reply(n, res)` is the
 * n-th request's answer, [status, body, headers], or null when it has
 * written `res` itself. Returns the command's end and what was asked.
 */
async function judged(dir, reply, { args = [], env = {} } = {}) {
  const asked = [];
  const server = createServer(async (req, res) => {
    let text = "";
    for await (const chunk of req) text += chunk;
    const models = [{ id: "v/m-1", pricing: { prompt: "0.000001", completion: "0.000002" } }];
    if (req.url === "/api/v1/models") return res.end(JSON.stringify({ data: models }));
    asked.push({ url: req.url, key: req.headers.authorization, body: JSON.parse(text) });
    const answer = await reply(asked.length, res);
    if (answer) res.writeHead(answer[0], answer[2] ?? {}).end(JSON.stringify(answer[1]));
  });
  await new Promise((done) => server.listen(0, "127.0.0.1", done));
  try {
    const r = await new Promise((done) =>
      execFile(
        process.execPath,
        ["--import", pathToFileURL(path.join(HERE, "openrouter-stand-in.mjs")).href, VERIFY, dir].concat(
          args.length ? args : ["--model", "v/m*", "--concurrency", "1"],
        ),
        {
          encoding: "utf8",
          env: {
            ...process.env,
            E2E_VERIFY_MODEL: "",
            OPENROUTER_API_KEY: KEY,
            STAND_IN: `http://127.0.0.1:${server.address().port}`,
            ...env,
          },
        },
        (e, stdout, stderr) => done({ status: e ? e.code : 0, stdout, stderr }),
      ),
    );
    return { ...r, asked };
  } finally {
    server.closeAllConnections();
    server.close();
  }
}

/** A made-up key, and the model's answer: `verdict`, as OpenRouter words it. */
const KEY = "sk-stand-in-key";
const says = (verdict) => [
  200,
  {
    choices: [{ message: { content: JSON.stringify({ verdict, reason: "Said so." }) } }],
    usage: { prompt_tokens: 10, completion_tokens: 5 },
  },
];

test("OpenRouter: the key isn't said, not when the API says it back nor when it can't be sent", () =>
  withRuns(["run"], ["legend-vod"], async (_, dir) => {
    const refused = await judged(dir, () => [401, { error: { message: `No such key: ${KEY}` } }]);
    assert.equal(refused.status, 2, refused.stdout + refused.stderr);
    assert.match(refused.stderr, /OpenRouter answered 401: No such key: \(the key\)/);
    const broken = await judged(dir, () => says("pass"), { env: { OPENROUTER_API_KEY: "sk-stand\n-in-key" } });
    assert.equal(broken.status, 2, broken.stdout + broken.stderr);
    assert.equal(broken.asked.length, 0);
    const written = ["verify.json", "verify.html"].map((f) => path.join(dir, f)).filter(existsSync);
    const all = [refused, broken].map((r) => r.stdout + r.stderr).concat(written.map((f) => readFileSync(f, "utf8")));
    for (const text of all) assert.doesNotMatch(text, /sk-stand/);
    // One with a line break at its end, as a file's text has, is a key.
    const ended = await judged(dir, () => says("pass"), { env: { OPENROUTER_API_KEY: `${KEY}\n` } });
    assert.equal(ended.status, 0, ended.stdout + ended.stderr);
    assert.equal(ended.asked[0].key, `Bearer ${KEY}`);
  }));

test("OpenRouter: --dry-run asks nothing; no key, no model, no list or no model of that name ends in 2", () =>
  withRuns(["run"], ["legend-vod"], async (_, dir) => {
    const model = ["--model", "v/m*"];
    const dry = await judged(dir, () => says("pass"), { args: ["--dry-run", ...model] });
    assert.equal(dry.status, 0, dry.stdout + dry.stderr);
    assert.match(dry.stdout, /^model: v\/m\*$[^]*You check screenshots[^]*^1 to judge, 0 without/m);
    for (const [options, said] of [
      [{ args: model, env: { OPENROUTER_API_KEY: "" } }, /OPENROUTER_API_KEY isn't set/],
      [{ args: ["--concurrency", "1"] }, /no model: --model or E2E_VERIFY_MODEL/],
      [{ args: model, env: { STAND_IN: "http://127.0.0.1:9" } }, /^verify: OpenRouter's model list: /m],
      [{ args: ["--model", "nobody/*"] }, /^verify: no model on OpenRouter starts with nobody\/ /m],
    ]) {
      const r = await judged(dir, () => says("pass"), options);
      assert.equal(r.status, 2, r.stdout + r.stderr);
      assert.match(r.stderr, said);
      assert.equal(r.asked.length, 0);
    }
    assert.equal(dry.asked.length, 0);
    assert.ok(!existsSync(path.join(dir, "verify.json")));
  }));

test("OpenRouter: answers that are no verdict leave their pictures unjudged, and that's no pass", () =>
  withRuns(["run"], ["legend-vod", "legend-edit"], async (_, dir) => {
    const prose = [200, { choices: [{ message: { content: "It looks fine." } }] }];
    const none = await judged(dir, () => prose);
    assert.equal(none.status, 2, none.stdout + none.stderr);
    assert.match(none.stdout, /unsure: legend\/legend-vod \(run\): the answer wasn't the JSON asked for/);
    assert.match(none.stderr, /^verify: nothing was judged$/m);
    assert.ok(!existsSync(path.join(dir, "verify.json")));
    const one = await judged(dir, (n) => (n === 1 ? prose : says("pass")));
    assert.equal(one.status, 2, one.stdout + one.stderr);
    assert.match(one.stderr, /^verify: 1 of 2 not judged$/m);
    assert.match(one.stdout, /1 pass, 0 fail, 1 unsure/);
    // The model's own "unsure" is a judgement.
    const unsure = await judged(dir, () => says("unsure"));
    assert.equal(unsure.status, 0, unsure.stdout + unsure.stderr);
  }));

test("OpenRouter: asked for each picture with what's expected of it; a fail exits 1", () =>
  withRuns(["run"], ["legend-vod", "legend-edit"], async (_, dir) => {
    const r = await judged(dir, (n) => says(n === 1 ? "pass" : "fail"));
    assert.equal(r.status, 1, r.stdout + r.stderr);
    assert.match(r.stdout, /^model: v\/m-1 \(\$1 in, \$2 out, per million tokens\)$/m);
    assert.match(r.stdout, /verify: 1 pass, 1 fail, 0 unsure, 0 without expectation; ~30 tokens/);
    const json = JSON.parse(readFileSync(path.join(dir, "verify.json"), "utf8"));
    assert.deepEqual(
      json.map((v) => [v.label, v.verdict, v.model]),
      [
        ["legend-vod", "pass", "v/m-1"],
        ["legend-edit", "fail", "v/m-1"],
      ],
    );
    assert.equal(r.asked.length, 2);
    for (const [i, { url, key, body }] of r.asked.entries()) {
      assert.equal(url, "/api/v1/chat/completions");
      assert.equal(key, `Bearer ${KEY}`);
      assert.equal(body.model, "v/m-1");
      assert.deepEqual(
        body.messages,
        messages(json[i].expectation, jpeg(path.join(dir, "checkpoints", "legend-vod.png"))),
      );
      assert.ok(!JSON.stringify(body).includes(KEY));
    }
  }));

test("OpenRouter: at most --concurrency at once, the verdicts in the pictures' order", () =>
  withRuns(["run"], ["legend-vod", "legend-edit", "legend-other"], async (_, dir) => {
    const entries = ["legend-vod", "legend-edit", "legend-vod", "legend-edit"];
    index(
      dir,
      entries.map((label) => ({ file: `${label}.png`, scenario: "legend", label })),
    );
    // Two asked at once: the first is answered last, once the others have been.
    let [open, most] = [0, 0];
    let first;
    const r = await judged(
      dir,
      async (n) => {
        most = Math.max(most, ++open);
        if (n === 1) await new Promise((done) => (first = done));
        open -= 1;
        if (n === entries.length) first();
        return says(n === 1 ? "fail" : "pass");
      },
      { args: ["--model", "v/m-1", "--concurrency", "2"] },
    );
    assert.equal(r.status, 1, r.stdout + r.stderr);
    assert.equal(most, 2);
    const json = JSON.parse(readFileSync(path.join(dir, "verify.json"), "utf8"));
    assert.deepEqual(
      json.map((v) => v.label),
      entries,
    );
    assert.equal(json.filter((v) => v.verdict === "fail").length, 1);
    assert.equal(json.findIndex((v) => v.verdict === "fail") < 2, true);
  }));

/** The waits between tries, ms, as the stand-in says them. */
const waits = (r) => [...r.stderr.matchAll(/^waits (\d+) ms$/gm)].map((m) => Number(m[1]));

test("OpenRouter: asked again after its Retry-After or a longer wait each time, four times in all", () =>
  withRuns(["run"], ["legend-vod"], async (_, dir) => {
    const busy = (after) => [429, { error: { message: "slow down" } }, after ? { "retry-after": after } : {}];
    const said = await judged(dir, (n) => (n < 3 ? busy(n === 1 ? "7" : "600") : says("pass")));
    assert.equal(said.status, 0, said.stdout + said.stderr);
    assert.deepEqual(waits(said), [7000, 60_000]);
    const never = await judged(dir, () => [503, { error: { message: "no provider" } }]);
    assert.equal(never.status, 2, never.stdout + never.stderr);
    assert.equal(never.asked.length, 4);
    assert.deepEqual(waits(never), [2000, 4000, 8000]);
    assert.match(never.stdout, /unsure: legend\/legend-vod \(run\): OpenRouter answered 503: no provider/);
  }));

test("OpenRouter: an answer that fails after its headers is asked for again, as one before them", () =>
  withRuns(["run"], ["legend-vod"], async (_, dir) => {
    const begun = (res) => res.writeHead(200, { "content-type": "application/json" }).write('{"choices": [');
    const error = { code: 502, message: "the provider went away" };
    for (const [what, fails, env] of [
      ["cut", (res) => begun(res) && void setTimeout(() => res.destroy(), 50)],
      ["never ends", (res) => void begun(res), { LIMIT: "1000" }],
      ["an error for a body", () => [200, { error }]],
      ["an error for a choice", () => [200, { choices: [{ error, message: { content: "" } }] }]],
      ["not JSON", (res) => void res.writeHead(200).end("<html>")],
      ["408", () => [408, { error: { message: "timed out" } }]],
    ]) {
      const r = await judged(dir, (n, res) => (n === 1 ? fails(res) : says("pass")), { env });
      assert.equal(r.status, 0, `${what}: ${r.stdout}${r.stderr}`);
      assert.ok(r.asked.length >= 2, what);
    }
    const always = await judged(dir, () => [200, { error }]);
    assert.equal(always.status, 2, always.stdout + always.stderr);
    assert.equal(always.asked.length, 4);
    assert.match(always.stdout, /: OpenRouter answered 502: the provider went away/);
  }));

test("OpenRouter: one picture refused is said, and the rest are judged", () =>
  withRuns(["run"], ["legend-vod", "legend-edit"], async (_, dir) => {
    for (const status of [400, 403]) {
      const no = [status, { error: { message: "flagged" } }];
      const r = await judged(dir, (n) => (n === 1 ? no : says("pass")));
      assert.equal(r.status, 2, r.stdout + r.stderr);
      assert.equal(r.asked.length, 2);
      assert.match(r.stdout, new RegExp(`unsure: legend/legend-vod \\(run\\): OpenRouter answered ${status}: flagged`));
      assert.match(r.stdout, /verify: 1 pass, 0 fail, 1 unsure/);
      assert.match(r.stderr, /^verify: 1 of 2 not judged$/m);
    }
    // One that can't be read is never sent.
    writeFileSync(path.join(dir, "checkpoints", "legend-vod.png"), GRAY.subarray(0, 60));
    const cut = await judged(dir, () => says("pass"));
    assert.equal(cut.status, 2, cut.stdout + cut.stderr);
    assert.equal(cut.asked.length, 1);
    assert.match(cut.stdout, /unsure: legend\/legend-vod \(run\): the picture can't be read/);
  }));

test("OpenRouter: the key refused or the credit gone asks no more, and what was judged is kept", () =>
  withRuns(["run"], ["legend-vod", "legend-edit", "legend-other"], async (_, dir) => {
    index(
      dir,
      ["legend-vod", "legend-edit", "legend-vod"].map((label) => ({ file: `${label}.png`, scenario: "legend", label })),
    );
    const out = [402, { error: { message: "Insufficient credits" } }];
    const first = await judged(dir, () => out);
    assert.equal(first.status, 2, first.stdout + first.stderr);
    assert.equal(first.asked.length, 1);
    assert.match(first.stderr, /^verify: OpenRouter answered 402: Insufficient credits$/m);
    assert.ok(!existsSync(path.join(dir, "verify.json")));
    const second = await judged(dir, (n) => (n === 1 ? says("fail") : out));
    assert.equal(second.status, 1, second.stdout + second.stderr);
    assert.equal(second.asked.length, 2);
    const json = JSON.parse(readFileSync(path.join(dir, "verify.json"), "utf8"));
    assert.deepEqual(
      json.map((v) => [v.verdict, v.judged]),
      [
        ["fail", true],
        ["unsure", false],
        ["unsure", false],
      ],
    );
    assert.match(second.stderr, /^verify: 2 of 3 not judged$/m);
    assert.match(readFileSync(path.join(dir, "verify.html"), "utf8"), /<tr class="fail">/);
  }));
