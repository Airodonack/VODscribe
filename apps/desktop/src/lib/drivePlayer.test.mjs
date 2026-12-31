// Where a player's playhead is remembered (drivePlayer.svelte.ts into
// nav.svelte.ts), with the animation frames in the test's hands: the
// modules compiled as the app's build does (types stripped, then Svelte's
// runes), the app's api and marks faked.
// node --test apps/desktop/src/lib/drivePlayer.test.mjs
import assert from "node:assert/strict";
import { register } from "node:module";
import { test } from "node:test";

const fakes = {
  "./api": `export const docKey = (doc) => doc.kind + ":" + doc.id;`,
  "./cuts.svelte": `export const cuts = { isOf: () => false };`,
};
// A component's lifetime: drivePlayer run inside an effect root, which the test ends.
const mounted = `import { drivePlayer } from "./drivePlayer.svelte";
export const mount = (...args) => $effect.root(() => drivePlayer(...args));`;
const hooks = `
import { stripTypeScriptTypes } from "node:module";
import { readFile } from "node:fs/promises";
import { compileModule } from ${JSON.stringify(import.meta.resolve("svelte/compiler"))};
const fakes = ${JSON.stringify(fakes)};
const mounted = ${JSON.stringify(mounted)};
export async function resolve(specifier, context, next) {
  if (specifier.endsWith("/mounted.svelte.ts")) return { url: specifier, shortCircuit: true };
  if (fakes[specifier] && context.parentURL?.endsWith(".svelte.ts"))
    return { url: "data:text/javascript," + encodeURIComponent(fakes[specifier]), shortCircuit: true };
  if (specifier.startsWith("./") && !/\\.(ts|js|mjs)$/.test(specifier) && context.parentURL?.startsWith("file:"))
    return next(specifier + ".ts", context);
  return next(specifier, context);
}
export async function load(url, context, next) {
  if (!url.endsWith(".svelte.ts")) return next(url, context);
  const file = url.endsWith("/mounted.svelte.ts") ? mounted : await readFile(new URL(url), "utf8");
  const source = stripTypeScriptTypes(file, { mode: "transform" });
  const { js } = compileModule(source, { filename: url, generate: "client" });
  return { format: "module", source: js.code, shortCircuit: true };
}`;
register("data:text/javascript," + encodeURIComponent(hooks), import.meta.url);

// Animation frames come only when the test draws one.
/** @type {Map<number, FrameRequestCallback>} */
const waiting = new Map();
let frames = 0;
/** @param {FrameRequestCallback} f */
globalThis.requestAnimationFrame = (f) => (waiting.set(++frames, f), frames);
/** @param {number} id */
globalThis.cancelAnimationFrame = (id) => waiting.delete(id);
// Effects run once the page's work is done (a microtask, say).
const settle = () => new Promise((resolve) => setTimeout(resolve, 0));
function frame() {
  const due = [...waiting.values()];
  waiting.clear();
  for (const f of due) f(performance.now());
}

const { nav } = await import("./nav.svelte.ts");
const { PlayerReading } = await import("./playerReading.svelte.ts");
const { mount } = await import(new URL("./mounted.svelte.ts", import.meta.url).href);

test("a playhead the page moves is remembered before the next frame", async () => {
  /** @type {import("./api").Doc} */
  const doc = { kind: "vod", id: 1 };
  const reading = new PlayerReading(0);
  // A paused player at 3 s, as the element reads.
  let time = 3;
  const player = { time: () => time, playing: () => false };
  const unmount = mount(reading, () => doc, { player: () => player });
  await settle();
  frame();
  assert.equal(nav.lastSeen(doc)?.time, 3);
  nav.arrived(doc, { query: "", all: false, audio: true, chat: true, within: 20, from: "", aside: false });

  // A step on (Shift+→, Player.svelte's seekTo): the time shown goes there at
  // once; the view is left before a frame is drawn (a busy machine).
  reading.at(4);
  time = 4;
  await settle();
  nav.arrived(null, { query: "", all: false, audio: true, chat: true, within: 20, from: "", aside: false });
  unmount();
  assert.equal(nav.back.at(-1)?.left.time, 4, "the step back to it");
  assert.equal(nav.lastSeen(doc)?.time, 4, "where it reopens");
});

