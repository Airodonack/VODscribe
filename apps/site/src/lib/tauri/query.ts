// The search box's language for the demo: a port of the app's parser
// (crates/core query.rs), which says what the language is. Keep the two
// together: a change there is made here too, and query.test.mjs runs
// query.rs's tests against this file (same cases, same trees), so
// `node --test apps/site/src/lib/tauri/query.test.mjs` catches a drift.
// Its one import is the tokenizer's table, so Node can test it directly.

import { FOLDS, SEPARATORS } from "./unicode61.ts";

/** How far apart a match's pieces may be when `within:` isn't typed, in seconds. */
export const DEFAULT_WITHIN = 20;

/** The widest window, typed or the filter's: an hour, as in the app. */
export const MOST_WITHIN = 3600;

/** What's said of a window over `MOST_WITHIN`. */
export const TOO_WIDE = "within: is at most 1h.";

/** More alternatives than this is refused rather than run one by one. */
const MOST_ALTERNATIVES = 64;

/** More words and phrases than this to find together are refused. */
const MOST_PIECES = 1000;

/** Brackets inside each other deeper than this are refused. */
export const MOST_BRACKETS = 32;

export type Key = "from" | "in" | "within" | "after" | "before";

/** The parsed query, as the page shows its grouping (desktop api.ts `QueryNode`). */
export type Node =
  | { kind: "or"; items: Node[] }
  | { kind: "and"; items: Node[] }
  | { kind: "phrase"; text: string; strict: boolean; prefix: boolean }
  | { kind: "not"; item: Node }
  | { kind: "filter"; key: Key; value: string };

export interface Sources {
  audio: boolean;
  chat: boolean;
}

/** A phrase to find: its words folded as the index folds them. */
export interface Piece {
  terms: string[];
  /** The last term matches as the start of a word. */
  prefix: boolean;
  /** The next word of the same unquoted words as the piece before it (`wordsApart`). */
  follows: boolean;
}

/** One alternative of a query: everything in it must hold together. */
export interface Conjunction {
  pieces: Piece[];
  /** Phrases that mustn't be in the window around a match (in chat: in the message). */
  not: Piece[];
  /** Who: any of these names (a channel's VODs, or a chatter's messages). */
  from: string[];
  /** Typed `in:`, which takes the place of the filter's sources. */
  sources: Sources | null;
  after: number | null;
  before: number | null;
}

export interface Query {
  /** Null for a query with nothing in it. */
  tree: Node | null;
  /** The window, if typed: the last `within:` anywhere in the query. */
  within: number | null;
  /** Something typed is no word to the index (`terms`), as punctuation and
   *  most emoji aren't: it's left out of the tree. */
  wordless: boolean;
}

/** What the typed text set (desktop api.ts `SearchQuery`). */
export interface QueryInfo {
  tree: Node | null;
  within: number | null;
  /** Every name `from:` gives, each once, separated by ", " (one with a
   *  comma in quotes), as the From whom control takes them. */
  from: string | null;
  sources: Sources | null;
  after: number | null;
  before: number | null;
  error: string | null;
}

/** A query that can't be run: the message says what to fix. */
export class QueryError extends Error {}

/** The terms the search index makes of `text`, as the app's `terms`
 *  (crates/core transcript.rs): SQLite's `unicode61 remove_diacritics 2`
 *  tokenizer, character by character, so lowercase, accents off Latin
 *  letters, and every other script as written. */
export function terms(text: string): string[] {
  const out: string[] = [];
  let term = "";
  for (const c of text) {
    const f = fold(c);
    if (f !== null) term += f;
    else if (term !== "") {
      out.push(term);
      term = "";
    }
  }
  if (term !== "") out.push(term);
  return out;
}

/** What a character is in a word ("" where it's left out, a combining
 *  accent), or null where it parts words. */
