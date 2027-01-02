// The sites' players (embed.ts `createPlayer`), with what's outside the page
// faked: the app's commands, the document, hls.js, and each site's own player,
// whose messages the test sends as the site's do.
// node --test apps/desktop/src/lib/embed.test.mjs
import assert from "node:assert/strict";
import { register } from "node:module";
import { test } from "node:test";

const fakes = {
  "@tauri-apps/api/core": `export const invoke = (...a) => globalThis.fake.invoke(...a);`,
  "@tauri-apps/api/event": `export const listen = async () => () => {};`,
  "hls.js": `export default globalThis.fake.Hls;`,
};
// A component (./Screen.svelte) is only mounted, which these tests don't
// reach; a store (./ownPlayer.svelte) is the .svelte.ts file it is.
const hooks = `
import { stripTypeScriptTypes } from "node:module";
import { readFile } from "node:fs/promises";
import { compileModule } from ${JSON.stringify(import.meta.resolve("svelte/compiler"))};
const fakes = ${JSON.stringify(fakes)};
const js = (source) => ({ url: "data:text/javascript," + encodeURIComponent(source), shortCircuit: true });
export async function resolve(specifier, context, next) {
  if (fakes[specifier]) return js(fakes[specifier]);
  // "./embed.ts?mac": the players as on a Mac.
  if (specifier === "./platform" && context.parentURL?.endsWith("?mac")) return next("./platform.ts?mac", context);
  if (/^\\.\\/[A-Z]\\w*\\.svelte$/.test(specifier)) return js("export default null;");
  if (specifier.startsWith("./") && !/\\.(ts|js|mjs)(\\?mac)?$/.test(specifier) && !context.parentURL?.includes("node_modules"))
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

/** An element of the page, as far as embed.ts uses one. */
class El extends EventTarget {
  /** @type {Record<string, string>} */
  style = {};
  /** @type {El[]} */
  children = [];
  name = "";
  src = "";
  /** What was posted to it, a frame, as YouTube reads it: "seekTo 40", "listening". @type {string[]} */
  said = [];
  contentWindow = {
    /** @param {string} m */
    postMessage: (m) => {
      const { event, func, args = [] } = JSON.parse(m);
      this.said.push(event === "command" ? [func, ...args].join(" ") : event);
    },
  };
  setAttribute() {}
  /** @param {string} name */
  removeAttribute(name) {
    if (name === "src") this.src = "";
  }
  /** @param {El} el */
  appendChild(el) {
    this.children.push(el);
  }
  remove() {}
}

/** A <video> as the HTML spec has it: with nothing loaded, a time set is only where it'll start. */
class Video extends El {
  HAVE_CURRENT_DATA = 2;
  HAVE_FUTURE_DATA = 3;
  volume = 1;
  playbackRate = 1;
  duration = NaN;
  readyState = 0;
  seeking = false;
  paused = true;
  /** @type {{ code: number } | null} */
  error = null;
  /** The times it was asked to load its source, and at which `src`. @type {string[]} */
  loads = [];
  #time = 0;
  get currentTime() {
    return this.#time;
  }
  set currentTime(t) {
    this.#time = t;
    if (this.readyState > 0) this.seeking = true;
  }
  async play() {
    this.paused = false;
  }
  pause() {
    this.paused = true;
  }
  load() {
    this.loads.push(this.src);
    [this.error, this.readyState, this.#time, this.paused] = [null, 0, 0, true];
  }
  /** @param {string} type */
  send(type) {
    this.dispatchEvent(new Event(type));
  }
  /** Its data is in, and a seek asked meanwhile through. */
  loaded() {
    this.readyState = 1;
    this.send("loadedmetadata");
    this.readyState = 4;
    this.send("loadeddata");
    this.landed();
  }
  landed() {
    this.seeking = false;
    this.send("seeked");
  }
}

/** hls.js, as far as embed.ts uses it: `calls` is what was asked of it, and `fails` tells an error as it does. */
class Hls {
  static isSupported = () => true;
  static Events = { ERROR: "hlsError" };
  static ErrorTypes = { NETWORK_ERROR: "networkError", MEDIA_ERROR: "mediaError" };
  /** The last one made. @type {Hls} */
  static last;
  /** @type {string[]} */
  calls = [];
  /** Its levels, once its playlist is in. @type {object[]} */
  levels = [];
  /** @type {((event: string, data: { type: string, fatal: boolean }) => void)[]} */
  #heard = [];
  constructor() {
    Hls.last = this;
  }
  /** @param {string} event @param {(event: string, data: { type: string, fatal: boolean }) => void} listener */
  on(event, listener) {
    if (event === Hls.Events.ERROR) this.#heard.push(listener);
  }
  /** @param {string} type */
  fails(type, fatal = true) {
    for (const listener of this.#heard) listener(Hls.Events.ERROR, { type, fatal });
  }
  /** @param {string} url */
  loadSource(url) {
    this.calls.push(`loadSource ${url}`);
    // Another address: the <video> is taken off, and put back anew.
    if (this.calls.length > 1) this.#video?.load();
  }
  /** @type {Video | undefined} */
  #video;
  /** @param {Video} video */
  attachMedia(video) {
    this.#video = video;
  }
  startLoad() {
    this.calls.push("startLoad");
  }
  recoverMediaError() {
    this.calls.push("recoverMediaError");
    this.#video?.load();
  }
  destroy() {
    this.calls.push("destroy");
  }
}

/** Kick: a new address for a VOD's stream each time it's asked, or a clip's one `file`, or what it says instead. */
const kick = { asked: 0, file: "", refuses: "" };
const page = new EventTarget();
/** The page's ResizeObservers, as far as embed.ts uses one: `resize` says each element watched has another size. */
const resizes = {
  /** @type {Set<() => void>} */
  watching: new Set(),
  resize: () => resizes.watching.forEach((heard) => heard()),
};
Object.assign(globalThis, {
  ResizeObserver: class {
    /** @param {() => void} heard */
    constructor(heard) {
      this.heard = heard;
    }
    observe() {
      resizes.watching.add(this.heard);
      // As the page's do, once as it begins.
      this.heard();
    }
    disconnect() {
      resizes.watching.delete(this.heard);
    }
  },
  window: page,
  document: { createElement: (/** @type {string} */ tag) => (tag === "video" ? new Video() : new El()) },
  location: { origin: "tauri://localhost", hostname: "localhost", href: "tauri://localhost/" },
  fake: {
    Hls,
    /** The VODs Twitch was asked what it has muted of. @type {number[]} */
    mutesAsked: [],
    /** @param {string} cmd @param {any} [args] */
    async invoke(cmd, args) {
      if (cmd === "muted_asked") this.mutesAsked.push(args.vodId);
      if (cmd === "kick_stream") {
        if (kick.refuses) throw kick.refuses;
        if (kick.file) return [{ name: "source", height: 0, url: kick.file }];
        return [{ name: "720p", height: 720, url: `https://kick.test/${++kick.asked}.m3u8` }];
      }
      if (cmd === "twitch_clip_video") return "https://twitch.test/clip.mp4";
      // A release build: the site's player plays it alone.
      if (cmd === "embed_takeover") return false;
      return null;
    },
  },
});

