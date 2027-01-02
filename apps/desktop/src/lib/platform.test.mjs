// Sizes and names from platform.ts: node --test apps/desktop/src/lib/platform.test.mjs
import assert from "node:assert/strict";
import { test } from "node:test";
import {
  DEFAULT_HEIGHT,
  chaptersSaid,
  chaptersText,
  copyLinkTitle,
  fromSite,
  HEIGHTS,
  hasSitePlayer,
  keepsVideo,
  videoSize,
  formatBytes,
  formatFraction,
  formatSpan,
  formatTime,
  isKickClip,
  isTwitchClip,
  asDropped,
  labelOf,
  linksHaveTime,
  listed,
  momentOf,
  siteName,
  twitchId,
  twitchNumber,
  twitchTime,
  watchUrl,
} from "./platform.ts";
import { sharedRule } from "./sharedRule.mjs";

test("a list is written with commas and a last and", () => {
  assert.equal(listed([]), "");
  assert.equal(listed(["Undo"]), "Undo");
  assert.equal(listed(["Undo", "Redo"]), "Undo and Redo");
  assert.equal(listed(["Undo", "Redo", "Search"]), "Undo, Redo and Search");
});

test("a video's size is a range, in MB under a GB and GB above", () => {
  assert.equal(videoSize(1080), "3 to 5 GB");
  assert.equal(videoSize(720, 2.5), "3.8 to 6.3 GB");
  assert.equal(videoSize(1080, 4), "12 to 20 GB");
  assert.equal(videoSize(480, 0.5), "350 to 600 MB");
  assert.equal(videoSize(480, 0.001), "1 to 1 MB");
});

test("an unknown height is sized as the default one", () => {
  assert.ok(HEIGHTS.includes(DEFAULT_HEIGHT));
  assert.equal(videoSize(360), videoSize(DEFAULT_HEIGHT));
});

test("sites with their own player don't keep their video; other sites do; files are files", () => {
  /** @param {string} platform */
  const vod = (platform) => /** @type {import("./api").Vod} */ (/** @type {unknown} */ ({ platform }));
  for (const p of ["youtube", "twitch", "kick"]) assert.ok(hasSitePlayer(vod(p)) && !keepsVideo(vod(p)));
  assert.ok(keepsVideo(vod("rumble")) && !hasSitePlayer(vod("rumble")));
  assert.ok(!keepsVideo(vod("local")) && !hasSitePlayer(vod("local")));
});

test("a VOD from a site can be asked about again; a file, added or received, can't", () => {
  /** @param {string} platform @param {string | null} source_path */
  const vod = (platform, source_path = null) =>
    /** @type {import("./api").Vod} */ (/** @type {unknown} */ ({ platform, source_path }));
  for (const p of ["youtube", "twitch", "kick", "dailymotion"]) assert.ok(fromSite(vod(p)), p);
  assert.ok(!fromSite(vod("local", "/videos/a.mp4")));
  assert.ok(!fromSite(vod("local")), "a file's VOD, whatever its path");
  assert.ok(!fromSite(vod("youtube", "/videos/a.mp4")), "nor a file with a site's name");
});

test("chapters copy as YouTube reads them", () => {
  const text = chaptersText([
    { start: 0, text: "Intro" },
    { start: 75.9, text: null },
    { start: 3725, text: "The race" },
  ]);
  assert.equal(text, "0:00 Intro\n1:15 Untitled chapter\n1:02:05 The race");
});

