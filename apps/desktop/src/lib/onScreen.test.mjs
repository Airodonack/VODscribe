// Which document the page's keys act on, and what stays picked, by what's on
// screen: App.svelte as it is but for its markup, there being no page to draw
// it on here, with the real stores, undo.ts and api.ts, and the shell faked.
// node --test apps/desktop/src/lib/onScreen.test.mjs
import assert from "node:assert/strict";
import { register } from "node:module";
import { after, test } from "node:test";

// The component's own script, and what a spec looks at in it (`look`).
const looks = {
  "/App.svelte": `{ select, play, undo: () => undoRedo(false), search: (words) => (query = words), gone: () => (playing = null) }`,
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
  settings_set_aside: () => null,
  erase_outcome: () => null,
  self_updatable: () => false,
  updates_from: () => null,
};
/** The document the app was told is in view. @type {unknown} */
let inView = null;
/** The documents undo was asked for. @type {unknown[]} */
const undone = [];
page.shell = {
  /** @param {string} name @param {unknown} args */
  invoke: async (name, args) => (commands[name] ? commands[name](args) : []),
};
const settle = (ms = 5) => new Promise((resolve) => setTimeout(resolve, ms));

const { effect_root } = await import(/** @type {string} */ ("svelte/internal/client"));
const { cuts } = await import("./cuts.svelte.ts");
const { edits } = await import("./edits.svelte.ts");
const { snippets } = await import("./selection.svelte.ts");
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
