// The app's settings as the page keeps them (appSettings.svelte.ts):
// loaded once, saved whole, one save at a time in the order made, a reset
// in turn with them. Through the page's own api.ts and stored.ts, compiled
// as the app's build does, with the app faked behind Tauri's invoke: each
// command asked waits in `asked` till the test answers it.
// node --test apps/desktop/src/lib/appSettings.test.mjs
import assert from "node:assert/strict";
import { register } from "node:module";
import { test } from "node:test";

const fakes = {
  "@tauri-apps/api/core": `export const invoke = (cmd, args) => globalThis.fake.invoke(cmd, args);`,
  "@tauri-apps/api/event": `export const listen = async () => () => {};`,
  "./settingsWindow.svelte": `export const settingsWindow = globalThis.fake.settingsWindow;`,
  "./toasts.svelte": `export const toast = globalThis.fake.toast;`,
};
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
  const { js } = compileModule(source, { filename: url, generate: "client" });
  return { format: "module", source: js.code, shortCircuit: true };
}`;
register("data:text/javascript," + encodeURIComponent(hooks), import.meta.url);

const stored = await import("./stored.ts");

/** Every setting as it starts, as `get_settings` answers on a new library (in part). */
const DEFAULTS = Object.freeze({
  theme: "system",
  video_height: null,
  show_keys: false,
  ask_before_downloading: true,
  key_bindings: {},
});

/** @typedef {{ cmd: string, args: any, answer: (value?: unknown) => Promise<void>, fail: (why: string) => Promise<void> }} Asked */
/** @type {Asked[]} */
let asked = [];
/** The app's answers to the commands that aren't held: the settings it has, and the choices kept. */
/** @type {{ settings: Record<string, unknown>, choices: Record<string, string> }} */
let has = { settings: {}, choices: {} };
/** How many times the page has asked for the settings (`get_settings`). */
let loads = 0;
/** Whether Settings is open (settingsWindow.svelte.ts). */
const settingsWindow = { open: false };
/** Why the settings can't be read, while they can't. @type {string | null} */
let unread = null;
/** The settings files set aside and not told of yet. @type {string[]} */
let aside = [];
/** The error toasts shown, none hidden since. @type {{ seq: number, message: string, action?: { label: string, run: () => void } }[]} */
let toasts = [];
let shown = 0;
/** What the toasts say. */
const said = () => toasts.map((t) => t.message);
const settle = () => new Promise((r) => setTimeout(r, 0));
globalThis.fake = {
  /** @param {string} cmd @param {any} args */
  invoke(cmd, args) {
    if (cmd === "get_settings")
      return (loads++, unread ? Promise.reject(unread) : Promise.resolve(structuredClone(has.settings)));
    if (cmd === "settings_set_aside") return Promise.resolve(aside.shift() ?? null);
    if (cmd === "kept_choices") return Promise.resolve({ ...has.choices });
    return new Promise((resolve, reject) =>
      asked.push({
        cmd,
        args: structuredClone(args),
        answer: (value) => (resolve(value), settle()),
        fail: (why) => (reject(why), settle()),
      }),
    );
  },
  settingsWindow,
  toast: {
    /** One at a time, as the page's. @param {string} message @param {any} action */
    error: (message, action) => ((toasts = [{ seq: ++shown, message, action }]), shown),
    /** Said at the start, with nothing shown before it. @param {string} message @param {any} action */
    errorInTurn: (message, action) => ((toasts = [{ seq: ++shown, message, action }]), shown),
    /** @param {number} seq */
    drop: (seq) => void (toasts = toasts.filter((t) => t.seq !== seq)),
  },
};

let made = 0;
/**
 * The page's settings, new as at the page's start, over an app that has `settings` and `choices` kept.
 * @param {Record<string, unknown>} settings @param {Record<string, string>} [choices]
 */
async function page(settings, choices = {}) {
  has = { settings, choices };
  asked = [];
  toasts = [];
  unread = null;
  aside = [];
  settingsWindow.open = false;
  await stored.start();
  const { settings: kept } = await import(new URL(`./appSettings.svelte.ts?${++made}`, import.meta.url).href);
  return kept;
}

/** The commands asked so far and not yet answered, by name. */
const waiting = () => asked.map((a) => a.cmd);

/** The next command asked, which must be `cmd`, taken off the list to answer. @param {string} cmd @returns {Asked} */
function next(cmd) {
  const first = asked.shift();
  if (!first) throw new Error(`${cmd} not asked`);
  assert.equal(first.cmd, cmd, `asked ${first.cmd}, not ${cmd}`);
  return first;
}

test("two quick changes in Settings are saved in the order made", async () => {
  // CHANGELOG.md, 0.3.0 Fixes: "Two quick changes in Settings could be saved out of order."
  // appSettings.svelte.ts: "Saves go one after another, in the order made".
  const settings = await page({ ...DEFAULTS });
  await settings.load();
  const dark = settings.update({ theme: "dark" });
  const height = settings.update({ video_height: 480 });
  await settle();
  assert.deepEqual(waiting(), ["set_settings"], "the second sent before the first landed");
  // The first sends the settings as they are when its turn comes.
  const first = next("set_settings");
  assert.equal(first.args.settings.theme, "dark");
  await first.answer();
  const second = next("set_settings");
  assert.deepEqual([second.args.settings.theme, second.args.settings.video_height], ["dark", 480]);
  await second.answer();
  await Promise.all([dark, height]);
  assert.deepEqual(waiting(), []);
});

test("a change saves every setting, so none is dropped", async () => {
  // appSettings.svelte.ts: "saved whole on each change, so changing one setting never drops another".
  const had = { ...DEFAULTS, video_height: 720, key_bindings: { play: ["k"] } };
  const settings = await page(had);
  const saved = settings.update({ theme: "dark" });
  await settle();
  const sent = next("set_settings");
  assert.deepEqual(sent.args.settings, { ...had, theme: "dark" });
  await sent.answer();
  await saved;
});

test("the settings are asked of the app once, whoever loads them", async () => {
  // appSettings.svelte.ts: "shared by the views that use them: loaded once".
  const settings = await page({ ...DEFAULTS, theme: "dark" });
  loads = 0;
  await Promise.all([settings.load(), settings.load()]);
  await settings.load();
  assert.equal(loads, 1);
  assert.equal(settings.value.theme, "dark");
});

test("a reset asked between saves is made in turn, and a change asked after it is made over the settings as they start", async () => {
  // appSettings.svelte.ts `reset`: "in turn with the saves: one asked for meanwhile is made after it, over the
  // settings as they start"; `update`: "it's then worked out again over whatever came before it, so it never
  // undoes another one made meanwhile".
  const settings = await page({ ...DEFAULTS, key_bindings: { play: ["k"] } });
  await settings.load();
  const dark = settings.update({ theme: "dark" });
  await settle();
  const reset = settings.reset();
  const mute = settings.update((/** @type {any} */ now) => ({ key_bindings: { ...now.key_bindings, mute: ["m"] } }));
  await settle();
  assert.deepEqual(waiting(), ["set_settings"], "the reset made before the save landed");
  await next("set_settings").answer();
  await next("reset_settings").answer({ ...DEFAULTS });
  const sent = next("set_settings");
  assert.deepEqual(sent.args.settings, { ...DEFAULTS, key_bindings: { mute: ["m"] } });
  await sent.answer();
  await Promise.all([dark, reset, mute]);
  assert.deepEqual(settings.value, { ...DEFAULTS, key_bindings: { mute: ["m"] } });
});

test("the app is told the settings once each save or reset has landed", async () => {
  // appSettings.svelte.ts `onSaved`: "Has `told` called once each save or reset has landed: the app reads the
  // settings as saved from then on".
  const settings = await page({ ...DEFAULTS });
  /** @type {unknown[]} */
  const told = [];
  settings.onSaved((/** @type {unknown} */ saved) => told.push(JSON.parse(JSON.stringify(saved))));
  const dark = settings.update({ theme: "dark" });
  await settle();
  assert.deepEqual(told, [], "told before the save landed");
  await next("set_settings").answer();
  await dark;
  assert.deepEqual(told, [{ ...DEFAULTS, theme: "dark" }]);
  const reset = settings.reset();
  await settle();
  await next("reset_settings").answer({ ...DEFAULTS });
  await reset;
  assert.deepEqual(told, [{ ...DEFAULTS, theme: "dark" }, { ...DEFAULTS }]);
});

test("a save that lands is told as it was saved, not with a change still waiting", async () => {
  // appSettings.svelte.ts: "Told once each save or reset has landed, with the settings as saved".
  const settings = await page({ ...DEFAULTS, clip_codec: "h264" });
  await settings.load();
  /** @type {string[]} */
  const told = [];
  settings.onSaved((/** @type {any} */ saved) => told.push(saved.clip_codec));
  const h265 = settings.update({ clip_codec: "h265" });
  await settle();
  const prores = settings.update({ clip_codec: "prores" });
  await settle();
  const first = next("set_settings");
  await first.answer();
  assert.deepEqual([first.args.settings.clip_codec, ...told], ["h265", "h265"]);
  await next("set_settings").answer();
  await Promise.all([h265, prores]);
  assert.deepEqual(told, ["h265", "prores"]);
});

test("a note stopped before it was a setting is brought over, its old key marked once that's saved", async () => {
  // appSettings.svelte.ts `#bringOver`: "The notes stopped before they were settings (asks.ts), made so; each
  // old key is marked once that's saved, so a later Reset brings the note back".
  const settings = await page({ ...DEFAULTS }, { "vodscribe.clipNoteHidden": "true" });
  await settings.load();
  await settle();
  const sent = next("set_settings");
  assert.equal(sent.args.settings.ask_before_downloading, false);
  assert.deepEqual(waiting(), [], "the old key marked before the save landed");
  await sent.answer();
  await settle();
  const marked = next("keep_choice");
  assert.deepEqual(marked.args, { key: "vodscribe.clipNoteHidden", value: "in settings" });
  await marked.answer();

  // A save that fails leaves the old key as it was, to be brought over again.
  const again = await page({ ...DEFAULTS }, { "vodscribe.clipNoteHidden": "true" });
  await again.load();
  await settle();
  await next("set_settings").fail("the disk is full");
  await settle();
  assert.deepEqual(waiting(), [], "the old key marked though the save failed");
});

