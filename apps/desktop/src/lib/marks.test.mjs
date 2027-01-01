// What the transcript view marks in a chat (marks.svelte.ts), an edit's of
// several VODs here: whose emotes each message is shown with, and when the
// app is asked to read the chats for it. Through the
// page's own api.ts, compiled as the app's build does, with the app faked
// behind Tauri's invoke.
// node --test apps/desktop/src/lib/marks.test.mjs
// Sources: marks.svelte.ts's and api.ts's doc comments; CHANGELOG.md 0.2.1 ("Chat can show 7TV, BetterTTV and
// FrankerFaceZ emotes for Kick and Twitch VODs …: the channel's own and the global ones").
import assert from "node:assert/strict";
import { register } from "node:module";
import { test } from "node:test";
// @ts-expect-error what compiled modules run on, which has no types: the marks run effects, made in a root of their own.
import { effect_root, get, set, state } from "svelte/internal/client";

const fakes = {
  "@tauri-apps/api/core": `export const invoke = async (cmd, args) => globalThis.fake.invoke(cmd, args);`,
  "@tauri-apps/api/event": `export const listen = async () => () => {};`,
};
const hooks = `
import { stripTypeScriptTypes } from "node:module";
import { readFile } from "node:fs/promises";
import { existsSync } from "node:fs";
import { compileModule } from ${JSON.stringify(import.meta.resolve("svelte/compiler"))};
const fakes = ${JSON.stringify(fakes)};
export async function resolve(specifier, context, next) {
  if (fakes[specifier]) return { url: "data:text/javascript," + encodeURIComponent(fakes[specifier]), shortCircuit: true };
  if (specifier.startsWith("./") && !/\\.(ts|js|mjs|json)$/.test(specifier) && context.parentURL?.startsWith("file:"))
    return next(specifier + ".ts", context);
  // Svelte's own as in a window: the one for a server untracks nothing.
  return next(specifier, { ...context, conditions: ["browser", ...context.conditions] });
}
export async function load(url, context, next) {
  if (!url.endsWith(".svelte.ts")) return next(url, context);
  const source = stripTypeScriptTypes(await readFile(new URL(url), "utf8"), { mode: "transform" });
  const { js } = compileModule(source, { filename: url, generate: "client" });
  return { format: "module", source: js.code, shortCircuit: true };
}`;
register("data:text/javascript," + encodeURIComponent(hooks), import.meta.url);

/** The words 7TV shows as emotes in each VOD's chat, by VOD. @type {Record<number, { name: string, url: string, overlay: boolean }[]>} */
const WORDS = {
  1: [{ name: "Wave", url: "https://emotes.example/one/wave", overlay: false }],
  2: [
    { name: "Wave", url: "https://emotes.example/two/wave", overlay: false },
    { name: "Lamp", url: "https://emotes.example/two/lamp", overlay: false },
  ],
};
/** What the app was asked, as "command VOD". @type {string[]} */
const asked = [];
/** The saved layers. @type {object[]} */
let saved = [];
globalThis.fake = {
  /** @param {string} cmd @param {any} args */
  invoke(cmd, args) {
    if (args?.vodId !== undefined) asked.push(`${cmd} ${args.vodId}`);
    if (cmd === "get_timeline") return { layers: saved, events: ["sub"], marks: {} };
    if (cmd === "chat_matches") return matches(args.vodId, args.terms);
    if (cmd === "get_settings") return { emote_providers: [{ id: "7tv", on: true }] };
    if (cmd === "chat_word_emotes") return WORDS[args.vodId] ?? [];
    if (cmd === "chat_emotes") return [];
    return {};
  },
};

/** What each layer's words match in a VOD's chat, once searched. @type {(vod: number, layers: string[][]) => any} */
let matches = () => [];

const { Marks } = await import("./marks.svelte.ts");
const { layers } = await import("./layers.svelte.ts");

const settle = () => new Promise((resolve) => setTimeout(resolve, 5));
/** The marks of a chat whose VODs, count and events change as the library's do: `put` changes them.
 *  @param {any} first */
