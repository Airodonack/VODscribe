// The page's reader of a VODscription file (annotations.ts, streamers.ts), which states the same rules as
// crates/core annotations.rs and annotations_filter.rs: node --test apps/desktop/src/lib/annotations.test.mjs
// What each takes is in one table both read (sharedRule.mjs), as crates/core/src/annotations/tests/format.rs does.
import assert from "node:assert/strict";
import { register } from "node:module";
import { test } from "node:test";
import { isDeepStrictEqual } from "node:util";
import {
  ANNOTATIONS_FORMAT,
  HIGHLIGHT_GLYPHS,
  LIMITS,
  UNKNOWN_GLYPH,
  cardId,
  hasLongText,
  highlightGlyph,
  oneEmoji,
  parseAnnotations,
  readAccount,
  readPov,
} from "./annotations.ts";
import { sharedRule } from "./sharedRule.mjs";

// streamers.ts imports "./annotations" as the page's bundler finds it; here it is the .ts file it is.
register(
  "data:text/javascript," +
    encodeURIComponent(`
export async function resolve(specifier, context, next) {
  if (specifier.startsWith("./") && !/\\.[a-z]+$/.test(specifier) && context.parentURL?.endsWith(".ts"))
    return next(specifier + ".ts", context);
  return next(specifier, context);
}`),
);
const { INDEX_FORMAT, INDEX_VERSION, STREAMER_FORMAT, STREAMER_VERSION, cardIdOf, readStreamer } =
  await import("./streamers.ts");

/** @param {number} n @param {unknown} item */
const many = (n, item) => Array.from({ length: n }, () => item);

/**
 * A small file as crates/core annotations/tests.rs's `file_with` has it, with `path` (its fields) set to `value`.
 * @param {(string | number)[]} path
 * @param {unknown} value
 */
function fileWith(path, value) {
  const file = {
    format: ANNOTATIONS_FORMAT,
    version: 1,
    source: { platform: "twitch", id: "v123", channel: "Marlowe", title: "A stream", duration: 60 },
    produced: { at: "2026-10-02T00:00:00Z", build: "b1" },
    transcript: { corrected: 0, segments: [{ start: 1, end: 3, text: "hello there", words: [] }] },
    chapters: [{ start: 0, title: "Start" }],
    highlights: [{ start: 5, end: 9, title: "Big laugh", kind: "funny", cast: [] }],
    cast: [{ name: "Marlowe", aliases: [], role: "streamer" }],
    activity: [],
  };
  /** @type {any} */
  let at = file;
  for (const key of path.slice(0, -1)) at = at[key];
  at[path[path.length - 1]] = value;
  return file;
}

/** The cases of `list` answered otherwise than the table says, by `answer`: [case, answer] each.
 * @param {import("./sharedRule.mjs").Case[]} list @param {(c: import("./sharedRule.mjs").Case) => unknown} answer */
const otherwise = (list, answer) =>
  list.map((c) => [c, answer(c)]).filter(([c, read]) => !isDeepStrictEqual(read, /** @type {any} */ (c).reads));

/** The message the page gives for `value`. @param {unknown} value */
function refused(value) {
  try {
    parseAnnotations(value);
  } catch (e) {
    return /** @type {Error} */ (e).message;
  }
  assert.fail("the file was read");
}

/**
 * annotations.rs `parse` ("the error's message is for the user (as `parseAnnotations` in the page words it)"):
 * a file of another format or version is refused in the words the app uses.
 */
test("the page refuses a file of another format or version in the apps words", () => {
  const format = { format: "other", version: 1 };
  assert.equal(refused(format), `This isn't a VODscribe annotations file: its format is "other".`);
  assert.equal(refused({ format: 7, version: 1 }), `This isn't a VODscribe annotations file: its format is 7.`);
  // The format is checked before the version.
  assert.equal(
    refused({ format: "other", version: 2 }),
    `This isn't a VODscribe annotations file: its format is "other".`,
  );
  const version = (/** @type {unknown} */ v) => refused({ format: ANNOTATIONS_FORMAT, version: v });
  assert.equal(version(2), "This isn't a VODscribe annotations file: version 2 isn't 1.");
  assert.equal(version("1"), `This isn't a VODscribe annotations file: version "1" isn't 1.`);
  assert.equal(version(0), "This isn't a VODscribe annotations file: version 0 isn't 1.");
});

