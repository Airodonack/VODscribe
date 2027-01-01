// The demo's search (search.ts) against the app's: its phrase search and
// highlighting against the Rust's cases (crates/core/tests/phrase-search.json),
// its terms against the core's tests of them and SQLite's own tokenizer, and
// the library search against the core's search tests, below.
// node --test apps/site/src/lib/tauri/search.test.mjs
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { DatabaseSync } from "node:sqlite";
import { test } from "node:test";
import { chipsOf, removeFilter, shows } from "../../../../desktop/src/lib/queryChips.ts";
import { MOST_WITHIN, TOO_WIDE } from "./query.ts";
import { authorSuggestions, findPhrase, highlight, lastIsPrefix, searchLibrary, terms } from "./search.ts";

/** @type {{ about: string, words: string[], query: string, ranges: [number, number][], marked: string }[]} */
const cases = JSON.parse(
  readFileSync(new URL("../../../../../crates/core/tests/phrase-search.json", import.meta.url), "utf8"),
);

for (const c of cases) {
  test(c.about, () => {
    const words = c.words.map((text) => ({ text, terms: terms(text) }));
    const q = terms(c.query);
    assert.deepEqual(findPhrase(words, q, lastIsPrefix(q)), c.ranges);
    // How the result shows it: matched runs in [brackets].
    const marked = highlight(words, c.ranges)
      .map((p) => (p.hit ? `[${p.text}]` : p.text))
      .join("");
    assert.equal(marked, c.marked);
  });
}

// The terms (`terms`) against the app's own tests of them, case for case:
// crates/core transcript/tests.rs, its tests of `terms`. Like those, they
// ask SQLite's tokenizer, here Node's SQLite, the same `unicode61
// remove_diacritics 2` as the library's index.

/** A search index with SQLite's tokenizer, and the terms it makes of a text. */
function tokenizer() {
  const db = new DatabaseSync(":memory:");
  db.exec(`CREATE VIRTUAL TABLE t USING fts5 (text, tokenize = 'unicode61 remove_diacritics 2');
           CREATE VIRTUAL TABLE v USING fts5vocab (t, 'instance');`);
  return db;
}

/** The texts among `texts` whose terms aren't the ones the index makes of
 *  them, each with both. @param {string[]} texts */
function unlikeTheIndex(texts) {
  const db = tokenizer();
  const differ = [];
  for (const text of texts) {
    db.exec("DELETE FROM t");
    db.prepare("INSERT INTO t (text) VALUES (?)").run(text);
    const indexed = db
      .prepare("SELECT term FROM v ORDER BY offset")
      .all()
      .map((r) => r.term);
    if (JSON.stringify(terms(text)) !== JSON.stringify(indexed))
      differ.push(`${text}: ${JSON.stringify(terms(text))}, the index ${JSON.stringify(indexed)}`);
  }
  return differ;
}

test("terms are the ones the search index makes", () => {
  assert.deepEqual(terms("Don't CAFÉ!"), ["don", "t", "cafe"]);
  assert.deepEqual(
    unlikeTheIndex([
      "Don't CAFÉ!",
      "Le café était fermé.",
      "an e-sports team, launched in 2026",
      "Ångström naïve façade Ørsted crème brûlée",
      "ÉCOLE Ça ŞEHİR ĞÜÇ",
      'under_score dot.ted slash/ed (brackets) "quotes"',
      "Straße ŒUVRE Кириллица",
      "x1 2b 3.5 4,000 #5 @six 🚀🚀",
    ]),
    [],
  );
});

test("terms are the ones the search index makes in every script", () => {
  assert.deepEqual(
    unlikeTheIndex(["Ελληνικά", "한국어 방송", "ガンダム だよ", "the 🦅 landed", "e\u0301te\u0301 a \u0301 b"]),
    [],
  );
});

test("every character is what the search index makes of it", () => {
  const db = tokenizer();
  const every = function* () {
    for (let c = 0; c <= 0x10ffff; c++) if (c < 0xd800 || c >= 0xe000) yield c;
  };
  const insert = db.prepare("INSERT INTO t (rowid, text) VALUES (?, ?)");
  db.exec("BEGIN");
  for (const c of every()) insert.run(c, `z${String.fromCodePoint(c)}z`);
  db.exec("COMMIT");
  /** @type {Map<number, string[]>} */
  const indexed = new Map();
  for (const r of db.prepare("SELECT doc, term FROM v ORDER BY doc, offset").iterate()) {
    const doc = Number(r.doc);
    indexed.set(doc, [...(indexed.get(doc) ?? []), String(r.term)]);
  }
  const differ = [];
  for (const c of every()) {
    const made = terms(`z${String.fromCodePoint(c)}z`);
    const want = indexed.get(c) ?? [];
    if (JSON.stringify(made) !== JSON.stringify(want) && differ.length < 20)
      differ.push(
        `U+${c.toString(16).toUpperCase().padStart(4, "0")}: ${JSON.stringify(made)}, the index ${JSON.stringify(want)}`,
      );
  }
  assert.deepEqual(differ, []);
});

// The search over a library (`searchLibrary`, `authorSuggestions`) against
// the app's own tests of it, case for case: crates/core db/tests/search.rs
// (all but the ones on what the app does only to be fast). A test added or
// changed there is added or changed here.

