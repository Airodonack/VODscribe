// The edits store (edits.svelte.ts), with the app faked: compiled as the
// app's build does (types stripped, then Svelte's runes); each call to the
// app answers when the test says, and the test sends the app's events.
// node --test apps/desktop/src/lib/edits.test.mjs
import assert from "node:assert/strict";
import { register } from "node:module";
import { test } from "node:test";

// edits.svelte.ts's imports from the app are the fakes below; media.ts and writes.ts are the .ts files they are.
const fakes = {
  "./api": `export const api = globalThis.fake.api; export const events = globalThis.fake.events;`,
  "./nav.svelte": `export const nav = { forget: (doc) => globalThis.fake.forgot.push(doc) };`,
  "./clips.svelte": `export const clips = { reload() {} };`,
  "./cuts.svelte": `export const cuts = globalThis.fake.cuts;`,
  "./selection.svelte": `export const snippets = { keep() {} };`,
  "./toasts.svelte": `export const toast = { error: (said) => globalThis.fake.said.push(said), drop() {} };`,
};
const hooks = `
import { stripTypeScriptTypes } from "node:module";
import { readFile } from "node:fs/promises";
import { compileModule } from ${JSON.stringify(import.meta.resolve("svelte/compiler"))};
const fakes = ${JSON.stringify(fakes)};
export async function resolve(specifier, context, next) {
  if (context.parentURL?.endsWith("/edits.svelte.ts") && fakes[specifier])
    return { url: "data:text/javascript," + encodeURIComponent(fakes[specifier]), shortCircuit: true };
  if (specifier.startsWith("./") && !/\\.[a-z]+$/.test(specifier) && context.parentURL?.startsWith("file:"))
    return next(specifier + ".ts", context);
  return next(specifier, context);
}
export async function load(url, context, next) {
  if (!url.endsWith(".svelte.ts")) return next(url, context);
  const source = stripTypeScriptTypes(await readFile(new URL(url), "utf8"), { mode: "transform" });
  const { js } = compileModule(source, { filename: url, generate: "client" });
  return { format: "module", source: js.code, shortCircuit: true };
}`;
register("data:text/javascript," + encodeURIComponent(hooks), import.meta.url);

/** The events the store listens to, by name, and the answers held back.
 *  @type {Record<string, (value: any) => void>} */
const heard = {};
/** @type {Map<string, (value: unknown) => void>} */
const held = new Map();
/** A call to the app answered once the test says (`answer`). @param {string} name */
const later = (name) => () => new Promise((resolve) => held.set(name, resolve));
/** @param {string} name @param {unknown} value */
const answer = (name, value) => held.get(name)?.(value);
/** @param {string} name */
const on = (name) => (/** @type {(value: any) => void} */ cb) => ((heard[name] = cb), Promise.resolve(() => {}));
/** The timeline's selection, as cuts.svelte.ts has it. */
const cuts = {
  doc: null,
  /** @type {{ start: number, end: number } | null} */
  selection: null,
  /** @param {{ id: number }} doc */
  isOf: (doc) => doc.id === edits.openId,
  clearSelection: () => void (cuts.selection = null),
  /** The piece whose edge was just handled. @type {number | null} */
  piece: null,
  /** Ctrl+X has just taken something out. */
  justCut: false,
  acts: 0,
  acted: () => void (cuts.acts++, (cuts.justCut = false)),
};
/** The stretches taken out of edits, in order. @type {[number, number, number][]} */
const taken = [];
/** What went wrong, as it was said. @type {string[]} */
const said = [];
globalThis.fake = {
  cuts,
  /** What back and forward were told is gone. @type {{ kind: string, id: number }[]} */
  forgot: [],
  said,
  api: {
    listEdits: later("listEdits"),
    renameEdit: later("renameEdit"),
    getEdit: later("getEdit"),
    retryFootage: async () => {},
    addToEdit: later("addToEdit"),
    removePiece: later("removePiece"),
    removeStretch: async (/** @type {[number, number, number]} */ ...stretch) => (
      taken.push(stretch),
      { edit: edit(stretch[0], "none"), pieces: [] }
    ),
    /** @param {number} id */
    removeFromEdit: (id) => inOrder(() => ((removedFrom = id), later("removeFromEdit")())),
  },
  events: {
    edit: on("edit"),
    editProgress: on("editProgress"),
    editRemoved: on("editRemoved"),
    clipRemoved: on("clipRemoved"),
    footageProgress: on("footageProgress"),
    footage: on("footage"),
    vod: on("vod"),
    vodRemoved: on("vodRemoved"),
  },
};
/** The edit something was last taken out of. @type {number | null} */
let removedFrom = null;
const settle = () => new Promise((resolve) => setTimeout(resolve, 0));
/** @param {number} id @param {string} status */
const edit = (id, status, title = "Edit") => ({ id, title, status, snippet_of: null, vod_ids: [] });

