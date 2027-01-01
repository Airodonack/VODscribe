// A downloaded VOD dragged out of the window, into the session's file
// manager (lib/fileManager.mjs; File Explorer on Windows, lib/explorer.mjs).
// A site's VOD with its whole video here (put in the library without the
// network) and a file of the user's own. The open VOD, by the player's Show
// in folder: the file lands whole under the VOD's title, not the number the
// library keeps it by, the library's own stays, and the app notes that
// another app was given it (not for Explorer or Dolphin, which have a copy
// of their own). Both rows picked and one of them dragged: both land, the
// user's own under its own name. Then Delete video on the downloaded one:
// what was dropped is still whole, the user's own file untouched; where
// they were copies, no name of the video stays either.

import { copyFileSync, existsSync, mkdirSync, readdirSync, readFileSync, rmSync, statSync } from "node:fs";
import { createHash } from "node:crypto";
import { DatabaseSync } from "node:sqlite";
import path from "node:path";
import { setTimeout as sleep } from "node:timers/promises";

import { MINUTE, SAVED, resizeInner, until } from "../lib/app.mjs";
import { keptVideo, libraryPath, makeSiteVod } from "../lib/data.mjs";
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
    await until(
      "both read",
      async () => (await app.invoke("list_vods")).filter((v) => v.duration > 0).length === 2,
      MINUTE,
    );
    await ctx.quit();
    makeSiteVod(site.id, "dailymotion", "xe2erow", { video: source, title: TITLE, channel: "Marlowe" });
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
      const given = () => {
        const db = new DatabaseSync(libraryPath(), { readOnly: true });
        try {
          return db.prepare("SELECT video_given FROM vods WHERE id = ?").get(site.id).video_given;
        } finally {
          db.close();
        }
      };

      // The open VOD, by Show in folder.
      await app.openPaused(site.id);
      if (given() !== null) throw new Error(`the library says another app has the video already: ${given()}`);
      await dragOut("by Show in folder", "button.link.open.out", [`${TITLE}.mp4`]);
      if (!existsSync(kept) || hash(kept) !== whole) throw new Error("the library's own video didn't stay whole");
      // A copy of its own: no other app has the library's. The others don't say.
      if (copies) {
        await sleep(1000);
        if (given() !== null) throw new Error(`it has its own copy, yet the library notes ${given()}`);
      } else await until("the library's note that it was given", given, SAVED);
      ctx.log(
        `by Show in folder: "${TITLE}.mp4" landed whole, the library's own still there, ${copies ? "not " : ""}noted as another app's`,
      );
      clearDropped(dest);

      // Both rows picked (the open one is, until another is clicked plainly), one dragged.
      const row = (id) => `.list .vod[data-key="${id}"] .main`;
      await app.js(
        `document.querySelector(arguments[0]).dispatchEvent(
           new MouseEvent("click", { bubbles: true, cancelable: true, ctrlKey: !arguments[1], metaKey: arguments[1] }))`,
        row(mine.id),
        process.platform === "darwin",
      );
      await until(
        "both rows picked",
        () => app.js(`return document.querySelectorAll(".list .vod.chosen").length === 2`),
        10_000,
      );
      await dragOut("two rows", row(mine.id), [`${TITLE}.mp4`, "my own recording.mp4"]);
      ctx.log("two rows picked, one dragged: both landed whole, the user's own under its own name");

      // The video deleted here: what other apps have stays.
      await app.invoke("delete_video", { id: site.id, anyway: true });
      await until("the library's own video gone", () => !existsSync(kept), SAVED);
      for (const f of [`${TITLE}.mp4`, "my own recording.mp4"])
        if (hash(path.join(dest, f)) !== whole) throw new Error(`${f}, dropped before, didn't stay whole`);
      if (hash(own) !== whole) throw new Error("the user's own file changed");
      const left = existsSync(path.dirname(kept)) ? readdirSync(path.dirname(kept), { recursive: true }) : [];
      const names = left.map(String).filter((f) => f.endsWith(".mp4"));
      if (copies && names.length) throw new Error(`no other app has the video, yet ${names.join(", ")} stayed`);
      ctx.log("Delete video: the library's own gone, what was dropped and the user's own file whole");
    } finally {
      os.letGoOfAll();
      await target.close();
    }
  },
};