/** A library to search: VODs newest first, as the app's library lists them. */
/** @typedef {import("./search.ts").LibraryVod} LibraryVod */
/** @typedef {import("./search.ts").Results} Results */
function library() {
  /** @type {LibraryVod[]} */
  const vods = [];
  let ids = 0;
  /** @param {number} id */
  const vodOf = (id) => {
    const v = vods.find((v) => v.id === id);
    assert.ok(v, `VOD ${id}`);
    return v;
  };
  return {
    vods,
    /** @param {string} channel */
    vod(channel) {
      const v = { id: ++ids, channel, lines: [], chat: [] };
      vods.unshift(v);
      return v.id;
    },
    /** A line of `text` from `start`, a word every 0.3 s, each 0.25 s long.
     *  @param {number} id @param {number} start @param {string} text */
    say(id, start, text) {
      const words = text.split(" ").map((t, i) => ({
        text: t,
        start: start + i * 0.3,
        end: start + i * 0.3 + 0.25,
        terms: terms(t),
      }));
      vodOf(id).lines.push({ id: ++ids, start, end: words[words.length - 1].end, words });
    },
    /** @param {number} id @param {number} time @param {string} author @param {string} text */
    chat(id, time, author, text) {
      const words = text.split(/\s+/).map((w) => ({ text: w, terms: terms(w) }));
      vodOf(id).chat.push({ line: { id: ++ids, time, author, color: null }, words });
    },
    /** @param {string} query @param {import("./search.ts").Filter} filter */
    find(query, filter = {}, limit = 500, exact = false) {
      // A fresh array: the search works out what it needs once per library.
      return searchLibrary([...vods], query, filter, limit, exact);
    },
  };
}

/** Each hit as its text with the marked runs in [brackets]. @param {Results} r */
const marked = (r) => r.hits.map((h) => h.parts.map((p) => (p.hit ? `[${p.text}]` : p.text)).join(""));

/** Each hit as [VOD, its time, how it fits]. @param {Results} r */
const fits = (r) => r.hits.map((h) => [h.vod_id, h.time, h.fit]);

test("unquoted words are found apart too, after the phrase, in order, then in any", () => {
  const db = library();
  const a = db.vod("s");
  db.say(a, 0, "landed an eagle");
  db.say(a, 100, "the eagle has landed");
  db.say(a, 200, "eagle landed");
  const b = db.vod("s");
  db.say(b, 0, "the eagle has landed");
  db.say(b, 100, "eagle landed here");
  const r = db.find("eagle landed");
  assert.deepEqual(fits(r), [
    [b, 100, "exact"],
    [a, 200, "exact"],
    [b, 0.3, "in_order"],
    [a, 100.3, "in_order"],
    [a, 0, "any_order"],
  ]);
  assert.deepEqual(marked(r), [
    "[eagle landed] here",
    "[eagle landed]",
    "the [eagle] has [landed]",
    "the [eagle] has [landed]",
    "[landed] an [eagle]",
  ]);
  assert.equal(db.find("the eagle land").hits.length, 2, "the last word a prefix still, and all of them there");
});

test("quotes find only what is in them", () => {
  const db = library();
  const v = db.vod("s");
  db.say(v, 0, "landed an eagle");
  db.say(v, 100, "the eagle has landed");
  db.say(v, 200, "eagle landed");
  assert.deepEqual(fits(db.find('"eagle landed"')), [[v, 200, "exact"]]);
  assert.deepEqual(fits(db.find('"eagle" "landed"')), [
    [v, 0, "exact"],
    [v, 100.3, "exact"],
    [v, 200, "exact"],
  ]);
  // Beside unquoted words, what's quoted is whole however they're found.
  db.say(v, 300, "eagle has landed base tranquility");
  db.say(v, 400, "eagle has landed tranquility base");
  assert.deepEqual(fits(db.find('eagle landed "tranquility base"')), [[v, 400, "in_order"]]);
});

test("words apart are all within the window", () => {
  const db = library();
  const v = db.vod("s");
  db.say(v, 0, "the eagle");
  db.say(v, 5, "so it has");
  db.say(v, 9, "landed now");
  db.say(v, 100, "an eagle up");
  db.say(v, 130, "landed");
  const r = db.find("eagle landed");
  assert.deepEqual(fits(r), [[v, 0.3, "in_order"]]);
  assert.deepEqual([marked(r), r.hits[0].lines], [["the [eagle] so it has [landed] now"], 3]);
  assert.equal(db.find("eagle landed within:5").hits.length, 0);
  assert.deepEqual(fits(db.find("eagle landed within:1m")), [
    [v, 0.3, "in_order"],
    [v, 100.3, "far"],
  ]);
  // Past the default window's size too, the nearest is the match.
  db.say(v, 160, "landed");
  assert.equal(db.find("eagle landed within:5m after:1:00").hits[0].end, 130.25);
  assert.equal(db.find("the landed within:1m").hits.length, 1, "not without the");
});

test("words near each other come before words further apart, whatever the order", () => {
  const db = library();
  const v = db.vod("s");
  db.say(v, 0, "the landed eagle");
  db.say(v, 50, "he landed");
  db.say(v, 200, "an eagle");
  db.say(v, 225, "up it landed");
  db.say(v, 400, "the eagle has landed");
  const near = [
    [v, 400.3, "in_order"],
    [v, 0.3, "any_order"],
  ];
  assert.deepEqual(fits(db.find("eagle landed")), near);
  // The "landed" at 50 s is in order, and 50 s from the "eagle" beside one.
  const r = db.find("eagle landed within:1m");
  assert.deepEqual(fits(r), [...near, [v, 200.3, "far"]]);
  assert.deepEqual(marked(r), ["the [eagle] has [landed]", "the [landed eagle]", "an [eagle] up it [landed]"]);
});

