// An edit's links to the VODs its pieces come from (EditView.svelte
// `sourceLinks`), drawn as HTML with the rest of the view's markup left out,
// its script, the real edits store and api.ts as they are, and the shell faked.
// node --test apps/desktop/src/lib/sourceLinks.test.mjs
import assert from "node:assert/strict";
import { register } from "node:module";
import { test } from "node:test";

const fakes = {
  "@tauri-apps/api/core": `export const invoke = (...a) => globalThis.shell.invoke(...a);
    export const convertFileSrc = (path) => path, isTauri = () => true;`,
  "@tauri-apps/api/event": `export const listen = async () => () => {};`,
  "./screenOverlay": `export const show = () => {}, hint = () => "", caption = hint, framed = hint;`,
};
const hooks = `
import { existsSync } from "node:fs";
import { stripTypeScriptTypes } from "node:module";
import { readFile } from "node:fs/promises";
import { compile, compileModule } from ${JSON.stringify(import.meta.resolve("svelte/compiler"))};
const fakes = ${JSON.stringify(fakes)};
export async function resolve(specifier, context, next) {
  if (fakes[specifier])
    return { url: "data:text/javascript," + encodeURIComponent(fakes[specifier]), shortCircuit: true };
  if (!/^\\.\\.?\\//.test(specifier) || !context.parentURL?.includes("/src/lib/")) return next(specifier, context);
  const url = new URL(specifier, context.parentURL);
  return next(/\\.(ts|mjs)$/.test(specifier) || existsSync(url) ? specifier : specifier + ".ts", context);
}
export async function load(url, context, next) {
  if (!url.includes("/src/lib/")) return next(url, context);
  const at = { filename: url, generate: "server" };
  const module = (source) => ({ format: "module", source, shortCircuit: true });
  if (url.endsWith(".svelte")) {
    const source = await readFile(new URL(url), "utf8");
    const parts = (source.match(/<script (lang="ts" module|module lang="ts")>[^]*?<\\/script>/) ?? [""])[0];
    if (!url.endsWith("/EditView.svelte")) return module(compile(parts, at).js.code);
    const script = source.match(/<script lang="ts">[^]*?<\\/script>/)[0];
    const links = source.match(/{#snippet source\\w+\\([^]*?{\\/snippet}/g).join("");
    return module(compile(parts + script + links + "{@render sourceLinks()}", at).js.code);
  }
  if (!url.endsWith(".ts")) return next(url, context);
  const source = stripTypeScriptTypes(await readFile(new URL(url), "utf8"), { mode: "transform" });
  return module(url.endsWith(".svelte.ts") ? compileModule(source, at).js.code : source);
}`;
register("data:text/javascript," + encodeURIComponent(hooks), import.meta.url);

/** An edit with two pieces kept of VOD 8, removed with its video, and one of VOD 7. */
const pieces = [
  { id: 81, vod_id: 91, start: 0, end: 60, vod_title: "Day 1", group: null, kept_from: { vod_id: 8, start: 600 } },
  { id: 82, vod_id: 7, start: 0, end: 60, vod_title: "Day 2", group: null, kept_from: null },
  { id: 83, vod_id: 92, start: 0, end: 60, vod_title: "Day 1", group: null, kept_from: { vod_id: 8, start: 300 } },
];
const edit = {
  id: 1,
  title: "Best of",
  status: "none",
  revision: 1,
  vod_ids: [7, 91, 92],
  ranges: [],
  snippet_of: null,
};
/** @type {Record<string, () => unknown>} */
const commands = { list_edits: () => [edit], get_edit: () => ({ edit, pieces }) };
Object.assign(globalThis, {
  shell: { invoke: async (/** @type {string} */ name) => commands[name]?.() ?? [] },
  window: {
    addEventListener() {},
    removeEventListener() {},
    matchMedia: () => ({ addEventListener() {}, matches: false }),
  },
});

const { render } = await import("svelte/server");
const { edits } = await import("./edits.svelte.ts");
const { default: EditView } = await import("./EditView.svelte");
edits.openEdit(1);
await new Promise((resolve) => setTimeout(resolve, 5));

/** The links drawn with VODs `ids` in the library: each one's tag, tooltip and words. @param {number[]} ids */
function links(ids) {
  const vods = new Map(ids.map((id) => [id, { id, title: `Day ${id === 7 ? 2 : 1}` }]));
  const { body } = render(/** @type {any} */ (EditView), { props: { vods, onopenvod() {} } });
  // Each from its tag to the next one's.
  const drawn = body.split(/<(?=\w+ class="source\b)/).slice(1);
  return drawn.map((html) => ({
    tag: html.match(/^\w+/)?.[0],
    title: html.match(/^[^>]*title="([^"]*)"/)?.[1],
    words: html
      .replace(/^[^>]*>|<[^>]*>/g, "")
      .replace(/\s+/g, " ")
      .trim(),
  }));
}

test("a VOD removed has one link, which isn't a button and says so", () => {
  const [gone, there, ...more] = links([7]);
  assert.deepEqual(gone, { tag: "span", title: "VOD removed", words: "Day 1 · 2 pieces" });
  assert.equal(there.tag, "button");
  assert.match(there.title ?? "", /open it there$/);
  assert.deepEqual(more, []);
  const kept = { tag: "span", title: "VOD removed", words: "Day 2 · 1 piece" };
  assert.deepEqual(links([])[1], kept, "one only taken out of the list");
});

test("a VOD in the library under the id it had is a link that opens", () => {
  assert.deepEqual(
    links([7, 8]).map((link) => [link.tag, link.words]),
    [
      ["button", "Day 1 · 2 pieces"],
      ["button", "Day 2 · 1 piece"],
    ],
  );
});
