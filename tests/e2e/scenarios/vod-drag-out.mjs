// A downloaded VOD dragged out of the window, into the session's file
// manager (lib/fileManager.mjs; File Explorer on Windows, lib/explorer.mjs).
// Two sites' VODs with their whole video here (put in the library without the
// network) and a file of the user's own. The open VOD, by the player's Show
// in folder: the file lands whole under the VOD's title, not the number the
// library keeps it by, the library's own stays, and the app notes that
// another app was given it (not for Explorer or Dolphin, which have a copy
// of their own). All three rows picked and one of them dragged: all land, the
// user's own under its own name. Then the downloaded ones are deleted, one by
// Delete video on its row, the other by Settings' Delete all downloaded
// videos: each asks once, saying that the video was dragged into another app
// where the app noted so, and its file goes with all its names. What was
// dropped is still whole, a copy of the file manager's own, and the user's own
// file untouched.

import { copyFileSync, existsSync, mkdirSync, readdirSync, readFileSync, rmSync, statSync } from "node:fs";
import { createHash } from "node:crypto";
import { DatabaseSync } from "node:sqlite";
import path from "node:path";
import { setTimeout as sleep } from "node:timers/promises";

import { MINUTE, SAVED, resizeInner, until } from "../lib/app.mjs";
import { keptVideo, libraryPath, makeSiteVod, vodHome } from "../lib/data.mjs";
import {
  clearDropped,
  droppedIn,
  fileManager,
  frontmost,
  noFileManager,
  openFileManager,
} from "../lib/fileManager.mjs";
import { minute } from "../lib/fixtures.mjs";
import * as os from "../lib/os.mjs";

const TITLE = "Night of the long stream";
const OTHER = "Morning after the stream";
const windows = process.platform === "win32";
/** Whether what's dropped on is known to have a copy of its own: Explorer says so, and the app writes Dolphin's. */
const copies = windows || fileManager() === "dolphin";

const hash = (file) => createHash("sha256").update(readFileSync(file)).digest("hex");

/** Where to drop, beside the app's window, and how to put it away. */
async function openTarget(app, ctx, work, dest) {
  if (!windows) {
    // Room for Finder beside the window, on a screen 1280 points wide.
    if (process.platform === "darwin") await resizeInner(app, 660, await app.js("return innerHeight"));
    return openFileManager(app, ctx, dest, path.join(work, "home"));
  }
  const explorer = await import("../lib/explorer.mjs");
  mkdirSync(dest, { recursive: true });
  const screen = explorer.screenSize();
  const width = Math.round(screen.w * 0.62);
  explorer.placeWindowOf(app.driver.proc.pid, { x: 0, y: 0, w: width, h: screen.h - 48 });
  return explorer.openExplorer(dest, { x: width + 8, y: 40, w: screen.w - width - 16, h: Math.round(screen.h * 0.7) });
}