test("a change that can't be saved is undone and says why, and what's saved next says no more", async () => {
  // appSettings.svelte.ts `#kept`: "A change that can't be saved is undone in `value`: the app goes by the file,
  // and so does the next launch"; `#failed`.
  const settings = await page({ ...DEFAULTS, video_height: 1080 });
  await settings.load();
  const full = "Your settings can't be saved: No space left on device (os error 28)";
  const height = settings.update({ video_height: 480 });
  await settle();
  assert.equal(settings.value.video_height, 480, "shown at once");
  await next("set_settings").fail(full);
  await height;
  assert.equal(settings.value.video_height, 1080, "shown as chosen though videos still come at 1080p");
  assert.equal(settings.error, full);
  assert.deepEqual(said(), [full]);

  const dark = settings.update({ theme: "dark" });
  await settle();
  const sent = next("set_settings");
  assert.deepEqual(sent.args.settings, { ...DEFAULTS, video_height: 1080, theme: "dark" }, "the change undone, saved");
  await sent.answer();
  await dark;
  assert.equal(settings.error, null);
  assert.deepEqual(said(), []);
});

test("a change made while another can't be saved is kept", async () => {
  // `update`: "it's worked out again, as its turn comes, over whatever was saved before it".
  const settings = await page({ ...DEFAULTS });
  await settings.load();
  const height = settings.update({ video_height: 480 });
  const dark = settings.update({ theme: "dark" });
  await settle();
  await next("set_settings").fail("No space left on device (os error 28)");
  assert.deepEqual([settings.value.theme, settings.value.video_height], ["dark", null]);
  const sent = next("set_settings");
  assert.deepEqual(sent.args.settings, { ...DEFAULTS, theme: "dark" });
  await sent.answer();
  await Promise.all([height, dark]);
  assert.deepEqual(settings.value, { ...DEFAULTS, theme: "dark" });
});