/**
 * Decided for 0.7.4: a VODscription file with no format or version is said plainly by app and page alike ("it
 * has no format", "it has no version"), as annotations.rs `from_value` says it.
 */
test("the page words a file with no format or no version as the app does", () => {
  assert.equal(refused({ version: 1 }), "This isn't a VODscribe annotations file: it has no format.");
  assert.equal(refused({ format: ANNOTATIONS_FORMAT }), "This isn't a VODscribe annotations file: it has no version.");
});

test("the page refuses a file missing what the app can't read it without, and says what", () => {
  const cases = /** @type {[(string | number)[], unknown, string][]} */ ([
    [["source", "recorded_at"], 1760000000, "its recorded_at isn't a text"],
    [["source", "title"], {}, "its title isn't a text"],
    [["transcript", "segments", 0, "text"], undefined, "a line has no text"],
    [["transcript", "segments", 0], null, "a line has no text"],
    [["transcript", "segments", 0, "start"], "1", "a line has no start"],
    [["transcript", "segments", 0, "words"], [null], "a word has no text"],
    [["chapters", 0], null, "a chapter has no title"],
    [["chapters", 0, "start"], null, "a chapter has no start"],
    [["highlights", 0, "end"], undefined, "a highlight has no end"],
    [["cast", 0, "name"], 5, "a cast member has no name"],
    [["activity"], [{ start: 0, end: 5 }], "an activity has no kind"],
  ]);
  for (const [path, value, said] of cases)
    assert.equal(refused(fileWith(path, value)), `This isn't a VODscribe annotations file: ${said}.`);
  // What may be left out, or be null, still may.
  const none = /** @type {[(string | number)[], unknown][]} */ ([
    [["source", "recorded_at"], null],
    [["source", "channel"], undefined],
    [["transcript", "segments", 0, "words"], null],
  ]);
  for (const [path, value] of none) parseAnnotations(fileWith(path, value));
});

/**
 * annotations.rs `within_limits` ("The page's `withinLimits` (annotations.ts) is the same rule"): each list and
 * text one past its limit is refused in the app's words, at its limit it is read.
 */
test("the page refuses what the app refuses by its limits", () => {
  const { lists, texts } = sharedRule("limits").table;
  for (const { at, most, item, said } of lists) {
    const why = at.join(".");
    assert.equal(refused(fileWith(at, many(most + 1, item))), `This annotations file is too big: ${said}.`, why);
    parseAnnotations(fileWith(at, many(most, item)));
  }
  // A text counts characters, not UTF-16 units: an emoji is one; a key is a text too.
  for (const { at, most, character, said } of texts) {
    const tooBig = `This annotations file is too big: ${said}.`;
    assert.equal(refused(fileWith(at, character.repeat(most + 1))), tooBig, at.join("."));
    parseAnnotations(fileWith(at, character.repeat(most)));
    assert.equal(refused(fileWith(["produced"], { [character.repeat(most + 1)]: 1 })), tooBig, "a key");
    parseAnnotations(fileWith(["produced"], { [character.repeat(most)]: 1 }));
  }
  assert.equal(hasLongText(["a", { b: "😂".repeat(LIMITS.text) }]), false);
  assert.equal(hasLongText(["a", { b: "😂".repeat(LIMITS.text + 1) }]), true);
});

/** Whether the page reads a file with what `c` changes in it. @param {import("./sharedRule.mjs").Case} c */
function isRead(c) {
  try {
    return !!parseAnnotations(fileWith(c.at, c.to));
  } catch {
    return false;
  }
}

