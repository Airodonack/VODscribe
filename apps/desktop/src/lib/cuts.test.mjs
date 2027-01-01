// The open VOD's or edit's marks (cuts.svelte.ts), with the app faked: the
// module is compiled as the app's build does (types stripped, then Svelte's
// runes), and each call to the app answers when the test says.
// node --test apps/desktop/src/lib/cuts.test.mjs
import assert from "node:assert/strict";
import { register } from "node:module";
import { test } from "node:test";

// cuts.svelte.ts's imports from the app are the fakes below; media.ts and
// the key helpers are the .ts files they are.
const fakes = {
  "./api": `export const api = globalThis.fake.api;
    export const docKey = (doc) => doc.kind + ":" + doc.id;`,
  "./keys.svelte": `export const is = () => false;`,
  "./selection.svelte": `export const clearsStretch = (letGo) => void (globalThis.fake.setStarts = letGo);
    export const clearsMark = () => {};
    export const snippets = { clear() {} };
    export const stretchMade = () => {};`,
  // Read again once changed, as the app's own (what's shown is derived from it): the page's map, not node's plain one.
  "./layers.svelte": `import { SvelteMap } from ${JSON.stringify(new URL("index-client.js", import.meta.resolve("svelte/reactivity")))};
    const marks = new SvelteMap([["user", true], ["imported", true]]);
    export const layers = {
      get marks() { return Object.fromEntries(marks); },
      showMarks(change) { for (const [source, on] of Object.entries(change)) marks.set(source, on); },
    };`,
  "./toasts.svelte": `export const toast = { error: () => 0, drop() {} };`,
};
const hooks = `
import { stripTypeScriptTypes } from "node:module";
import { readFile } from "node:fs/promises";
import { compileModule } from ${JSON.stringify(import.meta.resolve("svelte/compiler"))};
const fakes = ${JSON.stringify(fakes)};
export async function resolve(specifier, context, next) {
  if (context.parentURL?.endsWith("/cuts.svelte.ts") && fakes[specifier])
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

// The app: marks added get ids from 1 and are kept; nothing else is asked.
/** @type {[string, number][]} */
const sent = [];
/** The titles and notes saved, and the marks just added taken away again. @type {[number, string | null][]} */
const written = [];
/** @type {(() => void)[] | null} */
let held = null;
/** Whether the app refuses the cuts asked for, and how many marks it has made. */
let failing = false;
let made = 0;
/** What's removed from the edit, as the app keeps it.
 *  @type {{ id: number, kind: string, start: number, text: string }[]} */
let removed = [];
/** The edit's marks, as the app keeps them.
 *  @type {{ id: number, kind: string, start: number, text: string }[]} */
let marks = [];
/** @type {(id: number, start: number, kind: string) => Promise<unknown>} */
const addMark = (id, start, kind) =>
  failing
    ? (sent.push(["add", start]), Promise.reject(new Error("the app refused")))
    : answer({ id: ++made, start, kind, text: null }, ["add", start]);
const fake = {
  /** A set starts being picked (selection.svelte.ts). */
  setStarts: () => {},
  api: {
    listMarks: async () => [],
    editMarks: async () => marks,
    removedMarks: async () => removed,
    putBackMarks: async () => void (removed = []),
    addEditMark: addMark,
    addMark,
    /** @param {number} _id @param {number} start */
    moveMark: async (_id, start) => void sent.push(["move", start]),
    /** @param {number} id */
    deleteMark: async (id) => void removed.push({ id, kind: "chapter", start: 1, text: "Intro" }),
    /** @param {number} id @param {string | null} text */
    setMarkText: async (id, text) => void written.push([id, text]),
    /** @param {number} id */
    cancelMark: async (id) => void written.push([id, "cancelled"]),
  },
};
Object.assign(globalThis, { fake });
/**
 * Answers `value`, at once or once the test lets it (`hold`).
 * @param {unknown} value
 * @param {[string, number]} call
 */
function answer(value, call) {
  sent.push(call);
  const waiting = held;
  if (!waiting) return Promise.resolve(value);
  return new Promise((resolve) => waiting.push(() => resolve(value)));
}
const hold = () => (held = []);
const release = () => {
  const waiting = held;
  held = null;
  for (const go of waiting ?? []) go();
};
const settle = () => new Promise((resolve) => setTimeout(resolve, 0));

const { cuts, edgeDragged, edgeNudged, edgeRange, pillDragged } = await import("./cuts.svelte.ts");
let opened = 0;
/** @param {"vod" | "edit"} kind */
async function fresh(kind = "edit") {
  cuts.openDoc({ kind, id: ++opened });
  await settle();
  sent.length = 0;
  failing = false;
  cuts.fps = 30;
}

test("an edge of the selection on a join of the edit's pieces gets no cut", async () => {
  await fresh();
  // A piece 10.013 s long, then another: a selection to its end, on the 30 fps grid elsewhere.
  cuts.selection = { start: 5, end: 10.013 };
  await cuts.cutSelection(20, [10.013]);
  assert.deepEqual(sent, [["add", 5]], "a cut sent a sliver inside the earlier piece");
});

test("an edge nudged onto the other stops a frame short of it", async () => {
  await fresh();
  cuts.selection = { start: 1, end: 1 + 1 / 30 };
  cuts.selectedEdge = "end";
  cuts.nudgeSelected(-1, 30, 60);
  const s = cuts.selection;
  assert.ok(s.end > s.start, `a zero span: ${JSON.stringify(s)}`);
  cuts.selectedEdge = "start";
  cuts.nudgeSelected(1, 30, 60);
  assert.ok(cuts.selection.end > cuts.selection.start, `a zero span: ${JSON.stringify(cuts.selection)}`);
});

test("another VOD or edit opened goes back to the usual frame rate until its player says", async () => {
  await fresh();
  cuts.fps = 60;
  cuts.openDoc({ kind: "vod", id: ++opened });
  assert.equal(cuts.fps, 30);
});

test("B pressed again before the first cut is made makes one cut, not two on one frame", async () => {
  await fresh("vod");
  hold();
  const first = cuts.toggle(4, 30);
  const second = cuts.toggle(4, 30);
  release();
  await Promise.all([first, second]);
  await settle();
  assert.equal(sent.length, 1, `cuts asked for: ${JSON.stringify(sent)}`);
  assert.equal(cuts.list.length, 1);
});

// cuts.svelte.ts `#adding`.
test("M or N pressed again before the mark is made makes one of each, its title open", async () => {
  await fresh("vod");
  hold();
  const pressed = [cuts.add("highlight", 3, 30), cuts.add("highlight", 3, 30), cuts.add("chapter", 3, 30)];
  release();
  await Promise.all(pressed);
  assert.deepEqual(cuts.all.map((m) => m.kind).sort(), ["chapter", "highlight"]);
  // The frame is free again: with its highlight gone, M makes another.
  const highlight = cuts.highlights[0];
  cuts.remove(highlight.id);
  await cuts.add("highlight", 3, 30);
  assert.equal(cuts.highlights.length, 1);
  assert.equal(cuts.editing, cuts.highlights[0].id);
  cuts.dropText();
});

