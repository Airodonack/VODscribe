// The edit view's script (EditView.svelte), and its timeline's (Scrubber.svelte),
// as they are but for their markup, there being no page to draw it on here,
// with the real stores, api.ts and player's page side (editPlayer.ts,
// nativeDriver.ts), and the shell faked.
// node --test apps/desktop/src/lib/EditView.test.mjs
import assert from "node:assert/strict";
import { register } from "node:module";
import { afterEach, test } from "node:test";

/** What a spec looks at in each. */
const looks = {
  EditView: `{ lane: () => lane, getting: () => getting, pending: () => pending,
  seen: () => ({ at: reading.now, plays: reading.playing }), togglePlay, seekTo, moveCurrent, onKey, onpiece,
  sources: () => sources, hover: (vodId) => void (hoveredSource = vodId),
  sized: () => (hostSize = { width: 640, height: 360 }),
  // The picture's frame, there once the edit is (its markup's \`{#if edit}\`).
  drawn: () => void (host = edit ? {} : undefined) }`,
  Scrubber: `{ press: (held) => void (drag = held), held: () => drag, onUp }`,
};
const component = "export default function Part() {}";
const fakes = {
  "@tauri-apps/api/core": `export const invoke = (...a) => globalThis.shell.invoke(...a);
    export const convertFileSrc = (path) => path, isTauri = () => true;`,
  "@tauri-apps/api/event": `export const listen = (...a) => globalThis.shell.listen(...a);`,
  // What's drawn over the picture: what it says.
  "./screenOverlay": `export const show = (said) => void (globalThis.over = said);
    export const hint = (text) => text, caption = hint, framed = (picture, label) => label;`,
};
const hooks = `
import { existsSync } from "node:fs";
import { stripTypeScriptTypes } from "node:module";
import { readFile } from "node:fs/promises";
import { compile, compileModule } from ${JSON.stringify(import.meta.resolve("svelte/compiler"))};
const fakes = ${JSON.stringify(fakes)}, looks = ${JSON.stringify(looks)}, component = ${JSON.stringify(component)};
const code = (source) => ({ url: "data:text/javascript," + encodeURIComponent(source), shortCircuit: true });
export async function resolve(specifier, context, next) {
  if (fakes[specifier]) return code(fakes[specifier]);
  // The player's screen, with no page to put it on.
  if (specifier === "svelte" && context.parentURL?.endsWith("/editPlayer.ts"))
    return code(\`export const unmount = () => {};
      export const mount = (part, { target }) => {
        if (!target) throw new TypeError("nowhere to put the screen");
        return {};
      };\`);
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
/** The page's window, as far as the script uses it: no frame is ever drawn. @type {any} */
const page = globalThis;
page.requestAnimationFrame = () => 0;
page.cancelAnimationFrame = () => {};
const events = { addEventListener() {}, removeEventListener() {} };
page.window = { ...events, matchMedia: () => ({ ...events, matches: false }) };
page.ResizeObserver = class {
  observe() {}
  disconnect() {}
};

/** The edits as the app has them, their pieces all of VOD 7, a minute each. @type {Record<number, any[]>} */
const app = {
  1: [{ id: 11, vod_id: 7, start: 0, end: 60 }],
  2: [{ id: 21, vod_id: 7, start: 60, end: 120 }],
  3: [],
  4: [41, 42, 43].map((id, i) => ({ id, vod_id: 7, start: i * 60, end: i * 60 + 60 })),
  5: [{ id: 51, vod_id: 7, start: 0, end: 60 }],
  6: [],
  // Two pieces kept of VOD 8, removed with its video, and one of a VOD there is, all of one title.
  8: [
    { id: 81, vod_id: 91, start: 0, end: 60, vod_title: "Day 1", kept_from: { vod_id: 8, start: 600 } },
    { id: 82, vod_id: 7, start: 0, end: 60, vod_title: "Day 1", kept_from: null },
    { id: 83, vod_id: 92, start: 2, end: 60, vod_title: "Day 1", kept_from: { vod_id: 8, start: 300 } },
  ],
};
/** 5 is a clip of VOD 7's clip bar. @param {number} id */
const edit = (id) => ({
  id,
  title: `Edit ${id}`,
  status: "none",
  revision: 1,
  pieces: app[id].length,
  length: app[id].length * 60,
  vod_ids: [7],
  ranges: [],
  snippet_of: id === 5 ? { kind: "vod", id: 7 } : null,
});
/** Whether VOD 7's footage is here. */
let here = true;
/** The edit the app can't open in its player. @type {number | null} */
let wontOpen = null;
/** What the page has asked the app's player to do, in order. @type {string[]} */
const asked = [];
let seq = 0;
/** What the player says. @param {number} time @param {boolean} playing */
const status = (time, playing) => ({ seq: ++seq, time, playing, running: playing, speed: 1, shown: time, fps: 30 });
/** @type {Record<string, (args: any) => unknown>} */
const commands = {
  list_edits: () => [1, 2, 3, 4, 6].map(edit),
  get_edit: ({ id }) => ({ edit: edit(id), pieces: app[id] }),
  move_piece({ id, index }) {
    const rest = app[4].filter((p) => p.id !== id);
    app[4] = [...rest.slice(0, index), ...app[4].filter((p) => p.id === id), ...rest.slice(index)];
    return commands.get_edit({ id: 4 });
  },
  player_available: () => true,
  player_open_edit({ id, at }) {
    asked.push(`open ${id} at ${at}`);
    if (id === wontOpen) throw "The library couldn't be read.";
    return { fps: 30, duration: 60, status: status(at, false) };
  },
  player_play: () => (asked.push("play"), status(0, true)),
  player_pause: () => (asked.push("pause"), status(0, false)),
  player_seek: ({ time, play }) => (asked.push(`seek ${time}`), status(time, play)),
  player_plan: ({ id }) => app[id].map((p, i) => ({ at: i * 60, length: 60, piece_id: p.id, footage: here })),
  retry_footage: ({ id }) => void asked.push(`fetch ${id} again`),
  get_timeline: () => ({ layers: [], events: [], marks: { user: true, imported: true } }),
};
/** @type {Map<string, Set<(e: { payload: unknown }) => void>>} */
const listeners = new Map();
page.shell = {
  /** @param {string} name @param {unknown} args */
  invoke: async (name, args) => commands[name]?.(args) ?? [],
  /** @param {string} name @param {(e: { payload: unknown }) => void} handler */
  async listen(name, handler) {
    listeners.set(name, (listeners.get(name) ?? new Set()).add(handler));
    return () => listeners.get(name)?.delete(handler);
  },
};
/** The app says `name` of `payload`. @param {string} name @param {unknown} payload */
const tell = (name, payload) => listeners.get(name)?.forEach((handler) => handler({ payload }));

const { effect_root, get, set, state } = await import(/** @type {string} */ ("svelte/internal/client"));
const { edits } = await import("./edits.svelte.ts");
const { cuts } = await import("./cuts.svelte.ts");
const { ffmpeg } = await import("./ffmpeg.svelte.ts");
const { nav } = await import("./nav.svelte.ts");
const { toast } = await import("./toasts.svelte.ts");
const { default: EditView } = await import("./EditView.svelte");
const { default: Scrubber } = await import("./Scrubber.svelte");
edits.start();
await settle();

/** The view shown, ended after the spec. @type {() => void} */
let end = () => {};
afterEach(() => end());
/** Edit `id` open in the view, with `vods` in the library: what's looked at in it, once all it asks for has come.
 *  @param {number} id @param {{ id: number, title: string }[]} [vods] */
async function open(id, vods = []) {
  edits.openEdit(id);
  /** @type {any} */
  let shown;
  const props = { vods: new Map(vods.map((v) => [v.id, v])), onopenvod() {} };
  end = effect_root(() => void (shown = /** @type {any} */ (EditView)(null, props)));
  shown.look.drawn();
  await settle();
  return shown.look;
}

// Source: crates/core edits.rs `EditPiece::kept_from`: a VOD removed with its video leaves a source for each piece.
test("the pieces kept of a VOD removed have one link, by the VOD and not its title, and light up together", async () => {
  const look = await open(8, [{ id: 7, title: "Day 1" }]);
  assert.deepEqual(look.sources(), [
    { vodId: 8, title: "Day 1", count: 2, first: 600, gone: true },
    { vodId: 7, title: "Day 1", count: 1, first: 0, gone: false },
  ]);
  const lit = () => look.lane().map((/** @type {{ lit: boolean }} */ band) => band.lit);
  look.hover(8);
  assert.deepEqual(lit(), [true, false, true]);
  look.hover(7);
  assert.deepEqual(lit(), [false, true, false]);
  look.hover(null);
});

// crates/core db.rs `add_vod`: one taken out of the list and kept for other clips is "listed again", its id the same.
test("a VOD back in the library under the id it had has its link back, to the moment its first piece is of", async () => {
  const look = await open(8, [
    { id: 7, title: "Day 1" },
    { id: 8, title: "Day 1, again" },
  ]);
  assert.deepEqual(look.sources()[0], { vodId: 8, title: "Day 1, again", count: 2, first: 600, gone: false });
});

// Source: edits.svelte.ts `unfetched` ("till then none of it is on its way"); EditView.svelte's lane.
test("a piece whose footage couldn't be downloaded stops saying it's downloading, till an edit is opened", async () => {
  here = false;
  const look = await open(1);
  const loading = () => look.lane().map((/** @type {{ loading?: number }} */ band) => band.loading);
  assert.deepEqual(loading(), [0], "waiting for it");
  tell("footage", { vod_id: 7, error: "HTTP Error 403: Forbidden" });
  await settle();
  assert.deepEqual(loading(), [undefined], "it failed");
  tell("footage-progress", { vod_id: 7, from: 0, to: 60, progress: 0.5, usable: 30 });
  await settle();
  assert.deepEqual(loading(), [0.5], "downloading after all, for something else");
  tell("footage", { vod_id: 7, error: "HTTP Error 403: Forbidden" });
  edits.openEdit(2);
  await settle();
  assert.deepEqual(loading(), [0], "opened, it's asked for");
  here = true;
});

// Source: player.rs `retry_footage`: "the user opened it again, or said to try again"; edits.svelte.ts `openEdit`:
// "Its player has it open already, so opening it there asks for nothing."
for (const [how, again] of /** @type {[string, () => void][]} */ ([
  ["the open edit's row is clicked", () => edits.openEdit(1)],
  ["Try again is pressed", () => (toast.shown?.action?.run(), toast.hide())],
]))
  test(`footage that couldn't be downloaded is asked for again as ${how}`, async () => {
    here = false;
    const look = await open(1);
    look.togglePlay();
    await settle();
    tell("footage", { vod_id: 7, error: "The site is having problems right now. Try again later." });
    await settle();
    assert.equal(toast.shown?.action?.label, "Try again");
    asked.length = 0;
    again();
    await settle();
    assert.deepEqual(asked, ["fetch 1 again"], "and it plays on");
    assert.equal(toast.shown, null);
    assert.deepEqual(
      look.lane().map((/** @type {{ loading?: number }} */ band) => band.loading),
      [0],
      "waiting for it",
    );
    here = true;
  });

