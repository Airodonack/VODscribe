// What can be done with a VOD or an edit (actions.ts): the actions a row's
// menu and the player's header list, where a VOD's link goes, and what's
// asked before VODs are removed and edits deleted (removeWords.ts). The app,
// the questions and the stores of what's open are faked (globalThis.fake);
// the sites' links are the real ones (platform.ts).
// node --test apps/desktop/src/lib/actions.test.mjs
import assert from "node:assert/strict";
import { register } from "node:module";
import { beforeEach, test } from "node:test";

const fakes = {
  "@tauri-apps/plugin-clipboard-manager": `export const writeText = async (text) => void globalThis.fake.copied.push(text);`,
  "@tauri-apps/plugin-opener": `export const openUrl = async (url) => {
    if (globalThis.fake.noBrowser) throw "No such file or directory (os error 2)";
    globalThis.fake.opened.push(url);
  };`,
  "./api": `export const api = { removal: async (vods, edits) => globalThis.fake.removal(vods, edits) };`,
  "./ask": `export const ask = async (text, yes, cancel) => (globalThis.fake.asked.push([text, yes, cancel]), globalThis.fake.answer === yes);
    export const choose = async (text, yes, no, cancel) =>
      (globalThis.fake.asked.push([text, yes, no, cancel]), globalThis.fake.answer);`,
  "./cuts.svelte": `export const cuts = globalThis.fake.cuts;`,
  "./edits.svelte": `export const edits = {
      forVod: (id) => globalThis.fake.pieces[id] ?? [],
      remove: async (id) => void globalThis.fake.removed.push("edit " + id),
    };`,
  "./removal.svelte": `export const REMOVE = "Remove from the library";
    export const DELETE = "Remove and delete the video";
    export const removeVod = async (vod, video) => void globalThis.fake.removed.push((video ? "with its video " : "") + vod.id);`,
  "./selection.svelte": `export const count = (parts) => parts.filter(([n]) => n > 0).map(([n, one, many]) => n + " " + (n === 1 ? one : many)).join(" and ");`,
  "./toasts.svelte": `export const toast = {
    show: (message) => void globalThis.fake.said.push({ message }),
    error: (message, action) => void globalThis.fake.said.push({ message, action, error: true }),
  };`,
};
const hooks = `
const fakes = ${JSON.stringify(fakes)};
export async function resolve(specifier, context, next) {
  if (/\\/(actions|openLink|removeWords)\\.ts$/.test(context.parentURL ?? "") && fakes[specifier])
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
  /** Whether this computer has nothing to open a link with. */
  noBrowser: false,
  /** What toasts said. @type {{ message: string, error?: boolean, action?: { label: string, run: () => void } }[]} */
  said: [],
  /** The VOD open and its playhead. */
  cuts: { vodId: /** @type {number | null} */ (null), now: 0 },
  /** What removing takes and leaves, as the app says (crates/core `sources::Removal`).
   *  @type {(vods: number[], edits: number[]) => object} */
  removal: () => ({}),
  /** The edits with pieces of each VOD in their timelines. @type {Record<number, object[]>} */
  pieces: {},
  /** What was asked: its words and its buttons. @type {string[][]} */
  asked: [],
  /** The button pressed. @type {string | null} */
  answer: null,
  /** What was removed, in order. @type {string[]} */
  removed: [],
};
Object.assign(globalThis, { fake });
const { actionsFor, cancelAsks, deleteVideoAsks, removeEntries } = await import("./actions.ts");

beforeEach(() => {
  fake.copied = [];
  fake.opened = [];
  fake.noBrowser = false;
  fake.said = [];
  Object.assign(fake.cuts, { vodId: null, now: 0 });
  Object.assign(fake, { pieces: {}, asked: [], answer: null, removed: [] });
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

test("a VOD added by an http link opens on its site", async () => {
  // The app may open https links alone (capabilities/default.json), so this one did nothing.
  const other = vod(1, { platform: "vimeo", platform_id: "76979871", url: "http://vimeo.com/76979871" });
  const { opened } = await links({ kind: "vod", vod: other });
  assert.equal(opened, "https://vimeo.com/76979871?t=0");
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

const KEEP = "Keep";
const REMOVE = "Remove from the library";
const DELETE = "Remove and delete the video";
const BEST = { title: "Best of", edit: true };

/** Edit `id`, rendered or not. @param {number} id @param {string} title @param {string | null} [file] */
const edit = (id, title, file = null) => /** @type {any} */ ({ id, title, status: "ready", file_path: file });

/** Presses Remove on `vods` and `gone` (edits), the app saying what uses each
 *  VOD (`users`), which were received, and `more` of the edits: what's asked.
 *  @param {any[]} vods @param {any[]} gone
 *  @param {{ users?: Record<number, object[]>, received?: number[], more?: object }} [of] */
async function asked(vods, gone, { users = {}, received = [], more = {} } = {}) {
  fake.removal = (ids) => ({
    vods: ids.map((id) => ({ id, received: received.includes(id), users: users[id] ?? [] })),
    clips: 0,
    handed_out: false,
    kept: [],
    ...more,
  });
  await removeEntries(vods, gone);
  return fake.asked.at(-1) ?? [];
}

/** A file the user added. @param {number} id */
const added = (id) => vod(id, { platform: "local", source_path: `/home/me/${id}.mp4` });

test("Removing several VODs, some in an edit, says which are erased whichever way it's answered", async () => {
  fake.pieces = { 1: [edit(5, "Best of")] };
  fake.answer = REMOVE;
  assert.deepEqual(await asked([vod(1), vod(2)], [], { users: { 1: [BEST] } }), [
    "Remove 2 VODs? Their clips are deleted, except files you dragged into other apps or showed in their folder, " +
      "and downloading or transcribing them stops. “VOD 1” has pieces in “Best of”, which stay. " +
      "Remove from the library keeps its video and transcript. " +
      "Remove and delete the video keeps only what the edit uses. " +
      "Nothing uses “VOD 2”: its transcript and any downloaded audio or video are erased either way.",
    REMOVE,
    DELETE,
    KEEP,
  ]);
  assert.deepEqual(fake.removed, ["1", "2"]);
});

test("a mixed pick's received videos are erased, and files added from this computer stay", async () => {
  const [text] = await asked([vod(1), vod(2), added(3), added(4), vod(5)], [], {
    users: { 1: [BEST], 5: [BEST, { title: "Highlights", edit: true }] },
    received: [3],
  });
  assert.match(text, /“VOD 1” and “VOD 5” have pieces in “Best of” and “Highlights”, which stay\. /);
  assert.match(text, /keeps their videos and transcripts\. .* keeps only what the edits use\. /);
  assert.ok(
    text.endsWith(
      "Nothing uses “VOD 2”, “VOD 3” and “VOD 4”: their transcripts, any downloaded audio or video and the video " +
        "received from another app are erased either way. The file you added stays where it is.",
    ),
    text,
  );
});

test("a VOD only a clip in an edit's clip bar uses can be kept for it", async () => {
  fake.answer = DELETE;
  const [text, ...buttons] = await asked([vod(1)], [], { users: { 1: [BEST] } });
  assert.equal(
    text,
    "Remove “VOD 1”? Its clips are deleted, except files you dragged into other apps or showed in their folder, and " +
      "downloading or transcribing it stops. Its pieces in “Best of” stay. Remove from the library keeps its video and transcript. " +
      "Remove and delete the video keeps only what the edit uses.",
  );
  assert.deepEqual(buttons, [REMOVE, DELETE, KEEP]);
  assert.deepEqual(fake.removed, ["with its video 1"]);
});

test("a file added from this computer has only its transcription to stop", async () => {
  const [text] = await asked([added(1)], [], { users: { 1: [BEST] } });
  assert.match(text, /, and transcribing it stops\. /);
});

test("a VOD removed says what was kept of another for its clips alone", async () => {
  const [text] = await asked([vod(1)], [], { more: { kept: ["Day 1"] } });
  assert.match(text, /What was kept of “Day 1” is erased too\./);
});

test("a VOD another VOD's clips use can be kept for them", async () => {
  const users = [BEST, { title: "Day 2", edit: false }];
  const [text] = await asked([vod(1)], [], { users: { 1: users } });
  assert.match(text, /Its pieces in “Best of” and the clips of “Day 2” stay\. .* keeps only what they use\.$/);
});

test("VODs nothing uses are erased, by what each is", async () => {
  const except =
    "are erased from this computer, except clip files you dragged into other apps or showed in their folder.";
  assert.deepEqual(await asked([vod(1)], []), [
    `Remove “VOD 1”? Its transcript, its clips and any downloaded audio or video ${except}`,
    "Remove",
    KEEP,
  ]);
  const [received] = await asked([added(1)], [], { received: [1] });
  assert.equal(received, `Remove “VOD 1”? Its transcript, its clips and the video received from another app ${except}`);
  const [own] = await asked([added(1)], []);
  assert.equal(own, `Remove “VOD 1”? Its transcript and its clips ${except} The file you added stays where it is.`);
  const [several] = await asked([vod(1), added(2), added(3)], []);
  assert.equal(
    several,
    `Remove 3 VODs? The VODs' transcripts, their clips and any downloaded audio or video ${except} ` +
      "The files you added stay where they are.",
  );
  assert.deepEqual(fake.removed, [], "removed without a yes");
});

