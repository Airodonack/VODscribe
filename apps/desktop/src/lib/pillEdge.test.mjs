// A pill's edge dragged (pillEdge.ts), driven with synthetic events:
// node --test apps/desktop/src/lib/pillEdge.test.mjs
import assert from "node:assert/strict";
import { register } from "node:module";
import { test } from "node:test";

// Its import, written without the ending, is the .ts file it is.
const hooks = `export const resolve = (specifier, context, next) =>
  next(specifier === "./pressToDrag" ? specifier + ".ts" : specifier, context);`;
register("data:text/javascript," + encodeURIComponent(hooks));
const { dragEdge } = await import("./pillEdge.ts");

/** @param {string} type @param {object} props */
const event = (type, props = {}) => Object.assign(new Event(type, { cancelable: true }), props);
/** Sends the window an event; true if it got past the drag to the page.
 *  @param {string} type @param {object} [props] */
function send(type, props) {
  const e = event(type, props);
  let past = false;
  const page = () => (past = true);
  window.addEventListener(type, page);
  window.dispatchEvent(e);
  window.removeEventListener(type, page);
  return past;
}
/** @param {number} x */
const move = (x, buttons = 1) => send("pointermove", { clientX: x, buttons });
const later = () => new Promise((resolve) => setTimeout(resolve, 5));

/** A fresh page with an edge pressed at 100; what the drag says, and the body's classes. */
function pressed() {
  globalThis.window = /** @type {any} */ (new EventTarget());
  /** @type {Set<string>} */
  const body = new Set();
  const classList = {
    /** @param {string} c */
    add: (c) => void body.add(c),
    /** @param {string} c */
    remove: (c) => void body.delete(c),
  };
  globalThis.document = /** @type {any} */ ({ body: { classList } });
  /** @type {(number | string)[]} */
  const said = [];
  const down = /** @type {PointerEvent} */ (event("pointerdown", { clientX: 100, buttons: 1 }));
  const stop = dragEdge(down, { move: (by) => said.push(by), over: (keep) => said.push(keep ? "kept" : "off") });
  return { said, body, stop };
}

/** pillEdge.ts: "how far the pointer has gone, once it's a drag (pressToDrag.ts), and whether what it did is kept". */
test("an edge dragged says how far, and is kept where it's let go", () => {
  const { said } = pressed();
  move(102);
  assert.deepEqual(said, [], "not a drag yet");
  move(110);
  move(90);
  send("pointerup");
  move(80);
  assert.deepEqual(said, [10, -10, "kept"]);
});

/** pillEdge.ts: "A release the page didn't see (outside the window) keeps it"; `over`: "Not for a press that never was one." */
test("a release missed keeps the drag, a cancel calls it off, and a click is no drag", () => {
  const missed = pressed();
  move(110);
  move(300, 0);
  assert.deepEqual(missed.said, [10, "kept"]);
  const cancelled = pressed();
  move(110);
  send("pointercancel");
  assert.deepEqual(cancelled.said, [10, "off"]);
  const clicked = pressed();
  send("pointerup");
  assert.deepEqual(clicked.said, []);
  const gone = pressed();
  move(110);
  gone.stop();
  send("pointerup");
  assert.deepEqual(gone.said, [10, "off"], "its bar gone from the page");
});

/** pillEdge.ts: "Another finger's moves and lift aren't this press's." */
test("another finger neither moves an edge held nor lets go of it", () => {
  const { said } = pressed();
  move(110);
  for (const type of ["pointermove", "pointerup", "pointercancel"])
    send(type, { clientX: 300, buttons: 0, pointerId: 2 });
  move(120);
  send("pointerup");
  assert.deepEqual(said, [10, 20, "kept"]);
});

/** pillEdge.ts: "Escape calls it off, and does nothing else on the page". */
test("Escape calls off an edge's drag and goes no further", () => {
  const { said } = pressed();
  move(110);
  assert.equal(send("keydown", { key: "a" }), true, "another key is the page's");
  assert.equal(send("keydown", { key: "Escape" }), false, "the page had the Escape too");
  move(130);
  send("pointerup");
  assert.deepEqual(said, [10, "off"]);
  assert.equal(send("keydown", { key: "Escape" }), true, "the next Escape is the page's");
});

/** pillEdge.ts: "While it's on, embedded players don't take the pointer (app.css `timeline-drag`)". */
test("embedded players don't take the pointer while an edge is dragged", () => {
  for (const end of [() => send("pointerup"), () => send("pointercancel"), () => send("keydown", { key: "Escape" })]) {
    const { body } = pressed();
    move(110);
    assert.deepEqual([...body], ["timeline-drag"]);
    end();
    assert.deepEqual([...body], []);
  }
});

/** pillEdge.ts: "The click a drag's release leaves is the drag's: the page doesn't get it." */
test("the click a drag leaves behind isn't the page's, the next one is", async () => {
  pressed();
  move(110);
  send("pointerup");
  assert.equal(send("click"), false, "the drag's click");
  await later();
  assert.equal(send("click"), true, "one of its own");
  // Called off with the button still held: its release, and so its click, come later.
  pressed();
  move(110);
  send("keydown", { key: "Escape" });
  await later();
  send("pointerup");
  assert.equal(send("click"), false, "the click after an Escape");
  await later();
  assert.equal(send("click"), true);
  pressed();
  send("pointerup");
  assert.equal(send("click"), true, "a press that never was a drag");
});