/**
 * annotations.ts `parseAnnotations` ("What the file may leave out is filled in as crates/core annotations.rs fills it
 * in (its `#[serde(default)]`s are the rule): a segment's words, a highlight's why and cast, a cast member's aliases").
 */
test("a file may leave out only what the app lets it", () => {
  assert.deepEqual(otherwise(sharedRule("left-out").kept, isRead), []);
});

/** The same rule: a field there as null isn't left out, and the app refuses the file. */
test.skip("disagreement: the page reads a file whose words, why or aliases are null, which the app refuses", () => {
  assert.deepEqual(otherwise(sharedRule("left-out").broken, isRead), []);
});

/** annotations.rs `card_id` ("The page's `cardId` (streamers.ts) is the same rule"). */
test("the pages card id is the apps", () => {
  assert.deepEqual(
    otherwise(sharedRule("card-id").kept, (c) => cardId(c.id)),
    [],
  );
  assert.equal(cardId(undefined), null);
  // In a file, the same rule names a cast member's card and the VOD's contexts; what isn't an id is left out.
  const cast = [
    { name: "A", role: "friend", player: " Marlowe Plays ", streamer: " marlowe " },
    { name: "B", role: "friend", player: " ", streamer: "../marlowe" },
  ];
  const read = parseAnnotations(fileWith(["cast"], cast)).cast;
  assert.deepEqual([read[0].streamer, read[0].player, read[0].aliases], ["marlowe", "Marlowe Plays", []]);
  assert.deepEqual([read[1].streamer, read[1].player], [undefined, undefined]);
  const contexts = ["nopixel", " gta-rp ", "nopixel", "NoPixel", "../x", "", 7, null];
  assert.deepEqual(parseAnnotations(fileWith(["contexts"], contexts)).contexts, ["nopixel", "gta-rp"]);
  assert.deepEqual(parseAnnotations(fileWith(["contexts"], "nopixel")).contexts, []);
});

/** annotations.rs `card_id` ("trimmed"): of white space, which a byte order mark isn't and a next-line character is. */
test.skip("disagreement: the page trims a byte order mark off an id but no next-line character, the app the other way round", () => {
  assert.deepEqual(
    otherwise(sharedRule("card-id").broken, (c) => cardId(c.id)),
    [],
  );
});

/** annotations.rs `one_emoji` ("The page's `oneEmoji` (annotations.ts) is the same rule"). */
test("the pages chapter icon is the apps", () => {
  assert.deepEqual(
    otherwise(sharedRule("chapter-icon").kept, (c) => oneEmoji(c.icon)),
    [],
  );
});

/** annotations.rs `Account::read` ("The page's `readAccount` (annotations.ts) is the same rule"). */
test("the pages account is the apps", () => {
  assert.deepEqual(
    otherwise(sharedRule("account").kept, (c) => readAccount(c.value)),
    [],
  );
  // In a file, an account that can't be read is left out and the cast member stays.
  const cast = [
    { name: "A", aliases: [], role: "friend", account: { platform: "vimeo", login: "a" } },
    { name: "B", aliases: [], role: "friend", account: { platform: "kick", login: "b" } },
  ];
  const read2 = parseAnnotations(fileWith(["cast"], cast)).cast;
  assert.deepEqual([read2[0].account, read2[1].account?.login], [undefined, "b"]);
});

/** annotations.rs `Pov::read` ("The page's `readPov` (annotations.ts) is the same rule"). */
test("the pages point of view is the apps", () => {
  assert.deepEqual(
    otherwise(sharedRule("point-of-view").kept, (c) => readPov(c.value)),
    [],
  );
  // In a file, the ones that can't be read are left out and the file is read.
  const pov = (/** @type {string} */ player) => ({
    player,
    account: { platform: "twitch", login: "burn" },
    video: { platform: "twitch", id: "v1" },
    start: "2026-10-01T17:30:00Z",
    duration: 60,
  });
  const povs = [pov("Burn"), pov(""), "Burn"];
  assert.equal(parseAnnotations(fileWith(["povs"], povs)).povs?.length, 1);
});

