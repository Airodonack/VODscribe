// What transcribing downloads, as the page sees it (speechModel.svelte.ts),
// the page's store loaded as the app's build does, with the shell behind it
// faked: what each waits for, the question before the first transcription and
// what each answer does. What the app answers and downloads is desktop
// speech_model/tests.rs's.
// node --test apps/desktop/src/lib/speechModel.test.mjs
import assert from "node:assert/strict";
import { test } from "node:test";
import { loadStoresWithShell } from "./shellFake.mjs";

loadStoresWithShell();

/** The shell's news of the jobs: api.ts listens once, for every copy of the store. @type {(e: { payload: any[] }) => void} */
let told = () => {};
let copies = 0;
/** The saved device: the settings' store is one for every copy of this one. */
let device = "cpu";
/**
 * The store, new, and the shell's side of it: `news` tells it the jobs,
 * `answer` answers its first look at them, and `answers` each command.
 * @param {Record<string, (args: any) => any>} [answers]
 */
async function followed(answers = {}) {
  /** @type {{ cmd: string, args: any }[]} */
  const asked = [];
  /** @type {(jobs: any[]) => void} */
  let answer = () => {};
  /** @type {any} */ (globalThis).shell = {
    listen: async (/** @type {string} */ name, /** @type {any} */ handler) => {
      if (name === "jobs") told = handler;
      return () => {};
    },
    invoke: async (/** @type {string} */ cmd, /** @type {any} */ args) => {
      asked.push({ cmd, args });
      if (answers[cmd]) return answers[cmd](args);
      if (cmd === "get_settings") return { device, theme: "system" };
      if (cmd === "set_settings") device = args.settings.device;
      return cmd === "list_jobs" ? new Promise((resolve) => (answer = resolve)) : undefined;
    },
  };
  const { speechModel } = await import(`./speechModel.svelte.ts?copy=${copies++}`);
  speechModel.start();
  const settled = () => new Promise((r) => setImmediate(r));
  await settled();
  return {
    speechModel,
    asked,
    /** The commands asked since, less the reads. */
    did: () =>
      asked.map((a) => a.cmd).filter((cmd) => !["list_jobs", "get_settings", "settings_set_aside"].includes(cmd)),
    news: (/** @type {any[]} */ jobs) => told({ payload: jobs }),
    answer: async (/** @type {any[]} */ jobs) => (answer(jobs), await settled()),
  };
}

const clip = { kind: "clip", id: 1, label: "Clip", running: true, progress: null, error: null, awaited: false };
const model = { kind: "model", id: 0, label: "Speech model", running: true, progress: 0.4, error: null, awaited: true };
const addon = { ...model, kind: "addon", label: "GPU add-on" };
const failed = { running: false, progress: null, error: "http status: 503" };
const ready = { status: /** @type {const} */ ("ready"), error: null };
const refused = { ...ready, error: "Your graphics card has too little memory free." };

/** speechModel.svelte.ts `wait`: "What `request` waits for ...; null, nothing that downloads". */
test("a transcription waits while its download is in the list, and no longer", async () => {
  const { speechModel, news, answer } = await followed();
  assert.equal(speechModel.wait(ready), null);
  await answer([clip, model]);
  assert.deepEqual(speechModel.wait(ready), { what: "speech model", failed: null });
  assert.equal(speechModel.wait({ status: "queued", error: null }), null, "its audio isn't here");
  news([clip, { ...model, ...failed }]);
  assert.deepEqual(speechModel.wait(ready), { what: "speech model", failed: "http status: 503" });
  news([{ ...addon, ...failed }]);
  assert.deepEqual(speechModel.wait(ready), { what: "GPU add-on", failed: "http status: 503" });
  news([clip]);
  assert.equal(speechModel.wait(ready), null);
});

/** speechModel.svelte.ts `wait`, `#awaitedBy`: "One the graphics card didn't take waits for the speech model". */
test("with the graphics card in use only what it didn't take waits for the speech model", async () => {
  const { speechModel, news } = await followed();
  news([{ ...model, awaited: false }]);
  assert.equal(speechModel.wait(ready), null);
  assert.deepEqual(speechModel.wait(refused), { what: "speech model", failed: null });
  // The add-on downloading beside it, asked for in Settings, holds none up.
  news([{ ...addon, awaited: false }]);
  assert.deepEqual([speechModel.wait(ready), speechModel.wait(refused)], [null, null]);
});

/** speechModel.svelte.ts `start`: "News that comes before the first list is newer than it". */
test("news of the download isn't undone by the first list answered late", async () => {
  const { speechModel, news, answer } = await followed();
  news([]);
  await answer([model]);
  assert.equal(speechModel.wait(ready), null);
});

/** speechModel.svelte.ts `retry`: "Downloads again what `request` waits for, which failed". */
test("trying again downloads the one that failed", async () => {
  const { speechModel, news, asked } = await followed();
  news([{ ...model, ...failed }]);
  speechModel.retry(ready);
  assert.equal(asked.at(-1)?.cmd, "download_speech_model");
  news([{ ...addon, ...failed }]);
  speechModel.retry(ready);
  assert.equal(asked.at(-1)?.cmd, "install_gpu_pack");
});

const MODEL = 949_807_475;
const card = { name: "NVIDIA GeForce RTX 3080", bytes: 3_104_000_000 };
/** The system's box, answered by `button`; what it said and its buttons are in `said`. */
const box = (/** @type {string | null} */ button, /** @type {any[]} */ said = []) => ({
  "plugin:dialog|message": (/** @type {any} */ args) => (said.push(args), button ?? "Cancel"),
});

