// What starts a VOD's player, and what's kept of what was asked while there
// was none: Player.svelte as it is but for its markup, there being no page to
// draw it on here, with the real embed.ts, players and stores; the shell, the
// app's own player and the sites' frames are faked.
// node --test apps/desktop/src/lib/Player.test.mjs
import assert from "node:assert/strict";
import { register } from "node:module";
import { afterEach, beforeEach, test } from "node:test";

// What a spec sees of the player, and does to it: Play is the poster's or the
// bar's, whichever is there, and `host` where its player goes.
const look = `{
    seen: () => ({ open: active, plays: canEmbed(vod) && playing, at: now, error }), getting: () => getting,
    play: () => (canEmbed(vod) ? togglePlay() : playByDownloading()),
    click: seekTo, key: onKey, full: () => fullscreen, captions: () => stripShown,
    drag: onClipDrag, lead: () => transcribeLead?.label, refused: () => transcribeError, starts: () => from, muted: () => controls?.volume?.muted() };
  host = globalThis.host();`;
// What the web view's player has on the page, and its error, for a spec to say when.
const webVideo = "video = globalThis.webVideo(onError);";
const fakes = {
  "@tauri-apps/api/core": `export const invoke = (...a) => globalThis.shell.invoke(...a);
    export const convertFileSrc = (path) => path, isTauri = () => true;`,
  "@tauri-apps/api/event": `export const listen = (...a) => globalThis.shell.listen(...a);`,
};
// embed.ts puts a player's component on the page: here its script runs alone.
const mounts = `import { effect_root } from ${JSON.stringify(import.meta.resolve("svelte/internal/client"))};
  const ends = new WeakMap();
  export const mount = (component, { props }) => {
    let made;
    const end = effect_root(() => void (made = component(null, props ?? {})));
    ends.set(made, end);
    return made;
  };
  export const unmount = (made) => ends.get(made)();`;
const hooks = `
import { existsSync } from "node:fs";
import { stripTypeScriptTypes } from "node:module";
import { readFile } from "node:fs/promises";
import { compile, compileModule } from ${JSON.stringify(import.meta.resolve("svelte/compiler"))};
const fakes = ${JSON.stringify(fakes)}, mounts = ${JSON.stringify(mounts)}, look = ${JSON.stringify(look)}, webVideo = ${JSON.stringify(webVideo)};
const module = (source) => ({ format: "module", source, shortCircuit: true });
export async function resolve(specifier, context, next) {
  const fake = specifier === "svelte" && context.parentURL?.endsWith("/embed.ts") ? mounts : fakes[specifier];
  if (fake) return { url: "data:text/javascript," + encodeURIComponent(fake), shortCircuit: true };
  // Svelte's own as in a window: its effects don't run in the one for a server.
  const at = { ...context, conditions: ["browser", ...context.conditions] };
  if (!/^\\.\\.?\\//.test(specifier) || !context.parentURL?.includes("/src/lib/")) return next(specifier, at);
  const url = new URL(specifier, context.parentURL);
  return next(/\\.(ts|mjs)$/.test(specifier) || existsSync(url) ? specifier : specifier + ".ts", at);
}
export async function load(url, context, next) {
  if (!url.includes("/src/lib/")) return next(url, context);
  const source = await readFile(new URL(url), "utf8");
  if (url.endsWith(".svelte")) {
    const player = /\\/(Player|NativePlayer|LocalPlayer)\\.svelte$/.test(url);
    const parts = (source.match(/<script (lang="ts" module|module lang="ts")>[^]*?<\\/script>/) ?? [""])[0];
    if (!player && !parts) return module("export default function Part() {}");
    const script = player ? source.match(/<script lang="ts">([^]*?)<\\/script>/)[1] : "";
    const seen = url.endsWith("/Player.svelte") ? "\\nexport const look = " + look : url.endsWith("/LocalPlayer.svelte") ? webVideo : "";
    const text = parts + '<script lang="ts">' + script + seen + "</script>";
    return module(compile(text, { filename: url, generate: "client" }).js.code);
  }
  if (!url.endsWith(".ts")) return next(url, context);
  let js = stripTypeScriptTypes(source, { mode: "transform" });
  // Whether it's the web demo, for a spec to say.
  if (url.endsWith("/demo.ts")) js = js.replace("const DEMO", "let DEMO") + "\\nglobalThis.demo = (on) => void (DEMO = on);";
  return module(url.endsWith(".svelte.ts") ? compileModule(js, { filename: url, generate: "client" }).js.code : js);
}`;
register("data:text/javascript," + encodeURIComponent(hooks), import.meta.url);

