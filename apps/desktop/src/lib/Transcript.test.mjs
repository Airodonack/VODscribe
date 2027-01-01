// Where the transcript's view goes as it follows the playhead: Transcript.svelte
// as it is but for its markup, there being no page to draw it on here, with
// the real stores, its rows as tall as it guesses them; the shell, and what
// the transcript scrolls in, are faked.
// node --test apps/desktop/src/lib/Transcript.test.mjs
import assert from "node:assert/strict";
import { register } from "node:module";
import { afterEach, test } from "node:test";

// What a spec sees of the transcript, and the button over it: `at` is how far
// below the view's top a moment is, `playing` the line playing.
const look = `{
    top: () => timeAtY(viewY()), at: (time) => yAtTime(time) - viewY(), height: () => offsets[rows.length], follow: followAgain,
    playing: () => offsets[nowRow] - viewY() };
  root = { closest: () => globalThis.scroller, clientWidth: 600, getClientRects: () => [{}], querySelector: () => null };`;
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
const fakes = ${JSON.stringify(fakes)}, look = ${JSON.stringify(look)};
const module = (source) => ({ format: "module", source, shortCircuit: true });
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
  if (url.endsWith(".svelte")) {
    const source = await readFile(new URL(url), "utf8");
    const parts = (source.match(/<script (lang="ts" module|module lang="ts")>[^]*?<\\/script>/) ?? [""])[0];
    const ours = url.endsWith("/Transcript.svelte");
    if (!ours && !parts) return module("export default function Part() {}");
    const script = ours ? source.match(/<script lang="ts">([^]*?)<\\/script>/)[1] + "\\nexport const look = " + look : "";
    return module(compile(parts + '<script lang="ts">' + script + "</script>", { filename: url, generate: "client" }).js.code);
  }
  if (!url.endsWith(".ts")) return next(url, context);
  const source = stripTypeScriptTypes(await readFile(new URL(url), "utf8"), { mode: "transform" });
  return module(url.endsWith(".svelte.ts") ? compileModule(source, { filename: url, generate: "client" }).js.code : source);
}`;
register("data:text/javascript," + encodeURIComponent(hooks), import.meta.url);

/** The page, as far as the scripts use it. @type {any} */
const page = globalThis;
page.requestAnimationFrame = (/** @type {(now: number) => void} */ f) => setImmediate(() => f(performance.now()));
page.cancelAnimationFrame = clearImmediate;
page.window = { addEventListener() {}, removeEventListener() {} };
page.matchMedia = () => ({ matches: false });
page.ResizeObserver = class {
  observe() {}
  disconnect() {}
};
/** All that's asked for, and the frames after it. */
const settle = async () => {
  for (let i = 0; i < 40; i++) await new Promise((resolve) => setImmediate(resolve));
};

/** What the transcript scrolls in, 600 px of it in view: a glide is there at once. */
class Scroller extends EventTarget {
  style = {};
  clientHeight = 600;
  /** How many glides were begun. */
  glides = 0;
  /** @type {any} */
  look = null;
  #top = 0;
  get scrollHeight() {
    return Math.max(this.clientHeight, Math.round(this.look?.height() ?? 0));
  }
  get scrollTop() {
    return this.#top;
  }
  set scrollTop(top) {
    this.#top = Math.min(this.scrollHeight - this.clientHeight, Math.max(0, top));
    this.dispatchEvent(new Event("scroll"));
  }
  /** @param {{ top: number }} to */
  scrollTo({ top }) {
    this.glides++;
    this.scrollTop = top;
  }
  getBoundingClientRect() {
    return { top: 0, bottom: this.clientHeight, height: this.clientHeight };
  }
}

/** A VOD of 1000 lines, one each 4 s, and more chat beside each than its counts say. */
const vod = {
  id: 7,
  platform: "twitch",
  status: "done",
  transcribed: "all",
  chat: "done",
  stretch: null,
  duration: 4000,
};
/** @type {Record<string, (args: any) => unknown>} */
const commands = {
  transcript: () => Array.from({ length: 1000 }, (_, i) => ({ start: i * 4, end: i * 4 + 4, text: `line ${i}` })),
  transcript_stretches: () => [{ id: 1, vod_id: 7, start: 0, end: null, status: "done", progress: 1 }],
  get_timeline: () => ({ layers: [], events: [], marks: { user: true, imported: true } }),
  chat_overview: ({ bins }) => ({ count: 3000, histogram: Array(bins).fill(3000 / bins), events: [] }),
  chat_windows: ({ ranges }) =>
    ranges.map((/** @type {[number, number]} */ [from]) => ({
      messages: Array.from({ length: 6 }, (_, id) => ({ id, time: from, author: "ana", text: "hi" })),
      total: 6,
    })),
};
page.shell = {
  /** @param {string} name @param {unknown} args */
  invoke: async (name, args) => commands[name]?.(args) ?? [],
  listen: async () => () => {},
};

const { effect_root, proxy } = await import(/** @type {string} */ ("svelte/internal/client"));
const { cuts } = await import("./cuts.svelte.ts");
const { nav } = await import("./nav.svelte.ts");
const { default: Transcript } = await import("./Transcript.svelte");

const [here, other] = [vod.id, 8].map((id) => ({ kind: /** @type {const} */ ("vod"), id }));
const search = { query: "", all: false, audio: true, chat: true, within: 20, from: "", aside: false };
/** The transcript shown, ended after the spec, with nothing open then. @type {() => void} */
let end = () => {};
afterEach(() => (end(), nav.arrived(null, search)));
/** The VOD's transcript, the playhead at `now`, a search match opened in it if there's one. @param {number} now
 *  @param {object | null} [reveal] */
async function transcript(now, reveal = null) {
  const scroller = (page.scroller = new Scroller());
  nav.arrived(here, search);
  cuts.open(vod.id);
  cuts.now = now;
  end = effect_root(() => {
    scroller.look = /** @type {any} */ (Transcript)(null, { vod, reveal, onplay() {} }).look;
  });
  await settle();
  return { look: scroller.look, scroller };
}

/** Whether what's `y` below the view's top is in it. */
const inView = (/** @type {number} */ y) => y >= 0 && y < 600;

// Source: Transcript.svelte `followAgain` ("back to the line playing, and following again").
test("Follow along pressed right after Back goes to the line playing and stays there", async () => {
  nav.arrived(here, search);
  nav.note(here, { transcript: { time: 600, following: false } });
  nav.arrived(other, search);
  nav.goBack();
  const { look } = await transcript(3000);
  assert.ok(Math.abs(look.top() - 600) < 4, `brought back at ${look.top()} s, not 600`);
  assert.ok(!inView(look.playing()));
  look.follow();
  await settle();
  assert.ok(inView(look.playing()), `the line playing is ${Math.round(look.playing())} px below the view's top`);
});