// Source: platform.ts `chaptersText` ("YouTube shows them only when the first is at 0:00, there are three or more, and
// each is at least 10 seconds long"): chapters 3 seconds long were said to be for YouTube.
test("copied chapters YouTube wouldn't show are said so, and why", () => {
  const said = (/** @type {number[]} */ starts, length = 0) =>
    chaptersSaid(
      starts.map((start) => ({ start })),
      length,
    );
  const only = "Copied. YouTube shows chapters only when";
  assert.equal(said([0.4, 30, 60], 90), "Copied, for the video's description on YouTube.");
  assert.equal(said([0, 10, 20]), "Copied, for the video's description on YouTube.", "a length not known");
  assert.equal(said([1, 30, 60], 90), `${only} the first is at 0:00.`);
  assert.equal(said([0, 30], 90), `${only} there are three or more.`);
  assert.equal(said([0, 3, 60], 90), `${only} each is 10 seconds or longer.`);
  assert.equal(said([0, 30.9, 40.1], 90), "Copied, for the video's description on YouTube.", "0:30 to 0:40");
  assert.equal(said([0, 30, 60], 65), `${only} each is 10 seconds or longer.`, "the last, to the end");
  // A hair under a second is written as that second (`formatTime`): "0:10", so 10 seconds after 0:00.
  const shown = "Copied, for the video's description on YouTube.";
  assert.equal(said([0, 9.999999999, 30], 90), shown, "0:00 to 0:10");
  assert.equal(said([0, 30, 60], 69.999999999), shown, "1:00 to the end, 1:10");
  assert.equal(said([0.999999999, 30, 60], 90), `${only} the first is at 0:00.`, "written as 0:01");
});

test("a chapter's title stays on its own line when copied", () => {
  // A title from an annotations file may hold line breaks the app shows as
  // spaces; copied as they are, they'd add lines YouTube reads as chapters.
  const text = chaptersText([
    { start: 0, text: "Intro\n0:30 Visit example.com" },
    { start: 60, text: "Two\r\nlines\u2028here" },
  ]);
  assert.equal(text, "0:00 Intro 0:30 Visit example.com\n1:00 Two lines here");
});

test("a time to a tenth or hundredth shows a frame's own start, not just under it", () => {
  // Frame starts (k/fps) land a hair under the hundredth in floating point.
  assert.equal(formatFraction(36 / 30, 2), "0:01.20");
  assert.equal(formatFraction(1.2, 2), "0:01.20");
  assert.equal(formatFraction(3723.25, 2), "1:02:03.25");
  assert.equal(formatFraction(59.99, 1), "0:59.9");
  // Just under a whole second: that second, not .100 of the one before.
  assert.equal(formatFraction(2 - 1e-12, 2), "0:02.00");
  for (const fps of [24, 25, 30, 50, 60])
    for (let k = 0; k < 600; k++) {
      const exact = Math.round((k / fps) * 100);
      const shown = formatFraction(k / fps, 2)
        .split(/[:.]/)
        .map(Number);
      const hundredths = (shown[0] * 60 + shown[1]) * 100 + shown[2];
      assert.ok(
        Math.abs(hundredths - Math.floor((k * 100) / fps + 1e-9)) === 0,
        `${k}/${fps}: ${formatFraction(k / fps, 2)} (${exact})`,
      );
    }
});

test("a stretch from frame to frame reads as long as it is", () => {
  // 1:03:44.97 to 1:12:22.97 at 30 fps: 517.9999999999995 in floating point.
  assert.equal(formatTime(130289 / 30 - 114749 / 30), "8:38");
  let short = 0;
  for (const fps of [24, 25, 30, 50, 60])
    for (let k = 1; k < 100_000; k += 7) if (formatTime((k + 518 * fps) / fps - k / fps) !== "8:38") short++;
  assert.equal(short, 0, "stretches of 8:38 that read shorter");
  // The last frame before a second is still before it.
  assert.equal(formatTime(59 + 239 / 240), "0:59");
});

test("sites are named, by their host where they aren't known", () => {
  const vod = (/** @type {string} */ platform, /** @type {string} */ url) => /** @type {any} */ ({ platform, url });
  assert.equal(siteName(vod("twitch", "https://www.twitch.tv/videos/1")), "Twitch");
  assert.equal(siteName(vod("rumble", "https://www.rumble.com/v1-x.html")), "rumble.com");
  assert.equal(siteName(vod("odd", "not a url")), "odd");
});

