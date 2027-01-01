// What an edit plays, transcribed from the edit, its VOD no longer in the
// library (a file of the user's own, two edits still playing stretches of
// it). The first edit says it isn't transcribed; Transcribe this edit asks
// for its two stretches alone, one job for both, and its transcript then has
// lines where each plays and nothing left to transcribe. The second, of six
// minutes, stopped from its transcript while it's transcribed: its job goes,
// the lines so far stay and the rest can be asked for again. The VOD doesn't
// come back into the library for any of it.

import path from "node:path";

import { MINUTE, SAVED, until } from "../lib/app.mjs";
import { longSpeech } from "../lib/fixtures.mjs";

/** The first edit's stretches of the file, [start, end] in seconds. */
const SHORT = [
  [30, 50],
  [120, 150],
];
const LONG = [180, 540];
/** A line past a stretch's edge by more than this isn't its (word times aren't exact). */
const EDGE = 0.5;

export default {
  name: "edit-transcribe",
  async run(app, ctx) {
    await app.toLibrary();
    const [vod] = await app.addFiles([longSpeech(path.join(ctx.out, "fixtures"))]);
    await until("the file read", async () => (await app.invoke("list_vods"))[0]?.duration > 540, MINUTE);
    const edit = async (ranges) => {
      const { id } = await app.invoke("create_edit");
      for (const [start, end] of ranges)
        await app.invoke("add_range_to_edit", { editId: id, vodId: vod.id, start, end, title: "" });
      return id;
    };
    const short = await edit(SHORT);
    const long = await edit([LONG]);
    await app.invoke("delete_vod", { id: vod.id, deleteVideo: false, anyway: false });
    const listed = async () => (await app.invoke("list_vods")).some((v) => v.id === vod.id);
    await until("the VOD out of the library", async () => !(await listed()), SAVED);

    const open = async (id) => {
      await app.click(`.vod.edit[data-key="-${id}"] button.main`);
      await until(
        "the edit's transcript",
        () =>
          app.js(
            `return !!document.querySelector(arguments[0]) && !!document.querySelector("#transcript")`,
            `.vod.edit.selected[data-key="-${id}"]`,
          ),
        MINUTE,
      );
    };
    const transcript = () => app.js(`return document.querySelector("#transcript").innerText.replace(/\\s+/g, " ")`);
    const button = (text) =>
      app.js(
        `const b = [...document.querySelectorAll("#transcript button")].find((b) => b.textContent.trim() === arguments[0]);
         b?.click(); return !!b`,
        text,
      );
    const jobs = async () => (await app.invoke("list_jobs")).filter((j) => j.kind === "transcribe");

    // All of a short one.
    await open(short);
    await until(
      "Transcribe this edit offered",
      async () => (await transcript()).includes("Transcribe this edit"),
      MINUTE,
    );
    if (!(await button("Transcribe this edit"))) throw new Error(`no button: ${await transcript()}`);
    const asked = await until("its job", async () => (await jobs())[0], SAVED, { every: 50 });
    if (asked.id !== short || (await jobs()).length !== 1)
      throw new Error(`the jobs are ${JSON.stringify(await jobs())}, not one for edit ${short}`);
    await until("it to be done", async () => (await jobs()).length === 0, 5 * MINUTE);
    const lines = await app.invoke("edit_lines", { id: short });
    // On the edit's timeline the stretches are one after the other.
    let at = 0;
    for (const [start, end] of SHORT) {
      const to = at + end - start;
      const here = lines.filter((l) => l.end > at + EDGE && l.start < to - EDGE);
      if (!here.length) throw new Error(`no lines at ${at} to ${to} s of the edit: ${JSON.stringify(lines)}`);
      at = to;
    }
    const [{ stretches }] = await app.invoke("edit_stretches", { id: short });
    const beyond = stretches.filter((s) => !SHORT.some(([a, b]) => s.start >= a - EDGE && s.end <= b + EDGE));
    if (beyond.length) throw new Error(`more than the edit plays was transcribed: ${JSON.stringify(beyond)}`);
    await until(
      "its lines shown, nothing left to transcribe",
      async () => {
        const shown = await transcript();
        return shown.includes(lines[0].text.trim().slice(0, 12)) && !/not transcribed|Transcrib/i.test(shown);
      },
      10_000,
    ).catch(async (e) => {
      throw new Error(`${e.message}: ${(await transcript()).slice(0, 400)}`);
    });
    ctx.log(`asked from the edit, its VOD gone: ${lines.length} lines in its ${SHORT.length} stretches, nothing else`);

    // A long one, stopped.
    await open(long);
    await until(
      "Transcribe this edit offered",
      async () => (await transcript()).includes("Transcribe this edit"),
      MINUTE,
    );
    await button("Transcribe this edit");
    await until("its first lines", async () => (await app.invoke("edit_lines", { id: long })).length > 0, 5 * MINUTE, {
      every: 100,
    });
    await until("Stop pressed", () => button("Stop"), 10_000, { every: 50 });
    await until("its job gone", async () => (await jobs()).length === 0, MINUTE);
    const kept = await app.invoke("edit_lines", { id: long });
    if (!kept.length) throw new Error("the lines so far went");
    const last = kept.at(-1).end;
    if (last > LONG[1] - LONG[0] - 30) throw new Error(`it was transcribed to ${last} s before it was stopped`);
    await until(
      "the rest offered again",
      async () => /not transcribed · Transcribe/.test(await transcript()),
      10_000,
    ).catch(async (e) => {
      throw new Error(`${e.message}: ${(await transcript()).slice(-400)}`);
    });
    if (await listed()) throw new Error("the VOD is back in the library");
    ctx.log(`stopped at ${Math.round(last)} s of ${LONG[1] - LONG[0]}: ${kept.length} lines kept, the rest offered`);
  },
};