async function changing(first) {
  // Each on its own, as the view has them: what reads one isn't told of another.
  const now = Object.entries({ canHaveChat: true, chatCount: 10, overview: null, ...first }).map(
    ([k, v]) => /** @type {const} */ ([k, state(v)]),
  );
  const of = { toTimeline: (/** @type {number} */ _, /** @type {number} */ time) => time };
  for (const [k, v] of now) Object.defineProperty(of, k, { get: () => get(v) });
  /** @type {any} */
  let marks;
  const end = effect_root(() => {
    marks = new Marks(/** @type {any} */ (of));
  });
  await settle();
  return {
    marks,
    end,
    put: async (/** @type {any} */ more) => {
      for (const [k, v] of now) if (k in more) set(v, more[k]);
      await settle();
    },
  };
}
/** A new object of VOD `id`, as its news makes. @param {number} id @param {object} [more] */
const vodOf = (id, more) => ({ id, platform: "twitch", chat: "done", channel: "a", ...more });
/** Layer `id`, for `word`. @param {string} id @param {string} word */
const layer = (id, word, visible = true) => ({
  id,
  name: id,
  color: "#123456",
  terms: [{ text: word, emote: null }],
  visible,
  channel: null,
});

/** The marks of a chat of `vods`, with their emotes in. @param {number[]} vods */
async function marksOf(vods) {
  /** @type {any} */
  let marks;
  const of = {
    vods: vods.map((id) => ({ id, platform: "twitch", chat: "done" })),
    canHaveChat: true,
    chatCount: 0,
    overview: null,
    toTimeline: () => null,
  };
  effect_root(() => {
    marks = new Marks(/** @type {any} */ (of));
  });
  for (let i = 0; i < 100 && !marks.emotes.has("wave"); i++) await new Promise((r) => setTimeout(r, 5));
  return marks;
}

/** marks.svelte.ts `wordsIn` ("its own channel's, in an edit of several"). */
test("in an edit of two channels, each one's chat is shown with its own emotes", async () => {
  const marks = await marksOf([1, 2]);
  /** @param {number} vod_id @param {string} word */
  const shown = (vod_id, word) => marks.wordsIn({ vod_id })?.get(word)?.url;
  assert.equal(shown(1, "Wave"), "https://emotes.example/one/wave");
  assert.equal(shown(2, "Wave"), "https://emotes.example/two/wave");
  assert.equal(shown(1, "Lamp"), undefined);
  assert.equal(shown(2, "Lamp"), "https://emotes.example/two/lamp");
  // The Timeline panel's pills have them all.
  assert.deepEqual([...marks.emotes.keys()].sort(), ["lamp", "wave"]);
});

/** marks.svelte.ts `wordsIn` ("every channel's, for a VOD that isn't listed"): an edit still has the chat of a VOD
 *  removed from the library, and of a kept stretch. CHANGELOG.md 0.2.1, as above. */
test("an edit's chat of a VOD the library no longer lists still has its emotes", async () => {
  const marks = await marksOf([2]);
  assert.equal(marks.wordsIn({ vod_id: 9 })?.get("Lamp")?.url, "https://emotes.example/two/lamp");
  const both = await marksOf([1, 2]);
  assert.equal(both.wordsIn({ vod_id: 9 })?.get("Lamp")?.url, "https://emotes.example/two/lamp");
  // A listed one still has its own alone.
  assert.equal(both.wordsIn({ vod_id: 1 })?.get("Lamp"), undefined);
});

/** marks.svelte.ts `wordsIn`; api.ts `ChatLine.vod_id` ("Its VOD, in such a list": a VOD's own chat doesn't say). */
test("a VOD's own chat is shown with its channel's emotes", async () => {
  const marks = await marksOf([2]);
  assert.equal(marks.wordsIn({})?.get("Lamp")?.url, "https://emotes.example/two/lamp");
});

/** marks.svelte.ts: "news of any VOD makes new objects of them, and asking again for each searched their whole chats". */
test("news of a VOD that leaves its chat as it was asks nothing of the chats again", async () => {
  saved = [layer("a", "gg")];
  layers.list = /** @type {any} */ (saved);
  matches = () => [[[1, 2]]];
  const { marks, put, end } = await changing({ vods: [vodOf(1), vodOf(2)] });
  assert.deepEqual(marks.layerMatches[0].times, [2, 2]);
  asked.length = 0;
  await put({ vods: [vodOf(1, { status: "transcribing" }), vodOf(2)] });
  await put({ vods: [vodOf(1, { status: "done" }), vodOf(2)] });
  assert.equal(asked.join(), "");
  // Its chat come to something else is read again.
  await put({ vods: [vodOf(1, { chat: "failed" }), vodOf(2)] });
  assert.ok(asked.includes("chat_emotes 1") && asked.includes("chat_matches 1"), asked.join());
  end();
});

