// The cards the page keeps for the session (streamers.svelte.ts `cards`), with
// the app and its settings faked.
// node --test apps/desktop/src/lib/streamerCards.test.mjs
import assert from "node:assert/strict";
import { register } from "node:module";
import { test } from "node:test";

const fakes = {
  "./api": `export const api = globalThis.fake.api;`,
  "./appSettings.svelte": `export const settings = globalThis.fake.settings;`,
  "./annotated.svelte": `export const annotated = { of: () => null };`,
};
const hooks = `
import { stripTypeScriptTypes } from "node:module";
import { readFile } from "node:fs/promises";
import { compileModule } from ${JSON.stringify(import.meta.resolve("svelte/compiler"))};
const fakes = ${JSON.stringify(fakes)};
export async function resolve(specifier, context, next) {
  if (context.parentURL?.endsWith("/streamers.svelte.ts") && fakes[specifier])
    return { url: "data:text/javascript," + encodeURIComponent(fakes[specifier]), shortCircuit: true };
  if (specifier.startsWith("./") && !/\\.[a-z]+$/.test(specifier) && context.parentURL?.startsWith("file:"))
    return next(specifier + ".ts", context);
  return next(specifier, context);
}
export async function load(url, context, next) {
  if (!url.endsWith(".svelte.ts")) return next(url, context);
  const source = stripTypeScriptTypes(await readFile(new URL(url), "utf8"), { mode: "transform" });
  const { js } = compileModule(source, { filename: url, generate: "client" });
  return { format: "module", source: js.code, shortCircuit: true };
}`;
register("data:text/javascript," + encodeURIComponent(hooks), import.meta.url);

const account = /** @type {const} */ ({ platform: "twitch", login: "quill" });
const fake = {
  /** As the app answers with asking turned off: no one has a card. */
  settings: { value: { ask_for_annotations: false }, load: async () => {} },
  api: {
    /** @param {string} id */
    streamerCard: async (id) =>
      fake.settings.value.ask_for_annotations ? { format: "vodscribe-streamer", version: 1, id, name: "Quill" } : null,
    streamerIndex: async () =>
      fake.settings.value.ask_for_annotations
        ? { format: "vodscribe-streamers", version: 1, accounts: { "twitch/quill": "quill" } }
        : null,
  },
};
/** @type {any} */ (globalThis).fake = fake;
const { cards } = await import("./streamers.svelte.ts");

test("cards opened while VODscribe asked for none are there once it does", async () => {
  assert.equal(await cards.card("quill"), null);
  assert.equal(await cards.of({ account }), null, "nor by the index");
  fake.settings.value = { ask_for_annotations: true };
  assert.equal((await cards.card("quill"))?.name, "Quill");
  assert.equal((await cards.of({ account }))?.name, "Quill");
});
