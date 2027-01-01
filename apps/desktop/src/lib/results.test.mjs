// The search results' rows (results.ts), over what the site's demo search
// finds, a port of the app's, and the page they're on (Results.svelte),
// rendered as text with the app faked:
// node --test apps/desktop/src/lib/results.test.mjs
import assert from "node:assert/strict";
import { register } from "node:module";
import { test } from "node:test";
import { searchLibrary, terms } from "../../../site/src/lib/tauri/search.ts";
import { byFit, hitKey, inTwo } from "./results.ts";

// The page's imports, faked but for results.ts.
const fakes = {
  "./api": `export const api = {};`,
  "./demo": `export const demoNames = () => undefined;`,
  "./platform": `export const formatTime = String;`,
  "./stretches": `export const transcribeRest = async () => {};`,
  "./Icon.svelte": `export default function Icon() {}`,
};
const hooks = `
import { readFile } from "node:fs/promises";
import { compile } from ${JSON.stringify(import.meta.resolve("svelte/compiler"))};
const fakes = ${JSON.stringify(fakes)};
const page = (url) => url?.endsWith("/Results.svelte");
export async function resolve(specifier, context, next) {
  if (!page(context.parentURL)) return next(specifier, context);
  if (fakes[specifier]) return { url: "data:text/javascript," + encodeURIComponent(fakes[specifier]), shortCircuit: true };
  return next(specifier === "./results" ? "./results.ts" : specifier, context);
}
export async function load(url, context, next) {
  if (!page(url)) return next(url, context);
  const { js } = compile(await readFile(new URL(url), "utf8"), { filename: url, generate: "server" });
  return { format: "module", source: js.code, shortCircuit: true };
}`;
register("data:text/javascript," + encodeURIComponent(hooks), import.meta.url);
const { render } = await import("svelte/server");
const { default: Results } = await import("./Results.svelte");

/** A line said from `start`, a word every 0.3 s. @param {number} id @param {number} start @param {string} text */
const line = (id, start, text) => {
  const words = text.split(" ").map((t, i) => ({
    text: t,
    start: start + i * 0.3,
    end: start + i * 0.3 + 0.25,
    terms: terms(t),
  }));
  return { id, start, end: words[words.length - 1].end, words };
};

/** What a VOD of `lines` has for `query`. @param {ReturnType<typeof line>[]} lines @param {string} query */
const find = (lines, query) => searchLibrary([{ id: 1, channel: "s", lines, chat: [] }], query, {}, 500).hits;

/** @param {ReturnType<typeof find>} hits */
const keysDiffer = (hits) => {
  const keys = hits.map(hitKey);
  assert.equal(new Set(keys).size, keys.length, keys.join(" "));
};

// Source: Results.svelte's lists, each row keyed by its match.
test("two matches beginning in one line have rows of their own", () => {
  const hits = find([line(1, 0, "nice clutch and then and then nice"), line(2, 3, "clutch")], '"nice" "clutch"');
  assert.deepEqual(
    hits.map((h) => [h.id, h.lines]),
    [
      [1, 1],
      [1, 2],
    ],
    "one in the line, one on into the next",
  );
  keysDiffer(hits);
});

test("on lines of common words every match has a row of its own", () => {
  const WORDS = ["chat", "game", "the", "a", "and", "you", "know", "what"];
  let seed = 7;
  /** The same numbers on every run. @param {number} n */
  const next = (n) => {
    seed = (Math.imul(seed, 1103515245) + 12345) >>> 0;
    return (seed >>> 8) % n;
  };
  const lines = Array.from({ length: 400 }, (_, i) =>
    line(i + 1, i * 3, Array.from({ length: 1 + next(8) }, () => WORDS[next(WORDS.length)]).join(" ")),
  );
  let shared = 0;
  for (const query of [
    '"chat" "game"',
    '"chat" "game" "you"',
    '"chat" "game" -what within:4',
    "(the game) OR (game a)",
  ]) {
    const hits = find(lines, query);
    assert.ok(hits.length > 10, `${query}: ${hits.length}`);
    keysDiffer(hits);
    shared += hits.length - new Set(hits.map((h) => h.id)).size;
  }
  assert.ok(shared > 0, "some begin in the same line");
});

/** What the page says of the matches for `query` in `vods`, each said in and
 *  transcribed as given, looked for in `scope` or them all, as text, its spaces made single.
 *  @param {string} query @param {{ said: string, transcribed: "all" | "some" | "none" }[]} vods
 *  @param {{ audio?: boolean, chat?: boolean, scope?: number, truncated?: boolean }} [o] */