/** marks.svelte.ts: "the same VODs' stay until the new list is in, rather than flickering to words". */
test("a VOD's own emotes stay while its chat comes in, and another's go at once", async () => {
  const emotes = /** @type {any} */ (globalThis.fake).invoke;
  globalThis.fake.invoke = (/** @type {string} */ cmd, /** @type {any} */ args) =>
    cmd === "chat_emotes" ? [["Hey", "https://emotes.example/hey"]] : emotes(cmd, args);
  const { marks, put, end } = await changing({ vods: [vodOf(3, { chat: "pending", platform: "youtube" })] });
  assert.ok(marks.emotes.has("hey"));
  /** Whether the emote is there as soon as the change is, before the app has answered. */
  const atOnce = async (/** @type {any} */ vods) => {
    const answer = globalThis.fake.invoke;
    globalThis.fake.invoke = () => new Promise(() => {});
    await put({ vods });
    globalThis.fake.invoke = answer;
    return marks.emotes.has("hey");
  };
  assert.ok(await atOnce([vodOf(3, { chat: "pending", platform: "youtube", status: "transcribing" })]), "its news");
  assert.ok(await atOnce([vodOf(3, { platform: "youtube" })]), "its chat all in");
  assert.ok(!(await atOnce([vodOf(4, { platform: "youtube" })])), "another VOD's");
  globalThis.fake.invoke = emotes;
  end();
});

/** marks.svelte.ts `MATCH_EVERY` ("While chat arrives, the same layers' searches run at most this often"). */
test("while chat comes in, a layer hidden or shown is so at once, and more chat waits its turn", async () => {
  const [a, b] = [layer("a", "gg"), layer("b", "lol")];
  layers.list = /** @type {any} */ ([a, b]);
  matches = (_, asked) => asked.map((/** @type {string[]} */ _, /** @type {number} */ i) => [[i, i]]);
  const { marks, put, end } = await changing({ vods: [vodOf(5, { chat: "pending" })] });
  const shown = () => marks.layerMatches.map((/** @type {any} */ m) => m.id);
  assert.deepEqual(shown(), ["a", "b"]);
  asked.length = 0;
  await put({ chatCount: 20 });
  assert.equal(asked.join(), "", "a batch more");
  layers.list = /** @type {any} */ ([a, { ...b, visible: false }]);
  await settle();
  assert.deepEqual(shown(), ["a"]);
  layers.list = /** @type {any} */ ([a, b]);
  await settle();
  assert.deepEqual(shown(), ["a", "b"]);
  // Gone before the chat is searched again, too.
  matches = () => new Promise(() => {});
  layers.list = /** @type {any} */ ([{ ...a, visible: false }, b]);
  await settle();
  assert.deepEqual(shown(), ["b"]);
  end();
});

/** marks.svelte.ts: "What was found of this VOD stays, and the others' are shown". */
test("a chat that can't be searched keeps what was found in it, and the other VODs' show", async (t) => {
  const warned = t.mock.method(console, "warn", () => {});
  layers.list = /** @type {any} */ ([layer("a", "gg")]);
  matches = (vod) => [[[vod, vod * 10]]];
  const { marks, put, end } = await changing({ vods: [vodOf(6), vodOf(7)] });
  assert.deepEqual(marks.layerMatches[0].times, [60, 70]);
  matches = (vod) => (vod === 6 ? Promise.reject("database is locked") : [[[vod, 71]]]);
  await put({ chatCount: 20 });
  assert.deepEqual(marks.layerMatches[0]?.times, [60, 71]);
  assert.match(String(warned.mock.calls[0]?.arguments), /database is locked/);
  end();
});

/** marks.svelte.ts `eventMarksColor`; events.ts `eventColor` ("The events' color on `platform`'s VODs"). */
test("an edit's subs are in their site's colour on the minimap, and gray only if they're of several", async () => {
  /** @param {string | undefined} platform */
  const sub = (platform) => ({ id: 1, time: 1, kind: "sub", amount: null, parts: [], platform });
  layers.list = [];
  layers.events = ["sub"];
  const overview = { count: 1, histogram: [], events: [sub("twitch"), sub("twitch")] };
  const { marks, put, end } = await changing({ vods: [vodOf(1), vodOf(2, { platform: "kick" })], overview });
  assert.equal(marks.eventMarksColor, "#9146ff");
  await put({ overview: { ...overview, events: [sub("twitch"), sub("kick")] } });
  assert.equal(marks.eventMarksColor, "#888888");
  // A VOD's own don't say their site.
  await put({ vods: [vodOf(2, { platform: "kick" })], overview: { ...overview, events: [sub(undefined)] } });
  assert.equal(marks.eventMarksColor, "#53fc18");
  end();
});