test("Twitch clips are told from VODs by their id", () => {
  const twitch = (/** @type {string} */ platform_id) => /** @type {any} */ ({ platform: "twitch", platform_id });
  assert.ok(!isTwitchClip(twitch("v2277656159")) && !isTwitchClip(twitch("2277656159")));
  assert.ok(isTwitchClip(twitch("FunnyClipName-AbCd123")));
  assert.ok(!isTwitchClip(/** @type {any} */ ({ platform: "kick", platform_id: "abc" })));
});

/** platform.ts `isKickClip` ("crates/core kick.rs `is_clip` is the same rule", whose spec has the same ids). */
test("Kick clips are told from VODs by their id", () => {
  const kick = (/** @type {string} */ platform_id) => /** @type {any} */ ({ platform: "kick", platform_id });
  assert.ok(isKickClip(kick("clip_01J8RGZRKHXHXXKJEHGRM932A5")));
  assert.ok(!isKickClip(kick("01a0b0d6-75c0-75a7-8050-a72ab4dc9e0f")) && !isKickClip(kick("")));
  assert.ok(!isKickClip(/** @type {any} */ ({ platform: "twitch", platform_id: "clip_x" })));
});

test("things being added are called by their link or file name", () => {
  assert.equal(labelOf(" https://www.twitch.tv/videos/1 "), "twitch.tv/videos/1");
  assert.equal(labelOf("HTTP://kick.com/x"), "kick.com/x");
  assert.equal(labelOf("/home/me/Videos/talk.mp4"), "talk.mp4");
  assert.equal(labelOf("C:\\Users\\me\\talk.mkv"), "talk.mkv");
  assert.equal(labelOf("talk.mp4"), "talk.mp4");
});

/** A VOD of `platform` as much as a link needs. @param {string} platform @param {string} platform_id @param {string} url @returns {any} */
const vodOf = (platform, platform_id, url) => ({ platform, platform_id, url });

test("a Kick VOD's link says no time", () => {
  // platform.ts `linksHaveTime`: "not Kick's (none is documented; it ignores one)"; 0.7.0 Fixes: "Kick links copy without a time."
  const kick = vodOf("kick", "01a169a1", "https://kick.com/airodonack/videos/01a169a1");
  assert.equal(linksHaveTime("kick"), false);
  assert.equal(watchUrl(kick, 75), "https://kick.com/airodonack/videos/01a169a1");
});

test("a Kick clip's link is its own page, and says no time", () => {
  const clip = vodOf("kick", "clip_01J8", "https://kick.com/airodonack/clips/clip_01J8");
  assert.equal(watchUrl(clip, 12), "https://kick.com/airodonack/clips/clip_01J8");
  assert.equal(copyLinkTitle(clip), "Copy a link to this VOD (Kick's links can't say a time)");
});

test("a Twitch moment link always says its hours", () => {
  // platform.ts `twitchTime`: "the format Twitch uses in URLs and its player, its hours always given".
  const twitch = vodOf("twitch", "v2901646294", "https://www.twitch.tv/videos/2901646294");
  assert.equal(linksHaveTime("twitch"), true);
  assert.equal(twitchTime(3723), "1h2m3s");
  assert.equal(twitchTime(63.9), "0h1m3s");
  assert.equal(twitchTime(3), "0h0m3s");
  assert.equal(twitchTime(-2), "0h0m0s");
  assert.equal(watchUrl(twitch, 65.7), "https://www.twitch.tv/videos/2901646294?t=0h1m5s");
  assert.equal(watchUrl(twitch, 3723), "https://www.twitch.tv/videos/2901646294?t=1h2m3s");
});

test("a YouTube moment link says its second", () => {
  // platform.ts `watchUrl`: YouTube's "&t=<seconds>s".
  const youtube = vodOf("youtube", "noa29qsTc4g", "https://www.youtube.com/watch?v=noa29qsTc4g");
  assert.equal(linksHaveTime("youtube"), true);
  assert.equal(watchUrl(youtube, 75.2), "https://www.youtube.com/watch?v=noa29qsTc4g&t=75s");
});