function said(query, vods, { audio = true, chat = true, scope, truncated = false } = {}) {
  const library = vods.map(({ said }, i) => ({ id: i + 1, channel: "s", chat: [], lines: [line(i + 1, 0, said)] }));
  const listed = vods.map(({ transcribed }, i) => ({ id: i + 1, title: `VOD ${i + 1}`, transcribed, status: "done" }));
  const { hits } = searchLibrary(library, query, {}, 500);
  const props = {
    hits: truncated ? hits.slice(0, 1) : hits,
    truncated,
    more: false,
    stopped: false,
    waiting: false,
    vods: new Map(listed.map((v) => [v.id, v])),
    query,
    scope: scope && listed[scope - 1],
    sources: { audio, chat },
    onplay() {},
    onreveal() {},
    onclearscope() {},
  };
  return text(props);
}

/** The results as the page shows them, as text, its spaces made single. @param {object} props */
function text(props) {
  return render(/** @type {any} */ (Results), { props })
    .body.replace(/<!--.*?-->/gs, "")
    .replace(/<[^>]*>/g, "")
    .replace(/\s+/g, " ")
    .trim();
}
const PARTLY = [
  { said: "good game", transcribed: /** @type {const} */ ("some") },
  { said: "good game", transcribed: /** @type {const} */ ("none") },
  { said: "good game", transcribed: /** @type {const} */ ("all") },
];

