// A middle click on one of the page's links (middleClick.ts).
// node --test apps/desktop/src/lib/middleClick.test.mjs
import assert from "node:assert/strict";
import { test } from "node:test";
import { middleClick } from "./middleClick.ts";

/** What a click with `button` does, on something in a link or (`link` false) in none.
 *  @param {number} button */
function clicked(button, link = true) {
  /** @type {string[]} */
  const did = [];
  const a = { click: () => did.push("opened as a click does") };
  middleClick(
    /** @type {any} */ ({
      button,
      target: { closest: (/** @type {string} */ what) => (link && what === "a[href]" ? a : null) },
      preventDefault: () => did.push("the window stays"),
    }),
  );
  return did;
}

test("a middle click on a link opens it as a click does, and the window stays", () => {
  assert.deepEqual(clicked(1), ["the window stays", "opened as a click does"]);
});

test("other buttons, and a middle click elsewhere, are left alone", () => {
  assert.deepEqual(clicked(2), []);
  assert.deepEqual(clicked(3), []);
  assert.deepEqual(clicked(1, false), []);
});
