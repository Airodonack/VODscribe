// A library with the tools and no speech model. Started again on it, nothing
// downloads by itself, and nothing mentions the model. Transcribe on a VOD's
// row asks once: Cancel leaves the VOD as it was, nothing waiting. Asked
// again, Download begins the model's download, which the transcription waits
// for; the jobs list's Cancel stops it and pauses the transcription. With
// the model in, Resume transcribes the VOD with nothing asked.
//
// The model the scenarios share is set aside meanwhile, and put back.

import { existsSync, readdirSync, renameSync, rmSync } from "node:fs";
import path from "node:path";
import { setTimeout as sleep } from "node:timers/promises";

import { MINUTE, SAVED, until } from "../lib/app.mjs";
import { dataDirs } from "../lib/data.mjs";
import { landedTwice } from "../lib/fixtures.mjs";

export default {
  name: "transcribe-asks",
  async run(app, ctx) {
    // With the model (the first scenario downloads it), for the end.
    await app.toLibrary();
    const models = path.join(dataDirs().at(-1), "models");
    const aside = `${models} (set aside)`;
    renameSync(models, aside);
    const back = () => {
      if (!existsSync(aside)) return;
      rmSync(models, { recursive: true, force: true, maxRetries: 20, retryDelay: 250 });
      renameSync(aside, models);
    };
    try {
      app = await ctx.restart();
      await app.toLibrary({ model: false });
      const [vod] = await app.addFiles([landedTwice(path.join(ctx.out, "fixtures"))]);
      const row = `.vod[data-key="${vod.id}"]`;
      const now = async () => (await app.invoke("list_vods")).find((v) => v.id === vod.id);
      const jobs = async () => (await app.invoke("list_jobs")).map((j) => j.kind);
      const transcribe = () => app.click(`${row} .actions button[aria-label="Transcribe"]`);
      // The page asks for what it carries on as it opens: long past that.
      await sleep(3000);
      const unasked = (await jobs()).filter((kind) => kind === "model" || kind === "addon");
      const text = await app.js(`return document.body.innerText`);
      const came = readdirSync(models);
      if (unasked.length || came.length || /speech/i.test(text))
        throw new Error(`unasked: jobs "${unasked}", files "${came}"; the page: ${text}`);

      // Cancel: as if it hadn't been pressed.
      const before = await app.asked();
      await app.answer("Cancel");
      await transcribe();
      await until("the question", async () => (await app.asked()) === before + 1, MINUTE);
      const question = await app.lastAsked();
      const { processor_bytes: bytes, card } = await app.invoke("transcription_needs");
      const size = `${Math.round(bytes / 1e6)} MB`;
      const wanted = card
        ? [`Your graphics card (${card.name}) is several times faster`, `Your processor needs about ${size}.`]
        : [`Transcribing needs a one-time download of about ${size}.`];
      if (!wanted.every((words) => question.includes(words)))
        throw new Error(`it asked "${question}", not ${JSON.stringify(wanted)}`);
      await sleep(1000);
      const left = { status: (await now()).status, jobs: await jobs() };
      if (left.status !== "none" || left.jobs.length)
        throw new Error(`canceled, it asked for something: ${JSON.stringify(left)}`);
      ctx.log(`asked: ${question.replaceAll("\n", " ")}`);

      // Download: the transcription waits for it.
      await app.answer(card ? "Use processor" : "Download");
      await transcribe();
      await until("the speech model to download", async () => (await jobs()).includes("model"), MINUTE);
      const waiting = await until(
        "the transcription to wait for it",
        async () => {
          const { status } = await now();
          return status === "ready" && status;
        },
        MINUTE,
      );
      if ((await app.asked()) !== before + 2) throw new Error("it asked more than once for one press");
      ctx.log(`${waiting}, with ${await jobs()}`);
      await app.invoke("cancel_job", { kind: "model", id: 0 });
      await until("the transcription paused", async () => (await now()).status === "paused", SAVED);
      await until("its download gone", async () => !(await jobs()).includes("model"), MINUTE);

      // The model here: Resume asks nothing.
      back();
      await app.click(`${row} .actions button[aria-label="Resume"]`);
      const done = await until(
        "the transcription",
        async () => {
          const v = await now();
          return ["done", "error"].includes(v.status) && v;
        },
        10 * MINUTE,
      );
      if (done.status === "error") throw new Error(`it failed: ${done.error}`);
      if ((await app.asked()) !== before + 2) throw new Error("it asked, with the model here");
      const lines = (await app.invoke("transcript", { vodId: vod.id })).map((l) => l.text).join(" ");
      if (!/landed/i.test(lines)) throw new Error(`the transcript doesn't have "landed": ${lines.slice(0, 200)}`);
    } finally {
      back();
    }
  },
};
