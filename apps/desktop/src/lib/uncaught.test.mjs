// What nothing on the page caught (uncaught.ts), with the app and the window
// faked: what the app is told for its log.
// node --test apps/desktop/src/lib/uncaught.test.mjs
import assert from "node:assert/strict";
import { register } from "node:module";
import { beforeEach, test } from "node:test";

// uncaught.ts tells the app through Tauri's `invoke`, which here is the test's.
register(
  "data:text/javascript," +
    encodeURIComponent(`
export async function resolve(specifier, context, next) {
  if (specifier === "@tauri-apps/api/core")
    return { url: "data:text/javascript," + encodeURIComponent(
      "export const invoke = (...asked) => globalThis.fakeInvoke(...asked);"), shortCircuit: true };
  return next(specifier, context);
}`),
);

const { logUncaught } = await import("./uncaught.ts");

/** What the app was told, in order. @type {string[]} */
let logged = [];
/** Whether the app takes it. */
let takes = true;
Object.assign(globalThis, {
  /** @param {string} cmd @param {{ error: string }} args */
  fakeInvoke: (cmd, { error }) => {
    assert.equal(cmd, "page_error");
    logged.push(error);
    return takes ? Promise.resolve(null) : Promise.reject(new Error("the app is gone"));
  },
});

/** The page's window, as far as it hears of what went wrong. @type {any} */
let page;
beforeEach(() => {
  logged = [];
  takes = true;
  page = new EventTarget();
  logUncaught(page);
});
/** Nothing caught a promise's `reason`. @param {unknown} reason */
const rejected = (reason) => page.dispatchEvent(Object.assign(new Event("unhandledrejection"), { reason }));
/** Nothing caught `error`, thrown. @param {unknown} error @param {string} message */
const thrown = (error, message) => page.dispatchEvent(Object.assign(new Event("error"), { error, message }));

test("a command refused with nothing to catch it is logged, in the app's words", () => {
  rejected("rename: database or disk is full");
  assert.deepEqual(logged, ["rename: database or disk is full"]);
});

test("an error thrown is logged with where it came from, its message said once", () => {
  const chromium = new TypeError("no such row");
  thrown(chromium, "Uncaught TypeError: no such row");
  assert.deepEqual(logged, [chromium.stack]);

  const webkit = Object.assign(new TypeError("no such mark"), { stack: "draw@http://localhost/app.js:1:2" });
  thrown(webkit, "TypeError: no such mark");
  assert.equal(logged[1], "TypeError: no such mark\ndraw@http://localhost/app.js:1:2");

  thrown(null, "ResizeObserver loop limit exceeded");
  assert.equal(logged[2], "ResizeObserver loop limit exceeded");
});

test("the same one again, and what never ends, don't fill the log", () => {
  for (let i = 0; i < 10; i++) rejected("the same");
  assert.deepEqual(logged, ["the same"]);
  for (let i = 0; i < 1000; i++) rejected(`frame ${i}`);
  assert.equal(logged.length, 50);
});

test("one the app can't be told of isn't another that nothing caught", async () => {
  /** @type {unknown[]} */
  const uncaught = [];
  const hear = (/** @type {unknown} */ e) => uncaught.push(e);
  process.on("unhandledRejection", hear);
  takes = false;
  rejected("offline");
  await new Promise((resolve) => setImmediate(resolve));
  process.off("unhandledRejection", hear);
  assert.deepEqual(logged, ["offline"]);
  assert.deepEqual(uncaught, []);
});
