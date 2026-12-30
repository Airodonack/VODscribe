// What says VODscribe's own ffmpeg is downloading while it waits for it
// (ffmpeg.svelte.ts): a VOD's row, the transcript's row of a part asked for, a
// clip's pill; the jobs list's words are jobs.test.mjs's, the players' are
// Player.test.mjs's and EditView.test.mjs's. Each component's script as it is
// but for its markup, there being no page to draw it on here, with the real
// stores and api.ts, and the shell faked.
// node --test apps/desktop/src/lib/ffmpeg.test.mjs
import assert from "node:assert/strict";
import { register } from "node:module";
import { afterEach, test } from "node:test";

/** What a spec looks at in each. */
const looks = {
  VodRow: "{ getting: () => getting, keeping: () => keepingSays }",
  // (It's on no page.)
  Transcript: "{ requestLabel }; root = { closest: () => null, clientWidth: 600, getClientRects: () => [{}] }",
  ClipStrip: "{ describe }",
};
const component = "export default function Part() {}";
const fakes = {
  "@tauri-apps/api/core": `export const invoke = (...a) => globalThis.shell.invoke(...a);
    export const convertFileSrc = (path) => path, isTauri = () => true;`,
  "@tauri-apps/api/event": `export const listen = (...a) => globalThis.shell.listen(...a);`,
};
const hooks = `
import { existsSync } from "node:fs";
import { stripTypeScriptTypes } from "node:module";
import { readFile } from "node:fs/promises";
import { compile, compileModule } from ${JSON.stringify(import.meta.resolve("svelte/compiler"))};
const fakes = ${JSON.stringify(fakes)}, looks = ${JSON.stringify(looks)}, component = ${JSON.stringify(component)};
export async function resolve(specifier, context, next) {
  if (fakes[specifier])
    return { url: "data:text/javascript," + encodeURIComponent(fakes[specifier]), shortCircuit: true };
  // Svelte's own as in a window: its effects don't run in the one for a server.
  const at = { ...context, conditions: ["browser", ...context.conditions] };
  if (!/^\\.\\.?\\//.test(specifier) || !context.parentURL?.includes("/src/lib/")) return next(specifier, at);
  const url = new URL(specifier, context.parentURL);
  return next(/\\.(ts|mjs)$/.test(specifier) || existsSync(url) ? specifier : specifier + ".ts", at);
}
export async function load(url, context, next) {
  if (!url.includes("/src/lib/")) return next(url, context);
  const module = (source) => ({ format: "module", source, shortCircuit: true });
  if (url.endsWith(".svelte")) {
    const source = await readFile(new URL(url), "utf8");
    const look = looks[url.match(/([^/]*)\\.svelte$/)[1]];
    const script = source.match(/<script lang="ts">([^]*?)<\\/script>/)[1];
    const parts = (source.match(/<script (lang="ts" module|module lang="ts")>[^]*?<\\/script>/) ?? [""])[0];
    if (!look && !parts) return module(component);
    const text = parts + '<script lang="ts">' + (look ? script + "\\nexport const look = " + look : "") + "</script>";
    return module(compile(text, { filename: url, generate: "client" }).js.code);
  }
  if (!url.endsWith(".ts")) return next(url, context);
  const source = stripTypeScriptTypes(await readFile(new URL(url), "utf8"), { mode: "transform" });
  return module(url.endsWith(".svelte.ts") ? compileModule(source, { filename: url, generate: "client" }).js.code : source);
}`;
register("data:text/javascript," + encodeURIComponent(hooks), import.meta.url);

const settle = () => new Promise((resolve) => setTimeout(resolve, 5));
/** The page's window, as far as the scripts use it. @type {any} */
const page = globalThis;
const events = { addEventListener() {}, removeEventListener() {} };
page.window = { ...events, matchMedia: () => ({ ...events, matches: false }) };
page.document = { ...events, querySelector: () => null };
page.requestAnimationFrame = () => 0;
page.cancelAnimationFrame = () => {};
page.ResizeObserver = class {
  observe() {}
  disconnect() {}
};

/** A part of VOD 7, and all of it, asked to be transcribed. */
const part = { id: 1, vod_id: 7, start: 60, end: 120, status: "downloading", progress: 0, reached: null, error: null };
const whole = { ...part, id: 2, start: 0, end: null };
/** The VOD, at `stretch`. @param {number} stretch */
const vod = (stretch) => ({
  id: 7,
  title: "Day 3",
  platform: "dailymotion",
  duration: 600,
  media: false,
  status: "downloading",
  progress: 0,
  stretch,
  waiting: 0,
  transcribed: "none",
  error: null,
});
/** What the app answers, by command; else an empty list. @type {Record<string, unknown>} */
const answers = {
  transcript_stretches: [part, whole],
  chat_overview: { count: 0, histogram: [], events: [] },
  get_timeline: { layers: [], events: [], marks: { user: true, imported: true } },
};
/** @type {Map<string, Set<(e: { payload: unknown }) => void>>} */
const listeners = new Map();
page.shell = {
  /** @param {string} name */
  invoke: async (name) => answers[name] ?? [],
  /** @param {string} name @param {(e: { payload: unknown }) => void} handler */
  async listen(name, handler) {
    listeners.set(name, (listeners.get(name) ?? new Set()).add(handler));
    return () => listeners.get(name)?.delete(handler);
  },
};
/** The app says `name` of `payload`. @param {string} name @param {unknown} payload */
const tell = async (name, payload) => {
  listeners.get(name)?.forEach((handler) => handler({ payload }));
  await settle();
};