const settle = () => new Promise((resolve) => setTimeout(resolve, 30));

/** The page, as far as the scripts use it. @type {any} */
const page = globalThis;
/** Who hears the messages of the sites' frames. @type {Set<(e: object) => void>} */
const hearing = new Set();
page.requestAnimationFrame = (/** @type {(now: number) => void} */ f) => setTimeout(() => f(performance.now()), 2);
page.cancelAnimationFrame = (/** @type {number} */ id) => clearTimeout(id);
page.location = { origin: "http://localhost", hostname: "localhost", href: "http://localhost/" };
/** Lets go of what's carried (dragout.ts). */
let letGo = () => {};
page.window = {
  addEventListener: (/** @type {string} */ name, /** @type {any} */ f) => {
    if (name === "message") hearing.add(f);
    if (name === "pointercancel") letGo = f;
  },
  removeEventListener: (/** @type {string} */ _, /** @type {any} */ f) => hearing.delete(f),
  getSelection: () => null,
};
/** Anything else made on the page: a ghost's cards (dragout.ts). */
const element = () => ({
  style: {},
  classList: { add() {}, remove() {} },
  append() {},
  remove() {},
  animate() {},
  getContext: () => null,
});
page.DOMRect = class {};
page.matchMedia = () => ({ matches: false, addEventListener() {}, removeEventListener() {} });
page.innerWidth = page.innerHeight = 1000;
/** The site's frame there now, and what its player was told. @type {any} */
let frame = null;
/** @type {string[]} */
let told = [];
page.document = {
  querySelector: () => null,
  elementFromPoint: () => null,
  body: { appendChild() {}, classList: { add() {}, remove() {} } },
  createElement: (/** @type {string} */ tag) => {
    if (tag !== "iframe") return element();
    const made = {
      style: {},
      setAttribute() {},
      contentWindow: {
        postMessage: (/** @type {string} */ m) => {
          const { func, args } = JSON.parse(m);
          if (/seek|play|pause/i.test(func)) told.push(`${func} ${args[0] ?? ""}`.trim());
        },
      },
      remove: () => void (frame = null),
    };
    return (frame = made);
  },
};
page.host = () => ({ appendChild() {}, querySelector: () => null });
/** A <video> of the web view's player (a class, as Svelte would wrap a plain object). */
class Video {
  paused = true;
  currentTime = 0;
  duration = 600;
  readyState = 4;
  seeking = false;
  /** @type {object | null} */
  error = null;
  volume = 1;
  /** Its data is in, so a seek made before has landed (mediaSeek.ts). */
  loaded = () => {};
  /** @param {() => void} breaks It gives up, for its `error`. */
  constructor(breaks) {
    this.breaks = breaks;
  }
  async play() {
    this.paused = false;
  }
  pause() {
    this.paused = true;
  }
  /** @param {string} name @param {() => void} f */
  addEventListener(name, f) {
    if (name === "loadeddata") this.loaded = f;
  }
  removeAttribute() {}
  load() {}
}
/** The ones made. @type {Video[]} */
let web = [];
page.webVideo = (/** @type {() => void} */ breaks) => {
  const video = new Video(breaks);
  web.push(video);
  return video;
};
/** YouTube's player says `data`. @param {object} data */
const says = async (data) => {
  const e = { data: JSON.stringify(data), origin: "https://www.youtube-nocookie.com", source: frame.contentWindow };
  hearing.forEach((hear) => hear(e));
  await settle();
};