const { createPlayer } = await import("./embed.ts");
/** The same on a Mac. */
const platform = Object.getOwnPropertyDescriptor(globalThis, "navigator");
Object.defineProperty(globalThis, "navigator", { value: { platform: "MacIntel" }, configurable: true });
const { createPlayer: createOnMac } = await import(/** @type {any} */ ("./embed.ts?mac"));
if (platform) Object.defineProperty(globalThis, "navigator", platform);
const { PlayerReading } = await import("./playerReading.svelte.ts");

const YOUTUBE = "https://www.youtube-nocookie.com";
const settle = async () => {
  for (let i = 0; i < 20; i++) await null;
};

/** A site's VOD opened at `time`: its player once it's made, what it's in, and each thing told in the panel.
 *  @param {string} platform @param {string} id @param {number} time @param {boolean} play */
function open(platform, id, time, play, create = createPlayer) {
  const vod = { id: 1, platform, platform_id: id, url: `https://${platform}.test/${id}`, duration: 7200, media: null };
  const host = new El();
  /** @type {(string | null)[]} */
  const told = [];
  const made = create(/** @type {any} */ (host), /** @type {any} */ (vod), time, play, (e) => told.push(e));
  assert.ok(made);
  return { made, host, told };
}

/** A YouTube VOD opened: its frame, and `says` what their player reports. @param {number} time @param {boolean} play */
async function youtube(time, play) {
  const { made, host, told } = open("youtube", "noa29qsTc4g", time, play);
  await settle();
  const frame = host.children[0];
  /** @param {string} event @param {object} [info] */
  const says = (event, info) =>
    page.dispatchEvent(
      Object.assign(new Event("message"), {
        source: frame.contentWindow,
        origin: YOUTUBE,
        data: JSON.stringify({ event, info }),
      }),
    );
  return { made, frame, says, told };
}