test("a piece's edge dragged is the selection, that edge selected, and nothing else", async () => {
  await fresh("edit");
  cuts.selected = 9;
  // Piece 4 plays 2-5 s of the edit; its end dragged.
  cuts.edgeHandled?.(4, { start: 2, end: 5 }, "end");
  assert.deepEqual(
    [cuts.selection, cuts.selectedEdge, cuts.piece, cuts.selected],
    [{ start: 2, end: 5 }, "end", 4, null],
  );
  // Another selection made (I, O, lines picked): the piece is let go.
  cuts.selection = { start: 1, end: 2 };
  assert.equal(cuts.piece, null);
});

// bulk.ts `selectedNow` tells by this whether what a waiting key was pressed on is still selected.
test("a piece's edge handled again, its trim saved, is the same selection moved; another piece's isn't", async () => {
  await fresh("edit");
  cuts.edgeHandled(4, { start: 2, end: 5 }, "end");
  const { selection } = cuts;
  cuts.edgeHandled(4, { start: 2, end: 4 }, "start");
  assert.equal(cuts.selection, selection, "another selection");
  assert.deepEqual([cuts.selection, cuts.selectedEdge, cuts.piece], [{ start: 2, end: 4 }, "start", 4]);
  cuts.edgeHandled(7, { start: 2, end: 4 }, "start");
  assert.notEqual(cuts.selection, selection);
  // Another selection made since: the piece's is a new one.
  cuts.selection = { start: 1, end: 2 };
  const since = cuts.selection;
  cuts.edgeHandled(7, { start: 2, end: 3 }, "end");
  assert.notEqual(cuts.selection, since);
});

test(", and . move a piece's edge a frame, on the grid, inside its VOD and half a second long", () => {
  const range = { start: 10, end: 20, max: 20.5 };
  assert.deepEqual(edgeNudged(range, "end", -1, 25), { start: 10, end: 19.96 });
  assert.deepEqual(edgeNudged(range, "start", 1, 25), { start: 10.04, end: 20 });
  // Not past the VOD's end, nor before its start, nor shorter than half a second.
  assert.deepEqual(edgeNudged(range, "end", 50, 25), { start: 10, end: 20.5 });
  assert.deepEqual(edgeNudged(range, "start", -1000, 25), { start: 0, end: 20 });
  assert.deepEqual(edgeNudged(range, "start", 1000, 25), { start: 19.5, end: 20 });
});

/**
 * cuts.svelte.ts `cutSelection`: "Cuts both ends of the selection, which then
 * goes (the stretch between the cuts shows it); returns that stretch, from
 * cut to cut. With `length`, an end at the start or the end of what plays (an
 * edit's) is no place for a cut and gets none."
 */
test("Split on a selection cuts both its ends, but not an end at the start or end of an edit", async () => {
  await fresh("vod");
  cuts.selection = { start: 2, end: 5 };
  assert.deepEqual(await cuts.cutSelection(), { start: 2, end: 5 });
  assert.deepEqual(sent, [
    ["add", 2],
    ["add", 5],
  ]);
  assert.equal(cuts.selection, null, "the selection goes");

  await fresh("edit");
  cuts.selection = { start: 0, end: 5 };
  assert.deepEqual(await cuts.cutSelection(20), { start: 0, end: 5 });
  cuts.selection = { start: 8, end: 20 };
  assert.deepEqual(await cuts.cutSelection(20), { start: 8, end: 20 });
  assert.deepEqual(sent, [
    ["add", 5],
    ["add", 8],
  ]);
});

