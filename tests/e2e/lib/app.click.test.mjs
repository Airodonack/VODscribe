// The specs of how a scenario clicks (app.mjs `onElement`), on a page of one
// button: no app runs. A click waits for the button, and for it to be
// enabled, as the page ignores one on a button that isn't.

import assert from "node:assert/strict";
import { test } from "node:test";

import { App, CLICK_WAIT } from "./app.mjs";

/** An app whose page has one button, `state` saying whether it's there and
 *  enabled, asked each time the page is looked at: the app, and the button's clicks. */
function pageWith(t, state) {
  const clicks = [];
  const button = {
    closest: (selector) => (selector === ":disabled" && state() === "disabled" ? button : null),
    // As the page's: one that's disabled hears nothing.
    click: () => state() === "disabled" || clicks.push("clicked"),
  };
  globalThis.document = { querySelector: () => (state() === "gone" ? null : button) };
  t.after(() => delete globalThis.document);
  const AsyncFunction = (async () => {}).constructor;
  const app = new App({ run: (body, args) => new AsyncFunction(body)(...args) }, () => {});
  app.logPage = async () => {};
  return { app, clicks };
}

/** Has the page's clock run out after a few looks, not CLICK_WAIT later. */
function hurried(t) {
  let now = 0;
  t.mock.method(performance, "now", () => (now += CLICK_WAIT / 4));
}

test("a click waits for a button that comes disabled, and presses it once it's enabled", async (t) => {
  const began = Date.now();
  const { app, clicks } = pageWith(t, () => {
    const passed = Date.now() - began;
    return passed < 60 ? "gone" : passed < 160 ? "disabled" : "enabled";
  });
  await app.click("button.clip");
  assert.deepEqual(clicks, ["clicked"]);
});

test("a click on a button that stays disabled, or never comes, fails and says which", async (t) => {
  hurried(t);
  const greyed = pageWith(t, () => "disabled");
  await assert.rejects(greyed.app.click("button.clip"), /^Error: button\.clip still disabled after 10 s$/);
  const none = pageWith(t, () => "gone");
  await assert.rejects(none.app.click("button.clip"), /^Error: no button\.clip on the page after 10 s$/);
  assert.deepEqual([...greyed.clicks, ...none.clicks], []);
});