/** A Kick VOD (a `clip`: a Twitch clip) opened: its player, <video>, hls.js. @param {number} time @param {boolean} play */
async function video(time, play, clip = false) {
  const { made, host, told } = clip ? open("twitch", "SlugOfAClip", time, play) : open("kick", "abc", time, play);
  const player = await made;
  return { player, el: /** @type {Video} */ (host.children[0]), hls: Hls.last, told };
}

/** embed.ts `EmbeddedPlayer.seek`: seconds, and whether to play there. The states as YouTube's frame said them (Chrome, the project's test video). */
test("YouTube, not played yet: a seek without play stays paused, however many come", async () => {
  const { made, frame, says } = await youtube(10, false);
  says("initialDelivery", { playerState: 5, currentTime: 10 });
  says("onReady");
  const player = await made;
  frame.said.length = 0;
  player.seek(40, false);
  assert.deepEqual(frame.said, ["seekTo 40 true", "pauseVideo"], "a seek alone starts it");
  // It loads there, buffering for a moment, and stands: still not playing.
  says("infoDelivery", { playerState: -1, currentTime: 40 });
  says("infoDelivery", { playerState: 3, currentTime: 40 });
  frame.said.length = 0;
  player.seek(43, false);
  assert.deepEqual(frame.said, ["seekTo 43 true", "pauseVideo"], "and the next, a drag's");
  frame.said.length = 0;
  player.seek(50, true);
  assert.deepEqual(frame.said, ["seekTo 50 true", "playVideo"], "a jump that plays, plays");
  player.destroy();
});

/** embed.ts `EmbeddedPlayer.seek`: a seek never changes whether it plays. */
test("YouTube, playing or about to: a seek without play leaves it playing", async () => {
  const { made, frame, says } = await youtube(58, true);
  // Opened to play, as it said it loading: buffering, then not started, for a second.
  says("initialDelivery", { playerState: 3, currentTime: 0 });
  says("onReady");
  const player = await made;
  says("infoDelivery", { playerState: -1, currentTime: 58 });
  frame.said.length = 0;
  player.seek(30, false);
  assert.deepEqual(frame.said, ["seekTo 30 true"], "still to start: not stopped by the seek");
  says("infoDelivery", { playerState: 1, currentTime: 30 });
  frame.said.length = 0;
  player.seek(20, false);
  assert.deepEqual(frame.said, ["seekTo 20 true"]);
  // Paused, then at its end.
  player.togglePlay();
  frame.said.length = 0;
  player.seek(25, false);
  assert.deepEqual(frame.said, ["seekTo 25 true", "pauseVideo"], "paused on the bar");
  says("infoDelivery", { playerState: 1, currentTime: 25 });
  says("infoDelivery", { playerState: 0, currentTime: 7200 });
  frame.said.length = 0;
  player.seek(100, false);
  assert.deepEqual(frame.said, ["seekTo 100 true", "pauseVideo"], "ended: back, not played again");
  player.destroy();
});

/** embed.ts `clocked`: "Without `play` it goes on as it was: playing, if it did." Its clock: the picture's place on its way there. */
test("YouTube, playing: after a seek without play, the old place said again as it loads isn't where it is", async () => {
  const { made, says } = await youtube(58, true);
  says("initialDelivery", { playerState: 1, currentTime: 58 });
  says("onReady");
  const player = await made;
  says("infoDelivery", { playerState: 1, currentTime: 58 });
  player.seek(300, false);
  // There, loading: it stands, then goes on.
  says("infoDelivery", { playerState: 3, currentTime: 300 });
  assert.equal(player.playing(), true);
  says("infoDelivery", { playerState: 1, currentTime: 58.2 });
  assert.ok(Math.abs(player.time() - 300) < 0.5, `the old place said late: ${player.time()}`);
  player.destroy();
});

/** starting.ts: "made to play, YouTube's says it's unstarted ... and each starts a moment later all the same". The states as YouTube's frame said them (Chrome). */
test("YouTube, made to play: it plays though it says it hasn't started, and a pause meanwhile holds", async () => {
  const { made, frame, says } = await youtube(58, true);
  says("initialDelivery", { playerState: 3, currentTime: 0 });
  says("onReady");
  const player = await made;
  says("infoDelivery", { playerState: -1, currentTime: 58 });
  assert.equal(player.playing(), true, "the bar says Pause");
  frame.said.length = 0;
  player.togglePlay();
  assert.deepEqual([player.playing(), frame.said], [false, ["pauseVideo"]]);
  // It starts all the same.
  says("infoDelivery", { playerState: 1, currentTime: 58 });
  assert.deepEqual([player.playing(), frame.said], [false, ["pauseVideo", "pauseVideo"]]);
  says("infoDelivery", { playerState: 2, currentTime: 58 });
  assert.equal(player.playing(), false);
  // Paused, it's at its word: a click on its picture plays it, and another pauses it.
  frame.said.length = 0;
  says("infoDelivery", { playerState: 1, currentTime: 58 });
  assert.deepEqual([player.playing(), frame.said], [true, []]);
  says("infoDelivery", { playerState: 2, currentTime: 60 });
  assert.equal(player.playing(), false);
  player.togglePlay();
  assert.deepEqual([player.playing(), frame.said], [true, ["playVideo"]]);
  player.destroy();
});

