// The messages at the bottom of the window (toasts.svelte.ts): one at a time,
// and what's told only once waits its turn.
// node --test apps/desktop/src/lib/toasts.test.mjs
import assert from "node:assert/strict";
import { beforeEach, mock, test } from "node:test";
import { loadStoresWithShell } from "./shellFake.mjs";

loadStoresWithShell();
mock.timers.enable({ apis: ["setTimeout"] });

/** @type {typeof import("./toasts.svelte.ts").toast} */
let toast;
let copies = 0;
beforeEach(async () => ({ toast } = await import(`./toasts.svelte.ts?copy=${copies++}`)));
const up = () => toast.shown?.message ?? null;

// Source: toasts.svelte.ts `errorInTurn`: "once what's shown now has gone, rather than in its place: for what's told only once".
test("two of the start's messages, both told once, are both seen", () => {
  const run = () => {};
  toast.errorInTurn("Your settings couldn't be read", { label: "Open folder", run });
  toast.errorInTurn("Part of your library couldn't be read");
  assert.equal(up(), "Your settings couldn't be read");
  assert.equal(toast.shown?.action?.run, run);
  mock.timers.tick(60_000);
  assert.equal(up(), "Your settings couldn't be read", "it stays till it's dismissed");
  toast.hide();
  assert.equal(up(), "Part of your library couldn't be read");
  assert.equal(toast.shown?.error, true);
  toast.hide();
  assert.equal(up(), null);
});

test("one waiting comes after a message that goes by itself, and after one put right", () => {
  toast.show("Piece removed");
  toast.errorInTurn("Your layers couldn't be read");
  assert.equal(up(), "Piece removed");
  mock.timers.tick(6000);
  assert.equal(up(), "Your layers couldn't be read");
  const seq = toast.error("Couldn't save");
  assert.equal(up(), "Couldn't save", "what the user just did is said at once");
  toast.errorInTurn("Your settings couldn't be read");
  toast.drop(seq);
  assert.equal(up(), "Your settings couldn't be read");
});

// Source: toasts.svelte.ts header: "One at a time; a new one replaces it, and it goes after a few seconds".
test("a newer message isn't taken away by the older one's time", () => {
  toast.show("Copied");
  mock.timers.tick(4000);
  toast.show("Pasted");
  mock.timers.tick(4000);
  assert.equal(up(), "Pasted");
  mock.timers.tick(2000);
  assert.equal(up(), null);
});
