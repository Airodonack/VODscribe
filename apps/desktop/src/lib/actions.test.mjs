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
      remove: async (id, onerror) =>
        void (globalThis.fake.stuck[id] ? onerror?.(globalThis.fake.stuck[id]) : globalThis.fake.removed.push("edit " + id)),
    };`,
  "./removal.svelte": `export const REMOVE = "Remove from the library";
    export const DELETE = "Remove and delete the video";
    export const DELETE_TRANSCRIPT = "Remove and delete the transcript";
    export const removeVod = async (vod, video, onerror) =>
      void (globalThis.fake.stuck[vod.id] ? onerror(globalThis.fake.stuck[vod.id]) : globalThis.fake.removed.push((video ? "with its video " : "") + vod.id));`,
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
  /** Why a VOD or edit can't be removed, by its id. @type {Record<number, string>} */
  stuck: {},
};
Object.assign(globalThis, { fake });
const { actionsFor, cancelAsks, deleteVideoAsks, removeEntries } = await import("./actions.ts");

beforeEach(() => {
  fake.copied = [];
  fake.opened = [];
  fake.noBrowser = false;
  fake.said = [];
  Object.assign(fake.cuts, { vodId: null, now: 0 });
  Object.assign(fake, { pieces: {}, asked: [], answer: null, removed: [], stuck: {} });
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

// Source: actions.ts `hasVideo`.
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
const DELETE_TRANSCRIPT = "Remove and delete the transcript";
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

const GIVEN = "clips you dragged into other apps or showed in their folder";
const FILES = "files you dragged into other apps or showed in their folder";
/** The question as its lines: an empty one between its parts. @param {string[]} lines */
const said = (...lines) => lines.join("\n");

test("Remove on a VOD an edit uses says what stays, what goes and what each way keeps", async () => {
  fake.answer = DELETE;
  assert.deepEqual(await asked([vod(1)], [], { users: { 1: [BEST] } }), [
    said(
      "Remove “VOD 1”?",
      "",
      `✓ Stays: its pieces in “Best of”, and ${FILES}.`,
      "✕ Goes: its other clips, and any downloading or transcribing under way.",
      "",
      "Remove from the library keeps its video and transcript.",
      "Remove and delete the video keeps only what the edit uses and what you dragged into other apps.",
    ),
    REMOVE,
    DELETE,
    KEEP,
  ]);
  assert.deepEqual(fake.removed, ["with its video 1"]);
});

// vods.rs `erase_source`: a file the user added is never deleted, its transcript is.
test("of a file the user added, the second way deletes the transcript, not the video", async () => {
  fake.answer = DELETE_TRANSCRIPT;
  const users = { 1: [BEST], 2: [BEST] };
  assert.deepEqual(await asked([added(1)], [], { users }), [
    said(
      "Remove “VOD 1”?",
      "",
      `✓ Stays: its pieces in “Best of”, the file you added, and ${GIVEN}.`,
      "✕ Goes: its other clips, and any transcribing under way.",
      "",
      "Remove from the library keeps its video and transcript.",
      "Remove and delete the transcript keeps only what the edit uses.",
    ),
    REMOVE,
    DELETE_TRANSCRIPT,
    KEEP,
  ]);
  assert.deepEqual(fake.removed, ["with its video 1"], "the second way is the same as for a site's VOD");
  assert.deepEqual(await asked([added(1), added(2)], [], { users }), [
    said(
      "Remove 2 VODs?",
      "",
      `✓ Stays: their pieces in “Best of”, the files you added, and ${GIVEN}.`,
      "✕ Goes: their other clips, and any transcribing under way.",
      "",
      "Remove from the library keeps their videos and transcripts.",
      "Remove and delete the transcript keeps only what the edit uses.",
    ),
    REMOVE,
    DELETE_TRANSCRIPT,
    KEEP,
  ]);
});

test("a video of the app's among those an edit uses is what the second way deletes", async () => {
  const users = { 1: [BEST], 2: [BEST] };
  const [received, , second] = await asked([added(1)], [], { users, received: [1] });
  assert.equal(second, DELETE, "a file received from another app");
  assert.match(received, /^✓ Stays: its pieces in “Best of”, and files you dragged/m);
  assert.match(
    received,
    /^Remove and delete the video keeps only what the edit uses and what you dragged into other apps\.$/m,
  );
  const [both, , its] = await asked([vod(1), added(2)], [], { users });
  assert.equal(its, DELETE, "a site's VOD beside a file the user added");
  assert.match(both, /^✓ Stays: their pieces in “Best of”, the file you added, and files /m);
});

test("Removing several VODs, some in an edit, says which are erased whichever way it's answered", async () => {
  fake.pieces = { 1: [edit(5, "Best of")] };
  fake.answer = REMOVE;
  assert.deepEqual(await asked([vod(1), vod(2)], [], { users: { 1: [BEST] } }), [
    said(
      "Remove 2 VODs?",
      "",
      `✓ Stays: the pieces of “VOD 1” in “Best of”, and ${FILES}.`,
      "✕ Goes: their other clips, any downloading or transcribing under way, and the transcript and any downloaded " +
        "audio or video of “VOD 2”, which nothing uses.",
      "",
      "For “VOD 1”, Remove from the library keeps its video and transcript.",
      "Remove and delete the video keeps only what the edit uses and what you dragged into other apps.",
    ),
    REMOVE,
    DELETE,
    KEEP,
  ]);
  assert.deepEqual(fake.removed, ["1", "2"]);
  const [text, , second] = await asked([added(1), added(2)], [], { users: { 1: [BEST] } });
  assert.equal(
    text,
    said(
      "Remove 2 VODs?",
      "",
      `✓ Stays: the pieces of “VOD 1” in “Best of”, the files you added, and ${GIVEN}.`,
      "✕ Goes: their other clips, any transcribing under way, and the transcript of “VOD 2”, which nothing uses.",
      "",
      "For “VOD 1”, Remove from the library keeps its video and transcript.",
      "Remove and delete the transcript keeps only what the edit uses.",
    ),
  );
  assert.equal(second, DELETE_TRANSCRIPT);
});

test("the second way is named for the VODs it's about: one nothing uses goes either way", async () => {
  const [text, , second] = await asked([added(1), vod(2)], [], { users: { 1: [BEST] } });
  assert.equal(second, DELETE_TRANSCRIPT);
  assert.match(text, /^For “VOD 1”, Remove from the library keeps its video and transcript\.$/m);
  assert.match(text, /and the transcript and any downloaded audio or video of “VOD 2”, which nothing uses\.$/m);
});

test("a mixed pick's received videos are erased, and files added from this computer stay", async () => {
  const [text] = await asked([vod(1), vod(2), added(3), added(4), vod(5)], [], {
    users: { 1: [BEST], 5: [BEST, { title: "Highlights", edit: true }] },
    received: [3],
  });
  assert.equal(
    text,
    said(
      "Remove 5 VODs?",
      "",
      `✓ Stays: the pieces of “VOD 1” and “VOD 5” in “Best of” and “Highlights”, the file you added, and ${FILES}.`,
      "✕ Goes: their other clips, any downloading or transcribing under way, and the transcripts, any downloaded audio " +
        "or video and the received video of “VOD 2”, “VOD 3” and “VOD 4”, which nothing uses.",
      "",
      "For “VOD 1” and “VOD 5”, Remove from the library keeps their videos and transcripts.",
      "Remove and delete the video keeps only what the edits use and what you dragged into other apps.",
    ),
  );
});

test("a VOD removed says what was kept of another for its clips alone", async () => {
  const [text] = await asked([vod(1)], [], { more: { kept: ["Day 1"] } });
  assert.match(text, /^✕ Goes: .*, and what was kept of “Day 1”\.$/m);
});

test("a VOD another VOD's clips use can be kept for them", async () => {
  const day2 = { title: "Day 2", edit: false };
  const [text] = await asked([vod(1)], [], { users: { 1: [BEST, day2] } });
  assert.match(text, /^✓ Stays: its pieces in “Best of” and the clips of “Day 2”, and files you dragged /m);
  assert.match(
    text,
    /^Remove and delete the video keeps only what the edit and the clips use and what you dragged into other apps\.$/m,
  );
  const [alone] = await asked([vod(1)], [], { users: { 1: [day2] } });
  assert.match(
    alone,
    /^Remove and delete the video keeps only what the clips use and what you dragged into other apps\.$/m,
  );
});

test("VODs nothing uses are erased, by what each is", async () => {
  assert.deepEqual(await asked([vod(1)], []), [
    said(
      "Remove “VOD 1”?",
      "",
      `✓ Stays: ${FILES}.`,
      "✕ Goes: its transcript, its other clips, and any downloaded audio or video.",
    ),
    "Remove",
    KEEP,
  ]);
  const [received] = await asked([added(1)], [], { received: [1] });
  assert.equal(
    received,
    said(
      "Remove “VOD 1”?",
      "",
      `✓ Stays: ${FILES}.`,
      "✕ Goes: its transcript, its other clips, and the video received from another app.",
    ),
  );
  const [own] = await asked([added(1)], []);
  assert.equal(
    own,
    said(
      "Remove “VOD 1”?",
      "",
      `✓ Stays: the file you added, and ${GIVEN}.`,
      "✕ Goes: its transcript, and its other clips.",
    ),
  );
  const [several] = await asked([vod(1), added(2), added(3)], []);
  assert.equal(
    several,
    said(
      "Remove 3 VODs?",
      "",
      `✓ Stays: the files you added, and ${FILES}.`,
      "✕ Goes: their transcripts, their other clips, and any downloaded audio or video.",
    ),
  );
  assert.deepEqual(fake.removed, [], "removed without a yes");
});

test("deleting edits says what goes with them, and nothing of what they haven't", async () => {
  assert.deepEqual(await asked([], [edit(5, "Best of")]), ["Delete the edit “Best of”?", "Delete", KEEP]);
  assert.equal(
    (await asked([], [edit(5, "Best of", "/e.mp4")]))[0],
    said("Delete the edit “Best of”?", "", "✕ Goes: its video."),
  );
  const more = { clips: 3, handed_out: true, kept: ["Day 1"] };
  assert.equal(
    (await asked([], [edit(5, "Best of", "/e.mp4")], { more }))[0],
    said(
      "Delete the edit “Best of”?",
      "",
      `✓ Stays: ${FILES}.`,
      "✕ Goes: what was kept of “Day 1”, its video, and the 3 clips in its clip bar, except those files.",
    ),
  );
  assert.equal(
    (await asked([], [edit(5, "a", "/a.mp4"), edit(6, "b")], { more: { clips: 1 } }))[0],
    said("Delete 2 edits?", "", "✕ Goes: their videos, and the clip in their clip bars."),
  );
});

test("VODs removed with edits say what goes of each", async () => {
  fake.answer = "Remove";
  const gone = [edit(5, "Best of", "/e.mp4")];
  assert.equal(
    (await asked([vod(1)], gone, { more: { clips: 1 } }))[0],
    said(
      "Remove 1 VOD and 1 edit?",
      "",
      `✓ Stays: ${FILES}.`,
      "✕ Goes: the VOD's transcript, its other clips, any downloaded audio or video, the edit, its video, and the clip " +
        "in its clip bar.",
    ),
  );
  assert.deepEqual(fake.removed, ["edit 5", "1"]);
  const more = { clips: 2, handed_out: true };
  const users = { 1: [{ title: "Highlights", edit: true }] };
  assert.equal(
    (await asked([added(1)], gone, { users, more }))[0],
    said(
      "Remove 1 VOD and 1 edit?",
      "",
      `✓ Stays: the VOD's pieces in “Highlights”, the file you added, and ${FILES}.`,
      "✕ Goes: the VOD's other clips, any transcribing under way, the edit, its video, and the 2 clips in its clip bar, " +
        "except those files.",
      "",
      "Remove from the library keeps the VOD's video and transcript.",
      "Remove and delete the transcript keeps only what “Highlights” uses.",
    ),
  );
  assert.match(
    (await asked([vod(1), added(2)], gone, { users }))[0],
    /the transcript of “VOD 2”, which nothing else uses, the edit, and its video\.$/m,
  );
});

