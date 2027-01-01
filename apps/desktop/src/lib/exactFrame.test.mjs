// When the timeline's exact frame is asked for, and how long it stays
// (exactFrame.svelte.ts), with the app and the clock faked: the module is
// compiled as the app's build does (types stripped, then Svelte's runes),
// and each frame comes when the test says.
// node --test apps/desktop/src/lib/exactFrame.test.mjs
import assert from "node:assert/strict";
import { register } from "node:module";
import { afterEach, mock, test } from "node:test";

const fakes = { "./api": `export const api = globalThis.fakeApi;` };
const hooks = `
import { stripTypeScriptTypes } from "node:module";
import { readFile } from "node:fs/promises";
import { compileModule } from ${JSON.stringify(import.meta.resolve("svelte/compiler"))};
const fakes = ${JSON.stringify(fakes)};
export async function resolve(specifier, context, next) {
  if (context.parentURL?.endsWith("/exactFrame.svelte.ts") && fakes[specifier])
    return { url: "data:text/javascript," + encodeURIComponent(fakes[specifier]), shortCircuit: true };
  if (specifier.startsWith("./") && !/\\.[a-z]+$/.test(specifier) && context.parentURL?.startsWith("file:"))
    return next(specifier + ".ts", context);
  return next(specifier, context);
}
export async function load(url, context, next) {
  if (!url.endsWith(".svelte.ts")) return next(url, context);
  const source = stripTypeScriptTypes(await readFile(new URL(url), "utf8"), { mode: "transform" });
  const { js } = compileModule(source, { filename: url, generate: "client" });
  return { format: "module", source: js.code, shortCircuit: true };
}`;
register("data:text/javascript," + encodeURIComponent(hooks), import.meta.url);

/** The frames asked for and not come yet, in order. @type {{ time: number, resolve: (v: any) => void, reject: (e: Error) => void }[]} */
let asked = [];
Object.assign(globalThis, {
  fakeApi: {
    playerPreview: (/** @type {any} */ _doc, /** @type {number} */ time) =>
      new Promise((resolve, reject) => asked.push({ time, resolve, reject })),
  },
  createImageBitmap: async () => ({ close() {} }),
});
let now = 0;
performance.now = () => now;
mock.timers.enable({ apis: ["setTimeout"] });

const { ExactFrame, REST_MS } = await import("./exactFrame.svelte.ts");

const FPS = 30;
const vod = /** @type {const} */ ({ kind: "vod", id: 1 });
/** Each test's, let go of after it with their timers. @type {InstanceType<typeof ExactFrame>[]} */
let made = [];
afterEach(() => {
  for (const exact of made) exact.clear();
  made = [];
  asked = [];
});
function fresh() {
  const exact = new ExactFrame();
  made.push(exact);
  return exact;
}
const settled = () => new Promise((r) => setImmediate(r));

/** Time passes. @param {number} ms */
function pass(ms) {
  now += ms;
  mock.timers.tick(ms);
}
/** The oldest frame asked for comes. */
async function comes() {
  const a = asked.shift();
  assert.ok(a, "a frame was asked for");
  a.resolve({ time: a.time, exact: true, pixels: {} });
  await settled();
}
/** The pointer resting at `time`, its frame shown. @param {number} time */
async function restedAt(time) {
  asked = [];
  const exact = fresh();
  exact.want(vod, time, FPS);
  pass(REST_MS);
  await comes();
  assert.equal(exact.frame?.time, time);
  return exact;
}

/** exactFrame.svelte.ts: "Asked for once the pointer has stood still a moment". */
test("a moment come to at once is asked for only after a rest", () => {
  const exact = fresh();
  exact.want(vod, 5, FPS);
  pass(REST_MS - 1);
  assert.equal(asked.length, 0);
  pass(1);
  assert.deepEqual(
    asked.map((a) => a.time),
    [5],
  );
});

/** exactFrame.svelte.ts: "or at once while it moves slowly"; "the frame shown stays till the next one comes". */
test("moving less than a frame per animation frame, each is asked at once and the last stays till it comes", async () => {
  const exact = await restedAt(5);
  pass(16);
  exact.want(vod, 5.01, FPS);
  assert.deepEqual(
    asked.map((a) => a.time),
    [5.01],
    "asked without a rest",
  );
  assert.equal(exact.frame?.time, 5, "the one before stays");
  // Moved on before it came: it shows all the same, then the newest.
  pass(16);
  exact.want(vod, 5.02, FPS);
  await comes();
  assert.equal(exact.frame?.time, 5.01);
  await comes();
  assert.equal(exact.frame?.time, 5.02);
});

/** exactFrame.svelte.ts: "moving faster lets it go". */
test("moving a frame or more per animation frame lets the frame go and waits for a rest", async () => {
  const exact = await restedAt(5);
  pass(16);
  exact.want(vod, 5.04, FPS);
  assert.equal(exact.frame, null);
  assert.equal(asked.length, 0);
});

/** scrubFrame.ts `Pace`: a fast mouse's small steps, many in one animation frame, count together. */
test("many small steps in one animation frame let the frame go too", async () => {
  const exact = await restedAt(5);
  pass(16);
  for (const time of [5.02, 5.04, 5.06]) {
    exact.want(vod, time, FPS);
    pass(2);
  }
  assert.equal(exact.frame, null);
});

/** exactFrame.svelte.ts: "moving faster lets it go", and one asked for before that. */
test("a frame asked for while slow doesn't show once the pointer has jumped", async () => {
  const exact = await restedAt(5);
  pass(16);
  exact.want(vod, 5.01, FPS);
  pass(16);
  exact.want(vod, 60, FPS);
  await comes();
  assert.equal(exact.frame, null);
});

/** exactFrame.svelte.ts `want`: "`resting`: only asked for at rest, however slowly the moment moves". */
test("while dragging, only a rest asks", async () => {
  const exact = await restedAt(5);
  pass(16);
  exact.want(vod, 5.01, FPS, true);
  assert.equal(exact.frame, null);
  assert.equal(asked.length, 0);
  pass(REST_MS);
  assert.equal(asked.length, 1);
});

/** exactFrame.svelte.ts `failed`: "the player closed meanwhile: the storyboard's frame shows". */
test("no exact frame to be had while moving slowly: the one before goes", async () => {
  const exact = await restedAt(5);
  pass(16);
  exact.want(vod, 5.01, FPS);
  asked.shift()?.reject(new Error("closed"));
  await settled();
  assert.equal(exact.frame, null);
});

/** Another VOD's moment is a new one, however near the last. */
test("another video's moment waits for a rest", async () => {
  const exact = await restedAt(5);
  pass(16);
  exact.want({ kind: "vod", id: 2 }, 5.01, FPS);
  assert.equal(exact.frame, null);
  assert.equal(asked.length, 0);
});
