// Which of what's open over the page has Escape and Tab (overPage.ts):
// node --test apps/desktop/src/lib/overPage.test.mjs
import assert from "node:assert/strict";
import { test } from "node:test";
import { opened } from "./overPage.ts";

/** Which of `over`, by name, has Escape, and which Tab. @param {Record<string, ReturnType<typeof opened>>} over */
const keys = (over) => {
  const named = Object.entries(over);
  return {
    escape: named.filter(([, o]) => o.hasEscape()).map(([name]) => name),
    tab: named.filter(([, o]) => o.hasTab()).map(([name]) => name),
  };
};

// Source: overPage.ts header: "only the one opened last takes Escape, and only the dialog opened last keeps Tab".
test("of two dialogs, the one opened last has the keys, and the first again once it's closed", () => {
  const settings = opened(true);
  const offer = opened(true);
  assert.deepEqual(keys({ settings, offer }), { escape: ["offer"], tab: ["offer"] });
  offer.closed();
  assert.deepEqual(keys({ settings, offer }), { escape: ["settings"], tab: ["settings"] });
  settings.closed();
  assert.deepEqual(keys({ settings, offer }), { escape: [], tab: [] });
});

test("a dialog over a panel has the keys; a panel over a dialog has Escape, and leaves it Tab", () => {
  const filter = opened(false);
  const offer = opened(true);
  assert.deepEqual(keys({ filter, offer }), { escape: ["offer"], tab: ["offer"] });
  const menu = opened(false);
  assert.deepEqual(keys({ filter, offer, menu }), { escape: ["menu"], tab: ["offer"] });
  for (const o of [filter, offer, menu]) o.closed();
});

test("one closed from under another leaves that one the keys", () => {
  const settings = opened(true);
  const offer = opened(true);
  settings.closed();
  assert.deepEqual(keys({ settings, offer }), { escape: ["offer"], tab: ["offer"] });
  offer.closed();
});
