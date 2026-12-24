// What the open edit's view reads again at news of the edit (its "edit"
// event, sent at each change to it, a mark's too): Transcript.svelte and
// EditView.svelte as they are but for their markup, there being no page to
// draw it on here, with the real stores and api.ts, and the shell faked.
// node --test apps/desktop/src/lib/markNews.test.mjs
import assert from "node:assert/strict";
import { register } from "node:module";
import { afterEach, test } from "node:test";

// Each component's own script, and what a spec looks at in it (`look`).
const looks = {
  "/Transcript.svelte": `{
    read: () => read, lines: () => lines.map((l) => l.text), chat: () => showChat,
    messages: () => rows.map((row) => windows.get(row.key)?.messages.length), more: () => expand(rows[0]) };
    root = { closest: () => null, clientWidth: 600, getClientRects: () => [{}] };`,
  // With the frame its player goes in.
  "/EditView.svelte": `{};
    host = {};`,
};
const component = "export default function Part() {}";
const fakes = {
  "@tauri-apps/api/core": `export const invoke = (...a) => globalThis.shell.invoke(...a);
    export const convertFileSrc = (path) => path, isTauri = () => true;`,
  "./editPlayer": `export class EditPlayer {
      plan = async (id) => globalThis.shell.invoke("player_plan", { id });
      time = () => 0;
      playing = () => false;
      moveTo() {}
      destroy() {}
    }`,
  "@tauri-apps/api/event": `export const listen = (...a) => globalThis.shell.listen(...a);`,
};
const hooks = `
import { existsSync } from "node:fs";
import { stripTypeScriptTypes } from "node:module";
import { readFile } from "node:fs/promises";
import { compile, compileModule } from ${JSON.stringify(import.meta.resolve("svelte/compiler"))};
const fakes = ${JSON.stringify(fakes)}, looks = ${JSON.stringify(looks)}, component = ${JSON.stringify(component)};
const looked = (url) => Object.keys(looks).find((name) => url.endsWith(name));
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
    const look = looked(url);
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
page.ResizeObserver = class {
  observe() {}
  disconnect() {}
};

/** Edit 1 as the app has it, its pieces all of VOD 7, whose chat is a message a second. */
const app = {
  revision: 1,
  title: "Best of",
  pieces: [
    { id: 11, vod_id: 7, start: 0, end: 60 },
    { id: 12, vod_id: 7, start: 100, end: 130 },
  ],
};
const length = () => app.pieces.reduce((sum, p) => sum + p.end - p.start, 0);
const edit = () => ({
  id: 1,
  title: app.title,
  status: "none",
  revision: app.revision,
  pieces: app.pieces.length,
  length: length(),
  vod_ids: [7],
  ranges: [],
  snippet_of: null,
});
/** A change to the edit: its news, and what the command (or a read) answers. @param {Partial<typeof app>} change */
const changed = (change) => {
  Object.assign(app, change);
  app.revision++;
  tell("edit", edit());
  return { edit: edit(), pieces: app.pieces };
};
/** @type {Record<string, (args: any) => unknown>} */
const commands = {
  list_edits: () => [edit()],
  get_edit: () => ({ edit: edit(), pieces: [...app.pieces] }),
  edit_lines: () => app.pieces.map((p, i) => ({ start: i * 60, end: i * 60 + 5, text: `from ${p.start}` })),
  edit_chat_overview: ({ bins }) => ({ count: length(), histogram: Array(bins).fill(1), events: [] }),
  edit_chat_windows: ({ ranges, cap }) =>
    ranges.map((/** @type {[number, number]} */ [from]) => ({
      messages: Array.from({ length: Math.min(cap, 60) }, (_, id) => ({ id, time: from, author: "ana", text: "hi" })),
      total: 60,
    })),
  player_available: () => true,
  get_timeline: () => ({ layers: [], events: [], marks: { user: true, imported: true } }),
  trim_piece: ({ id, start, end }) =>
    changed({ pieces: app.pieces.map((p) => (p.id === id ? { ...p, start, end } : p)) }),
  add_range_to_edit: ({ vodId, start, end }) =>
    changed({ pieces: [...app.pieces, { id: 13, vod_id: vodId, start, end }] }),
  remove_piece: ({ id }) => changed({ pieces: app.pieces.filter((p) => p.id !== id) }),
  rename_edit: ({ title }) => changed({ title }),
};
/** What the page has asked the app for, of what the edit plays and its chat. @type {string[]} */
const asked = [];
/** @type {Map<string, Set<(e: { payload: unknown }) => void>>} */
const listeners = new Map();
page.shell = {
  /** @param {string} name @param {unknown} args */
  async invoke(name, args) {
    if (/^(edit_(lines|captions|chat_.*)|player_plan)$/.test(name)) asked.push(name);
    return commands[name]?.(args) ?? [];
  },
  /** @param {string} name @param {(e: { payload: unknown }) => void} handler */
  async listen(name, handler) {
    listeners.set(name, (listeners.get(name) ?? new Set()).add(handler));
    return () => listeners.get(name)?.delete(handler);
  },
};
/** The app says `name` of `payload`. @param {string} name @param {unknown} payload */
const tell = (name, payload) => listeners.get(name)?.forEach((handler) => handler({ payload }));

const { effect_root } = await import(/** @type {string} */ ("svelte/internal/client"));
const { edits } = await import("./edits.svelte.ts");
const { default: Transcript } = await import("./Transcript.svelte");
const { default: EditView } = await import("./EditView.svelte");
edits.start();
await settle();

/** The component shown, ended after the spec. @type {() => void} */
let end = () => {};
afterEach(() => end());
const { title, pieces } = app;
/** The edit opened as it was at first, shown by `component`: what's looked at in it, once all it asks for has come.
 *  @param {any} component @param {object} props */
async function open(component, props) {
  changed({ title, pieces });
  edits.openEdit(1);
  asked.length = 0;
  /** @type {any} */
  let shown;
  end = effect_root(() => void (shown = component(null, props)));
  await settle();
  return shown.look;
}
/** Its transcript, its chat beside it, the first row's opened. */
async function transcript() {
  const look = await open(Transcript, { edit: 1, vods: new Map([[7, { id: 7 }]]), onplay() {} });
  look.more();
  await settle();
  return look;
}
/** The transcript's lines, whether its chat shows, and whether its first row, the one opened, has all of its on
 *  the page. @param {any} look */
const seen = (look) => ({
  lines: look.lines(),
  chat: look.chat(),
  opened: look.messages()[0] > 8,
});
const AS_IT_WAS = { lines: ["from 0", "from 100"], chat: true, opened: true };

// Source: Transcript.svelte `placed` ("Its lines are asked for again with them …; not at its own news, which a
// chapter or a highlight put in it brings too").
test("a mark put in the open edit leaves its transcript and chat as they are", async () => {
  const look = await transcript();
  assert.deepEqual(seen(look), AS_IT_WAS);
  asked.length = 0;
  changed({});
  await settle();
  assert.deepEqual(asked, [], "read again");
  assert.deepEqual(seen(look), AS_IT_WAS);
});

// Source: Transcript.svelte `placed`, and its chat ("What's shown stays until that's in and takes its place"; "A
// row opened stays so while it plays what it did, not another moment come to its time").
for (const [what, change, lines, opened] of /** @type {[string, () => Promise<unknown>, string[], boolean][]} */ ([
  ["a piece trimmed", () => edits.trim(12, 110, 130), ["from 0", "from 110"], true],
  [
    "a piece put in",
    () => edits.addRange(1, { vodId: 7, start: 200, end: 230 }),
    ["from 0", "from 100", "from 200"],
    true,
  ],
  ["a piece taken out", () => edits.removePiece(11), ["from 100"], false],
  ["the first piece moved on in its VOD", () => edits.trim(11, 40, 100), ["from 40", "from 100"], false],
]))
  test(`${what} has the open edit's transcript and chat read again, and its undo too`, async (t) => {
    const look = await transcript();
    /** Whether its chat showed each time it was asked for again. @type {boolean[]} */
    const shown = [];
    const answer = commands.edit_chat_overview;
    t.mock.method(commands, "edit_chat_overview", (/** @type {any} */ args) => (shown.push(look.chat()), answer(args)));
    asked.length = 0;
    await change();
    await settle();
    assert.deepEqual(seen(look), { lines, chat: true, opened });
    assert.ok(!shown.includes(false), "its chat gone for a moment");
    assert.deepEqual(new Set(asked), new Set(["edit_lines", "edit_chat_overview", "edit_chat_windows"]));
    asked.length = 0;
    // Undone: the app puts its pieces back and says so, and the page loads it (App.svelte).
    changed({ pieces });
    edits.reload(1);
    await settle();
    assert.deepEqual(look.lines(), AS_IT_WAS.lines);
    assert.deepEqual(new Set(asked), new Set(["edit_lines", "edit_chat_overview", "edit_chat_windows"]));
  });

