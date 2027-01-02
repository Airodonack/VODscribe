// Clips' and edits' files being shown in their folders (showing.ts): said to
// be copying once it takes a while, and asked for once.
// node --test apps/desktop/src/lib/showing.test.mjs
import assert from "node:assert/strict";
import { test } from "node:test";

import { COPYING_AFTER, copying, showing } from "./showing.ts";

/** The app showing a file, answered when the test says, and how often it was asked. */
function app() {
  /** @type {(value?: undefined) => void} */
  let resolve = () => {};
  /** @type {(why: string) => void} */
  let reject = () => {};
  /** @type {Promise<void>} */
  const promise = new Promise((yes, no) => ([resolve, reject] = [yes, no]));
  const asks = { n: 0, answer: { resolve, reject }, show: () => (asks.n++, promise) };
  return asks;
}

test("one that's shown at once never says it's copying", async (t) => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const { answer, show } = app();
  const shown = showing(1, show);
  answer.resolve();
  await shown;
  t.mock.timers.tick(COPYING_AFTER * 2);
  assert.equal(copying(1), false);
});

test("one that takes a while says so till its folder opens, and pressing again asks nothing more", async (t) => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const first = app();
  const shown = showing(1, first.show);
  await showing(1, first.show);
  t.mock.timers.tick(COPYING_AFTER);
  assert.equal(copying(1), true);
  assert.equal(copying(2), false, "another's");
  await showing(1, first.show);
  assert.equal(first.n, 1, "asked again meanwhile");
  first.answer.resolve();
  await shown;
  assert.equal(copying(1), false);
  const again = app();
  again.answer.resolve();
  await showing(1, again.show);
  assert.equal(again.n, 1, "not asked again once it's shown");
});

test("one that fails says why to what asked, and can be asked for again", async (t) => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const { answer, show } = app();
  const shown = showing(1, show);
  t.mock.timers.tick(COPYING_AFTER);
  answer.reject("That clip's file is gone.");
  await assert.rejects(shown, (e) => e === "That clip's file is gone.");
  assert.equal(copying(1), false);
  const again = app();
  again.answer.resolve();
  await showing(1, again.show);
  assert.equal(again.n, 1);
});