function fold(c: string): string | null {
  const n = c.codePointAt(0)!;
  if (n < 0x80) return /[0-9A-Za-z]/.test(c) ? c.toLowerCase() : null;
  const s = startingAtOrBefore(SEPARATORS, 2, n);
  if (s >= 0 && n <= SEPARATORS[s + 1]) return null;
  const r = startingAtOrBefore(FOLDS, 5, n);
  if (r < 0 || n > FOLDS[r + 1] || (n - FOLDS[r]) % FOLDS[r + 2] !== 0) return c;
  const becomes = FOLDS[r + 3] + ((n - FOLDS[r]) / FOLDS[r + 2]) * FOLDS[r + 4];
  return becomes === 0 ? "" : String.fromCodePoint(becomes);
}

/** Where in `table`, entries of `size` numbers in order of their first,
 *  the last entry whose first is `n` or less starts; -1 for none. */
function startingAtOrBefore(table: readonly number[], size: number, n: number): number {
  let lo = 0;
  let hi = table.length / size;
  while (lo < hi) {
    const mid = (lo + hi) >> 1;
    if (table[mid * size] <= n) lo = mid + 1;
    else hi = mid;
  }
  return (lo - 1) * size;
}

/** Whether a search's last term matches as a prefix: once it's two characters
 *  or more, as in the app (crates/core transcript.rs `last_is_prefix`). */
export function lastIsPrefix(query: string[]): boolean {
  return [...(query.at(-1) ?? "")].length >= 2;
}

function keyOf(name: string): Key | null {
  const k = name.toLowerCase();
  return k === "from" || k === "in" || k === "within" || k === "after" || k === "before" ? k : null;
}

export function emptyConjunction(): Conjunction {
  return { pieces: [], not: [], from: [], sources: null, after: null, before: null };
}

/** Whether a typed filter narrows it, so that with no pieces it still lists what passes. */
export function filtered(c: Conjunction): boolean {
  return c.from.length > 0 || c.sources !== null || c.after !== null || c.before !== null;
}

const maxOf = (a: number | null, b: number | null) => (a !== null && b !== null ? Math.max(a, b) : (a ?? b));
const minOf = (a: number | null, b: number | null) => (a !== null && b !== null ? Math.min(a, b) : (a ?? b));

function both(a: Conjunction, b: Conjunction): Conjunction {
  return {
    pieces: [...a.pieces, ...b.pieces],
    not: [...a.not, ...b.not],
    from: [...a.from, ...b.from],
    sources:
      a.sources && b.sources
        ? { audio: a.sources.audio || b.sources.audio, chat: a.sources.chat || b.sources.chat }
        : (a.sources ?? b.sources),
    // Both hold: the later start and the earlier end.
    after: maxOf(a.after, b.after),
    before: minOf(a.before, b.before),
  };
}

/** The filters that apply to the whole query (not inside an OR or brackets). */
export function topFilters(query: Query): [Key, string][] {
  const t = query.tree;
  const items = t === null ? [] : t.kind === "and" ? t.items : [t];
  return items.flatMap((n) => (n.kind === "filter" && n.value !== "" ? [[n.key, n.value] as [Key, string]] : []));
}

/** The query as alternatives, each run on its own: `(a OR b) c` is `a c` and
 *  `b c`. Every phrase is one piece, unquoted ones too. */
export function conjunctions(query: Query): Conjunction[] {
  return query.tree ? alternatives(query.tree, false) : [];
}

/** The same alternatives, in the same order, with the unquoted words each a
 *  piece of its own, to be found apart from one another. */
export function wordsApart(query: Query): Conjunction[] {
  return query.tree ? alternatives(query.tree, true) : [];
}

export function queryInfo(query: Query): QueryInfo {
  const info: QueryInfo = { ...noInfo(), tree: query.tree, within: query.within };
  // Every name `from:` gives shows, as any of them is searched for; times
  // typed twice all hold, so the latest start and the earliest end show.
  const from: string[] = [];
  for (const [key, value] of topFilters(query)) {
    if (key === "from") {
      for (const name of names(value)) {
        if (!from.some((n) => sameAscii(n, name))) from.push(name);
      }
    } else if (key === "in") {
      const s = sources(value);
      const was = info.sources ?? { audio: false, chat: false };
      info.sources = { audio: was.audio || s.audio, chat: was.chat || s.chat };
    } else if (key === "after") info.after = maxOf(info.after, seconds(value));
    else if (key === "before") info.before = minOf(info.before, seconds(value));
  }
  // As the From whom control takes them: a name with a comma in quotes.
  const shown = (n: string) => (n.includes(",") ? `"${n}"` : n);
  info.from = from.length > 0 ? from.map(shown).join(", ") : null;
  return info;
}

