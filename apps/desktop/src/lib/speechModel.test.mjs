// The speech model's download as the transcriptions waiting for it see it
// (speechModel.svelte.ts), the page's store loaded as the app's build does,
// with the shell behind it faked: the jobs list answers when the test says.
// node --test apps/desktop/src/lib/speechModel.test.mjs
import assert from "node:assert/strict";
import { test } from "node:test";
import { loadStoresWithShell } from "./shellFake.mjs";

loadStoresWithShell();

/** The shell's news of the jobs: api.ts listens once, for every copy of the store. @type {(e: { payload: any[] }) => void} */
let told = () => {};
let copies = 0;
/** The store, new, and the shell's side of it: `news` tells it the jobs, `answer` answers its first look at them. */
async function followed() {
  /** @type {{ cmd: string, args: any }[]} */
  const asked = [];
  /** @type {(jobs: any[]) => void} */
  let answer = () => {};
  /** @type {any} */ (globalThis).shell = {
    listen: async (/** @type {string} */ name, /** @type {any} */ handler) => {
      if (name === "jobs") told = handler;
      return () => {};
    },
    invoke: (/** @type {string} */ cmd, /** @type {any} */ args) => {
      asked.push({ cmd, args });
      return cmd === "list_jobs" ? new Promise((resolve) => (answer = resolve)) : Promise.resolve();
    },
  };
  const { speechModel } = await import(`./speechModel.svelte.ts?copy=${copies++}`);
  speechModel.start();
  const settled = () => new Promise((r) => setImmediate(r));
  await settled();
  return {
    speechModel,
    asked,
    news: (/** @type {any[]} */ jobs) => told({ payload: jobs }),
    answer: async (/** @type {any[]} */ jobs) => (answer(jobs), await settled()),
  };
}

const clip = { kind: "clip", id: 1, label: "Clip", running: true, progress: null, error: null };
const coming = { kind: "model", id: 0, label: "Speech model", running: true, progress: 0.4, error: null };
const failed = { ...coming, running: false, progress: null, error: "http status: 503" };

/** speechModel.svelte.ts `wait`: "What a transcription waits for it to do; null, nothing". */
test("a transcription waits while the model's download is in the list, and no longer", async () => {
  const { speechModel, news, answer } = await followed();
  assert.equal(speechModel.wait, null);
  await answer([clip, coming]);
  assert.deepEqual([speechModel.wait, speechModel.error], ["coming", null]);
  news([clip, failed]);
  assert.deepEqual([speechModel.wait, speechModel.error], ["failed", "http status: 503"]);
  news([clip]);
  assert.deepEqual([speechModel.wait, speechModel.error], [null, null]);
});

/** speechModel.svelte.ts `start`: "News that comes before the first list is newer than it". */
test("news of the download isn't undone by the first list answered late", async () => {
  const { speechModel, news, answer } = await followed();
  news([]);
  await answer([coming]);
  assert.equal(speechModel.wait, null);
});

/** speechModel.svelte.ts `retry`: "Tries it again": asked for by the user, though it was canceled. */
test("trying again asks for the model as the user does", async () => {
  const { speechModel, asked } = await followed();
  speechModel.retry();
  assert.deepEqual(asked.at(-1), { cmd: "download_speech_model", args: { asked: true } });
});