// Source: the same, its rows by the minute.
test("in an edit where nothing is said, a row opened isn't open for another moment", async (t) => {
  t.mock.method(commands, "edit_lines", () => []);
  const look = await transcript();
  assert.deepEqual(seen(look), { lines: [], chat: true, opened: true });
  await edits.trim(12, 110, 130);
  await settle();
  assert.deepEqual(seen(look), { lines: [], chat: true, opened: true }, "the second piece trimmed");
  await edits.trim(11, 40, 100);
  await settle();
  assert.deepEqual(seen(look), { lines: [], chat: true, opened: false }, "the first moved on in its VOD");
});

// Source: the same, with an edit that plays what it did.
for (const [what, change] of /** @type {[string, () => unknown][]} */ ([
  ["a mark in it undone", () => (changed({}), edits.reload(1))],
  ["its name changed", () => edits.rename(1, "The landing")],
  ["it opened again", () => edits.openEdit(1)],
]))
  test(`the open edit's chat stays, its rows opened, with ${what}`, async () => {
    const look = await transcript();
    /** Whether its chat showed at each moment till all was read again. @type {boolean[]} */
    const shown = [];
    const looking = setInterval(() => shown.push(look.chat()), 0);
    change();
    shown.push(look.chat());
    await settle();
    clearInterval(looking);
    assert.ok(!shown.includes(false), "gone for a moment");
    assert.deepEqual(seen(look), AS_IT_WAS);
  });