let seq = 0;
/** The app's own player: what it opened (a VOD, where, playing), and why it can't. */
const own = {
  /** @type {[number, number, boolean][]} */
  opened: [],
  /** @type {string | null} */
  refuses: null,
  time: 0,
  playing: false,
};
const status = () => {
  const { time, playing } = own;
  return { seq: ++seq, time, playing, running: playing, speed: 1, shown: time, fps: 30 };
};
/** @type {Record<string, (args: any) => unknown>} */
const commands = {
  // What transcribing needs is here.
  transcription_needs: () => null,
  player_available: () => true,
  player_open: ({ id, at, play }) => {
    own.opened.push([id, at, play]);
    if (own.refuses) throw own.refuses;
    Object.assign(own, { time: at, playing: play });
    return { fps: 30, duration: 600, status: status() };
  },
  player_play: () => (Object.assign(own, { playing: true }), status()),
  player_pause: () => (Object.assign(own, { playing: false }), status()),
  player_seek: ({ time, play }) => (Object.assign(own, { time, playing: own.playing || play }), status()),
  player_set_speed: status,
  embed_takeover: () => false,
  captions: () => [{ start: 0, end: 600, text: "all of it" }],
};
/** @type {Map<string, Set<(e: { payload: unknown }) => void>>} */
const listeners = new Map();
page.shell = {
  /** @param {string} name @param {unknown} args */
  async invoke(name, args) {
    return name in commands ? commands[name](args) : [];
  },
  /** @param {string} name @param {(e: { payload: unknown }) => void} handler */
  async listen(name, handler) {
    listeners.set(name, (listeners.get(name) ?? new Set()).add(handler));
    return () => listeners.get(name)?.delete(handler);
  },
};
/** VOD `id`'s download is at `progress` (null: over, with `error` if it failed). @param {number} id
 *  @param {number | null} progress @param {{ streamed?: boolean, error?: string | null }} [more] */
const downloads = async (id, progress, { streamed = false, error = null } = {}) => {
  listeners.get("video-progress")?.forEach((f) => f({ payload: { id, progress, error, streamed } }));
  await settle();
};
/** VODscribe's ffmpeg is at `progress` (null: over). @param {number | null} progress */
const ffmpegComes = async (progress) => {
  listeners.get("ffmpeg-progress")?.forEach((f) => f({ payload: progress }));
  await settle();
};

const { effect_root } = await import(/** @type {string} */ ("svelte/internal/client"));
const { SvelteMap } = await import("svelte/reactivity");
const { hideNote } = await import("./permission.ts");
const { ownPlayer } = await import("./ownPlayer.svelte.ts");
const { prefs } = await import("./playerPrefs.svelte.ts");
const { clips } = await import("./clips.svelte.ts");
const { ffmpeg } = await import("./ffmpeg.svelte.ts");
const { snippets } = await import("./selection.svelte.ts");
const { nav } = await import("./nav.svelte.ts");
const { default: Player } = await import("./Player.svelte");
// The rights note before a download isn't what's looked at here.
hideNote();

let vods = 0;
/** A VOD of a site without a player the app can show, or as `more` has it. @param {object} [more] */
const vod = (more = {}) => ({
  id: ++vods,
  platform: "dailymotion",
  platform_id: "x1",
  url: "https://www.dailymotion.com/video/x1",
  title: "A VOD",
  duration: 600,
  source_path: null,
  media: false,
  audio_only: false,
  transcribed: "all",
  ...more,
});
const youtube = { platform: "youtube", platform_id: "abc", url: "https://www.youtube.com/watch?v=abc" };
const file = { platform: "local", platform_id: "", url: "", source_path: "/videos/a.mp4" };

/** The player shown, taken down after the spec. @type {() => void} */
let end = () => {};
beforeEach(() => {
  Object.assign(own, { opened: [], refuses: null, playing: false, time: 0 });
  told = [];
  web = [];
});
afterEach(async () => {
  end();
  // One still loading would be waited for (embed.ts `connect`).
  if (frame) await says({ event: "onReady" });
});
/** VOD `shown` opened, by a line at `at` if given: what a spec sees of its player and does to it.
 *  @param {any} shown @param {{ time: number, play: boolean } | null} [at] */
async function open(shown, at = null) {
  const props = new SvelteMap(
    /** @type {[string, any][]} */ ([
      ["vod", shown],
      ["at", at],
    ]),
  );
  /** @type {any} */
  let made;
  end = effect_root(() => {
    made = Player(/** @type {any} */ (null), {
      get vod() {
        return props.get("vod");
      },
      get at() {
        return props.get("at");
      },
      swap: false,
    });
  });
  await settle();
  const look = made.look;
  return {
    ...look,
    play: async () => (look.play(), await settle()),
    click: async (/** @type {number} */ time) => (look.click(time), await settle()),
    /** A transcript's line clicked: played from there. @param {number} time */
    line: async (time) => (props.set("at", { time, play: true }), await settle()),
    /** @param {string} key @param {object} [more] */
    key: async (key, more = {}) => {
      const e = { key, defaultPrevented: false, preventDefault: () => void (e.defaultPrevented = true), ...more };
      look.key(e);
      await settle();
      return e.defaultPrevented;
    },
    /** The VOD's row changed, as the app tells it. @param {object} change */
    becomes: async (change) => (props.set("vod", { ...props.get("vod"), ...change }), await settle()),
  };
}