/** speechModel.svelte.ts `whenReady`: "with what it needs here or on its way". */
test("with nothing to download a transcription is asked for with no question", async () => {
  const { speechModel, did } = await followed({ transcription_needs: () => null });
  assert.equal(await speechModel.whenReady(async () => "asked"), "asked");
  assert.deepEqual(did(), ["transcription_needs"]);
});

/** The words decided for a computer without a graphics card it can use (0.7.5). */
test("without a graphics card the first transcription asks to download for the processor", async () => {
  device = "cpu";
  /** @type {any[]} */
  const said = [];
  const needs = () => ({ processor_bytes: MODEL, card: null });
  const { speechModel, did } = await followed({ transcription_needs: needs, ...box("Download", said) });
  assert.equal(await speechModel.whenReady(async () => "asked"), "asked");
  assert.equal(said[0].message, "Transcribing needs a one-time download of about 950 MB.");
  assert.deepEqual(said[0].buttons, { OkCancelCustom: ["Download", "Cancel"] });
  assert.deepEqual(did(), ["transcription_needs", "plugin:dialog|message", "download_speech_model"]);
});

/** The words decided where there's a graphics card it can use (0.7.5); the choice is Settings' "Transcribe with". */
test("with a graphics card the first transcription asks which to download, and the answer is the setting", async () => {
  const needs = () => ({ processor_bytes: MODEL, card });
  for (const [button, chosen, download] of [
    ["Use graphics card", "gpu", "install_gpu_pack"],
    ["Use processor", "cpu", "download_speech_model"],
  ]) {
    /** @type {any[]} */
    const said = [];
    const { speechModel, did } = await followed({ transcription_needs: needs, ...box(button, said) });
    assert.equal(await speechModel.whenReady(async () => "asked"), "asked");
    assert.equal(
      said[0].message,
      "Transcribing needs a one-time download.\n\nYour graphics card (NVIDIA GeForce RTX 3080) is several times " +
        "faster, and needs about 3.1 GB. Your processor needs about 950 MB.",
    );
    assert.deepEqual(said[0].buttons, { YesNoCancelCustom: ["Use graphics card", "Use processor", "Cancel"] });
    // The setting first: the app downloads for what's chosen.
    assert.deepEqual(did(), ["transcription_needs", "plugin:dialog|message", "set_settings", download]);
    assert.equal(device, chosen);
  }
});

/** speechModel.svelte.ts `whenReady`: "or never, if they cancel"; the plan: "Cancel queues nothing". */
test("canceled, nothing is asked for and nothing changes", async () => {
  for (const found of [null, card]) {
    const needs = () => ({ processor_bytes: MODEL, card: found });
    const { speechModel, did } = await followed({ transcription_needs: needs, ...box(null) });
    let ran = false;
    await speechModel.whenReady(async () => (ran = true));
    assert.equal(ran, false);
    assert.deepEqual(did(), ["transcription_needs", "plugin:dialog|message"]);
  }
});

/** speechModel.svelte.ts `whenReady`: "there's one question, however many times T is pressed". */
test("asked for again while the question is up, both wait for the one answer", async () => {
  /** @type {(button: string) => void} */
  let click = () => {};
  let boxes = 0;
  const { speechModel } = await followed({
    transcription_needs: () => (boxes ? null : { processor_bytes: MODEL, card: null }),
    "plugin:dialog|message": () => (boxes++, new Promise((resolve) => (click = resolve))),
  });
  /** @type {number[]} */
  const ran = [];
  const all = [1, 2, 3].map((n) => speechModel.whenReady(async () => void ran.push(n)));
  await new Promise((r) => setTimeout(r, 20));
  assert.deepEqual([boxes, ran], [1, []]);
  click("Download");
  await Promise.all(all);
  assert.deepEqual([boxes, ran], [1, [1, 2, 3]]);
  await speechModel.whenReady(async () => void ran.push(4));
  assert.deepEqual([boxes, ran], [1, [1, 2, 3, 4]], "asked once more, and there's nothing to ask");
});

/** speechModel.svelte.ts `#ask`: "Not saved, it would download one and wait for the other". */
test("a choice that can't be saved downloads nothing, and says why", async () => {
  device = "cpu";
  const { speechModel, did } = await followed({
    transcription_needs: () => ({ processor_bytes: MODEL, card }),
    ...box("Use graphics card"),
    set_settings: () => Promise.reject("Your settings can't be saved."),
  });
  await assert.rejects(
    speechModel.whenReady(async () => assert.fail("asked for")),
    (e) => String(e) === "Your settings can't be saved.",
  );
  assert.ok(!did().includes("install_gpu_pack"));
});

/** speechModel.svelte.ts `useProcessor`: "with what it downloads first". */
test("the offer of the processor says what it downloads, and nothing once it's here", async () => {
  let left = MODEL;
  const { speechModel } = await followed({ processor_bytes: () => left });
  speechModel.readLeft();
  await new Promise((r) => setImmediate(r));
  assert.equal(speechModel.useProcessor, "Use processor (950 MB)");
  left = 0;
  speechModel.readLeft();
  await new Promise((r) => setImmediate(r));
  assert.equal(speechModel.useProcessor, "Use processor");
});