// Source: Transcript.svelte `placed` ("null until they're read").
test("an edit opened has its transcript read once, when its pieces are in", async () => {
  const look = await open(Transcript, { edit: 1, onplay() {} });
  assert.deepEqual(
    asked.filter((name) => name === "edit_lines"),
    ["edit_lines"],
  );
  assert.deepEqual(look.lines(), AS_IT_WAS.lines);
});

// Source: Transcript.svelte's page ("Nothing is said in this edit.", once `read`).
test("an edit with no pieces is read as having nothing said", async () => {
  const look = await transcript();
  await edits.removePiece(11);
  await edits.removePiece(12);
  await settle();
  assert.deepEqual([look.read(), look.lines()], [true, []]);
  edits.openEdit(1);
  await settle();
  assert.deepEqual([look.read(), look.lines()], [true, []]);
});

// Source: EditView.svelte's plan ("asked for again whenever the pieces change, footage of their VODs comes in, or
// what's downloading reaches more of them") and editCaptions.svelte.ts ("asked for again at each change to its
// pieces, and to a VOD it uses").
test("the open edit's player plans it, and its captions are read, at its pieces' changes and not a mark's", async () => {
  await open(EditView, { vods: new Map(), onopenvod() {} });
  assert.ok(asked.includes("player_plan"), "never planned");
  asked.length = 0;
  changed({});
  await settle();
  assert.deepEqual(asked, [], "a mark put in it");
  await edits.trim(12, 110, 130);
  await settle();
  assert.deepEqual(asked.sort(), ["edit_captions", "player_plan"], "a piece trimmed");
  asked.length = 0;
  tell("footage", { vod_id: 7, error: null });
  await settle();
  assert.deepEqual(asked, ["player_plan"], "footage come in");
});