const { edits } = await import("./edits.svelte.ts");
const { inOrder, saving } = await import("./writes.ts");

test("news of an edit that came before the list answers isn't undone by the list", async () => {
  edits.start();
  // Read as rendering; its render's "ready" reaches the page first.
  heard.edit(edit(1, "ready"));
  answer("listEdits", [edit(1, "cutting"), edit(2, "none")]);
  await settle();
  assert.deepEqual(
    edits.list.map((e) => [e.id, e.status]),
    [
      [1, "ready"],
      [2, "none"],
    ],
  );
});

test("a rename's answer that comes after the render's ready doesn't show it rendering again", async () => {
  heard.edit(edit(3, "cutting"));
  const renamed = edits.rename(3, "Renamed");
  heard.edit(edit(3, "ready", "Renamed"));
  answer("renameEdit", { edit: edit(3, "cutting", "Renamed"), pieces: [] });
  assert.equal(await renamed, true);
  assert.deepEqual(
    edits.list.filter((e) => e.id === 3).map((e) => [e.status, e.title]),
    [["ready", "Renamed"]],
    "the row shows rendering with no progress",
  );
});

test("a render that fails is said once", async () => {
  heard.edit(edit(30, "cutting", "Best of"));
  said.length = 0;
  const failed = { ...edit(30, "error", "Best of"), error: "The disk is full." };
  heard.edit(failed);
  assert.deepEqual(said, ["Couldn't render “Best of”: The disk is full."]);
  heard.edit({ ...failed, title: "Renamed" });
  assert.equal(said.length, 1);
  heard.editRemoved(30);
});

test("an answer that comes after the edit's deletion doesn't bring its row back", async () => {
  heard.edit(edit(4, "none"));
  const renamed = edits.rename(4, "Renamed");
  heard.editRemoved(4);
  answer("renameEdit", { edit: edit(4, "none", "Renamed"), pieces: [] });
  await renamed;
  assert.ok(!edits.list.some((e) => e.id === 4), "a deleted edit's row is back");
});

test("an answer with no news since is shown, pieces and all", async () => {
  edits.openEdit(5);
  answer("getEdit", { edit: edit(5, "none"), pieces: [{ id: 50 }] });
  await settle();
  const renamed = edits.rename(5, "Renamed");
  answer("renameEdit", { edit: edit(5, "none", "Renamed"), pieces: [{ id: 51 }] });
  await renamed;
  assert.equal(edits.list.find((e) => e.id === 5)?.title, "Renamed");
  assert.deepEqual(
    edits.pieces.map((p) => p.id),
    [51],
  );
});

// Source: cuts.svelte.ts `piece` ("The edit's piece the selection is, its edge just handled"): SQLite gives the
// last piece's id again once it's gone, and `,` and `.` would then trim another.
test("the piece whose edge , and . move is let go of once it's gone, not while it's there", async () => {
  heard.edit(edit(5, "none"));
  edits.openEdit(5);
  answer("getEdit", { edit: edit(5, "none"), pieces: [{ id: 50 }, { id: 51 }] });
  await settle();
  cuts.piece = 51;
  for (const [ids, held] of /** @type {[number[], number | null][]} */ ([
    [[51, 50], 51],
    [[50], null],
    [[50, 51], null],
  ])) {
    edits.reload(5);
    answer("getEdit", { edit: edit(5, "none"), pieces: ids.map((id) => ({ id })) });
    await settle();
    assert.equal(cuts.piece, held, `with pieces ${ids}`);
  }
});

// Source: edits.svelte.ts `#show`: "its pieces ... unless a later change's are shown already".
test("an answer that comes after a later change's leaves that one's pieces", async () => {
  const at = (/** @type {number} */ revision, /** @type {number} */ piece) => ({
    edit: { ...edit(5, "none"), revision },
    pieces: [{ id: piece }],
  });
  const shown = () => edits.pieces.map((p) => p.id);
  edits.openEdit(5);
  answer("getEdit", at(3, 50));
  await settle();
  const cut = edits.removeFrom([], [[1, 2]], []);
  const renamed = edits.rename(5, "Renamed");
  answer("renameEdit", at(5, 52));
  await renamed;
  answer("removeFromEdit", at(4, 51));
  assert.equal(await cut, "taken");
  assert.deepEqual(shown(), [52], "the timeline as it was before the last change");
  // Deleted and brought back, it counts from 1 again.
  edits.openEdit(null);
  edits.openEdit(5);
  answer("getEdit", at(1, 53));
  await settle();
  assert.deepEqual(shown(), [53]);
});