// Source: Player.svelte `go`: "No further than its end".
test("a jump past the end of a site's VOD goes to its end, and the time stays there", async () => {
  const player = await open(vod(youtube));
  await player.play();
  await says({ event: "onReady" });
  await says({ event: "infoDelivery", info: { currentTime: 595, playerState: 2 } });
  told = [];
  await player.key("l");
  assert.deepEqual(told, ["seekTo 600", "pauseVideo"]);
  await says({ event: "infoDelivery", info: { currentTime: 600, playerState: 0 } });
  await player.key("l");
  assert.equal(player.seen().at, 600);
  assert.equal(nav.lastSeen({ kind: "vod", id: vods })?.time, 600, "where it opens next");
});

test("a downloaded video is played past the length its site gave, to its own end", async () => {
  const player = await open(vod({ media: true, duration: 599 }));
  await player.click(599.8);
  assert.equal(player.seen().at, 599.8);
});

// Source: Player.svelte `activate`. A site without a player: what's asked before its video is here waits for Play.
test("a line clicked on a VOD whose site has no player is where Play starts it, as it downloads", async () => {
  const shown = vod();
  const player = await open(shown);
  await player.line(30);
  assert.equal(player.seen().open, false);
  await player.play();
  await downloads(shown.id, 0.1, { streamed: true });
  assert.deepEqual(own.opened, [[shown.id, 30, true]]);
  assert.equal(player.seen().plays, true);
});

test("opened by a line, a site's VOD plays from it, and one without a player waits there for Play", async () => {
  const site = await open(vod(youtube), { time: 30, play: true });
  assert.match(frame.src, /start=30&autoplay=1/);
  assert.equal(site.seen().plays, true);
  await says({ event: "onReady" });
  end();
  const shown = vod();
  const player = await open(shown, { time: 30, play: true });
  assert.equal(player.seen().open, false);
  await player.play();
  await downloads(shown.id, 0.1, { streamed: true });
  assert.deepEqual(own.opened, [[shown.id, 30, true]]);
});

test("a download that failed while it played is asked for again by Play, which goes on from there", async () => {
  const shown = vod();
  const player = await open(shown);
  await player.play();
  await downloads(shown.id, 0.1, { streamed: true });
  await player.click(42);
  await player.key("f");
  await downloads(shown.id, null, { error: "HTTP Error 503" });
  assert.deepEqual([player.seen().open, player.seen().plays, player.full()], [false, false, false]);
  await player.play();
  await downloads(shown.id, 0.1, { streamed: true });
  // (It played on a moment from 42 before the download failed.)
  const [again, at, play] = own.opened[1];
  assert.deepEqual([own.opened.length, again, play], [2, shown.id, true]);
  assert.ok(at >= 42, `from ${at}`);
  assert.equal(player.seen().plays, true);
});

test("a kept video deleted while it's open is downloaded and played again by Play", async () => {
  const shown = vod({ media: true });
  const player = await open(shown);
  await player.click(30);
  await player.becomes({ media: false });
  assert.equal(player.seen().open, false);
  await player.play();
  await downloads(shown.id, 0.1, { streamed: true });
  assert.deepEqual(own.opened.at(-1), [shown.id, 30, true]);
  assert.equal(player.seen().plays, true);
});

// Source: Player.svelte `getting`; ffmpeg.svelte.ts: "What waits for it, with nothing of its own in yet, says so".
test("Play says VODscribe's ffmpeg is downloading, till the video comes in or comes whole", async () => {
  const shown = vod();
  const player = await open(shown);
  ffmpeg.start();
  await player.play();
  await downloads(shown.id, 0, { streamed: true });
  assert.equal(player.getting(), null, "it's here");
  await ffmpegComes(0.344);
  assert.equal(player.getting(), "Downloading ffmpeg, 34%");
  await downloads(shown.id, 0, { streamed: false });
  assert.equal(player.getting(), null, "downloaded whole, it needs none");
  await downloads(shown.id, 0.1, { streamed: true });
  assert.equal(player.getting(), null, "coming in");
  await downloads(shown.id, 0, { streamed: true });
  await ffmpegComes(null);
  assert.equal(player.getting(), null, "it's in");
});