// Source: EditView.svelte `getting`: "Footage it waits for is read with an ffmpeg that's to come first".
test("an edit waiting for footage says VODscribe's ffmpeg is downloading while it is", async () => {
  here = false;
  ffmpeg.start();
  const look = await open(1);
  tell("ffmpeg-progress", 0.5);
  await settle();
  assert.equal(look.getting(), "Downloading ffmpeg, 50%");
  tell("footage-progress", { vod_id: 7, from: 0, to: 60, progress: 0.5, usable: 30 });
  await settle();
  assert.equal(look.getting(), null, "its footage is coming in");
  tell("ffmpeg-progress", null);
  tell("footage", { vod_id: 7, error: null });
  here = true;
});

// Source: edits.svelte.ts `unfetched`: "Without a network it's tried again by itself (footage.rs `away`), and is still
// here till some of it is in"; the store's `footage` news: "Said once, however often it's tried again by itself".
test("without a network it's said once, and no longer once the footage comes in by itself", async () => {
  here = false;
  const look = await open(1);
  const loading = () => look.lane()[0].loading;
  const says = () => toast.shown?.message ?? "";
  const fails = async () => {
    tell("footage-progress", { vod_id: 7, from: 0, to: 60, progress: 0, usable: null });
    await settle();
    const during = loading();
    tell("footage", { vod_id: 7, error: "Couldn't connect. Check your internet connection and try again." });
    await settle();
    return during;
  };
  await fails();
  assert.match(says(), /^Couldn't download the footage: Couldn't connect\./);
  toast.hide();
  assert.equal(await fails(), undefined, "each try alone isn't it downloading");
  assert.equal(says(), "", "said again");
  // Another reason is news.
  tell("footage", { vod_id: 7, error: "That video is private." });
  assert.match(says(), /private/);
  tell("footage-progress", { vod_id: 7, from: 0, to: 60, progress: 0.1, usable: null });
  await settle();
  assert.notEqual(loading(), undefined);
  assert.equal(says(), "", "it downloads after all");
  here = true;
});