// Source: edits.svelte.ts `removeFrom`: "or edit `id`, open when Ctrl+X copied it".
test("a stretch cut from an edit left meanwhile goes from that edit, the open one's pieces as they were", async () => {
  heard.edit(edit(6, "none"));
  edits.openEdit(7);
  answer("getEdit", { edit: edit(7, "none"), pieces: [{ id: 70 }] });
  await settle();
  const removed = edits.removeFrom([], [[1, 2]], [], true, 6);
  answer("removeFromEdit", { edit: edit(6, "none", "Cut"), pieces: [{ id: 60 }] });
  assert.equal(await removed, "taken");
  assert.equal(removedFrom, 6);
  assert.equal(edits.list.find((e) => e.id === 6)?.title, "Cut");
  assert.deepEqual(
    edits.pieces.map((p) => p.id),
    [70],
  );
});

// Source: edits.svelte.ts `inTurn`: "Acts on the open edit's timeline once the changes sent are answered".
test("Delete pressed while a cut is taken out takes the selection where it is by then", async () => {
  edits.openEdit(8);
  answer("getEdit", { edit: edit(8, "none"), pieces: [] });
  await settle();
  const cut = saving(
    edits.removeFrom([], [[1, 2]], [], true, 8).then(() => {
      // As copyPaste.ts moves it, the stretch before it gone.
      cuts.selection = { start: 6, end: 8 };
    }),
  );
  cuts.selection = { start: 7, end: 9 };
  const deleted = edits.inTurn(() => edits.removeSelection());
  await settle();
  assert.deepEqual(taken, []);
  answer("removeFromEdit", { edit: edit(8, "none"), pieces: [] });
  await cut;
  assert.equal(await deleted, "taken");
  assert.deepEqual(taken, [[8, 6, 8]]);
});

// Source: edits.svelte.ts `inTurn`: "not if another is open by then".
test("Delete that waited does nothing once another edit is open", async () => {
  taken.length = 0;
  edits.openEdit(8);
  void edits.removeFrom([], [[1, 2]], [], true);
  cuts.selection = { start: 7, end: 9 };
  const deleted = edits.inTurn(() => edits.removeSelection());
  edits.openEdit(7);
  cuts.selection = { start: 3, end: 4 };
  answer("removeFromEdit", { edit: edit(8, "none"), pieces: [] });
  await deleted;
  assert.deepEqual([taken, cuts.selection], [[], { start: 3, end: 4 }]);
});

// Source: edits.svelte.ts `inTurn`: "at once if none are waited for".
test("Delete with nothing being saved goes at once", async () => {
  await settle();
  taken.length = 0;
  edits.openEdit(8);
  cuts.selection = { start: 1, end: 2 };
  const deleted = edits.inTurn(() => edits.removeSelection());
  assert.deepEqual(taken, [[8, 1, 2]]);
  await deleted;
});

// Source: cuts.svelte.ts `justCut`: "an undo, and any other change to an edit" end it.
test("another change to an edit, or an undo, ends a cut just made", async () => {
  cuts.justCut = true;
  const renamed = edits.rename(8, "Renamed");
  assert.equal(cuts.justCut, false);
  answer("renameEdit", { edit: edit(8, "none", "Renamed"), pieces: [] });
  await renamed;
  cuts.justCut = true;
  edits.reload(8);
  assert.equal(cuts.justCut, false);
  answer("getEdit", { edit: edit(8, "none"), pieces: [] });
  await settle();
});

test("an edit left and opened again, or opened where it's open already, ends a cut just made in it", async () => {
  for (const leave of [() => edits.openEdit(null), () => {}]) {
    edits.openEdit(8);
    leave();
    cuts.justCut = true;
    edits.openEdit(8);
    assert.equal(cuts.justCut, false);
    answer("getEdit", { edit: edit(8, "none"), pieces: [] });
    await settle();
  }
});

test("a cut's own answer leaves it just made, and isn't something done since the next was pressed", async () => {
  const { acts } = cuts;
  const removed = edits.removeFrom([], [[1, 2]], [], true, 8);
  cuts.justCut = true;
  answer("removeFromEdit", { edit: edit(8, "none"), pieces: [] });
  assert.equal(await removed, "taken");
  assert.deepEqual([cuts.justCut, cuts.acts], [true, acts]);
});