/** starting.ts `STARTS_MS`: "One that won't start (its web view allows no autoplay) is then taken at its word." */
test("YouTube, made to play, that never starts: Play is on the bar again after five seconds", async (t) => {
  let now = 1000;
  t.mock.method(performance, "now", () => now);
  const { made, frame, says } = await youtube(0, true);
  says("initialDelivery", { playerState: -1, currentTime: 0 });
  const player = await made;
  now += 4900;
  assert.equal(player.playing(), true);
  now += 200;
  assert.equal(player.playing(), false);
  frame.said.length = 0;
  // Asked again, it has five more.
  player.togglePlay();
  assert.deepEqual(frame.said, ["playVideo"]);
  now += 4900;
  assert.equal(player.playing(), true);
  now += 200;
  assert.equal(player.playing(), false);
  player.destroy();
});

/** starting.ts `STARTS_MS`: "A pause stands till it's done: on a slow connection the player may start long after." */
test("YouTube, paused while it starts, stays paused however slow it is to", async (t) => {
  let now = 1000;
  t.mock.method(performance, "now", () => now);
  // Paused as it loads; once it has buffered for long; and once it was given up on, then buffered.
  for (const [states, wait] of /** @type {[number[], number][]} */ ([
    [[], 1000],
    [[3], 7000],
    [[-1, 3], 7000],
  ])) {
    const { made, frame, says } = await youtube(0, true);
    says("initialDelivery", { playerState: -1, currentTime: 0 });
    const player = await made;
    for (const playerState of states) {
      now += playerState === 3 ? 1000 : 6000;
      player.playing(); // As a frame reads it.
      says("infoDelivery", { playerState, currentTime: 0 });
    }
    now += wait;
    assert.equal(player.playing(), true, `${states}: the bar says Pause`);
    player.togglePlay();
    frame.said.length = 0;
    now += 7000;
    assert.equal(player.playing(), false);
    says("infoDelivery", { playerState: 3, currentTime: 0 });
    says("infoDelivery", { playerState: 1, currentTime: 0 });
    assert.deepEqual([player.playing(), frame.said], [false, ["pauseVideo", "pauseVideo"]], `${states}`);
    player.destroy();
  }
});

/** starting.ts `sought`: "as before it started". What their player said after each command, as recorded in the app (Linux, the project's test video): a pause sent 18 ms after the last of three jumps, while it buffered, was lost. */
test("YouTube, paused right after a jump, stays paused though it plays there first", async () => {
  const { made, frame, says } = await youtube(4, true);
  says("initialDelivery", { playerState: 1, currentTime: 4 });
  const player = await made;
  player.seek(14, false);
  says("infoDelivery", { playerState: 3, currentTime: 14 });
  player.seek(24, false);
  player.seek(34, false);
  frame.said.length = 0;
  player.togglePlay();
  assert.deepEqual([player.playing(), frame.said], [false, ["pauseVideo"]]);
  says("infoDelivery", { playerState: 1, currentTime: 34.3 });
  assert.deepEqual([player.playing(), frame.said], [false, ["pauseVideo", "pauseVideo"]], "it played on");
  says("infoDelivery", { playerState: 2, currentTime: 34.3 });
  assert.equal(player.playing(), false);
  // Paused, it's at its word again: a click on its picture plays it.
  frame.said.length = 0;
  says("infoDelivery", { playerState: 1, currentTime: 34.3 });
  assert.deepEqual([player.playing(), frame.said], [true, []]);
  // The same with no jump since: a pause, then their own Play.
  player.togglePlay();
  frame.said.length = 0;
  says("infoDelivery", { playerState: 1, currentTime: 36 });
  assert.deepEqual([player.playing(), frame.said], [true, []]);
  player.destroy();
});

