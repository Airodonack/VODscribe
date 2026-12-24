// The transcript's header (TranscriptHead.svelte) and its Timeline panel
// (Timeline.svelte), rendered as text with the stores faked: when there's a
// Timeline button, and what its panel has.
// node --test apps/desktop/src/lib/TranscriptHead.test.mjs
import assert from "node:assert/strict";
import { register } from "node:module";
import { test } from "node:test";

// What the two import, faked: the panel always open, the user's own marks
// hidden, and `page.doc`'s marks open in the player.
const component = "export default function Part() {}";
const fakes = {
  "./api": `export const api = {};`,
  "./annotated": `export const castDetail = () => "", isVoice = () => false, speakerColor = () => null;`,
  "./castNames": `export const displayName = (m) => m.name;`,
  "./cuts.svelte": `
    export const cuts = {
      vodId: null,
      now: 0,
      get all() { return globalThis.open.marks; },
      isOf: (doc) => doc?.kind === globalThis.open.kind && doc.id === globalThis.open.id,
    };`,
  "./layers.svelte": `
    export const MAX_VISIBLE = 3;
    export const layers = {
      loaded: true, error: null, list: [], events: [], marks: { user: false, imported: true },
      forVod: () => [], shownFor: () => [], canShowMore: () => true,
    };`,
  "./platform": `export const formatSpan = () => "", chatMayCome = () => false;`,
  "./resting": `export const restOver = () => {};`,
  "./streamers.svelte": `export const showCard = () => {};`,
  "./CastDisc.svelte": component,
  "./Emote.svelte": component,
  "./Icon.svelte": component,
  "./Spinner.svelte": component,
  "./Popover.svelte": "export default function Popover(renderer, props) { props.children(renderer); }",
};
const hooks = `
import { readFile } from "node:fs/promises";
import { compile } from ${JSON.stringify(import.meta.resolve("svelte/compiler"))};
const fakes = ${JSON.stringify(fakes)};
const ours = (url) => /\\/(TranscriptHead|Timeline)\\.svelte$/.test(url ?? "");
export async function resolve(specifier, context, next) {
  if (ours(context.parentURL) && fakes[specifier])
    return { url: "data:text/javascript," + encodeURIComponent(fakes[specifier]), shortCircuit: true };
  if (ours(context.parentURL) && specifier.startsWith("./") && !/\\.[a-z]+$/.test(specifier))
    return next(specifier + ".ts", context);
  return next(specifier, context);
}
export async function load(url, context, next) {
  if (!ours(url)) return next(url, context);
  const { js } = compile(await readFile(new URL(url), "utf8"), { filename: url, generate: "server" });
  return { format: "module", source: js.code, shortCircuit: true };
}`;
register("data:text/javascript," + encodeURIComponent(hooks), import.meta.url);

const { render } = await import("svelte/server");
const { default: Head } = await import("./TranscriptHead.svelte");

const chapter = { id: 1, vod_id: 7, kind: "chapter", start: 0, text: "Hello", source: "user" };
const highlight = { ...chapter, id: 2, kind: "highlight" };
const file = { id: 7, platform: "local", chat: "none", status: "done", channel: null };
const stream = { ...file, platform: "twitch", chat: "done", channel: "ada" };

/**
 * The header of `vod` (null: an edit's, of `of`) with `marks` on its timeline, as text, and its buttons'.
 * @param {any} vod @param {any[]} marks @param {boolean} hasChat @param {any} [of] @param {any} [tabs]
 */
function head(vod, marks, hasChat, of = vod, tabs = null) {
  /** @type {any} */ (globalThis).open = { kind: vod ? "vod" : "edit", id: vod?.id ?? 3, marks };
  const props = { vod, timelineVod: of, hasChat, named: marks, tabs, lineCount: 0, chatCount: 0, chatProgress: null };
  const none = new Map();
  const { body } = render(/** @type {any} */ (Head), {
    props: { ...props, chatError: null, showChat: false, noChat: false, emotes: none, counts: none, eventCounts: none },
  });
  const plain = (/** @type {string} */ html) =>
    html
      .replace(/<[^>]*>/g, " ")
      .replace(/\s+/g, " ")
      .trim();
  return {
    html: body,
    text: plain(body),
    buttons: [...body.matchAll(/<button[^>]*>(.*?)<\/button>/gs)].map((b) => plain(b[1])),
  };
}

test("a file without chat has the Timeline button once it has marks, to show hidden ones again", () => {
  const { text, buttons } = head(file, [chapter, highlight], false);
  assert.deepEqual(buttons, ["Timeline", "Your marks 2", "Imported marks 0"]);
  assert.doesNotMatch(text, /chat/i, "its panel talks of chat, and there's none");
  assert.deepEqual(head(file, [], false).buttons, [], "a button with nothing in its panel");
});

test("with chat, the panel has the marks, the events and the layers", () => {
  const { text, buttons } = head(stream, [], true);
  assert.deepEqual(buttons.slice(0, 4), ["Chat", "Timeline", "Your marks 0", "Imported marks 0"]);
  assert.equal(buttons.at(-1), "Add a layer");
  assert.match(text, /Events and words to look for in chat/);
});

test("an edit's panel counts the edit's own marks, which are what it hides", () => {
  const { buttons } = head(null, [chapter, { ...highlight, source: "annotations" }], true, stream);
  assert.deepEqual(buttons.slice(1, 4), ["Timeline", "Your marks 1", "Imported marks 1"]);
});

test("the switch to the chapters and highlights, greyed, says whether there are none or they're hidden", () => {
  /** What the greyed segment says, with `marks` on the timeline and none shown. @param {any[]} marks */
  const greyed = (marks) => {
    const tabs = { open: "transcript", label: "Chapters", enabled: false, onopen() {} };
    const { html } = head(file, marks, false, file, tabs);
    return html.match(/<button[^>]*id="tab-annotations"[^>]*>/)?.[0].match(/title="([^"]*)"/)?.[1];
  };
  assert.equal(greyed([]), "No chapters or highlights here");
  assert.equal(greyed([chapter]), "Its chapters and highlights are hidden: show them from Timeline");
});
