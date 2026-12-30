// A clip: cuts at 1 and 3 s (B), then Clip with the playhead between them
// (App.clipOneToThree); resized, it's made again as a new file, the one
// before gone (every make writes a file of its own); then deleting it, and
// undoing that and the resize. Last, its file deleted outside the app (as in
// a file manager): back in the window, its pill goes; undone, the clip is
// made again, and the chapter added before that goes only with the next undo.
// Then I and O: O at 2 s selects back to the cut at 1, I at 4 s (past that
// selection's end) makes it run from 2 to 4, and C clips just that, pressed
// twice too.

import { existsSync, rmSync, statSync } from "node:fs";

import { MINUTE, SAVED, until } from "../lib/app.mjs";

export default {
  name: "clip",
  // What a person should see at each checkpoint (verify.mjs).
  expects: {
    "clip-bar":
      "A sound file's player (a caption line and a waveform, no picture): cuts at 0:01 and 0:03 mark a shaded stretch between them, the bar reads 0:01–0:03 (0:02) after Clip, and under the bar one clip pill holds a play icon, 0:02, the first words of the line, a folder icon and an ×, whole, on one line.",
  },
  async run(app, { fixtures, checkpoint }) {
    await app.toLibrary();
    const done = await app.addAndTranscribe(fixtures.landed);
    await app.openPaused(done.id);
    const clip = await app.clipOneToThree(done.id);
    // The chip follows a moment after the clip is recorded as made.
    await until("the chip to show it made", () => app.js(`return !!document.querySelector(".chip.ready")`), 10_000);
    await checkpoint("clip-bar");

    // Resized to 1 to 4 s: made again as a new file (its path is built from
    // its id and which make it is, `Paths::clip_make`; 4b), the one before gone.
    const first = clip.file_path;
    const before = statSync(first).ino;
    await app.invoke("set_clip_range", { id: clip.id, start: 1, end: 4 });
    const moved = await until(
      "the clip made again",
      async () => {
        const [c] = await app.invoke("list_clips", { vodId: done.id });
        return (
          c?.status === "ready" && c.end === 4 && existsSync(c.file_path) && statSync(c.file_path).ino !== before && c
        );
      },
      MINUTE,
    );
    if (moved.file_path === first) throw new Error(`the resized clip is ${first}, the same file`);
    // The one before is deleted once the new one's record is on the disk, so
    // the library may say "ready" seconds before it's gone, on a busy disk
    // (`clips::let_go_make`).
    await until("the file before gone", () => !existsSync(first), MINUTE).catch(() => {
      throw new Error(`the resized clip is ${moved.file_path}, and ${first} is still there`);
    });
    await until("the chip to show it made", () => app.js(`return !!document.querySelector(".chip.ready")`), 10_000);
    await app.click('.chip.ready button[aria-label="Delete clip"]');
    await until(
      "the clip to be deleted",
      async () => (await app.invoke("list_clips", { vodId: done.id })).length === 0,
      MINUTE,
    );
    app.log(`clipped "${clip.title}" to ${clip.file_path}, and deleted it`);

    // Undone (history::restore_bar): the clip comes back as it was, 1 to 4 s
    // with its title, and is made again; undone once more, so is the resize.
    const undo = () => app.key("z", { cmd: true });
    const madeAt = (start, end) =>
      until(
        `the clip back at ${start}-${end} s, made`,
        async () => {
          const all = await app.invoke("list_clips", { vodId: done.id });
          const [c] = all;
          if (all.length === 1 && c.start === start && c.end === end && c.status === "ready" && existsSync(c.file_path))
            return c;
          throw new Error(`clips: ${JSON.stringify(all.map((c) => [c.start, c.end, c.status]))}`);
        },
        MINUTE,
      );
    await undo();
    const back = await madeAt(1, 4);
    if (back.title !== clip.title) throw new Error(`it came back as "${back.title}", not "${clip.title}"`);
    await undo();
    const made = await madeAt(1, 3);
    app.log("deleting it and resizing it undone: back as it was, and made again");

    await until("its pill", () => app.js(`return !!document.querySelector(".chip.ready")`), 10_000);
    // A chapter added first, to undo once the clip has gone with its file.
    await app.invoke("add_mark", { vodId: done.id, time: 2, kind: "chapter", text: "Landing" });
    rmSync(made.file_path);
    await app.js(`window.dispatchEvent(new Event("focus"))`);
    await until(
      "the clip gone with its file",
      async () => (await app.invoke("list_clips", { vodId: done.id })).length === 0,
      SAVED,
    );
    await until("its pill gone", () => app.js(`return !document.querySelector(".chip")`), 10_000);
    app.log("its file deleted outside the app: the pill went");

    // Undo takes back one change at a time: first the file's deletion (the
    // clip made again, the chapter still there), then the chapter.
    const chapters = async () =>
      (await app.invoke("list_marks", { vodId: done.id })).filter((m) => m.kind === "chapter").length;
    await undo();
    await madeAt(1, 3);
    if ((await chapters()) !== 1) throw new Error("undoing the file's deletion took the chapter away too");
    await undo();
    await until("the chapter undone", async () => (await chapters()) === 0, SAVED);
    if ((await app.invoke("list_clips", { vodId: done.id })).length !== 1)
      throw new Error("undoing the chapter changed the clip bar too");
    app.log("undone: the file's deletion (the clip made again), then the chapter, one at a time");

    // O with nothing selected: a selection back from the playhead to the cut
    // before; I past its end swaps the ends, so it runs from O to I.
    const to = (seconds) =>
      until(`the player at ${seconds} s`, async () => (await app.shownTime()) === seconds, 10_000);
    await app.toStart();
    await app.key("ArrowRight", { shift: true });
    await app.key("ArrowRight", { shift: true });
    await to(2);
    await app.key("o");
    await until("a selection", () => app.js(`return !!document.querySelector(".selection")`), 10_000);
    await app.key("ArrowRight", { shift: true });
    await app.key("ArrowRight", { shift: true });
    await to(4);
    await app.key("i");
    // C twice, the second maybe while the first's cuts at 2 and 4 are still
    // being made: then it's the same clip, never one of the stretch the
    // playhead is in by the cuts there were before (from the cut at 3 s to
    // the end, across the selection's end). Pressed once the first is done,
    // it clips the stretch the playhead is at the start of now, 4 s on.
    await app.key("c");
    await app.key("c");
    const clipped = await until(
      "a clip of 2 to 4 s",
      async () => {
        const all = await app.invoke("list_clips", { vodId: done.id });
        if (all.some((c) => Math.abs(c.start - 2) < 0.05 && Math.abs(c.end - 4) < 0.05)) return all;
        throw new Error(`clips: ${JSON.stringify(all.map((c) => [c.start, c.end]))}`);
      },
      MINUTE,
    );
    // The second press's clip of the cuts before, had it made one, is asked for before the first's (it waits for no cut).
    if (clipped.some((c) => Math.abs(c.start - 3) < 0.05))
      throw new Error(
        `C pressed again as the selection was clipped clipped the stretch from 3 s: ${JSON.stringify(clipped.map((c) => [c.start, c.end]))}`,
      );
    app.log("O then I past it: the selection ran from 2 to 4 s, and C clipped it, pressed twice too");
  },
};
