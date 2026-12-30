// Makes library-0.7.3.sqlite, settings-0.7.3.json, layers-0.7.3.json (the
// timeline's) and shown-0.7.3.json: a library as 0.7.3 leaves it, with every
// kind of row it keeps, for scenarios/upgrade-0.7.3.mjs, and what 0.7.3
// itself shows of it, which the version after must too (shown.mjs). It drives
// the released 0.7.3 (the .deb's app, through WebDriver: see run.mjs), so
// each row is 0.7.3's own.
//
// 0.7.3 opens 0.5.2's library first (library-0.5.2-dev.sqlite), as a user's
// was upgraded: the sites' VODs with their chat and lines, clips, and edits
// with stretches struck out, which 0.7.3 can't make any more. Then it makes,
// in turn:
//
//   - a YouTube VOD added by its link, its chat fetched, and its VODscription:
//     chapters with icons, highlights with who's in them, the cast. One of
//     its marks moved and one deleted, as the user's;
//   - another, its transcription paused with its audio downloaded;
//   - a Dailymotion VOD with its video kept;
//   - files: ten minutes of speech with two stretches of it transcribed, a
//     minute's video, and one received from another app's drag;
//   - clips: one renamed, one shown in its folder (so other apps may have its
//     file), one deleted, one cut;
//   - an edit of two VODs, a stretch taken out of it, with a chapter, a clip
//     on its bar, rendered; and one of a highlight and of three VODs taken out
//     of the library since: one's piece kept as a video of its own, one gone
//     with its video (a hole) and one only unlisted;
//   - the settings, the library's order and the timeline, all changed.
//
// yt-dlp is a stand-in, and the VODscription is served here: nothing is
// asked of the network.
//
//   node tests/e2e/fixtures/make-0.7.3-library.mjs <0.7.3's app>
//
// On Linux with an X display (the received file is dragged with the system's
// pointer), the app's data in a folder of its own (XDG_DATA_HOME). The
// folders are placeholders in the library: {FIXTURES}, {MADE} (where
// lib/fixtures.mjs makes its files) and {DATA} (the app's data folder).