/** annotations.rs `Pov` ("when it started (RFC 3339)"), which has a leap second as second 60. */
test.skip("disagreement: the page leaves out a point of view that started on a leap second, which the app takes", () => {
  assert.deepEqual(
    otherwise(sharedRule("point-of-view").broken, (c) => readPov(c.value)),
    [],
  );
});

/**
 * annotations.ts `HIGHLIGHT_GLYPHS` ("a file may carry a kind not listed here: it shows as `UNKNOWN_GLYPH` and keeps its
 * word"); 0.7.0: "Highlights show on the timeline." (a star for a kind the app doesn't know).
 */
test("a highlight of a kind the app does not know shows a star and keeps its word", () => {
  for (const [kind, glyph] of Object.entries(HIGHLIGHT_GLYPHS)) {
    assert.equal(highlightGlyph(kind), glyph, kind);
    assert.equal(highlightGlyph(` ${kind.toUpperCase()} `), glyph, `${kind} in capitals`);
  }
  assert.equal(UNKNOWN_GLYPH, "⭐");
  for (const kind of ["speedrun", "", " ", null, undefined, "constructor", "toString", "__proto__", "hasOwnProperty"])
    assert.equal(highlightGlyph(kind), UNKNOWN_GLYPH, String(kind));
  const read = parseAnnotations(
    fileWith(["highlights"], [{ start: 5, end: 9, title: "A", kind: "Speedrun", why: "", cast: [] }]),
  );
  assert.equal(read.highlights[0].kind, "Speedrun", "the word is the file's");
  assert.equal(highlightGlyph(read.highlights[0].kind), UNKNOWN_GLYPH);
});

/** streamers.ts (`STREAMER_FORMAT`, `INDEX_FORMAT`, versions 1): a card or an index of another shape is not read. */
test("a streamer card of another format or version is not read", () => {
  assert.deepEqual(
    [STREAMER_FORMAT, STREAMER_VERSION, INDEX_FORMAT, INDEX_VERSION],
    ["vodscribe-streamer", 1, "vodscribe-streamers", 1],
  );
  const card = (/** @type {Record<string, unknown>} */ fields) => ({
    format: "vodscribe-streamer",
    version: 1,
    id: "quill",
    ...fields,
  });
  assert.equal(readStreamer(card({}), "quill")?.id, "quill");
  assert.equal(readStreamer(card({ format: "vodscribe-annotations" }), "quill"), null);
  assert.equal(readStreamer(card({ format: undefined }), "quill"), null);
  assert.equal(readStreamer(card({ version: 2 }), "quill"), null);
  assert.equal(readStreamer(card({ version: "1" }), "quill"), null);
  assert.equal(readStreamer(card({ version: undefined }), "quill"), null);
  assert.equal(readStreamer(card({ id: "ivy" }), "quill"), null, "another person's");
  for (const other of [null, "quill", 3, undefined]) assert.equal(readStreamer(other, "quill"), null);
  const twitch = { platform: "twitch", login: "Quill_Live" };
  const index = (/** @type {Record<string, unknown>} */ fields) => ({
    format: "vodscribe-streamers",
    version: 1,
    accounts: { "twitch/quill_live": "quill" },
    ...fields,
  });
  assert.equal(cardIdOf(index({}), /** @type {any} */ (twitch)), "quill");
  assert.equal(cardIdOf(index({ format: "vodscribe-streamer" }), /** @type {any} */ (twitch)), null);
  assert.equal(cardIdOf(index({ version: 2 }), /** @type {any} */ (twitch)), null);
  assert.equal(cardIdOf(index({ version: undefined }), /** @type {any} */ (twitch)), null);
  assert.equal(cardIdOf(index({ accounts: null }), /** @type {any} */ (twitch)), null);
});
