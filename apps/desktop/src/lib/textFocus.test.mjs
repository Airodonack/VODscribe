// A press on the timeline (or the player, the transcript, the clip bar, the
// library's list) and Escape let go of a text field (textFocus.ts), the
// page's elements faked: each is where it sits, the selectors it's inside.
// node --test apps/desktop/src/lib/textFocus.test.mjs
import assert from "node:assert/strict";
import { test } from "node:test";

import { AREAS, escapeLetsGoOfText, isTextField, middlePastesInFieldOnly, pressLetsGoOfText } from "./textFocus.ts";

/**
 * An element inside each of `within` (selectors as the page's: AREAS,
 * "input", "[role=dialog]"), focused until it lets go.
 * @param {string[]} within @param {string} [type]
 */
function element(within, type) {
  const el = {
    type,
    focused: true,
    /** @param {string} selector */
    closest: (selector) => (selector.split(",").some((s) => within.includes(s.trim())) ? el : null),
    blur: () => void (el.focused = false),
  };
  return el;
}

/**
 * `key` pressed in `target`, which some other handler `took` already or not.
 * @param {string} key @param {unknown} target @param {boolean} [took]
 */
const press = (key, target, took = false) => {
  const e = { key, target, defaultPrevented: took, preventDefault: () => void (e.defaultPrevented = true) };
  return e;
};

// Source: textFocus.ts header; 0.7.1 Fixes ("Search lets go of the keys.").
test("a press on the timeline lets go of the search box, and the keys are the timeline's", () => {
  const search = element([AREAS, ".toolbar", "input"], "search");
  const timeline = element([AREAS]);
  assert.equal(pressLetsGoOfText(timeline, search), true);
  assert.equal(search.focused, false);
});

// Source: textFocus.ts `AREAS`.
test("a press on the library's list, the clip bar or the transcript lets go of a title being written", () => {
  // Each is marked as one of the places a press lets go of text (AREAS).
  const title = element([AREAS, "input"], "text");
  assert.equal(pressLetsGoOfText(element([AREAS]), title), true);
  assert.equal(title.focused, false);
});

// Source: textFocus.ts `KEEPS`.
test("a press in the toolbar, on another field, in a dialog or a menu keeps the field's focus", () => {
  for (const where of [
    [AREAS, ".toolbar"],
    [AREAS, "input"],
    [AREAS, "[role=dialog]"],
    [AREAS, "[role=menu]"],
    [AREAS, ".grouping"],
    // Outside the main side and the list: the library's own buttons, the side pane.
    [],
  ]) {
    const search = element([AREAS, ".toolbar", "input"], "search");
    assert.equal(pressLetsGoOfText(element(where), search), false, where.join());
    assert.equal(search.focused, true);
  }
  // Nothing to let go of: a button, a checkbox, nothing focused.
  const box = element([AREAS, "input"], "checkbox");
  assert.equal(pressLetsGoOfText(element([AREAS]), box), false);
  assert.equal(box.focused, true);
  assert.equal(pressLetsGoOfText(element([AREAS]), null), false);
});

// Source: textFocus.ts `escapeLetsGoOfText`.
test("Escape in a field lets go of it, unless the field took it", () => {
  const search = element([AREAS, ".toolbar", "input"], "search");
  assert.equal(escapeLetsGoOfText(press("a", search)), false);
  assert.equal(escapeLetsGoOfText(press("Escape", search, true)), false);
  assert.equal(search.focused, true);
  assert.equal(escapeLetsGoOfText(press("Escape", search)), true);
  assert.equal(search.focused, false);
  assert.equal(escapeLetsGoOfText(press("Escape", element([AREAS]))), false);
});

// Source: textFocus.ts `escapeLetsGoOfText` ("keeps its words, as the key's
// default would empty a search box without an input event to say so").
test("Escape in the search box leaves its words, a letter's default is the box's", () => {
  const search = element([AREAS, ".toolbar", "input"], "search");
  const letter = press("a", search);
  escapeLetsGoOfText(letter);
  assert.equal(letter.defaultPrevented, false);
  const escape = press("Escape", search);
  escapeLetsGoOfText(escape);
  assert.equal(escape.defaultPrevented, true);
});

