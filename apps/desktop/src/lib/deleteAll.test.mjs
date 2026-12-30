// What "Delete all VODscribe data" lists, and what confirms it
// (deleteAll.ts, DeleteAll.svelte):
// node --test apps/desktop/src/lib/deleteAll.test.mjs
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { WORD, confirms, goes, isAll, some, stays, titleOf, whyStays } from "./deleteAll.ts";
import { formatBytes } from "./platform.ts";

const GB = 1e9;
/** A library with nothing but its own file. */
const EMPTY = {
  blocked: [],
  vods: 0,
  clips: 0,
  edits: 0,
  library: 4096,
  videos: 0,
  made: 0,
  tools: 0,
  aside: 0,
  aside_bytes: 0,
  total: 4096,
  added: 0,
  given: 0,
  given_bytes: 0,
  old_clips: false,
  others: [],
};
/** @param {import("./deleteAll.ts").Line[]} lines */
const texts = (lines) => lines.map((l) => l.text);

test("only the word confirms, and it's the one the app asks for", () => {
  for (const typed of ["delete", " Delete ", "DELETE"]) assert.equal(confirms(typed), true, typed);
  for (const typed of ["", " ", "d", "delet", "deleted", "delete all", "yes"])
    assert.equal(confirms(typed), false, typed);
  const rust = readFileSync(new URL("../../src-tauri/src/erase.rs", import.meta.url), "utf8");
  assert.ok(rust.includes(`const WORD: &str = "${WORD}";`), "erase.rs asks for another word");
});

test("each kind there is has a line with its size, and what there's none of has none", () => {
  assert.deepEqual(texts(goes(EMPTY)), [
    "Your library: 0 VODs, 0 clips and 0 edits, with their transcripts, chats, chapters and highlights",
    "Your settings, and the cookies of the sites' players",
  ]);
  const all = goes({
    ...EMPTY,
    vods: 1200,
    clips: 1,
    edits: 2,
    videos: 3 * GB,
    made: GB,
    tools: 2 * GB,
    aside: 1,
    aside_bytes: GB,
  });
  assert.deepEqual(texts(all), [
    "Your library: 1,200 VODs, 1 clip and 2 edits, with their transcripts, chats, chapters and highlights",
    "Videos VODscribe downloaded or received from other apps",
    "The video files of your clips and edits",
    "1 old library kept because it couldn't be opened, but not its videos and clips",
    "The speech model, tools and GPU add-on",
    "Your settings, and the cookies of the sites' players",
  ]);
  assert.equal(all[1].size, formatBytes(3 * GB));
});

/** @type {import("./api").EraseStaying} */
const TRIP = { path: "~/data/media/Trip", files: 2, bytes: GB, why: "other" };

test("what stays is said with where it is and why, and nothing that isn't there", () => {
  const always = [
    "Anything the video downloader (yt-dlp) kept in your own cache folder before 0.7.4, as other programs may use it",
    "VODscribe itself, until you uninstall it",
  ];
  assert.deepEqual(texts(stays(EMPTY)), always);
  const copy = { path: "~/data/library copy.sqlite", files: 1, bytes: GB, why: /** @type {const} */ ("copy") };
  const link = { path: "~/data/clips/1.mp4", files: 1, bytes: 0, why: /** @type {const} */ ("link") };
  const closed = { path: "~/data/work", files: 1, bytes: 0, why: /** @type {const} */ ("unreadable") };
  assert.deepEqual(
    stays({ ...EMPTY, added: 1, given: 2, given_bytes: GB, old_clips: true, others: [TRIP, copy, link, closed] }),
    [
      { text: "1 video file you added from your computer" },
      { text: "2 clip or edit files that other apps may be using, in VODscribe's clips folder", size: formatBytes(GB) },
      { text: "Clips older versions put in your Videos folder" },
      { text: "2 files in ~/data/media/Trip", note: whyStays(TRIP), size: formatBytes(GB) },
      { text: "~/data/library copy.sqlite", note: whyStays(copy), size: formatBytes(GB) },
      { text: "~/data/clips/1.mp4", note: whyStays(link), size: undefined },
      { text: "~/data/work", note: "VODscribe can't open this folder, so what's in it stays.", size: undefined },
      ...always.map((text) => ({ text })),
    ],
  );
});

test("all of it is said to be gone only when nothing is left, stopped or stayed", () => {
  /** @type {import("./api").EraseOutcome} */
  const gone = { deleted: true, begun: true, note: null, left: [], stays: [], web: false };
  assert.equal(isAll(gone), true);
  const couldnt = "VODscribe couldn't delete everything";
  /** @type {[Partial<import("./api").EraseOutcome>, string][]} */
  const others = [
    [{ deleted: false, begun: false, note: "Your library has changed since you asked." }, "Your data wasn't deleted"],
    [{ deleted: false, note: "Deleting your data stopped partway." }, couldnt],
    [{ left: [{ path: "~/data/media/1.mp4", error: "in use" }], stays: [TRIP] }, couldnt],
    [{ web: true }, couldnt],
    [{ stays: [TRIP] }, "VODscribe's data was deleted, but some files stayed"],
  ];
  for (const [but, title] of others) {
    const outcome = { ...gone, ...but };
    assert.equal(isAll(outcome), false, JSON.stringify(but));
    assert.equal(titleOf(outcome), title);
  }
});

test("of a long list of files some are shown, and how many more there are", () => {
  const files = Array.from({ length: 1000 }, (_, n) => `~/data/media/${n}.mp4`);
  assert.deepEqual(some(files), { rows: files.slice(0, 20), more: 980 });
  assert.deepEqual(some(files.slice(0, 20)), { rows: files.slice(0, 20), more: 0 });
  assert.deepEqual(some([]), { rows: [], more: 0 });
});