// Source: Player.svelte `onceIn` ("It plays once it's in.", the note under the player).
test("a VOD whose length isn't known plays once it's in, and says nothing's wrong till then", async () => {
  const shown = vod({ duration: null });
  own.refuses = "This VOD has no file here to play.";
  const player = await open(shown);
  await player.play();
  await downloads(shown.id, 0.4);
  assert.deepEqual([player.seen().error, player.seen().plays], [null, true]);
  own.refuses = null;
  await player.becomes({ media: true, duration: 600 });
  await downloads(shown.id, null);
  assert.deepEqual(own.opened, [[shown.id, 0, true]]);
  assert.equal(player.seen().plays, true);
});

test("paused before it's in, it opens there and waits for Play", async () => {
  const shown = vod({ duration: null });
  const player = await open(shown);
  await player.play();
  await downloads(shown.id, 0.4);
  await player.key(" ");
  assert.equal(player.seen().plays, false);
  await player.line(30);
  await player.key(" ");
  await player.becomes({ media: true, duration: 600 });
  await downloads(shown.id, null);
  assert.deepEqual(own.opened, [[shown.id, 30, false]]);
});

// Source: Player.svelte `pending` ("Play, pause and jumps change it, and the player takes it as it comes").
test("a file opened to play and paused before the app's own player is made opens paused", async () => {
  const { ask } = ownPlayer;
  /** @type {(draws: boolean) => void} */
  let say = () => {};
  ownPlayer.ask = () => new Promise((resolve) => (say = resolve));
  try {
    const player = await open(vod(file), { time: 30, play: true });
    await player.key(" ");
    assert.equal(player.seen().plays, false);
    ownPlayer.ask = async () => true;
    say(true);
    await settle();
    assert.deepEqual([own.opened.length, own.playing, player.seen().plays], [1, false, false]);
  } finally {
    ownPlayer.ask = ask;
  }
});

// Source: nativeDriver.ts `opened` ("what was asked meanwhile is done now").
test("a file that's slow to open says Pause meanwhile, and paused then it opens paused", async () => {
  const { player_open } = commands;
  let read = () => {};
  commands.player_open = async (args) => {
    await new Promise((resolve) => (read = () => resolve(null)));
    return player_open(args);
  };
  try {
    const player = await open(vod(file), { time: 30, play: true });
    assert.equal(player.seen().plays, true);
    await player.key(" ");
    assert.equal(player.seen().plays, false);
    read();
    await settle();
    assert.deepEqual([own.opened.length, own.playing, player.seen().plays], [1, false, false]);
  } finally {
    commands.player_open = player_open;
  }
});

test("its download failing takes back the Play that waited for it", async () => {
  const shown = vod({ duration: null });
  const player = await open(shown);
  await player.play();
  await downloads(shown.id, null, { error: "HTTP Error 503" });
  await player.becomes({ media: true, duration: 600 });
  assert.deepEqual([own.opened, player.seen().open], [[], false]);
});

// Source: embed.ts `local` ("The video plays here once it's downloaded.").
test("where the app's own player can't draw, a VOD downloaded to play plays once it's in", async () => {
  const shown = vod();
  const { ask } = ownPlayer;
  ownPlayer.ask = async () => false;
  /** What the web view's player would be given. @type {number[]} */
  const streamed = [];
  commands.media_url = ({ id }) => (streamed.push(id), Promise.reject("No media server here."));
  try {
    const player = await open(shown);
    await player.play();
    await downloads(shown.id, 0.4, { streamed: true });
    assert.equal(player.seen().error, "The video plays here once it's downloaded.");
    await player.becomes({ media: true });
    await downloads(shown.id, null);
    assert.deepEqual(streamed, [shown.id]);
  } finally {
    ownPlayer.ask = ask;
    delete commands.media_url;
  }
});

test("a download that fails there leaves Play to start at the playhead, not where the VOD was opened", async () => {
  const shown = vod();
  const { ask } = ownPlayer;
  ownPlayer.ask = async () => false;
  try {
    const player = await open(shown, { time: 30, play: true });
    await player.play();
    await downloads(shown.id, 0.4, { streamed: true });
    await player.click(90);
    await downloads(shown.id, null, { error: "HTTP Error 503" });
    assert.deepEqual([player.seen().open, player.starts()], [false, 90]);
  } finally {
    ownPlayer.ask = ask;
  }
});

// Source: embed.ts `local` ("A file on this computer ... in the app's own player"); Player.svelte ("waits for Play ... and so does sound alone").
test("a sound file of yours waits for Play, then plays in the app's own player", async () => {
  const song = vod({ ...file, source_path: "/home/me/song.mp3", audio_only: true });
  const player = await open(song, { time: 30, play: false });
  assert.deepEqual(own.opened, [], "nothing to show before Play");
  await player.play();
  assert.deepEqual(own.opened, [[song.id, 30, true]]);
  assert.equal(web.length, 0, "not the web view's");
});

