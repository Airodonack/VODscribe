// Whether the chapters and highlights pane is there and open (pane.ts).
// node --test apps/desktop/src/lib/pane.test.mjs
import assert from "node:assert/strict";
import { test } from "node:test";

const { NO_PANE, paneNow, paneSet } = await import("./pane.ts");

const EDIT = { doc: "edit:1", reading: false, marks: true, removed: false, hidden: false };
/** The edit with its chapters all removed. */
const CLEARED = { ...EDIT, marks: false, removed: true };
const VOD = { ...EDIT, doc: "vod:2" };
/** @param {import("./pane.ts").Pane} pane */
const said = ({ shown, open }) => (!shown ? "none" : open ? "open" : "closed");

/** pane.ts: "With only chapters removed from an edit to put back, the pane is there but closed, so its edge, its key and its tab open it". */
test("an edit opened with only removed chapters has its pane there, closed, and opens it", () => {
  for (const hidden of [false, true]) {
    const now = { ...CLEARED, hidden };
    let pane = paneNow(NO_PANE, now);
    assert.equal(said(pane), "closed");
    pane = paneNow(paneSet(pane, true), now);
    assert.equal(said(pane), "open", "opened by the user");
    assert.equal(said(paneNow(pane, { ...EDIT, hidden })), "open", "put back, it went");
    pane = paneNow(paneSet(pane, false), now);
    assert.equal(said(pane), "closed", "closed by the user");
  }
});

/** pane.ts: "one open as the last was removed stays open"; "for that edit until it's left". */
test("the pane stays open as the last chapter is removed, until the edit is left", () => {
  const open = paneNow(paneNow(NO_PANE, EDIT), CLEARED);
  assert.equal(said(open), "open");
  for (const other of [{ ...CLEARED, doc: null }, VOD, { ...VOD, marks: false }]) {
    assert.equal(said(paneNow(paneNow(open, other), CLEARED)), "closed", JSON.stringify(other));
  }
  const hidden = { ...EDIT, hidden: true };
  assert.equal(said(paneNow(paneNow(NO_PANE, hidden), { ...CLEARED, hidden: true })), "closed", "one hidden opened");
});

/** pane.ts `Now.hidden`: "The choice remembered". */
test("with chapters shown the pane is as the choice remembered says", () => {
  assert.equal(said(paneNow(NO_PANE, EDIT)), "open");
  assert.equal(said(paneNow(NO_PANE, { ...EDIT, hidden: true })), "closed");
  assert.equal(said(paneNow(NO_PANE, { ...EDIT, marks: false })), "none");
  // Opened by hand with only removed ones, put back, then closed: it closes.
  const hidden = { ...EDIT, hidden: true };
  const back = paneNow(paneSet(paneNow(NO_PANE, { ...CLEARED, hidden: true }), true), hidden);
  assert.equal(said(paneNow(paneSet(back, false), hidden)), "closed");
});

/** pane.ts `Now.reading`: "the pane stays as it was". */
test("while another document's marks are read the pane stays as it was", () => {
  const open = paneNow(NO_PANE, EDIT);
  const reading = { ...CLEARED, doc: "edit:3", reading: true };
  assert.equal(said(paneNow(open, reading)), "open");
  assert.equal(said(paneNow(paneNow(open, reading), { ...reading, reading: false })), "closed");
});
