// The search results' rows (results.ts), over what the site's demo search
// finds, a port of the app's: node --test apps/desktop/src/lib/results.test.mjs
import assert from "node:assert/strict";
import { test } from "node:test";
import { searchLibrary, terms } from "../../../site/src/lib/tauri/search.ts";
import { hitKey } from "./results.ts";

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
