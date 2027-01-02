// Removing a VOD, and deleting its downloaded video (removal.svelte.ts), with
// the app faked: compiled as the app's build does (types stripped, then
// Svelte's runes); Remove answers when the test says.
// node --test apps/desktop/src/lib/removal.test.mjs
import assert from "node:assert/strict";
import { register } from "node:module";
import { test } from "node:test";

// removal.svelte.ts's imports from the app are the fakes below; platform.ts is the .ts file it is.
const fakes = {
  "./api": `export const api = globalThis.fake.api;`,
  "./ask": `export const choose = async (...asked) => (globalThis.fake.asked.push(asked), globalThis.fake.choice);`,
  "./edits.svelte": `export const edits = { forVod: () => globalThis.fake.edits };`,
};
const hooks = `
import { stripTypeScriptTypes } from "node:module";
import { readFile } from "node:fs/promises";
import { compileModule } from ${JSON.stringify(import.meta.resolve("svelte/compiler"))};
const fakes = ${JSON.stringify(fakes)};
export async function resolve(specifier, context, next) {
  if (context.parentURL?.endsWith("/removal.svelte.ts") && fakes[specifier])
    return { url: "data:text/javascript," + encodeURIComponent(fakes[specifier]), shortCircuit: true };
  if (specifier.startsWith("./") && !/\\.[a-z]+$/.test(specifier) && context.parentURL?.startsWith("file:"))
    return next(specifier + ".ts", context);
  return next(specifier, context);
}
export async function load(url, context, next) {
  if (!url.endsWith(".svelte.ts")) return next(url, context);
  const source = stripTypeScriptTypes(await readFile(new URL(url), "utf8"), { mode: "transform" });
  const { js } = compileModule(source, { filename: url, generate: "client" });
  return { format: "module", source: js.code, shortCircuit: true };
}`;
register("data:text/javascript," + encodeURIComponent(hooks), import.meta.url);

/** Remove's answer, given when the test says. @type {(value: string | null) => void} */
let answer = () => {};
const fake = {
  api: {
    /** @param {unknown[]} args */
    deleteVod: (...args) => (fake.removes.push(args), new Promise((resolve) => (answer = resolve))),
    /** The app's answers to Delete video, in order. @param {number} id @param {object} told @param {boolean} anyway */
    deleteVideo: async (id, told, anyway) => (fake.deletes.push([id, told, anyway]), fake.answers.shift() ?? null),
  },
  /** What each Remove was asked: the VOD, its video too, anyway. @type {unknown[][]} */
  removes: [],
  /** What each Delete video was asked: the VOD, what the user was told, anyway. @type {[number, object, boolean][]} */
  deletes: [],
  /** @type {(string | null)[]} */
  answers: [],
  /** @type {string[][]} */
  asked: [],
  /** The button pressed; null for the last one, or Escape (ask.ts `choose`). @type {string | null} */
  choice: null,
  /** @type {{ title: string }[]} */
  edits: [],
};
Object.assign(globalThis, { fake });
/** What the user was told of videos given to other apps (api.ts `GivenVideos`). */
const TOLD = { vods: [7], drags: 1 };
const settle = () => new Promise((resolve) => setTimeout(resolve, 0));

const { removing, removeVod, deletingVideo, deleteKeptVideo } = await import("./removal.svelte.ts");

// vods.rs `delete_vod`: added back while it waits for the VOD's work, Remove
// sends its row as it is now, not the news that it's gone.
test("a VOD whose Remove has answered isn't shown being removed, though no news came that it's gone", async () => {
  const vod = /** @type {any} */ ({ id: 7, title: "A talk" });
  const removed = removeVod(vod, true, () => assert.fail("no error was given"));
  assert.ok(removing.has(7), "not shown being removed while Remove runs");
  answer(null);
  await removed;
  await settle();
  assert.ok(!removing.has(7), "still shown being removed once Remove answered");
});

// "Under way already, it does nothing."
test("a video being deleted is shown so till it's gone, and isn't asked for twice", async () => {
  const vod = /** @type {any} */ ({ id: 7, title: "A talk" });
  Object.assign(fake, { answers: [null], deletes: [] });
  const deleted = deleteKeptVideo(vod, TOLD);
  assert.ok(deletingVideo.has(7), "not shown while its video is deleted");
  const again = deleteKeptVideo(vod, TOLD);
  assert.ok(deletingVideo.has(7), "taken for over by the second ask");
  await Promise.all([deleted, again]);
  assert.deepEqual(fake.deletes, [[7, TOLD, false]]);
  assert.ok(!deletingVideo.has(7), "still shown once it's gone");
});

// vods.rs `delete_video`: "if it can't be (a full disk), nothing is deleted
// and the answer is why, for the page to ask what then".
test("a video whose used footage can't be kept is deleted only if it's said to go anyway", async () => {
  const vod = /** @type {any} */ ({ id: 7, title: "A talk" });
  const chosen = async (/** @type {string} */ choice, /** @type {(string | null)[]} */ ...answers) => {
    Object.assign(fake, { choice, answers, asked: [], deletes: [], edits: [{ title: "Best of" }] });
    await deleteKeptVideo(vod, TOLD);
    return fake.deletes;
  };
  assert.deepEqual(await chosen("Try again", "No space left on device", null), [
    [7, TOLD, false],
    [7, TOLD, false],
  ]);
  assert.deepEqual(fake.asked, [
    [
      "The stretches of “A talk” in the edit “Best of” couldn't be kept: No space left on device. " +
        "Deleted anyway, they need downloading again, if the site still has the VOD.",
      "Try again",
      "Delete anyway",
      "Keep the video",
    ],
  ]);
  assert.deepEqual(await chosen("Delete anyway", "No space left on device.", null), [
    [7, TOLD, false],
    [7, TOLD, true],
  ]);
  assert.deepEqual(await chosen("Keep the video", "No space left on device"), [[7, TOLD, false]]);
  assert.deepEqual(await chosen("Keep the video", null), [[7, TOLD, false]]);
  assert.deepEqual(fake.asked, [], "asked though it was deleted");
});

// removal.svelte.ts `removeVod`: "nothing is removed yet and it asks again what to do: called off there, the VOD
// stays". Its last button was "Keep the video", and Escape is that button: the VOD went all the same.
test("a VOD whose stretches in edits can't be kept stays if the question is called off", async () => {
  const vod = /** @type {any} */ ({ id: 7, title: "A talk" });
  Object.assign(fake, { removes: [], asked: [], choice: null, edits: [] });
  const removed = removeVod(vod, true, () => assert.fail("no error was given"));
  answer("No space left on device");
  await settle();
  // Whatever it asked for after, had it gone on.
  answer(null);
  await removed;
  assert.deepEqual(fake.removes, [[7, true, false]], "removed though it was called off");
  assert.ok(!removing.has(7), "still shown being removed");
  assert.deepEqual(fake.asked, [
    [
      "The stretches of “A talk” couldn't be kept: No space left on device. Removing the VOD anyway leaves gaps in them.",
      "Try again",
      "Remove anyway",
      "Keep the VOD",
    ],
  ]);
});
