// The open edit's captions (editCaptions.svelte.ts) with the store of edits
// and the page's own api.ts, the app faked: each read is answered when the
// test says, and the app's events are told when the test says.
// node --test apps/desktop/src/lib/editCaptions.test.mjs
import assert from "node:assert/strict";
import { register } from "node:module";
import { beforeEach, test } from "node:test";

const fakes = {
  "@tauri-apps/api/core": `export const invoke = (...a) => globalThis.shell.invoke(...a);`,
  "@tauri-apps/api/event": `export const listen = (...a) => globalThis.shell.listen(...a);`,
};
// A component's lifetime: made inside an effect root, which the test ends.
const mounted = `import { EditCaptions } from "./editCaptions.svelte";
export function mount() {
  let captions;
  const end = $effect.root(() => void (captions = new EditCaptions()));
  return { captions, end };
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
/** The edits as the app has them: 1 uses VOD 7, 2 VOD 8. */
const all = [
  { id: 1, title: "One", status: "none", revision: 1, snippet_of: null, vod_ids: [7] },
  { id: 2, title: "Two", status: "none", revision: 1, snippet_of: null, vod_ids: [8] },
];
/** The reads of an edit's captions the page waits on. @type {{ id: number, answer: (text: string) => Promise<void> }[]} */
const asked = [];
/** @type {Map<string, Set<(e: { payload: unknown }) => void>>} */
const listeners = new Map();
/** @type {any} */ (globalThis).shell = {
  /** @param {string} cmd @param {{ id: number }} args */
  async invoke(cmd, args) {
    if (cmd === "list_edits") return all;
    if (cmd === "get_edit") return { edit: all.find((e) => e.id === args.id), pieces: [] };
    if (cmd !== "edit_captions") return null;
    return new Promise((resolve) =>
      asked.push({ id: args.id, answer: (text) => (resolve([{ start: 0, end: 1, text }]), settle()) }),
    );
  },
  /** @param {string} name @param {(e: { payload: unknown }) => void} handler */
  async listen(name, handler) {
    listeners.set(name, (listeners.get(name) ?? new Set()).add(handler));
    return () => listeners.get(name)?.delete(handler);
  },
};
/** The app says `name` of `payload`. @param {string} name @param {unknown} payload */
const tell = async (name, payload) => {
  for (const handler of listeners.get(name) ?? []) handler({ payload });
  await settle();
};
/** The one read the page is waiting on, taken. */
const next = () => {
  assert.equal(asked.length, 1, `asked ${asked.length} times`);
  return /** @type {(typeof asked)[number]} */ (asked.shift());
};

const { edits } = await import("./edits.svelte.ts");
const { mount } = await import(new URL("./mounted.svelte.ts", import.meta.url).href);
edits.start();
await settle();

/** Edit 1 open, its first captions read: its captions now, and `end`. */
async function open() {
  edits.openEdit(1);
  const { captions, end } = mount();
  await settle();
  // Its details come as it opens: what's asked before and after them.
  while (asked.length) await asked.shift()?.answer("before");
  return { shown: () => captions.cues.map((/** @type {{ text: string }} */ c) => c.text), end };
}
beforeEach(() => {
  asked.length = 0;
});

test("an open edit's captions come once a VOD it uses is transcribed", async () => {
  const { shown, end } = await open();
  await tell("vod", { id: 7 });
  await next().answer("transcribed");
  assert.deepEqual(shown(), ["transcribed"]);
  end();
});

test("another VOD's transcription, or a line's progress, reads nothing", async () => {
  const { end } = await open();
  await tell("vod", { id: 8 });
  await tell("vod-progress", [7, 1, "transcribing", 0.4]);
  assert.equal(asked.length, 0);
  end();
});

test("another edit's own news reads nothing", async () => {
  const { end } = await open();
  await tell("edit", { ...all[1], status: "cutting" });
  assert.equal(asked.length, 0);
  end();
});

// editCaptions.svelte.ts: "one read at a time and the newest winning
// (latest.ts), so nudges a held key makes don't line up reads".
test("changes while captions are read are read once, after, and what was read before them isn't shown", async () => {
  const { shown, end } = await open();
  await tell("vod", { id: 7 });
  const older = next();
  for (let i = 0; i < 20; i++) await tell("vod", { id: 7 });
  assert.equal(asked.length, 0, "one read at a time");
  await older.answer("older");
  assert.deepEqual(shown(), ["before"]);
  await next().answer("newer");
  assert.deepEqual(shown(), ["newer"]);
  assert.equal(asked.length, 0, "one read for all of them");
  end();
});

// Source: editCaptions.svelte.ts: "Another edit's go at once, not when its own are read".
test("the captions of an edit go as another is opened, before that one's are read", async () => {
  const { shown, end } = await open();
  assert.deepEqual(shown(), ["before"]);
  await tell("edit", { ...all[0], status: "cutting" });
  assert.deepEqual(shown(), ["before"], "its own news leaves them");
  edits.openEdit(2);
  await settle();
  assert.deepEqual(shown(), []);
  end();
});

test("an answer for an edit closed since isn't shown in the next one", async () => {
  const { shown, end } = await open();
  await tell("vod", { id: 7 });
  const first = next();
  edits.openEdit(2);
  await settle();
  await first.answer("one");
  assert.deepEqual(shown(), []);
  const second = /** @type {(typeof asked)[number]} */ (asked.pop());
  assert.equal(second.id, 2);
  await second.answer("two");
  assert.deepEqual(shown(), ["two"]);
  // Edit 1's VOD is no longer the open edit's.
  asked.length = 0;
  await tell("vod", { id: 7 });
  assert.equal(asked.length, 0);
  end();
});