// Source: EditView.svelte: "Another edit opened in this view: the one playing pauses ... from then on nothing is sent
// to the one before, which would play on till that's open, or for good if it can't be".
for (const opens of [true, false])
  test(`an edit playing pauses as another is opened, ${opens ? "before that's open" : "though that one can't be"}`, async () => {
    const look = await open(1);
    look.togglePlay();
    await settle();
    asked.length = 0;
    wontOpen = opens ? null : 2;
    edits.openEdit(2);
    await settle();
    wontOpen = null;
    assert.deepEqual(asked.slice(0, 2), ["pause", "open 2 at 0"]);
    assert.ok(!asked.includes("play"));
  });

// Source: EditView.svelte: "Now, as the time is (Player.svelte `go`)."
test("a line of the edit's transcript clicked says Pause with the time it goes to, before a frame is drawn", async () => {
  const look = await open(1); // (No frame is ever drawn here.)
  assert.equal(look.seen().plays, false);
  edits.wanted = { time: 25 };
  await settle();
  assert.deepEqual(look.seen(), { at: 25, plays: true });
});

// Source: EditView.svelte: "the new one starts where its playhead was left this session".
test("another edit opens where its own playhead was left, not at that of the one before", async () => {
  const look = await open(1);
  look.seekTo(40);
  nav.note({ kind: "edit", id: 2 }, { time: 25 });
  asked.length = 0;
  edits.openEdit(2);
  await settle();
  assert.equal(asked[0], "open 2 at 25");
});

