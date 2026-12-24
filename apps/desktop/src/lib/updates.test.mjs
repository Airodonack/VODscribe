// The app's updates as the page asks for them (updates.svelte.ts): which
// copies ask the server, at start, each day and from Settings' button, and
// what the button then says. Compiled as the app's build does, with the app
// faked behind Tauri's invoke, and the updater, which counts its askings.
// node --test apps/desktop/src/lib/updates.test.mjs
import assert from "node:assert/strict";
import { register } from "node:module";
import { test } from "node:test";

const fakes = {
  "@tauri-apps/api/core": `export const invoke = (cmd) => globalThis.fake.invoke(cmd);`,
  "@tauri-apps/api/event": `export const listen = async () => () => {};`,
  "@tauri-apps/plugin-dialog": `export const confirm = async () => true; export const message = async () => "";`,
  "@tauri-apps/plugin-process": `export const relaunch = async () => {};`,
  "@tauri-apps/plugin-updater": `export const check = () => globalThis.fake.newer();`,
};
// A build's `import.meta.env.DEV` is false.
const hooks = `
import { stripTypeScriptTypes } from "node:module";
import { readFile } from "node:fs/promises";
import { compileModule } from ${JSON.stringify(import.meta.resolve("svelte/compiler"))};
const fakes = ${JSON.stringify(fakes)};
export async function resolve(specifier, context, next) {
  if (fakes[specifier]) return { url: "data:text/javascript," + encodeURIComponent(fakes[specifier]), shortCircuit: true };
  if (specifier.startsWith("./") && !/\\.[a-z]+$/.test(specifier) && context.parentURL?.startsWith("file:"))
    return next(specifier + ".ts", context);
  return next(specifier, context);
}
export async function load(url, context, next) {
  if (!url.split("?")[0].endsWith(".svelte.ts")) return next(url, context);
  const source = stripTypeScriptTypes(await readFile(new URL(url), "utf8"), { mode: "transform" });
  const { js } = compileModule(source.replaceAll("import.meta.env.DEV", "false"), { filename: url, generate: "client" });
  return { format: "module", source: js.code, shortCircuit: true };
}`;
register("data:text/javascript," + encodeURIComponent(hooks), import.meta.url);

const DAY = 24 * 60 * 60 * 1000;
const settle = () => new Promise((r) => setImmediate(r));

/** What the app answers. @type {Record<string, unknown>} */
let answers = {};
/** How many times the server was asked for what's newer. */
let asked = 0;
/** What the server says is newer. @type {() => { version: string } | null} */
let newer = () => null;
globalThis.fake = {
  /** @param {string} cmd */
  invoke: async (cmd) => answers[cmd],
  newer: async () => (asked++, newer()),
};

let copies = 0;
/**
 * The page's updates on a copy that answers `app`, with version 9.9.9 out.
 * @param {{ self_updatable: boolean, updates_from: string | null }} app
 * @returns {Promise<typeof import("./updates.svelte.ts").updates>}
 */
async function on(app) {
  answers = app;
  asked = 0;
  newer = () => ({ version: "9.9.9" });
  return (await import(`./updates.svelte.ts?${copies++}`)).updates;
}

test("a copy that updates itself asks at start and each day, and offers what's newer", async (t) => {
  t.mock.timers.enable({ apis: ["setInterval"] });
  const updates = await on({ self_updatable: true, updates_from: null });
  const stop = updates.start();
  await settle();
  assert.equal(asked, 1);
  assert.equal(updates.available?.version, "9.9.9");
  assert.equal(updates.from, null);
  t.mock.timers.tick(DAY);
  await settle();
  assert.equal(asked, 2);
  stop();
});

test("a copy updated from elsewhere never asks the server, and says where from", async (t) => {
  t.mock.timers.enable({ apis: ["setInterval"] });
  const updates = await on({ self_updatable: false, updates_from: "the AUR" });
  const stop = updates.start();
  await settle();
  t.mock.timers.tick(DAY);
  await settle();
  await updates.check(true);
  assert.equal(asked, 0);
  assert.equal(updates.available, null);
  assert.equal(updates.from, "the AUR");
  stop();
});

test("a copy that can't update itself says so without guessing how it was installed", async () => {
  // As a program built from source has it, whether or not a package brought it.
  const updates = await on({ self_updatable: false, updates_from: null });
  await updates.check(true);
  assert.equal(asked, 0);
  assert.equal(updates.status, "This copy can't update itself. New versions are at vodscribe.com.");
  assert.equal(updates.error, null);
});

test("a daily check that finds a version takes back what the button said before", async (t) => {
  t.mock.timers.enable({ apis: ["setInterval"] });
  const updates = await on({ self_updatable: true, updates_from: null });
  newer = () => null;
  const stop = updates.start();
  await settle();
  await updates.check(true);
  assert.equal(updates.status, "VODscribe is up to date.");
  newer = () => ({ version: "9.9.9" });
  t.mock.timers.tick(DAY);
  await settle();
  assert.deepEqual([updates.available?.version, updates.status], ["9.9.9", null]);

  newer = () => {
    throw "offline";
  };
  await updates.check(true);
  assert.equal(updates.error, "Couldn't check for updates: offline");
  newer = () => ({ version: "9.9.9" });
  t.mock.timers.tick(DAY);
  await settle();
  assert.deepEqual([updates.available?.version, updates.error], ["9.9.9", null]);
  stop();
});