test("a Reset that fails says why and changes nothing", async () => {
  // `error`: "Why ... the last change of them (or the last Reset) saved" wasn't.
  const settings = await page({ ...DEFAULTS, theme: "dark" });
  await settings.load();
  const reset = settings.reset();
  await settle();
  await next("reset_settings").fail("Your settings can't be reset: Permission denied (os error 13)");
  await reset;
  assert.equal(settings.value.theme, "dark");
  assert.deepEqual(said(), ["Your settings can't be reset: Permission denied (os error 13)"]);
});

test("while Settings is open it says why itself, with no toast behind it", async () => {
  // `#failed`: "in Settings while it's open (Settings.svelte), over which no toast shows, else in one".
  const settings = await page({ ...DEFAULTS });
  await settings.load();
  settingsWindow.open = true;
  const dark = settings.update({ theme: "dark" });
  await settle();
  await next("set_settings").fail("No space left on device (os error 28)");
  await dark;
  assert.equal(settings.error, "No space left on device (os error 28)");
  assert.deepEqual(said(), []);
});

test("three quick changes of one setting never show an earlier one again", async () => {
  // `value`: "as saved, with the changes on their way to be saved over them".
  const settings = await page({ ...DEFAULTS });
  await settings.load();
  const all = ["light", "system", "dark"].map((theme) => settings.update({ theme }));
  await settle();
  for (const theme of ["light", "system", "dark"]) {
    assert.equal(settings.value.theme, "dark");
    const sent = next("set_settings");
    assert.equal(sent.args.settings.theme, theme);
    await sent.answer();
  }
  await Promise.all(all);
  assert.equal(settings.value.theme, "dark");
});

