// The screen for a library marked for a newer version (NewerLibrary.svelte),
// rendered as text with the app faked: what it says, and that it has no way
// to open the library.
// node --test apps/desktop/src/lib/NewerLibrary.test.mjs
import assert from "node:assert/strict";
import { register } from "node:module";
import { test } from "node:test";

// The page's imports, faked.
const fakes = {
  "@tauri-apps/api/window": `export const getCurrentWindow = () => ({ show: async () => {} });`,
  "@tauri-apps/plugin-opener": `export const openUrl = () => {};`,
  "./api": `export const api = {};`,
  "./Icon.svelte": `export default function Icon() {}`,
  "./Logo.svelte": `export default function Logo() {}`,
  "./links": `export const SITE = "", SUPPORT = "";`,
  "./theme.svelte": `export const theme = { apply() {} };`,
  "./UpdateBanner.svelte": `export default function UpdateBanner() {}`,
  "./updates.svelte": `export const updates = { start() {} };`,
};
const hooks = `
import { readFile } from "node:fs/promises";
import { compile } from ${JSON.stringify(import.meta.resolve("svelte/compiler"))};
const fakes = ${JSON.stringify(fakes)};
const page = (url) => url?.endsWith("/NewerLibrary.svelte");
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

const { render } = await import("svelte/server");
const { default: page } = await import("./NewerLibrary.svelte");

/**
 * The page, as text, its spaces made single, and its buttons'.
 * @param {string | null} copy
 * @param {string | null} from
 */
function said(copy, from = null) {
  const { body } = render(page, { props: { copy, from } });
  const plain = (/** @type {string} */ html) =>
    html
      .replace(/<[^>]*>/g, "")
      .replace(/\s+/g, " ")
      .trim();
  return { text: plain(body), buttons: [...body.matchAll(/<button[^>]*>(.*?)<\/button>/gs)].map((b) => plain(b[1])) };
}

test("a library that needs a newer version is said to be safe, with no way to open it", () => {
  const { text, buttons } = said(null);
  assert.match(text, /Your library needs a newer VODscribe/);
  assert.match(text, /Your library is safe, and nothing in it has been changed\./);
  assert.match(text, /Quit VODscribe, install it, then start it again\./);
  assert.deepEqual(buttons, ["Get the newest version", "Quit"]);
});

test("a copy from before the upgrade is told of only if there is one, and what not to do with it", () => {
  const { text, buttons } = said("library-v48.sqlite");
  assert.match(text, /A copy from before the upgrade, library-v48\.sqlite, is kept in the library's folder\./);
  assert.match(text, /Don't put it in the library's place yourself, as that can spoil both\. Ask us how\./);
  assert.deepEqual(buttons, ["Get the newest version", "Quit", "Ask us how.", "Show the folder"]);
  assert.doesNotMatch(said(null).text, /copy/);
});

test("a copy updated from elsewhere is told where, and isn't sent to the site's downloads", () => {
  const { text, buttons } = said(null, "the AUR");
  assert.match(
    text,
    /Quit VODscribe, update it from the AUR, then start it again\. Your library opens as you left it\./,
  );
  assert.doesNotMatch(text, /install it/);
  assert.deepEqual(buttons, ["Quit"]);
});
