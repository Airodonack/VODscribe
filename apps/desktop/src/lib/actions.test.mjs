// What can be done with a VOD or an edit (actions.ts): the actions a row's
// menu and the player's header list, and where a VOD's link goes. The app,
// the questions and the stores of what's open are faked (globalThis.fake);
// the sites' links are the real ones (platform.ts).
// node --test apps/desktop/src/lib/actions.test.mjs
import assert from "node:assert/strict";
import { register } from "node:module";
import { beforeEach, test } from "node:test";

const fakes = {
  "@tauri-apps/plugin-clipboard-manager": `export const writeText = async (text) => void globalThis.fake.copied.push(text);`,
  "@tauri-apps/plugin-opener": `export const openUrl = async (url) => void globalThis.fake.opened.push(url);`,
  "./api": `export const api = {};`,
  "./ask": `export const ask = async () => false;
    export const choose = async () => null;`,
  "./cuts.svelte": `export const cuts = globalThis.fake.cuts;`,
  "./edits.svelte": `export const edits = { forVod: () => [] };`,
  "./removal.svelte": `export const REMOVE = "Remove";
    export const DELETE = "Remove and delete the video";
    export const removeVod = async () => {};`,
  "./selection.svelte": `export const count = (parts) => parts.map(([n, one, many]) => n + " " + (n === 1 ? one : many)).join(" and ");`,
  "./toasts.svelte": `export const toast = { show: () => {}, error: () => {} };`,
};
const hooks = `
const fakes = ${JSON.stringify(fakes)};
export async function resolve(specifier, context, next) {
  if (context.parentURL?.endsWith("/actions.ts") && fakes[specifier])
    return { url: "data:text/javascript," + encodeURIComponent(fakes[specifier]), shortCircuit: true };
  if (/^\\.\\/\\w+$/.test(specifier) && context.parentURL?.startsWith("file:")) return next(specifier + ".ts", context);
  return next(specifier, context);
}`;
register("data:text/javascript," + encodeURIComponent(hooks), import.meta.url);

const fake = {
  /** @type {string[]} */
  copied: [],
  /** @type {string[]} */
  opened: [],
  /** The VOD open and its playhead. */
  cuts: { vodId: /** @type {number | null} */ (null), now: 0 },
};
Object.assign(globalThis, { fake });
const { actionsFor } = await import("./actions.ts");

beforeEach(() => {
  fake.copied = [];
  fake.opened = [];
  Object.assign(fake.cuts, { vodId: null, now: 0 });
});

/** VOD `id` of a site, as far as its actions read it. @param {number} id @param {object} [more] */
const vod = (id, more) =>
  /** @type {import("./api").Vod} */ (
    /** @type {unknown} */ ({
      id,
      title: `VOD ${id}`,
      platform: "youtube",
      platform_id: `yt${id}`,
      url: `https://www.youtube.com/watch?v=yt${id}`,
      source_path: null,
      media: null,
      partial: false,
      ...more,
    })
  );

const EDIT = {
  kind: /** @type {const} */ ("edit"),
  edit: /** @type {any} */ ({ id: 5, title: "Edit", status: "none" }),
};

/** What `target`'s copy says, and the links it copies and Open on opens. @param {import("./actions").Target} target */
async function links(target) {
  const all = actionsFor(target);
  const copy = all.find((a) => a.id === "copy");
  copy?.run();
  all.find((a) => a.id === "open")?.run();
  return { label: copy?.label, copied: fake.copied.pop(), opened: fake.opened.pop() };
}

test("the open VOD's links are to its playhead", async () => {
  Object.assign(fake.cuts, { vodId: 1, now: 75.8 });
  const to = "https://www.youtube.com/watch?v=yt1&t=75s";
  assert.deepEqual(await links({ kind: "vod", vod: vod(1) }), {
    label: "Copy link to this moment",
    copied: to,
    opened: to,
  });
});

test("a VOD that isn't open has no playhead: its links are to its start", async () => {
  Object.assign(fake.cuts, { vodId: 1, now: 75.8 });
  const to = "https://www.youtube.com/watch?v=yt2&t=0s";
  assert.deepEqual(await links({ kind: "vod", vod: vod(2) }), { label: "Copy link", copied: to, opened: to });
});

test("a time given is the one the links have", async () => {
  Object.assign(fake.cuts, { vodId: 1, now: 75.8 });
  assert.match((await links({ kind: "vod", vod: vod(1), at: 12 })).copied ?? "", /&t=12s$/);
});

test("a link that can't say a time doesn't promise the moment", async () => {
  Object.assign(fake.cuts, { vodId: 1, now: 75.8 });
  const kick = vod(1, { platform: "kick", url: "https://kick.com/x/videos/1" });
  const clip = vod(1, { platform: "twitch", platform_id: "FunnySlug", url: "https://clips.twitch.tv/FunnySlug" });
  assert.deepEqual(await links({ kind: "vod", vod: kick }), { label: "Copy link", copied: kick.url, opened: kick.url });
  assert.deepEqual(await links({ kind: "vod", vod: clip }), { label: "Copy link", copied: clip.url, opened: clip.url });
});

test("Remove on a row picked with others says how many, and removes them all", () => {
  let removed = 0;
  const removeAll = { label: "Remove 2 VODs and 1 edit", run: () => void removed++ };
  for (const target of [{ kind: /** @type {const} */ ("vod"), vod: vod(1) }, EDIT]) {
    const remove = actionsFor(target, { removeAll }).at(-1);
    assert.deepEqual([remove?.id, remove?.label], ["remove", "Remove 2 VODs and 1 edit…"]);
    remove?.run();
  }
  assert.equal(removed, 2);
});

test("Remove on a row by itself is that one's", () => {
  assert.equal(actionsFor({ kind: "vod", vod: vod(1) }).at(-1)?.label, "Remove…");
  assert.equal(actionsFor(EDIT).at(-1)?.label, "Delete edit…");
});

// Source: CHANGELOG.md, 0.7.4 Fixes: "Edits keep offering their last video. …"; actions.ts `hasVideo`.
test("an edit's menu shows its video, one from before a render that failed too", () => {
  /** @param {object} edit */
  const shows = (edit) => actionsFor({ ...EDIT, edit: { ...EDIT.edit, ...edit } }).some((a) => a.id === "folder");
  assert.equal(shows({ status: "ready", file_path: "best-of.mp4" }), true);
  assert.equal(shows({ status: "error", file_path: "best-of.mp4" }), true, "couldn't be rendered again");
  assert.equal(shows({ status: "error", file_path: null }), false, "never rendered");
  assert.equal(shows({ status: "cutting", file_path: "best-of.mp4" }), false, "being rendered");
});