test("the order is each unquoted phrase's own", () => {
  const db = library();
  const v = db.vod("s");
  for (const [t, text] of /** @type {const} */ ([
    [0, "the base where the eagle has landed"],
    [100, "the lunar big module and the eagle has landed"],
    [200, "landed base eagle"],
  ])) {
    db.say(v, t, text);
    db.chat(v, t, "viewer", text);
  }
  for (const speech of [true, false]) {
    /** @param {string} q */
    const found = (q) => {
      const r = db.find(q, { speech, chat: !speech });
      return r.hits.map((h, i) => [h.fit, marked(r)[i]]);
    };
    assert.deepEqual(found('eagle landed "base"'), [
      ["in_order", "the [base] where the [eagle] has [landed]"],
      ["any_order", "[landed base eagle]"],
    ]);
    assert.deepEqual(found("eagle landed AND lunar module"), [
      ["in_order", "the [lunar] big [module] and the [eagle] has [landed]"],
    ]);
    assert.deepEqual(found("eagle landed AND module lunar"), [
      ["any_order", "the [lunar] big [module] and the [eagle] has [landed]"],
    ]);
  }
});

test("the matches as typed can be asked for first", () => {
  const db = library();
  const v = db.vod("s");
  db.say(v, 0, "the eagle has landed");
  db.say(v, 100, "eagle landed");
  db.say(v, 200, "eagle landed again");
  /** What's found first, and whether there's more. @param {string} q */
  const first = (q, limit = 500) => {
    const r = db.find(q, {}, limit, true);
    assert.deepEqual(r.hits, db.find(q, {}, limit).hits.slice(0, r.hits.length), q);
    return [r.hits.length, r.more, r.truncated];
  };
  assert.deepEqual(first("eagle landed"), [2, true, false]);
  assert.deepEqual(first("landed eagle"), [0, true, false], "none yet, which isn't none");
  assert.deepEqual(first("eagle landed", 2), [2, true, false], "whether there are more than those is to be seen");
  assert.deepEqual(first("eagle landed", 1), [1, false, true], "no room under them");
  assert.deepEqual(first("eagle"), [3, false, false], "one word");
  assert.deepEqual(first('"eagle landed"'), [2, false, false], "nothing unquoted");
  assert.deepEqual(first('eagle landed "'), [0, false, false], "a query that can't be read");
  assert.equal(db.find("eagle landed").more, false);
});

test("a search that stopped looking for words apart says so", () => {
  const db = library();
  const v = db.vod("s");
  for (let i = 0; i < 2000; i++) db.say(v, i * 30, "landed eagle");
  const cut = () => {
    const r = db.find("eagle landed");
    return [r.hits.length, r.truncated, r.stopped];
  };
  assert.deepEqual(cut(), [500, true, false], "all of them looked at");
  db.say(v, 60_000, "landed eagle");
  assert.deepEqual(cut(), [500, true, true]);
  assert.equal(db.find("eagle").stopped, false);
});

test("each word typed is a word of its own", () => {
  const db = library();
  const v = db.vod("s");
  for (const [t, text] of /** @type {const} */ ([
    [0, "go on"],
    [100, "go and go"],
    [200, "stop the t don"],
    [300, "don't you stop"],
  ])) {
    db.say(v, t, text);
    db.chat(v, t, "viewer", text);
  }
  for (const speech of [true, false]) {
    assert.deepEqual(marked(db.find("go go", { speech, chat: !speech })), ["[go] and [go]"]);
    assert.deepEqual(marked(db.find("stop don't", { speech, chat: !speech })), ["[don't] you [stop]"]);
  }
});

test("a word of an exact match is in no looser one", () => {
  const db = library();
  const v = db.vod("s");
  db.say(v, 0, "eagle landed");
  db.say(v, 5, "it landed");
  db.say(v, 100, "eagle landed as an eagle has landed");
  let r = db.find("eagle landed");
  assert.deepEqual(fits(r), [
    [v, 0, "exact"],
    [v, 100, "exact"],
  ]);
  assert.deepEqual(marked(r), ["[eagle landed]", "[eagle landed] as an eagle has landed"]);
  // Whichever alternative each is from.
  r = db.find("landed eagle OR eagle has");
  assert.deepEqual(marked(r), ["eagle landed as an [eagle has] landed", "[eagle landed]"]);
});

test("a minus leaves out words apart too", () => {
  const db = library();
  const v = db.vod("s");
  db.say(v, 0, "the eagle has landed");
  db.say(v, 100, "the eagle has just landed lol");
  db.say(v, 200, "lol eagle landed");
  assert.deepEqual(fits(db.find("eagle landed -lol")), [[v, 0.3, "in_order"]]);
});

test("a moment a minus leaves out isn't back with a word further on", () => {
  // Whichever word is the rarer, and the one looked up.
  for (const more of ["eagle eagle", "landed landed"]) {
    for (const said of ["eagle landed", "eagle has landed"]) {
      const db = library();
      const v = db.vod("s");
      db.say(v, 0, "lol");
      db.say(v, 3, said);
      db.say(v, 21, "it landed");
      for (const t of [100, 200]) db.say(v, t, more);
      assert.deepEqual(marked(db.find("eagle landed -lol")), [], `${said}, more ${more}`);
      assert.equal(db.find("eagle landed").hits.length, 1);
      // Another alternative, without the minus, can still have those words.
      assert.deepEqual(marked(db.find("(eagle landed -lol) OR (it eagle)")), [`[eagle] ${said.slice(6)} [it] landed`]);
    }
  }
});

