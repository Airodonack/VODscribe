// First-run setup as the scenarios go through it (app.mjs, `toLibrary`).

import assert from "node:assert/strict";
import { test } from "node:test";

import { App } from "./app.mjs";

/**
 * An app at setup: `shows[n]` is what its page has at the nth look after Download, the last from then on. Its
 * speech model isn't here; asked for, it comes, or fails with `modelError`. `older`: as a version whose setup
 * downloads the model answers, which knows no command to ask for it.
 */
function atSetup(shows, { modelError = null, older = false } = {}) {
  const app = new App({}, () => {});
  let now = {};
  const asked = (app.commands = []);
  app.clickText = async () => (now = shows[0]);
  app.js = async (script) => {
    if (script.includes("Search for a phrase")) {
      now = shows[shows.indexOf(now) + 1] ?? now;
      return !!now.library;
    }
    return script.includes(".error-text") ? now.error : script.includes("Download");
  };
  app.invoke = async (command) => {
    asked.push(command);
    if (command === "setup_status") return older ? { model: true, running: false } : { running: false };
    if (command === "list_jobs") return [{ kind: "model", error: modelError }];
    if (!older && command === "processor_bytes")
      return asked.includes("download_speech_model") && !modelError ? 0 : 949_807_475;
    if (!older && command === "download_speech_model") return null;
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

test("the speech model is asked for at the library, where no transcription has", async () => {
  const app = atSetup([{ library: true }]);
  await app.toLibrary();
  assert.ok(app.commands.includes("download_speech_model"));
});

test("a scenario without the speech model asks for none", async () => {
  const app = atSetup([{ library: true }]);
  await app.toLibrary({ model: false });
  assert.ok(!app.commands.includes("download_speech_model"));
});

test("an older version, whose setup brought the model, is asked nothing it doesn't know", async () => {
  const app = atSetup([{ library: true }], { older: true });
  assert.equal(await app.toLibrary(), "library");
});

test("a speech model that doesn't download ends the run, with why", async () => {
  const app = atSetup([{ library: true }], { modelError: "Peer disconnected" });
  await assert.rejects(app.toLibrary(), /^Error: the speech model didn't download: Peer disconnected$/);
});