/** The same: Play, or a line clicked, after that pause plays. */
test("YouTube, paused right after a jump, then played, plays", async () => {
  for (const play of [
    (/** @type {any} */ player) => player.togglePlay(),
    (/** @type {any} */ player) => player.seek(20, true),
  ]) {
    const { made, frame, says } = await youtube(4, true);
    says("initialDelivery", { playerState: 1, currentTime: 4 });
    const player = await made;
    player.seek(14, false);
    says("infoDelivery", { playerState: 3, currentTime: 14 });
    player.togglePlay();
    play(player);
    frame.said.length = 0;
    says("infoDelivery", { playerState: 1, currentTime: 20 });
    assert.deepEqual([player.playing(), frame.said], [true, []]);
    player.destroy();
  }
});

/** embed.ts `EmbeddedPlayer.seek`: "`play`: to play there" (a line clicked). */
test("YouTube, paused while it starts, plays from a line clicked meanwhile", async () => {
  const { made, frame, says } = await youtube(58, true);
  says("initialDelivery", { playerState: -1, currentTime: 0 });
  const player = await made;
  player.togglePlay();
  frame.said.length = 0;
  player.seek(30, true);
  says("infoDelivery", { playerState: -1, currentTime: 0 });
  assert.equal(player.playing(), true);
  says("infoDelivery", { playerState: 1, currentTime: 30 });
  assert.deepEqual([player.playing(), frame.said], [true, ["seekTo 30 true", "playVideo"]]);
  player.destroy();
});

/** starting.ts `stopped`: "It says it's paused, or at its end, which it never does for loading." */
test("YouTube, paused in its own player while it buffers, or at its end: the bar says Play at once", async () => {
  for (const playerState of [2, 0]) {
    const { made, says } = await youtube(58, true);
    says("initialDelivery", { playerState: 3, currentTime: 58 });
    const player = await made;
    says("infoDelivery", { playerState, currentTime: 58 });
    assert.equal(player.playing(), false);
    player.destroy();
  }
});

/** starting.ts: a player opened paused is at its word: a click on its picture plays it. */
test("YouTube, opened paused, plays by a click on its picture", async () => {
  const { made, frame, says } = await youtube(10, false);
  says("initialDelivery", { playerState: 5, currentTime: 10 });
  const player = await made;
  frame.said.length = 0;
  says("infoDelivery", { playerState: 1, currentTime: 10 });
  assert.deepEqual([player.playing(), frame.said], [true, []]);
  player.destroy();
});

/** starting.ts: "Twitch's idle". Its first word makes the player, before it's ready to be told anything. */
test("Twitch, paused as it loads, is paused again when it starts", async () => {
  const { made, host } = open("twitch", "2500000000", 58, true);
  await settle();
  const frame = host.children[0];
  /** What it was told: 3 is Play, 2 is Pause (embed.ts). @type {number[]} */
  const told = [];
  frame.contentWindow.postMessage = (/** @type {any} */ m) => void told.push(m.eventName);
  const says = (/** @type {string} */ playback) =>
    page.dispatchEvent(
      Object.assign(new Event("message"), {
        source: frame.contentWindow,
        origin: "https://player.twitch.tv",
        data: {
          namespace: "twitch-embed-player-proxy",
          eventName: "UPDATE_STATE",
          params: { playback, currentTime: 58 },
        },
      }),
    );
  says("Idle");
  const player = await made;
  assert.equal(player.playing(), true, "loading: its Idle isn't a pause");
  player.togglePlay();
  says("Ready");
  assert.deepEqual([player.playing(), told], [false, [2]]);
  says("Playing");
  assert.deepEqual([player.playing(), told], [false, [2, 2]]);
  says("Idle");
  player.togglePlay();
  says("Playing");
  assert.deepEqual([player.playing(), told], [true, [2, 2, 3]]);
  player.destroy();
});

/** A Twitch VOD opened: what it was told since (3 is Play, 2 is Pause: embed.ts), and `says` what it reports.
 *  @param {number} time @param {boolean} play @param {typeof createPlayer} create */
async function twitch(time, play, create) {
  const { made, host } = open("twitch", "2500000000", time, play, create);
  await settle();
  const frame = host.children[0];
  /** @type {number[]} */
  const told = [];
  frame.contentWindow.postMessage = (/** @type {any} */ m) => void told.push(m.eventName);
  const says = (/** @type {string} */ playback, currentTime = 0) => {
    const data =
      playback === "ready"
        ? { namespace: "twitch-embed", eventName: "ready" }
        : { namespace: "twitch-embed-player-proxy", eventName: "UPDATE_STATE", params: { playback, currentTime } };
    page.dispatchEvent(
      Object.assign(new Event("message"), { source: frame.contentWindow, origin: "https://player.twitch.tv", data }),
    );
  };
  return { made, told, says, autoplay: new URL(frame.src).searchParams.get("autoplay") };
}