// Source: player.rs `player_open`: an open "fails if the page ... opened another, while the file was being probed";
// editPlayer.ts `late`: "makes this opening's answer a late one".
test("an edit opened again before its first opening has answered plays, whatever that one answers", async () => {
  await open(1);
  const opens = commands.player_open_edit;
  /** @type {{ id: number, answer: (e?: string) => void }[]} */
  const opening = [];
  commands.player_open_edit = (args) =>
    new Promise((resolve, reject) =>
      opening.push({ id: args.id, answer: (e) => (e ? reject(e) : resolve(opens(args))) }),
    );
  edits.error = null;
  nav.note({ kind: "edit", id: 2 }, { time: 25 });
  for (const id of [2, 4, 2]) {
    edits.openEdit(id);
    await settle();
  }
  assert.deepEqual(
    opening.map((o) => o.id),
    [2, 4, 2],
  );
  opening[0].answer("closed while opening");
  opening[1].answer("closed while opening");
  await settle();
  asked.length = 0;
  opening[2].answer();
  await settle();
  commands.player_open_edit = opens;
  assert.deepEqual([edits.error, asked], [null, ["open 2 at 25", "seek 25"]]);
});

// Source: EditView.svelte `empty`: "not while they're still being read, or couldn't be".
test("only an edit with no pieces says it's empty, not one whose pieces are still being read", async () => {
  const look = await open(1);
  look.sized();
  const says = () => String(page.over ?? "").slice(0, 14);
  const read = commands.get_edit;
  let answer = () => {};
  commands.get_edit = (args) => new Promise((resolve) => (answer = () => resolve(read(args))));
  edits.openEdit(2);
  await settle();
  assert.deepEqual([look.lane(), says()], [[], ""], "being read");
  answer();
  await settle();
  assert.deepEqual([look.lane().length, says()], [1, ""]);
  commands.get_edit = read;
  edits.openEdit(3);
  await settle();
  assert.equal(says(), "Empty for now.");
});

test("where an edit waits for footage isn't shown on the next one while that's planned", async () => {
  here = false;
  const look = await open(1);
  assert.equal(look.pending().length, 1);
  here = true;
  const plan = commands.player_plan;
  commands.player_plan = () => new Promise(() => {});
  edits.openEdit(2);
  await settle();
  commands.player_plan = plan;
  assert.deepEqual(look.pending(), []);
});

// Source: EditView.svelte `moveCurrent`: "so pressing again moves it on, once it's there".
test("the piece at the playhead moved twice quickly moves two places", async () => {
  const look = await open(4);
  look.moveCurrent(1);
  look.moveCurrent(1);
  await settle();
  assert.deepEqual(
    look.lane().map((/** @type {{ id: number }} */ band) => band.id),
    [42, 43, 41],
  );
});