test("a long stretch between the words found is cut short", () => {
  const db = library();
  const v = db.vod("s");
  const said = "one two three four five";
  for (const [at, lines] of /** @type {const} */ ([
    [0, 8],
    [1000, 12],
  ])) {
    db.say(v, at, "an eagle");
    for (let i = 1; i <= lines; i++) db.say(v, at + i * 5, said);
    db.say(v, at + (lines + 1) * 5, "landed now");
  }
  const whole = `an [eagle] ${Array(8).fill(said).join(" ")} [landed] now`;
  const cut = `an [eagle] ${said} ${said} one two … four five ${said} ${said} [landed] now`;
  for (const q of ["eagle landed within:2m", '"landed" "eagle" within:2m']) {
    const r = db.find(q);
    assert.deepEqual(marked(r), [whole, cut], q);
    assert.deepEqual(
      r.hits.map((h) => h.lines),
      [10, 14],
    );
  }
});

test("unquoted words are found apart in a message", () => {
  const db = library();
  const v = db.vod("s");
  for (const [t, text] of /** @type {const} */ ([
    [1, "landed, eagle!"],
    [2, "the eagle has landed"],
    [3, "Eagle landed"],
    [4, "eagle"],
    [5, "landed"],
  ]))
    db.chat(v, t, "viewer", text);
  const r = db.find("eagle landed");
  assert.deepEqual(fits(r), [
    [v, 3, "exact"],
    [v, 2, "in_order"],
    [v, 1, "any_order"],
  ]);
  assert.deepEqual(marked(r), ["[Eagle landed]", "the [eagle] has [landed]", "[landed, eagle!]"]);
  assert.equal(db.find("eagle landed -has").hits.length, 2);
});

test("a limited search gives the first of all it finds", () => {
  const db = library();
  for (const channel of ["s", "t", "s"]) {
    const v = db.vod(channel);
    for (let i = 0; i < 6; i++) {
      db.say(v, i * 40, i % 3 === 0 ? "gg lol" : "gg well played");
      db.chat(v, i * 40 + 1, i % 2 === 0 ? "viewer" : "fan", "gg");
    }
  }
  for (const q of [
    "gg",
    "gg -lol",
    "in:chat",
    "in:audio",
    "from:s",
    "from:viewer",
    '"gg" "played"',
    // Apart alone, in order and not; and after as typed.
    "gg played",
    "played gg",
    "gg lol OR played gg OR gg played",
  ]) {
    const all = db.find(q, {}, 10_000);
    const total = all.hits.length;
    assert.ok(total > 3 && !all.truncated, `${q}: ${total}`);
    for (let limit = 1; limit <= total + 1; limit++) {
      const r = db.find(q, {}, limit);
      assert.deepEqual(r.hits, all.hits.slice(0, limit), `${q}, the first ${limit}`);
      assert.equal(r.truncated, total > limit, `${q}, the first ${limit}`);
    }
  }
});

test("a match runs across lines", () => {
  const db = library();
  const v = db.vod("streamer");
  db.say(v, 10, "damn");
  db.say(v, 12, "well that was");
  db.say(v, 14, "a good shot");
  db.say(v, 100, "well that was a good shot");
  let r = db.find('well that was a good shot "damn"');
  assert.deepEqual(marked(r), ["[damn well that was a good shot]"], "three lines, every piece marked");
  assert.deepEqual([r.hits[0].time, r.hits[0].lines], [10, 3]);
  assert.ok(Math.abs(r.hits[0].end - 14.85) < 1e-9, `the last word's end: ${r.hits[0].end}`);
  assert.deepEqual(marked(db.find('(well that was a good shot "damn")')), marked(r));
  r = db.find("well that was a good shot");
  assert.deepEqual(marked(r), ["[well that was a good shot]", "[well that was a good shot]"]);
  assert.deepEqual(
    r.hits.map((h) => h.lines),
    [2, 1],
  );
});

test("a phrase over many lines", () => {
  const db = library();
  const v = db.vod("s");
  ["you", "know", "what", "i", "really", "mean"].forEach((w, i) => db.say(v, i, w));
  let r = db.find("you know what i really mean");
  assert.deepEqual(
    r.hits.map((h) => h.lines),
    [6],
  );
  assert.deepEqual(marked(r), ["[you know what i really mean]"]);
  assert.equal(db.find("what i real").hits[0].lines, 3, "the last word a prefix, while typing");
  const w = db.vod("s");
  db.say(w, 0, "sure you know");
  db.say(w, 1, "…");
  db.say(w, 2, "what");
  r = db.find("you know what");
  assert.deepEqual(
    r.hits.map((h) => [h.vod_id, h.lines]),
    [
      [w, 3],
      [v, 3],
    ],
    "past a line of no words",
  );
  assert.equal(db.find('"what i real"').hits.length, 0, "quoted: whole words");
});