test("deleting edits says what goes with them", async () => {
  assert.deepEqual(await asked([], [edit(5, "Best of")]), ["Delete the edit “Best of”?", "Delete", KEEP]);
  assert.equal((await asked([], [edit(5, "Best of", "/e.mp4")]))[0], "Delete the edit “Best of” and its video?");
  const more = { clips: 3, handed_out: true, kept: ["Day 1"] };
  assert.equal(
    (await asked([], [edit(5, "Best of", "/e.mp4")], { more }))[0],
    "Delete the edit “Best of”, its video and the 3 clips in its clip bar? What was kept of “Day 1” is erased too. " +
      "Files you dragged into other apps or showed in their folder stay.",
  );
  assert.equal(
    (await asked([], [edit(5, "a", "/a.mp4"), edit(6, "b")], { more: { clips: 1 } }))[0],
    "Delete 2 edits, their videos and the clip in their clip bars?",
  );
  fake.answer = "Remove";
  const [text] = await asked([vod(1)], [edit(5, "Best of", "/e.mp4")], { more: { clips: 1 } });
  assert.equal(
    text,
    "Remove 1 VOD and 1 edit? The VOD's transcript, its clips and any downloaded audio or video are erased from this " +
      "computer, except clip files you dragged into other apps or showed in their folder. The edit is deleted, with " +
      "its video and the clip in its clip bar.",
  );
  assert.deepEqual(fake.removed, ["edit 5", "1"]);
});

