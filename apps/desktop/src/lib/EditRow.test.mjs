// An edit's row in the library's list (EditRow.svelte), rendered as text from
// the edits store (edits.svelte.ts), the app faked: the test sends its events.
// node --test apps/desktop/src/lib/EditRow.test.mjs
import assert from "node:assert/strict";
import { register } from "node:module";
import { test } from "node:test";

// The row's and the store's imports from the app, faked; the .ts files are what they are.
const fakes = {
  "./api": `export const api = { listEdits: async () => [] };
    export const events = new Proxy({}, { get: (_, name) => (heard) => (globalThis.heard[name] = heard) });`,
  "./actions": `export const removeEntries = () => {}, showEditFile = () => {};`,
  "./clips.svelte": `export const clips = { carryingAny: false, reload() {} };`,
  "./cuts.svelte": `export const cuts = {};`,
  "./nav.svelte": `export const nav = {};`,
  "./toasts.svelte": `export const toast = {};`,
  "./Icon.svelte": `export default function Icon() {}`,
  "./Spinner.svelte": `export default function Spinner() {}`,
};
const hooks = `
import { stripTypeScriptTypes } from "node:module";
import { readFile } from "node:fs/promises";
import { compile, compileModule } from ${JSON.stringify(import.meta.resolve("svelte/compiler"))};
const fakes = ${JSON.stringify(fakes)};
export async function resolve(specifier, context, next) {
  // From the row, the store and the .ts files they use: not from this test.
  if (!/\\/lib\\/[^/]+\\.(svelte|ts)$/.test(context.parentURL ?? "") || !specifier.startsWith("./"))
    return next(specifier, context);
  if (fakes[specifier])
    return { url: "data:text/javascript," + encodeURIComponent(fakes[specifier]), shortCircuit: true };
  return next(specifier + ".ts", context);
}
export async function load(url, context, next) {
  const at = { filename: url, generate: "server" };
  if (url.endsWith("/EditRow.svelte")) {
    const { js } = compile(await readFile(new URL(url), "utf8"), at);
    return { format: "module", source: js.code, shortCircuit: true };
  }
  if (!url.endsWith(".svelte.ts")) return next(url, context);
  const source = stripTypeScriptTypes(await readFile(new URL(url), "utf8"), { mode: "transform" });
  return { format: "module", source: compileModule(source, at).js.code, shortCircuit: true };
}`;
register("data:text/javascript," + encodeURIComponent(hooks), import.meta.url);

/** What the store hears the app's events with, by name. @type {Record<string, (value: unknown) => void>} */
const heard = {};
Object.assign(globalThis, { heard });
const { render } = await import("svelte/server");
const { default: EditRow } = await import("./EditRow.svelte");
const { edits } = await import("./edits.svelte.ts");

/** The rows of the edits listed, as text. */
const rows = () =>
  edits.list.map((edit) =>
    render(EditRow, { props: { edit, reorderable: false, onopen() {}, onkey() {} } })
      .body.replace(/<[^>]*>/g, "")
      .replace(/\s+/g, " ")
      .trim(),
  );

// Source: CHANGELOG.md, 0.5.0: "A rendered edit has its chapters …. It shows
// as changed since it was rendered only when its video would be different".
test("a rendered edit's row says it's changed since as the app sends news of it, and rendered once it's as it was", () => {
  edits.start();
  const rendered = {
    id: 1,
    title: "Best of",
    pieces: 1,
    length: 10,
    ranges: [],
    status: "ready",
    file_path: "best-of.mp4",
    current: true,
    snippet_of: null,
    vod_ids: [],
  };
  heard.edit(rendered);
  assert.match(rows()[0], /1 piece · 0:10 · rendered$/);
  heard.edit({ ...rendered, current: false });
  assert.match(rows()[0], /1 piece · 0:10 · changed since rendered$/);
  heard.edit(rendered);
  assert.match(rows()[0], /1 piece · 0:10 · rendered$/);
});