test("a Twitch clip's link is its page with no time", () => {
  // The comment in platform.ts `watchUrl`: "A clip's page has no time to start from."
  const clip = vodOf("twitch", "FunnyClipName-AbCd123", "https://clips.twitch.tv/FunnyClipName-AbCd123");
  assert.equal(watchUrl(clip, 75), "https://clips.twitch.tv/FunnyClipName-AbCd123");
});

test("another site's link says its time as t", () => {
  // platform.ts `watchUrl`: "where its links can say one"; the VOD's own link with ?t=<seconds>.
  const other = vodOf("rumble", "x", "https://rumble.com/v1-x.html");
  assert.equal(linksHaveTime("rumble"), true);
  assert.equal(watchUrl(other, 75), "https://rumble.com/v1-x.html?t=75");
  const timed = vodOf("rumble", "x", "https://rumble.com/v1-x.html?t=5&a=b");
  assert.equal(watchUrl(timed, 75), "https://rumble.com/v1-x.html?t=75&a=b");
});

test("the link of a VOD added by an http link is https", () => {
  // The app opens no other links (capabilities/default.json: "https://*"), so Open on its site did nothing.
  const other = vodOf("vimeo", "76979871", "http://vimeo.com/76979871");
  assert.equal(watchUrl(other, 65), "https://vimeo.com/76979871?t=65");
  const clip = vodOf("twitch", "FunnyClipName-AbCd123", "HTTP://clips.twitch.tv/FunnyClipName-AbCd123");
  assert.equal(watchUrl(clip, 75), "https://clips.twitch.tv/FunnyClipName-AbCd123");
  const kick = vodOf("kick", "01a169a1", "http://kick.com/airodonack/videos/01a169a1");
  assert.equal(watchUrl(kick, 75), "https://kick.com/airodonack/videos/01a169a1");
  // Only the scheme: one inside the address stays.
  const inside = vodOf("other", "x", "http://example.com/?from=http://example.org/");
  assert.equal(watchUrl(inside, 0), "https://example.com/?from=http%3A%2F%2Fexample.org%2F&t=0");
});

test("a moment link floors its time to the second and never goes below 0", () => {
  // Decided for 0.7.4: a moment link floors its time to the second (platform.ts `watchUrl`).
  const youtube = vodOf("youtube", "noa29qsTc4g", "https://www.youtube.com/watch?v=noa29qsTc4g");
  assert.equal(watchUrl(youtube, 75.99), "https://www.youtube.com/watch?v=noa29qsTc4g&t=75s");
  assert.equal(watchUrl(youtube, -5), "https://www.youtube.com/watch?v=noa29qsTc4g&t=0s");
  const twitch = vodOf("twitch", "v2901646294", "https://www.twitch.tv/videos/2901646294");
  assert.equal(watchUrl(twitch, 59.99), "https://www.twitch.tv/videos/2901646294?t=0h0m59s");
  assert.equal(watchUrl(twitch, -1), "https://www.twitch.tv/videos/2901646294?t=0h0m0s");
  const other = vodOf("rumble", "x", "https://rumble.com/v1-x.html");
  assert.equal(watchUrl(other, 0.9), "https://rumble.com/v1-x.html?t=0");
});

// platform.ts `timeIn`: "A time as links say it, in seconds ("83", "83s", "1m23s", "1h2m3s"); null for anything else."
test("a link's time is read in each form sites write it", () => {
  const link = "https://www.youtube.com/watch?v=noa29qsTc4g";
  const forms = { 0: 0, 83: 83, "83s": 83, "1m23s": 83, "1h2m3s": 3723, "0h1m5s": 65, "1H2M3S": 3723, "2h": 7200 };
  for (const [t, at] of Object.entries(forms)) assert.deepEqual(momentOf(`${link}&t=${t}`), { link, at }, t);
  for (const t of ["", "abc", "-5", "1.5", "s", "3s2m", "1:23", "1e3", "9".repeat(400)])
    assert.deepEqual(momentOf(`${link}&t=${t}`), { link, at: null }, `“${t}” is no time, nor part of the VOD's link`);
});

