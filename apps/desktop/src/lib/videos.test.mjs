// Whole videos downloading (videos.svelte.ts), with the app faked: compiled
// as the app's build does; the list of downloads answers when the test
// says, and the test sends the app's events.
// node --test apps/desktop/src/lib/videos.test.mjs
import assert from "node:assert/strict";
import { register } from "node:module";
import { test } from "node:test";

const fakes = {
  "./api": `export const api = globalThis.fake.api; export const events = globalThis.fake.events;`,
  "./demo": `export const DEMO = false;`,
};
const hooks = `
import { stripTypeScriptTypes } from "node:module";
import { readFile } from "node:fs/promises";
import { compileModule } from ${JSON.stringify(import.meta.resolve("svelte/compiler"))};
const fakes = ${JSON.stringify(fakes)};
export async function resolve(specifier, context, next) {
  if (context.parentURL?.endsWith("/videos.svelte.ts") && fakes[specifier])
    return { url: "data:text/javascript," + encodeURIComponent(fakes[specifier]), shortCircuit: true };
  return next(specifier, context);
}
export async function load(url, context, next) {
  if (!url.endsWith(".svelte.ts")) return next(url, context);
  const source = stripTypeScriptTypes(await readFile(new URL(url), "utf8"), { mode: "transform" });
  const { js } = compileModule(source, { filename: url, generate: "client" });
  return { format: "module", source: js.code, shortCircuit: true };
}`;
register("data:text/javascript," + encodeURIComponent(hooks), import.meta.url);

/** @type {(p: { id: number, progress: number | null, error: string | null, streamed: boolean }) => void} */
let progress = () => {};
/** @type {(ids: number[]) => void} */
let listed = () => {};
globalThis.fake = {
  api: {
    videoDownloads: () => new Promise((resolve) => (listed = resolve)),
    keepVideo: () => Promise.resolve(),
  },
  events: {
    /** @param {typeof progress} cb */
    videoProgress: (cb) => ((progress = cb), Promise.resolve(() => {})),
  },
};
const settle = () => new Promise((resolve) => setTimeout(resolve, 0));

const { givenAsks, videoDownloads, videosLeft } = await import("./videos.svelte.ts");

test("a download that ended before the list of downloads answers isn't shown waiting", async () => {
  videoDownloads.start();
  // Listed while it ran; its end reaches the page first.
  progress({ id: 3, progress: null, error: null, streamed: false });
  listed([3, 4]);
  await settle();
  assert.deepEqual([...videoDownloads.progress], [[4, 0]]);
});

// Play while transcribing all of a VOD downloads its video (src-tauri
// videos.rs `take_turn`): Play waits for that download, said to play once
// it's in, and ends without an error once the video is kept.
test("play behind a transcription's download shows it downloading, then plays", async () => {
  videoDownloads.start();
  await videoDownloads.keep(7);
  progress({ id: 7, progress: 0, error: null, streamed: false });
  assert.equal(videoDownloads.progress.get(7), 0);
  assert.ok(videoDownloads.playsOnceIn.has(7), "shown as playing only once it's in");
  progress({ id: 7, progress: null, error: null, streamed: false });
  assert.ok(!videoDownloads.progress.has(7) && !videoDownloads.playsOnceIn.has(7));
  assert.ok(!videoDownloads.errors.has(7), "an error shown");
});

// Settings › Storage, after Delete all downloaded videos (src-tauri videos.rs `Left`).
test("the videos Delete all left are told, those still to come too", () => {
  assert.equal(videosLeft({ stopping: 0, coming: 0, unkept: 0, given: 0 }), null);
  assert.equal(
    videosLeft({ stopping: 1, coming: 0, unkept: 0, given: 0 }),
    "1 kept: its transcription is still stopping. Try again in a moment.",
  );
  assert.equal(
    videosLeft({ stopping: 0, coming: 1, unkept: 0, given: 0 }),
    "1 is still to come: transcribing its VOD downloads it.",
  );
  assert.equal(
    videosLeft({ stopping: 2, coming: 3, unkept: 0, given: 0 }),
    "2 kept: their transcriptions are still stopping. Try again in a moment. " +
      "3 are still to come: transcribing their VODs downloads them.",
  );
  assert.equal(
    videosLeft({ stopping: 0, coming: 0, unkept: 1, given: 0 }),
    "1 kept: what your edits use of it couldn't be kept (a full disk, say, or one that isn't connected). Try again later.",
  );
  assert.equal(
    videosLeft({ stopping: 0, coming: 0, unkept: 0, given: 1 }),
    "1 video once dragged into another app stays in the videos folder, as that app may still be using it. " +
      "Delete it there if you don't need it.",
  );
  assert.equal(
    videosLeft({ stopping: 1, coming: 0, unkept: 0, given: 3 }),
    "1 kept: its transcription is still stopping. Try again in a moment. " +
      "3 videos once dragged into other apps stay in the videos folder, as those apps may still be using them. " +
      "Delete them there if you don't need them.",
  );
});

// Settings › Storage, before Delete all downloaded videos.
test("Delete all says how many videos were dragged into other apps, if any", () => {
  assert.equal(givenAsks(0), "");
  assert.equal(givenAsks(1), "\n\n1 of them was once dragged into another app, which may still be using the file.");
  assert.equal(givenAsks(2), "\n\n2 of them were once dragged into other apps, which may still be using the files.");
});

// VodRow.svelte's download button says: "Couldn't download the video: <why> Click to try again.". It read "Couldn't
// download the video: Couldn't get this video: Did not get any data blocks Click to try again.".
test("why a video didn't download is a sentence that doesn't say again that it didn't", () => {
  const said = (/** @type {string} */ error) => {
    progress({ id: 9, progress: null, error, streamed: false });
    return videoDownloads.errors.get(9);
  };
  assert.equal(said("Couldn't get this video: Did not get any data blocks"), "Did not get any data blocks.");
  assert.equal(said("That video is private."), "That video is private.");
});