test("what's told as saved is what was saved, not the changes still waiting", async () => {
  // `onSaved`: "the app reads the settings as saved from then on".
  const settings = await page({ ...DEFAULTS });
  await settings.load();
  /** @type {unknown[]} */
  const told = [];
  settings.onSaved((/** @type {any} */ saved) => told.push([saved.theme, saved.video_height]));
  const both = [settings.update({ theme: "dark" }), settings.update({ video_height: 480 })];
  await settle();
  await next("set_settings").answer();
  assert.deepEqual(told, [["dark", null]]);
  await next("set_settings").answer();
  await Promise.all(both);
  assert.deepEqual(told.at(-1), ["dark", 480]);
});

test("settings that can't be read are said with Try again, and nothing is saved over them", async () => {
  // `load`: "the same reason isn't said each time"; `update` changes nothing it hasn't read.
  const settings = await page({ ...DEFAULTS, theme: "dark" });
  const why = "Your settings can't be read: Permission denied (os error 13)";
  unread = why;
  await settings.load();
  assert.equal(settings.value, null);
  assert.deepEqual(said(), [why]);
  toasts = [];
  await settings.load();
  assert.deepEqual(said(), [], "said again though nothing was asked for");
  await settings.update({ theme: "light" });
  assert.deepEqual(waiting(), [], "saved over settings that weren't read");
  assert.deepEqual(said(), [why], "a change that came to nothing, and no word of it");

  const [{ action }] = toasts;
  assert.equal(action?.label, "Try again");
  toasts = [];
  action?.run();
  await settle();
  assert.deepEqual(said(), [why]);
  unread = null;
  toasts[0].action?.run();
  await settle();
  assert.equal(settings.value.theme, "dark");
  assert.equal(settings.error, null);
  assert.deepEqual(said(), []);
});

test("settings set aside are said once, whenever they're read, with their folder to open", async () => {
  // CHANGELOG.md, 0.7.4 Fixes: "Damaged settings are kept, not overwritten."; `#sayIfSetAside`.
  const settings = await page({ ...DEFAULTS });
  unread = "Your settings can't be read: Permission denied (os error 13)";
  await settings.load();
  // Damaged, it's found once they can be read: after the start.
  unread = null;
  aside = ["settings-broken-2026-12-24.json"];
  toasts[0].action?.run();
  await settle();
  assert.deepEqual(said(), ["Your settings couldn't be read, so they're back to the defaults."]);
  toasts[0].action?.run();
  await settle();
  await next("open_data_dir").answer();
  toasts = [];
  await settings.load();
  assert.deepEqual(said(), []);
});
