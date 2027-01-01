// Changes made one after another, and undo among them: the real stores,
// writes.ts, undo.ts and api.ts, with the shell faked as a busy app, which
// may take the commands waiting for its library in any order (the newest first here).
// node --test apps/desktop/src/lib/changes.test.mjs
import assert from "node:assert/strict";
import { register } from "node:module";
import { beforeEach, test } from "node:test";

const fakes = {
  "@tauri-apps/api/core": `export const invoke = (...a) => globalThis.shell.invoke(...a);
    export const convertFileSrc = (path) => path, isTauri = () => true;`,
  "@tauri-apps/api/event": `export const listen = (...a) => globalThis.shell.listen(...a);`,
};
const hooks = `
import { existsSync } from "node:fs";
import { stripTypeScriptTypes } from "node:module";
import { readFile } from "node:fs/promises";
import { compileModule } from ${JSON.stringify(import.meta.resolve("svelte/compiler"))};
const fakes = ${JSON.stringify(fakes)};
export async function resolve(specifier, context, next) {
  if (fakes[specifier])
    return { url: "data:text/javascript," + encodeURIComponent(fakes[specifier]), shortCircuit: true };
  if (!/^\\.\\.?\\//.test(specifier) || !context.parentURL?.includes("/src/lib/")) return next(specifier, context);
  const url = new URL(specifier, context.parentURL);
  return next(/\\.(ts|mjs)$/.test(specifier) || existsSync(url) ? specifier : specifier + ".ts", context);
}
export async function load(url, context, next) {
  if (!url.includes("/src/lib/") || !url.endsWith(".ts")) return next(url, context);
  const source = stripTypeScriptTypes(await readFile(new URL(url), "utf8"), { mode: "transform" });
  const js = url.endsWith(".svelte.ts") ? compileModule(source, { filename: url, generate: "client" }).js.code : source;
  return { format: "module", source: js, shortCircuit: true };
}`;
register("data:text/javascript," + encodeURIComponent(hooks), import.meta.url);

/** The page's window, as far as the stores use it. @type {any} */
const page = globalThis;
page.window = { addEventListener() {}, removeEventListener() {} };

/** VOD 1's marks and clips and edit 1, as the app has them, and what its undo goes back through.
 *  @typedef {{ marks: any[], clips: any[], title: string, pieces: any[] }} Library */
/** @type {Library} */
let library;
/** @type {{ label: string, before: Library }[]} */
let history = [];
let revision = 1;
/** Whether the app's news of an undo reaches the page before its answer. */
let newsFirst = true;
beforeEach(async () => {
  library = {
    marks: [{ id: 5, vod_id: 1, kind: "chapter", start: 3, text: "Intro", mine: true }],
    clips: [{ id: 8, vod_id: 1, start: 0, end: 5, title: "Hello", shown: true, status: "ready", bar: null }],
    title: "Best of",
    pieces: [{ id: 11, vod_id: 1, start: 0, end: 60 }],
  };
  history = [];
  cuts.doc = clips.doc = null;
  cuts.open(1);
  clips.open(1, false);
  edits.openEdit(1);
  await settle();
  asked.length = 0;
});

const edit = () => ({
  id: 1,
  title: library.title,
  status: "none",
  revision,
  pieces: library.pieces.length,
  length: library.pieces.reduce((sum, p) => sum + p.end - p.start, 0),
  vod_ids: [1],
  ranges: [],
  snippet_of: null,
});
const view = () => ({ edit: edit(), pieces: library.pieces });
/** A step of undo: `label`, and what it makes of the library; `held`, one with the step before (app history.rs `Moved`).
 *  @param {string} label @param {Partial<Library>} change */