// Source: glide.ts (`over`, "when a glide's time is up") and Transcript.svelte `restFor` ("near the list's end, as far
// as it scrolls").
test("at the end of a VOD nothing glides, its last line as far up as it comes", async (t) => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const { look, scroller } = await transcript(3992);
  cuts.now = 3997;
  await settle();
  assert.equal(scroller.scrollTop, scroller.scrollHeight - scroller.clientHeight);
  assert.ok(inView(look.playing()));
  scroller.glides = 0;
  for (let second = 0; second < 5; second++) {
    t.mock.timers.tick(1000);
    await settle();
  }
  assert.equal(scroller.glides, 0, "glides begun in 5 s, paused");
});

// Source: Transcript.svelte's search match ("It stays to be read, with what was said around it, as the VOD plays on")
// and `followAgain`.
test("a chat match opened stays in view as the VOD plays on, till Follow along; a spoken one is followed", async (t) => {
  let later = 0;
  const now = performance.now.bind(performance);
  t.mock.method(performance, "now", () => now() + later);
  /** The match at 20:02 opened, and 30 s played on from it. @param {"chat" | "speech"} source */
  const played = async (source) => {
    const { look } = await transcript(1202, {
      vod_id: vod.id,
      source,
      id: 1,
      time: 1202,
      end: 1202,
      lines: 1,
      parts: [],
    });
    assert.ok(inView(look.at(1202)), "opened out of view");
    for (let second = 1; second <= 30; second++) {
      later += 1000;
      cuts.now = 1202 + second;
      await settle();
    }
    return look;
  };
  const chat = await played("chat");
  assert.ok(inView(chat.at(1202)), `the message is ${Math.round(chat.at(1202))} px below the view's top`);
  assert.ok(!inView(chat.playing()), "too short a play to tell");
  chat.follow();
  await settle();
  assert.ok(inView(chat.playing()));
  end();
  assert.ok(inView((await played("speech")).playing()));
});

// Source: Transcript.svelte `EVENTS_EVERY` ("they're a megabyte and more for a busy chat, so they're read now and then").
test("a VOD whose length its site didn't give doesn't read its chat's events at each new last line", async (t) => {
  t.mock.timers.enable({ apis: ["Date"], now: 1_000_000 });
  /** Whether the events were asked for, each time the chat as a whole was. @type {boolean[]} */
  const asked = [];
  const was = { ...commands };
  let length = 1;
  const lines = () => Array.from({ length }, (_, i) => ({ start: i * 4, end: i * 4 + 4, text: `line ${i}` }));
  Object.assign(commands, {
    transcript: lines,
    transcript_range: lines,
    transcript_stretches: () => [{ id: 1, vod_id: 7, start: 0, end: null, status: "transcribing", progress: 0 }],
    chat_overview: (/** @type {any} */ args) => (asked.push(args.events ?? true), was.chat_overview(args)),
  });
  // (Its row, as App.svelte has it: changed in place as it gets on.)
  const shown = proxy({ ...vod, duration: null, status: "transcribing", transcribed: "some", stretch: 1, progress: 0 });
  const comes = async () => {
    length += 10;
    shown.progress = length / 100;
    await settle();
  };
  try {
    page.scroller = new Scroller();
    nav.arrived(here, search);
    cuts.open(vod.id);
    const props = { vod: shown, onplay() {} };
    end = effect_root(() => void (page.scroller.look = /** @type {any} */ (Transcript)(null, props).look));
    await settle();
    asked.length = 0;
    for (let i = 0; i < 4; i++) await comes();
    assert.deepEqual(asked, [false, false, false, false]);
    t.mock.timers.tick(15_000);
    await comes();
    assert.equal(asked.at(-1), true, "now and then");
  } finally {
    Object.assign(commands, was);
  }
});
