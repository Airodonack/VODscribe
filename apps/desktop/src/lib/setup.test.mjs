// What there is still to download (setup.ts): node --test apps/desktop/src/lib/setup.test.mjs
// That Deno comes behind the library, and the speech model only once a
// transcription is asked for, is desktop setup/tests/deno.rs's and
// speech_model/tests.rs's.
import assert from "node:assert/strict";
import { test } from "node:test";
import { isSetUp } from "./setup.ts";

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
    running: false,
  };
};

/** setup.ts `isSetUp`: "the tools are here, yt-dlp and ffmpeg, so the library shows". */
test("the library shows once yt-dlp and ffmpeg are here, without Deno", () => {
  assert.equal(isSetUp(having("yt_dlp", "ffmpeg")), true);
  assert.equal(isSetUp(having("ffmpeg", "deno")), false);
  assert.equal(isSetUp(having("yt_dlp", "deno")), false);
});
