// Which rows of a list glide to their places (reorder.svelte.ts `glide`): those
// a drag or key press moves. Compiled as the app's build does (types
// stripped, then Svelte's runes), Svelte's own `flip` faked, and the move keys:
// node --test apps/desktop/src/lib/reorderGlide.test.mjs
import assert from "node:assert/strict";
import { register } from "node:module";
import { test } from "node:test";

const hooks = `
import { stripTypeScriptTypes } from "node:module";
import { readFile } from "node:fs/promises";
import { compileModule } from ${JSON.stringify(import.meta.resolve("svelte/compiler"))};
export async function resolve(specifier, context, next) {
  if (specifier === "svelte/animate") return { url: "test-fake:animate", shortCircuit: true };
  if (specifier === "./keys.svelte") return { url: "test-fake:keys", shortCircuit: true };
  return next(["./motion", "./edgeScroll"].includes(specifier) ? specifier + ".ts" : specifier, context);
}
export async function load(url, context, next) {
  if (url === "test-fake:animate")
    return { format: "module", shortCircuit: true, source: "export const flip = (row, places, options) => options;" };
  if (url === "test-fake:keys")
    return { format: "module", shortCircuit: true, source: "export const is = (e, id) => id === (e.key === 'ArrowUp' ? 'library.rowUp' : 'library.rowDown');" };
  if (!url.endsWith(".svelte.ts")) return next(url, context);
  const source = stripTypeScriptTypes(await readFile(new URL(url), "utf8"), { mode: "transform" });
  const { js } = compileModule(source, { filename: url, generate: "client" });
  return { format: "module", source: js.code, shortCircuit: true };
}`;
register("data:text/javascript," + encodeURIComponent(hooks), import.meta.url);
/** Whether the system asks for less movement. */
let less = false;
Object.assign(globalThis, { matchMedia: () => ({ matches: less }) });
const { Reorder } = await import("./reorder.svelte.ts");

/** A list of rows 1 to 5, and which of them glide if they're all moved now. */
function rows() {
  let order = [1, 2, 3, 4, 5];
  const list = new Reorder(
    () => [...order],
    (ids) => (order = ids),
  );
  const places = /** @type {any} */ ({ from: {}, to: {} });
  const gliding = () => order.filter((id) => list.glide(/** @type {any} */ ({}), places, id).duration);
  return { list, gliding };
}

/** reorder.svelte.ts `glide`: "when a row grows, comes or goes, all those under it move". */
test("rows that move because one above them grew, came or went go to their places at once", () => {
  assert.deepEqual(rows().gliding(), []);
});

/** reorder.svelte.ts `glide`: "the rows a drag or key press moves glide to their places. The others go there at once". */
test("the two rows a key press swaps glide, and no longer once they're there", async () => {
  const { list, gliding } = rows();
  const e = { key: "ArrowDown", altKey: true, ctrlKey: false, shiftKey: false, metaKey: false, preventDefault() {} };
  list.key(/** @type {any} */ (e), 2);
  assert.deepEqual(gliding(), [3, 2]);
  await new Promise((r) => setTimeout(r, 200));
  assert.deepEqual(gliding(), []);
});

/** reorder.svelte.ts `glide`: "None does with less motion asked for." */
test("with less motion asked for, the rows a key press swaps are in their places at once", () => {
  const { list, gliding } = rows();
  const e = { key: "ArrowDown", altKey: true, ctrlKey: false, shiftKey: false, metaKey: false, preventDefault() {} };
  less = true;
  list.key(/** @type {any} */ (e), 2);
  assert.deepEqual(gliding(), []);
  less = false;
});