/** cuts.svelte.ts's doc: "Split (B) puts one where the playhead is (or takes away the one there)." */
test("Split where a cut is takes it away, and where none is puts one", async () => {
  await fresh("vod");
  await cuts.toggle(4, 30);
  assert.equal(cuts.list.length, 1);
  await cuts.toggle(4, 30);
  await settle();
  assert.equal(cuts.list.length, 0);
  assert.deepEqual(sent, [["add", 4]], "taking it away asks for no cut");
});

/** cuts.svelte.ts `setEdge`: "Moves the selection's `edge` to `time`, ...; dragged past the other edge, it becomes that one." */
test("an edge of the selection dragged past the other becomes that other edge", async () => {
  await fresh();
  cuts.selection = { start: 2, end: 5 };
  cuts.setEdge("start", 8);
  assert.deepEqual([cuts.selection, cuts.selectedEdge], [{ start: 5, end: 8 }, "end"]);
  cuts.setEdge("end", 1);
  assert.deepEqual([cuts.selection, cuts.selectedEdge], [{ start: 1, end: 5 }, "start"]);
  cuts.setEdge("end", 7);
  assert.deepEqual([cuts.selection, cuts.selectedEdge], [{ start: 1, end: 7 }, "end"]);
});

/** cuts.svelte.ts `setEdge`: "a frame short of the other edge if that's on its frame". */
test("an edge of the selection dragged onto the other's frame leaves a frame selected", async () => {
  await fresh();
  cuts.fps = 30;
  cuts.selection = { start: 2, end: 5 };
  cuts.setEdge("end", 2);
  assert.deepEqual([cuts.selection, cuts.selectedEdge], [{ start: 2, end: 2 + 1 / 30 }, "end"]);
  cuts.selection = { start: 2, end: 5 };
  cuts.setEdge("start", 5);
  assert.deepEqual([cuts.selection, cuts.selectedEdge], [{ start: 5 - 1 / 30, end: 5 }, "start"]);
});

/** cuts.svelte.ts `toggle`'s doc: "Puts a mark on the frame showing at `time` (selected, if `select`)". */
test("a cut put by Split is selected, but the cuts a selection's Split makes are not", async () => {
  await fresh("vod");
  await cuts.toggle(4, 30);
  assert.equal(cuts.selected, cuts.list[0].id);
  cuts.selected = null;
  cuts.selection = { start: 8, end: 9 };
  await cuts.cutSelection();
  assert.equal(cuts.selected, null);
});

/** 0.7.1 Fixes: "B twice quickly makes one cut. It made two on the same frame." (two frames are two cuts) */
test("Split pressed on two frames before either cut is made makes a cut on each", async () => {
  await fresh("vod");
  hold();
  const both = [cuts.toggle(4, 30), cuts.toggle(5, 30)];
  release();
  await Promise.all(both);
  assert.deepEqual(sent, [
    ["add", 4],
    ["add", 5],
  ]);
  assert.equal(cuts.list.length, 2);
});

/** cuts.svelte.ts's doc: "Split (B) puts one where the playhead is (or takes away the one there)." */
test("Split on a frame again after its cut was made and taken away makes a cut again", async () => {
  await fresh("vod");
  await cuts.toggle(4, 30);
  await cuts.toggle(4, 30);
  await settle();
  await cuts.toggle(4, 30);
  assert.equal(cuts.list.length, 1);
  assert.deepEqual(sent, [
    ["add", 4],
    ["add", 4],
  ]);
});

/** cuts.svelte.ts `Cuts.error`: "What last went wrong, if anything: shown as a toast". */
test("a cut the app refuses isn't listed, says what went wrong, and Split can ask again", async () => {
  await fresh("vod");
  failing = true;
  await cuts.toggle(4, 30);
  assert.equal(cuts.list.length, 0);
  assert.match(cuts.error ?? "", /the app refused/);
  failing = false;
  await cuts.toggle(4, 30);
  assert.equal(cuts.list.length, 1);
  assert.equal(cuts.error, null, "put right, the error goes");
});

/**
 * cuts.svelte.ts `#placed`: a site's own player plays on past the length its
 * site gives, in whole seconds; a mark made there goes at the end.
 */
test("a mark made past the length its site gives goes at its end", async () => {
  // A site's player plays on: 62 s it said, and 62.6 s it is.
  await fresh("vod");
  cuts.length = 62;
  await cuts.toggle(62.4, 30);
  await cuts.add("highlight", 62.5, 30);
  assert.deepEqual(sent, [
    ["add", 62],
    ["add", 62],
  ]);
  // The one there is the one meant: M opens its title, Split takes the cut away.
  await cuts.add("highlight", 62.6, 30);
  await cuts.toggle(62.6, 30);
  assert.deepEqual([sent.length, cuts.list.length], [2, 0]);
  // One whose length isn't known has marks anywhere.
  await fresh("vod");
  await cuts.toggle(62.4, 30);
  assert.deepEqual(sent, [["add", 62.4]]);
});

/** cuts.svelte.ts `toggle`: "Another VOD or edit open by now: the mark is that one's, not to select here." */
test("a cut made after another VOD was opened isn't listed or selected there", async () => {
  await fresh("vod");
  hold();
  const first = cuts.toggle(4, 30);
  cuts.openDoc({ kind: "vod", id: ++opened });
  release();
  await first;
  await settle();
  assert.equal(cuts.list.length, 0);
  assert.equal(cuts.selected, null);
});

/** cuts.svelte.ts `cutSelection`: "With `length`, an end at the start or the end of what plays (an edit's) is no place for a cut". */
test("Split on a selection from the very start of a VOD, which plays no edit's length, cuts there too", async () => {
  await fresh("vod");
  cuts.selection = { start: 0, end: 5 };
  await cuts.cutSelection();
  assert.deepEqual(sent, [
    ["add", 0],
    ["add", 5],
  ]);
});