/** Rust's `eq_ignore_ascii_case`: only A-Z and a-z fold. */
const sameAscii = (a: string, b: string) => {
  const fold = (s: string) => s.replace(/[A-Z]/g, (c) => c.toLowerCase());
  return fold(a) === fold(b);
};

export function noInfo(error: string | null = null): QueryInfo {
  return { tree: null, within: null, from: null, sources: null, after: null, before: null, error };
}

/** `apart`: unquoted words a piece each (`wordsApart`). */
function alternatives(node: Node, apart: boolean): Conjunction[] {
  switch (node.kind) {
    case "phrase":
      return [
        {
          ...emptyConjunction(),
          pieces: apart && !node.strict ? eachWord(node.text, node.prefix) : [piece(node.text, node.prefix)],
        },
      ];
    case "not":
      // The parser only negates phrases.
      if (node.item.kind !== "phrase") throw new Error("the parser only negates phrases");
      return [{ ...emptyConjunction(), not: [piece(node.item.text, false)] }];
    case "filter":
      return [filter(node.key, node.value)];
    case "or": {
      const out: Conjunction[] = [];
      for (const item of node.items) {
        out.push(...alternatives(item, apart));
        if (out.length > MOST_ALTERNATIVES) throw new QueryError(tooMany());
      }
      return out;
    }
    case "and": {
      let out = [emptyConjunction()];
      for (const item of node.items) {
        const next = alternatives(item, apart);
        if (out.length * next.length > MOST_ALTERNATIVES) throw new QueryError(tooMany());
        out = out.flatMap((a) => next.map((b) => both(a, b)));
        if (out.some((c) => c.pieces.length > MOST_PIECES))
          throw new QueryError("This search has more than 1,000 words and phrases to find together; use fewer.");
      }
      return out;
    }
  }
}

const tooMany = () => `This search has more than ${MOST_ALTERNATIVES} alternatives; use fewer ORs.`;

function piece(text: string, prefix: boolean): Piece {
  return { terms: terms(text), prefix, follows: false };
}

/** A piece for each word of `text` as typed: one the index has as several
 *  terms ("don't") stays whole. */
function eachWord(text: string, prefix: boolean): Piece[] {
  const pieces = text
    .split(" ")
    .map((w) => piece(w, false))
    .filter((p) => p.terms.length > 0)
    .map((p, i) => ({ ...p, follows: i > 0 }));
  // The word being typed is the last.
  if (pieces.length > 0) pieces[pieces.length - 1].prefix = prefix;
  return pieces;
}

function filter(key: Key, value: string): Conjunction {
  const c = emptyConjunction();
  // Still being typed: nothing yet.
  if (value === "") return c;
  const time = () => {
    const s = seconds(value);
    if (s === null)
      throw new QueryError(`${key}: takes a time into the VOD, such as ${key}:1:20:00, ${key}:90m or ${key}:2h.`);
    return s;
  };
  if (key === "from") c.from.push(...names(value));
  else if (key === "in") c.sources = sources(value);
  else if (key === "after") c.after = time();
  else if (key === "before") c.before = time();
  // within: is global, read by `parse`.
  return c;
}

/** The names in a `from:` value (`tokens`), or in the filter's From whom:
 *  one, or several separated by commas, any of them in quotes; a comma
 *  inside quotes is the name's. Quotes that aren't round a whole name are
 *  the name's own: `5'10" Joe`, `"Weird Al" Yankovic`. */
export function names(value: string): string[] {
  const out: string[] = [];
  let name = "";
  let quoted = false;
  const add = () => {
    const n = trim(unquoted(trim(name)));
    if (n !== "") out.push(n);
    name = "";
  };
  for (const c of value) {
    if (c === "," && !quoted) {
      add();
      continue;
    }
    if (c === '"' && (quoted || trim(name) === "")) quoted = !quoted;
    name += c;
  }
  add();
  return out;
}