test("Twitch is asked what it has muted of a VOD as its player opens, and of nothing else", async () => {
  const { mutesAsked } = /** @type {any} */ (globalThis).fake;
  /** What was asked as this one opened. @param {string} platform @param {string} id */
  const asked = async (platform, id) => {
    mutesAsked.length = 0;
    const { made } = open(platform, id, 0, true);
    await settle();
    const ids = [...mutesAsked];
    void made.then((player) => player.destroy());
    return ids;
  };
  const clip = "SlugOfAClip";
  const ids = [await asked("youtube", "noa29qsTc4g"), await asked("kick", "abc"), await asked("twitch", clip)];
  const { made, says } = await twitch(0, true, createPlayer);
  ids.push([...mutesAsked]);
  says("Playing", 0);
  (await made).destroy();
  assert.deepEqual(ids, [[], [], [], [1]]);
});

test("Twitch on a Mac is opened paused, and played once it says where it is", async () => {
  const { made, told, says, autoplay } = await twitch(0, true, createOnMac);
  assert.equal(autoplay, "false");
  says("Idle");
  says("ready");
  says("Ready");
  const player = await made;
  assert.deepEqual([player.playing(), told], [true, []], "the bar says Pause while it loads");
  says("Ready", 0.01);
  says("Buffering", 0.01);
  says("Playing", 0.8);
  assert.deepEqual([player.playing(), told], [true, [3]]);
  player.destroy();
});

test("Twitch on a Mac, paused while it loads, isn't played; played again, it is", async () => {
  const { made, told, says } = await twitch(25, true, createOnMac);
  says("ready");
  const player = await made;
  says("Ready");
  player.togglePlay();
  assert.deepEqual([player.playing(), told], [false, [2]]);
  player.togglePlay();
  assert.deepEqual([player.playing(), told], [true, [2]]);
  says("Ready", 25);
  assert.deepEqual([player.playing(), told], [true, [2, 3]]);
  player.destroy();
});

/** startWatch.ts: Twitch "says it's ready (or, paused before, idle) and stays so, never playing". */
for (const [where, create, at, told] of /** @type {[string, typeof createPlayer, number, number][]} */ ([
  ["on a Mac", createOnMac, 0.01, 900],
  // (heldPlay.ts `LOADS_MS`: the Play goes then.)
  ["on a Mac, its place never said", createOnMac, 0, 4000],
  ["elsewhere", createPlayer, 0.01, 0],
]))
  test(`Twitch refusing to start ${where}: the bar says Play as soon as the page asks for a press on its own`, async (t) => {
    t.mock.timers.enable({ apis: ["setTimeout"] });
    let now = 1000;
    t.mock.method(performance, "now", () => now);
    const pass = (/** @type {number} */ ms) => {
      for (let i = 0; i < ms; i += 100) ((now += 100), t.mock.timers.tick(100));
    };
    const { made, says } = await twitch(0, true, create);
    says("ready");
    says("Ready");
    const player = await made;
    pass(900);
    says("Ready", at);
    pass(told + 4900 - 900);
    assert.deepEqual([player.refused?.(), player.playing()], [false, true], "it may still start");
    pass(200);
    assert.deepEqual([player.refused?.(), player.playing()], [true, false]);
    // Play on the bar again: still refused, and the bar says so.
    player.togglePlay();
    assert.deepEqual([player.refused?.(), player.playing()], [true, false]);
    // Started in its own player, or by itself once it's bigger.
    says("Playing", 0.8);
    assert.deepEqual([player.refused?.(), player.playing()], [false, true]);
    player.destroy();
  });

/** embed.ts `RESIZED_MS`: "its size changed while it refuses, it's told Play again". */
test("Twitch refusing to start on a Mac is played again once its size has changed, and only then", async (t) => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  let now = 1000;
  t.mock.method(performance, "now", () => now);
  const pass = (/** @type {number} */ ms) => {
    for (let i = 0; i < ms; i += 100) ((now += 100), t.mock.timers.tick(100));
  };
  const { made, told, says } = await twitch(0, true, createOnMac);
  says("ready");
  const player = await made;
  // Resized as it loads: Play still waits till it has (heldPlay.ts), or the window would freeze.
  resizes.resize();
  pass(900);
  assert.deepEqual(told, []);
  says("Ready", 0.01);
  assert.deepEqual(told, [3]);
  pass(5100);
  assert.equal(player.refused?.(), true);
  pass(60_000);
  assert.deepEqual(told, [3], "its size the same: left alone");
  // The window's edge dragged: played once it stands.
  for (let i = 0; i < 5; i++) {
    resizes.resize();
    pass(200);
  }
  assert.deepEqual(told, [3]);
  pass(1000);
  assert.deepEqual(told, [3, 3]);
  // Still too small: still refused, and the next size is tried too.
  assert.equal(player.refused?.(), true);
  resizes.resize();
  pass(1000);
  assert.deepEqual(told, [3, 3, 3]);
  says("Playing", 0.8);
  assert.deepEqual([player.refused?.(), player.playing()], [false, true]);
  resizes.resize();
  pass(1000);
  assert.deepEqual(told, [3, 3, 3], "playing: left alone");
  player.togglePlay();
  resizes.resize();
  pass(1000);
  assert.deepEqual(told, [3, 3, 3, 2], "paused: left alone");
  player.destroy();
  assert.equal(resizes.watching.size, 0);
});