test("a long pick names two of what it says and how many more", async () => {
  const vods = [1, 2, 3, 4, 5, 6].map((id) => vod(id));
  const [text] = await asked(vods, [], { users: { 1: [BEST], 2: [BEST] } });
  assert.match(text, /“VOD 1” and “VOD 2” have .* Nothing uses “VOD 3”, “VOD 4” and 2 more: their transcripts /);
});

// removal.svelte.ts `removeVod`: "if that fails (offline, a full disk) nothing is removed yet and it asks again what to
// do: called off there, the VOD stays". Its page had closed by then.
test("a VOD is closed before it goes, unless it may stay as what edits use can't be kept", async () => {
  const closed = async (/** @type {string} */ answer) => {
    const ids = /** @type {number[]} */ ([]);
    Object.assign(fake, { answer, removed: [] });
    fake.removal = (vods) => ({ vods: vods.map((id) => ({ id, users: [BEST] })), clips: 0, kept: [] });
    await removeEntries([vod(1)], [], { onremove: (id) => void ids.push(id) });
    return [fake.removed, ids];
  };
  assert.deepEqual(await closed(REMOVE), [["1"], [1]]);
  assert.deepEqual(await closed(DELETE), [["with its video 1"], []]);
});

test("nothing is asked or removed when the app can't say what would go", async () => {
  fake.answer = "Remove";
  fake.removal = () => Promise.reject("The library is busy.");
  assert.equal(await removeEntries([vod(1)], []), false);
  assert.deepEqual([fake.asked, fake.removed], [[], []]);
  assert.deepEqual(
    fake.said.map((s) => s.message),
    ["Couldn't tell what removing would take: The library is busy."],
  );
});

test("a link that can't be opened says so, with its address and a way to copy it", async () => {
  fake.noBrowser = true;
  const kick = vod(1, { platform: "kick", url: "https://kick.com/x/videos/1" });
  await actionsFor({ kind: "vod", vod: kick })
    .find((a) => a.id === "open")
    ?.run();
  const [said] = fake.said;
  assert.equal(said?.message, "Couldn't open https://kick.com/x/videos/1");
  assert.ok(said.error, "it stays until it's dismissed");
  assert.equal(said.action?.label, "Copy link");
  said.action?.run();
  assert.deepEqual(fake.copied, ["https://kick.com/x/videos/1"]);
});

test("Cancel asks a paused transcription whether it stays paused, one that's going whether it goes on", () => {
  const kept = "What's transcribed so far is kept; what's downloaded for the rest is deleted.";
  assert.deepEqual(cancelAsks(vod(1, { status: "paused" })), [
    `Cancel transcribing “VOD 1”? ${kept}`,
    "Cancel it",
    "Keep it paused",
  ]);
  for (const status of ["queued", "downloading", "ready", "transcribing"])
    assert.deepEqual(cancelAsks(vod(1, { status })), [`Stop transcribing “VOD 1”? ${kept}`, "Stop", "Keep going"]);
  const onDisk = cancelAsks(vod(1, { status: "ready", media: "1.mp4" }))[0];
  assert.equal(onDisk, "Stop transcribing “VOD 1”? What's transcribed so far is kept.", "its video is on the disk");
});

test("Delete video speaks of a transcript only if there is one", () => {
  const asks = (/** @type {object} */ of) => deleteVideoAsks(vod(1, of), "").split("? ")[1];
  const here = "plays here again once it's downloaded again (rumble.com has no player VODscribe can show).";
  assert.equal(asks({ status: "none", transcribed: "none" }), "The video plays on YouTube instead.");
  assert.equal(asks({ status: "paused", transcribed: "none" }), "The video plays on YouTube instead.");
  assert.equal(
    asks({ status: "done", transcribed: "all" }),
    "The transcript stays, and the video plays on YouTube instead.",
  );
  assert.equal(
    asks({ status: "none", transcribed: "some", platform: "rumble", url: "https://rumble.com/v1" }),
    `The transcript stays, and the video ${here}`,
  );
  assert.equal(
    asks({ status: "transcribing", transcribed: "none" }),
    "Transcribing it stops, what's transcribed so far stays, and the video plays on YouTube instead.",
  );
  assert.ok(
    deleteVideoAsks(vod(1, { status: "done", transcribed: "all" }), " Its clips stay.").endsWith(". Its clips stay."),
  );
});