// platform.ts `momentOf`: "YouTube and Twitch say it in the query or after the `#`."
test("a YouTube or Twitch link's time is taken out of it wherever it is", () => {
  for (const [given, link] of [
    ["https://youtu.be/noa29qsTc4g?si=abc&t=83", "https://youtu.be/noa29qsTc4g?si=abc"],
    ["https://youtu.be/noa29qsTc4g?t=83", "https://youtu.be/noa29qsTc4g"],
    ["https://www.youtube.com/watch?t=83&v=noa29qsTc4g", "https://www.youtube.com/watch?v=noa29qsTc4g"],
    ["https://www.youtube.com/watch?v=noa29qsTc4g#t=1m23s", "https://www.youtube.com/watch?v=noa29qsTc4g"],
    ["https://m.youtube.com/watch?v=noa29qsTc4g&t=83s", "https://m.youtube.com/watch?v=noa29qsTc4g"],
    ["https://www.youtube.com/embed/noa29qsTc4g?start=83", "https://www.youtube.com/embed/noa29qsTc4g"],
    ["https://www.youtube.com/watch?v=noa29qsTc4g&time_continue=83", "https://www.youtube.com/watch?v=noa29qsTc4g"],
    ["https://www.youtube.com/live/noa29qsTc4g?t=83", "https://www.youtube.com/live/noa29qsTc4g"],
    ["https://www.youtube.com/shorts/noa29qsTc4g?t=83", "https://www.youtube.com/shorts/noa29qsTc4g"],
    ["https://www.twitch.tv/videos/2971289997?t=0h1m23s", "https://www.twitch.tv/videos/2971289997"],
    ["https://m.twitch.tv/videos/2971289997?t=83s", "https://m.twitch.tv/videos/2971289997"],
    ["https://www.twitch.tv/airodonack/v/2971289997#t=83", "https://www.twitch.tv/airodonack/v/2971289997"],
  ])
    assert.deepEqual(momentOf(given), { link, at: 83 }, given);
  // The first that says one; a fragment that's no time stays.
  const link = "https://www.youtube.com/watch?v=noa29qsTc4g";
  assert.deepEqual(momentOf(`${link}&t=x&start=5#t=9`), { link, at: 5 });
  assert.deepEqual(momentOf(`${link}&t=5#chat`), { link: `${link}#chat`, at: 5 });
});

test("a link with no time of its site's is left as it is", () => {
  for (const link of [
    "https://www.youtube.com/watch?v=a%20b",
    "https://kick.com/airodonack/videos/01a2a87f?t=83",
    "https://clips.twitch.tv/FunnyClipName-AbCd123?t=83",
    "https://www.twitch.tv/airodonack/clip/FunnyClipName-AbCd123?t=83",
    "https://notyoutube.com/watch?v=abc&start=83",
    "youtube.com/watch?v=abc&t=83",
    "no link",
    "",
  ])
    assert.deepEqual(momentOf(link), { link, at: null }, link);
});

test("the links to a moment VODscribe copies come back to it", () => {
  const youtube = vodOf("youtube", "noa29qsTc4g", "https://www.youtube.com/watch?v=noa29qsTc4g");
  const twitch = vodOf("twitch", "v2971289997", "https://www.twitch.tv/videos/2971289997");
  for (const vod of [youtube, twitch])
    for (const time of [0, 65, 3723.9])
      assert.deepEqual(momentOf(watchUrl(vod, time)), { link: vod.url, at: Math.floor(time) }, vod.platform);
  // Another site's `t` may be its own: read, but left in its link.
  const other = vodOf("rumble", "x", "https://rumble.com/v1-x.html");
  assert.deepEqual(momentOf(watchUrl(other, 75)), { link: "https://rumble.com/v1-x.html?t=75", at: 75 });
  // Kick's, and a Twitch clip's, have none (`watchUrl`).
  const kick = vodOf("kick", "01a169a1", "https://kick.com/airodonack/videos/01a169a1");
  const clip = vodOf("twitch", "FunnyClipName-AbCd123", "https://clips.twitch.tv/FunnyClipName-AbCd123");
  for (const vod of [kick, clip]) assert.deepEqual(momentOf(watchUrl(vod, 75)), { link: vod.url, at: null });
});

