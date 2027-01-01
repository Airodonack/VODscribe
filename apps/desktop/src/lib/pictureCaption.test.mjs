// A VOD's captions over the app's own player's picture (pictureCaption.ts),
// as the screen is sent them: the page's own modules, with the app faked
// (its `captions` answered and its events told by the test) and a canvas
// that says what's written on it.
// node --test apps/desktop/src/lib/pictureCaption.test.mjs
import assert from "node:assert/strict";
import { beforeEach, test } from "node:test";
import { loadStoresWithShell } from "./shellFake.mjs";

loadStoresWithShell();
/** @type {any} */
const page = globalThis;

/** What's written on the canvas last made, a line a string; each letter is 10 wide. @type {string[]} */
let written = [];
page.window = { innerHeight: 800, devicePixelRatio: 1 };
page.getComputedStyle = () => ({ fontFamily: "sans-serif" });
page.document = {
  body: {},
  createElement: () => {
    const canvas = { width: 0, height: 0, getContext: () => ctx };
    /** @type {any} */
    const ctx = new Proxy(
      {
        measureText: (/** @type {string} */ s) => ({ width: s.length * 10 }),
        fillText: (/** @type {string} */ s) => written.push(s),
        getImageData: () => ({ data: new Uint8ClampedArray(4) }),
      },
      { get: (own, name) => /** @type {any} */ (own)[name] ?? (() => {}), set: () => true },
    );
    return canvas;
  },
};

/** Each VOD's cues as the app has them. @type {Map<number, { start: number, end: number, text: string }[]>} */
const transcripts = new Map();
/** What the screen was sent, in order: the text over the picture and where, or null for nothing.
 *  @type {({ text: string, rect: { x: number, y: number, width: number, height: number } } | null)[]} */
const sent = [];
/** @type {Map<string, (e: { payload: unknown }) => void>} */
const listeners = new Map();
page.shell = {
  /** @param {string} cmd @param {any} args @param {{ headers: { overlay: string } }} [options] */
  async invoke(cmd, args, options) {
    if (cmd === "captions") return transcripts.get(args.vodId) ?? [];
    if (cmd !== "set_screen_overlay") throw new Error(`the page asked ${cmd}`);
    const text = written.join(" ");
    written = [];
    sent.push(options ? { text, rect: JSON.parse(options.headers.overlay).rect } : null);
  },
  /** @param {string} name @param {(e: { payload: unknown }) => void} handler */
  async listen(name, handler) {
    listeners.set(name, handler);
    return () => listeners.delete(name);
  },
};
/** What the screen shows now: the last it was sent. */
const shown = () => sent.at(-1);
const settle = () => new Promise((r) => setTimeout(r, 0));

const { pictureCaption } = await import("./pictureCaption.ts");
const { prefs } = await import("./playerPrefs.svelte.ts");

const BOX = { width: 640, height: 360, fullscreen: false };
const LINES = [
  { start: 0, end: 2, text: "hello there" },
  { start: 2, end: 4, text: "good evening" },
];
beforeEach(() => {
  sent.length = 0;
  written = [];
  prefs.captions = true;
});

test("a VOD opened before it's transcribed shows its captions once it is", async () => {
  const caption = pictureCaption(1);
  await settle();
  caption.show(1, BOX);
  assert.deepEqual(sent, [null], "nothing transcribed yet");
  transcripts.set(1, LINES);
  listeners.get("vod")?.({ payload: { id: 1 } });
  await settle();
  caption.show(1, BOX);
  assert.equal(shown()?.text, "hello there");
  caption.stop();
  assert.equal(shown(), null);
});

test("the screen is sent a caption once, and again as the line or the box changes", async () => {
  transcripts.set(2, LINES);
  const caption = pictureCaption(2);
  await settle();
  for (const time of [0.5, 0.52, 0.54]) caption.show(time, BOX);
  assert.deepEqual(
    sent.map((s) => s?.text),
    ["hello there"],
  );
  caption.show(2.5, BOX);
  caption.show(2.5, { ...BOX, width: 800 });
  assert.deepEqual(
    sent.map((s) => s?.text),
    ["hello there", "good evening", "good evening"],
  );
  caption.show(9, BOX);
  assert.equal(shown(), null, "past the last line");
  caption.stop();
});

test("captions turned off go, and come back turned on", async () => {
  transcripts.set(3, LINES);
  const caption = pictureCaption(3);
  await settle();
  caption.show(1, BOX);
  prefs.captions = false;
  caption.show(1, BOX);
  assert.equal(shown(), null);
  prefs.captions = true;
  caption.show(1, BOX);
  assert.equal(shown()?.text, "hello there");
  caption.stop();
});

test("a caption stands above a site's controls while they show", async () => {
  transcripts.set(4, LINES);
  const caption = pictureCaption(4);
  await settle();
  caption.show(1, BOX);
  caption.show(1, BOX, { clear: 60 });
  const [low, high] = sent.map((s) => s && s.rect.y + s.rect.height);
  assert.equal(low, 350);
  assert.equal(high, 294);
  caption.stop();
});

test("a note stands in the caption's place, captions on or off", async () => {
  transcripts.set(5, LINES);
  const caption = pictureCaption(5);
  await settle();
  prefs.captions = false;
  caption.show(1, BOX, { note: "Waiting" });
  assert.equal(shown()?.text, "Waiting");
  prefs.captions = true;
  caption.show(1, BOX, { note: "Waiting" });
  assert.equal(sent.length, 1, "the same note isn't sent again");
  caption.show(1, BOX);
  assert.equal(shown()?.text, "hello there");
  caption.stop();
});

test("a box with no size shows nothing", async () => {
  transcripts.set(6, LINES);
  const caption = pictureCaption(6);
  await settle();
  caption.show(1, { ...BOX, height: 0 });
  assert.deepEqual(sent, [null]);
  caption.stop();
});