// Source: LocalPlayer.svelte `onError`, a file's drive gone as it plays.
test("a file the web view's player broke off at is opened again by Play, where it was", async () => {
  const { ask } = ownPlayer;
  ownPlayer.ask = async () => false;
  commands.media_url = () => "http://127.0.0.1:1/a.mp4";
  try {
    const player = await open(vod(file));
    await player.play();
    web[0].loaded();
    Object.assign(web[0], { currentTime: 42, error: { code: 2 } });
    web[0].breaks();
    await settle();
    assert.deepEqual([player.seen().open, player.seen().plays], [false, false]);
    assert.equal(player.seen().error, "This video couldn't be played.");
    await player.play();
    assert.equal(web.length, 2);
    assert.deepEqual([web[1].currentTime, web[1].paused, player.seen().error], [42, false, null]);
  } finally {
    ownPlayer.ask = ask;
    delete commands.media_url;
  }
});

// Source: Player.svelte `pending` ("the player takes it as it comes").
test("a jump made while a site's player loaded isn't made again when the video is kept", async () => {
  const shown = vod(youtube);
  const player = await open(shown);
  await player.line(100);
  await player.line(200);
  await says({ event: "onReady" });
  assert.deepEqual(told, ["seekTo 200", "playVideo"]);
  await says({ event: "infoDelivery", info: { currentTime: 200, playerState: 1 } });
  await says({ event: "infoDelivery", info: { currentTime: 400, playerState: 2 } });
  await player.becomes({ media: true });
  assert.deepEqual(own.opened, [[shown.id, 400, false]]);
  assert.deepEqual([own.time, own.playing, player.seen().at], [400, false, 400]);
});

test("Play pressed while a site's player loads plays once it has, from where the timeline was clicked", async () => {
  const player = await open(vod(youtube));
  await player.click(300);
  await player.play();
  assert.equal(player.seen().plays, true, "the bar shows Pause");
  await player.click(320);
  assert.equal(player.seen().plays, true, "a click on the timeline leaves it so");
  await says({ event: "onReady" });
  assert.deepEqual([told[0], told.includes("playVideo")], ["seekTo 320", true]);
  assert.equal(player.seen().plays, true);
});

test("paused again while a site's player loads, it comes up paused", async () => {
  const player = await open(vod(youtube));
  await player.play();
  await player.key(" ");
  assert.equal(player.seen().plays, false);
  await says({ event: "onReady" });
  assert.deepEqual(told, ["pauseVideo"]);
  assert.equal(player.seen().plays, false);
});

// Source: starting.ts ("made to play, YouTube's says it's unstarted ... and each starts a moment later all the same").
test("paused and moved while a site's player loads, it's paused there though it says it hasn't started", async () => {
  const player = await open(vod(youtube));
  await player.play();
  await player.click(30);
  await player.key(" ");
  await says({ event: "initialDelivery", info: { playerState: -1, currentTime: 0 } });
  assert.deepEqual(told, ["seekTo 30", "pauseVideo"]);
  await says({ event: "infoDelivery", info: { playerState: 1, currentTime: 30 } });
  assert.deepEqual(told, ["seekTo 30", "pauseVideo", "pauseVideo"]);
  assert.equal(player.seen().plays, false);
  await says({ event: "infoDelivery", info: { playerState: 2, currentTime: 30 } });
  assert.deepEqual([player.seen().plays, Math.floor(player.seen().at)], [false, 30]);
});

// Source: Player.svelte `playing` ("Asked to play and still loading, it plays, as far as the bar is concerned.").
test("the bar goes on saying Pause as a file's player comes, before a frame is drawn or its video starts", async () => {
  const { ask } = ownPlayer;
  ownPlayer.ask = async () => false;
  const { play } = Video.prototype;
  // Asked to play it isn't paused, though nothing plays yet (the HTML spec's play()).
  Video.prototype.play = function () {
    this.paused = false;
    return new Promise(() => {});
  };
  /** Let go of by the spec: when its address comes. @type {(url: string) => void} */
  let comes = () => {};
  commands.media_url = () => new Promise((resolve) => (comes = resolve));
  const draw = page.requestAnimationFrame;
  try {
    for (const paused of [false, true]) {
      web = [];
      const player = await open(vod(file));
      await player.play();
      if (paused) await player.key(" ");
      page.requestAnimationFrame = () => 0;
      await settle(); // The frame asked for before that.
      comes("http://127.0.0.1:1/a.mp4");
      await settle();
      assert.equal(web.length, 1);
      assert.deepEqual([player.seen().plays, web[0].paused], [!paused, paused]);
      page.requestAnimationFrame = draw;
      end();
    }
  } finally {
    Object.assign(page, { requestAnimationFrame: draw });
    Video.prototype.play = play;
    ownPlayer.ask = ask;
    delete commands.media_url;
  }
});