// Source: Results.svelte: "Search covers what's transcribed: where that isn't all, an empty search of the audio says so."
test("a search that finds nothing says what it couldn't look through, of what it was to", () => {
  const all = (/** @type {object} */ o) => said("nothing", PARTLY, o);
  assert.match(all({}), /2 VODs aren't fully transcribed: only their chat and the transcribed parts are searched\./);
  assert.match(all({ chat: false }), /2 VODs aren't fully transcribed: only the transcribed parts are searched\./);
  assert.doesNotMatch(all({ audio: false }), /transcribed/, "chat alone is all there");
  assert.match(all({ scope: 1 }), /Only chat and the transcribed parts are searched\./);
  assert.match(all({ scope: 1, chat: false }), /Only the transcribed parts are searched\./);
  assert.doesNotMatch(all({ scope: 1, audio: false }), /transcribed/);
  assert.doesNotMatch(all({ scope: 3 }), /transcribed/, "all of it is");
});

// Source: Results.svelte: "Cut short, the matches are only the first found: other VODs may have some too."
test("matches cut short may be in more VODs than those shown", () => {
  assert.match(said("game", PARTLY), /^3 matches for “game” in 3 VODs/);
  assert.match(said("game", PARTLY, { truncated: true }), / in 1\+ VODs Audio/);
  assert.match(said("game", PARTLY, { truncated: true, scope: 1 }), / in 1 VOD Audio/);
});

// Source: results.ts `byFit`: "by how they fit, the best first, and in each fit
// by VOD ... A VOD is in each fit it has matches of".
test("matches are listed by how they fit, and in each fit by VOD", () => {
  /** @param {number} id @param {string[]} said */
  const vod = (id, ...said) => ({
    id,
    channel: "s",
    chat: [],
    lines: said.map((text, i) => line(id * 10 + i, i * 100, text)),
  });
  const vods = [
    vod(2, "the eagle has landed", "eagle landed", "landed eagle"),
    vod(1, "eagle landed", "the eagle has landed", "eagle just landed"),
  ];
  const listed = byFit(searchLibrary(vods, "eagle landed", {}, 500).hits);
  assert.deepEqual(
    listed.map(({ fit, vods }) => [fit, vods.map((v) => [v.vodId, v.hits.map((h) => h.id)])]),
    [
      [
        "exact",
        [
          [2, [21]],
          [1, [10]],
        ],
      ],
      [
        "in_order",
        [
          [2, [20]],
          [1, [11, 12]],
        ],
      ],
      ["any_order", [[2, [22]]]],
    ],
  );
  assert.deepEqual(byFit([]), []);
});

const SAID = ["the eagle has landed", "eagle landed", "one small step"];

/** Searches of what's `SAID`, run one after the other in two parts (`inTwo`): what's asked, shown
 *  (each hit's fit, and "more" while the rest is looked for) and thrown, in order. A query of
 *  null: the box emptied. `typed`: when a letter is typed.
 *  @param {(string | null)[]} queries @param {{ typed?: "before" | "between", fails?: boolean }} o */
async function asked(queries, { typed, fails } = {}) {
  const vods = [{ id: 1, channel: "s", chat: [], lines: SAID.map((text, i) => line(i + 1, i * 100, text)) }];
  /** @type {string[]} */
  const log = [];
  let wanted = true;
  const searches = inTwo((r) =>
    log.push(`shows ${r.hits.map((h) => h.fit).join(" ") || "none"}${r.more ? " more" : ""}`),
  );
  for (const query of queries) {
    if (query === null) {
      searches.cleared();
      continue;
    }
    try {
      await searches.run(
        query,
        async (exact) => {
          log.push(exact ? "asks as typed" : "asks for all");
          if (typed === (exact ? "before" : "between")) wanted = false;
          if (fails && !exact) throw new Error("overtaken");
          return searchLibrary(vods, query, {}, 500, exact);
        },
        () => wanted,
      );
    } catch (e) {
      log.push(/** @type {Error} */ (e).message);
    }
  }
  return log;
}
const BOTH = ["asks as typed", "shows exact more", "asks for all", "shows exact in_order"];

// Source: results.ts `inTwo`: "the matches as typed, which come soon, and then
// ... all there are, those first still"; "An answer no longer `wanted` isn't
// shown, nor the rest asked for".
test("a search shows its matches as typed at once, and the words apart when they come", async () => {
  assert.deepEqual(await asked(["eagle landed"]), BOTH);
  assert.deepEqual(await asked(["eagle landed"], { typed: "between" }), BOTH.slice(0, 3), "only the second is dropped");
  assert.deepEqual(await asked(["eagle landed"], { fails: true }), [...BOTH.slice(0, 3), "overtaken"]);
  assert.deepEqual(await asked(["eagle landed"], { typed: "before" }), ["asks as typed"]);
  assert.deepEqual(await asked(["eagle"]), ["asks as typed", "shows exact exact"], "nothing to look for apart");
});

// Source: results.ts `inTwo`: "None as typed shows too, so that the last
// search's rows don't stay under the new words".
test("the last search's rows go while the new words are looked for apart", async () => {
  const none = ["asks as typed", "shows none more", "asks for all"];
  assert.deepEqual(await asked(["eagle landed", "small one"]), [...BOTH, ...none, "shows any_order"]);
  assert.deepEqual(await asked(["eagle landed", "small eagle"]), [...BOTH, ...none, "shows none"]);
});

// Source: results.ts `inTwo`: "The search whose results are up, run again ...
// is asked for all at once: no row goes and comes back".
test("the search whose results are up is run again in one step", async () => {
  const again = ["asks for all", "shows exact in_order"];
  assert.deepEqual(await asked(["eagle landed", "eagle landed"]), [...BOTH, ...again]);
  assert.deepEqual(
    await asked(["eagle landed", "eagle landed"], { fails: true }),
    [...BOTH.slice(0, 3), "overtaken", "asks for all", "overtaken"],
    "with only its matches as typed up too",
  );
  assert.deepEqual(await asked(["eagle", "eagle landed"]), ["asks as typed", "shows exact exact", ...BOTH]);
  assert.deepEqual(await asked(["eagle landed", null, "eagle landed"]), [...BOTH, ...BOTH], "none up");
});

/** What the page says of an answer, as text.
 *  @param {string} query @param {{ exact?: boolean, truncated?: boolean, stopped?: boolean }} o */
function page(query, { exact = false, truncated = false, stopped = false } = {}) {
  const vods = [{ id: 1, channel: "s", chat: [], lines: SAID.map((text, i) => line(i + 1, i * 100, text)) }];
  const { hits, more } = searchLibrary(vods, query, {}, 500, exact);
  const sources = { audio: true, chat: false };
  const does = { onplay() {}, onreveal() {}, onclearscope() {} };
  return text({
    hits,
    more,
    truncated,
    stopped,
    waiting: false,
    query,
    vods: new Map(),
    scope: undefined,
    sources,
    ...does,
  });
}

// Source: api.ts `SearchResponse.more`: "unquoted words are still to be looked for apart".
test("nothing found as typed isn't no matches until the words are looked for apart", () => {
  assert.equal(page("small eagle", { exact: true }), "Looking for more…");
  assert.match(page("small eagle"), /^No matches for “small eagle”\./);
});

// Source: Results.svelte: "Known only once every row is in: over them, it
// would push them down a line".
test("what's over the rows gets no longer once they're all in", () => {
  /** @param {string} text */
  const over = (text) => text.slice(0, text.indexOf("Exact matches"));
  const first = page("eagle landed", { exact: true });
  const all = page("eagle landed", { truncated: true, stopped: true });
  assert.match(over(first), /in 1 VOD\. Looking for more…/);
  assert.ok(over(all).length <= over(first).length, over(all));
  assert.match(
    all,
    /has landed Showing the first 2, and not everything was searched for words apart; add a word to narrow it down\.$/,
  );
});
