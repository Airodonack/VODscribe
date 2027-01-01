// A library kept on another disk. Only its own folder may be a link (a
// junction on Windows), never one in it. First a folder in it is moved and
// linked, as a person may have done before 0.7.5: the app won't open it and
// says why. Then what support answers (links.ts, `SUPPORT`): that folder put
// back, the library's folder moved whole and linked. It opens with all it
// had; a clip made and a video deleted are made and deleted there, the link
// staying a link. With the disk away the library isn't opened and nothing is
// made in its place, and it opens as it was once the disk is back.
//
// E2E_OTHER_DISK: a folder on another disk to use; without it, one beside
// the data folder.

import { cpSync, existsSync, lstatSync, readdirSync, renameSync, rmSync, symlinkSync } from "node:fs";
import path from "node:path";
import { setTimeout as sleep } from "node:timers/promises";

import { MINUTE, SAVED, until } from "../lib/app.mjs";
import { keptVideo, makeSiteVod, sharedHome } from "../lib/data.mjs";
import { minute } from "../lib/fixtures.mjs";

/**
 * Moves a folder, as a file manager does: copied and deleted from one disk to
 * another. Renamed where it is first, tried for a while: on Windows the app's
 * web view, closing, still writes and deletes there for some seconds, and a
 * folder with a file open in it can't be renamed.
 */
async function move(from, to) {
  const leaving = `${from} (being moved)`;
  for (const end = Date.now() + 30_000; ; await sleep(500)) {
    try {
      renameSync(from, leaving);
      break;
    } catch (e) {
      if (Date.now() > end) throw e;
    }
  }
  try {
    renameSync(leaving, to);
  } catch (e) {
    if (e.code !== "EXDEV") throw e;
    cpSync(leaving, to, { recursive: true, preserveTimestamps: true, verbatimSymlinks: true });
    rmSync(leaving, { recursive: true, maxRetries: 20, retryDelay: 250 });
  }
}

const link = (to, at) => symlinkSync(to, at, process.platform === "win32" ? "junction" : "dir");
/** Deletes the link `at`, not what it leads to, as a file manager does. */
const unlink = (at) => rmSync(at);
const isLink = (at) => lstatSync(at, { throwIfNoEntry: false })?.isSymbolicLink() ?? false;

/** The recovery screen's words, once it's up. */
const refused = (app, what) =>
  until(
    what,
    () =>
      app.js(
        `return document.querySelector("h1")?.textContent.includes("couldn't be opened") && document.body.innerText`,
      ),
    MINUTE,
  );

export default {
  name: "library-elsewhere",
  async run(app, ctx) {
    const home = sharedHome();
    const other = path.join(process.env.E2E_OTHER_DISK || path.dirname(home), "app.vodscribe on another disk");
    rmSync(other, { recursive: true, force: true });
    const moved = `${other} folder`;
    rmSync(moved, { recursive: true, force: true });
    const inner = path.join(home, "sources");
    try {
      const [vod] = await app.addFiles([minute(path.join(ctx.out, "fixtures"))]);
      await until("it read", async () => (await app.invoke("list_vods"))[0]?.duration > 0, MINUTE);
      await ctx.quit();
      makeSiteVod(vod.id, "dailymotion", "xe2erow", { video: minute(path.join(ctx.out, "fixtures")), title: "Moved" });
      const kept = keptVideo(vod.id, "mp4");

      // A folder in the library, linked.
      await move(inner, moved);
      link(moved, inner);
      app = await ctx.start();
      const said = await refused(app, "the library refused, with a folder in it linked");
      if (!said.includes("is a link") || !said.includes("sources")) throw new Error(`the screen says: ${said}`);
      await ctx.quit();
      if (!isLink(inner) || !existsSync(kept)) throw new Error("the linked folder was touched");

      // The answer: that folder put back, and the whole library moved and linked.
      unlink(inner);
      await move(moved, inner);
      await move(home, other);
      link(other, home);
      app = await ctx.start();
      await app.toLibrary();
      const [there] = await app.invoke("list_vods");
      if (there?.title !== "Moved") throw new Error(`the library has ${JSON.stringify(there?.title)}`);
      await app.openVod(vod.id);
      const clip = await app.clipOneToThree(vod.id);
      const made = path.join(other, path.relative(home, clip.file_path));
      if (!existsSync(made)) throw new Error(`the clip isn't on the other disk: ${clip.file_path}`);
      await app.invoke("delete_video", { id: vod.id, anyway: true });
      const video = path.join(other, path.relative(home, kept));
      await until("the video deleted on the other disk", () => !existsSync(video), SAVED);
      await ctx.quit();
      if (!isLink(home)) throw new Error("the library's folder is no longer a link");
      ctx.log(`opened through the link; made there: ${path.relative(other, made)}`);

      // The disk away, and back.
      await move(other, `${other} (away)`);
      try {
        app = await ctx.start();
        const away = await refused(app, "the library refused, its disk away");
        ctx.log(`its disk away: ${away.split("\n").find((l) => l.includes("which isn't there"))}`);
        if (!away.includes("which isn't there")) throw new Error(`the screen says: ${away}`);
        await ctx.quit();
        if (existsSync(other) || !isLink(home)) throw new Error("something was made where the library was");
      } finally {
        await move(`${other} (away)`, other);
      }
      app = await ctx.start();
      await app.toLibrary();
      const clips = await app.invoke("list_clips", { vodId: vod.id });
      if (!clips.some((c) => c.id === clip.id && c.status === "ready") || !existsSync(made))
        throw new Error(`after the disk came back, the clips are ${JSON.stringify(clips)}`);
    } finally {
      await ctx.quit();
      // The data folder as it was, its tools and model with it, for the scenarios after.
      if (isLink(inner)) {
        unlink(inner);
        await move(moved, inner);
      }
      if (isLink(home)) unlink(home);
      if (!existsSync(home) && existsSync(other)) await move(other, home);
      const left = readdirSync(path.dirname(other)).filter((f) => f.startsWith(path.basename(other)));
      if (left.length) ctx.log(`left beside it: ${left.join(", ")}`);
    }
  },
};
