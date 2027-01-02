// What's done with the open edit's pieces on its timeline: moved past a group
// that's open, pulled off, and trimmed as their VOD is removed. EditView.svelte
// and Scrubber.svelte as they are but for their markup, there being no page to
// draw it on here, with the real stores and api.ts; the shell is faked, and
// the carry itself (dragout.ts).
// node --test apps/desktop/src/lib/editPieces.test.mjs
import assert from "node:assert/strict";
import { register } from "node:module";
import { afterEach, test } from "node:test";

// Each component's own script, and what a spec reaches in it (`look`).
const looks = {
  "/EditView.svelte": `{ onpiece, moveCurrent, lane: () => lane, playhead: (t) => reading.at(t) }`,
  "/Scrubber.svelte": `{ press: (d) => (drag = d), release: onUp }`,
};
const component = "export default function Part() {}";
const fakes = {
  "@tauri-apps/api/core": `export const invoke = (...a) => globalThis.shell.invoke(...a);
    export const convertFileSrc = (path) => path, isTauri = () => true;`,
  "@tauri-apps/api/event": `export const listen = (...a) => globalThis.shell.listen(...a);`,
  "./theme.svelte": `export const theme = { dark: false };`,
  "./dragout": `export const carry = (one) => void globalThis.carried.push(one), carrySet = carry, forgetHidden = () => {};
    export const stretchSaid = (start, end) => start + "-" + end, stretchAt = () => null, holdToCarry = () => ({ stop() {} });
    export const dragEditOut = () => {}, dropsInEdit = dragEditOut, rectOf = dragEditOut, pullStretch = dragEditOut,
      exportStretches = dragEditOut;`,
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
    const look = Object.keys(looks).find((name) => url.endsWith(name));
    const script = source.match(/<script lang="ts">([^]*?)<\\/script>/)[1];
    const parts = (source.match(/<script (lang="ts" module|module lang="ts")>[^]*?<\\/script>/) ?? [""])[0];
    if (!look && !parts) return module(component);
    const text = parts + '<script lang="ts">' + (look ? script + "\\nexport const look = " + looks[look] : "") + "</script>";
    return module(compile(text, { filename: url, generate: "client" }).js.code);
  }
  if (!url.endsWith(".ts")) return next(url, context);
  const source = stripTypeScriptTypes(await readFile(new URL(url), "utf8"), { mode: "transform" });
  return module(url.endsWith(".svelte.ts") ? compileModule(source, { filename: url, generate: "client" }).js.code : source);
}`;
register("data:text/javascript," + encodeURIComponent(hooks), import.meta.url);

const settle = () => new Promise((resolve) => setTimeout(resolve, 5));
/** The page's window, as far as the scripts use it: no frame is ever drawn. @type {any} */
const page = globalThis;
page.requestAnimationFrame = () => 0;
page.cancelAnimationFrame = () => {};
page.window = { addEventListener() {}, removeEventListener() {} };

/** @typedef {{ id: number, vod_id: number, start: number, end: number, group: { id: number, title: string } | null }} Piece */
/** The pieces of edit 1 as the app has them. @type {Piece[]} */
let pieces = [];
/** The clip bar the edit is on, when it's a clip open in the editor. @type {{ kind: string, id: number } | null} */
let onBar = null;
const edit = () => ({
  id: 1,
  title: "Best of",
  status: "waiting",
  file_path: null,
  revision: 1,
  pieces: pieces.length,
  length: pieces.reduce((sum, p) => sum + p.end - p.start, 0),
  vod_ids: [...new Set(pieces.map((p) => p.vod_id))].sort((a, b) => a - b),
  ranges: pieces.map(({ vod_id, start, end }) => ({ vod_id, start, end })),
  snippet_of: onBar,
});
const view = () => ({ edit: edit(), pieces: [...pieces] });
/** What the page has asked the app for of the edit: [what, its arguments]. @type {[string, any][]} */
const asked = [];
/** @type {Map<string, Set<(e: { payload: unknown }) => void>>} */
const listeners = new Map();
page.shell = {
  /** @param {string} name @param {any} args */
  async invoke(name, args) {
    if (name === "list_edits") return [edit()];
    if (["get_edit", "move_piece", "trim_piece"].includes(name)) {
      asked.push([name, args]);
      return view();
    }
    if (name === "get_timeline") return { layers: [], events: [], marks: { user: true, imported: true } };
    return name === "player_available" ? false : [];
  },
  /** @param {string} name @param {(e: { payload: unknown }) => void} handler */
  async listen(name, handler) {
    listeners.set(name, (listeners.get(name) ?? new Set()).add(handler));
    return () => listeners.get(name)?.delete(handler);
  },
};
/** The app says `name` of `payload`. @param {string} name @param {unknown} payload */
const tell = (name, payload) => listeners.get(name)?.forEach((handler) => handler({ payload }));
/** What the carry was given, each time one began. @type {any[]} */
const carried = [];
page.carried = carried;

const { effect_root } = await import(/** @type {string} */ ("svelte/internal/client"));
const { edits } = await import("./edits.svelte.ts");
const { default: EditView } = await import("./EditView.svelte");
const { default: Scrubber } = await import("./Scrubber.svelte");
edits.start();
await settle();

/** Ends what the spec shows, last first. @type {(() => void)[]} */
const ends = [];
afterEach(() => {
  while (ends.length) ends.pop()?.();
  asked.length = carried.length = 0;
});
/** `component` shown: what a spec reaches in it. @param {any} component @param {object} props */
function shown(component, props) {
  /** @type {any} */
  let part;
  ends.push(effect_root(() => void (part = component(null, props))));
  return part.look;
}
/** The view of edit 1, holding `held`, open with VODs `library` in the library. @param {Piece[]} held @param {number[]} library */
async function opened(held, library = [7]) {
  pieces = held;
  tell("edit", edit());
  edits.openEdit(1);
  const vods = new Map(library.map((id) => [id, { id, title: `VOD ${id}`, platform: "youtube", source_path: null }]));
  const look = shown(EditView, { vods, onopenvod() {} });
  await settle();
  asked.length = 0;
  return look;
}
/** A piece of ten seconds, `id`, from second `start` of VOD `vod_id`, in `group` if in one.
 *  @param {number} id @param {{ group?: number, vod_id?: number, start?: number }} [more] @returns {Piece} */
const ten = (id, { group, vod_id = 7, start = id } = {}) => ({
  id,
  vod_id,
  start,
  end: start + 10,
  group: group ? { id: group, title: "Landing" } : null,
});

/** Where the piece moved was asked to go: [its id, its place]. */
const moves = () => asked.filter(([name]) => name === "move_piece").map(([, { id, index }]) => [id, index]);
/** Piece 1, a group of 2, 3 and 4, then pieces 5 and 6; the group open. */
async function withGroupOpen() {
  const look = await opened([
    ten(1),
    ten(2, { group: 20 }),
    ten(3, { group: 20 }),
    ten(4, { group: 20 }),
    ten(5),
    ten(6),
  ]);
  look.onpiece.open(20);
  await settle();
  assert.deepEqual(
    look.lane().map((/** @type {{ id: number }} */ b) => b.id),
    [1, 2, 3, 4, 5, 6],
  );
  return look;
}

// Source: crates/core edits.rs `Db::move_piece` takes
// a place among the edit's own pieces and groups.
for (const [what, id, index, place] of /** @type {[string, number, number, number][]} */ ([
  // `index` is among the other bands, as Scrubber.svelte has it.
  ["one before it to between the two after it", 1, 4, 2],
  ["one before it to right after it", 1, 3, 1],
  ["the last to right after it", 6, 4, 2],
  ["the last to before it", 6, 1, 1],
  ["one before it to among its pieces", 1, 2, 1],
  ["the last to among its pieces", 6, 3, 1],
  ["the last to the start", 6, 0, 0],
]))
  test(`a piece dragged past an open group goes where it was let go: ${what}`, async () => {
    const look = await withGroupOpen();
    look.onpiece.move(id, index);
    await settle();
    assert.deepEqual(moves(), [[id, place]]);
  });

test("a piece of an open group moves among its pieces", async () => {
  const look = await withGroupOpen();
  look.onpiece.move(3, 3);
  await settle();
  assert.deepEqual(moves(), [[3, 2]]);
});

// Source: EditView.svelte `moveCurrent` ("a place
// earlier (-1) or later (1)").
test("the keys move the piece at the playhead one place, an open group being one", async () => {
  const look = await withGroupOpen();
  look.playhead(41);
  await settle();
  look.moveCurrent(-1);
  await settle();
  look.moveCurrent(1);
  await settle();
  assert.deepEqual(moves(), [
    [5, 1],
    [5, 3],
  ]);
});

// Source: ClipStrip.svelte, which carries such a clip so.
test("a piece whose VOD was removed is pulled off the timeline as a stretch of the edit", async () => {
  const look = await opened([ten(1), ten(2, { vod_id: 9, start: 0 })]);
  look.onpiece.carry(2, 50, 90, {});
  assert.deepEqual(
    carried.map((c) => c.items),
    [[{ kind: "span", clip: 1, from: 10, to: 20 }]],
  );
  look.onpiece.carry(1, 50, 90, {});
  assert.deepEqual([carried[1].vod.id, carried[1].start, carried[1].end], [7, 1, 11], "one in the library, as before");
});

// Source: EditView.svelte `onpiece.carry` ("Its VOD out of the library, it goes as a stretch of this edit"):
// of a clip open in the editor as of an edit.
test("a piece whose VOD was removed is pulled out of an open clip as a stretch of it", async () => {
  onBar = { kind: "vod", id: 7 };
  // A clip on a bar is no row of the list, and news of it is the editor's only once it's open.
  edits.list = [];
  try {
    const look = await opened([ten(1), ten(2, { vod_id: 9, start: 0 })]);
    tell("edit", edit());
    await settle();
    assert.deepEqual(edits.open?.snippet_of, onBar);
    look.onpiece.carry(2, 50, 90, {});
    assert.deepEqual(
      carried.map((c) => c.items),
      [[{ kind: "span", clip: 1, from: 10, to: 20 }]],
    );
  } finally {
    onBar = null;
  }
});

// Source: edits.svelte.ts `#readMoved`.
test("a piece kept from a VOD being removed is trimmed in the times it has from then on", async () => {
  const look = await opened([ten(1, { start: 100 }), ten(2, { start: 200 })]);
  pieces = [{ ...pieces[0], vod_id: 9, start: 0, end: 10 }, pieces[1]];
  tell("edit", edit());
  await settle();
  const ranges = look.lane().map((/** @type {{ range: object }} */ b) => b.range);
  assert.deepEqual(ranges, [
    { start: 0, end: 10, max: null },
    { start: 200, end: 210, max: null },
  ]);
  asked.length = 0;
  tell("edit", edit());
  await settle();
  assert.deepEqual(asked, [], "news of the edit as it's shown has nothing read");
});