/** cuts.svelte.ts `cutSelection`: "Another VOD or edit opened meanwhile: its own marks aren't cut, nor is a clip made." */
test("Split on a selection while another VOD is opened makes no more cuts and no stretch", async () => {
  await fresh("vod");
  cuts.selection = { start: 2, end: 5 };
  hold();
  const split = cuts.cutSelection();
  cuts.openDoc({ kind: "vod", id: ++opened });
  release();
  assert.equal(await split, null);
  await settle();
  assert.deepEqual(sent, [["add", 2]], "the second end isn't cut");
});

// What ends a cut just made (Ctrl+X in an edit), after which Delete takes nothing: each thing done here.
/** @type {[string, () => unknown][]} */
const DONE_SINCE = [
  ["a stretch selected", () => (cuts.selection = { start: 1, end: 2 })],
  ["I pressed", () => cuts.inOut("i", 1, [], 60)],
  ["a mark selected", () => (cuts.selected = 3)],
  ["a set picked", () => fake.setStarts()],
  ["a cut put on the timeline", () => cuts.toggle(4, 30, false)],
  ["a mark moved", () => cuts.move(3, 5)],
  ["another edit opened", () => cuts.openDoc({ kind: "edit", id: ++opened })],
];
for (const [what, act] of DONE_SINCE)
  test(`${what} ends a cut just made`, async () => {
    await fresh();
    cuts.justCut = true;
    const { acts } = cuts;
    act();
    assert.equal(cuts.justCut, false);
    assert.ok(cuts.acts > acts, "not counted, for a cut still being copied");
    await settle();
  });

test("nothing selected, the marks read again and playing on leave a cut just made", async () => {
  await fresh();
  cuts.justCut = true;
  const { acts } = cuts;
  cuts.clearSelection();
  cuts.selected = null;
  cuts.reload({ kind: "edit", id: opened });
  cuts.now = 7;
  cuts.playing = true;
  await settle();
  assert.deepEqual([cuts.justCut, cuts.acts], [true, acts]);
  cuts.justCut = false;
  cuts.playing = false;
});

/** cuts.svelte.ts's doc: "A selected mark moves by frames with , and ." */
test("a selected mark moves a frame on, is saved there and the new time comes back", async () => {
  await fresh("vod");
  await cuts.toggle(4, 30);
  sent.length = 0;
  const to = cuts.nudgeSelected(1, 30, 60);
  assert.equal(to, 121 / 30);
  assert.equal(cuts.list[0].start, 121 / 30);
  assert.deepEqual(sent, [["move", 121 / 30]]);
  cuts.selected = null;
  assert.equal(cuts.nudgeSelected(1, 30, 60), null, "nothing selected, nothing moves");
});

/**
 * Opens a `kind` whose marks are one highlight, id 7, where `at` says, for test `t`.
 * @param {import("node:test").TestContext} t
 * @param {"vod" | "edit"} kind
 * @param {{ start: number; end: number }} at
 */
async function withAHighlight(t, kind, at) {
  const read = async () => /** @type {never[]} */ ([{ id: 7, kind: "highlight", source: "user", text: null, ...at }]);
  const { listMarks, editMarks } = fake.api;
  Object.assign(fake.api, { listMarks: read, editMarks: read });
  t.after(() => Object.assign(fake.api, { listMarks, editMarks }));
  await fresh(kind);
}
const spans = () => cuts.all.map((m) => [m.start, m.end]);

/** cuts.svelte.ts `moved`: "a highlight stops where its end meets the VOD's". */
test("a highlight moved against its VOD's end stops there whole, by its keys and at once", async (t) => {
  await withAHighlight(t, "vod", { start: 50, end: 59.75 });
  cuts.length = 60;
  cuts.selected = 7;
  for (let i = 0; i < 3; i++) {
    assert.equal(cuts.nudgeSelected(10, 30, 60), 50.25, "where it is now, for the picture");
    assert.deepEqual(spans(), [[50.25, 60]]);
  }
  assert.equal(cuts.move(7, 40), 40);
  assert.deepEqual(spans(), [[40, 49.75]], "as long as it was");
  assert.equal(cuts.move(7, 58), 50.25);
  assert.deepEqual(
    sent.map(([, to]) => to),
    [50.25, 40, 50.25],
    "what's saved is what's shown, and a key that moves it no further is no change to undo",
  );
});

/** cuts.svelte.ts `moved`: "In an edit, whose VODs may go on past what it plays, the app says where". */
test("a highlight moved in an edit shows where the app put it once that's saved", async (t) => {
  await withAHighlight(t, "edit", { start: 10, end: 20 });
  cuts.length = 20;
  cuts.move(7, 12);
  assert.deepEqual(spans(), [[12, 22]], "not stopped by the edit's end");
  await cuts.reload({ kind: "edit", id: opened });
  assert.deepEqual(spans(), [[10, 20]], "its VOD ends there: it stayed");
});

/** cuts.svelte.ts `nudgeSelected`: "Moves the selected mark, or the selection's selected edge, `frames` frames". */
test("a selection's selected edge moves a frame away from the other edge", async () => {
  await fresh();
  cuts.selection = { start: 1, end: 5 };
  cuts.selectedEdge = "start";
  assert.equal(cuts.nudgeSelected(1, 30, 60), 31 / 30);
  assert.deepEqual(cuts.selection, { start: 31 / 30, end: 5 });
  cuts.selectedEdge = "end";
  assert.equal(cuts.nudgeSelected(-1, 30, 60), 149 / 30);
  assert.deepEqual(cuts.selection, { start: 31 / 30, end: 149 / 30 });
});