/** `name` without the quotes round it, or the one before it if the other
 *  isn't typed yet. */
const unquoted = (name: string) => name.replace(/^"([^"]*)"?$/, "$1");

function sources(value: string): Sources {
  const v = value.toLowerCase();
  if (v === "chat") return { audio: false, chat: true };
  if (v === "audio") return { audio: true, chat: false };
  throw new QueryError(`in: is in:audio or in:chat, not in:${value}.`);
}

/** Seconds from `1:20:00`, `20:00`, `90`, `90s`, `2m`, `1h` or `1h30m`; a bare number is seconds. */
export function seconds(input: string): number | null {
  const text = trim(input).toLowerCase();
  if (text === "") return null;
  const finite = (n: number) => (Number.isFinite(n) ? n : null);
  if (text.includes(":")) {
    const parts = text.split(":").map(number);
    if (parts.some((p) => p === null) || parts.length > 3) return null;
    return finite((parts as number[]).reduce((acc, p) => acc * 60 + p, 0));
  }
  const n = number(text);
  if (n !== null) return n;
  // Numbers each followed by a unit, larger units first: 1h30m.
  let total = 0;
  let rest = text;
  let lastUnit = Infinity;
  while (rest !== "") {
    const digits = rest.match(/^[0-9.]*/)![0].length;
    const n = number(rest.slice(0, digits));
    if (n === null) return null;
    rest = rest.slice(digits);
    const size = ({ h: 3600, m: 60, s: 1 } as Record<string, number>)[rest[0]];
    if (size === undefined || size >= lastUnit) return null;
    lastUnit = size;
    total += n * size;
    rest = rest.slice(1);
  }
  return finite(total);
}

function number(text: string): number | null {
  if (!/^[0-9.]+$/.test(text)) return null;
  const n = Number(text);
  return Number.isFinite(n) ? n : null;
}

type Token =
  | { t: "open" }
  | { t: "close" }
  | { t: "or" }
  | { t: "and" }
  | { t: "word"; text: string }
  | { t: "quoted"; text: string }
  | { t: "notWord"; text: string }
  | { t: "notQuoted"; text: string }
  | { t: "filter"; key: Key; value: string };

/** Rust's `char::is_whitespace`: JavaScript's \s takes U+FEFF for a space, and not U+0085. */
const isSpace = (c: string) => /\p{White_Space}/u.test(c);
/** Rust's `trim`, by the same spaces. */
const trim = (s: string) => s.replace(/^\p{White_Space}+|\p{White_Space}+$/gu, "");
/** Characters that end a word: brackets and quotes stand on their own. */
const endsWord = (c: string) => isSpace(c) || c === "(" || c === ")" || c === '"';

/** The text up to the closing quote, from `at.i` just past the opening one;
 *  `at.i` ends past the closing one. */
function quotedAt(chars: string[], at: { i: number }): string {
  const start = at.i;
  while (at.i < chars.length && chars[at.i] !== '"') at.i++;
  if (at.i === chars.length) throw new QueryError("A quote isn't closed: add the other \".");
  const s = chars.slice(start, at.i).join("");
  at.i++;
  return s;
}

/** A `from:` value, from `at.i` just past the colon: one name, or several
 *  separated by commas (`from:a,b`), each bare or in quotes for one with a
 *  space or a comma (`from:a,"Some One"`). The value is a name alone as
 *  itself; several, or one with a comma, as typed, quotes and all, which
 *  `names` reads. */
function fromValue(chars: string[], at: { i: number }): string {
  const start = at.i;
  const found: string[] = [];
  for (;;) {
    if (chars[at.i] === '"') {
      at.i++;
      found.push(quotedAt(chars, at));
    } else {
      const from = at.i;
      while (at.i < chars.length && !endsWord(chars[at.i]) && chars[at.i] !== ",") at.i++;
      found.push(chars.slice(from, at.i).join(""));
    }
    if (chars[at.i] !== ",") break;
    at.i++;
  }
  return found.length === 1 && !found[0].includes(",") ? found[0] : chars.slice(start, at.i).join("");
}