// Source: EditView.svelte `onKey`: "Where they can't, all that isn't playing still works, as its buttons do".
test("where edits can't play in the window, the timeline's keys still work", async () => {
  commands.player_available = () => false;
  const look = await open(4);
  commands.player_available = () => true;
  const [first, second] = look.lane().map((/** @type {{ id: number }} */ band) => band.id);
  look.onKey({ key: "ArrowRight", code: "ArrowRight", ctrlKey: true, preventDefault() {} });
  await settle();
  assert.deepEqual([look.lane()[0].id, look.lane()[1].id], [second, first]);
});

// Source: EditView.svelte: "a clip of a clip bar opening is undefined till it's loaded, which can be after the app
// has said" (`get_edit` waits for the library, `player_available` doesn't).
test("a clip of a clip bar has a player, however late its details are read", async () => {
  const read = commands.get_edit;
  let answer = () => {};
  commands.get_edit = (args) => new Promise((resolve) => (answer = () => resolve(read(args))));
  asked.length = 0;
  const look = await open(5);
  assert.deepEqual(asked, []);
  answer();
  commands.get_edit = read;
  await settle();
  look.drawn();
  await settle();
  assert.equal(asked[0], "open 5 at 0");
});

/** Edit 6's pieces: a group of `inside`, then a piece to `end`; each under the id it has, as an undo puts them back
 *  (crates/core edits.rs `ids_put_back`). @param {number[][]} inside */
function putBack(inside, end = 260) {
  let lastId = 60;
  const group = { id: ++lastId, title: "Goal" };
  const piece = (/** @type {number[]} */ [start, end], /** @type {{ id: number, title: string } | null} */ group) => ({
    id: ++lastId,
    vod_id: 7,
    title: "",
    start,
    end,
    group,
  });
  app[6] = [...inside.map((range) => piece(range, group)), piece([200, end], null)];
}

// Source: edits.svelte.ts `openGroup` ("Closed once it's gone").
test("a group that's open stays open over an undo, till it's gone", async () => {
  putBack([
    [0, 60],
    [60, 100],
  ]);
  const look = await open(6);
  const bands = () => look.lane().map((/** @type {import("./Scrubber.svelte").LanePiece} */ b) => !!b.inGroup);
  assert.deepEqual(bands(), [false, false], "closed, the group is one band");
  look.onpiece.open(app[6][0].group.id);
  assert.deepEqual(bands(), [true, true, false]);
  for (const [what, end] of /** @type {const} */ ([
    ["a chapter's undone", 100],
    ["a trim in it's undone", 120],
  ])) {
    putBack([
      [0, 60],
      [60, end],
    ]);
    edits.reload(6);
    await settle();
    assert.deepEqual(bands(), [true, true, false], what);
  }
  putBack([]);
  edits.reload(6);
  await settle();
  assert.deepEqual([bands(), edits.openGroup], [[false], null]);
});

// Source: Scrubber.svelte `onUp`: "A click on a band goes to the piece, letting go of ... a stretch selected"; EditView.svelte
// `stretchHere`: "what Delete takes with nothing selected".
test("a piece's bar clicked after another's edge was handled is what the keys act on", async () => {
  await open(4);
  const endView = end;
  const [first, second] = edits.pieces;
  /** @type {any} */
  let shown;
  /** @type {number[]} */
  const sought = [];
  const props = {
    get pieces() {
      return [
        { id: first.id, start: 0, end: 60, label: "" },
        { id: second.id, start: 60, end: 120, label: "" },
      ];
    },
    onpiece: { handled: (/** @type {number} */ id) => cuts.edgeHandled(id, { start: 0, end: 60 }, "end") },
    onseek: (/** @type {number} */ time) => sought.push(time),
    duration: 180,
    time: 0,
  };
  page.document = { body: { classList: { add() {}, remove() {} } } };
  const endBar = effect_root(() => void (shown = /** @type {any} */ (Scrubber)(null, props)));
  end = () => (endBar(), endView(), void delete page.document);
  await settle();
  // The first's edge clicked (a short piece's bar beside a long one is all edge).
  const range = { start: 0, end: 60, max: null };
  shown.look.press({ kind: "resize", side: "end", x: 0, from: range, start: 0, end: 60, moved: false, id: first.id });
  await settle();
  shown.look.onUp();
  assert.deepEqual([cuts.selection?.start, cuts.selection?.end], [0, 60]);
  shown.look.press({ kind: "piece", x: 0, dx: 0, to: 1, moved: false, id: second.id });
  await settle();
  shown.look.onUp();
  assert.deepEqual([sought, cuts.selection], [[60], null], "Delete would take the first");
});

