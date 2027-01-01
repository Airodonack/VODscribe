// What there is still to download (setup.ts): node --test apps/desktop/src/lib/setup.test.mjs
// CHANGELOG.md, 0.8.0: "Speech recognition downloads in the background. Add,
// play and clip VODs meanwhile". That each comes once the page asks is
// desktop speech_model/tests.rs's and setup/tests/deno.rs's.
import assert from "node:assert/strict";
import { test } from "node:test";
import { isSetUp, moreToCome } from "./setup.ts";

/** What setup says of a computer that has only `here`. */
const having = (/** @type {string[]} */ ...here) => {
  const has = (/** @type {string} */ part) => here.includes(part);
  return {
    yt_dlp: has("yt_dlp"),
    yt_dlp_managed: has("yt_dlp"),
    ffmpeg: has("ffmpeg"),
    ffmpeg_managed: has("ffmpeg"),
    js_runtime: has("deno"),
    js_runtime_managed: has("deno"),
    can_install_tools: true,
    model_bytes: 950_000_000,
    model: has("model"),
    running: false,
  };
};

/** setup.ts `isSetUp`: "the tools are here, yt-dlp and ffmpeg, so the library shows". */
test("the library shows once yt-dlp and ffmpeg are here, without the speech model or Deno", () => {
  assert.equal(isSetUp(having("yt_dlp", "ffmpeg")), true);
  assert.equal(isSetUp(having("ffmpeg", "model", "deno")), false);
  assert.equal(isSetUp(having("yt_dlp", "model", "deno")), false);
});

/** setup.ts `moreToCome`: "either can be here without the other, as each may fail or be canceled alone". */
test("what's missing of the speech model and Deno is asked for behind the library, though the other is here", () => {
  assert.equal(moreToCome(having("yt_dlp", "ffmpeg")), true);
  assert.equal(moreToCome(having("yt_dlp", "ffmpeg", "deno")), true, "the speech model is missing");
  assert.equal(moreToCome(having("yt_dlp", "ffmpeg", "model")), true, "Deno is missing");
  assert.equal(moreToCome(having("yt_dlp", "ffmpeg", "model", "deno")), false);
});

/** App.svelte `ready`: setup shows till then, and downloads Deno itself. */
test("nothing is asked for behind the library while setup is still to be done", () => {
  assert.equal(moreToCome(having()), false);
  assert.equal(moreToCome(having("yt_dlp")), false);
});
