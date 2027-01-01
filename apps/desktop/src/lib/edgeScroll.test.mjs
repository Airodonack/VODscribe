// Scrolling a list while something is held near its edge (edgeScroll.ts), its frames run by the test.
// node --test apps/desktop/src/lib/edgeScroll.test.mjs
import assert from "node:assert/strict";
import { test } from "node:test";

import { EDGE, edgeStep, scrollAtEdges } from "./edgeScroll.ts";

/** The frames asked for and not yet run. @type {Map<number, () => void>} */
const frames = new Map();
let asked = 0;
Object.assign(globalThis, {
  /** @param {() => void} f */
  requestAnimationFrame: (f) => (frames.set(++asked, f), asked),
  /** @param {number} n */
  cancelAnimationFrame: (n) => frames.delete(n),
});
function frame() {
  const due = [...frames.values()];
  frames.clear();
  for (const f of due) f();
}

/** A list on screen from (0, 100) to (300, 500), its content `height` tall. @param {number} height */
function list(height) {
  let top = 0;
  return /** @type {HTMLElement} */ (
    /** @type {unknown} */ ({
      get scrollTop() {
        return top;
      },
      // As a browser's: never past its ends.
      set scrollTop(to) {
        top = Math.max(0, Math.min(to, height - 400));
      },
      getBoundingClientRect: () => ({ left: 0, right: 300, top: 100, bottom: 500 }),
    })
  );
}

// edgeScroll.ts `edgeStep`: "up (negative) near its top, down near its bottom, faster the nearer the edge or past it".
test("a list scrolls near its edges only, faster the nearer", () => {
  assert.equal(edgeStep(300, 100, 500), 0);
  assert.equal(edgeStep(100 + EDGE, 100, 500), 0);
  assert.equal(edgeStep(500 - EDGE, 100, 500), 0);
  assert.ok(edgeStep(130, 100, 500) < 0);
  assert.ok(edgeStep(105, 100, 500) < edgeStep(130, 100, 500));
  assert.ok(edgeStep(470, 100, 500) > 0);
  assert.ok(edgeStep(495, 100, 500) > edgeStep(470, 100, 500));
});

// edgeScroll.ts `scrollAtEdges`: "frame by frame, while the pointer … is over it near its top or bottom, even held still;
// `scrolled` is told each time it moved".
test("held still near the bottom, the list goes on scrolling to its end, told each time it moved", () => {
  const rows = list(430);
  let told = 0;
  const stop = scrollAtEdges(
    () => rows,
    () => ({ x: 150, y: 490 }),
    () => told++,
  );
  frame();
  const first = rows.scrollTop;
  assert.ok(first > 0, "not scrolled");
  frame();
  assert.ok(rows.scrollTop > first, "scrolled once only");
  for (let i = 0; i < 20; i++) frame();
  assert.equal(rows.scrollTop, 30, "not to its end");
  const all = told;
  frame();
  assert.equal(told, all, "told of a scroll at the end, where nothing moves");
  stop();
  assert.equal(frames.size, 0, "goes on once stopped");
});

test("a pointer beside the list, above or below it scrolls nothing", () => {
  const rows = list(2000);
  let at = { x: 150, y: 490 };
  const stop = scrollAtEdges(
    () => rows,
    () => at,
    () => {},
  );
  frame();
  const was = rows.scrollTop;
  for (at of [
    { x: 400, y: 490 },
    { x: 150, y: 520 },
    { x: 150, y: 80 },
    { x: 150, y: 300 },
  ])
    frame();
  assert.equal(rows.scrollTop, was);
  stop();
});

test("with no list on the page, nothing scrolls until there is one", () => {
  /** @type {HTMLElement | null} */
  let rows = null;
  const stop = scrollAtEdges(
    () => rows,
    () => ({ x: 150, y: 490 }),
    () => {},
  );
  frame();
  rows = list(2000);
  frame();
  assert.ok(rows.scrollTop > 0);
  stop();
});
