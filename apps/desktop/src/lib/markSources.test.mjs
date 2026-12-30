// Whose marks are shown (markSources.ts): node --test apps/desktop/src/lib/markSources.test.mjs
// Sources: markSources.ts's doc comments; CHANGELOG.md 0.7.0 ("Your and imported marks can be hidden.", "Newer
// annotations keep your own changes.").
import assert from "node:assert/strict";
import { test } from "node:test";
import { BOTH, changed, isImported, movedTo, shownMarks, sourceOf } from "./markSources.ts";

/** @type {{ id: number; kind: "cut" | "chapter" | "highlight"; source?: string; text?: string; start?: number }[]} */
const marks = [
  { id: 1, kind: "chapter", source: "annotations" },
  { id: 2, kind: "cut", source: "user" },
  { id: 3, kind: "highlight", source: "user" },
  { id: 4, kind: "highlight", source: "annotations" },
  // The demo's visitor's own: no source.
  { id: 5, kind: "chapter" },
];
/** @param {{ id: number }[]} list */
const ids = (list) => list.map((m) => m.id);

/** markSources.ts `BOTH` ("Both kinds shown: how it starts"); CHANGELOG 0.7.0 "Your and imported marks can be hidden." ("both start on"). */
test("both kinds are shown to begin with, every mark in its order", () => {
  assert.deepEqual(BOTH, { user: true, imported: true });
  assert.deepEqual(ids(shownMarks(marks, BOTH)), [1, 2, 3, 4, 5]);
});

/** CHANGELOG 0.7.0 "Your and imported marks can be hidden." ("the chapters and highlights you made and those from annotations"). */
test("with imported marks hidden, only the user's chapters and highlights show", () => {
  assert.deepEqual(ids(shownMarks(marks, { user: true, imported: false })), [2, 3, 5]);
});

/** CHANGELOG 0.7.0 "Your and imported marks can be hidden.". */
test("with the user's marks hidden, only the imported chapters and highlights show", () => {
  assert.deepEqual(ids(shownMarks(marks, { user: false, imported: true })), [1, 2, 4]);
});

/** markSources.ts header ("Cuts are always shown: they make the clips, whoever's the marks around them"). */
test("cuts are always shown, even with both kinds hidden", () => {
  assert.deepEqual(ids(shownMarks(marks, { user: false, imported: false })), [2]);
});

/** markSources.ts `isImported` ("Whether `mark` came with an annotations import (the demo's own have no source: the visitor's)"), `sourceOf`. */
test("a mark with the annotations' source is imported; one with no source is the visitor's own", () => {
  assert.ok(isImported(marks[0]));
  assert.ok(!isImported(marks[1]));
  assert.ok(!isImported(marks[4]));
  assert.deepEqual(marks.map(sourceOf), ["imported", "user", "user", "imported", "user"]);
});

/** markSources.ts `changed` ("one an import brought is theirs from then on"); CHANGELOG 0.7.0 "Newer annotations keep your own changes." ("an imported chapter or highlight you renamed or moved"). */
test("an imported mark the user renames or moves is theirs: shown by Your marks from then on", () => {
  const renamed = changed(marks[0], { text: "Mine now" });
  assert.deepEqual(renamed, { id: 1, kind: "chapter", source: "user", text: "Mine now" });
  assert.equal(sourceOf(renamed), "user");
  assert.deepEqual(ids(shownMarks([renamed], { user: true, imported: false })), [1]);
  assert.deepEqual(ids(shownMarks([changed(marks[3], { start: 9 })], { user: false, imported: true })), []);
});

/** markSources.ts `changed` (only "one an import brought" changes hands). */
test("a mark of the user's own, or the visitor's, stays as it is when changed", () => {
  assert.deepEqual(changed(marks[2], { start: 9 }), { id: 3, kind: "highlight", source: "user", start: 9 });
  assert.deepEqual(changed(marks[4], { text: "x" }), { id: 5, kind: "chapter", text: "x" });
});

/** markSources.ts `movedTo` ("it stops where its end meets that of its timeline", "One past that already goes no further on"). */
test("a highlight moved against the end stops there, as long as it was", () => {
  const laugh = { id: 6, kind: "highlight", source: "user", start: 100, end: 130 };
  const to = (/** @type {number} */ start, /** @type {number} */ length, mark = laugh) => {
    const { start: at, end } = movedTo(mark, start, length);
    return [at, end];
  };
  assert.deepEqual(to(169, 200), [169, 199]);
  assert.deepEqual(to(180, 200), [170, 200]);
  assert.deepEqual(to(200, 200), [170, 200]);
  assert.deepEqual(to(500, 0), [500, 530], "a timeline whose length isn't known has no end");
  const past = { ...laugh, start: 190, end: 220 };
  assert.deepEqual(
    [to(195, 200, past), to(189, 200, past)],
    [
      [190, 220],
      [189, 219],
    ],
  );
});

/** markSources.ts `movedTo` ("An end that isn't after its start stays where it is"): 0.7.3 left one behind. */
test("a highlight past its own end is mended by moving it back before it", () => {
  const left = { id: 6, kind: "highlight", source: "user", start: 100, end: 90 };
  assert.deepEqual(movedTo(left, 110, 200), { ...left, start: 110 });
  assert.deepEqual(movedTo(left, 60, 200), { ...left, start: 60 });
});

/** markSources.ts `movedTo` ("a highlight whole, its end as far after it as it was"). */
test("a highlight moved keeps its length, and a mark without an end gets none", () => {
  const laugh = { id: 6, kind: "highlight", source: "annotations", start: 100, end: 130 };
  assert.deepEqual(movedTo(laugh, 90), { ...laugh, source: "user", start: 90, end: 120 });
  assert.deepEqual(movedTo({ ...laugh, end: null }, 90), { ...laugh, source: "user", start: 90, end: null });
  assert.deepEqual(movedTo({ ...marks[4], start: 5 }, 9), { id: 5, kind: "chapter", start: 9 });
});

/** markSources.ts `changed` (the mark is returned changed, the one given left as it was). */
test("changing a mark leaves the one given as it was", () => {
  const was = { ...marks[0] };
  changed(marks[0], { text: "x" });
  assert.deepEqual(marks[0], was);
});
