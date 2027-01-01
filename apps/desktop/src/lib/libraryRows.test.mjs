// What a click on a row of the library does (Library.svelte), as it is but for
// its markup, there being no page to draw it on here: the rows, the keys'
// focus and the click are stand-ins, what's picked is the real store's.
// node --test apps/desktop/src/lib/libraryRows.test.mjs
import assert from "node:assert/strict";
import { register } from "node:module";
import { beforeEach, test } from "node:test";

/** What the specs share with the page's faked imports. @type {any} */
const page = globalThis;

const component = "export default function Part() {}";
const nothing = (/** @type {string[]} */ ...names) => names.map((n) => `export const ${n} = () => {};`).join("\n");
const fakes = {
  "@tauri-apps/api/app": `export const getVersion = async () => "";`,
  "@tauri-apps/api/webview": `export const getCurrentWebview = () => ({ onDragDropEvent: async () => () => {} });`,
  "@tauri-apps/api/window": `export const getCurrentWindow = () => ({ scaleFactor: async () => 1 });`,
  "@tauri-apps/plugin-dialog": nothing("open"),
  "@tauri-apps/plugin-opener": nothing("openUrl"),
  "svelte/animate": nothing("flip"),
  "./actions": nothing("actionsFor"),
  "./adder.svelte": `export class Adder { pending = []; adding = false; error = null; takeUp() {} } export const pickerFailed = () => "";`,
  "./annotated.svelte": `export const annotated = {};`,
  "./api": `export const api = {};`,
  "./bulk": `export const chosenToTranscribe = () => globalThis.toTranscribe();
    ${nothing("carryEntries", "chosenEntries", "removeAllSaid", "removeChosenEntries", "transcribeChosen")}`,
  "./clips.svelte": `export const clips = { carryingAny: false };`,
  "./demo": `export const DEMO = false; ${nothing("demoOff")}`,
  "./dragout": nothing("backDropped", "backLeft", "backOver", "draggingOut", "isOutgoing"),
  "./edits.svelte": `export const edits = { openId: null };`,
  "./keys.svelte": nothing("is", "keyHint"),
  "./links": `export const AUTHOR = "", SITE = ""; ${nothing("releaseNotes")}`,
  "./offers.svelte": `export const offers = {};`,
  "./platform": nothing("asDropped", "dragPoint", "fromSite"),
  "./pressToDrag": nothing("pressToDrag"),
  "./readAhead": nothing("readAhead"),
  "./refresh.svelte": nothing("refreshDetails"),
  "./resting": nothing("restOver"),
};
// What a spec does to the page, and sees of it.
const look = `{ click: onRowClick, rows: reorder.rows, together, lit: () => transcribeLit }`;
const hooks = `
import { stripTypeScriptTypes } from "node:module";
import { readFile } from "node:fs/promises";
import { compile, compileModule } from ${JSON.stringify(import.meta.resolve("svelte/compiler"))};
const fakes = ${JSON.stringify(fakes)}, look = ${JSON.stringify(look)}, component = ${JSON.stringify(component)};
const module = (source) => ({ format: "module", source, shortCircuit: true });
export async function resolve(specifier, context, next) {
  const fake =
    (context.parentURL?.endsWith("/Library.svelte") || specifier === "./keys.svelte") &&
    (fakes[specifier] ?? (/^\\.\\/[A-Z]\\w*\\.svelte$/.test(specifier) ? component : undefined));
  if (fake) return { url: "data:text/javascript," + encodeURIComponent(fake), shortCircuit: true };
  // Svelte's own as in a window: its effects don't run in the one for a server.
  const at = { ...context, conditions: ["browser", ...context.conditions] };
  const ours = /^\\.\\/[a-z]\\w*(\\.svelte)?$/.test(specifier) && context.parentURL?.startsWith("file:");
  return next(ours ? specifier + ".ts" : specifier, at);
}
export async function load(url, context, next) {
  if (url.endsWith("/Library.svelte")) {
    const source = await readFile(new URL(url), "utf8");
    const [shared, own] = [...source.matchAll(/<script[^>]*>([^]*?)<\\/script>/g)].map((m) => m[1]);
    const text = '<script module lang="ts">' + shared + '</script><script lang="ts">' + own + "\\nexport const look = " + look + ";</script>";
    return module(compile(text, { filename: url, generate: "client" }).js.code);
  }
  if (!url.endsWith(".svelte.ts")) return next(url, context);
  const js = stripTypeScriptTypes(await readFile(new URL(url), "utf8"), { mode: "transform" });
  return module(compileModule(js, { filename: url, generate: "client" }).js.code);
}`;
register("data:text/javascript," + encodeURIComponent(hooks), import.meta.url);

page.document = { body: { classList: { toggle() {}, remove() {} } }, addEventListener() {}, removeEventListener() {} };
page.window = { addEventListener() {}, removeEventListener() {} };
// (Not typed: a component's script runs alone here, with no page to mount it on.)
const { effect_root, flush, proxy } = await import(/** @type {any} */ ("svelte/internal/client"));
/** Those picked that can be transcribed (bulk.ts `chosenToTranscribe`). */
const chosen = proxy({ vods: /** @type {object[]} */ ([]) });
page.toTranscribe = () => chosen.vods;
const { library } = await import("./selection.svelte.ts");
const { default: Library } = await import("./Library.svelte");

