// The open edit's waveform (editWaveform.svelte.ts) through the page's own
// api.ts, the app faked: each read of a VOD's levels is answered, and the
// app's events told, when the test says.
// node --test apps/desktop/src/lib/editWaveform.test.mjs
import assert from "node:assert/strict";
import { register } from "node:module";
import { beforeEach, test } from "node:test";

const fakes = {
  "@tauri-apps/api/core": `export const invoke = (...a) => globalThis.shell.invoke(...a);`,
  "@tauri-apps/api/event": `export const listen = (...a) => globalThis.shell.listen(...a);`,
};
// A component's lifetime: made inside an effect root, which the test ends.
const mounted = `import { EditWaveform } from "./editWaveform.svelte";
export function mount(first) {
  let heard = $state.raw(first);
  let waveform;
  const end = $effect.root(() => void (waveform = new EditWaveform(() => heard)));
  return { waveform, end, plays: (now) => (heard = now) };
}`;
const hooks = `
import { stripTypeScriptTypes } from "node:module";
import { readFile } from "node:fs/promises";
import { compileModule } from ${JSON.stringify(import.meta.resolve("svelte/compiler"))};
const fakes = ${JSON.stringify(fakes)};
const mounted = ${JSON.stringify(mounted)};
export async function resolve(specifier, context, next) {
  if (specifier.endsWith("/mounted.svelte.ts")) return { url: specifier, shortCircuit: true };
  if (fakes[specifier])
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

const settle = () => new Promise((resolve) => setTimeout(resolve, 0));
/** The reads of a VOD's levels the page waits on; answered, all its levels are `level`.
 *  @type {{ id: number, answer: (level: number) => Promise<void> }[]} */
const asked = [];
/** @type {Map<string, Set<(e: { payload: unknown }) => void>>} */
const listeners = new Map();
/** @type {any} */ (globalThis).shell = {
  /** @param {string} cmd @param {{ id: number }} args */
  async invoke(cmd, args) {
    if (cmd !== "peaks") throw new Error(`the page asked ${cmd}`);
    return new Promise((resolve) =>
      asked.push({ id: args.id, answer: (level) => (resolve(new Uint8Array(100).fill(level).buffer), settle()) }),
    );
  },
  /** @param {string} name @param {(e: { payload: unknown }) => void} handler */
  async listen(name, handler) {
    listeners.set(name, (listeners.get(name) ?? new Set()).add(handler));
    return () => listeners.get(name)?.delete(handler);
  },
};
/** The app says VOD `id` changed. @param {number} id */
const changed = async (id) => {
  for (const handler of listeners.get("vod") ?? []) handler({ payload: { id } });
  await settle();
};
/** The one read the page is waiting on, taken. */
const next = () => {
  assert.equal(asked.length, 1, `asked ${asked.length} times`);
  return /** @type {(typeof asked)[number]} */ (asked.shift());
};

const { mount } = await import(new URL("./mounted.svelte.ts", import.meta.url).href);
/** 0.2 s of VOD 7, then 0.1 s of VOD 8: three levels. */
const PLAYS = [
  { vodId: 7, from: 1, length: 0.2 },
  { vodId: 8, from: 0, length: 0.1 },
];
/** An edit of both open, with no levels for 7 yet and 5s for 8. */
async function open() {
  const { waveform, end, plays } = mount(PLAYS);
  await settle();
  await asked.shift()?.answer(0);
  await asked.shift()?.answer(5);
  return { levels: () => [...waveform.levels], end, plays };
}
beforeEach(() => {
  asked.length = 0;
});

test("an open edit's waveform comes once its VOD's audio is fetched", async () => {
  const { levels, end } = await open();
  assert.deepEqual(levels(), [0, 0, 5]);
  await changed(7);
  const read = next();
  assert.equal(read.id, 7, "only the VOD that changed");
  assert.deepEqual(levels(), [0, 0, 5], "as it was, till they're read");
  await read.answer(9);
  assert.deepEqual(levels(), [9, 9, 5]);
  end();
});

test("levels read before the last change never replace those read after it", async () => {
  const { levels, end } = await open();
  await changed(7);
  const older = next();
  await changed(7);
  await next().answer(9);
  await older.answer(3);
  assert.deepEqual(levels(), [9, 9, 5]);
  end();
});

test("another VOD's change, or a piece moved, reads no levels again", async () => {
  const { levels, end, plays } = await open();
  await changed(6);
  plays([PLAYS[1], PLAYS[0]]);
  await settle();
  assert.equal(asked.length, 0);
  assert.deepEqual(levels(), [5, 0, 0]);
  end();
  await changed(7);
  assert.equal(asked.length, 0, "nor once the edit is closed");
});

test("a VOD changed while no piece plays it is read again once one does", async () => {
  const { levels, end, plays } = await open();
  plays([PLAYS[1]]);
  await settle();
  await changed(7);
  assert.equal(asked.length, 0, "not till it's played");
  plays(PLAYS);
  await settle();
  await next().answer(9);
  assert.deepEqual(levels(), [9, 9, 5]);
  end();
});

// Source: editWaveform.svelte.ts: "a long recording's ... holds up no other's".
test("each VOD's levels show as they're read, and another edit's none of them", async () => {
  const { waveform, end, plays } = mount(PLAYS);
  await settle();
  const [seven, eight] = asked.splice(0);
  await eight.answer(5);
  assert.deepEqual([...waveform.levels], [0, 0, 5]);
  await seven.answer(9);
  assert.deepEqual([...waveform.levels], [9, 9, 5]);
  plays([{ vodId: 9, from: 0, length: 0.3 }]);
  await settle();
  assert.deepEqual([...waveform.levels], [], "none of its own are read yet");
  end();
});

// Source: editWaveform.svelte.ts: "From its own time to the next one's".
test("many short pieces' levels stay on their pieces", async () => {
  const piece = (/** @type {number} */ vodId) => ({ vodId, from: 0, length: 0.14 });
  const { waveform, end } = mount([7, 8, 7, 8].map(piece));
  await settle();
  await asked.shift()?.answer(9);
  await asked.shift()?.answer(5);
  // 0.56 s of them, the last from 0.42 s.
  assert.deepEqual([...waveform.levels], [9, 5, 5, 9, 5, 5]);
  end();
});