const step = (label, change, held = false) => {
  if (!held) history.push({ label, before: library });
  library = { ...library, ...change };
  revision++;
};
/** @param {any[]} list @param {number} id @param {object} change */
const with_ = (list, id, change) => list.map((one) => (one.id === id ? { ...one, ...change } : one));
/** @type {Record<string, (args: any) => unknown>} */
const changes = {
  move_mark: ({ id, time, held }) => step("Chapter moved", { marks: with_(library.marks, id, { start: time }) }, held),
  add_clip: ({ start, end }) => {
    const made = { id: 9, vod_id: 1, start, end, title: "New", shown: true, status: "ready", bar: null };
    step("Clip added", { clips: [...library.clips, made] });
    return made;
  },
  rename_clip: ({ id, title }) => {
    step("Clip renamed", { clips: with_(library.clips, id, { title }) });
    return library.clips.find((c) => c.id === id);
  },
  delete_clip: ({ id }) => step("Clip deleted", { clips: library.clips.filter((c) => c.id !== id) }),
  trim_piece: ({ id, start, end }) => {
    step("Piece resized", { pieces: with_(library.pieces, id, { start, end }) });
    return view();
  },
  undo: ({ view: doc }) => {
    const last = history.pop();
    if (!last) return null;
    library = last.before;
    const news = { ...doc, revision: ++revision };
    if (newsFirst) tell("restored", news);
    else setTimeout(() => tell("restored", news), 5);
    return { doc, label: last.label, revision };
  },
};
/** @type {Record<string, () => unknown>} */
const reads = {
  list_marks: () => library.marks,
  list_clips: () => library.clips,
  list_edits: () => [edit()],
  get_edit: view,
  get_timeline: () => ({ layers: [], events: [], marks: { user: true, imported: true } }),
};
/** What was read, in order. @type {string[]} */
const asked = [];
/** The changes the app has been sent and not made yet. @type {(() => void)[]} */
const waiting = [];
/** The app's library let go: it's taken by the change sent last. */
const next = () => waiting.pop()?.();
/** @type {Map<string, Set<(e: { payload: unknown }) => void>>} */
const listeners = new Map();
page.shell = {
  /** @param {string} name @param {any} args */
  invoke(name, args) {
    if (!changes[name]) {
      asked.push(name);
      return Promise.resolve(reads[name]?.() ?? null);
    }
    return new Promise((resolve) => {
      waiting.push(() => resolve(changes[name](args)));
      setTimeout(next, 1);
    });
  },
  /** @param {string} name @param {(e: { payload: unknown }) => void} handler */
  async listen(name, handler) {
    listeners.set(name, (listeners.get(name) ?? new Set()).add(handler));
    return () => listeners.get(name)?.delete(handler);
  },
};
/** The app says `name` of `payload`. @param {string} name @param {unknown} payload */
const tell = (name, payload) => listeners.get(name)?.forEach((handler) => handler({ payload }));
/** Till the app has made what it was sent, one change after another, and told of it: on a busy computer that takes
 *  longer than any one wait. */
const settle = async () => {
  let made;
  do {
    made = !waiting.length;
    await new Promise((resolve) => setTimeout(resolve, 30));
  } while (!made || waiting.length);
};

const { cuts, markKey } = await import("./cuts.svelte.ts");
const { clips } = await import("./clips.svelte.ts");
const { focusCame } = await import("./textFocus.ts");
const { edits } = await import("./edits.svelte.ts");
const { snippets } = await import("./selection.svelte.ts");
const { toast } = await import("./toasts.svelte.ts");
const { readAgain, undoOf, undoRedo } = await import("./undo.ts");
const { events } = await import("./api.ts");
// As App.svelte hears it.
await events.restored((doc) => readAgain(doc));

/** @type {import("./api").Doc} */
const VOD = { kind: "vod", id: 1 };
/** @type {import("./api").Doc} */
const EDIT = { kind: "edit", id: 1 };

// api.ts `api`: "Each that's a step of undo ... goes `inOrder` ...: the app does them in the order asked for."
test("a chapter moved again and again by a held key stays where it was moved last", async () => {
  for (const time of [4, 5, 6, 7]) cuts.move(5, time);
  await settle();
  assert.equal(library.marks[0].start, 7);
  assert.equal(cuts.all[0].start, 7);
});

// cuts.svelte.ts `move`: "`held`, by a key held down since the move before, undone as one with it."
test("Ctrl+Z after a key held on a chapter puts it back where the key found it", async () => {
  cuts.selected = 5;
  /** @param {boolean} repeat @returns {any} */
  const press = (repeat) => ({ key: ".", repeat, ctrlKey: false, altKey: false, shiftKey: false, metaKey: false });
  const at = { fps: 30, length: 60, now: 3, pause() {}, seekTo() {} };
  for (const repeat of [false, true, true, true]) markKey(press(repeat), at);
  await settle();
  assert.equal(library.marks[0].start, 3 + 4 / 30);
  undoRedo(false, VOD);
  await settle();
  assert.equal(library.marks[0].start, 3);
});