import {
  chmodSync,
  copyFileSync,
  existsSync,
  mkdirSync,
  readFileSync,
  renameSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import path from "node:path";
import { DatabaseSync } from "node:sqlite";
import { fileURLToPath } from "node:url";

import { App, MINUTE, until } from "../lib/app.mjs";
import * as archives from "../lib/archives.mjs";
import { dataDirs, libraryPath, oldLibrary, putBackYtDlp, resetData, YT_DLP_STAND_IN } from "../lib/data.mjs";
import { webdriver } from "../lib/drivers.mjs";
import { serveFiles, startFileHost } from "../lib/fileHost.mjs";
import { LANDED, landedTwice, longSpeech, minute, videos } from "../lib/fixtures.mjs";
import { keepLibrary } from "../lib/keepLibrary.mjs";
import * as os from "../lib/os.mjs";
import { linkTo } from "../lib/siteVod.mjs";
import { dragOntoLibrary } from "../scenarios/drop-virtual.mjs";
import { shown } from "./shown.mjs";

const VERSION = "0.7.3";
/** Its library's format. */
const FORMAT = 43;
/** The library it opens first. */
const BEFORE = "0.5.2-dev";

const here = path.dirname(fileURLToPath(import.meta.url));
const app = process.argv[2];
if (!app) {
  console.error("usage: node tests/e2e/fixtures/make-0.7.3-library.mjs <0.7.3's app>");
  process.exit(2);
}
const log = (what) => console.log(what);
const out = process.env.E2E_OUT ?? path.join(here, "..", "out");
const made = path.join(out, "fixtures");
const cannot = os.unavailable() ?? archives.noStandIn();
if (cannot) throw new Error(`the received file can't be dragged here: ${cannot}`);

const DESCRIBED = "marlowes-minute";
const HEARD = "marlowes-ten-minutes";
const SEEN = "marlowes-video";
const LOST = "marlowes-lost-video";
/** The VODs added by their links, by id: YouTube's have their sound to download, Dailymotion's a video. */
const SITE_VODS = {
  [DESCRIBED]: { site: "youtube", title: "A minute with Marlowe", duration: 60 },
  [HEARD]: { site: "youtube", title: "Ten minutes with Marlowe", duration: 600 },
  [SEEN]: { site: "dailymotion", title: "Marlowe on video", duration: 60 },
  [LOST]: { site: "dailymotion", title: "Marlowe, lost", duration: 60 },
};

/** DESCRIBED's chat, as yt-dlp saves YouTube's: messages, a tip and a new member. */
const CHAT = [
  [2, "@ada", { liveChatTextMessageRenderer: { message: { runs: [{ text: "hello from the harbour" }] } } }],
  [
    9,
    "@brigid",
    {
      liveChatPaidMessageRenderer: {
        purchaseAmountText: { simpleText: "$5.00" },
        message: { runs: [{ text: "for the lamp" }] },
      },
    },
  ],
  [
    21,
    "@cormac",
    { liveChatMembershipItemRenderer: { headerSubtext: { runs: [{ text: "Welcome to Marlowe's crew!" }] } } },
  ],
  [34, "@ada", { liveChatTextMessageRenderer: { message: { runs: [{ text: "that was close" }] } } }],
]
  .map(([time, author, item]) => {
    const [[kind, renderer]] = Object.entries(item);
    // Streamed from 18:00 UTC on 1 October 2026.
    const sent = String((Date.UTC(2026, 9, 1, 18) / 1000 + time) * 1e6);
    const message = { authorName: { simpleText: author }, timestampUsec: sent, ...renderer };
    const actions = [{ addChatItemAction: { item: { [kind]: message } } }];
    return JSON.stringify({ replayChatItemAction: { videoOffsetTimeMsec: String(time * 1000), actions } });
  })
  .join("\n");

/** A yt-dlp that knows SITE_VODS: their details, DESCRIBED's chat, and a file for each kind of download. */
const STAND_IN = `#!/bin/sh
# The e2e tests' ${YT_DLP_STAND_IN} (tests/e2e/fixtures/make-0.7.3-library.mjs).
json=0; subs=0; out=""; info=""; link=""
while [ $# -gt 0 ]; do
  case "$1" in
    -J) json=1 ;;
    --write-subs) subs=1 ;;
    --load-info-json) info="$2"; shift ;;
    -o) out="$2"; shift ;;
    *) link="$1" ;;
  esac
  shift
done
id="\${link##*/}"; id="\${id#watch?v=}"
if [ "$subs" = 1 ]; then
  [ "$id" = "${DESCRIBED}" ] && cp "$0.chat" "$out.live_chat.json"
  exit 0
fi
if [ "$json" = 1 ]; then
  [ -e "$0.$id.json" ] || { echo "ERROR: [generic] $id: Video unavailable" >&2; exit 1; }
  exec cat "$0.$id.json"
fi
[ -n "$info" ] || exit 1
case "$(cat "$info")" in *Dailymotion*) kind=mp4 ;; *) kind=mp3 ;; esac
file="\${out%.%(ext)s}.$kind"
cp "$0.$kind" "$file" && echo "[vodscribe-file]$file"
`;

const details = (id, { site, title, duration }) => ({
  id,
  title,
  duration,
  channel: "Marlowe",
  upload_date: "20261001",
  ...(site === "youtube"
    ? {
        extractor_key: "Youtube",
        webpage_url: `https://www.youtube.com/watch?v=${id}`,
        uploader_id: "@marlowe",
        uploader_url: "https://www.youtube.com/@marlowe",
      }
    : {
        extractor_key: "Dailymotion",
        webpage_url: `https://www.dailymotion.com/video/${id}`,
        channel_url: "https://www.dailymotion.com/marlowe",
      }),
});

const ytDlp = path.join(dataDirs().at(-1), "bin", "yt-dlp");

/** Puts the stand-in, with what it answers beside it, where the app looks for yt-dlp; what undoes that. */
function putStandIn() {
  mkdirSync(path.dirname(ytDlp), { recursive: true });
  putBackYtDlp();
  // Moved aside, not written over: the tools may be links to a seed's.
  if (existsSync(ytDlp)) renameSync(ytDlp, `${ytDlp}.e2e-real`);
  const answers = {
    chat: CHAT,
    mp3: readFileSync(longSpeech(made)),
    mp4: readFileSync(minute(made)),
    ...Object.fromEntries(
      Object.entries(SITE_VODS).map(([id, vod]) => [`${id}.json`, JSON.stringify(details(id, vod))]),
    ),
  };
  for (const [name, answer] of Object.entries(answers)) writeFileSync(`${ytDlp}.${name}`, answer);
  writeFileSync(ytDlp, STAND_IN);
  chmodSync(ytDlp, 0o755);
  return () => {
    for (const name of Object.keys(answers)) rmSync(`${ytDlp}.${name}`, { force: true });
    putBackYtDlp();
  };
}

/** Starts the app and runs `fn(page)` on its library; then it quits. */
async function on(fn) {
  const driver = await webdriver(app);
  const page = new App(driver, log);
  try {
    await page.ready();
    await page.toLibrary();
    return await fn(page);
  } finally {
    await driver.close();
  }
}

/** Waits until `done(row)` is true of VOD `id`'s row, and returns it; an error it shows fails at once. */
const vodIs = (page, id, what, done) =>
  until(
    what,
    async () => {
      const vod = (await page.invoke("list_vods")).find((v) => v.id === id);
      if (vod?.status === "error") throw new Error(`${vod.title}: ${vod.error}`);
      return vod && done(vod) && vod;
    },
    15 * MINUTE,
    { every: 100 },
  );

/** Waits until each clip `command` lists is made, and returns them. */
const clipsMade = (page, command, args) =>
  until(
    "the clips made",
    async () => {
      const clips = await page.invoke(command, args);
      const failed = clips.find((c) => c.status === "error");
      if (failed) throw new Error(`clip ${failed.title}: ${failed.error}`);
      return clips.every((c) => c.status === "ready") && clips;
    },
    5 * MINUTE,
  );

/** Everything 0.7.3 adds to the library it opened. */
async function fill(page) {
  const invoke = (command, args) => page.invoke(command, args);

  // VODs by their links.
  const link = async (id) => (await invoke("add_vod", { url: linkTo(id) })).vod.id;
  const described = await link(DESCRIBED);
  await vodIs(page, described, "its chat", (v) => v.chat === "done");
  await invoke("fetch_annotations", { vodId: described });
  const marks = await invoke("list_marks", { vodId: described });
  const imported = (kind) => marks.filter((m) => m.kind === kind);
  if (imported("chapter").length < 3 || imported("highlight").length < 2)
    throw new Error(`the VODscription brought ${JSON.stringify(marks)}`);
  await invoke("move_mark", { id: imported("chapter")[1].id, time: 16 });
  await invoke("delete_mark", { id: imported("chapter")[2].id });
  await invoke("add_mark", { vodId: described, time: 50, kind: "highlight", text: "Mine" });
  log(`VOD ${described}: its chat and its VODscription`);

  const heard = await link(HEARD);
  await invoke("transcribe_stretch", { vodId: heard, start: 0, end: null });
  await until("its first lines", async () => (await invoke("transcript", { vodId: heard })).length > 0, 15 * MINUTE, {
    every: 100,
  });
  await invoke("pause_vod", { id: heard });
  await vodIs(page, heard, "it paused", (v) => v.status === "paused");
  log(`VOD ${heard}: paused, its audio here`);

  const [seen, lost] = [await link(SEEN), await link(LOST)];
  for (const id of [seen, lost]) {
    await invoke("keep_video", { id, height: 480 });
    await vodIs(page, id, "its video kept", (v) => v.media);
  }
  log(`VODs ${seen} and ${lost}: their videos kept`);

  // Files.
  const add = async (...files) => {
    const { vods, errors } = await invoke("add_files", { paths: files });
    if (errors.length) throw new Error(errors.join("; "));
    return vods.map((v) => v.id);
  };
  const { video } = videos(made);
  const [speech, picture, landed, twice] = await add(longSpeech(made), minute(made), video, landedTwice(made));
  const transcribe = async (id, start, end) => {
    await invoke("transcribe_stretch", { vodId: id, start, end });
    await vodIs(page, id, `${id} transcribed`, (v) => v.status === "done" || (v.status === "none" && !v.waiting));
  };
  await transcribe(speech, 0, 20);
  await transcribe(speech, 60, 80);
  await transcribe(landed, 0, null);
  await transcribe(twice, 0, null);
  for (const [time, kind, text] of [
    [0, "chapter", "Descent"],
    [5, "cut", null],
    [12, "highlight", "Again"],
  ])
    await invoke("add_mark", { vodId: speech, time, kind, text });
  log(`files ${[speech, picture, landed, twice].join(", ")}`);

  // The settings, before any clip is made with them.
  await invoke("set_settings", {
    settings: {
      ...(await invoke("get_settings")),
      theme: "dark",
      video_height: 480,
      clip_format: "mp4",
      clip_codec: "h265",
      clip_quality: "high",
      key_bindings: { "play.toggle": ["p"], "mark.highlight": ["h", "Shift+H"], "seek.back10": [] },
      show_keys: true,
      ask_for_annotations: false,
      load_cast_pictures: false,
      ask_before_downloading: false,
      suggest_mov_for_resolve: false,
      use_vodscription: "never",
    },
  });

  // Clips.
  await invoke("add_clips", {
    vodId: speech,
    ranges: [
      [0, 5],
      [6, 11],
      [12, 17],
      [18, 20],
    ],
  });
  await invoke("add_clips", { vodId: picture, ranges: [[10, 14]] });
  const [first, second, third, fourth] = await clipsMade(page, "list_clips", { vodId: speech });
  await clipsMade(page, "list_clips", { vodId: picture });
  await invoke("rename_clip", { id: first.id, title: "The landing" });
  // Its file is given out before the file manager is asked to show it: there may be none here.
  await invoke("show_clip", { id: second.id }).catch((e) => log(`not shown in a file manager: ${e.message}`));
  await invoke("delete_clip", { id: third.id });
  await invoke("cut_clips", { ids: [fourth.id] });
  log("clips made, one given out, one deleted, one cut");

  // An edit of two VODs.
  const both = (await invoke("create_edit")).id;
  await invoke("put_in_edit", {
    editId: both,
    bar: false,
    items: [
      { kind: "range", vodId: speech, start: 0, end: 10, title: "The landing" },
      { kind: "range", vodId: picture, start: 20, end: 30, title: "The picture" },
      { kind: "clip", id: first.id },
    ],
  });
  await invoke("remove_stretch", { id: both, from: 4, to: 6 });
  await invoke("rename_edit", { id: both, title: "Two VODs" });
  await invoke("add_edit_mark", { editId: both, time: 9, kind: "chapter", text: "The picture starts" });
  await invoke("add_edit_clip", { editId: both, from: 6, to: 11, shown: true });
  await clipsMade(page, "edit_clips", { id: both });
  await invoke("render_edit_now", { id: both });
  const edit = (id) => page.invoke("list_edits").then((edits) => edits.find((e) => e.id === id));
  await until(
    "the edit rendered",
    async () => {
      const { status, error } = await edit(both);
      if (status === "error") throw new Error(error);
      return status === "ready";
    },
    5 * MINUTE,
  );

  // One of a highlight, and of VODs that go from the library.
  const left = (await invoke("create_edit")).id;
  const highlight = imported("highlight")[0];
  await invoke("put_in_edit", {
    editId: left,
    bar: false,
    items: [
      { kind: "highlight", vodId: described, start: highlight.start, end: highlight.end, title: highlight.text },
      { kind: "range", vodId: landed, start: 0.5, end: 4.5, title: "Kept" },
      { kind: "range", vodId: lost, start: 1, end: 3, title: "Gone" },
      { kind: "range", vodId: twice, start: 0, end: 8, title: "Unlisted" },
    ],
  });
  await invoke("rename_edit", { id: left, title: "What's left" });
  const remove = async (id, how) => {
    const why = await invoke("delete_vod", { id, ...how });
    if (why) throw new Error(`VOD ${id} wasn't deleted: ${why}`);
  };
  await remove(landed, { deleteVideo: true });
  await remove(lost, { deleteVideo: true, anyway: true });
  await remove(twice, {});
  log("the edits made, and three of their VODs taken out of the library");

  // A file received from another app's drag.
  const work = path.join(out, "received");
  rmSync(work, { recursive: true, force: true });
  mkdirSync(work, { recursive: true });
  const given = path.join(work, "received landing.mp4");
  copyFileSync(video, given);
  const skip = (why) => {
    throw new Error(why);
  };
  const giver = await archives.openStandIn(page, { log, out, skip }, "xds", given, work);
  try {
    await dragOntoLibrary(page, giver.from);
    const received = await until(
      "the file received",
      async () => (await invoke("list_vods")).find((v) => v.received),
      2 * MINUTE,
    );
    log(`VOD ${received.id}: received as ${received.source_path}`);
  } finally {
    giver.close();
  }

  // The library's order and the timeline.
  const order = await invoke("library_order");
  await invoke("reorder_library", { items: [...order.slice(3), ...order.slice(0, 3)] });
  const timeline = await invoke("get_timeline");
  await invoke("set_timeline", {
    timeline: {
      layers: [
        ...timeline.layers,
        {
          id: "lamp",
          name: "The lamp",
          color: "#ffcc00",
          terms: [{ text: "lamp", emote: null }],
          visible: true,
          channel: { platform: "youtube", channel: "Marlowe" },
        },
      ],
      events: ["tip"],
      marks: { user: true, imported: false },
    },
  });
}

resetData();
oldLibrary(here, BEFORE, { "{FIXTURES}": here });
const takeStandInAway = putStandIn();
await startFileHost();
const file = readFileSync(path.join(here, "annotations-minute.json"), "utf8")
  .replace('"{PLATFORM}"', '"youtube"')
  .replace('"{ID}"', `"${DESCRIBED}"`);
const host = serveFiles((method, at) =>
  at === `/annotations/youtube/${DESCRIBED}.json`
    ? { status: 200, headers: { ETag: '"v1"', "Content-Type": "application/json" }, body: file }
    : { status: 404 },
);
let seen;
try {
  await on(fill);
  // Started again, it does what each start does; then as it stays.
  seen = await on(async (page) => {
    await until("nothing left to do", async () => !(await page.invoke("list_jobs")).length, 2 * MINUTE);
    return shown(page);
  });
} finally {
  host.stop();
  takeStandInAway();
}

const db = new DatabaseSync(libraryPath(), { readOnly: true });
const { user_version: format } = db.prepare("PRAGMA user_version").get();
const { n: givenOut } = db.prepare("SELECT count(*) AS n FROM renders WHERE handed_out").get();
db.close();
if (format !== FORMAT) throw new Error(`${app} leaves a library at format ${format}: ${VERSION}'s is ${FORMAT}`);
if (!givenOut) throw new Error("no clip's file was given out");
if (!seen.edits.some((e) => e.current)) throw new Error("no edit's rendered file is up to date");
const kept = keepLibrary(libraryPath(), readFileSync(path.join(dataDirs()[0], "settings.json"), "utf8"), VERSION, {
  [dataDirs().at(-1)]: "{DATA}",
  [made]: "{MADE}",
  [here]: "{FIXTURES}",
});
copyFileSync(path.join(dataDirs()[0], "layers.json"), path.join(here, `layers-${VERSION}.json`));
writeFileSync(path.join(here, `shown-${VERSION}.json`), JSON.stringify(seen, null, 1) + "\n");
log(`made ${kept}, with ${seen.vods.length} VODs and ${seen.edits.length} edits`);
process.exit(0);