/** cuts.svelte.ts `trimmed`: "half a second long at least, or as long as it is if that's shorter". */
test("the edge of a piece shorter than half a second moves by its frames, and only longer", () => {
  const short = { start: 10, end: 10.2, max: 60 };
  assert.deepEqual(edgeNudged(short, "end", 1, 25), { start: 10, end: 10.24 });
  assert.deepEqual(edgeNudged(short, "start", -1, 25), { start: 9.96, end: 10.2 });
  assert.deepEqual(edgeNudged(short, "end", -1, 25), { start: 10, end: 10.2 });
  assert.deepEqual(edgeNudged(short, "start", 1, 25), { start: 10, end: 10.2 });
});

/** cuts.svelte.ts `trimmed`: "inside the VOD and half a second long at least". */
test(", on a piece's end never leaves it shorter than half a second", () => {
  assert.deepEqual(edgeNudged({ start: 10, end: 20, max: 20.5 }, "end", -1000, 25), { start: 10, end: 10.5 });
});

/** cuts.svelte.ts `edgeRange`: "a piece's `range`, or for a group the piece with that end (`ends`). Undefined: that edge doesn't move." */
test("a group's edges are its outer pieces', and one that's fixed isn't an edge", () => {
  const range = { start: 1, end: 2, max: 9 };
  assert.equal(edgeRange({ range }, "start"), range);
  const last = { piece: 7, start: 3, end: 4, max: 9 };
  assert.equal(edgeRange({ ends: { start: null, end: last } }, "end"), last);
  assert.equal(edgeRange({ ends: { start: null, end: last } }, "start"), undefined);
});

/** cuts.svelte.ts `pillDragged`: "the pill is the clip to scale, so its own width is the clip's own length", "to the frame". */
test("a pill's edge dragged moves its clip's end by the pill's own scale", () => {
  const range = { start: 10, end: 20, max: 60 };
  // A clip of 30 s (this piece and others) on a pill 150 px wide: 0.2 s a pixel.
  const pill = { width: 150, length: 30 };
  assert.deepEqual(pillDragged(range, "end", 25, pill, 25), { start: 10, end: 25 });
  assert.deepEqual(pillDragged(range, "start", -10, pill, 25), { start: 8, end: 20 });
  assert.deepEqual(pillDragged(range, "start", 1000, pill, 25), { start: 19.5, end: 20 }, "never past its own piece");
  assert.deepEqual(pillDragged(range, "end", 1000, pill, 25), { start: 10, end: 60 }, "nor past the VOD's end");
});

/** cuts.svelte.ts `edgeNudged`: "Moved no frames, it's exactly where it was". */
test("an edge dragged back to where it began is where it was, on a frame or not", () => {
  const off = { start: 10.007, end: 20.013, max: 60 };
  for (const edge of /** @type {const} */ (["start", "end"])) {
    assert.deepEqual(pillDragged(off, edge, 0, { width: 100, length: 10 }, 30), { start: 10.007, end: 20.013 });
    assert.deepEqual(edgeDragged(off, edge, 0.01, 30), { start: 10.007, end: 20.013 }, "less than half a frame");
  }
  // On the frames of a rate that isn't whole, where a round trip isn't exact.
  for (const fps of [30000 / 1001, 24000 / 1001])
    for (let frame = 100; frame < 5000; frame++) {
      const range = { start: 1, end: frame / fps, max: null };
      assert.equal(edgeDragged(range, "end", 0, fps).end, range.end, `frame ${frame}`);
    }
});

/** cuts.svelte.ts `edgeNudged`: "half a second long at least, or as long as it is if that's shorter". */
test("a piece shorter than half a second gets longer by its edges, never shorter", () => {
  const short = { start: 0.1, end: 0.4, max: 60 };
  assert.deepEqual(edgeNudged(short, "end", -3, 30), { start: 0.1, end: 0.4 });
  assert.deepEqual(edgeNudged(short, "start", 3, 30), { start: 0.1, end: 0.4 });
  assert.deepEqual(edgeNudged(short, "end", 3, 30), { start: 0.1, end: 0.5 });
  assert.deepEqual(edgeNudged(short, "start", -3, 30), { start: 0, end: 0.4 });
});

/** cuts.svelte.ts `edgeDragged`: "dragged `by` seconds, to a frame". */
test("an edge dragged on the timeline settles on a frame within its VOD", () => {
  const range = { start: 10, end: 20, max: 20.5 };
  assert.deepEqual(edgeDragged(range, "end", -1.01, 25), { start: 10, end: 19 });
  assert.deepEqual(edgeDragged(range, "start", 0.05, 25), { start: 10.04, end: 20 });
  assert.deepEqual(edgeDragged(range, "end", 9, 25), { start: 10, end: 20.5 });
});

/** cuts.svelte.ts `cutSelection`'s answer is the stretch "or null": with nothing selected there is none and no cut is asked for. */
test("Split with nothing selected cuts nothing", async () => {
  await fresh("vod");
  assert.equal(await cuts.cutSelection(), null);
  assert.deepEqual(sent, []);
});