// Source: Player.svelte `go`: "Now, as the time is, not at the next frame's reading". A script (or a quick hand) that
// saw the time move and found no Pause took the video for paused.
test("a line clicked says Pause with the time it goes to, before a frame is drawn", async () => {
  const player = await open(vod(file));
  const draw = page.requestAnimationFrame;
  try {
    page.requestAnimationFrame = () => 0;
    await settle(); // The frame asked for before that.
    await player.click(12);
    assert.deepEqual([player.seen().at, player.seen().plays], [12, false], "moved, it's paused still");
    await player.line(25);
    assert.deepEqual([player.seen().at, player.seen().plays], [25, true]);
  } finally {
    page.requestAnimationFrame = draw;
  }
});

// Source: Player.svelte `onKey` ("Held down, it's one press.").
test("captions and mute held down are one press", async () => {
  prefs.captions = true;
  const player = await open(vod(file));
  await player.play();
  for (const repeat of [false, true]) assert.equal(await player.key("C", { shiftKey: true, repeat }), true);
  assert.equal(prefs.captions, false);
  for (const repeat of [false, true]) await player.key("M", { shiftKey: true, repeat });
  assert.equal(player.muted(), true);
});

test("Space and the arrows are the player's while it loads, not the page's", async () => {
  const player = await open(vod(youtube));
  await player.click(300);
  assert.equal(await player.key(" "), true);
  assert.equal(await player.key("ArrowRight"), true);
  assert.deepEqual([player.seen().plays, player.seen().at], [true, 305]);
});

// Source: Player.svelte `failed` ("Play starts another").
test("a Kick stream that didn't come is asked for again by the next Play, its reason shown till then", async () => {
  let asked = 0;
  commands.kick_stream = () => (asked++, []);
  try {
    const player = await open(vod({ platform: "kick" }));
    await player.line(30);
    assert.deepEqual(player.seen(), {
      open: false,
      plays: false,
      at: 30,
      error: "Kick didn't return a playable stream for this VOD.",
    });
    await player.play();
    assert.equal(asked, 2);
    await player.key(" ");
    assert.equal(asked, 3);
  } finally {
    delete commands.kick_stream;
  }
});

test("a file that didn't open, its drive out, opens at the next Play where the playhead is", async () => {
  own.refuses = "The file is gone: /videos/a.mp4";
  const shown = vod(file);
  const player = await open(shown);
  assert.deepEqual([player.seen().open, player.seen().error], [false, own.refuses]);
  own.refuses = null;
  await player.play();
  assert.deepEqual(own.opened, [
    [shown.id, 0, false],
    [shown.id, 0, true],
  ]);
  assert.deepEqual(player.seen(), { open: true, plays: true, at: player.seen().at, error: null });
});

// Source: Player.svelte ("A site's VOD still waits for Play (nothing of the site's loads before)").
test("a kept video deleted before Play leaves its site alone, the captions' strip in place", async () => {
  prefs.captions = true;
  const shown = vod({ ...youtube, media: true });
  const player = await open(shown);
  await player.click(30);
  await player.becomes({ media: false });
  assert.deepEqual([frame, player.seen().open, player.captions()], [null, false, true]);
  await player.play();
  assert.match(frame.src, /start=30&autoplay=1/);
});

test("a kept video deleted while it plays goes on in its site's player", async () => {
  const player = await open(vod({ ...youtube, media: true }));
  await player.play();
  await player.becomes({ media: false });
  assert.match(frame.src, /autoplay=1/);
});

// Source: clips.svelte.ts `open` (`fromSite`: whether a clip's stretch is downloaded).
test("a video kept as it was watched is a file here for its clips", async () => {
  const shown = vod();
  const player = await open(shown);
  await player.play();
  await downloads(shown.id, 0.1, { streamed: true });
  assert.equal(clips.fromSite, true);
  await player.becomes({ media: true });
  await downloads(shown.id, null);
  assert.equal(clips.fromSite, false);
});

