// What the scenarios wait with (app.mjs `until`), and the shared waits on
// it, against an app made up here.

import assert from "node:assert/strict";
import { afterEach, test } from "node:test";
import vm from "node:vm";

import { App, Failed, until, watchWith } from "./app.mjs";
import { SessionLost } from "./drivers.mjs";
import { addByLink } from "./siteVod.mjs";

afterEach(() => watchWith(null));

/** `promise`'s error, and that it came within `ms`: `until`'s own limits here are far past it. */
async function failsWithin(ms, promise) {
  const begun = Date.now();
  const error = await promise.then(
    () => assert.fail("it didn't fail"),
    (e) => e,
  );
  assert.ok(Date.now() - begun < ms, `it took ${Date.now() - begun} ms to say "${error.message}"`);
  return error;
}

test("a wait returns what its check does, past the checks that threw", async () => {
  let looks = 0;
  const check = async () => {
    looks += 1;
    if (looks < 3) throw new Error("not yet");
    return "there";
  };
  assert.equal(await until("it", check, 60_000, { every: 1 }), "there");
  assert.equal(looks, 3);
});

test("a wait that runs out says what it last saw, a check's error too", async () => {
  const saw = () => {
    throw new Error("at 3 s");
  };
  await assert.rejects(
    until("the time", saw, 30, { every: 5 }),
    /^Error: timed out waiting for the time \(last: "at 3 s"\)$/,
  );
  await assert.rejects(
    until("a clip", () => null, 30, { every: 5 }),
    /^Error: timed out waiting for a clip \(last: null\)$/,
  );
});

test("a check that throws Failed fails its wait at once, and one around it", async () => {
  const check = async () => {
    throw new Failed("the clip failed: no room");
  };
  const alone = await failsWithin(5000, until("the clip", check, 60_000));
  assert.equal(alone.message, "gave up waiting for the clip: the clip failed: no room");
  const around = await failsWithin(
    5000,
    until("both clips", () => until("the clip", check, 60_000), 60_000),
  );
  assert.equal(around.message, `gave up waiting for both clips: ${alone.message}`);
});

test("a page gone, or one that says it can't play, ends the wait too", async () => {
  const gone = async () => {
    throw new SessionLost("the session is gone");
  };
  assert.match(
    (await failsWithin(5000, until("it", gone, 60_000))).message,
    /^gave up waiting for it: the session is gone/,
  );
  watchWith(async () => '"This video can\'t play here"');
  const error = await failsWithin(
    10_000,
    until("it to play", () => null, 60_000),
  );
  assert.equal(error.message, `gave up waiting for it to play: the page says "This video can't play here"`);
});

/** An app whose commands answer from `commands`, and whose page answers `page(body)`. */
function appOf(commands, page = () => null) {
  const app = new App({ run: async (body) => page(body), proc: {} }, () => {});
  app.invoke = async (command) => commands[command]?.() ?? null;
  return app;
}

test("a transcription that failed is told at once, not after fifteen minutes", async () => {
  const app = appOf({ list_vods: () => [{ id: 7, status: "error", error: "no worker" }] });
  const error = await failsWithin(5000, app.transcribe(7));
  assert.equal(error.message, "gave up waiting for the transcription: transcription failed: no worker");
});

test("what the link box says went wrong is told at once", async () => {
  const app = appOf({ list_vods: () => [] }, (body) =>
    body.includes(".add-error") ? "That video isn't available." : null,
  );
  Object.assign(app, { toLibrary: async () => {}, type: async () => {}, submit: async () => {} });
  const error = await failsWithin(5000, addByLink(app, "https://x.invalid/a", "youtube", "a"));
  assert.match(error.message, /adding https:\/\/x\.invalid\/a: That video isn't available\.$/);
});

test("the page's errors are those since the harness listened, and a page nobody listens to isn't one without", async () => {
  /** A page as far as `loaded` needs one, whose own console is kept in `printed`. */
  const page = (printed) => {
    const listeners = {};
    const window = vm.createContext({
      ...{ performance, CustomEvent, Response, decodeURIComponent, fetch: async () => new Response("null") },
      console: { error: (...args) => printed.push(args.join(" ")) },
      document: { readyState: "complete" },
      __TAURI_INTERNALS__: {},
      dispatchEvent: () => true,
      addEventListener: (type, fn) => (listeners[type] = fn),
    });
    window.window = window;
    return { window, listeners };
  };
  const printed = [];
  let now = page(printed);
  // As the drivers run it: the body of an async function, its arguments the function's around it.
  const run = (body, args = []) =>
    vm.runInContext(`(function () { return (async () => { ${body} })() })`, now.window)(...args);
  const app = new App({ run, proc: null }, () => {});
  app.watchPerformance = async () => {};

  now.window.console.error("before the harness listened");
  await app.loaded();
  assert.deepEqual(Array.from((await app.pageErrors()).logged), []);
  now.window.console.error("a", 1);
  now.listeners.error({ message: "b" });
  now.listeners.unhandledrejection({ reason: "c" });
  const { logged, from } = await app.pageErrors();
  assert.deepEqual(Array.from(logged), ["a 1", "uncaught: b", "unhandled: c"]);
  assert.ok(Number.isInteger(from) && from <= performance.now(), `from ${from}`);
  assert.deepEqual(printed, ["before the harness listened", "a 1"]);

  // Loaded again, as by a crash of the web process: nothing was heard, which isn't "no errors".
  now = page([]);
  await assert.rejects(app.pageErrors(), Failed);
});