test("a minus leaves out matches with the word near", () => {
  const db = library();
  // The layouts, each frick within about 10 s of "i did it": all out.
  /** @type {[number, string][][]} */
  const layouts = [
    [
      [0, "frick"],
      [3, "i did it"],
    ],
    [
      [0, "i did it"],
      [3, "frick"],
    ],
    [[0, "frick i did it"]],
    [[0, "i did it frick"]],
    [
      [0, "frick"],
      [9, "i did it"],
    ],
  ];
  for (const lines of layouts) {
    const v = db.vod("s");
    for (const [start, text] of lines) db.say(v, start, text);
  }
  assert.equal(db.find("i did it").hits.length, 5);
  assert.deepEqual(marked(db.find("i did it -frick")), []);
  // Far enough away it doesn't count: 30 s, or 12 s (past the centred window's 9.6 s).
  const far = db.vod("s");
  db.say(far, 0, "frick");
  db.say(far, 30, "i did it");
  const edge = db.vod("s");
  db.say(edge, 0, "frick");
  db.say(edge, 12, "i did it");
  assert.deepEqual(
    db.find("i did it -frick").hits.map((h) => h.vod_id),
    [edge, far],
  );
  assert.equal(db.find("i did it -frick within:4").hits.length, 5, "only same-line fricks are near");
  assert.equal(db.find('frick -"i did it"').hits.length, 2, "the far and edge ones");
  assert.equal(db.find('frick -"did i"').hits.length, 7);
});

test("quoted words in any order within the window", () => {
  const db = library();
  const v = db.vod("s");
  db.say(v, 0, "order matters any words at all");
  db.say(v, 100, "all");
  db.say(v, 105, "the words");
  db.say(v, 110, "in any");
  db.say(v, 119, "order");
  db.say(v, 200, "all the words in any");
  db.say(v, 225, "order");
  const q = '"all" "words" "any" "order"';
  const r = db.find(q);
  assert.deepEqual(
    r.hits.map((h) => h.time),
    [0, 100],
    "225 s is too far from 200 s",
  );
  assert.equal(marked(r)[0], "[order] matters [any words] at [all]");
  assert.equal(r.hits[1].lines, 4);
  assert.equal(db.find(`${q} within:10`).hits.length, 1);
  assert.equal(db.find(`${q} within:1m`).hits.length, 3, "200 s to 225 s is in a minute");
  assert.equal(r.query.within, null);
  assert.equal(db.find(`${q} within:1m`).query.within, 60);
  // The filter's window is the default the typed one overrides.
  assert.equal(db.find(q, { within: 60 }).hits.length, 3);
  assert.equal(db.find(`${q} within:10`, { within: 60 }).hits.length, 1);
});

test("the tightest set, and no match twice", () => {
  const db = library();
  const v = db.vod("s");
  db.say(v, 0, "damn");
  db.say(v, 8, "damn");
  db.say(v, 10, "nice shot");
  const times = (/** @type {Results} */ r) => r.hits.map((h) => [h.time, h.lines]);
  assert.deepEqual(times(db.find('nice shot "damn"')), [[8, 2]], "the nearer damn");
  const u = db.vod("s");
  db.say(u, 0, "damn");
  db.say(u, 8, "damn");
  db.say(u, 10, "nice shot");
  for (const t of [500, 600, 700, 800]) db.say(u, t, "nice shot");
  assert.deepEqual(times(db.find('nice shot "damn"', { vodId: u }, 10)), [[8, 2]]);
  const w = db.vod("s");
  db.say(w, 0, "ping pong ping pong");
  assert.deepEqual(
    marked(db.find('"ping" "pong"')),
    ["[ping pong ping pong]"],
    "two matches of one line: one hit, both marked",
  );
  const x = db.vod("s");
  db.say(x, 0, "clutch play and another clutch play");
  assert.deepEqual(marked(db.find("clutch play")), ["[clutch play] and another [clutch play]"]);
});

test("pieces never share a word", () => {
  const db = library();
  const v = db.vod("s");
  db.say(v, 0, "nice shot");
  db.say(v, 100, "nice");
  db.say(v, 105, "very nice");
  db.say(v, 200, "good shot");
  const times = (/** @type {string} */ q) => db.find(q).hits.map((h) => [h.time, h.lines]);
  assert.deepEqual(times('"nice" "nice"'), [[100, 2]], "not the nice at 0 s, alone");
  assert.deepEqual(marked(db.find('"nice" "nice"')), ["[nice] very [nice]"]);
  assert.equal(db.find('"nice" "nice" within:3').hits.length, 0, "the two are 5 s apart");
  assert.equal(db.find('"good shot" "shot"').hits.length, 0, "one shot can't be both");
  assert.deepEqual(times('"good" "shot"'), [[200, 1]], "two pieces, two words");
});

test("a word twice is found where lines overlap", () => {
  const db = library();
  const v = db.vod("s");
  db.say(v, 0, "go moon go");
  // Two talking at once: this "moon" ends before the one in the line above.
  db.say(v, 0.1, "moon nice");
  assert.deepEqual(marked(db.find('"moon" "nice" "moon" "go"')), ["[go moon] go [moon nice]"]);
  assert.deepEqual(marked(db.find("moon nice moon")), ["go [moon] go [moon nice]"]);
});

test("a word twice in a line is one hit toward the limit", () => {
  const db = library();
  for (const v of [db.vod("s"), db.vod("s")]) for (const t of [0, 30, 60]) db.say(v, t, "hype hype");
  let r = db.find("hype", {}, 4);
  assert.deepEqual([r.hits.length, r.truncated], [4, true], "on into the second VOD, and more there");
  r = db.find("hype", {}, 6);
  assert.deepEqual([r.hits.length, r.truncated], [6, false]);
});

