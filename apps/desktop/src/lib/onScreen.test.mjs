// Which document the page's keys act on, and what stays picked, by what's on
// screen: App.svelte as it is but for its markup, there being no page to draw
// it on here, with the real stores, undo.ts and api.ts, and the shell faked.
// node --test apps/desktop/src/lib/onScreen.test.mjs
import assert from "node:assert/strict";
import { register } from "node:module";
import { after, test } from "node:test";

// The component's own script, and what a spec looks at in it (`look`).
const looks = {
  "/App.svelte": `{ select, pick, play, playing: () => $state.snapshot(playing), undo: () => undoRedo(false), key: onWindowKey, search: (words) => (query = words), gone: () => (playing = null) }`,
};
const component = "export default function Part() {}";
const fakes = {
  "@tauri-apps/api/core": `export const invoke = (...a) => globalThis.shell.invoke(...a);
    export const convertFileSrc = (path) => path, isTauri = () => true;
    export class Resource {}
    export class Channel {}`,
  "@tauri-apps/api/event": `export const listen = async () => () => {};`,
  "@tauri-apps/api/window": `export const getCurrentWindow = () => ({ show: async () => {} });`,
};
const hooks = `
import { existsSync } from "node:fs";
import { stripTypeScriptTypes } from "node:module";
import { readFile } from "node:fs/promises";
import { compile, compileModule } from ${JSON.stringify(import.meta.resolve("svelte/compiler"))};
const fakes = ${JSON.stringify(fakes)}, looks = ${JSON.stringify(looks)}, component = ${JSON.stringify(component)};
const looked = (url) => Object.keys(looks).find((name) => url.endsWith(name));
export async function resolve(specifier, context, next) {
  if (fakes[specifier])
    return { url: "data:text/javascript," + encodeURIComponent(fakes[specifier]), shortCircuit: true };
  // Svelte's own as in a window: its effects don't run in the one for a server.
  const at = { ...context, conditions: ["browser", ...context.conditions] };
  if (!/^\\.\\.?\\//.test(specifier) || !context.parentURL?.includes("/src/lib/")) return next(specifier, at);
  const url = new URL(specifier, context.parentURL);
  return next(/\\.(ts|mjs)$/.test(specifier) || existsSync(url) ? specifier : specifier + ".ts", at);
}
export async function load(url, context, next) {
  if (!url.includes("/src/lib/")) return next(url, context);
  const module = (source) => ({ format: "module", source, shortCircuit: true });
  if (url.endsWith(".svelte")) {
    const source = await readFile(new URL(url), "utf8");
    const look = looked(url);
    const script = source.match(/<script lang="ts">([^]*?)<\\/script>/)[1];
    const parts = (source.match(/<script (lang="ts" module|module lang="ts")>[^]*?<\\/script>/) ?? [""])[0];
    if (!look && !parts) return module(component);
    const text = parts + '<script lang="ts">' + (look ? script + "\\nexport const look = " + looks[look] : "") + "</script>";
    return module(compile(text, { filename: url, generate: "client" }).js.code);
  }
  if (!url.endsWith(".ts")) return next(url, context);
  // The bundler's own: run from the source, where the app looks for no update.
  const text = (await readFile(new URL(url), "utf8")).replaceAll("import.meta.env.DEV", "true");
  const source = stripTypeScriptTypes(text, { mode: "transform" });
  return module(url.endsWith(".svelte.ts") ? compileModule(source, { filename: url, generate: "client" }).js.code : source);
}`;
register("data:text/javascript," + encodeURIComponent(hooks), import.meta.url);

/** The page's window, as far as the scripts use it: no frame is ever drawn. @type {any} */
const page = globalThis;
page.requestAnimationFrame = () => 0;
page.cancelAnimationFrame = () => {};
page.window = page;
page.addEventListener = page.removeEventListener = () => {};
page.getSelection = () => null;
const classes = { add() {}, remove() {}, toggle() {} };
page.document = {
  documentElement: { classList: classes, dataset: {}, style: {} },
  querySelector: () => null,
  querySelectorAll: () => [],
  createElement: () => ({ canPlayType: () => "" }),
  addEventListener() {},
  removeEventListener() {},
};
page.matchMedia = () => ({ matches: false, addEventListener() {}, removeEventListener() {} });

/** @param {number} id */
const vod = (id) => ({ id, platform: "twitch", title: `VOD ${id}`, listed: true, status: "done", duration: 60 });
const edit = { id: 5, title: "Best of", status: "none", revision: 1, pieces: 1, vod_ids: [1], snippet_of: null };
/** @type {Record<string, (args: any) => unknown>} */
const commands = {
  setup_status: () => ({ ready: true }),
  get_settings: () => ({ theme: "system" }),
  list_vods: () => [vod(1), vod(2)],
  library_order: () => [
    { kind: "vod", id: 1 },
    { kind: "vod", id: 2 },
    { kind: "edit", id: 5 },
  ],
  list_edits: () => [edit],
  get_edit: () => ({ edit, pieces: [{ id: 11, vod_id: 1, start: 0, end: 60 }] }),
  search: () => ({ query: {}, hits: [], truncated: false }),
  set_view: ({ view }) => void (inView = view),
  undo: ({ view }) => void undone.push(view),
  copy_items: ({ items }) => (copied.push(...items), items.map(() => STRETCH)),
  settings_set_aside: () => null,
  erase_outcome: () => null,
  self_updatable: () => false,
  updates_from: () => null,
};
/** The document the app was told is in view. @type {unknown} */
let inView = null;
/** The documents undo was asked for. @type {unknown[]} */
const undone = [];
/** What was copied, or cut, by the keys. @type {any[]} */
const copied = [];
const STRETCH = {
  kind: "stretch",
  title: null,
  first: { vodId: 1, vodTitle: "VOD 1", start: 1, end: 2 },
  pieces: 1,
  length: 1,
};
page.shell = {
  /** @param {string} name @param {unknown} args */
  invoke: async (name, args) => (commands[name] ? commands[name](args) : []),
};
const settle = (ms = 5) => new Promise((resolve) => setTimeout(resolve, ms));

