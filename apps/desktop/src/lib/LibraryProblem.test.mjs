// The recovery screen (LibraryProblem.svelte), rendered as text with the app
// faked, on each system: what it says "Start a new library" does with the
// old library. On Windows its file and its videos are in two folders, the
// roaming one and the local one, and the page names both. When the library
// isn't what's wrong, it offers only to try again.
// node --test apps/desktop/src/lib/LibraryProblem.test.mjs
import assert from "node:assert/strict";
import { register } from "node:module";
import { test } from "node:test";

// The page's imports, faked; "./platform" says the system named in the
// page's own URL (`?windows`), so each system gets a page of its own.
const fakes = {
  "@tauri-apps/api/window": `export const getCurrentWindow = () => ({ show: async () => {} });`,
  "@tauri-apps/plugin-opener": `export const openUrl = () => {};`,
  "@tauri-apps/plugin-process": `export const relaunch = () => {};`,
  "./api": `export const api = {};`,
  "./Icon.svelte": `export default function Icon() {}`,
  "./Logo.svelte": `export default function Logo() {}`,
  "./links": `export const SUPPORT = "";`,
  "./theme.svelte": `export const theme = { apply() {} };`,
  "./UpdateBanner.svelte": `export default function UpdateBanner() {}`,
  "./updates.svelte": `export const updates = { start() {} };`,
};
const hooks = `
import { readFile } from "node:fs/promises";
import { compile } from ${JSON.stringify(import.meta.resolve("svelte/compiler"))};
const fakes = ${JSON.stringify(fakes)};
const page = (url) => url?.split("?")[0].endsWith("/LibraryProblem.svelte");
const module = (code) => ({ url: "data:text/javascript," + encodeURIComponent(code), shortCircuit: true });
export async function resolve(specifier, context, next) {
  if (page(context.parentURL) && specifier === "./platform")
    return module("export const os = " + JSON.stringify(new URL(context.parentURL).search.slice(1)) + ";");
  if (page(context.parentURL) && fakes[specifier]) return module(fakes[specifier]);
  return next(specifier, context);
}
export async function load(url, context, next) {
  if (!page(url)) return next(url, context);
  const { js } = compile(await readFile(new URL(url), "utf8"), { filename: url, generate: "server" });
  return { format: "module", source: js.code, shortCircuit: true };
}`;
register("data:text/javascript," + encodeURIComponent(hooks), import.meta.url);

const { render } = await import("svelte/server");

/** What the page says on `os`, as text, its spaces made single, of `error` and what's `wrong`.
 *  @param {string} os @param {string} error @param {string} wrong */
async function said(os, error = "file is not a database", wrong = "library") {
  const { default: page } = await import(`./LibraryProblem.svelte?${os}`);
  const { body } = render(page, { props: { error, wrong } });
  return body
    .replace(/<[^>]*>/g, "")
    .replace(/\s+/g, " ")
    .trim();
}

test("on Windows the page names both folders the old library moves to", async () => {
  const text = await said("windows");
  assert.match(
    text,
    /The old library moves to folders named library-broken- with the date, so it can be recovered or sent with a bug report: its file to the one in AppData\\Roaming, its videos and clips to the one in AppData\\Local\./,
  );
  assert.doesNotMatch(text, /with it/);
});

for (const os of ["mac", "linux"]) {
  test(`on ${os} the page says the videos and clips move with the library`, async () => {
    const text = await said(os);
    assert.match(
      text,
      /The old library moves to a folder beside it, named library-broken- with the date, its videos and clips with it, so it can be recovered or sent with a bug report\./,
    );
    assert.doesNotMatch(text, /AppData/);
  });
}

test("a damaged library can be set aside for a new one", async () => {
  const text = await said("linux");
  assert.match(text, /can't read the file .* Nothing has been deleted\. file is not a database Try again/);
  assert.match(text, /Start a new library/);
});

// Each with what's wrong and what to do, and never the offer to put the library aside.
for (const [wrong, error, says] of /** @type {const} */ ([
  ["full", "database or disk is full", /^VODscribe Your disk is full .* Try again Free up some space first/],
  ["busy", "database is locked", /Another program is using the file .* Try again Close that program first/],
  ["other", "~/models leads to /media/disk, which isn't there", /isn't there or can't be used\. .* connect the drive/],
])) {
  test(`when the library is well but ${error}, the page offers only to try again`, async () => {
    const text = await said("linux", error, wrong);
    assert.match(text, says);
    assert.ok(text.includes(`Nothing has been deleted. ${error} Try again`), text);
    assert.doesNotMatch(text, /Start a new library|can't read the file/);
  });
}

for (const os of ["windows", "mac", "linux"]) {
  test(`on ${os} a library with a linked folder says how to put it right`, async () => {
    const text = await said(os, "/data/clips is a link to /big/clips", "linked");
    assert.match(text, /\/data\/clips is a link to \/big\/clips/);
    // Someone's own files out first, whoever made the link, and help where neither fits.
    assert.match(
      text,
      /If you made the link: take any files of your own out .* by number, such as 12\.mp4, .* Then delete the link, in your file manager, and move/,
    );
    assert.match(text, /If you didn't: delete only the link, in your file manager\./);
    // Its own folders that aren't numbers, "incoming" from 0.7.2 and 0.7.3 too: a VOD may play from there.
    assert.match(
      text,
      /its folders too, but for received, given, arriving and incoming, and all those in sources and edits\./,
    );
    // Never just "delete the link": a command can empty the folder it leads to.
    assert.doesNotMatch(text, /delete (only )?the link(?!, in your file manager)/i);
    assert.match(text, /on another disk, or you aren't sure: change nothing, close VODscribe and ask for help\./);
    assert.match(text, /Get help/);
    assert.match(text, /Show the folder/);
    const aside = os === "windows" ? "folders named" : "a folder named";
    assert.ok(
      text.includes(`The old library moves to ${aside} library-broken- with the date, the link with it.`),
      text,
    );
    // It can be read, so nothing says otherwise, nor that its videos move.
    assert.doesNotMatch(text, /can't read the file|its videos and clips/);
  });
}
