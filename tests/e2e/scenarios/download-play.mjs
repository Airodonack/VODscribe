// A VOD from a site without a player the app can show (Dailymotion) plays
// as its video downloads (videos.rs): Play downloads it all, and the app's
// own player plays as far as it's in, the timeline darker past that. When
// the download ends, the player goes on from the video kept, where it was:
// the picture stays, it plays on, and a seek after works. Once with no
// seek near the end, once with seeks all through it, one in flight as it
// ends.
//
// Offline: the VODs are files added here, then made Dailymotion's, their
// file gone from them; yt-dlp is a stand-in in the data folder's bin (put
// back after) that answers the site's lookup and "downloads" the file at
// four times its speed, as yt-dlp's ffmpeg writes a section: a growing
// Matroska part file, renamed when whole.

import { chmodSync, copyFileSync, existsSync, renameSync, rmSync, writeFileSync } from "node:fs";
import path from "node:path";
import { setTimeout as sleep } from "node:timers/promises";

import { MINUTE, until } from "../lib/app.mjs";
import { dataDirs, makeSiteVod, putBackYtDlp, YT_DLP_STAND_IN } from "../lib/data.mjs";
import { minute } from "../lib/fixtures.mjs";

/** How many times its speed the stand-in reads the file: a minute in about 15 s. */
const RATE = 4;

/** A yt-dlp that answers any lookup with `info` and downloads `file`, slowly. */
function standIn(file, info) {
  const quote = (s) => `'${s.replaceAll("'", `'\\''`)}'`;
  return `#!/bin/sh
# The e2e tests' ${YT_DLP_STAND_IN} (tests/e2e/scenarios/download-play.mjs).
json=0; out=""; ffmpeg=""
while [ $# -gt 0 ]; do
  case "$1" in
    -J) json=1 ;;
    -o) out="$2"; shift ;;
    --ffmpeg-location) ffmpeg="$2"; shift ;;
  esac
  shift
done
if [ "$json" = 1 ]; then
  printf '%s\\n' ${quote(JSON.stringify(info))}
  exit 0
