// The library's move keys (reorder.svelte.ts `key`): a row goes up or down a
// place by the keys Settings › Controls gives it. Compiled as the app's
// build does (types stripped, then Svelte's runes), with the live keys faked
// by the action table's own defaults and the test's changes to them:
// node --test apps/desktop/src/lib/reorder.test.mjs
import assert from "node:assert/strict";
import { register } from "node:module";
import { test } from "node:test";
import { buildMap, matches } from "./keymap.ts";

const hooks = `
import { stripTypeScriptTypes } from "node:module";
import { readFile } from "node:fs/promises";
import { compileModule } from ${JSON.stringify(import.meta.resolve("svelte/compiler"))};
export async function resolve(specifier, context, next) {
  if (specifier === "./keys.svelte") return { url: "test-fake:keys", shortCircuit: true };
  return next(["./motion", "./edgeScroll"].includes(specifier) ? specifier + ".ts" : specifier, context);
}
export async function load(url, context, next) {
  if (url === "test-fake:keys")
    return { format: "module", shortCircuit: true, source: "export const is = (e, id) => globalThis.testIs(e, id);" };
  if (!url.endsWith(".svelte.ts")) return next(url, context);
  const source = stripTypeScriptTypes(await readFile(new URL(url), "utf8"), { mode: "transform" });
  const { js } = compileModule(source, { filename: url, generate: "client" });
  return { format: "module", source: js.code, shortCircuit: true };
}`;
register("data:text/javascript," + encodeURIComponent(hooks), import.meta.url);
const { Reorder } = await import("./reorder.svelte.ts");

/** The keys in force: the defaults with `overrides` over them. @param {Record<string, string[]>} overrides */
const keysAre = (overrides = {}) => {
  const map = buildMap("linux", overrides);
  /** @type {any} */ (globalThis).testIs = /** @type {import("./keymap.ts").Is} */ (
    (e, id) => matches(e, id, map, "linux")
  );
};

/** Presses `key` on row `id` of a list 1, 2, 3: the order after it, whether it
 *  was a move key, and whether the press was taken from the rest of the page.
 *  @param {string} key @param {number} id @param {{ altKey?: boolean, ctrlKey?: boolean, shiftKey?: boolean }} mods */
function pressed(key, id, mods = {}) {
  let order = [1, 2, 3];
  let taken = false;
  const list = new Reorder(
    () => [...order],
    (ids) => (order = ids),
  );
  const e = {
    ...{ key, altKey: false, ctrlKey: false, shiftKey: false, metaKey: false, ...mods },
    preventDefault: () => (taken = true),
  };
  const moves = list.key(/** @type {any} */ (e), id);
  return { order, moves, taken };
}

/** reorder.svelte.ts: "`library.rowUp`, `library.rowDown`: Alt+↑/↓ unless changed". */
test("Alt+↑ and Alt+↓ move a row a place", () => {
  keysAre();
  assert.deepEqual(pressed("ArrowUp", 2, { altKey: true }), { order: [2, 1, 3], moves: true, taken: true });
  assert.deepEqual(pressed("ArrowDown", 2, { altKey: true }), { order: [1, 3, 2], moves: true, taken: true });
});

/** CHANGELOG.md, 0.6.0: "Every keyboard control can be changed." */
test("a row moves by the key it's given, and no longer by the one taken away", () => {
  keysAre({ "library.rowUp": ["u"] });
  assert.deepEqual(pressed("u", 2), { order: [2, 1, 3], moves: true, taken: true });
  assert.deepEqual(pressed("ArrowUp", 2, { altKey: true }), { order: [1, 2, 3], moves: false, taken: false });
  assert.deepEqual(pressed("ArrowDown", 2, { altKey: true }).order, [1, 3, 2], "down keeps its own");
});

/** reorder.svelte.ts `key`: "moves row `id` one place, unless it's at that end of the list. Returns whether `e` was one: nothing else is to answer it." */
test("a move key at the end of the list moves nothing and is still taken", () => {
  keysAre();
  assert.deepEqual(pressed("ArrowUp", 1, { altKey: true }), { order: [1, 2, 3], moves: true, taken: true });
  assert.deepEqual(pressed("ArrowDown", 3, { altKey: true }), { order: [1, 2, 3], moves: true, taken: true });
});

/** Library.svelte `onRowKey`: "↑ and ↓ (with Alt they reorder): the row before or after opened". */
test("the arrows without Alt are left to the list", () => {
  keysAre();
  assert.deepEqual(pressed("ArrowUp", 2), { order: [1, 2, 3], moves: false, taken: false });
  assert.deepEqual(pressed("ArrowDown", 2, { shiftKey: true }), { order: [1, 2, 3], moves: false, taken: false });
});
