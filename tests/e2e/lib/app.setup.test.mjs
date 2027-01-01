// First-run setup as the scenarios go through it (app.mjs, `toLibrary`).

import assert from "node:assert/strict";
import { test } from "node:test";

import { App } from "./app.mjs";

/**
 * An app at setup: `shows[n]` is what its page has at the nth look after Download, the last from then on. Its
 * speech model is in, or its download failed with `modelError`.
 */
function atSetup(shows, modelError = null) {
  const app = new App({}, () => {});
  let now = {};
  app.clickText = async () => (now = shows[0]);
  app.js = async (script) => {
    if (script.includes("Search for a phrase")) {
      now = shows[shows.indexOf(now) + 1] ?? now;
      return !!now.library;
    }
    return script.includes(".error-text") ? now.error : script.includes("Download");
  };
  app.invoke = async (command) => {
    if (command === "setup_status") return { model: !modelError, running: false };
    if (command === "list_jobs") return [{ kind: "model", error: modelError }];
    throw new Error(`${command} isn't asked at setup`);
  };
  return app;
}

test("a setup whose download fails ends at once, with why", async () => {
  // (It would finish after all: someone pressed Download again.)
  const app = atSetup([{}, {}, { error: "Peer disconnected" }, { library: true }]);
  await assert.rejects(app.toLibrary(), /^Error: setup failed: Peer disconnected$/);
});

test("a setup that finishes gets to the library", async () => {
  assert.equal(await atSetup([{}, {}, { library: true }]).toLibrary(), "setup");
});

test("a speech model that doesn't download ends the run, with why", async () => {
  const app = atSetup([{ library: true }], "Peer disconnected");
  await assert.rejects(app.toLibrary(), /^Error: the speech model didn't download: Peer disconnected$/);
});
