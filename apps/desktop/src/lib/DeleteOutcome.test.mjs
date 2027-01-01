// How "Delete all VODscribe data" went, tried again and read:
// DeleteOutcome.svelte as it is but for its markup, there being no page to draw
// it on here, with the app faked.
// node --test apps/desktop/src/lib/DeleteOutcome.test.mjs
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { register } from "node:module";
import { test } from "node:test";

const look = `
  export const look = { again, done, trying: () => trying, open: () => open };`;
const hooks = `
import { stripTypeScriptTypes } from "node:module";
import { readFile } from "node:fs/promises";
import { compile } from ${JSON.stringify(import.meta.resolve("svelte/compiler"))};
const module = (source) => ({ format: "module", source, shortCircuit: true });
export async function resolve(specifier, context, next) {
  if (specifier === "./api")
    return { url: "data:text/javascript," + encodeURIComponent("export const api = globalThis.app;"), shortCircuit: true };
  // Svelte's own as in a window: its effects don't run in the one for a server.
  const at = { ...context, conditions: ["browser", ...context.conditions] };
  return next(/^\\.\\/[^.]+$/.test(specifier) && context.parentURL?.includes("/src/lib/") ? specifier + ".ts" : specifier, at);
}
export async function load(url, context, next) {
  if (!url.includes("/src/lib/") || url.endsWith(".mjs")) return next(url, context);
  const source = await readFile(new URL(url), "utf8");
  if (!url.endsWith(".svelte")) return module(stripTypeScriptTypes(source, { mode: "transform" }));
  if (!url.endsWith("/DeleteOutcome.svelte")) return module("export default function Part() {}");
  const script = source.match(/<script lang="ts">([^]*?)<\\/script>/)[1];
  return module(compile('<script lang="ts">' + script + ${JSON.stringify(look)} + "</script>", { filename: url, generate: "client" }).js.code);
}`;
register("data:text/javascript," + encodeURIComponent(hooks), import.meta.url);

const left = { blocked: [], left: [{ path: "/videos/a.mp4", error: "In use." }], stays: [], note: null, web: false };
/** What the app was told, and how trying again is answered. */
const app = { seen: 0, answer: /** @type {(now: object | null) => void} */ (() => {}) };
Object.assign(globalThis, {
  app: {
    eraseAgain: () => new Promise((resolve) => (app.answer = resolve)),
    eraseSeen: async () => void app.seen++,
  },
});
const { default: DeleteOutcome } = await import(/** @type {string} */ ("./DeleteOutcome.svelte"));
const { effect_root } = await import(/** @type {string} */ ("svelte/internal/client"));

test("Done waits for the try under way, and stays where the focus can go meanwhile", async () => {
  /** @type {any} */
  let made;
  const end = effect_root(() => void (made = DeleteOutcome(null, { outcome: left })));
  const { look } = made;
  const tried = look.again();
  assert.equal(look.trying(), true);
  await look.done();
  assert.deepEqual([look.open(), app.seen], [true, 0], "what the try finds wouldn't be seen");
  app.answer(left);
  await tried;
  await look.done();
  assert.deepEqual([look.open(), app.seen], [false, 1]);
  end();
  // (disabled, a button loses the focus, and a screen reader passes it by.)
  const source = await readFile(new URL("./DeleteOutcome.svelte", import.meta.url), "utf8");
  for (const button of source.match(/<button[^]*?<\/button>/g) ?? []) assert.doesNotMatch(button, /\sdisabled=/);
});
