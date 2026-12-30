// The caption over the player's picture (screenOverlay.ts) as the window
// moves to a screen of another scale (pixelRatio.svelte.ts), in an effect as
// NativePlayer draws it; the screen's scale, the canvas and the app faked.
// node --test apps/desktop/src/lib/pixelRatio.test.mjs
import assert from "node:assert/strict";
import { register } from "node:module";
import { test } from "node:test";

const drawing = `import * as overlay from "./screenOverlay";
export const draw = (text) =>
  $effect.root(() => { $effect(() => overlay.show(overlay.caption(text, 640, 360, false))); });`;
const hooks = `
import { stripTypeScriptTypes } from "node:module";
import { readFile } from "node:fs/promises";
import { compileModule } from ${JSON.stringify(import.meta.resolve("svelte/compiler"))};
const fakes = {
  "@tauri-apps/api/core": "export const invoke = async (command, args, options) => globalThis.invoked(command, args, options);",
  "@tauri-apps/api/event": "export const listen = async () => () => {};",
};
export async function resolve(specifier, context, next) {
  if (specifier.endsWith("/drawing.svelte.ts")) return { url: specifier, shortCircuit: true };
  if (fakes[specifier])
    return { url: "data:text/javascript," + encodeURIComponent(fakes[specifier]), shortCircuit: true };
  if (specifier.startsWith("./") && !/\\.(ts|js|mjs)$/.test(specifier) && context.parentURL?.startsWith("file:"))
    return next(specifier + ".ts", context);
  return next(specifier, context);
}
export async function load(url, context, next) {
  if (!url.endsWith(".svelte.ts")) return next(url, context);
  const file = url.endsWith("/drawing.svelte.ts")
    ? ${JSON.stringify(drawing)}
    : await readFile(new URL(url), "utf8");
  const source = stripTypeScriptTypes(file, { mode: "transform" });
  const { js } = compileModule(source, { filename: url, generate: "client" });
  return { format: "module", source: js.code, shortCircuit: true };
}`;
register("data:text/javascript," + encodeURIComponent(hooks), import.meta.url);

/** @type {any} */
const page = globalThis;
const settle = () => new Promise((resolve) => setTimeout(resolve, 0));

/** The queries asked, each told once when its answer changes, as a web view does.
 *  @type {{ within: [number, number], was: boolean, told: (() => void)[] }[]} */
const queries = [];
const matches = (/** @type {[number, number]} */ [least, most]) =>
  page.devicePixelRatio >= least && page.devicePixelRatio <= most;
page.matchMedia = (/** @type {string} */ query) => {
  const [, least, most] =
    /min-device-pixel-ratio: ([\d.]+)\) and .*max-device-pixel-ratio: ([\d.]+)\)/.exec(query) ?? [];
  const made = {
    within: /** @type {[number, number]} */ ([+least, +most]),
    was: true,
    told: /** @type {any[]} */ ([]),
  };
  made.was = matches(made.within);
  queries.push(made);
  return { addEventListener: (/** @type {string} */ _, /** @type {() => void} */ told) => made.told.push(told) };
};
/** The window is on a screen of `scale` now. @param {number} scale */
async function movedTo(scale) {
  page.devicePixelRatio = scale;
  for (const query of [...queries]) {
    if (matches(query.within) === query.was) continue;
    query.was = !query.was;
    query.told.splice(0).forEach((told) => told());
  }
  await settle();
}

page.devicePixelRatio = 1;
page.window = page;
page.innerHeight = 800;
page.getComputedStyle = () => ({ fontFamily: "sans-serif" });
page.document = {
  body: {},
  createElement() {
    const canvas = { width: 0, height: 0, getContext: () => pen };
    const pen = new Proxy(
      {},
      {
        get: (_, name) =>
          name === "measureText"
            ? (/** @type {string} */ text) => ({ width: text.length * 10 })
            : name === "getImageData"
              ? () => ({ data: new Uint8ClampedArray(canvas.width * canvas.height * 4) })
              : () => {},
        set: () => true,
      },
    );
    return canvas;
  },
};
/** How many of the screen's pixels wide each caption sent to the app is, its box's width in the page's beside it.
 *  @type {{ pixels: number, box: number }[]} */
const sent = [];
page.invoked = (/** @type {string} */ command, /** @type {any} */ _, /** @type {any} */ options) => {
  if (command !== "set_screen_overlay") return;
  const { rect, size } = JSON.parse(options.headers.overlay);
  sent.push({ pixels: size[0], box: rect.width });
};
const { draw } = await import(new URL("./drawing.svelte.ts", import.meta.url).href);

test("the caption is drawn again, in the pixels of the screen the window moved to", async () => {
  const end = draw("Hello there");
  await settle();
  const [{ box }] = sent;
  assert.deepEqual(sent, [{ pixels: box, box }]);
  await movedTo(2);
  assert.deepEqual(sent.at(-1), { pixels: 2 * box, box });
  await movedTo(1.1);
  assert.equal(sent.at(-1)?.pixels, Math.ceil(1.1 * box), "and once more, on a third");
  await movedTo(1.1);
  assert.equal(sent.length, 3, "a move between screens of one scale draws nothing");
  end();
});