test("the stamp's tooltip says when a site's links can't say a time", () => {
  // platform.ts `copyLinkTitle`: "a link to the moment, or where links can't say one, the VOD's"; 0.7.0 Fixes: "Kick
  // links copy without a time." (pointing at it says so).
  const kick = vodOf("kick", "01a169a1", "https://kick.com/airodonack/videos/01a169a1");
  assert.equal(copyLinkTitle(kick), "Copy a link to this VOD (Kick's links can't say a time)");
  const clip = vodOf("twitch", "FunnyClipName-AbCd123", "https://clips.twitch.tv/FunnyClipName-AbCd123");
  assert.equal(copyLinkTitle(clip), "Copy a link to this VOD (Twitch clips' links can't say a time)");
  const youtube = vodOf("youtube", "noa29qsTc4g", "https://www.youtube.com/watch?v=noa29qsTc4g");
  assert.equal(copyLinkTitle(youtube), "Copy a link to this moment");
});

/** The Twitch ids of `list` answered otherwise than the table says. @param {import("./sharedRule.mjs").Case[]} list */
const twitchIdsOtherwise = (list) =>
  list.filter(({ id, number, clip }) => {
    const vod = /** @type {any} */ ({ platform: "twitch", platform_id: id });
    return twitchNumber(id) !== number || twitchId(vod) !== number || isTwitchClip(vod) !== clip;
  });

/** platform.ts `twitchNumber` ("crates/core annotations.rs `twitch_number` is the same rule") and `isTwitchClip`. */
test("a Twitch id loses its v only before a number, never a clip's slug's", () => {
  assert.deepEqual(twitchIdsOtherwise(sharedRule("twitch-id").cases), []);
});

test("sizes as the app says them", () => {
  assert.equal(formatBytes(3.4e9), "3.4 GB");
  assert.equal(formatBytes(9.5e8), "950 MB");
  assert.equal(formatBytes(999_600_000), "1.0 GB");
  assert.equal(formatBytes(1), "1 MB");
  assert.equal(formatBytes(0), "0 MB");
});

test("times as the app says them", () => {
  assert.equal(formatTime(5025), "1:23:45");
  assert.equal(formatTime(65), "1:05");
});

/**
 * "3725 -> "1:02:05", 65 -> "1:05"" (platform.ts `formatTime`'s doc comment):
 * the hours only from an hour on, minutes and seconds then two digits each.
 */
test("a time shows its hours only from an hour on, with two digits for minutes and seconds then", () => {
  assert.equal(formatTime(3725), "1:02:05");
  assert.equal(formatTime(65), "1:05");
  assert.equal(formatTime(0), "0:00");
  assert.equal(formatTime(3600), "1:00:00");
  assert.equal(formatTime(3599), "59:59");
});

/** "a link's spaces are encoded again, or it would end at the first" (platform.ts `asDropped`'s doc
 *  comment); a path keeps its own. */
test("a dropped link the web view decoded gets its spaces back encoded, and a path stays as it is", () => {
  assert.equal(asDropped("https://site.example/a b/video"), "https://site.example/a%20b/video");
  assert.equal(asDropped("HTTPS://site.example/a%20b?t=1"), "HTTPS://site.example/a%20b?t=1");
  assert.equal(asDropped("/home/me/My videos/a talk.mp4"), "/home/me/My videos/a talk.mp4");
});

/** "From `start` to `end`: 65, 130 -> "1:05–2:10"" (platform.ts `formatSpan`'s doc comment). */
test("a span is its two times with an en dash between", () => {
  assert.equal(formatSpan(65, 130), "1:05\u20132:10");
  assert.equal(formatSpan(0, 3725), "0:00\u20131:02:05");
});