test("OR, AND and brackets", () => {
  const db = library();
  const v = db.vod("s");
  db.say(v, 0, "well that was");
  db.say(v, 50, "oh damn");
  db.say(v, 100, "nice clutch");
  db.say(v, 150, "good play");
  const times = (/** @type {string} */ q) => db.find(q).hits.map((h) => h.time);
  assert.deepEqual(times("well that was OR damn"), [0, 50.3]);
  assert.deepEqual(times('nice ("clutch" OR "play")'), [100]);
  assert.deepEqual(times('"good" AND "play" OR "oh"'), [50, 150]);
  assert.deepEqual(times('"oh" OR "oh"'), [50], "the same match once");
  assert.deepEqual(times('"nice" OR "clutch"'), [100], "matches in the same line are one hit");
});

test("who said it", () => {
  const db = library();
  const mine = db.vod("Streamer");
  const theirs = db.vod("other");
  db.say(mine, 5, "hello chat");
  db.say(theirs, 5, "hello chat");
  db.chat(mine, 6, "streamer", "hello everyone");
  db.chat(mine, 7, "Bob", "hello streamer");
  db.chat(mine, 8, "bob", "gg");
  db.chat(theirs, 9, "BOB", "hello again");
  db.chat(theirs, 10, "alice", "hi bob");
  const hits = (/** @type {string} */ q, /** @type {import("./search.ts").Filter} */ filter = {}) => {
    const r = db.find(q, filter, 10);
    assert.equal(r.query.error, null, q);
    return r.hits.map((h) => [h.vod_id, h.source, h.time]);
  };
  const [s, c] = ["speech", "chat"];
  assert.deepEqual(
    hits("from:streamer hello"),
    [
      [mine, s, 5],
      [mine, c, 6],
    ],
    "their speech and their chat",
  );
  assert.deepEqual(
    hits("from:bob hello"),
    [
      [theirs, c, 9],
      [mine, c, 7],
    ],
    "any case",
  );
  assert.deepEqual(hits("@bob"), [[theirs, c, 10]], "@name is words");
  assert.deepEqual(
    hits("from:bob"),
    [
      [theirs, c, 9],
      [mine, c, 7],
      [mine, c, 8],
    ],
    "a filter alone lists all",
  );
  assert.deepEqual(hits("from:bob -hello"), [[mine, c, 8]]);
  assert.deepEqual(hits('(from:alice "hi") OR (from:bob "gg")'), [
    [theirs, c, 10],
    [mine, c, 8],
  ]);
  assert.deepEqual(hits("hello in:audio"), [
    [theirs, s, 5],
    [mine, s, 5],
  ]);
  assert.deepEqual(
    hits("from:bob from:alice -hello"),
    [
      [theirs, c, 10],
      [mine, c, 8],
    ],
    "either name",
  );
  // The typed in: wins over the filter's sources.
  const r = db.find("hello in:chat", { speech: true, chat: false, vodId: mine }, 10);
  assert.deepEqual(
    r.hits.map((h) => h.time),
    [6, 7],
  );
  assert.deepEqual(r.query.sources, { audio: false, chat: true });
  assert.equal(db.find("from:bob in:chat").query.from, "bob");
  // The filter's who, for alternatives that don't type their own.
  assert.deepEqual(hits("hello", { from: "bob" }), [
    [theirs, c, 9],
    [mine, c, 7],
  ]);
  assert.deepEqual(hits("hello", { from: "streamer" }), [
    [mine, s, 5],
    [mine, c, 6],
  ]);
  assert.deepEqual(
    hits("hello from:streamer", { from: "bob" }),
    [
      [mine, s, 5],
      [mine, c, 6],
    ],
    "typed wins",
  );
  assert.deepEqual(hits("-hello", { from: "bob" }), [[mine, c, 8]], "a filter, so a minus alone lists");
  assert.deepEqual(hits('(from:alice "hi") OR "gg"', { from: "bob" }), [
    [theirs, c, 10],
    [mine, c, 8],
  ]);
  /** @param {string} prefix @param {number | null} vodId */
  const names = (prefix, vodId = null) =>
    authorSuggestions([...db.vods], prefix, vodId).map((s) => [s.name.toLowerCase(), s.streamer, s.messages]);
  assert.deepEqual(names("B"), [["bob", false, 3]]);
  assert.deepEqual(names("st"), [["streamer", true, 1]], "the channel, and its own chat");
  assert.equal(names("", theirs).length, 3, "other, bob and alice");
  assert.deepEqual(names("zz"), []);
});