test("an edit says what stretch is at the playhead while it's open", async () => {
  const look = await open(4);
  look.seekTo(70);
  await settle();
  const here = edits.stretchHere?.();
  assert.deepEqual([here?.start, here?.end], [60, 120]);
  end();
  end = () => {};
  assert.equal(edits.stretchHere, null);
});

// Source: Scrubber.svelte: "They changed while one's held, by an undo: let go, and nothing of it changed".
test("a piece or its edge held as an undo changes the pieces is let go of, and nothing's changed", async () => {
  putBack([]);
  await open(6);
  const endView = end;
  /** @type {any[]} */
  const said = [];
  const note =
    (/** @type {string} */ what) =>
    (/** @type {any[]} */ ...of) =>
      void said.push([what, ...of]);
  /** @type {any} */
  let shown;
  const props = {
    get pieces() {
      return edits.pieces.map(({ id, start, end }) => ({ id, start, end, label: "" }));
    },
    onpiece: { move: note("move"), resize: note("resize"), handled: note("handled"), resizing: note("resizing") },
    onseek: note("seek"),
    duration: 60,
    time: 0,
  };
  // (The page while a drag is on: marked as such.)
  page.document = { body: { classList: { add() {}, remove() {} } } };
  const endBar = effect_root(() => void (shown = /** @type {any} */ (Scrubber)(null, props)));
  end = () => (endBar(), endView(), void delete page.document);
  await settle();
  const range = { start: 200, end: 260, max: null };
  let undone = 260;
  for (const drag of [
    { kind: "piece", x: 0, dx: 9, to: 1, moved: true },
    { kind: "resize", side: "end", x: 0, from: range, start: 200, end: 230, moved: true },
  ]) {
    said.length = 0;
    const { id } = edits.pieces[0];
    shown.look.press({ ...drag, id });
    await settle();
    assert.ok(shown.look.held(), "held");
    edits.reload(6);
    await settle();
    assert.ok(shown.look.held(), "held still, the pieces read again as they are");
    putBack([], (undone += 10));
    edits.reload(6);
    await settle();
    assert.equal(shown.look.held(), null, drag.kind);
    shown.look.onUp();
    assert.deepEqual(said, drag.kind === "resize" ? [["resizing", id, "end", null]] : []);
  }
});

// Source: Scrubber.svelte: "Another piece trimmed, as the answer to the trim before this one comes, only puts it elsewhere".
test("a piece's edge, or the piece, held as the trim of another is answered stays held, and does what it's let go for", async () => {
  await open(4);
  const endView = end;
  const [first, second] = edits.pieces.map((p) => p.id);
  const length = state(60);
  /** @type {any[]} */
  const said = [];
  /** @type {any} */
  let shown;
  const range = { start: 200, end: 260, max: null };
  const props = {
    get pieces() {
      const at = /** @type {number} */ (get(length));
      return [
        { id: first, start: 0, end: at, label: "", range: { start: 0, end: at, max: null } },
        { id: second, start: at, end: at + 60, label: "", range },
      ];
    },
    onpiece: {
      resize: (/** @type {any[]} */ ...of) => void said.push(["resize", ...of]),
      move: (/** @type {any[]} */ ...of) => void said.push(["move", ...of]),
      resizing() {},
    },
    duration: 120,
    time: 0,
  };
  page.document = { body: { classList: { add() {}, remove() {} } } };
  const endBar = effect_root(() => void (shown = /** @type {any} */ (Scrubber)(null, props)));
  end = () => (endBar(), endView(), void delete page.document);
  await settle();
  const drags = [
    { kind: "resize", side: "end", x: 0, from: range, start: 200, end: 230, moved: true, id: second },
    { kind: "piece", x: 0, dx: -90, to: 0, moved: true, id: second },
  ];
  for (const [i, drag] of drags.entries()) {
    shown.look.press(drag);
    await settle();
    set(length, 50 - i);
    await settle();
    assert.ok(shown.look.held(), `${drag.kind} held`);
    shown.look.onUp();
  }
  assert.deepEqual(said, [
    ["resize", second, { ...range, end: 230 }, "end"],
    ["move", second, 0],
  ]);
});