/** cuts.svelte.ts `setEdge`: "Moves the selection's `edge`": with no selection there is none to move. */
test("an edge set with no selection makes no selection", async () => {
  await fresh();
  cuts.setEdge("start", 3);
  assert.equal(cuts.selection, null);
  assert.equal(cuts.selectedEdge, null);
});

/** cuts.svelte.ts's doc: "A selected mark moves by frames with , and ." (a selection with no edge selected stays as it is) */
test(", and . move the selected mark, not a selection whose edge isn't selected", async () => {
  await fresh("vod");
  await cuts.toggle(4, 30);
  cuts.selection = { start: 10, end: 12 };
  cuts.selected = cuts.list[0].id;
  assert.equal(cuts.nudgeSelected(1, 30, 60), 121 / 30);
  assert.deepEqual(cuts.selection, { start: 10, end: 12 });
});

/**
 * A cut at 4 s of the edit open, selected, and its app: a move is saved when
 * the test says (`save`, the earliest sent), and what `editMarks` reads is
 * what's saved by then, answered when the test says (`answerReads`).
 */
async function movingACut() {
  await fresh();
  await cuts.toggle(4, 30);
  const { id } = cuts.list[0];
  let saved = 4;
  /** @type {(() => void)[]} */
  const moves = [];
  /** @type {(() => void)[]} */
  const reads = [];
  const { moveMark, editMarks } = fake.api;
  fake.api.moveMark = (_id, start) => new Promise((resolve) => moves.push(() => ((saved = start), resolve(undefined))));
  fake.api.editMarks = () => {
    const list = [{ id, start: saved, kind: "cut", text: null }];
    return new Promise((resolve) => reads.push(() => resolve(/** @type {never[]} */ (list))));
  };
  return {
    save: () => (moves.shift()?.(), settle()),
    answerReads: () => (reads.splice(0).forEach((go) => go()), settle()),
    /** News of the edit came, as after each change to it: its marks are read again (EditView.svelte). */
    news: () => (cuts.reload({ kind: "edit", id: opened }), settle()),
    done: () => Object.assign(fake.api, { moveMark, editMarks }),
  };
}

/** cuts.svelte.ts's doc: "changes show at once and are saved after", so with , or . held the marks read again after
 *  one move are from before the next. */
test("a mark moved on while its last move is saved isn't put back where that left it", async () => {
  const app = await movingACut();
  cuts.nudgeSelected(1, 30, 60);
  cuts.nudgeSelected(1, 30, 60);
  await app.save();
  await app.news();
  await app.answerReads();
  assert.equal(cuts.list[0].start, 122 / 30, "back where the first move left it");
  assert.equal(cuts.nudgeSelected(1, 30, 60), 123 / 30, "moved on from where it was");
  await app.save();
  await app.save();
  await app.answerReads();
  assert.equal(cuts.list[0].start, 123 / 30);
  app.done();
});

/** cuts.svelte.ts's doc: "changes show at once and are saved after", so marks asked for before a move are from before
 *  it. Once it's saved they're read again, for what else had changed. */
test("a mark moved while the marks are read stays there, and they're read again once it's saved", async () => {
  const app = await movingACut();
  await app.news();
  cuts.nudgeSelected(1, 30, 60);
  await app.answerReads();
  assert.equal(cuts.list[0].start, 121 / 30, "back where it was read");
  await app.save();
  cuts.all = [];
  await app.answerReads();
  assert.deepEqual(
    cuts.list.map((m) => m.start),
    [121 / 30],
    "not read again",
  );
  app.done();
});

/** cuts.svelte.ts `add`: "Puts a chapter or highlight on the frame showing at `time`, selected, and opens its title to
 *  write": marks read before it was made, answered after, don't take it away and its title with it. */
test("a chapter just added stays, its title open, when marks read before it come after", async () => {
  await fresh();
  const { editMarks } = fake.api;
  /** @type {(list: never[]) => void} */
  let answerRead = () => {};
  fake.api.editMarks = () => new Promise((resolve) => (answerRead = resolve));
  cuts.reload({ kind: "edit", id: opened });
  await settle();
  await cuts.add("chapter", 4, 30);
  const [{ id }] = cuts.all;
  answerRead([]);
  await settle();
  assert.deepEqual([cuts.all.map((m) => m.id), cuts.editing], [[id], id]);
  fake.api.editMarks = editMarks;
});

/** A VOD open with chapters at 1 and 2 s, the first one's title being written. Their ids. */
async function writing() {
  await fresh("vod");
  await cuts.add("chapter", 1, 30);
  await cuts.add("chapter", 2, 30);
  written.length = 0;
  const [first, second] = cuts.chapters.map((c) => c.id);
  cuts.editing = first;
  cuts.draft = " New title ";
  return { first, second };
}

/** cuts.svelte.ts `editing`: "Whatever ends that keeps it". */
test("a title being written is kept when another VOD or edit is opened", async () => {
  const { first } = await writing();
  cuts.openDoc({ kind: "edit", id: ++opened });
  assert.deepEqual(written, [[first, "New title"]]);
  assert.deepEqual([cuts.editing, cuts.draft], [null, ""]);
  await settle();
  assert.deepEqual(cuts.all, [], "the other's marks are its own");
});

test("a title being written is kept, on its own mark, when another mark's is opened", async () => {
  const { first, second } = await writing();
  await cuts.add("chapter", 2, 30);
  assert.deepEqual(written, [[first, "New title"]]);
  assert.deepEqual([cuts.editing, cuts.draft], [second, ""]);
  cuts.editing = null;
  assert.deepEqual(written, [[first, "New title"]], "the second's wasn't changed");
});

