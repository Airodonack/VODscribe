// The note before a clip is downloaded from its site, as the player's panel
// has it (Player.svelte), rendered as text with the real parts and stores; the
// shell is faked.
// node --test apps/desktop/src/lib/clipNote.test.mjs
import assert from "node:assert/strict";
import { register } from "node:module";
import { afterEach, test } from "node:test";

const fakes = {
  "@tauri-apps/api/core": `export const invoke = async () => [];
    export const convertFileSrc = (path) => path, isTauri = () => true;`,
  "@tauri-apps/api/event": `export const listen = async () => () => {};`,
};
const hooks = `
import { existsSync } from "node:fs";
import { stripTypeScriptTypes } from "node:module";
import { readFile } from "node:fs/promises";
import { compile, compileModule } from ${JSON.stringify(import.meta.resolve("svelte/compiler"))};
const fakes = ${JSON.stringify(fakes)};
export async function resolve(specifier, context, next) {
  const fake = fakes[specifier];
  if (fake) return { url: "data:text/javascript," + encodeURIComponent(fake), shortCircuit: true };
  if (!/^\\.\\.?\\//.test(specifier) || !context.parentURL?.includes("/src/lib/")) return next(specifier, context);
  const url = new URL(specifier, context.parentURL);
  return next(/\\.(ts|mjs)$/.test(specifier) || existsSync(url) ? specifier : specifier + ".ts", context);
}
export async function load(url, context, next) {
  if (!url.includes("/src/lib/") || !/\\.(svelte|ts)$/.test(url)) return next(url, context);
  const source = await readFile(new URL(url), "utf8");
  const module = (source) => ({ format: "module", source, shortCircuit: true });
  const options = { filename: url, generate: "server" };
  if (url.endsWith(".svelte")) return module(compile(source, options).js.code);
  const js = stripTypeScriptTypes(source, { mode: "transform" });
  return module(url.endsWith(".svelte.ts") ? compileModule(js, options).js.code : js);
}`;
register("data:text/javascript," + encodeURIComponent(hooks), import.meta.url);

/** The page, as far as the scripts use it. @type {any} */
const page = globalThis;
page.window = { addEventListener() {}, matchMedia: () => ({ matches: false, addEventListener() {} }) };
page.location = { origin: "http://localhost", hostname: "localhost", href: "http://localhost/" };

const { render } = await import("svelte/server");
const { clips } = await import("./clips.svelte.ts");
const { shortMode } = await import("./shortMode.svelte.ts");
const { default: Player } = await import("./Player.svelte");

/** A site's VOD, as the library has it. @param {string} platform @param {string} url */
const vod = (platform, url) => ({
  id: 7,
  platform,
  platform_id: "abc",
  url,
  title: "A VOD",
  channel: null,
  duration: 600,
  source_path: null,
  media: false,
  audio_only: false,
  thumb: null,
  status: "done",
  transcribed: "all",
});
const youtube = vod("youtube", "https://www.youtube.com/watch?v=abc");
const dailymotion = vod("dailymotion", "https://www.dailymotion.com/video/abc");

/** The panel of `shown`, as a page has it. @param {object} shown */
const panel = (shown) => render(/** @type {any} */ (Player), { props: { vod: shown, at: null, swap: true } }).body;
/**
 * The panel of `shown` once a clip of it is asked for, as a highlight pulled out
 * of the window asks (dragout.ts `takeOut`): the note waits for its answer.
 * @param {object} shown
 */
function asked(shown) {
  panel(shown);
  void clips.make(0, 60);
  assert.ok(clips.asking, "a clip from a site asks first");
  return panel(shown);
}
const note = /role="dialog"[^>]*aria-label="Before downloading a clip"[^]*Download clip/;

afterEach(() => void Object.assign(shortMode, { on: false, pane: false }));

// Source: clips.svelte.ts `make`: a clip asked for while the note is up is refused, so it's always there to answer.
test("a clip asked for beside the player has its note", () => {
  assert.doesNotMatch(panel(youtube), note);
  assert.match(asked(youtube), note);
});

test("a clip asked for with the player hidden has its note too", () => {
  Object.assign(shortMode, { on: true, pane: true });
  assert.match(asked(youtube), note);
});

test("a clip of a VOD whose site has no player has its note too", () => {
  assert.match(asked(dailymotion), note);
});