// A name alone lists everything it passes: a channel's speech (every line of
// its VODs) and its own chat, a chatter's chat; `in:` narrows it, and several
// names mean any of them.
test("a name alone lists what they said and wrote", () => {
  const db = library();
  const mine = db.vod("Streamer");
  const theirs = db.vod("other");
  db.say(mine, 5, "hello chat");
  db.say(mine, 30, "what a play");
  db.say(theirs, 5, "hello chat");
  db.chat(mine, 6, "streamer", "hello everyone");
  db.chat(mine, 7, "Bob", "hello streamer");
  db.chat(theirs, 9, "alice", "hi bob");
  const hits = (/** @type {string} */ q) => {
    const r = db.find(q);
    assert.equal(r.query.error, null, q);
    return r.hits.map((h) => [h.vod_id, h.source, h.time]);
  };
  const [s, c] = ["speech", "chat"];
  assert.deepEqual(hits("from:streamer"), [
    [mine, s, 5],
    [mine, c, 6],
    [mine, s, 30],
  ]);
  assert.deepEqual(hits("from:streamer in:audio"), [
    [mine, s, 5],
    [mine, s, 30],
  ]);
  assert.deepEqual(hits("from:streamer in:chat"), [[mine, c, 6]]);
  assert.deepEqual(hits("from:streamer after:10"), [[mine, s, 30]]);
  assert.deepEqual(hits("from:streamer -play"), [
    [mine, s, 5],
    [mine, c, 6],
  ]);
  assert.deepEqual(
    hits("from:streamer within:1m -hello"),
    [],
    "the window, centred on each line, that the minus clears",
  );
  assert.deepEqual(hits("from:streamer -hello"), [[mine, s, 30]]);
  const either = [
    [theirs, c, 9],
    [mine, s, 5],
    [mine, c, 6],
    [mine, s, 30],
  ];
  assert.deepEqual(hits("from:streamer,alice"), either);
  assert.deepEqual(hits("from:alice from:streamer"), either);
  assert.deepEqual(hits('from:Bob,"alice" in:chat'), [
    [theirs, c, 9],
    [mine, c, 7],
  ]);
  // The filter's From whom takes the same list, spaces round the commas allowed.
  /** @param {string} names @returns {import("./search.ts").Filter} */
  const from = (names) => ({ from: names });
  const by = (/** @type {string} */ q, /** @type {import("./search.ts").Filter} */ f) =>
    db.find(q, f, 10).hits.map((h) => [h.vod_id, h.source, h.time]);
  assert.deepEqual(by("in:chat", from('Bob, "alice"')), [
    [theirs, c, 9],
    [mine, c, 7],
  ]);
  assert.deepEqual(by("hello in:audio", from("streamer,alice")), [[mine, s, 5]]);
  assert.deepEqual(by("in:chat from:alice", from("Bob")), [[theirs, c, 9]], "typed wins");
  // With nothing typed, the filter's names alone list as typed ones do.
  assert.deepEqual(by("", from("streamer")), hits("from:streamer"));
  assert.deepEqual(by(" ", from("Bob, alice")), [
    [theirs, c, 9],
    [mine, c, 7],
  ]);
  const chatOnly = { ...from("streamer"), speech: false };
  assert.deepEqual(by("", chatOnly), [[mine, c, 6]]);
  assert.equal(db.find("").hits.length, 0, "nothing typed, nothing set: no search");
  assert.deepEqual(by("", from(" , ")), []);
  // Capped as every search is, VOD by VOD.
  for (let i = 0; i < 20; i++) db.say(theirs, 100 + i, "more talk");
  const r = db.find("from:other,streamer", {}, 10);
  assert.deepEqual([r.hits.length, r.truncated], [10, true]);
  assert.ok(
    r.hits.every((h) => h.vod_id === theirs && h.source === s),
    "the first VOD's lines first",
  );
});

test("times into the VOD", () => {
  const db = library();
  const v = db.vod("s");
  for (const t of [10, 4000, 8000]) {
    db.say(v, t, "gg");
    db.chat(v, t, "x", "gg");
  }
  const times = (/** @type {string} */ q) => db.find(q).hits.map((h) => h.time);
  assert.deepEqual(times("gg after:1h before:2h"), [4000, 4000]);
  assert.deepEqual(times("gg after:1:00:00 in:audio"), [4000, 8000]);
  assert.deepEqual(times("before:20 in:chat"), [10], "filters alone");
  const r = db.find("after:1:20:00 gg");
  assert.deepEqual([r.query.after, r.query.before], [4800, null]);
});

test("errors, and nothing to look for", () => {
  const db = library();
  const v = db.vod("s");
  db.say(v, 0, "a clutch play or two");
  for (const q of ['"clutch', "(clutch OR play", "clutch)", "in:video clutch"]) {
    const r = db.find(q);
    assert.ok(r.hits.length === 0 && r.query.error !== null, `${q}: ${r.query.error}`);
  }
  let r = db.find("-clutch");
  assert.equal(r.hits.length, 0);
  assert.match(r.query.error ?? "", /Add a word or a filter/);
  r = db.find("");
  assert.ok(r.hits.length === 0 && r.query.error === null && r.query.tree === null);
  for (const q of ["NEAR(clutch play)", "clutch* play", "{text}: clutch", "clutch ^play", "c:lutch"])
    assert.equal(db.find(q).query.error, null, q);
  assert.equal(db.find("clutch* play").hits.length, 1);
  assert.equal(db.find("zyzzyva clutch").hits.length, 0, "a word in no line");
});

