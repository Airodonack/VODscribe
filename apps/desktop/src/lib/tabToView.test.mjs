// Tab from the transcript's header into its lines (tabToView.ts), the page's
// elements faked: each has a box, and the focus goes where it's given.
// node --test apps/desktop/src/lib/tabToView.test.mjs
import assert from "node:assert/strict";
import { register } from "node:module";
import { beforeEach, test } from "node:test";

// tabToView.ts imports "./keymap" as the page's bundler finds it; here it is
// the .ts file it is.
register(
  "data:text/javascript," +
    encodeURIComponent(`
export async function resolve(specifier, context, next) {
  if (specifier.startsWith("./") && !/\\.[a-z]+$/.test(specifier) && context.parentURL?.endsWith(".ts"))
    return next(specifier + ".ts", context);
  return next(specifier, context);
}`),
);
const { firstBetween, tabToView } = await import("./tabToView.ts");

/** What has the focus. */
let focus = "";
/**
 * An element as tabToView.ts reads one: `name`, and its box in the window.
 * @param {string} name @param {number} top @param {number} bottom
 * @param {{ disabled?: boolean, hidden?: boolean, tabIndex?: number }} [more]
 */
const el = (name, top, bottom, { disabled = false, hidden = false, tabIndex = 0 } = {}) => ({
  name,
  tabIndex,
  matches: () => disabled,
  getClientRects: () => (hidden ? [] : [{}]),
  getBoundingClientRect: () => (hidden ? { top: 0, bottom: 0 } : { top, bottom }),
  /** @param {{ preventScroll?: boolean }} [how] */
  focus: (how) => {
    assert.equal(how?.preventScroll, true, "the web view would scroll it clear of the header");
    focus = name;
  },
});
/** @typedef {ReturnType<typeof el>} El */

// The header, 0 to 40 px down the window, its Timeline button the last enabled.
const chat = el("Chat", 5, 35);
const timeline = el("Timeline", 5, 35);
const controls = [chat, timeline, el("greyed", 5, 35, { disabled: true })];
// Lines 30 px tall: laid out from 1000 px above the view, a pinned heading over the first 20 px of it.
const lines = Array.from({ length: 80 }, (_, i) => el(`line ${i}`, 60 - 990 + i * 30, 90 - 990 + i * 30));
/** What the lines hold: the lines, and whatever else Tab stops at. @type {{ lines: El[], stops: El[], covered: number } | null} */
let shows = null;

/** @type {(e: unknown) => void} */
let onKey = () => {};
const node = {
  querySelector: () => ({
    querySelectorAll: () => controls,
    getBoundingClientRect: () => ({ top: 0, bottom: 40 }),
  }),
  /** @param {string} _type @param {(e: unknown) => void} to */
  addEventListener: (_type, to) => (onKey = to),
  removeEventListener: () => (onKey = () => {}),
};
const action = tabToView(
  /** @type {any} */ (node),
  () =>
    /** @type {any} */ (
      shows && {
        lines: {
          /** @param {string} selector */
          querySelectorAll: (selector) => (selector.startsWith(".line") ? shows?.lines : shows?.stops),
        },
        covered: shows.covered,
        bottom: 400,
      }
    ),
);

/** Tab pressed on `target`: where the focus went, or "" if it's left to the web view. @param {El} target @param {object} [mods] */
function tab(target, mods) {
  focus = "";
  let taken = false;
  onKey({ key: "Tab", target, preventDefault: () => (taken = true), ...mods });
  assert.equal(taken, focus !== "", "the key taken with nowhere to go, or left with the focus moved");
  return focus;
}

beforeEach(() => {
  shows = { lines, stops: lines, covered: 20 };
});

test("Tab from the header's last control goes to the first line in view, not the first laid out", () => {
  assert.equal(tab(timeline), "line 33");
  assert.equal(lines[33].getBoundingClientRect().top, 60);
});