const { effect_root } = await import(/** @type {string} */ ("svelte/internal/client"));
const { ffmpeg } = await import("./ffmpeg.svelte.ts");
const { clips } = await import("./clips.svelte.ts");
const { videoDownloads } = await import("./videos.svelte.ts");
const { default: VodRow } = await import("./VodRow.svelte");
const { default: Transcript } = await import("./Transcript.svelte");
const { default: ClipStrip } = await import("./ClipStrip.svelte");
ffmpeg.start();

const SAID = "Downloading ffmpeg, 34%";
/** @type {(() => void)[]} */
let ends = [];
afterEach(async () => {
  ends.forEach((end) => end());
  ends = [];
  await tell("ffmpeg-progress", null);
});

/** What a spec looks at in `Part`, with `props`. @param {unknown} Part @param {object} props @returns {Promise<any>} */
async function shown(Part, props) {
  /** @type {any} */
  let made;
  ends.push(effect_root(() => void (made = /** @type {any} */ (Part)(null, props))));
  await settle();
  return made.look;
}

// Source: VodRow.svelte `getting`: "Its sound is read with an ffmpeg that's to come first"; stretches.ts `partToCome`.
test("a VOD's row says ffmpeg is downloading for a part to transcribe, not for all of it", async () => {
  const row = await shown(VodRow, { vod: vod(part.id) });
  const all = await shown(VodRow, { vod: vod(whole.id) });
  assert.equal(row.getting(), null, "it's here");
  await tell("ffmpeg-progress", 0.34);
  assert.deepEqual([row.getting(), all.getting()], [SAID, null]);
  await tell("ffmpeg-progress", null);
  assert.equal(row.getting(), null, "it's in");
});

// Source: VodRow.svelte `keepingSays`: "One that plays as it comes in is read with an ffmpeg that may be to come first".
test("the button of a video downloading says ffmpeg is, till some of the video is in", async () => {
  const row = await shown(VodRow, { vod: vod(part.id) });
  await tell("ffmpeg-progress", 0.34);
  await tell("video-progress", { id: 7, progress: 0, error: null, streamed: true });
  assert.equal(row.keeping(), SAID);
  await tell("video-progress", { id: 7, progress: 0, error: null, streamed: false });
  assert.equal(row.keeping(), "Downloading the video, 0%", "downloaded whole, it needs none");
  await tell("video-progress", { id: 7, progress: 0.2, error: null, streamed: true });
  assert.equal(row.keeping(), "Downloading the video, 20%");
});

// Source: VodRow.svelte `keepingSays`; videos.rs downloads one whole at a time, the next at 0 till its turn.
test("the button of a video just asked for says ffmpeg is downloading only if its site has no player", async () => {
  const row = await shown(VodRow, { vod: vod(part.id) });
  const youtube = await shown(VodRow, { vod: { ...vod(part.id), platform: "youtube" } });
  await tell("ffmpeg-progress", 0.34);
  // As `keep()` leaves it till the first news of its download.
  videoDownloads.progress.set(7, 0);
  assert.deepEqual([row.keeping(), youtube.keeping()], [SAID, "Downloading the video, 0%"]);
  videoDownloads.progress.delete(7);
});

// Source: Transcript.svelte `requestLabel`.
test("the transcript's row of a part asked for says ffmpeg is downloading, not that of all of it", async () => {
  const look = await shown(Transcript, { vod: vod(part.id), onplay() {} });
  assert.equal(look.requestLabel(part), "Downloading 0%");
  await tell("ffmpeg-progress", 0.34);
  assert.deepEqual([look.requestLabel(part), look.requestLabel(whole)], [SAID, "Downloading 0%"]);
});

// Source: ClipStrip.svelte `describe`.
test("a clip's pill says ffmpeg is downloading, till some of the clip is made", async () => {
  const look = await shown(ClipStrip, { vod: vod(part.id) });
  const clip = { id: 5, status: "cutting", title: "A clip" };
  await tell("ffmpeg-progress", 0.34);
  assert.equal(look.describe(clip), SAID);
  assert.equal(look.describe({ ...clip, status: "waiting" }), "Waiting to be made");
  clips.progress.set(5, 0.1);
  assert.equal(look.describe(clip), "Making the clip…");
  clips.progress.delete(5);
});