// While a paused seek's picture is still to come (the app's own player:
// nativeDriver.ts `settled` null) the time shown stays where the seek went,
// however long that takes; settled without a new frame (past the last one),
// it's the frame's on screen again a moment later.
test("a paused seek's time stays until its picture comes, however late", (t) => {
  let clock = 1000;
  t.mock.method(performance, "now", () => clock);
  const reading = new PlayerReading(0);
  /** @type {{ settled: number | null, shown: number }} */
  const at = { settled: -Infinity, shown: 25 };
  const player = {
    time: () => 24.5,
    shown: () => at.shown,
    fps: () => 30,
    playing: () => false,
    settled: () => at.settled,
  };
  reading.read(player);
  reading.at(24.5);
  at.settled = null;
  for (const later of [0, 300, 5000]) {
    clock = 1000 + later;
    reading.read(player);
    assert.equal(reading.actual, 24.5, `${later} ms after`);
  }
  // No frame comes: the frame on screen says the time again.
  at.settled = clock;
  reading.read(player);
  assert.equal(reading.actual, 24.5);
  clock += 251;
  reading.read(player);
  assert.equal(reading.actual, 25);
  // A frame comes: it's shown.
  reading.at(24.5);
  at.settled = null;
  reading.read(player);
  at.shown = 24.5;
  at.settled = clock;
  reading.read(player);
  assert.equal(reading.actual, 24.5);
});

// A frame from before the seek can come up after the page read the one on
// screen as it moved the playhead: the seek's picture is still to come, so
// the time stays where it went.
/** A player at `shown`, for the test to move. @param {number} shown @param {boolean} playing */
const fakePlayer = (shown, playing) => {
  const at = { time: shown, shown, playing, settled: /** @type {number | null} */ (-Infinity) };
  const player = {
    time: () => at.time,
    shown: () => at.shown,
    fps: () => 30,
    playing: () => at.playing,
    settled: () => at.settled,
  };
  const reading = new PlayerReading(0);
  reading.read(player);
  const read = () => (reading.read(player), reading.actual);
  /** The page moves the playhead: the player says so at once, its picture to come. @param {number} time */
  const seek = (time) => {
    reading.at(time);
    Object.assign(at, { time, settled: null });
  };
  return { at, read, seek };
};

test("a mark nudged while playing, which pauses: the time stays past a frame played just before", () => {
  const { at, read, seek } = fakePlayer(10, true);
  at.playing = false;
  seek(8);
  at.shown = 10.1;
  assert.equal(read(), 8);
  Object.assign(at, { shown: 8, settled: performance.now() });
  assert.equal(read(), 8);
});

test("a second paused seek as the first one's picture comes: the time stays at the second", () => {
  const { at, read, seek } = fakePlayer(25, false);
  seek(24.2);
  assert.equal(read(), 24.2);
  seek(24.7);
  at.shown = 24.2;
  assert.equal(read(), 24.7);
  Object.assign(at, { shown: 24.7, settled: performance.now() });
  assert.equal(read(), 24.7);
});

test("a seek while playing, paused before its picture comes: the time stays", () => {
  const { at, read, seek } = fakePlayer(10, true);
  seek(40);
  at.shown = 10.1;
  assert.equal(read(), 40, "playing");
  at.playing = false;
  assert.equal(read(), 40, "paused");
  Object.assign(at, { shown: 40, settled: performance.now() });
  assert.equal(read(), 40);
});

// `,` or `.` held steps the player itself (no `at`): its pictures come once the key is let go, the time shown with each step.
test("the time shown goes on with each step of a held key, its picture still to come", () => {
  const { at, read } = fakePlayer(10, false);
  for (let n = 1; n <= 3; n++) {
    Object.assign(at, { time: 10 + n / 30, settled: null });
    assert.equal(read(), 10 + n / 30);
  }
  Object.assign(at, { shown: 10 + 3 / 30, settled: performance.now() });
  assert.equal(read(), 10 + 3 / 30);
});

// A player whose `settled` says undefined doesn't say when its seeks settle
// (a site's, while the app's player doesn't draw its picture: embed.ts
// `clocked`): paused, the time shown is the frame shown, with no hold after
// a seek, as for a player with no `settled` at all.
test("a player that doesn't say when its seek settled holds no time paused", () => {
  const reading = new PlayerReading(0);
  const player = { time: () => 35, shown: () => 5, fps: () => 30, playing: () => false, settled: () => undefined };
  reading.read(player);
  reading.at(35);
  reading.read(player);
  assert.equal(reading.actual, 5);
});