export default {
  name: "vod-drag-out",
  async run(app, ctx) {
    const why = windows ? os.unavailable() : noFileManager();
    if (why) ctx.skip(why);
    const work = path.join(ctx.out, "vod-drag-out");
    rmSync(work, { recursive: true, force: true });
    mkdirSync(work, { recursive: true });
    const dest = path.join(work, "drop-here");
    const source = minute(path.join(ctx.out, "fixtures"));
    const own = path.join(work, "my own recording.mp4");
    copyFileSync(source, own);
    const whole = hash(source);

    const [mine] = await app.addFiles([own]);
    const [site] = await app.addFiles([source]);
    const again = path.join(work, "again.mp4");
    copyFileSync(source, again);
    const [other] = await app.addFiles([again]);
    await until(
      "all read",
      async () => (await app.invoke("list_vods")).filter((v) => v.duration > 0).length === 3,
      MINUTE,
    );
    await ctx.quit();
    makeSiteVod(site.id, "dailymotion", "xe2erow", { video: source, title: TITLE, channel: "Marlowe" });
    makeSiteVod(other.id, "dailymotion", "xe2erox", { video: source, title: OTHER, channel: "Marlowe" });
    const kept = keptVideo(site.id, "mp4");
    app = await ctx.start();

    const target = await openTarget(app, ctx, work, dest);
    try {
      await app.js(
        `window.__ended = [];
         const internals = window.__TAURI_INTERNALS__;
         const handler = internals.transformCallback((e) => window.__ended.push(e.payload));
         await internals.invoke("plugin:event|listen", { event: "drag-ended", target: { kind: "Any" }, handler });`,
      );
      /** `selector` pressed and let go over the folder; the files there once all `names` are whole. */
      const dragOut = async (label, selector, names) => {
        await (windows ? os.toFront(app) : frontmost(app));
        await app.js(
          `window.__ended = []; document.querySelector(arguments[0]).scrollIntoView({ block: "nearest" })`,
          selector,
        );
        await sleep(300);
        const r = await os.rectOf(app, selector);
        const from = { x: r.x + Math.round(r.w / 2), y: r.y + Math.round(r.h / 2) };
        const to = target.drop;
        const steps = [
          ["down", from.x, from.y],
          ["wait", 100],
        ];
        for (let i = 1; i <= 18; i++)
          steps.push(
            ["move", Math.round(from.x + (to.x - from.x) * (i / 18)), Math.round(from.y + (to.y - from.y) * (i / 18))],
            ["wait", 50],
          );
        steps.push(["move", to.x + 8, to.y + 4], ["wait", 500], ["move", to.x + 16, to.y + 8], ["wait", 500]);
        steps.push(windows ? ["letgo", to.x + 16, to.y + 8] : ["up"]);
        await os.gesture(steps);
        const end = await until(
          `${label}: the system's drag, over`,
          () => app.js(`return window.__ended[0] ?? false`),
          MINUTE,
        );
        if (!end.delivered) throw new Error(`${label}: the page heard it went nowhere: ${JSON.stringify(end)}`);
        const there = () => (windows ? readdirSync(dest) : droppedIn(dest)).sort();
        await until(
          `${label}: ${names.join(" and ")} whole in the folder`,
          () => {
            const got = there();
            return (
              got.join("|") === [...names].sort().join("|") &&
              got.every((f) => statSync(path.join(dest, f)).size === statSync(source).size)
            );
          },
          MINUTE,
        ).catch((e) => {
          throw new Error(`${e.message}: the folder has ${JSON.stringify(there())}`);
        });
        for (const f of names)
          if (hash(path.join(dest, f)) !== whole) throw new Error(`${label}: ${f} isn't the video it was dragged as`);
      };
      /** What the library notes another app was given of VOD `id`'s video. */
      const given = (id) => {
        const db = new DatabaseSync(libraryPath(), { readOnly: true });
        try {
          return db.prepare("SELECT video_given FROM vods WHERE id = ?").get(id).video_given;
        } finally {
          db.close();
        }
      };

      // The open VOD, by Show in folder.
      await app.openPaused(site.id);
      if (given(site.id) !== null)
        throw new Error(`the library says another app has the video already: ${given(site.id)}`);
      await dragOut("by Show in folder", "button.link.open.out", [`${TITLE}.mp4`]);
      if (!existsSync(kept) || hash(kept) !== whole) throw new Error("the library's own video didn't stay whole");
      // A copy of its own: no other app has the library's. The others don't say.
      if (copies) {
        await sleep(1000);
        if (given(site.id) !== null) throw new Error(`it has its own copy, yet the library notes ${given(site.id)}`);
      } else await until("the library's note that it was given", () => given(site.id), SAVED);
      ctx.log(
        `by Show in folder: "${TITLE}.mp4" landed whole, the library's own still there, ${copies ? "not " : ""}noted as another app's`,
      );
      clearDropped(dest);

      // All rows picked (the open one is, until another is clicked plainly), one dragged.
      const row = (id) => `.list .vod[data-key="${id}"] .main`;
      for (const { id } of [mine, other])
        await app.js(
          `document.querySelector(arguments[0]).dispatchEvent(
             new MouseEvent("click", { bubbles: true, cancelable: true, ctrlKey: !arguments[1], metaKey: arguments[1] }))`,
          row(id),
          process.platform === "darwin",
        );
      await until(
        "all rows picked",
        () => app.js(`return document.querySelectorAll(".list .vod.chosen").length === 3`),
        10_000,
      );
      const dropped = [`${TITLE}.mp4`, `${OTHER}.mp4`, "my own recording.mp4"];
      await dragOut("three rows", row(mine.id), dropped);
      if (!copies) await until("the library's note that the other was given", () => given(other.id), SAVED);
      ctx.log("three rows picked, one dragged: all landed whole, the user's own under its own name");

      /** What `press` asks, once, answered `button`: its message. */
      const asks = async (what, button, press) => {
        const before = await app.asked();
        await app.answer(button);
        await press();
        await until(`${what} asked`, async () => (await app.asked()) > before, 10_000);
        const asked = await app.js(`return window.__e2e.asked.slice(arguments[0]).map(String)`, before);
        if (asked.length !== 1) throw new Error(`${what} asked ${asked.length} questions: ${asked.join("; ")}`);
        return JSON.parse(asked[0]).message;
      };
      /** VOD `id`'s video goes, every name of it too; what was dropped and the user's own file stay whole. */
      const allGone = async (what, id) => {
        const left = () =>
          existsSync(vodHome(id))
            ? readdirSync(vodHome(id), { recursive: true }).filter((f) => String(f).endsWith(".mp4"))
            : [];
        await until(`${what}: the library's own video gone, with its names`, () => !left().length, SAVED).catch((e) => {
          throw new Error(`${e.message}: ${left().join(", ")} stayed`);
        });
        for (const f of dropped)
          if (hash(path.join(dest, f)) !== whole) throw new Error(`${what}: ${f}, dropped before, didn't stay whole`);
        if (hash(own) !== whole) throw new Error(`${what}: the user's own file changed`);
      };

      // Delete video, on its row.
      const button = `.list .vod[data-key="${site.id}"] button[aria-label="Delete video"]`;
      const one = await asks("Delete video", "Delete video", () => app.click(button));
      const used = "\n\nIt was once dragged into another app, which may still be using the file.";
      if (one.endsWith(used) === copies) throw new Error(`Delete video asked ${JSON.stringify(one)}`);
      await allGone("Delete video", site.id);
      if (!existsSync(keptVideo(other.id, "mp4"))) throw new Error("Delete video took the other VOD's video");

      // The other, by Settings.
      await app.openSettings("Storage");
      const press = `[...document.querySelectorAll('[role="dialog"] button')]
        .find((b) => b.textContent.trim() === "Delete all downloaded videos…" && !b.disabled)`;
      await until("Delete all downloaded videos to press", () => app.js(`return !!${press}`), MINUTE);
      const all = await asks("Delete all downloaded videos", "Delete videos", () => app.js(`${press}.click()`));
      const usedToo = "\n\n1 of them was once dragged into another app, which may still be using the file.";
      if (all.endsWith(usedToo) === copies) throw new Error(`Delete all asked ${JSON.stringify(all)}`);
      await allGone("Delete all downloaded videos", other.id);
      ctx.log("both videos deleted, each asked about once: none of their names left, what was dropped whole");
    } finally {
      os.letGoOfAll();
      await target.close();
    }
  },
};