test("Twitch refusing to start on a Mac, paused or closed as its size changes, isn't played", async (t) => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  let now = 1000;
  t.mock.method(performance, "now", () => now);
  const pass = (/** @type {number} */ ms) => {
    for (let i = 0; i < ms; i += 100) ((now += 100), t.mock.timers.tick(100));
  };
  for (const closed of [false, true]) {
    const { made, told, says } = await twitch(0, true, createOnMac);
    says("ready");
    says("Ready", 0.01);
    const player = await made;
    pass(5100);
    assert.equal(player.refused?.(), true);
    resizes.resize();
    if (closed) player.destroy();
    else {
      // Play on the bar, then Pause as it begins to.
      player.togglePlay();
      says("Buffering", 0.01);
      player.togglePlay();
    }
    const before = [...told];
    pass(1000);
    assert.deepEqual(told, before);
    if (!closed) player.destroy();
  }
});

test("Twitch elsewhere starts by itself", async () => {
  const { made, told, says, autoplay } = await twitch(0, true, createPlayer);
  assert.equal(autoplay, "true");
  says("ready");
  says("Playing", 0.8);
  assert.deepEqual(told, []);
  // Its size changed, it starts by itself too: not told.
  assert.equal(resizes.watching.size, 0);
  (await made).destroy();
});

/** embed.ts `connect`: "after a timeout so commands still go through if that never comes". */
test("YouTube's frame loaded after more than ten seconds is heard all the same", async (t) => {
  t.mock.timers.enable({ apis: ["setTimeout", "setInterval"] });
  const { made, frame, says } = await youtube(600, true);
  t.mock.timers.tick(10_000);
  const player = await made;
  // Their player reports only to a page that has said it's listening, once its frame is there to hear it.
  frame.said.length = 0;
  t.mock.timers.tick(1000);
  assert.ok(frame.said.includes("listening"), "nothing more said to it after ten seconds: it's never heard from");
  says("initialDelivery", { playerState: 3, currentTime: 600 });
  says("onReady");
  says("infoDelivery", { playerState: 1, currentTime: 607 });
  assert.ok(player.time() >= 607, `the time follows it: ${player.time()}`);
  frame.said.length = 0;
  t.mock.timers.tick(5000);
  assert.deepEqual(frame.said, [], "heard: told no more");
  player.destroy();
});

/** embed.ts `connect`: a frame that never loads isn't told for good that the page listens. */
test("YouTube's frame closed before it ever loaded is told no more", async (t) => {
  t.mock.timers.enable({ apis: ["setTimeout", "setInterval"] });
  const { made, frame } = await youtube(0, true);
  t.mock.timers.tick(10_000);
  (await made).destroy();
  frame.said.length = 0;
  t.mock.timers.tick(5000);
  assert.deepEqual(frame.said, []);
});

/** embed.ts `EmbeddedPlayer.shown`: "Where the frame on screen is, where the player knows (the app's own; null: none shows)". */
test("a Kick VOD opened part way in shows the time it opens at while its stream loads", async () => {
  const { player, el } = await video(3600, true);
  const reading = new PlayerReading(3600);
  const read = () => (reading.read(player), reading.actual);
  assert.equal(player.shown?.(), null, "no picture yet");
  assert.equal(read(), 3600);
  // Moved while it loads.
  reading.at(4000);
  player.seek(4000, true);
  assert.equal(read(), 4000);
  el.loaded();
  assert.equal(player.shown?.(), 4000);
  // Loaded, a seek shows the picture it leaves till it lands.
  player.seek(100, true);
  assert.equal(player.shown?.(), 4000);
  el.landed();
  assert.equal(read(), 100);
  player.destroy();
});