test("a title being written is kept when its mark is hidden", async () => {
  const { first } = await writing();
  cuts.setSources({ user: false });
  cuts.setSources({ user: true });
  assert.deepEqual(written, [[first, "New title"]]);
  assert.equal(cuts.editing, null);
});

/** cuts.svelte.ts `dropText`: "without keeping it; a mark just added goes too (Escape)". */
test("Escape keeps the title as it was, and takes away a mark just added", async () => {
  const { first } = await writing();
  cuts.dropText();
  assert.deepEqual([written, cuts.editing], [[], null]);
  await cuts.add("highlight", 5, 30);
  const added = cuts.selected;
  cuts.draft = "Pressed by mistake";
  cuts.dropText();
  assert.deepEqual(written, [[added, "cancelled"]]);
  assert.ok(cuts.all.some((m) => m.id === first) && !cuts.all.some((m) => m.id === added));
  // One there already isn't one just added.
  written.length = 0;
  await cuts.add("chapter", 1, 30);
  cuts.dropText();
  assert.deepEqual(written, []);
  assert.ok(cuts.all.some((m) => m.id === first));
});

test("a mark deleted while its title is written saves none", async () => {
  const { first } = await writing();
  cuts.remove(first);
  assert.deepEqual([written, cuts.editing], [[], null]);
});

/** cuts.svelte.ts `gone`: "added back under the same id, they're read again". */
test("the marks of a VOD removed and added back are read again, and a title being written is dropped", async (t) => {
  await writing();
  const { id } = /** @type {{ id: number }} */ (cuts.doc);
  let answer = (/** @type {never[]} */ _) => {};
  const reading = t.mock.method(fake.api, "listMarks", () => new Promise((resolve) => (answer = resolve)));
  const stale = cuts.reload({ kind: "vod", id });
  await settle();
  cuts.gone({ kind: "edit", id });
  cuts.gone({ kind: "vod", id: id + 1 });
  assert.equal(cuts.all.length, 2, "another's news");
  cuts.gone({ kind: "vod", id });
  assert.deepEqual([cuts.all, cuts.editing, cuts.selected, cuts.vodId], [[], null, null, null]);
  // What was being read before it went isn't shown.
  answer(/** @type {any} */ ([{ id: 99, start: 1, kind: "chapter", text: null }]));
  await stale;
  assert.deepEqual([cuts.all, written], [[], []]);
  cuts.open(id);
  await settle();
  assert.equal(reading.mock.callCount(), 2);
  answer([]);
  await settle();
  assert.deepEqual([cuts.all, cuts.read], [[], true]);
});

/**
 * Edit `edit`, playing its first 10 s twice, as the app keeps it: a mark put
 * in it goes on the moment, so shows where that first plays, and one of its
 * kind there already, less than `within` away, is answered instead, unless
 * that's where it was asked for (app clips.rs `add_edit_mark`). The app's
 * marks are changed as the call is made, whenever it's answered.
 * @param {(marks: { id: number, start: number, kind: string, text: null }[]) => Promise<void>} body
 */
async function playedTwice(body) {
  const api = /** @type {any} */ (globalThis).fake.api;
  const before = { ...api };
  await fresh("edit");
  const edit = opened;
  /** @type {{ id: number, start: number, kind: string, text: null }[]} */
  const marks = [];
  api.addEditMark = (
    /** @type {number} */ _id,
    /** @type {number} */ time,
    /** @type {string} */ kind,
    /** @type {number} */ within,
  ) => {
    const start = time % 10;
    const there =
      Math.abs(start - time) >= within && marks.find((m) => m.kind === kind && Math.abs(m.start - start) < within);
    const mark = there || { id: ++made, start, kind, text: null };
    if (!there) marks.push(mark);
    return answer({ ...mark, there: !!there }, ["add", time]);
  };
  api.editMarks = async (/** @type {number} */ id) => (id === edit ? marks.map((m) => ({ ...m })) : []);
  try {
    await body(marks);
  } finally {
    Object.assign(api, before);
  }
}

/** cuts.svelte.ts `#addTo`: "that one comes back then (`there`), nothing added". */
test("Split pressed where a moment plays again selects the cut at its first play, adding none", () =>
  playedTwice(async (marks) => {
    await cuts.toggle(12, 30);
    assert.deepEqual(
      cuts.list.map((m) => m.start),
      [2],
      "shown where the moment first plays",
    );
    cuts.selected = null;
    sent.length = 0;
    await cuts.toggle(12, 30);
    assert.deepEqual(sent, [["add", 12]], "nothing to take back");
    assert.equal(cuts.list.length, 1);
    assert.equal(cuts.selected, marks[0].id);
    assert.equal(marks.length, 1);
  }));

test("a cut answered after another VOD was opened leaves none on top of the one there", () =>
  playedTwice(async (marks) => {
    await cuts.toggle(2, 30);
    hold();
    const again = cuts.toggle(12, 30);
    cuts.openDoc({ kind: "vod", id: 999 });
    release();
    await again;
    assert.equal(marks.length, 1);
    assert.equal(cuts.list.length, 0, "nor lists it there");
  }));

