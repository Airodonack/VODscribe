// What's said while a quit waits for the last change to be saved, and what the
// app hears back: QuitWaits.svelte as it is but for its markup, there being no
// page to draw it on here, with the app faked.
// node --test apps/desktop/src/lib/QuitWaits.test.mjs
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { register } from "node:module";
import { test } from "node:test";

const seen = `
  export const look = { quit, text: () => said && TEXTS[said] };`;
const hooks = `
import { stripTypeScriptTypes } from "node:module";
import { readFile } from "node:fs/promises";
import { compile } from ${JSON.stringify(import.meta.resolve("svelte/compiler"))};
const module = (source) => ({ format: "module", source, shortCircuit: true });
export async function resolve(specifier, context, next) {
  if (specifier === "./api")
    return { url: "data:text/javascript," + encodeURIComponent("export const { api, events } = globalThis.app;"), shortCircuit: true };
  // Svelte's own as in a window: its effects don't run in the one for a server.
  return next(specifier, { ...context, conditions: ["browser", ...context.conditions] });
}
export async function load(url, context, next) {
  if (!url.includes("/src/lib/") || url.endsWith(".mjs")) return next(url, context);
  if (!url.endsWith("/QuitWaits.svelte")) return module("export default function Part() {}");
  const source = await readFile(new URL(url), "utf8");
  const script = source.match(/<script lang="ts">([^]*?)<\\/script>/)[1];
  return module(compile('<script lang="ts">' + script + ${JSON.stringify(seen)} + "</script>", { filename: url, generate: "client" }).js.code);
}`;
register("data:text/javascript," + encodeURIComponent(hooks), import.meta.url);

/** What the app was asked, in order, with what the page said then. @type {unknown[][]} */
let asked = [];
/** What the app tells the page. @type {(said: string) => Promise<void>} */
let tell = async () => {};
/** @type {any} */
let look;
const ask =
  (/** @type {string} */ what) =>
  async (/** @type {unknown[]} */ ...args) =>
    void asked.push([what, ...args, look.text()]);
Object.assign(globalThis, {
  app: {
    api: { playerPause: ask("pause"), quitShown: ask("shown"), quitNow: ask("quit") },
    events: {
      quitWaits: async (/** @type {typeof tell} */ cb) => {
        tell = cb;
        return () => {};
      },
    },
  },
});
const { default: QuitWaits } = await import(/** @type {string} */ ("./QuitWaits.svelte"));
const svelte = await import(/** @type {string} */ ("svelte/internal/client"));
const { flushSync } = await import("svelte");
const source = await readFile(new URL("./QuitWaits.svelte", import.meta.url), "utf8");

const SAVING = "Saving your last change. The disk your library is on isn't answering.";
const UNSAVED = "Your last change couldn't be saved.";

/** Runs `then` with the message's component on the page. @param {() => Promise<void>} then */
async function shown(then) {
  asked = [];
  const end = svelte.effect_root(() => {
    svelte.push({}, true);
    look = QuitWaits(null, {}).look;
    svelte.pop();
  });
  flushSync();
  await then();
  end();
}

test("the app hears that the message shows once it does, and what plays is paused once", () =>
  shown(async () => {
    assert.equal(look.text(), null, "nothing is said till a quit waits");
    await tell("saving");
    assert.deepEqual(asked, [
      ["pause", null],
      ["shown", "saving", SAVING],
    ]);
    asked = [];
    await tell("unsaved");
    assert.deepEqual(asked, [["shown", "unsaved", UNSAVED]]);
    asked = [];
    look.quit();
    assert.deepEqual(asked, [["quit", UNSAVED]]);
  }));

test("only its button closes it, and an Enter meant for what was there before doesn't press it", () => {
  assert.match(source, /<Modal [^>]*closes=\{false\}/);
  assert.match(source, /<div [^>]*tabindex="-1" data-autofocus>/);
  assert.equal(source.match(/<button/g)?.length, 1);
});
