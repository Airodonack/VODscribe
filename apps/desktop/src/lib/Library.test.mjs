// Where the library's pane (Library.svelte) says a drag of ours is as it
// comes back over the window, with the app and the rest of the page faked, on
// each system.
// node --test apps/desktop/src/lib/Library.test.mjs
import assert from "node:assert/strict";
import { register } from "node:module";
import { test } from "node:test";

/** @typedef {{ type: string, paths?: string[], position?: { x: number, y: number } }} Payload */
/** @typedef {[number, number] | "left" | ["dropped", number, number]} Heard */
const fake = {
  /** What the page does once it's on screen (`onMount`). @type {(() => unknown) | null} */
  mounted: null,
  /** What the page hears the window's drags with. @type {((e: { payload: Payload }) => void) | null} */
  drag: null,
  /** The window's own scale, as Tauri says it. */
  windowScale: 1,
  /** Where the drag was said to be. @type {Heard[]} */
  heard: [],
};
Object.assign(globalThis, { fake });

const empty = "export default function Empty() {}";
// The page's imports, faked: only what it uses as it starts does anything.
const fakes = {
  svelte: `export const onMount = (cb) => void (globalThis.fake.mounted = cb);
    export const tick = async () => {}; export const untrack = (cb) => cb();`,
  "svelte/animate": `export const flip = () => ({});`,
  "@tauri-apps/api/app": `export const getVersion = async () => "";`,
  "@tauri-apps/api/webview": `export const getCurrentWebview = () => ({
    onDragDropEvent: async (cb) => ((globalThis.fake.drag = cb), () => {}),
  });`,
  "@tauri-apps/api/window": `export const getCurrentWindow = () => ({ scaleFactor: async () => globalThis.fake.windowScale });`,
  "@tauri-apps/plugin-dialog": `export const open = async () => null;`,
  "./openLink": `export const openLink = () => {};`,
  "./dragout": `export const draggingOut = () => true; export const isOutgoing = () => true;
    export const backOver = (x, y) => void globalThis.fake.heard.push([x, y]);
    export const backLeft = () => void globalThis.fake.heard.push("left");
    export const backDropped = (x, y) => void globalThis.fake.heard.push(["dropped", x, y]);`,
  "./api": `export const api = {};`,
  "./demo": `export const DEMO = false; export const demoOff = () => ({});`,
  "./links": `export const AUTHOR = ""; export const SITE = ""; export const releaseNotes = () => "";`,
  "./adder.svelte": `export class Adder { pending = []; adding = false; error = null; takeUp() {} } export const pickerFailed = () => "";`,
  "./annotated.svelte": `export const annotated = {};`,
  "./reorder.svelte": `export class Reorder { order = []; rows = {}; }`,
  "./clips.svelte": `export const clips = { carryingAny: false };`,
  "./edits.svelte": `export const edits = { openId: null };`,
  "./bulk": `const none = () => []; export const carryEntries = none, chosenEntries = none, chosenToTranscribe = none,
    removeAllSaid = none, removeChosenEntries = none, transcribeChosen = none;`,
  "./actions": `export const actionsFor = () => [];`,
  "./offers.svelte": `export const offers = {};`,
  "./refresh.svelte": `export const refreshDetails = () => {};`,
  "./insideDrag": `export class InsideDrag {}`,
  "./pressToDrag": `export const pressToDrag = () => {};`,
  "./readAhead": `export const readAhead = async () => {};`,
  "./resting": `export const restOver = () => {};`,
  "./keys.svelte": `export const keyHint = () => "";`,
  "./selection.svelte": `export const library = { follow() {}, picking: false }; export const background = () => false;
    export const count = () => "", dragBox = () => {}, howOf = () => "plain", overlaps = () => false;`,
};
// "./platform" is the page's own, on the system named in the page's URL
// (`?windows`), so each system gets a page of its own.
const hooks = `
import { readFile } from "node:fs/promises";
import { compile } from ${JSON.stringify(import.meta.resolve("svelte/compiler"))};
const fakes = ${JSON.stringify(fakes)};
const PLATFORM = { windows: "Win32", mac: "MacIntel", linux: "Linux x86_64" };
const page = (url) => url?.split("?")[0].endsWith("/Library.svelte");
const module = (code) => ({ url: "data:text/javascript," + encodeURIComponent(code), shortCircuit: true });
export async function resolve(specifier, context, next) {
  if (!page(context.parentURL)) return next(specifier, context);
  if (specifier === "./platform") return next("./platform.ts" + new URL(context.parentURL).search, context);
  if (fakes[specifier]) return module(fakes[specifier]);
  if (specifier.endsWith(".svelte")) return module(${JSON.stringify(empty)});
  return next(specifier, context);
}
export async function load(url, context, next) {
  const { search, pathname } = new URL(url);
  if (pathname.endsWith("/platform.ts") && search) {
    const own = await next(url, context);
    const navigator = { platform: PLATFORM[search.slice(1)], userAgent: "" };
    return { ...own, source: "const navigator = " + JSON.stringify(navigator) + ";" + own.source };
  }
  if (!page(url)) return next(url, context);
  const { js } = compile(await readFile(new URL(url), "utf8"), { filename: pathname, generate: "server" });
  return { format: "module", source: js.code, shortCircuit: true };
}`;
register("data:text/javascript," + encodeURIComponent(hooks), import.meta.url);