function tokens(text: string): Token[] {
  const chars = Array.from(text);
  const out: Token[] = [];
  let i = 0;
  // `i` is just past the opening quote.
  const quoted = () => {
    const at = { i };
    const s = quotedAt(chars, at);
    i = at.i;
    return s;
  };
  const word = () => {
    const start = i;
    while (i < chars.length && !endsWord(chars[i])) i++;
    return chars.slice(start, i).join("");
  };
  while (i < chars.length) {
    const c = chars[i];
    if (isSpace(c)) i++;
    else if (c === "(") {
      out.push({ t: "open" });
      i++;
    } else if (c === ")") {
      out.push({ t: "close" });
      i++;
    } else if (c === '"') {
      i++;
      out.push({ t: "quoted", text: quoted() });
    } else if (c === "-") {
      i++;
      const next = chars[i];
      if (next === '"') {
        i++;
        out.push({ t: "notQuoted", text: quoted() });
      } else if (next === "(") {
        throw new QueryError("A minus goes before a word or a quoted phrase, not brackets.");
      } else if (next !== undefined && !endsWord(next)) {
        const w = word();
        const colon = w.indexOf(":");
        if (colon >= 0 && keyOf(w.slice(0, colon)) !== null)
          throw new QueryError(`A minus goes before a word or a quoted phrase, not a filter (${w}).`);
        out.push({ t: "notWord", text: w });
      }
      // A dash on its own is punctuation.
    } else {
      const w = word();
      const colon = w.indexOf(":");
      const key = colon >= 0 ? keyOf(w.slice(0, colon)) : null;
      if (w === "OR") out.push({ t: "or" });
      else if (w === "AND") out.push({ t: "and" });
      else if (key !== null) {
        let value = w.slice(colon + 1);
        if (key === "from") {
          // Read again from the colon, as the names it lists.
          const at = { i: i - Array.from(value).length };
          value = fromValue(chars, at);
          i = at.i;
        } else if (value === "" && chars[i] === '"') {
          // A quoted value: within:"2m".
          i++;
          value = quoted();
        }
        out.push({ t: "filter", key, value });
      } else out.push({ t: "word", text: w });
    }
  }
  return out;
}

class Parser {
  at = 0;
  /** How many brackets are open where it's reading. */
  depth = 0;
  /** `Query.wordless`, of what's read so far. */
  wordless = false;
  readonly tokens: Token[];
  constructor(tokens: Token[]) {
    this.tokens = tokens;
  }

  peek(): Token | undefined {
    return this.tokens[this.at];
  }

  is(t: Token["t"]): boolean {
    return this.peek()?.t === t;
  }

  /** Whether `text` has a word to find; noted if it's something else. */
  hasWords(text: string): boolean {
    const has = terms(text).length > 0;
    if (!has && trim(text) !== "") this.wordless = true;
    return has;
  }

  /** An OR or AND with nothing on one side (while typing `a OR`) is left out. */
  skipOperators() {
    while (this.is("or") || this.is("and")) this.at++;
  }

  /** Pieces side by side, up to a closing bracket or the end: the implicit AND. */
  sequence(): Node | null {
    const items: Node[] = [];
    for (;;) {
      this.skipOperators();
      if (this.peek() === undefined || this.is("close")) break;
      const n = this.or();
      if (n) items.push(n);
    }
    return andOf(items);
  }

  or(): Node | null {
    const first = this.and();
    const items = first ? [first] : [];
    while (this.is("or")) {
      this.skipOperators();
      const n = this.and();
      if (n) items.push(n);
    }
    return orOf(items);
  }

  and(): Node | null {
    const first = this.atom();
    const items = first ? [first] : [];
    while (this.is("and")) {
      this.at++;
      // `a AND OR b`: the OR is the one meant.
      if (this.is("or")) break;
      const n = this.atom();
      if (n) items.push(n);
    }
    return andOf(items);
  }

