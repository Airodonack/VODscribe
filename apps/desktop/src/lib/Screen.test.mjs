// What shows in the player's box while something's open over it: Screen.svelte
// as it is but for its markup, there being no page to draw it on here, with the
// app's player faked.
// node --test apps/desktop/src/lib/Screen.test.mjs
import assert from "node:assert/strict";
import { register } from "node:module";
import { test } from "node:test";

const fakes = {
  "./api": `export const api = globalThis.app, pageView = () => null;
    export const events = { screenRefused: async () => () => {} };`,
  "./screenOverlay": "export const drawInPage = () => {};",
};
// The box and its canvas are on the page from the start, as the markup has them.
const drawn = `
  [box, still] = [globalThis.box, globalThis.canvas];
  globalThis.stillShown = () => stillShown;`;
const hooks = `
import { readFile } from "node:fs/promises";
import { compile } from ${JSON.stringify(import.meta.resolve("svelte/compiler"))};
const fakes = ${JSON.stringify(fakes)};
const module = (source) => ({ format: "module", source, shortCircuit: true });
export async function resolve(specifier, context, next) {
  if (fakes[specifier]) return { url: "data:text/javascript," + encodeURIComponent(fakes[specifier]), shortCircuit: true };
  // Svelte's own as in a window: its effects don't run in the one for a server.
  return next(specifier, { ...context, conditions: ["browser", ...context.conditions] });
}
export async function load(url, context, next) {
  if (!url.endsWith("/Screen.svelte")) return next(url, context);
  const scripts = (await readFile(new URL(url), "utf8")).match(/^([^]*<script lang="ts">[^]*?)<\\/script>/)[1];
  return module(compile(scripts + ${JSON.stringify(drawn)} + "</script>", { filename: url, generate: "client" }).js.code);
}`;
register("data:text/javascript," + encodeURIComponent(hooks), import.meta.url);

/** The page and the app, as far as the script uses them. @type {any} */
const page = globalThis;
const at = (/** @type {number} */ left) => ({
  ...{ left, right: left + 100, top: 0, bottom: 100 },
  ...{ x: left, y: 0, width: 100, height: 100 },
});
/** What's open over the page. @type {object[]} */
let open = [];
const dialog = { getBoundingClientRect: () => at(50) };
class Observer {
  observe() {}
  disconnect() {}
}
page.box = { isConnected: true, parentElement: null, getBoundingClientRect: () => at(0) };
page.canvas = { getContext: () => ({ putImageData() {} }) };
page.document = { documentElement: {}, querySelectorAll: () => open };
page.matchMedia = () => ({ addEventListener() {}, removeEventListener() {} });
page.MutationObserver = page.ResizeObserver = Observer;
page.ImageData = class {};
/** The page's next frame. @type {(() => void) | null} */
let tick = null;
page.requestAnimationFrame = (/** @type {() => void} */ f) => ((tick = f), 1);
page.cancelAnimationFrame = () => (tick = null);
/** Whether the app's player has a frame to show, how often it was asked for it, and where it was told to draw. */
const app = { frame: false, asked: 0, told: /** @type {(object | null)[]} */ ([]) };
page.app = {
  playerStill: async () => {
    app.asked++;
    if (!app.frame) return new ArrayBuffer(0);
    const bytes = new DataView(new ArrayBuffer(8 + 3));
    bytes.setUint32(0, 1, true);
    bytes.setUint32(4, 1, true);
    return bytes.buffer;
  },
  setScreen: async (/** @type {object | null} */ rect) => void app.told.push(rect),
};
const { default: Screen } = await import(/** @type {string} */ ("./Screen.svelte"));
const { effect_root, get, set, state, flush } = await import(/** @type {string} */ ("svelte/internal/client"));

/** A frame of the page, and what was asked in it answered. */
async function frame() {
  tick?.();
  for (let i = 0; i < 5; i++) await null;
}

/** The player's box, `hidden` while its player has no frame to show: `becomes` sets that, `close` takes it away.
 *  @param {boolean} hidden */
function made(hidden) {
  Object.assign(app, { frame: !hidden, asked: 0, told: [] });
  const is = state(hidden);
  const props = {};
  Object.defineProperty(props, "hidden", { get: () => get(is) });
  const close = effect_root(() => void Screen(null, props));
  flush();
  return {
    close,
    becomes(/** @type {boolean} */ to) {
      app.frame = !to;
      set(is, to);
      flush();
    },
  };
}

// Screen.svelte: "the frame showing then stays in the box, drawn by the page, rather than black".
test("with a dialog open over the player before its first frame, the frame shows once there is one", async (t) => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const player = made(true);
  await frame();
  open = [dialog];
  for (let i = 0; i < 30; i++) await frame();
  assert.deepEqual([page.stillShown(), app.asked], [false, 0], "nothing to show yet: the page's own shows");
  player.becomes(false);
  // Not there to draw yet as it says so: asked for again a little later, not at each frame of the page.
  app.frame = false;
  for (let i = 0; i < 30; i++) await frame();
  assert.deepEqual([page.stillShown(), app.asked], [false, 1]);
  app.frame = true;
  t.mock.timers.tick(1000);
  for (let i = 0; i < 30; i++) await frame();
  assert.deepEqual([page.stillShown(), app.asked], [true, 2]);
  assert.ok(app.told.every((rect) => rect === null));
  // Closed: the app draws it again.
  open = [];
  await frame();
  assert.equal(page.stillShown(), false);
  assert.ok(app.told.at(-1));
  player.close();
});

test("a frame that comes as the dialog closes isn't left in the box", async () => {
  const player = made(true);
  await frame();
  open = [dialog];
  await frame();
  player.becomes(false);
  tick?.();
  open = [];
  tick?.();
  await frame();
  assert.equal(page.stillShown(), false);
  player.close();
});

test("a dialog opened over a picture showing has its frame drawn once, then the app's hidden", async () => {
  const player = made(false);
  await frame();
  assert.ok(app.told.at(-1));
  open = [dialog];
  for (let i = 0; i < 30; i++) await frame();
  assert.deepEqual([page.stillShown(), app.asked, app.told.at(-1)], [true, 1, null]);
  open = [];
  player.close();
});