// Source: Player.svelte `onClipDrag`; the Clip button's title: "Clip the lit-up stretch (or each one selected)".
test("the Clip button dragged takes each stretch picked, as its click does", async () => {
  const player = await open(vod(file));
  snippets.set([
    { kind: "segment", start: 10, end: 20 },
    { kind: "segment", start: 30, end: 40 },
  ]);
  player.drag({ clientX: 100, clientY: 100 });
  assert.deepEqual([clips.carried, clips.carrying], [2, null]);
  letGo();
  await settle();
  assert.equal(clips.carryingAny, false);
  // With none picked, the one at the playhead.
  snippets.clear();
  player.drag({ clientX: 100, clientY: 100 });
  assert.deepEqual([clips.carried, clips.carrying], [0, { start: 0, end: 600 }]);
  letGo();
  await settle();
});

// Source: Player.svelte `again`; app vods.rs `retranscribe_vod`: "Only finished VODs can be transcribed again."
test("Transcribe again isn't offered, nor asked about, while part of the VOD is being transcribed again", async () => {
  /** What the app was asked: a question's dialog, or the command. @type {string[]} */
  const asked = [];
  const { invoke } = page.shell;
  page.shell.invoke = async (/** @type {string} */ name, /** @type {unknown} */ args) => {
    if (/dialog|retranscribe/.test(name)) asked.push(name);
    return name.includes("dialog") ? "Transcribe again" : invoke(name, args);
  };
  try {
    const player = await open(vod({ ...file, status: "transcribing" }));
    await player.key("t");
    assert.deepEqual([player.lead(), asked], [undefined, []]);
    assert.equal(player.refused(), "Only finished VODs can be transcribed again.");
    await player.becomes({ status: "done" });
    await player.key("t");
    assert.equal(player.lead(), "Transcribe again…");
    assert.deepEqual([asked.length, asked.at(-1), player.refused()], [2, "retranscribe_vod", null]);
  } finally {
    page.shell.invoke = invoke;
  }
});

// Source: speechModel.svelte.ts `whenReady`: "there's one question, however many times T is pressed". T is one of the
// ways to ask for a transcription; the others go through it too (the rows', the transcript's, the menus').
test("T pressed again and again with nothing to transcribe with asks once, and canceled asks for nothing", async () => {
  /** @type {string[]} */
  const asked = [];
  /** @type {(button: string) => void} */
  let click = () => {};
  const { invoke } = page.shell;
  page.shell.invoke = async (/** @type {string} */ name, /** @type {unknown} */ args) => {
    if (/dialog|download_|transcribe_|retry/.test(name)) asked.push(name);
    if (name === "transcription_needs") return { processor_bytes: 949_807_475, card: null };
    return name.includes("dialog") ? new Promise((resolve) => (click = resolve)) : invoke(name, args);
  };
  try {
    const player = await open(vod({ ...file, status: "none", transcribed: "none" }));
    for (let i = 0; i < 3; i++) void player.key("t");
    await settle();
    assert.deepEqual(asked, ["plugin:dialog|message"]);
    click("Cancel");
    await settle();
    assert.deepEqual([asked, player.refused()], [["plugin:dialog|message"], null]);
    void player.key("t");
    await settle();
    click("Download");
    await settle();
    assert.deepEqual(asked.slice(1, 3), ["plugin:dialog|message", "download_speech_model"]);
    assert.ok(asked.includes("transcribe_stretch"), "the transcription asked for after it");
  } finally {
    page.shell.invoke = invoke;
  }
});

// Source: Player.svelte `playOff` ("in the web demo Play is grayed out, and nothing else starts them").
test("the web demo doesn't try to play a Kick VOD by its transcript or timeline; it's where Play would start", async () => {
  const kick = { platform: "kick", url: "https://kick.com/ana/videos/1" };
  page.demo(true);
  try {
    const player = await open(vod(kick));
    await player.line(40);
    assert.deepEqual([player.seen().open, player.starts()], [false, 40]);
    await player.click(50);
    await player.play();
    assert.deepEqual([player.seen().open, player.seen().plays, player.starts()], [false, false, 50]);
    assert.equal(player.seen().error, null);
    // One its site's player plays there is played.
    end();
    const other = await open(vod(youtube));
    await other.line(40);
    assert.equal(other.seen().open, true);
  } finally {
    page.demo(false);
  }
});