// cuts.svelte.ts `markKey`: "The playhead gone on from it ... the keys are the playhead's again, from where it is".
test("a chapter clicked, and the playhead gone on from it: the frame and seek keys leave it, and the playhead's place", async () => {
  /** @type {number[]} */
  const sought = [];
  const at = { fps: 30, length: 60, now: 5, pause() {}, seekTo: (/** @type {number} */ t) => void sought.push(t) };
  for (const key of [".", "ArrowRight"]) {
    cuts.selected = 5;
    /** @type {any} */
    const press = { key, repeat: false, ctrlKey: false, altKey: false, shiftKey: false, metaKey: false };
    assert.equal(markKey(press, at), false, `${key}: the player's`);
    assert.equal(cuts.selected, null, key);
  }
  await settle();
  assert.deepEqual([library.marks[0].start, sought], [3, []]);
  // On its frame, or as its picture settles a frame off: the chapter's.
  for (const now of [3, 3 - 1 / 30, 3 + 0.25 / 30]) {
    cuts.selected = 5;
    const was = cuts.all[0].start;
    /** @type {any} */
    const press = { key: ".", repeat: false, ctrlKey: false, altKey: false, shiftKey: false, metaKey: false };
    assert.equal(markKey(press, { ...at, now: now - 3 + was }), true);
    assert.ok(cuts.all[0].start > was);
  }
  await settle();
});

// cuts.svelte.ts `markKey`: "on a button reached by key, it's the button's".
test("Enter with a chapter selected opens its title, but presses a button reached by Tab", () => {
  const at = { fps: 30, length: 60, now: 3, pause() {}, seekTo() {} };
  /** What has the focus: `is`, the selectors it matches. @param {string[]} is */
  const focus = (...is) => ({ matches: (/** @type {string} */ s) => s.split(", ").some((one) => is.includes(one)) });
  /** @param {object} target @returns {any} */
  const enter = (target) => ({ key: "Enter", target, ctrlKey: false, altKey: false, shiftKey: false, metaKey: false });
  const clicked = focus("button");
  const tabbed = focus("button", ":focus-visible");
  const page = focus();
  cuts.selected = 5;
  focusCame(/** @type {any} */ (tabbed));
  assert.equal(markKey(enter(tabbed), at), false);
  assert.equal(cuts.editing, null);
  // A click's focus isn't the button's Enter, though the browser shows it from the first key on.
  focusCame(/** @type {any} */ (clicked));
  clicked.matches = () => true;
  for (const target of [clicked, page]) {
    assert.equal(markKey(enter(target), at), true);
    assert.equal(cuts.editing, 5);
    cuts.editing = null;
  }
  // The title's box gives the focus back to the button, which shows it then: clicked, it's still no key's.
  focusCame(/** @type {any} */ (focus("input", ":focus-visible")));
  focusCame(/** @type {any} */ (clicked));
  assert.equal(markKey(enter(clicked), at), true);
  cuts.editing = null;
  cuts.selected = null;
});

// writes.ts: "an undo right after a change ... could undo the change before it"; 0.7.1 Fixes: "Undo undoes the latest
// change."
for (const [what, label, change] of /** @type {[string, string, () => unknown][]} */ ([
  ["a clip deleted", "Clip deleted", () => clips.remove(8)],
  ["a clip renamed", "Clip renamed", () => clips.rename(8, "The landing")],
  ["a clip made", "Clip added", () => clips.make(10, 20)],
  ["a mark moved", "Chapter moved", () => cuts.move(5, 9)],
  ["a piece trimmed", "Piece resized", () => edits.trim(11, 5, 60)],
]))
  test(`Ctrl+Z right after ${what} undoes that, not the change before it`, async () => {
    cuts.move(5, 4);
    await settle();
    const before = library;
    void change();
    undoRedo(false, VOD);
    await settle();
    assert.equal(toast.shown?.message, `Undone: ${label}`);
    assert.deepEqual(library, before);
  });