// Source: textFocus.ts `pressLetsGoOfText` ("or a slider").
test("a press on the timeline lets go of the volume's slider, one on the slider itself doesn't", () => {
  const slider = element([AREAS, "input"], "range");
  assert.equal(pressLetsGoOfText(slider, slider), false);
  assert.equal(slider.focused, true);
  assert.equal(pressLetsGoOfText(element([AREAS]), slider), true);
  assert.equal(slider.focused, false);
});

// Source for the tests below: textFocus.ts's header ("a press on the player,
// the timeline, the transcript, the clip bar or the library's list lets go of
// a text field being written in ... and so does Escape in it") and its
// `isTextField`, `pressLetsGoOfText` and `escapeLetsGoOfText` doc comments;
// 0.7.1 Fixes ("Search lets go of the keys.").

test("a text input, a textarea and an editable element are text fields; a button, a checkbox and a slider are not", () => {
  assert.equal(isTextField(element(["input"], "text")), true);
  assert.equal(isTextField(element(["input"], "search")), true);
  assert.equal(isTextField(element(["textarea"])), true);
  assert.equal(isTextField(element(["[contenteditable]"])), true);
  for (const type of ["button", "checkbox", "color", "file", "radio", "range", "reset", "submit"])
    assert.equal(isTextField(element(["input"], type)), false, type);
  assert.equal(isTextField(element([])), false);
  assert.equal(isTextField(null), false);
});

test("Escape in a checkbox or a plain element keeps the focus", () => {
  const box = element(["input"], "checkbox");
  assert.equal(escapeLetsGoOfText(press("Escape", box)), false);
  assert.equal(box.focused, true);
  assert.equal(escapeLetsGoOfText(press("Escape", null)), false);
});

test("a press with no target lets go of nothing, and a field focused stays so", () => {
  const search = element(["input"], "search");
  assert.equal(pressLetsGoOfText(null, search), false);
  assert.equal(search.focused, true);
});

test("a press in the search's own chips, an editable title or a menu in the main side keeps the focus", () => {
  for (const kept of [".grouping", "[contenteditable]", "[role=menu]", "textarea", "select"]) {
    const field = element(["input"], "text");
    assert.equal(pressLetsGoOfText(element([AREAS, kept]), field), false, kept);
    assert.equal(field.focused, true);
  }
});

test("the areas are the elements the page marks as letting go of text", () => {
  assert.equal(AREAS, "[data-press-blurs-text]");
});

/** Whether the web view is kept from pasting as `button` is let go on `target`, `focused` having the focus.
 *  @param {number} button @param {unknown} target @param {ReturnType<typeof element> | null} focused */
const kept = (button, target, focused) => {
  let prevented = false;
  middlePastesInFieldOnly({ button, target, preventDefault: () => void (prevented = true) }, focused);
  return prevented;
};

// Source: textFocus.ts `middlePastesInFieldOnly`; 0.7.4 Fixes ("Middle clicks no longer paste clips.").
test("a middle click pastes in the text field it's in, and nowhere else", () => {
  const search = element([".toolbar", "input"], "search");
  const bar = element([AREAS]);
  assert.equal(kept(1, search, search), false, "in the search box");
  assert.equal(kept(1, bar, null), true, "on the clip bar");
  assert.equal(kept(1, bar, search), true, "on the clip bar, the search box still focused");
  assert.equal(kept(1, search, null), true, "let go over the search box after a drag from elsewhere");
  const slider = element(["input"], "range");
  assert.equal(kept(1, slider, slider), true, "on a slider");
});

test("the other buttons' releases are the page's as ever", () => {
  for (const button of [0, 2, 3, 4]) assert.equal(kept(button, element([AREAS]), null), false, `button ${button}`);
});