const { effect_root } = await import(/** @type {string} */ ("svelte/internal/client"));
const { clips } = await import("./clips.svelte.ts");
const { cuts } = await import("./cuts.svelte.ts");
const { edits } = await import("./edits.svelte.ts");
/** @type {any} */
const { default: App } = await import("./App.svelte");
/** @type {any} */
let shown;
const end = effect_root(() => void (shown = App(null, {})));
await settle(50);
const { look } = shown;
after(end);

/** @type {import("./api").Doc} */
const EDIT = { kind: "edit", id: 5 };
/** A search for `words` typed, and its results up; none, and they go. @param {string} words */
async function results(words) {
  look.search(words);
  // Past the wait for more to be typed.
  await settle(200);
}
/** What Ctrl+Z is asked of now. */
async function undoes() {
  undone.length = 0;
  look.undo();
  await settle();
  return undone;
}

// App.svelte `onScreen`: "the VOD in the player's place ..., which a search's result plays without opening it".
test("Ctrl+Z with another VOD's search result playing undoes in that VOD, not the one open before", async () => {
  look.select(1);
  await settle();
  assert.deepEqual(await undoes(), [{ kind: "vod", id: 1 }]);
  look.play(2, 30);
  await settle();
  assert.deepEqual(await undoes(), [{ kind: "vod", id: 2 }]);
  // As the changes made there are its own.
  assert.deepEqual(inView, { kind: "vod", id: 2 });
});

// App.svelte `onScreen`: "the edit, or else the VOD in the player ...; with neither up (a search's results over an edit), the one open".
test("Ctrl+Z with a search's results over an edit undoes in the VOD playing there, or else in the edit", async () => {
  edits.openEdit(5);
  await settle();
  assert.deepEqual(await undoes(), [EDIT]);
  // VOD 2's player is back, the edit behind the results.
  await results("words");
  assert.deepEqual(await undoes(), [{ kind: "vod", id: 2 }]);
  look.gone();
  await settle();
  assert.deepEqual(await undoes(), [EDIT], "with nothing playing");
  await results("");
  assert.deepEqual(await undoes(), [EDIT]);
});

/** Ctrl and `key` pressed, the focus on nothing. @param {string} key */
async function ctrl(key) {
  look.key({ key, code: `Key${key.toUpperCase()}`, ctrlKey: true, target: null, preventDefault() {} });
  await settle();
}

// copyPaste.ts `clipboardKey`: "what's picked in an edit behind a search's results is let go, never copied or cut unseen".
test("Ctrl+X takes nothing out of an edit behind a search's results, and does out of the one shown", async () => {
  /** @type {any[]} */
  const removed = [];
  commands.remove_from_edit = (/** @type {any} */ args) => (removed.push(args), commands.get_edit(args));
  // As the edit's own view shows it.
  cuts.openDoc(EDIT);
  clips.openEdit(EDIT.id);
  cuts.selection = { start: 1, end: 2 };
  await results("words");
  await ctrl("x");
  assert.deepEqual([copied, removed], [[], []]);
  await results("");
  cuts.selection = { start: 1, end: 2 };
  await ctrl("x");
  assert.deepEqual([copied.length, removed.length], [1, 1]);
});

// App.svelte: a VOD's row closed in the library leaves the player, with its timeline and clip bar, where it was.
test("Ctrl+C copies from the VOD in the player with its row closed", async () => {
  look.select(1);
  await settle();
  look.select(null);
  await settle();
  // As the player shows it.
  cuts.openDoc({ kind: "vod", id: 1 });
  clips.open(1, false);
  copied.length = 0;
  cuts.selection = { start: 1, end: 2 };
  await ctrl("c");
  assert.deepEqual(copied, [{ kind: "range", vodId: 1, start: 1, end: 2 }]);
});

// App.svelte `pick`: "One added by a link to a moment (`at`) opens there, paused, and is still left where it was".
test("a VOD added by a link to a moment opens there, paused, over whatever was open", async () => {
  const { nav } = await import("./nav.svelte.ts");
  const there = { vodId: 2, at: { time: 30, play: false } };
  edits.openEdit(5);
  await settle();
  look.pick(2, 30);
  await settle();
  assert.deepEqual(look.playing(), there);
  assert.equal(edits.openId, null);
  assert.deepEqual(inView, { kind: "vod", id: 2 });
  // Its link pasted again with it open, at another moment, then at its start.
  nav.note({ kind: "vod", id: 2 }, { time: 45 });
  look.pick(2, 0);
  assert.deepEqual(look.playing(), { ...there, at: { time: 0, play: false } });
  nav.note({ kind: "vod", id: 2 }, { time: 0 });
  assert.equal(nav.lastSeen({ kind: "vod", id: 2 })?.time, 45);
  // Without a time, it stays as it is; another opens where it was left.
  look.pick(2);
  assert.deepEqual(look.playing(), { ...there, at: { time: 0, play: false } });
  look.pick(1);
  assert.deepEqual(look.playing(), { vodId: 1, at: null });
  await settle();
});