// undo.ts `undoOf`: "none if another was asked for already, and gone once one is ..., as undo would take that one back
// instead."
test("a message's Undo goes once a later change is made, its words staying", async () => {
  await clips.remove(8);
  toast.show("1 clip deleted", undoOf(VOD));
  assert.equal(toast.shown?.action?.label, "Undo");
  cuts.move(5, 4);
  assert.deepEqual([toast.shown?.message, toast.shown?.action], ["1 clip deleted", undefined]);
  await settle();
  // Asked for before the message came, and not saved yet.
  cuts.move(5, 5);
  toast.show("1 clip deleted", undoOf(VOD));
  assert.equal(toast.shown?.action, undefined);
  await settle();
});

// The same for what an undo offers.
test("an undo's Redo goes once a later change is made, which leaves nothing to redo", async () => {
  await clips.remove(8);
  undoRedo(false, VOD);
  await settle();
  assert.equal(toast.shown?.action?.label, "Redo");
  cuts.move(5, 4);
  assert.deepEqual([toast.shown?.message, toast.shown?.action], ["Undone: Clip deleted", undefined]);
  await settle();
});

// writes.ts `inLine`: "it takes its place in line at once, before what's changed after it's asked for".
test("a change made right after Ctrl+Z is made after it, and stays", async () => {
  cuts.move(5, 4);
  undoRedo(false, VOD);
  void clips.rename(8, "The landing");
  await settle();
  assert.equal(library.marks[0].start, 3, "the move undone");
  assert.equal(library.clips[0].title, "The landing");
});

// undo.ts `undoRedo`: "What's pressed next that goes by what the document holds (Delete at the playhead) waits till
// it's shown as it is now."
test("Delete right after Ctrl+Z goes by the pieces the undo put back", async () => {
  await edits.trim(11, 30, 60);
  assert.deepEqual(
    edits.pieces.map((p) => p.start),
    [30],
  );
  undoRedo(false, EDIT);
  const seen = await edits.inTurn(async () => edits.pieces.map((p) => p.start));
  assert.deepEqual(seen, [0]);
});

// edits.svelte.ts `reload`: "With its pieces changed, what's selected or picked on its timeline is let go".
test("Ctrl+Z of a piece's trim lets go of the piece selected, whose time is another's now", async () => {
  for (const take of [
    () => cuts.edgeHandled(11, { start: 0, end: 30 }, "end"),
    () => snippets.set([{ kind: "segment", start: 0, end: 30 }]),
  ]) {
    cuts.doc = EDIT;
    await edits.trim(11, 0, 30);
    take();
    undoRedo(false, EDIT);
    await settle();
    // What Delete goes by.
    assert.deepEqual([cuts.selection, cuts.selectedEdge, cuts.piece, snippets.items], [null, null, null, []]);
  }
});

test("the VOD shown keeps its selection when undo takes a stretch back out of an edit open behind it", async () => {
  step("Piece added", { pieces: [...library.pieces, { id: 12, vod_id: 1, start: 70, end: 80 }] });
  await edits.reload(1);
  cuts.selection = { start: 5, end: 10 };
  const undo = changes.undo;
  // What it changed is the edit, though it was added from the VOD.
  changes.undo = () => undo({ view: EDIT });
  undoRedo(false, { kind: "vod", id: 1 });
  await settle();
  changes.undo = undo;
  assert.deepEqual(cuts.selection, { start: 5, end: 10 });
  cuts.clearSelection();
});

test("Ctrl+Z of a change that leaves an edit's pieces alone leaves what's selected", async () => {
  await clips.rename(8, "The landing");
  cuts.selection = { start: 5, end: 10 };
  undoRedo(false, EDIT);
  await settle();
  assert.deepEqual(cuts.selection, { start: 5, end: 10 });
  cuts.clearSelection();
});

// undo.ts `readAgain`: "Once for the undo's answer and for the app's news of it ..., whichever comes first."
for (const [first, news] of /** @type {[string, boolean][]} */ ([
  ["news", true],
  ["answer", false],
]))
  test(`an undone edit is read once, the app's ${first} of it first`, async () => {
    newsFirst = news;
    await edits.trim(11, 30, 60);
    asked.length = 0;
    undoRedo(false, EDIT);
    await settle();
    assert.deepEqual(
      edits.pieces.map((p) => p.start),
      [0],
    );
    assert.equal(asked.filter((name) => name === "get_edit").length, 1);
  });
