// What the transcript view's header (TranscriptHead.svelte) says of a VOD's
// chat replay, and when it offers to ask for it again, rendered as text with
// the app faked:
// node --test apps/desktop/src/lib/chatReplay.test.mjs
import assert from "node:assert/strict";
import { register } from "node:module";
import { test } from "node:test";

// The header's imports, faked but for platform.ts.
const none = `export default function None() {}`;
const fakes = {
  "./api": `export const api = {};`,
  "./annotated": `export const castDetail = () => "", isVoice = () => false, speakerColor = () => "";`,
  "./streamers.svelte": `export const showCard = () => {};`,
  "./cuts.svelte": `export const cuts = { vodId: null, now: 0 };`,
  "./castNames": `export const displayName = () => "";`,
  "./resting": `export const restOver = () => {};`,
  "./Popover.svelte": none,
  "./CastDisc.svelte": none,
  "./Icon.svelte": none,
  "./Spinner.svelte": none,
  "./Timeline.svelte": none,
};
const hooks = `
import { readFile } from "node:fs/promises";
import { compile } from ${JSON.stringify(import.meta.resolve("svelte/compiler"))};
const fakes = ${JSON.stringify(fakes)};
const head = (url) => url?.endsWith("/TranscriptHead.svelte");
export async function resolve(specifier, context, next) {
  if (head(context.parentURL) && specifier === "./platform") return next("./platform.ts", context);
  if (head(context.parentURL) && fakes[specifier])
    return { url: "data:text/javascript," + encodeURIComponent(fakes[specifier]), shortCircuit: true };
  return next(specifier, context);
}
export async function load(url, context, next) {
  if (!head(url)) return next(url, context);
  const { js } = compile(await readFile(new URL(url), "utf8"), { filename: url, generate: "server" });
  return { format: "module", source: js.code, shortCircuit: true };
}`;
register("data:text/javascript," + encodeURIComponent(hooks), import.meta.url);

const { render } = await import("svelte/server");
const { default: TranscriptHead } = await import("./TranscriptHead.svelte");

/** When the VODs here were added: 2026-09-29, noon UTC. */
const ADDED = Date.UTC(2026, 8, 29, 12) / 1000;

/** What the header says of `vod`'s chat, as text, its spaces made single.
 *  @param {object} vod @param {string | null} [chatError] What went wrong with it since. */
function said(vod, chatError = null) {
  const props = {
    vod: { id: 1, status: "done", platform: "youtube", platform_id: "noa29qsTc4g", added_at: ADDED, ...vod },
    timelineVod: null,
    lineCount: 0,
    chatCount: 0,
    chatProgress: null,
    chatError,
    hasChat: true,
    showChat: false,
    noChat: false,
    ontoggle: () => {},
    emotes: new Map(),
    counts: new Map(),
    eventCounts: new Map(),
    height: 0,
  };
  return render(/** @type {any} */ (TranscriptHead), { props })
    .body.replace(/<[^>]*>/g, "")
    .replace(/\s+/g, " ")
    .trim();
}

test("a chat that failed says why and offers to try again", () => {
  assert.match(
    said({ chat: "failed", chat_error: "Twitch wouldn't give the chat: service error" }),
    /Couldn't fetch chat: service error Try again/,
  );
});

test("Try again that was refused says so, whatever is said of the chat", () => {
  const refused = "Couldn't try again: database or disk is full";
  const failed = { chat: "failed", chat_error: "fetch chat: service error" };
  const none = { chat: "none", started_at: "2026-09-28T21:30:05Z" };
  for (const vod of [failed, none])
    assert.match(said(vod, refused), /^Transcript Couldn't try again: database or disk is full Try again/);
});

test("no chat replay yet, for a stream added soon after it, can be asked for again", () => {
  const clip = { platform: "twitch", platform_id: "CoweringRudeDiamond" };
  for (const vod of [
    // A YouTube livestream, which has a start, added the day it ended.
    { started_at: "2026-09-28T21:30:05Z", published: "2026-09-28" },
    // A Twitch clip added the day it was made.
    { ...clip, started_at: null, published: "2026-09-29" },
    // And a Kick one.
    { platform: "kick", platform_id: "clip_01J8", started_at: null, published: "2026-09-29" },
  ])
    assert.match(said({ chat: "none", ...vod }), /No chat replay Try again/, JSON.stringify(vod));
  for (const vod of [
    // Livestreams and clips of long ago, whose replay is gone or never was.
    { started_at: "2026-09-01T21:30:05Z", published: "2026-09-01" },
    { ...clip, started_at: null, published: "2026-09-01" },
    // A Kick VOD, whose chat is there from the start.
    { platform: "kick", platform_id: "01a169a1", started_at: null, published: "2026-09-29" },
    // An uploaded video, which has none.
    { started_at: null, published: "2026-09-29" },
    // The demo's, added at no time.
    { added_at: 0, started_at: "2026-09-28T21:30:05Z", published: "2026-09-28" },
  ]) {
    const text = said({ chat: "none", ...vod });
    assert.match(text, /No chat replay/);
    assert.doesNotMatch(text, /Try again/, JSON.stringify(vod));
  }
});