// Source: Scrubber.svelte `onUp` ("By as much in its times as they are now").
test("an edge let go after its piece was kept from a VOD removed moves as far as it was dragged", () => {
  let range = { start: 100, end: 110, max: /** @type {number | null} */ (600) };
  /** @type {unknown[][]} */
  const resized = [];
  const onpiece = {
    /** @param {number} id @param {{ start: number, end: number }} to @param {string} side */
    resize: (id, to, side) => void resized.push([id, to.start, to.end, side]),
  };
  const look = shown(Scrubber, {
    get pieces() {
      return [{ id: 1, start: 0, end: 10, label: "", range }];
    },
    onpiece,
    duration: 10,
    time: 0,
    fps: 30,
    onseek() {},
    onpause() {},
  });
  /** An edge of the piece dragged by `by`, `then` before it's let go.
   *  @param {"start" | "end"} side @param {number} by @param {() => void} [then] */
  const dragged = (side, by, then = () => {}) => {
    const from = range;
    look.press({ kind: "resize", id: 1, side, x: 0, from, ...from, [side]: from[side] + by, moved: true });
    then();
    look.release();
    return resized.pop();
  };
  const kept = () => (range = { start: 0, end: 10, max: null });
  assert.deepEqual(dragged("end", -4), [1, 100, 106, "end"]);
  assert.deepEqual(dragged("end", -4, kept), [1, 0, 6, "end"]);
  range = { start: 100, end: 110, max: 600 };
  assert.deepEqual(dragged("start", 3, kept), [1, 3, 10, "start"]);
  range = { start: 100, end: 110, max: 600 };
  assert.deepEqual(dragged("start", -3, kept), [1, 0, 10, "start"], "no more of it was kept");
});
