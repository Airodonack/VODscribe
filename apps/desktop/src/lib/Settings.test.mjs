// What Settings says when something asked for there doesn't work
// (Settings.svelte): why, beside its own button, in its own section. The page
// is rendered as text with the rest of it faked, and the shell refuses the one
// command a spec names.
// node --test apps/desktop/src/lib/Settings.test.mjs
import assert from "node:assert/strict";
import { register } from "node:module";
import { test } from "node:test";
import { loadStoresWithShell } from "./shellFake.mjs";

loadStoresWithShell();

/** What the fakes below ask of the specs: the shell, the page's section, and what it can try. @type {any} */
const page = globalThis;

// What Settings imports, faked but for api.ts and attempt.svelte.ts. A page
// rendered as text has no buttons to press: what they try is `page.tries`'s,
// for a spec to run, and the page to be rendered again with how it went.
const component = "export default function Part() {}";
const fakes = {
  "@tauri-apps/plugin-opener": `export const openUrl = () => {};`,
  "./appSettings.svelte": `
    export const settings = { value: null, get error() { return globalThis.unsaved; } };`,
  "./ask": `export const ask = async () => true;`,
  "./attempt.svelte": `
    import { Attempt as Real } from ${JSON.stringify(import.meta.resolve("./attempt.svelte.ts"))};
    export class Attempt extends Real {
      constructor(act) {
        super(act);
        return globalThis.tries(this);
      }
    }`,
  "./dragout": `export const CODEC_NAMES = {}, QUALITY_NAMES = {};`,
  "./settingsWindow.svelte": `
    export const SECTIONS = [], settingsWindow = { get section() { return globalThis.section; } };`,
  "./updates.svelte": `export const updates = {};`,
  "./Controls.svelte": component,
  "./DeleteAll.svelte": component,
  "./DownloadStep.svelte": component,
  "./EmoteProviders.svelte": component,
  "./Icon.svelte": component,
  "./Tip.svelte": component,
};
const hooks = `
import { readFile } from "node:fs/promises";
import { compile } from ${JSON.stringify(import.meta.resolve("svelte/compiler"))};
const fakes = ${JSON.stringify(fakes)};
const page = (url) => url?.endsWith("/Settings.svelte");
export async function resolve(specifier, context, next) {
  if (page(context.parentURL) && fakes[specifier])
    return { url: "data:text/javascript," + encodeURIComponent(fakes[specifier]), shortCircuit: true };
  return next(specifier, context);
}
export async function load(url, context, next) {
  if (!page(url)) return next(url, context);
  const { js } = compile(await readFile(new URL(url), "utf8"), { filename: url, generate: "server" });
  return { format: "module", source: js.code, shortCircuit: true };
}`;
register("data:text/javascript," + encodeURIComponent(hooks), import.meta.url);

/** The command the app refuses. @type {string | null} */
let refuses = null;
page.shell = {
  listen: async () => () => {},
  invoke: async (/** @type {string} */ command) => {
    if (command === refuses) throw "Refused.";
  },
};

const { render } = await import("svelte/server");
const { default: Settings } = await import("./Settings.svelte");

/** What the page was told of each Repair: whether it deleted all it does. @type {boolean[]} */
let cleared = [];

/** Settings › `section` as text, once everything its buttons try has been tried, and the app refused `command`:
 *  from its button `button` on. @param {string} section @param {string} button @param {string} command */
async function refused(section, button, command) {
  page.section = section;
  refuses = command;
  cleared = [];
  /** Kept from the first rendering for the next. @type {any[]} */
  const kept = [];
  const text = () => {
    let at = 0;
    page.tries = (/** @type {any} */ made) => {
      kept[at] ??= made;
      return kept[at++];
    };
    const { body } = render(Settings, { props: { oncleared: (/** @type {boolean} */ whole) => cleared.push(whole) } });
    return body
      .replace(/<[^>]*>/g, "")
      .replace(/\s+/g, " ")
      .trim();
  };
  text();
  for (const attempt of kept) await attempt.run();
  const all = text();
  return all.slice(all.indexOf(button));
}

test("a Repair that's refused says why under its button, in Help", async () => {
  const text = await refused("help", "Repair VODscribe…", "clear_cache");
  assert.ok(text.startsWith("Repair VODscribe… Refused. Repair deletes"), text);
});

test("setup is looked at again after a Repair, one that stopped partway too", async () => {
  await refused("help", "Repair VODscribe…", "clear_cache");
  assert.deepEqual(cleared, [false]);
  await refused("help", "Repair VODscribe…", "nothing");
  assert.deepEqual(cleared, [true]);
});

test("Delete all downloaded videos says why it didn't work under its button, in Storage", async () => {
  const text = await refused("storage", "Delete all downloaded videos…", "delete_all_videos");
  assert.ok(text.startsWith("Delete all downloaded videos… Refused. Fetched video"), text);
});

test("Delete fetched video says why it didn't work under its button, in Storage", async () => {
  const text = await refused("storage", "Delete fetched video", "clear_footage");
  assert.equal(text, "Delete fetched video Refused.");
});

test("the downloaded videos' Open folder says why it didn't open under its button, in Storage", async () => {
  const text = await refused("storage", "Open folder", "open_videos_dir");
  assert.ok(text.startsWith("Open folder Delete all downloaded videos… Refused. Fetched video"), text);
});

test("the library's Open folder says why it didn't open under its button, in Privacy", async () => {
  const text = await refused("privacy", "Open folder", "open_data_dir");
  assert.ok(text.startsWith("Open folder Refused. More about privacy"), text);
});

test("with nothing refused, no section says anything of it", async () => {
  for (const section of ["transcription", "storage", "privacy", "help"])
    assert.doesNotMatch(await refused(section, "", "nothing"), /Refused/, section);
});

test("a setting that couldn't be saved says why in the section it was changed in, above it", async () => {
  // appSettings.svelte.ts `error`, of any change and of Reset settings.
  page.unsaved = "Your settings can't be saved: No space left on device (os error 28)";
  try {
    for (const section of [
      "transcription",
      "appearance",
      "controls",
      "storage",
      "encoding",
      "updates",
      "privacy",
      "help",
    ]) {
      const text = await refused(section, "", "nothing");
      assert.ok(text.startsWith(page.unsaved), `${section}: ${text}`);
      assert.equal(text.split(page.unsaved).length, 2, `said twice in ${section}`);
    }
  } finally {
    page.unsaved = null;
  }
});