/** The library's props, as the app has them. */
const open = proxy({ id: /** @type {number | null} */ (null) });
const rowOf = (/** @type {number} */ id) => ({ kind: "vod", vod: { id, transcribed: "none", status: "none" } });
const rows = [1, 2, 3, 4].map(rowOf);
/** What the library lists now. */
const listed = proxy({ rows });
/** @type {any} */
let its;
effect_root(() => {
  const props = {
    get rows() {
      return listed.rows;
    },
    get selectedId() {
      return open.id;
    },
    onselect: (/** @type {number | null} */ id) => (open.id = id),
  };
  its = /** @type {any} */ (Library)(null, props).look;
});
/** The row whose title has the keys. @type {number | null} */
let focused = null;
for (const { vod } of rows)
  its.rows[vod.id] = { querySelector: () => ({ focus: () => (focused = vod.id) }), getBoundingClientRect: () => null };

beforeEach(() => {
  open.id = focused = null;
  library.clear();
  flush();
});

/** A click on VOD `id`'s row, on its `on`: what the row makes of it, then, if
 *  it's left to it, what's under the pointer does: the row opens, or closes.
 *  @param {number} id @param {object} [how] @param {"title" | "beside its buttons" | "a button"} [on] */
function click(id, how = {}, on = "title") {
  const inside = { title: "", "beside its buttons": ".actions", "a button": ".actions, .actions button" }[on];
  let stopped = false;
  const target = { closest: (/** @type {string} */ what) => (inside.split(", ").includes(what) ? {} : null) };
  const stop = () => (stopped = true);
  its.click({ target, detail: 1, preventDefault() {}, stopPropagation: stop, ...how }, rows[id - 1]);
  if (!stopped && on !== "a button") open.id = open.id === id ? null : id;
  flush();
}
const picked = () => library.items.map((i) => i.id);

// CHANGELOG 0.6.0: "Ctrl-click (⌘ on a Mac) adds one to it or takes it out, Shift-click picks the run".
test("a row's space beside its buttons picks as the rest of it does", () => {
  click(1);
  click(2, { ctrlKey: true });
  click(3, { ctrlKey: true }, "beside its buttons");
  assert.deepEqual({ open: open.id, picked: picked() }, { open: 1, picked: [1, 2, 3] });
  click(1);
  click(4, { shiftKey: true }, "beside its buttons");
  assert.deepEqual({ open: open.id, picked: picked() }, { open: 1, picked: [1, 2, 3, 4] });
});

// Library.svelte: "The open row come in after it was opened": the app's answer to an add can be here before its news of it.
test("a VOD added is picked as if clicked, though its row comes in after it's opened", () => {
  click(1);
  open.id = 5;
  flush();
  listed.rows = [rowOf(5), ...rows];
  flush();
  assert.deepEqual(picked(), [5]);
  click(2, { ctrlKey: true });
  click(3, { ctrlKey: true });
  assert.deepEqual({ open: open.id, picked: picked() }, { open: 5, picked: [5, 2, 3] });
  // Taken out of the set by hand, it stays out as the list changes.
  click(2, { ctrlKey: true });
  click(3, { ctrlKey: true });
  library.click({ kind: "vod", id: 5 }, "toggle", []);
  flush();
  listed.rows = [...listed.rows];
  flush();
  assert.deepEqual(picked(), []);
  listed.rows = rows;
});

test("a click on a row's button is the button's alone", () => {
  click(1);
  click(3, { ctrlKey: true }, "a button");
  assert.deepEqual({ open: open.id, picked: picked() }, { open: 1, picked: [1] });
});

test("a double-click on a closed VOD's row opens it, and a click on the open one's closes it", () => {
  click(2, { detail: 1 });
  click(2, { detail: 2 });
  assert.equal(open.id, 2, "its second click doesn't close what the first opened");
  click(2, { detail: 1 });
  assert.equal(open.id, null);
});

// A button doesn't take the focus from the mouse in the web view of a Mac.
test("a row clicked on its title has the keys", () => {
  click(3);
  assert.equal(focused, 3);
  click(2, { ctrlKey: true });
  assert.equal(focused, 2, "picked with another, too");
});

// Library.svelte: "Transcribe on a VOD picked with others that can be: hovered, they all light up".
test("the rows Transcribe lights go out with what was picked, though the pointer hasn't left it", () => {
  chosen.vods = [rows[0].vod, rows[1].vod];
  flush();
  its.together(rows[0].vod).lit(true);
  assert.equal(its.lit(), true);
  chosen.vods = [];
  flush();
  chosen.vods = [rows[2].vod, rows[3].vod];
  flush();
  assert.equal(its.lit(), false, "two others picked aren't lit by a hover that's over");
});
