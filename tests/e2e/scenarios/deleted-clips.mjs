// A deleted clip whose video isn't on this computer any more keeps its file
// for undo, and Settings › Storage says so: how much it takes, and a button
// that deletes it. Kept when its question is answered Keep; deleted, the file
// goes and Settings says nothing of it, and undo brings the clip back saying
// its video is gone. The video is a copy of the fixture, in the run's own
// folder, deleted outside the app.

import { copyFileSync, existsSync, mkdirSync, rmSync } from "node:fs";
import path from "node:path";

import { Failed, MINUTE, SAVED, until } from "../lib/app.mjs";

const SETTINGS = '[role="dialog"][aria-label="Settings"]';
const BUTTON = "Delete their files…";

export default {
  name: "deleted-clips",
  // What a person should see at each checkpoint (verify.mjs).
  expects: {
    "deleted-clips":
      "Settings at its Storage section, scrolled down: under Fetched video and its button, a Deleted clips heading, a grey paragraph saying a deleted clip's file is kept so undo can bring it back and that deleted clips take 1 MB now, and under it a red-outlined button, Delete their files….",
  },
  async run(app, { out, fixtures, log, checkpoint }) {
    await app.toLibrary();
    const dir = path.join(out, "deleted-clips");
    mkdirSync(dir, { recursive: true });
    const file = path.join(dir, "to-delete.mp3");
    copyFileSync(fixtures.landed, file);
    const { vods } = await app.invoke("add_files", { paths: [file] });
    const vod = vods[0];
    if (!vod) throw new Error("the file wasn't added");
    const clips = () => app.invoke("list_clips", { vodId: vod.id });
    await until(
      "its length known",
      async () => (await app.invoke("list_vods")).find((v) => v.id === vod.id)?.duration > 3,
      MINUTE,
    );
    await app.invoke("add_clip", { vodId: vod.id, start: 1, end: 3 });
    const clip = await until(
      "the clip made",
      async () => {
        const [c] = await clips();
        if (c?.status === "error") throw new Failed(`the clip failed: ${c.error}`);
        return c?.status === "ready" && c;
      },
      MINUTE,
    );

    // On Windows a file another process reads can't be deleted, and the app
    // may still be reading this one for a moment: tried for a while.
    await until(
      "the video deleted",
      () => {
        try {
          rmSync(file);
          return true;
        } catch (e) {
          if (e.code === "EPERM" || e.code === "EBUSY") return false;
          throw e;
        }
      },
      10_000,
      { every: 200 },
    );

    const shown = () =>
      app.js(
        `return [...document.querySelectorAll(arguments[0] + " button")].some((b) => b.textContent.trim() === arguments[1])`,
        SETTINGS,
        BUTTON,
      );
    await app.openSettings("Storage");
    await until(
      "Storage's sizes",
      () => app.js(`return /Delete fetched video/.test(document.body.textContent)`),
      MINUTE,
    );
    if (await shown()) throw new Error("with no clip deleted, Settings offers to delete their files");

    // Deleted with Settings open: it says so at its next look.
    await app.invoke("delete_clip", { id: clip.id });
    if (!existsSync(clip.file_path)) throw new Error("the deleted clip's file wasn't kept");
    await until("Settings to say what deleted clips take", shown, MINUTE);
    await app.js(
      `[...document.querySelectorAll(arguments[0] + " button")].find((b) => b.textContent.trim() === arguments[1])
         .scrollIntoView({ block: "center" })`,
      SETTINGS,
      BUTTON,
    );
    await checkpoint("deleted-clips");

    await app.answer("Keep");
    const asked = await app.asked();
    await app.clickText(BUTTON);
    await until("its question", async () => (await app.asked()) === asked + 1, 10_000);
    if (!existsSync(clip.file_path) || !(await shown())) throw new Error("answered Keep, the file went");

    await app.answer("Delete the files");
    await app.clickText(BUTTON);
    await until("the file deleted", () => !existsSync(clip.file_path), SAVED);
    await until("Settings to say nothing of it", async () => !(await shown()), 10_000);
    log(`${clip.file_path} kept for undo, then deleted from Settings`);

    await app.invoke("undo", { view: { kind: "vod", id: vod.id } });
    const back = await until(
      "the clip back",
      async () => {
        const [c] = await clips();
        return c?.status === "error" && c;
      },
      MINUTE,
    );
    if (back.id !== clip.id || back.file_path || !back.error.includes("isn't where it was"))
      throw new Error(`undone, the clip is ${JSON.stringify(back)}`);
    log(`undone, it's back: "${back.error}"`);
  },
};