fi
stem="\${out%.%(ext)s}"
echo "[vodscribe-rate]1000"
"$ffmpeg" -loglevel error -y -readrate ${RATE} -i ${quote(file)} -c copy -f matroska "$stem.mkv.part" || exit 1
mv "$stem.mkv.part" "$stem.mkv"
echo "[vodscribe-file]$stem.mkv"
`;
}

/** What's seen of the player: the stage's height, the app's player, the button, the time. */
const look = (app) =>
  app.js(`
    const state = await window.__TAURI_INTERNALS__.invoke("e2e_player_state");
    const text = document.querySelector("button.time .now > span:not(.widest)")?.textContent ?? "";
    return {
      stage: document.querySelector(".stage")?.getBoundingClientRect().height ?? null,
      open: state.open,
      doc: state.doc,
      button: document.querySelector(".bar button[aria-label='Pause'], .bar button[aria-label='Play']")?.getAttribute("aria-label") ?? null,
      time: text.split(":").reduce((total, part) => total * 60 + Number(part), 0),
    };`);

/** Clicks the timeline at `fraction` of its width, as a click does (pointer down and up). */
const clickTimeline = (app, fraction) =>
  app.js(
    `const box = document.querySelector(".scrubber canvas").getBoundingClientRect();
     const at = { clientX: box.left + box.width * arguments[0], clientY: box.top + box.height / 2, button: 0, bubbles: true, pointerId: 1 };
     const el = document.elementFromPoint(at.clientX, at.clientY);
     el.dispatchEvent(new PointerEvent("pointerdown", at));
     el.dispatchEvent(new PointerEvent("pointerup", at));`,
    fraction,
  );

/**
 * The timeline's darker part, not downloaded yet, as fractions of the
 * timeline, with any note under the player that gives a percent; null
 * while there's none.
 */
const shade = (app) =>
  app.js(`
    const box = document.querySelector(".scrubber canvas")?.getBoundingClientRect();
    const dark = [...document.querySelectorAll(".scrubber .pending")].map((el) => el.getBoundingClientRect());
    if (!box || dark.length !== 1) return null;
    const note = [...document.querySelectorAll(".note")].map((n) => n.textContent.trim()).find((t) => t.includes("%"));
    return {
      from: (dark[0].left - box.left) / box.width,
      to: (dark[0].right - box.left) / box.width,
      note: note ?? null,
    };`);

/** Whether VOD `id` has its video kept now. */
const kept = async (app, id) => (await app.invoke("list_vods")).find((v) => v.id === id)?.media;

/** The picture is there and plays: the stage has room, the app's player is open on VOD `id`, the time runs. */
async function stillPlays(app, label, id) {
  const seen = await look(app);
  const there = (s) => s.stage > 50 && s.open === true && s.doc?.kind === "vod" && s.doc.id === id;
  if (!there(seen)) throw new Error(`${label}: no picture: ${JSON.stringify(seen)}`);
  const from = seen.time;
  await until(
    `${label}: the time to run on from ${from}`,
    async () => {
      const now = await look(app);
      if (!there(now)) throw new Error(`${label}: the picture went: ${JSON.stringify(now)}`);
      return now.time >= from + 2 && now.button === "Pause";
    },
    20_000,
  );
}

export default {
  name: "download-play",
  // What a person should see at each checkpoint (verify.mjs).
  expects: {
    downloading:
      "A one-minute VOD from dailymotion.com, colour bars with a running clock, plays a few seconds in with the pause icon under it: its timeline is lighter from the start to some way past the playhead and darker from there to its end, with no percentage anywhere under the player. In the library its row has a part-drawn ring where the other VOD's row has a download icon.",
  },
  async run(app, ctx) {
    if (process.platform === "win32") ctx.skip("the stand-in yt-dlp is a shell script");
    const dir = path.join(ctx.out, "fixtures");
    const file = minute(dir);
    const second = path.join(dir, "minute again.mp4");
    if (!existsSync(second)) copyFileSync(file, second);
    await app.toLibrary();
    const added = await app.addFiles([file, second]);
    const ids = added.map((v) => v.id).sort((a, b) => a - b);
    await ctx.quit();
    ids.forEach((id, i) => makeSiteVod(id, "dailymotion", `xe2e${i}`, { duration: 60 }));

    const bin = path.join(dataDirs().at(-1), "bin");
    const ytDlp = path.join(bin, "yt-dlp");
    const real = path.join(bin, "yt-dlp.e2e-real");
    // A stand-in a killed run left is no real one to move aside and put back after.
    const putBack = putBackYtDlp(bin);
    if (putBack) ctx.log(putBack);
    // Moved aside, not written over: the tools in bin may be links to a seed's.
    if (existsSync(ytDlp)) renameSync(ytDlp, real);
    // In place before the app starts: without one, setup would download yt-dlp.
    // The lookup's answer is only kept beside the download, so one does for both.
    const info = {
      id: "xe2e0",
      extractor_key: "Dailymotion",
      webpage_url: "https://www.dailymotion.com/video/xe2e0",
      duration: 60,
    };
    writeFileSync(ytDlp, standIn(file, info));
    chmodSync(ytDlp, 0o755);
    // The rights note asks before the first download; not here. Hidden as
    // 0.7.0 kept it (crates/core choices.rs), brought into the settings as the page starts.
    writeFileSync(path.join(dataDirs()[0], "choices.json"), JSON.stringify({ "vodscribe.clipNoteHidden": "true" }));
    try {
      app = await ctx.start();
      // The app's own player's state (which document it holds) is read
      // through the e2e build's command; CI's Linux job tests the release
      // package, which hasn't got it.
      if (!(await app.hasE2e())) return ctx.skip("a build without the e2e feature (no player state to read)");
      await app.toLibrary();

      for (const [i, id] of ids.entries()) {
        const seeking = i === 1;
        const label = seeking ? "seeking all through" : "no seek";
        // No player till Play (app.openVod waits for one): its poster.
        await app.click(`.vod[data-key="${id}"]`);
        await until("its poster", () => app.js(`return !!document.querySelector(".stage button.poster")`), MINUTE);
        await app.click(".stage button.poster");
        // An ffmpeg here that doesn't check who it reads from isn't used for a
        // site's video: the app downloads its own first, over 100 MB.
        await until(
          `${label}: the picture, or the app's own ffmpeg downloaded`,
          async () => existsSync(path.join(bin, "ffmpeg")) || (await look(app)).time >= 2,
          10 * MINUTE,
        );
        await until(
          `${label}: the app's player open and playing`,
          async () => {
            const s = await look(app);
            return s.open === true && s.time >= 2 && s.button === "Pause" && s;
          },
          MINUTE,
        );
        if (await kept(app, id)) throw new Error(`${label}: the download ended before it was watched`);
        if (!seeking) {
          // The timeline says how far it's in, as an edit's footage still to
          // come does: darker from there to the end, the edge moving on as
          // it comes, never behind what plays. No percent under the player.
          await ctx.checkpoint("downloading");
          const first = await until(`${label}: the timeline darker past what's in`, () => shade(app), 5_000);
          if (first.note) throw new Error(`${label}: a percent under the player too: “${first.note}”`);
          if (Math.abs(first.to - 1) > 0.01)
            throw new Error(`${label}: the darker part doesn't reach the end: ${JSON.stringify(first)}`);
          await until(
            `${label}: the darker part to draw back from ${first.from.toFixed(3)}`,
            async () => {
              const [now, seen] = [await shade(app), await look(app)];
              if (now && seen.time / 60 > now.from + 0.04)
                throw new Error(`${label}: playing at ${seen.time} s, in the darker part: ${JSON.stringify(now)}`);
              return now && now.from > first.from + 0.05 && now;
            },
            30_000,
          );
        }
        // While it comes in: now and then, back near the start (which is in) and on.
        let seeks = 0;
        await until(
          `${label}: the download to end`,
          async () => {
            if (seeking) {
              await clickTimeline(app, 0.02 + 0.05 * (seeks % 3));
              seeks++;
            }
            return kept(app, id);
          },
          2 * MINUTE,
          { every: seeking ? 150 : 500 },
        );
        ctx.log(`${label}: the video is kept${seeking ? ` (${seeks} seeks)` : ""}`);
        // What the page made of it settles.
        await sleep(1500);
        await stillPlays(app, `${label}, after the download`, id);
        // A seek after works, and it plays on from there.
        await clickTimeline(app, 0.75);
        await until(`${label}: the seek to 45 s`, async () => (await look(app)).time >= 44, 10_000);
        await stillPlays(app, `${label}, after a seek`, id);
        await app.pause();
      }
    } finally {
      rmSync(ytDlp, { force: true });
      if (existsSync(real)) renameSync(real, ytDlp);
    }
  },
};
