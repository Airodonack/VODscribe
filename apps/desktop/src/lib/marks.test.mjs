// What the transcript view marks in a chat (marks.svelte.ts), an edit's of
// several VODs here: whose emotes each message is shown with. Through the
// page's own api.ts, compiled as the app's build does, with the app faked
// behind Tauri's invoke.
// node --test apps/desktop/src/lib/marks.test.mjs
// Sources: marks.svelte.ts's and api.ts's doc comments; CHANGELOG.md 0.2.1 ("Chat can show 7TV, BetterTTV and
// FrankerFaceZ emotes for Kick and Twitch VODs …: the channel's own and the global ones").
import assert from "node:assert/strict";
import { register } from "node:module";
import { test } from "node:test";
// @ts-expect-error what compiled modules run on, which has no types: the marks run effects, made in a root of their own.
import { effect_root } from "svelte/internal/client";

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
  return next(specifier, context);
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
globalThis.fake = {
  /** @param {string} cmd @param {any} args */
  invoke(cmd, args) {
    if (cmd === "get_settings") return { emote_providers: [{ id: "7tv", on: true }] };
    if (cmd === "chat_word_emotes") return WORDS[args.vodId];
    if (cmd === "chat_emotes") return [];
    return {};
  },
};

const { Marks } = await import("./marks.svelte.ts");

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