/** embed.ts `kick` ("A clip's can be one file, which the <video> loads by itself"). */
test("a Kick clip that's one file plays from it", async () => {
  kick.file = "https://clips.kick.test/a/clip.mp4?sig=x";
  const { player, el } = await video(5, true);
  kick.file = "";
  assert.equal(el.src, "https://clips.kick.test/a/clip.mp4?sig=x");
  assert.equal(player.playing(), true);
  player.destroy();
});

test("a Kick VOD whose stream can't be loaded says so, and Play loads it again", async () => {
  const { player, el, hls, told } = await video(3600, true);
  assert.deepEqual(hls.calls, [`loadSource https://kick.test/${kick.asked}.m3u8`]);
  // Its playlist answers 404: hls.js gives up, and the <video> says nothing.
  hls.fails("networkError");
  assert.deepEqual(told, ["Kick's video isn't loading. Press Play to try again."]);
  assert.equal(player.playing(), false, "Play is on the bar to press");
  player.togglePlay();
  assert.equal(told.at(-1), null, "tried again: no longer said");
  assert.equal(player.playing(), true);
  // The VOD is gone meanwhile: Kick's word is what's said.
  kick.refuses = "Kick says this VOD doesn't exist.";
  await settle();
  assert.equal(told.at(-1), null, "asked before it was gone");
  hls.fails("networkError");
  player.togglePlay();
  await settle();
  assert.equal(told.at(-1), "Kick says this VOD doesn't exist.");
  assert.equal(player.playing(), false);
  kick.refuses = "";
  player.togglePlay();
  await settle();
  assert.equal(hls.calls.at(-1), `loadSource https://kick.test/${kick.asked}.m3u8`, "at its new address");
  assert.equal(player.playing(), true);
  assert.equal(player.time(), 3600);
  hls.levels = [{}];
  el.loaded();
  assert.equal(player.time(), 3600);
  // Closed while Kick is asked again: nothing loaded.
  hls.levels = [];
  hls.fails("networkError");
  player.togglePlay();
  player.destroy();
  hls.calls.length = 0;
  await settle();
  assert.deepEqual(hls.calls, []);
});

test("a Kick VOD that stops loading while it plays goes on from there: on Play, on a seek, back online", async () => {
  const { player, el, hls, told } = await video(0, true);
  hls.levels = [{}];
  el.loaded();
  el.currentTime = 40;
  el.landed();
  hls.calls.length = 0;
  hls.fails("networkError", false);
  assert.deepEqual(told, [], "hls.js still tries by itself");
  hls.fails("networkError");
  assert.equal(told.length, 1);
  assert.equal(player.playing(), true, "what it has still plays");
  el.readyState = 2;
  assert.equal(player.playing(), false, "run out: Play is on the bar");
  player.togglePlay();
  assert.deepEqual(hls.calls, ["startLoad"]);
  assert.equal(player.playing(), true);
  assert.equal(player.time(), 40);

  hls.fails("networkError");
  player.seek(50, false);
  assert.deepEqual(hls.calls, ["startLoad", "startLoad"]);
  assert.equal(player.time(), 50);

  hls.fails("networkError");
  page.dispatchEvent(new Event("online"));
  assert.deepEqual(hls.calls, ["startLoad", "startLoad", "startLoad"]);

  // The picture's decoder gave up instead: the element is put right, and loads on.
  hls.fails("mediaError");
  assert.equal(told.at(-1), "This video couldn't be played.");
  player.togglePlay();
  assert.deepEqual(hls.calls.slice(3), ["recoverMediaError", "startLoad"]);
  assert.equal(player.time(), 50, "put back where it was");

  player.destroy();
  hls.fails("networkError");
  hls.calls.length = 0;
  page.dispatchEvent(new Event("online"));
  assert.deepEqual(hls.calls, [], "closed: left alone");
});

test("a Twitch clip that failed to load is loaded again by Play, where it was", async () => {
  const { player, el, told } = await video(12, true, true);
  assert.equal(el.src, "https://twitch.test/clip.mp4");
  el.loaded();
  el.error = { code: 2 };
  el.send("error");
  assert.deepEqual(told, ["This video couldn't be played."]);
  assert.equal(player.playing(), false);
  player.togglePlay();
  assert.deepEqual(el.loads, ["https://twitch.test/clip.mp4"]);
  assert.equal(player.time(), 12);
  assert.equal(player.playing(), true);
  player.destroy();
});

/** As LocalPlayer.svelte: a <video> taken off the page while it loads goes on fetching. */
test("a Twitch clip closed stops loading", async () => {
  const { player, el } = await video(0, true, true);
  player.destroy();
  assert.equal(el.src, "");
  assert.deepEqual(el.loads, [""]);
});