test("a cut answered after its edit was left and opened again is listed once", () =>
  playedTwice(async () => {
    const edit = opened;
    await cuts.toggle(2, 30);
    hold();
    const again = cuts.toggle(12, 30);
    cuts.openDoc({ kind: "vod", id: 999 });
    cuts.openDoc({ kind: "edit", id: edit });
    release();
    await again;
    await settle();
    assert.equal(cuts.list.length, 1);
  }));

/** cuts.svelte.ts `fresh`: "The mark just added …: Escape takes it away"; one there before wasn't just added. */
test("a chapter added where a moment plays again opens the one there, which Escape doesn't take away", () =>
  playedTwice(async () => {
    await cuts.add("chapter", 2, 30);
    const [chapter] = cuts.all;
    assert.equal(cuts.fresh, chapter.id);
    // Other kinds on the same moment are marks of their own.
    await cuts.add("highlight", 12, 30);
    await cuts.toggle(12, 30);
    assert.deepEqual(cuts.all.map((m) => m.kind).sort(), ["chapter", "cut", "highlight"]);
    await cuts.add("chapter", 12, 30);
    assert.equal(cuts.all.length, 3);
    assert.equal(cuts.editing, chapter.id);
    assert.equal(cuts.fresh, null);
  }));

/** cuts.svelte.ts `add`: "unless it's the one just added (N pressed twice)". */
test("a chapter asked for twice before it's made is one, which Escape still takes away", () =>
  playedTwice(async () => {
    hold();
    const both = [cuts.add("chapter", 12, 30), cuts.add("chapter", 12, 30)];
    release();
    await Promise.all(both);
    assert.equal(cuts.all.length, 1);
    assert.equal(cuts.fresh, cuts.all[0].id);
  }));

/** app clips.rs `add_edit_mark`: "At `time` itself the page has looked". */
test("a cut put back while its removal is still on its way is there in the end", () =>
  playedTwice(async (marks) => {
    /** @type {(() => void)[]} */
    const late = [];
    /** @type {any} */ (globalThis).fake.api.deleteMark = (/** @type {number} */ id) =>
      new Promise((done) =>
        late.push(() => {
          marks.splice(
            marks.findIndex((m) => m.id === id),
            1,
          );
          done(undefined);
        }),
      );
    await cuts.toggle(5, 30);
    await cuts.toggle(5, 30);
    await cuts.toggle(5, 30);
    for (const go of late) go();
    await settle();
    assert.equal(marks.length, 1, "the app's");
    assert.deepEqual(
      cuts.list.map((m) => m.id),
      [marks[0].id],
    );
  }));

test("a cut put where another was moved from, the move still on its way, is one of its own", () =>
  playedTwice(async () => {
    /** @type {(done?: unknown) => void} */
    let moved = () => {};
    /** @type {any} */ (globalThis).fake.api.moveMark = () => new Promise((done) => (moved = done));
    await cuts.toggle(5, 30);
    cuts.move(cuts.list[0].id, 8);
    await cuts.toggle(5, 30);
    assert.deepEqual(
      cuts.list.map((m) => m.start),
      [5, 8],
    );
    // (Marks are read again only once those sent are saved.)
    moved();
    await settle();
  }));

/** cuts.svelte.ts `removed`: "The chapters and highlights of an edit's VODs removed from it, that `putBack` puts back; none for a VOD." */
test("a chapter removed from an edit is listed to put back, and a VOD's isn't", async () => {
  removed = [];
  await fresh("edit");
  cuts.remove(7);
  await settle();
  assert.deepEqual(
    cuts.removed.map((m) => m.id),
    [7],
  );
  cuts.putBack();
  await settle();
  assert.deepEqual(cuts.removed, []);
  assert.deepEqual(removed, [], "the app wasn't asked to put it back");
  cuts.remove(8);
  await settle();
  await fresh("vod");
  assert.deepEqual(cuts.removed, []);
  cuts.remove(9);
  await settle();
  assert.deepEqual(cuts.removed, []);
});

/** cuts.svelte.ts `remove`: "there at once, so the pane doesn't go and come back"; `#reload`: "a mark goes from one to the other in one step on screen". */
test("an edit's last chapter removed or put back is always in one of the two lists", async () => {
  removed = [];
  const intro = { id: 7, kind: "chapter", start: 1, text: "Intro" };
  marks = [intro];
  await fresh("edit");
  /** @type {[number, number][]} */
  const seen = [];
  const look = () => seen.push([cuts.all.length, cuts.removed.length]);
  marks = [];
  cuts.remove(7);
  look();
  await settle();
  look();
  marks = [intro];
  cuts.putBack();
  look();
  await settle();
  look();
  // Undo of it: the app has the chapter removed again.
  marks = [];
  removed = [intro];
  cuts.reload(/** @type {any} */ (cuts.doc));
  look();
  await settle();
  look();
  assert.deepEqual(seen, [
    [0, 1],
    [0, 1],
    [1, 0],
    [1, 0],
    [1, 0],
    [0, 1],
  ]);
  removed = [];
});

/** cuts.svelte.ts `removedShown`: "Those of them the Marks toggles show". */
test("what's removed is said only of the marks the toggles show", async () => {
  marks = [];
  removed = [{ id: 7, kind: "chapter", start: 1, text: "Intro" }];
  await fresh("edit");
  assert.equal(cuts.removedShown.length, 1);
  // (The toggles faked aren't state: what follows them is read again.)
  cuts.setSources({ user: false });
  await fresh("edit");
  assert.equal(cuts.removed.length, 1);
  assert.equal(cuts.removedShown.length, 0);
  cuts.setSources({ user: true });
  removed = [];
});