const { render } = await import("svelte/server");
const settled = () => new Promise((r) => setTimeout(r));

/** The page on `os`, on screen, in a window of scale `windowScale` whose page
 *  has `devicePixelRatio` `ratio`: what hears its drags.
 *  @param {string} os @param {number} windowScale @param {number} ratio */
async function on(os, windowScale, ratio) {
  Object.assign(fake, { windowScale, mounted: null, drag: null, heard: [] });
  Object.assign(globalThis, { devicePixelRatio: ratio });
  const { default: page } = await import(`./Library.svelte?${os}`);
  const nothing = () => {};
  const props = { rows: [], selectedId: null, onselect: nothing, onreorder: nothing, onopenedit: nothing };
  void render(page, { props }).body;
  fake.mounted?.();
  await settled();
  return (/** @type {Payload} */ payload) => fake.drag?.({ payload });
}

// What each system gives for one place, 300 pixels of the page across and 200
// down: Windows the screen's pixels, macOS and GTK their own, which are
// `windowScale` of the screen's. Text made larger on Linux makes the page's
// pixels larger, not GTK's.
for (const [os, how, windowScale, ratio, given] of /** @type {const} */ ([
  ["windows", "at 100%", 1, 1, [300, 200]],
  ["windows", "at 150%", 1.5, 1.5, [450, 300]],
  ["mac", "on a Retina screen", 2, 2, [300, 200]],
  ["mac", "on another screen", 1, 1, [300, 200]],
  ["linux", "at 100%", 1, 1, [300, 200]],
  ["linux", "at 200%", 2, 2, [300, 200]],
  ["linux", "with text at 150%", 1, 1.5, [450, 300]],
  ["linux", "at 200% with text at 150%", 2, 3, [450, 300]],
]))
  test(`${os} ${how}: a clip dragged out and back is where the pointer is`, async () => {
    const tell = await on(os, windowScale, ratio);
    const position = { x: given[0], y: given[1] };
    tell({ type: "enter", paths: ["/c.mp4"], position });
    tell({ type: "over", position });
    tell({ type: "leave" });
    tell({ type: "drop", paths: ["/c.mp4"], position });
    assert.deepEqual(fake.heard, [[300, 200], [300, 200], "left", ["dropped", 300, 200]]);
  });

test("the window moved to a screen of another scale: a drag back over it is where the pointer is", async () => {
  const tell = await on("mac", 1, 1);
  Object.assign(fake, { windowScale: 2 });
  Object.assign(globalThis, { devicePixelRatio: 2 });
  tell({ type: "enter", paths: ["/c.mp4"], position: { x: 10, y: 10 } });
  await settled();
  tell({ type: "over", position: { x: 300, y: 200 } });
  assert.deepEqual(fake.heard.at(-1), [300, 200]);
});