// Source: nav.svelte.ts `forget`: "Drops the steps to `doc` (it's deleted)".
test("a clip deleted leaves no step back or forward to it, open or not", () => {
  const { forgot = [] } = globalThis.fake;
  forgot.length = 0;
  edits.openEdit(40);
  heard.clipRemoved(31);
  assert.deepEqual(forgot, [{ kind: "edit", id: 31 }]);
  assert.equal(edits.openId, 40);
  heard.clipRemoved(40);
  assert.deepEqual(forgot.slice(1), [{ kind: "edit", id: 40 }]);
  assert.equal(edits.openId, null);
  // An edit of the library's list isn't a clip's to take away.
  heard.clipRemoved(8);
  assert.equal(forgot.length, 2);
});

/** VODs the store opened: [id, at]. @type {[number, number][]} */
const vods = [];
edits.openVod = (/** @type {number} */ id, /** @type {number} */ at) => void vods.push([id, at]);
/** Clip 16 of `bar` open in the editor, 20 s into VOD 1. @param {{ kind: "vod" | "edit", id: number }} bar */
async function openClip(bar) {
  vods.length = 0;
  edits.openEdit(16);
  answer("getEdit", { edit: { ...edit(16, "ready"), snippet_of: bar }, pieces: [{ id: 60, vod_id: 1, start: 20 }] });
  await settle();
}

// Source: edits.svelte.ts `#take`: "All of a clip taken out deletes it: still open, its clip bar opens in its place".
test("a clip open in the editor gives way to its clip bar once all of it is taken out, its removal heard first or not", async () => {
  for (const heardFirst of [true, false]) {
    await openClip({ kind: "vod", id: 1 });
    const removed = edits.removePiece(60);
    if (heardFirst) heard.clipRemoved(16);
    answer("removePiece", null);
    assert.equal(await removed, "deleted");
    assert.deepEqual([edits.openId, edits.open, edits.pieces, vods], [null, undefined, [], [[1, 20]]]);
    await openClip({ kind: "edit", id: 7 });
    const again = edits.removePiece(60);
    if (heardFirst) heard.clipRemoved(16);
    answer("removePiece", null);
    assert.equal(await again, "deleted");
    assert.deepEqual([edits.openId, vods], [7, []]);
  }
});

test("a clip deleted by taking all of it out leaves alone what was opened meanwhile", async () => {
  await openClip({ kind: "vod", id: 1 });
  const removed = edits.removePiece(60);
  edits.openEdit(8);
  answer("removePiece", null);
  assert.equal(await removed, "deleted");
  assert.deepEqual([edits.openId, vods], [8, []]);
});

test("a clip deleted otherwise, as with its VOD, only closes", async () => {
  await openClip({ kind: "vod", id: 1 });
  heard.clipRemoved(16);
  assert.deepEqual([edits.openId, vods], [null, []]);
});

test("a piece taken out of an edit leaves it open, as the answer has it", async () => {
  edits.openEdit(7);
  answer("getEdit", { edit: edit(7, "ready"), pieces: [{ id: 70 }] });
  await settle();
  const removed = edits.removePiece(70);
  answer("removePiece", { edit: edit(7, "ready"), pieces: [] });
  assert.equal(await removed, "taken");
  assert.deepEqual([edits.openId, edits.pieces], [7, []]);
});

test("a clip dropped on an edit as it opens stays, when the edit's pieces from before it come after", async () => {
  edits.openEdit(6);
  const loading = edits.loading;
  const dropped = edits.add(6, 9);
  answer("addToEdit", { edit: { ...edit(6, "none"), revision: 2 }, pieces: [{ id: 60 }, { id: 61 }] });
  await dropped;
  answer("getEdit", { edit: { ...edit(6, "none"), revision: 1 }, pieces: [{ id: 60 }] });
  await loading;
  assert.deepEqual(
    edits.pieces.map((p) => p.id),
    [60, 61],
  );
});

test("pieces asked for after a change was are shown over the change's answer", async () => {
  edits.openEdit(7);
  answer("getEdit", { edit: edit(7, "none"), pieces: [{ id: 70 }] });
  await edits.loading;
  const dropped = edits.add(7, 9);
  // Undone meanwhile: the edit is read again.
  edits.reload(7);
  answer("addToEdit", { edit: { ...edit(7, "none"), revision: 2 }, pieces: [{ id: 70 }, { id: 71 }] });
  await dropped;
  answer("getEdit", { edit: { ...edit(7, "none"), revision: 3 }, pieces: [{ id: 70 }] });
  await edits.loading;
  assert.deepEqual(
    edits.pieces.map((p) => p.id),
    [70],
  );
});

test("a clip deleted while something else is open leaves no step to it", () => {
  edits.start();
  edits.openEdit(7);
  fake.forgot = [];
  heard.clipRemoved(41);
  assert.deepEqual(fake.forgot, [{ kind: "edit", id: 41 }]);
  assert.equal(edits.openId, 7);
});