test("what search cannot find says so rather than listing everything", () => {
  const db = library();
  const v = db.vod("s");
  db.chat(v, 1, "bob", "😂 😂");
  db.chat(v, 2, "bob", "lol 😂 !!");
  const bob = { from: "bob" };
  for (const q of ["😂", "!!", '"😂"', "-😂", "from:bob 😂", "in:chat -😂", "😂 OR !!"])
    for (const filter of [{}, bob]) {
      const r = db.find(q, filter);
      assert.equal(r.hits.length, 0, q);
      assert.match(r.query.error ?? "", /can't find punctuation or most emoji/, q);
    }
  for (const q of ["lol 😂", '"lol" 😂', "lol !!"]) {
    const r = db.find(q, bob);
    assert.deepEqual([r.hits.length, r.query.error], [1, null], q);
  }
  // Nothing looked for yet: what the name alone lists.
  for (const q of ["", " ", "-", '""', "()"]) assert.equal(db.find(q, bob).hits.length, 2, q);
});

test("whatever is typed is searched for or refused with a message", () => {
  // Texts put together at random from the language's own pieces, whole and
  // half typed, as the app's own test makes them; the app's page too, whose
  // chips each take a filter out of the text (queryChips.ts).
  const pieces = [
    `nice|damn|the|a|é|İ|ガンダム|😂|🦅|!!|-|"|(|)|OR|AND|or|,|:|*|^|NEAR|{|+|'|;|%|in:chat|IN:Audio|in:x`,
    'from:|from:bob|from:"Some One"|from:a,b|FROM:Bob|after:1|before:"1:20"|after:x',
    "within:|within:5|within:0|within:2h|\0|\t|\u0085|\ufeff|\u0301|\u3000",
  ].flatMap((s) => s.split("|"));
  const db = library();
  const v = db.vod("bob");
  ["the nice 🦅 landed", "damn, é a", "a ガンダム the", "nice or damn"].forEach((text, i) => {
    db.say(v, i * 2, text);
    db.chat(v, i * 2, "Some One", text);
  });
  let seed = 1n;
  const next = (/** @type {number} */ n) => {
    seed = BigInt.asUintN(64, seed * 6364136223846793005n + 1442695040888963407n);
    return Number((seed >> 33n) % BigInt(n));
  };
  const text = () => {
    let text = "";
    for (let n = 1 + next(9); n > 0; n--) {
      text += pieces[next(pieces.length)];
      text += next(3) === 0 ? "" : " ";
    }
    return text;
  };
  let [found, refused] = [0, 0];
  for (let i = 0; i < 5000; i++) {
    const typed = text();
    const r = db.find(typed, { from: i % 4 === 0 ? text() : null });
    found += r.hits.length;
    refused += r.query.error === null ? 0 : 1;
    for (const chip of shows(r.query.tree) ? chipsOf(r.query.tree) : [])
      if (chip.kind === "filter") db.find(removeFilter(typed, chip.text));
  }
  assert.ok(
    found > 1000 && refused > 1000,
    `some are searched for and some refused: ${found} found, ${refused} refused`,
  );
});

test("a match as long as the window is found by either of its words", () => {
  for (const rarer of ["first", "last"]) {
    const db = library();
    const v = db.vod("s");
    // 20 s in all, though 1024.07 less 20 comes out a hair over 1004.07.
    db.say(v, 1004.07, "first");
    db.say(v, 1023.82, "last");
    for (let i = 0; i < 3; i++) db.say(v, 2000 + i * 60, rarer === "first" ? "last" : "first");
    const times = db.find('"first" "last"').hits.map((h) => h.time);
    assert.deepEqual(times, [1004.07], `"${rarer}" the rarer`);
  }
});

test("the filter's window is at most an hour too", () => {
  const db = library();
  const v = db.vod("s");
  db.say(v, 0, "a clutch play");
  db.say(v, 3000, "and another play");
  let r = db.find('"clutch" "another"', { within: MOST_WITHIN });
  assert.deepEqual([r.hits.length, r.query.error], [1, null]);
  r = db.find("clutch", { within: MOST_WITHIN + 1 });
  assert.equal(r.hits.length, 0);
  assert.equal(r.query.error, TOO_WIDE);
  assert.equal(db.find("clutch within:2h").query.error, TOO_WIDE);
});

test("a window of no time finds nothing", () => {
  const db = library();
  const v = db.vod("s");
  db.say(v, 0, "a clutch play");
  db.chat(v, 1, "bob", "clutch");
  assert.equal(db.find("clutch").hits.length, 2);
  for (const q of ["clutch within:0", '"clutch" "play" within:0s', "from:bob within:0", "in:chat clutch within:0:00"]) {
    const r = db.find(q);
    assert.deepEqual([r.hits.length, r.query.error, r.query.within], [0, null, 0], q);
  }
  const r = db.find("clutch", { within: 0 });
  assert.deepEqual([r.hits.length, r.query.error], [0, null], "the filter's");
  assert.equal(db.find("clutch within:20", { within: 0 }).hits.length, 2, "the typed one wins");
});

test("the rarest word is looked up", () => {
  const db = library();
  const v = db.vod("s");
  for (let i = 0; i < 20; i++) db.say(v, i * 30, i === 7 ? "the the zebra" : "the the the");
  assert.equal(db.find("the zeb").hits[0].time, 210.3);
});

// Words in every script against crates/core db/tests/search_scripts.rs.

test("words in every script are found as written", () => {
  const db = library();
  const v = db.vod("s");
  const said = ["오늘 한국어 방송.", "Τα ελληνικά μου.", "これ ガンダム です.", "the 🦅 landed.", "Le café ferme."];
  said.forEach((text, i) => {
    db.say(v, i * 10, text);
    db.chat(v, i * 10 + 5, "v", text);
  });
  const missed = [];
  for (const [query, at] of /** @type {const} */ ([
    ["한국어", 0],
    ["ελληνικά", 10],
    ["ガンダム", 20],
    ["🦅", 30],
    ["cafe", 40],
  ])) {
    // Each is the second word of its line, and chat wrote it 5 s in.
    for (const [speech, time, where] of /** @type {const} */ ([
      [true, at + 0.3, "speech"],
      [false, at + 5, "chat"],
    ])) {
      const hits = db.find(query, { speech, chat: !speech }).hits.map((h) => h.time);
      if (JSON.stringify(hits) !== JSON.stringify([time])) missed.push(`${query} in ${where}: ${JSON.stringify(hits)}`);
    }
  }
  assert.deepEqual(missed, []);
});
