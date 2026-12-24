// How long a message at the bottom of the window stays (toasts.svelte.ts),
// with the pointer or the focus on it (Toast.svelte) and without.
// node --test apps/desktop/src/lib/Toast.test.mjs
import assert from "node:assert/strict";
import { mock, test } from "node:test";
import { loadStoresWithShell } from "./shellFake.mjs";

loadStoresWithShell();
mock.timers.enable({ apis: ["setTimeout"] });
/** Whether the toast has the pointer or the focus. */
let used = false;
/** @type {any} */ (globalThis).document = {
  querySelector: (/** @type {string} */ what) => {
    assert.equal(what, ".toast:is(:hover, :focus-within)");
    return used ? {} : null;
  },
};
const { toast } = await import("./toasts.svelte.ts");

/** toasts.svelte.ts ("it goes after a few seconds, but not from under the pointer or the focus"). */
test("a toast stays while the pointer or the focus is on it, and goes soon after", () => {
  toast.show("Piece removed", { label: "Undo", run() {} });
  used = true;
  mock.timers.tick(60_000);
  assert.equal(toast.shown?.message, "Piece removed");
  used = false;
  mock.timers.tick(1000);
  assert.equal(toast.shown, null);
});

test("a toast nobody is on goes after a few seconds", () => {
  toast.show("Link copied");
  mock.timers.tick(5999);
  assert.equal(toast.shown?.message, "Link copied");
  mock.timers.tick(1);
  assert.equal(toast.shown, null);
});

test("a newer toast in the place of one held has its own few seconds", () => {
  toast.show("Piece removed");
  used = true;
  mock.timers.tick(6500);
  toast.show("Undid: remove piece");
  used = false;
  mock.timers.tick(5999);
  assert.equal(toast.shown?.message, "Undid: remove piece");
  mock.timers.tick(1);
  assert.equal(toast.shown, null);
});