  atom(): Node | null {
    const token = this.peek();
    // Nothing to read: an OR or AND is the last thing typed, or the last
    // inside brackets, whose end is `sequence`'s.
    if (token === undefined || token.t === "close") return null;
    this.at++;
    switch (token.t) {
      case "word": {
        // Words run on into one phrase until something else comes.
        const words = [token.text];
        for (let next = this.peek(); next?.t === "word"; next = this.peek()) {
          words.push(next.text);
          this.at++;
        }
        const text = words.join(" ");
        // The phrase the query ends with is the one being typed.
        const prefix = this.at === this.tokens.length && lastIsPrefix(terms(text));
        return this.hasWords(text) ? { kind: "phrase", text, strict: false, prefix } : null;
      }
      case "quoted":
        return this.hasWords(token.text)
          ? { kind: "phrase", text: trim(token.text), strict: true, prefix: false }
          : null;
      case "notWord":
      case "notQuoted":
        if (!this.hasWords(token.text)) return null;
        return {
          kind: "not",
          item:
            token.t === "notWord"
              ? { kind: "phrase", text: token.text, strict: false, prefix: false }
              : { kind: "phrase", text: trim(token.text), strict: true, prefix: false },
        };
      case "filter":
        return { kind: "filter", key: token.key, value: token.value };
      case "open": {
        if (this.depth === MOST_BRACKETS)
          throw new QueryError(`More than ${MOST_BRACKETS} brackets inside each other: take some out.`);
        this.depth++;
        const inside = this.sequence();
        this.depth--;
        if (!this.is("close")) throw new QueryError("A bracket isn't closed: add a ).");
        this.at++;
        return inside;
      }
      case "or":
      case "and":
        return null;
    }
  }
}

/** Items with any of the same kind inside merged into them; null for none. */
function groupOf(kind: "and" | "or", items: Node[]): Node | null {
  const out = items.flatMap((n) => (n.kind === kind ? n.items : [n]));
  if (out.length === 0) return null;
  return out.length === 1 ? out[0] : { kind, items: out };
}
const andOf = (items: Node[]) => groupOf("and", items);
const orOf = (items: Node[]) => groupOf("or", items);

/** The query typed into the search box, parsed; throws a `QueryError` saying what to fix. */
export function parse(text: string): Query {
  const parser = new Parser(tokens(text));
  const tree = parser.sequence();
  if (parser.is("close")) throw new QueryError("A bracket is closed that wasn't opened: take out a ).");
  const query: Query = { tree, within: null, wordless: parser.wordless };
  // Each filter's value checked, and the window read: the last `within:` typed.
  let error: string | null = null;
  const visit = (node: Node) => {
    if (node.kind === "filter" && node.value !== "") {
      if (node.key === "within") {
        const s = seconds(node.value);
        // No time, within:0, is a window too: the search finds nothing in it.
        if (s === null) error = "within: takes a length of time, such as within:20s, 2m or 1h.";
        else if (s > MOST_WITHIN) error = TOO_WIDE;
        else query.within = s;
      } else {
        try {
          filter(node.key, node.value);
        } catch (e) {
          if (!(e instanceof QueryError)) throw e;
          error = e.message;
        }
      }
    } else if (node.kind === "or" || node.kind === "and") node.items.forEach(visit);
    else if (node.kind === "not") visit(node.item);
  };
  if (tree) visit(tree);
  if (error !== null) throw new QueryError(error);
  return query;
}

/** Back to text that parses to the same tree (query.rs `Display for Node`). */
export function show(node: Node): string {
  const inner = (n: Node) => (n.kind === "or" || n.kind === "and" ? `(${show(n)})` : show(n));
  const loose = (n: Node) => n.kind === "phrase" && !n.strict;
  switch (node.kind) {
    case "or":
      return node.items.map(inner).join(" OR ");
    case "and":
      return node.items
        .map((item, i) => (i === 0 ? "" : loose(node.items[i - 1]) && loose(item) ? " AND " : " ") + inner(item))
        .join("");
    case "phrase":
      return node.strict ? `"${node.text}"` : node.text;
    case "not":
      return `-${show(node.item)}`;
    case "filter":
      // A list of names (`fromValue`) has its own quotes.
      return (isSpace(node.value) || /[()]/.test(node.value)) && !node.value.includes('"')
        ? `${node.key}:"${node.value}"`
        : `${node.key}:${node.value}`;
  }
}