test("a long pick names two of what it says and how many more", async () => {
  const vods = [1, 2, 3, 4, 5, 6].map((id) => vod(id));
  const [text] = await asked(vods, [], { users: { 1: [BEST], 2: [BEST] } });
  assert.match(text, /^✓ Stays: the pieces of “VOD 1” and “VOD 2” in “Best of”, and /m);
  assert.match(
    text,
    /the transcripts and any downloaded audio or video of “VOD 3”, “VOD 4” and 2 more, which nothing /,
  );
});

// removeWords.ts: the system's box shows plain text, so a sign's emoji form would be a picture in it.
test("the question has its two signs, each once, and no picture in their place", async () => {
  const [text] = await asked([added(1), vod(2)], [edit(5, "a", "/a.mp4")], {
    users: { 1: [BEST] },
    more: { clips: 2, handed_out: true, kept: ["Day 1"] },
  });
  assert.deepEqual(text.match(/[^\p{L}\p{N}\s“”.,?':]/gu), ["\u2713", "\u2715"]);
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

// actions.ts `removeEntries`: "All that couldn't go so far, a line each".
test("several that couldn't be removed are all named, with why, and the others go", async () => {
  fake.answer = "Remove";
  fake.removal = (vods) => ({ vods: vods.map((id) => ({ id, users: [] })), clips: 0, kept: [] });
  fake.stuck = { 1: "The disk is full.", 3: "The library is busy.", 5: "The disk is full." };
  assert.equal(await removeEntries([vod(1), vod(2), vod(3)], [EDIT.edit]), true);
  assert.deepEqual(fake.removed, ["2"]);
  assert.equal(
    fake.said.at(-1)?.message,
    "Couldn't delete “Edit”: The disk is full.\nCouldn't remove “VOD 1”: The disk is full.\nCouldn't remove “VOD 3”: The library is busy.",
  );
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

/** actions.ts `cancelAsks`: "It ends all that's asked of the VOD (`stretches`), an edit's too". */
test("Cancel on a VOD's row says so when an edit's transcription stops with it", () => {
  const asks = (/** @type {(number | null)[]} */ of) =>
    cancelAsks(
      vod(1, { status: "transcribing" }),
      of.map((asked_by) => ({ status: "queued", asked_by })),
    )[0];
  const says = / Your edits' transcription of it stops too\.$/;
  assert.match(asks([null, 7]), says);
  assert.doesNotMatch(asks([null]), says);
});

test("Delete video speaks of a transcript only if there is one", () => {
  const asks = (/** @type {object} */ of) => deleteVideoAsks(vod(1, of), "", false).split("? ")[1];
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
  const done = vod(1, { status: "done", transcribed: "all" });
  assert.ok(deleteVideoAsks(done, " Its clips stay.", false).endsWith(". Its clips stay."));
});

test("Delete video says in a paragraph of its own that the video was once dragged into another app", () => {
  const one = vod(1, { status: "done", transcribed: "all" });
  const [asks, used, ...more] = deleteVideoAsks(one, " Its clips stay.", true).split("\n\n");
  assert.equal(asks, deleteVideoAsks(one, " Its clips stay.", false));
  assert.equal(used, "It was once dragged into another app, which may still be using the file.");
  assert.deepEqual(more, []);
});