test("Shift+Tab straight after goes back to that control, and a Tab from there to the line again", () => {
  tab(timeline);
  assert.equal(tab(lines[33], { shiftKey: true }), "Timeline");
  assert.equal(tab(timeline), "line 33");
});

// Source: keymap.ts `isTab`: "Linux has a key of its own for Shift+Tab (ISO_Left_Tab), whose `key` WebKitGTK leaves "Unidentified"".
test("Shift+Tab as Linux gives it goes back to that control too", () => {
  tab(timeline);
  assert.equal(tab(lines[33], { key: "Unidentified", code: "Tab", shiftKey: true }), "Timeline");
});

test("Tab and Shift+Tab further on are the web view's, line by line", () => {
  tab(timeline);
  assert.equal(tab(lines[33]), "");
  assert.equal(tab(lines[34], { shiftKey: true }), "");
  assert.equal(tab(lines[33], { shiftKey: true }), "", "on to the line above, out of view");
});

test("Shift+Tab from a line reached another way is the web view's", () => {
  tab(timeline);
  assert.equal(tab(lines[40], { shiftKey: true }), "");
});

test("Tab between the header's controls, and Ctrl+Tab, are the web view's", () => {
  assert.equal(tab(chat), "");
  assert.equal(tab(timeline, { shiftKey: true }), "");
  assert.equal(tab(timeline, { ctrlKey: true }), "");
});

test("a line just under the heading, by a pixel or two, counts as in view", () => {
  shows = { lines, stops: lines, covered: 22 };
  assert.equal(tab(timeline), "line 33");
  shows.covered = 26;
  assert.equal(tab(timeline), "line 34");
});

test("a line longer than the view, begun above it, is the one in view", () => {
  const long = [el("before", -100, -50), el("long", -50, 900), el("after", 900, 930)];
  shows = { lines: long, stops: long, covered: 0 };
  assert.equal(tab(timeline), "long");
});

test("with no line in view, what else is there: Transcribe on a part not transcribed", () => {
  shows = { lines: [el("line", -60, -30)], stops: [el("line", -60, -30), el("Transcribe", 100, 120)], covered: 0 };
  assert.equal(tab(timeline), "Transcribe");
});

test("with nothing in view (the chapters in the transcript's place, no lines), Tab is the web view's", () => {
  const away = [el("line", 60, 90, { hidden: true })];
  shows = { lines: away, stops: away, covered: 0 };
  assert.equal(tab(timeline), "");
  shows = null;
  assert.equal(tab(timeline), "");
});

// Source: tabToView.ts `firstBetween`: "Not one with a pixel or two showing".
test("a line with a pixel left in view, its long chat filling the rest: the chat", () => {
  const line = el("line", 0, 41);
  const next = el("next", 399, 429);
  const messages = [el("message", 38, 58), el("whole message", 58, 78)];
  shows = { lines: [line, next], stops: [line, ...messages, next], covered: 0 };
  assert.equal(tab(timeline), "message", "within the slack of the header");
  shows.covered = 10;
  assert.equal(tab(timeline), "whole message");
});

test("one that starts with a pixel in view isn't the first there, one that's mostly in view is", () => {
  const boxes = [el("above", 20, 80), el("mostly", 90, 160), el("a pixel", 399, 429)];
  assert.equal(firstBetween(boxes, 100, 400)?.name, "mostly");
  assert.equal(firstBetween([boxes[0], boxes[2]], 100, 400), undefined);
});

test("one that starts in view goes before one that reaches in", () => {
  const boxes = [el("above", 0, 50), el("reaches in", 60, 150), el("starts", 150, 180), el("below", 500, 520)];
  assert.equal(firstBetween(boxes, 100, 400)?.name, "starts");
  assert.equal(firstBetween(boxes.slice(0, 2), 100, 400)?.name, "reaches in");
  assert.equal(firstBetween(boxes.slice(3), 100, 400), undefined);
});

test("it stops listening once the transcript is gone", () => {
  action.destroy();
  assert.equal(tab(timeline), "");
});
