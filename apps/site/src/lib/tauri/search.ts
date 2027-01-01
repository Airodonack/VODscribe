// The demo's search, ported from the app's (crates/core search.rs, with
// transcript.rs `find_phrase` and db.rs `highlight`) over the demo's
// transcripts and chat, and its query parsed by query.ts (a port of
// query.rs). search.test.mjs checks the phrase search against the Rust's
// cases (crates/core/tests/phrase-search.json) and `searchLibrary` against
// search.rs's own tests; a change to search.rs's semantics is made here too.
// Imports only query.ts, so Node can test it directly.

import {
  conjunctions,
  DEFAULT_WITHIN,
  emptyConjunction,
  filtered,
  lastIsPrefix,
  MOST_WITHIN,
  names,
  noInfo,
  parse,
  QueryError,
  queryInfo,
  terms,
  TOO_WIDE,
  type Conjunction,
  type Piece,
  type Query,
  type QueryInfo,
  wordsApart,
} from "./query.ts";

export { lastIsPrefix, terms };

/** A run of a search hit's text, marked if it's part of the match. */
export interface Part {
  text: string;
  hit: boolean;
}

/** Inclusive word-index ranges where `query` occurs; its last term matches as a prefix if `lastIsPrefix`. */
export function findPhrase(words: { terms: string[] }[], query: string[], lastIsPrefix = true): [number, number][] {
  const flat = words.flatMap((w, i) => w.terms.map((t) => [t, i] as const));
  const hits: [number, number][] = [];
  const n = query.length;
  for (let i = 0; i + n <= flat.length;) {
    const matched = query.every((q, j) =>
      j === n - 1 && lastIsPrefix ? flat[i + j][0].startsWith(q) : flat[i + j][0] === q,
    );
    if (matched) {
      hits.push([flat[i][1], flat[i + n - 1][1]]);
      i += n;
    } else i += 1;
  }
  return hits;
}

/** Text runs with the matched ranges marked; spaces stay out of the marks, as in the app. */
export function highlight(words: { text: string }[], ranges: [number, number][]): Part[] {
  const parts: Part[] = [];
  words.forEach((w, i) => {
    const hit = ranges.some(([a, b]) => i >= a && i <= b);
    const sep = i === 0 ? "" : " ";
    const last = parts.at(-1);
    if (last && last.hit === hit) last.text += sep + w.text;
    else if (last && hit) {
      last.text += sep;
      parts.push({ text: w.text, hit });
    } else parts.push({ text: sep + w.text, hit });
  });
  return parts;
}

// The search over the library (crates/core search.rs `Db::search`): each
// alternative of the query run against what was said and what chat wrote.
// What was said is one stream of timed words per VOD (its lines are only how
// it's shown); a match is one occurrence of every piece, each phrase
// contiguous in the stream, the first matched word's start to the last one's
// end within the window. Candidates are found through the pieces' rarest
// word, as the app does, so the same matches come out. A chat message is a
// unit of its own: all the pieces in one message, no window. Unquoted words
// are looked for as typed first, then apart from one another (`Fit`), in the
// words no match had, nor one a minus left out. What the app does only to be
// fast (the index's shortcuts, stopping early) isn't here: the demo's library
// is two VODs.

/** How many names `from:` suggests at most. */
const MOST_SUGGESTIONS = 8;

/** How many occurrences `tightest` tries at most for one first word. */
const MOST_TRIES = 10_000;

/** How many matches with their words apart are ranked at most: the
 *  library's first, where there are more. */
const MOST_APART = 2_000;

/** More words in a row than this that aren't the match's, inside a match
 *  over several lines, are shown as their first and last `ENDS_SHOWN`. */
const MOST_BETWEEN = 40;
const ENDS_SHOWN = 12;

/** Times are seconds as floats: a hair over the window is in it. */
const HAIR = 1e-9;

export interface SpeechWord {
  text: string;
  start: number;
  end: number;
  terms: string[];
}

export interface SpeechLine {
  /** Unique in the library, as in the app's. */
  id: number;
  start: number;
  end: number;
  words: SpeechWord[];
}

export interface ChatMessage {
  line: { id: number; time: number; author: string; color: string | null };
  /** Its text split on spaces, emotes by name. */
  words: { text: string; terms: string[] }[];
}

/** A VOD as the search reads it; the library's VODs come in its order. */
export interface LibraryVod {
  id: number;
  channel: string | null;
  lines: SpeechLine[];
  chat: ChatMessage[];
}

/** What a search looks through (desktop api.ts `SearchFilter`). Fields left out don't filter. */
export interface Filter {
  vodId?: number | null;
  speech?: boolean;
  chat?: boolean;
  within?: number | null;
  from?: string | null;
}

/** How a match has the query's words, the best first (desktop api.ts
 *  `Fit`): as typed; unquoted words apart, in the order typed; in any order;
 *  or further apart than `DEFAULT_WITHIN`. */
const FITS = ["exact", "in_order", "any_order", "far"] as const;
export type Fit = (typeof FITS)[number];

export interface Hit {
  vod_id: number;
  source: "speech" | "chat";
  id: number;
  time: number;
  end: number;
  lines: number;
  parts: Part[];
  fit: Fit;
  author: string | null;
  color: string | null;
}

export interface Results {
  hits: Hit[];
  truncated: boolean;
  /** Only the matches as typed: the words apart are still to look for. */
  more: boolean;
  /** Words apart were looked for till there were enough, not everywhere. */
  stopped: boolean;
  query: QueryInfo;
}

export interface AuthorSuggestion {
  name: string;
  streamer: boolean;
  messages: number;
}

/** A hit before it's shown: the lines it covers and which of their words are marked. */
interface Found {
  position: number;
  vodId: number;
  source: "speech" | "chat";
  time: number;
  end: number;
  lines: { id: number; words: { text: string }[] }[];
  /** `line:word`, the line counted from the hit's first. */
  marked: Set<string>;
  fit: Fit;
  author: string | null;
  color: string | null;
}

const foundKey = (f: Found) => `${f.source} ${f.vodId} ${f.lines[0].id} ${f.lines[f.lines.length - 1].id}`;

const better = (a: Fit, b: Fit) => FITS.indexOf(a) - FITS.indexOf(b);

/** `f`, which shows the same lines as `into`, made one with it: the better
 *  fit's words are the ones marked, both's if they fit alike. */
function join(into: Found, f: Found) {
  const by = better(f.fit, into.fit);
  if (by > 0) return;
  if (by < 0) Object.assign(into, f);
  else {
    into.time = Math.min(into.time, f.time);
    into.end = Math.max(into.end, f.end);
    f.marked.forEach((m) => into.marked.add(m));
  }
}

/** `words`, those numbered `marked` the match's, with each long stretch
 *  between two of them cut to its ends (`MOST_BETWEEN`), and where the
 *  marked ones are then. */
function shortened(words: { text: string }[], marked: number[]): [{ text: string }[], number[]] {
  const out: { text: string }[] = [];
  const marks: number[] = [];
  // The first word not in `out` yet.
  let from = 0;
  marked.forEach((m, i) => {
    if (i > 0 && m - marked[i - 1] - 1 > MOST_BETWEEN) {
      out.push(...words.slice(from, marked[i - 1] + ENDS_SHOWN + 1), { text: "…" });
      from = m - ENDS_SHOWN;
    }
    marks.push(out.length + m - from);
  });
  out.push(...words.slice(from));
  return [out, marks];
}

function intoHit(f: Found): Hit {
  let words: { text: string }[] = [];
  let marked: number[] = [];
  f.lines.forEach((line, l) =>
    line.words.forEach((w, i) => {
      if (f.marked.has(`${l}:${i}`)) marked.push(words.length);
      words.push(w);
    }),
  );
  if (f.lines.length > 1) [words, marked] = shortened(words, marked);
  return {
    vod_id: f.vodId,
    source: f.source,
    id: f.lines[0].id,
    time: f.time,
    end: f.end,
    lines: f.lines.length,
    parts: highlight(
      words,
      marked.map((m) => [m, m]),
    ),
    fit: f.fit,
    author: f.author,
    color: f.color,
  };
}

/** An occurrence of a piece: indices [from, to) into a window's places. */
type Range = [number, number];

const sameRanges = (a: Range[], b: Range[]) =>
  a.length === b.length && a.every((r, i) => r[0] === b[i][0] && r[1] === b[i][1]);

/** One occurrence per piece, and the time they span. */
interface Match {
  span: number;
  set: Range[];
}

/** The best match through a place, in the places around it. */
interface Best {
  fit: Fit;
  places: number[];
  set: Range[];
}

/** A match in what was said, and its words as `line:word`. */
interface Candidate {
  start: number;
  words: string[];
  found: Found;
  /** A minus is near it: not shown, nor its words in a looser match. */
  leftOut: boolean;
}

/** What one alternative finds. */
interface Ran {
  found: Found[];
  /** The words of the matches as typed that a minus left out, as `Stream.key`. */
  leftOut: string[];
  /** It stopped once there was more than asked for. */
  stopped: boolean;
}

/** A VOD's speech as one stream of terms (a word can have several: don't). */
class Stream {
  readonly term: string[] = [];
  readonly line: number[] = [];
  readonly word: number[] = [];
  readonly start: number[] = [];
  readonly end: number[] = [];
  /** The longest word, so a window's first place can be looked up by start. */
  readonly longest: number = 0;
  readonly vod: LibraryVod;
  readonly position: number;

  constructor(vod: LibraryVod, position: number) {
    this.vod = vod;
    this.position = position;
    let longest = 0;
    vod.lines.forEach((line, l) =>
      line.words.forEach((w, i) => {
        longest = Math.max(longest, w.end - w.start);
        for (const t of w.terms) {
          this.term.push(t);
          this.line.push(l);
          this.word.push(i);
          this.start.push(w.start);
          this.end.push(w.end);
        }
      }),
    );
    this.longest = longest;
  }

  /** The first place starting at or after `time` (the words are in time order). */
  private from(time: number): number {
    let lo = 0;
    let hi = this.start.length;
    while (lo < hi) {
      const mid = (lo + hi) >> 1;
      if (this.start[mid] < time) lo = mid + 1;
      else hi = mid;
    }
    return lo;
  }

  /** The places whose words overlap `lo..hi`, in order. */
  places(lo: number, hi: number): number[] {
    const out: number[] = [];
    for (let i = this.from(lo - this.longest); i < this.start.length && this.start[i] <= hi; i++)
      if (this.end[i] >= lo) out.push(i);
    return out;
  }

  /** Each occurrence of `piece` in `places`. */
  occurrences(places: number[], piece: Piece): Range[] {
    const n = piece.terms.length;
    const out: Range[] = [];
    for (let i = 0; i + n <= places.length; i++) {
      const found = piece.terms.every((q, j) => {
        const t = this.term[places[i + j]];
        return piece.prefix && j === n - 1 ? t.startsWith(q) : t === q;
      });
      if (found) out.push([i, i + n]);
    }
    return out;
  }

  span(places: number[], [a, b]: Range): [number, number] {
    return [this.start[places[a]], this.end[places[b - 1]]];
  }

  /** Whether any of `not` is in the window centred on `start..end`. */
  excluded(not: Piece[], start: number, end: number, within: number): boolean {
    const centre = (start + end) / 2;
    const places = this.places(centre - within / 2, centre + within / 2);
    return not.some((p) => this.occurrences(places, p).length > 0);
  }

  /** The best match through anchor place `a`, if any: every piece once, the
   *  span within the window. With `taken`, `c` has its words apart, and none
   *  of the match's is one of those. */
  match(a: number, c: Conjunction, within: number, taken: Set<string> | null): Candidate | null {
    if (taken?.has(this.key(a))) return null;
    const best = taken ? this.apart(a, c, within, taken) : this.best(a, c, within, "exact", null);
    if (!best) return null;
    const [start, end] = this.extent(best.places, best.set);
    const leftOut = c.not.length > 0 && this.excluded(c.not, start, end, within);
    return this.candidate(best, start, end, leftOut);
  }

  /** The best match of words apart: near each other in the order typed, else
   *  near each other in any, else the tightest in a wider window. */
  private apart(a: number, c: Conjunction, within: number, taken: Set<string>): Best | null {
    const near = Math.min(within, DEFAULT_WITHIN);
    return (
      this.best(a, c, near, "in_order", taken) ??
      this.best(a, c, near, "any_order", taken) ??
      (within > near ? this.best(a, c, within, "far", taken) : null)
    );
  }

  /** The tightest match through place `a` that fits as `fit` says. */
  private best(a: number, c: Conjunction, within: number, fit: Fit, taken: Set<string> | null): Best | null {
    const places = this.places(this.end[a] - within, this.start[a] + within);
    const at = places.indexOf(a);
    if (at < 0) return null;
    const free = ([x, y]: Range) => !taken || !places.slice(x, y).some((p) => taken.has(this.key(p)));
    const found = c.pieces.map((p) => this.occurrences(places, p).filter(free));
    const turns = c.pieces.map((p) => fit === "in_order" && p.follows);
    const best = this.through(places, found, turns, at, within);
    // (A phrase said over more than the window is still one; words apart keep to it.)
    if (!best || (fit !== "exact" && best.span > within + HAIR)) return null;
    return { fit, places, set: best.set };
  }

  /** A place's word, by its line's id. */
  private key(p: number): string {
    return `${this.vod.lines[this.line[p]].id}:${this.word[p]}`;
  }

  /** From the first of a set's words' start to the last one's end. */
  private extent(places: number[], set: Range[]): [number, number] {
    const spans = set.map((r) => this.span(places, r));
    return [Math.min(...spans.map((s) => s[0])), Math.max(...spans.map((s) => s[1]))];
  }

  /** The tightest set through the place numbered `at`: each piece's
   *  occurrence there, with the others around it. `turns`: the pieces to come
   *  after the one before them. */
  private through(places: number[], found: Range[][], turns: boolean[], at: number, within: number): Match | null {
    // Each piece, as the first of those that can change places with it: with
    // the same occurrences ("go go"), where none have to come in turn.
    const inTurn = turns.includes(true);
    const same = found.map((f, j) => (inTurn ? j : found.findIndex((g) => sameRanges(f, g))));
    let best: Match | null = null;
    for (const [k, occurrences] of found.entries()) {
      if (same[k] < k) continue;
      for (const fixed of occurrences.filter(([x, y]) => x <= at && at < y)) {
        const set = this.tightest(places, found, turns, same, k, fixed, within);
        if (set && (!best || set.span < best.span)) best = set;
      }
    }
    return best;
  }

  /** The occurrences, one per piece, with piece `k`'s `fixed`, spanning the
   *  least time; null if none fits in the window (search.rs `tightest`). */
  private tightest(
    places: number[],
    found: Range[][],
    turns: boolean[],
    same: number[],
    k: number,
    fixed: Range,
    within: number,
  ): Match | null {
    // Times are seconds as floats: a hair over the window is in it.
    const most = within + HAIR;
    const [fixedStart, fixedEnd] = this.span(places, fixed);
    // Whether lines overlap here, their words not in one order by time and by text.
    const mixed = places.some((p, i) => {
      const last = places[i - 1];
      return i > 0 && (this.start[p] < this.start[last] || this.end[p] < this.end[last]);
    });
    // (One that comes after another isn't the first, unless lines overlap.)
    const firsts = found
      .filter((_, j) => same[j] === j && (mixed || !turns[j]))
      .flat()
      .map((r) => this.span(places, r)[0])
      .filter((s) => s < fixedStart && s >= fixedEnd - most);
    firsts.push(fixedStart);
    // Whether piece `j` has to come somewhere before the fixed one.
    const before = (j: number) => j < k && turns.slice(j + 1, k + 1).every(Boolean);
    // Each piece's occurrences that share no word with the fixed one, with
    // their times, soonest-ending first.
    const byEnd = found.map((occurrences, j) =>
      occurrences
        .filter((r) => !this.share(places, fixed, r) && !(before(j) && r[1] > fixed[0]))
        .map((range) => {
          const [start, end] = this.span(places, range);
          return { start, end, range };
        })
        .sort((a, b) => a.end - b.end),
    );
    // Of pieces with the same occurrences, each takes one after the last
    // one's, in the order they're tried: any other way round is the same match.
    const alike = same.map((s, j) => same.reduce((last, t, i) => (i < j && i !== k && t === s ? i : last), -1));
    let best: Match | null = null;
    for (const first of firsts) {
      const chosen: (Range | null)[] = found.map(() => null);
      chosen[k] = fixed;
      const soonest: { end: number; set: Range[] | null } = { end: Infinity, set: null };
      const budget = { left: MOST_TRIES };
      const window = { start: first, end: first + most };
      // Whether another choice of an earlier piece's could let this one or a
      // later one end sooner: an occurrence was passed over for one chosen.
      const assign = (j: number, end: number): boolean => {
        if (j === byEnd.length) {
          if (soonest.set === null || end < soonest.end) {
            soonest.end = end;
            soonest.set = chosen.map((r) => r!);
          }
          return false;
        }
        if (chosen[j] !== null) return assign(j + 1, end);
        const alikes = alike[j] < 0 ? null : chosen[alike[j]];
        const from = turns[j] ? chosen[j - 1]![1] : 0;
        let passedOver = false;
        for (const t of byEnd[j]) {
          if (t.start < window.start) continue;
          if (t.range[0] < from) {
            // In turn, a later one before it leaves no more to come after it,
            // but where lines overlap.
            passedOver ||= mixed;
            continue;
          }
          if (alikes) {
            const upto = this.span(places, alikes)[1];
            if (t.end < upto || (t.end === upto && t.range[0] <= alikes[0])) continue;
          }
          const e = Math.max(end, t.end);
          // Sorted by their ends: none after this one ends any sooner, nor fits.
          if (t.end > window.end || (soonest.set !== null && e >= soonest.end) || budget.left === 0) break;
          budget.left--;
          if (chosen.some((r) => r !== null && this.share(places, r, t.range))) {
            passedOver = true;
            continue;
          }
          chosen[j] = t.range;
          const below = assign(j + 1, e);
          chosen[j] = null;
          // If none was, the rest had their soonest: with a later one here they end no sooner.
          if (!below) break;
          passedOver = true;
        }
        return passedOver;
      };
      assign(0, fixedEnd);
      if (soonest.set !== null) {
        const span = soonest.end - first;
        if (!best || span < best.span) best = { span, set: soonest.set };
      }
    }
    return best;
  }

  /** Whether occurrences `a` and `b` have a word in common. */
  private share(places: number[], a: Range, b: Range): boolean {
    for (let i = a[0]; i < a[1]; i++)
      for (let j = b[0]; j < b[1]; j++) {
        const [p, q] = [places[i], places[j]];
        if (this.line[p] === this.line[q] && this.word[p] === this.word[q]) return true;
      }
    return false;
  }

  /** The match a set of occurrences makes: the lines from its first word's to its last's, each piece's words marked. */
  private candidate({ fit, places, set }: Best, start: number, end: number, leftOut: boolean): Candidate {
    const matched = set.flatMap(([a, b]) => places.slice(a, b));
    const first = Math.min(...matched.map((p) => this.line[p]));
    const last = Math.max(...matched.map((p) => this.line[p]));
    const lines = this.vod.lines.slice(first, last + 1);
    return {
      start,
      leftOut,
      words: matched.map((p) => this.key(p)),
      found: {
        position: this.position,
        vodId: this.vod.id,
        source: "speech",
        time: start,
        end,
        lines,
        marked: new Set(matched.map((p) => `${this.line[p] - first}:${this.word[p]}`)),
        fit,
        author: null,
        color: null,
      },
    };
  }
}

/** Kept from `pending`: the best fit first, then the tightest, then the
 *  earliest, each match none of whose words is in one kept already, or left
 *  out for a minus; a match showing the same lines as one kept is marked in
 *  it (search.rs `keep`). */
function keep(pending: Candidate[], out: Found[]) {
  const span = (c: Candidate) => c.found.end - c.found.time;
  pending.sort((a, b) => better(a.found.fit, b.found.fit) || span(a) - span(b) || a.found.time - b.found.time);
  const words = new Set<string>();
  const hits = new Map<string, Found>();
  for (const c of pending) {
    if (c.words.some((w) => words.has(w))) continue;
    c.words.forEach((w) => words.add(w));
    if (c.leftOut) continue;
    const key = foundKey(c.found);
    const hit = hits.get(key);
    if (hit) join(hit, c.found);
    else {
      hits.set(key, c.found);
      out.push(c.found);
    }
  }
}

/** One hit for each stretch of lines in `found`, in the order they came. */
function merge(found: Found[]): Found[] {
  const at = new Map<string, Found>();
  for (const f of found) {
    const m = at.get(foundKey(f));
    if (m) join(m, f);
    else at.set(foundKey(f), f);
  }
  return [...at.values()];
}

/** Whether each piece can have words of its own in a message (its ranges as
 *  `findPhrase` gives them; "go go" is two), those `turns` says after the
 *  piece's before them. */
function eachHasOne(found: [number, number][][], turns: boolean[]): boolean {
  let tries = MOST_TRIES;
  const chosen: [number, number][] = [];
  const from = (j: number): boolean =>
    j === found.length ||
    found[j].some((r) => {
      if (turns[j] && r[0] <= chosen[j - 1][1]) return false;
      if (tries === 0) return false;
      tries--;
      if (chosen.some((c) => r[0] <= c[1] && c[0] <= r[1])) return false;
      chosen.push(r);
      const rest = from(j + 1);
      chosen.pop();
      return rest;
    });
  return from(0);
}

/** How a message has pieces that are words apart, if each has its own there. */
function apartIn(found: [number, number][][], pieces: Piece[]): Fit | null {
  const has = (inTurn: boolean) =>
    eachHasOne(
      found,
      pieces.map((p) => inTurn && p.follows),
    );
  return has(true) ? "in_order" : has(false) ? "any_order" : null;
}

/** A line's first word's start to its last word's end. */
function lineSpan(line: SpeechLine): [number, number] {
  return line.words.length > 0 ? [line.words[0].start, line.words[line.words.length - 1].end] : [line.start, line.end];
}

/** The library as a search reads it, with what's worked out once per library. */
class Library {
  readonly streams: Stream[];
  /** For each term, how many lines have it, as the app's index counts them. */
  readonly lineCounts = new Map<string, number>();
  readonly vods: LibraryVod[];

  constructor(vods: LibraryVod[]) {
    this.vods = vods;
    this.streams = vods.map((v, i) => new Stream(v, i));
    for (const v of vods)
      for (const line of v.lines)
        for (const t of new Set(line.words.flatMap((w) => w.terms)))
          this.lineCounts.set(t, (this.lineCounts.get(t) ?? 0) + 1);
  }

  /** The VODs `vodId` and `from` (channels, any case) allow, as streams. */
  vodsOf(vodId: number | null, from: string[]): Stream[] {
    const names = from.map((n) => n.toLowerCase());
    return this.streams.filter(
      (s) =>
        (vodId === null || s.vod.id === vodId) &&
        (names.length === 0 || (s.vod.channel !== null && names.includes(s.vod.channel.toLowerCase()))),
    );
  }

  /** The word to look up first: the pieces' rarest whole word (the one being
   *  typed only if it's the only word); null if a whole word is in no line. */
  anchor(pieces: Piece[]): { term: string; prefix: boolean } | null {
    const words = pieces.flatMap((p) => p.terms.slice(0, p.terms.length - (p.prefix ? 1 : 0)));
    if (words.length === 0) return { term: pieces[0].terms[pieces[0].terms.length - 1], prefix: true };
    let best: { lines: number; term: string } | null = null;
    for (const term of words) {
      const lines = this.lineCounts.get(term) ?? 0;
      if (lines === 0) return null;
      if (!best || lines < best.lines) best = { lines, term };
    }
    return { term: best!.term, prefix: false };
  }

  /** What was said that matches `c`; with `taken`, `c`'s words apart, in none
   *  of those words (`Stream.match`). */
  speech(c: Conjunction, vodId: number | null, within: number, limit: number, taken: Set<string> | null): Ran {
    const streams = this.vodsOf(vodId, c.from);
    const leftOut: string[] = [];
    const ran = (found: Found[]) => ({ found, leftOut, stopped: found.length > limit });
    if (c.pieces.length === 0) return ran(this.listSpeech(c, streams, within, limit));
    const anchor = this.anchor(c.pieces);
    if (!anchor) return ran([]);
    const [after, before] = [c.after ?? -Infinity, c.before ?? Infinity];
    const out: Found[] = [];
    for (const stream of streams) {
      const pending: Candidate[] = [];
      stream.term.forEach((t, a) => {
        if (anchor.prefix ? !t.startsWith(anchor.term) : t !== anchor.term) return;
        const candidate = stream.match(a, c, within, taken);
        if (!candidate) return;
        if (candidate.leftOut && !taken) leftOut.push(...candidate.words);
        else if (candidate.start >= after && candidate.start < before) pending.push(candidate);
      });
      keep(pending, out);
      if (out.length > limit) break;
    }
    return ran(out);
  }

  /** Speech with no pieces to find (`from:x`, `after:1h -word`): each line passing the filters. */
  private listSpeech(c: Conjunction, streams: Stream[], within: number, limit: number): Found[] {
    const [after, before] = [c.after ?? -Infinity, c.before ?? Infinity];
    const out: Found[] = [];
    for (const stream of streams)
      for (const line of stream.vod.lines) {
        if (!(line.start >= after && line.start < before)) continue;
        const [time, end] = lineSpan(line);
        if (c.not.length > 0 && stream.excluded(c.not, time, end, within)) continue;
        out.push({
          position: stream.position,
          vodId: stream.vod.id,
          source: "speech",
          time,
          end,
          lines: [line],
          marked: new Set(),
          fit: "exact",
          author: null,
          color: null,
        });
        if (out.length > limit) return out;
      }
    return out;
  }

  /** What chat wrote that matches `c`: every piece in one message, none of
   *  the exclusions; `from:` by the message's author, in any case. With
   *  `apart`, `c` has its words apart, each a word of its own. */
  chat(c: Conjunction, vodId: number | null, limit: number, apart: boolean): Found[] {
    const [after, before] = [c.after ?? -Infinity, c.before ?? Infinity];
    const names = c.from.map((n) => n.toLowerCase());
    const out: Found[] = [];
    for (const stream of this.vodsOf(vodId, [])) {
      for (const { line, words } of stream.vod.chat) {
        if (!(line.time >= after && line.time < before)) continue;
        if (names.length > 0 && !names.includes(line.author.toLowerCase())) continue;
        const found = c.pieces.map((p) => findPhrase(words, p.terms, p.prefix));
        if (found.some((ranges) => ranges.length === 0)) continue;
        if (c.not.some((p) => findPhrase(words, p.terms, false).length > 0)) continue;
        const fit = apart ? apartIn(found, c.pieces) : "exact";
        if (!fit) continue;
        const marked = new Set<string>();
        for (const [a, b] of found.flat()) for (let w = a; w <= b; w++) marked.add(`0:${w}`);
        out.push({
          position: stream.position,
          vodId: stream.vod.id,
          source: "chat",
          time: line.time,
          end: line.time,
          lines: [{ id: line.id, words }],
          marked,
          fit,
          author: line.author,
          color: line.color,
        });
        if (out.length > limit) return out;
      }
    }
    return out;
  }
}

const libraries = new WeakMap<LibraryVod[], Library>();

function libraryOf(vods: LibraryVod[]): Library {
  let lib = libraries.get(vods);
  if (!lib) {
    lib = new Library(vods);
    libraries.set(vods, lib);
  }
  return lib;
}

/** Searches `vods` (in library order) for `query` as the app does
 *  (search.rs `Db::search`): the filter's VOD, sources, window and who are
 *  defaults the typed text overrides. At most `limit` hits, by their fit, then
 *  VOD, then time. `exact`: only the matches as typed, and `more` if there's
 *  room under them for the words apart, still to look for (`Db::search_exact`). */
export function searchLibrary(
  vods: LibraryVod[],
  query: string,
  filter: Filter,
  limit: number,
  exact = false,
): Results {
  const none = (info: QueryInfo): Results => ({ hits: [], truncated: false, more: false, stopped: false, query: info });
  if (filter.within != null && filter.within > MOST_WITHIN) return none(noInfo(TOO_WIDE));
  let parsed: Query;
  try {
    parsed = parse(query);
  } catch (e) {
    if (e instanceof QueryError) return none(noInfo(e.message));
    throw e;
  }
  const info = queryInfo(parsed);
  let alternatives: Conjunction[];
  try {
    alternatives = conjunctions(parsed);
  } catch (e) {
    if (e instanceof QueryError) return none({ ...info, error: e.message });
    throw e;
  }
  // What was typed can't be looked for: not all that the filters pass, as if it weren't there.
  if (parsed.wordless && alternatives.every((c) => c.pieces.length === 0))
    return none({ ...info, error: "Search can't find punctuation or most emoji: add a word, or take them out." });
  const within = parsed.within ?? filter.within ?? DEFAULT_WITHIN;
  // The filter's names, as `from:` takes them: "a, b" is either.
  const from = names(filter.from ?? "");
  // Nothing typed but a name in the filter: what `from:` typed alone lists.
  if (parsed.tree === null && from.length > 0) alternatives.push(emptyConjunction());
  const lib = libraryOf(vods);
  const vodId = filter.vodId ?? null;
  // The filter's who, for an alternative that doesn't name its own.
  const withWho = (c: Conjunction) => (c.from.length === 0 ? { ...c, from } : c);
  /** `c`'s matches in the sources asked for; with `taken`, its words apart. */
  const run = (typed: Conjunction, limit: number, taken: Set<string> | null): Ran => {
    const c = withWho(typed);
    const speech = c.sources ? c.sources.audio : filter.speech !== false;
    const chat = c.sources ? c.sources.chat : filter.chat !== false;
    const said = speech ? lib.speech(c, vodId, within, limit, taken) : { found: [], leftOut: [], stopped: false };
    const written = chat ? lib.chat(c, vodId, limit, taken !== null) : [];
    return {
      found: [...said.found, ...written],
      leftOut: said.leftOut,
      stopped: said.stopped || written.length > limit,
    };
  };
  // Exclusions alone have nothing to leave things out of.
  const looking = alternatives.map((c) => c.pieces.length > 0 || filtered(withWho(c)));
  if (!looking.includes(true) && alternatives.some((c) => c.not.length > 0))
    info.error = "Add a word or a filter: a minus only leaves things out.";
  // No text fits in a window of no time.
  if (within <= 0) return none(info);
  const typed = alternatives.map((c, i) => (looking[i] ? run(c, limit, null) : null));
  // One hit per stretch of lines, across alternatives too.
  let merged = merge(typed.flatMap((r) => r?.found ?? []));
  // The words apart, if there's room under the exact matches: each
  // alternative with unquoted words side by side, and its number.
  const apart =
    merged.length > limit
      ? []
      : [...wordsApart(parsed).entries()].filter(([i, c]) => c.pieces.length > alternatives[i].pieces.length);
  let stopped = false;
  if (!exact && apart.length > 0) {
    // The words the exact ones have, as `Stream.key`.
    const spoken = merged.filter((f) => f.source === "speech");
    const words = spoken.flatMap((f) =>
      [...f.marked].map((m) => {
        const [l, w] = m.split(":");
        return `${f.lines[Number(l)].id}:${w}`;
      }),
    );
    for (const [i, c] of apart) {
      const taken = new Set([...words, ...(typed[i]?.leftOut ?? [])]);
      const ran = run(c, Math.max(limit, MOST_APART), taken);
      merged.push(...ran.found);
      stopped ||= ran.stopped;
    }
    merged = merge(merged);
  }
  merged.sort((a, b) => better(a.fit, b.fit) || a.position - b.position || b.vodId - a.vodId || a.time - b.time);
  return {
    hits: merged.slice(0, limit).map(intoHit),
    truncated: merged.length > limit,
    more: exact && apart.length > 0,
    stopped,
    query: info,
  };
}

/** Names `from:` could mean, starting with `prefix` in any case: the
 *  channels first, then chatters with the most messages (in VOD `vodId`, if
 *  given), at most `MOST_SUGGESTIONS` (search.rs `author_suggestions`). */
export function authorSuggestions(vods: LibraryVod[], prefix: string, vodId: number | null): AuthorSuggestion[] {
  const want = prefix.trim().toLowerCase();
  const fits = (name: string) => name.toLowerCase().startsWith(want);
  const mine = vods.filter((v) => vodId === null || v.id === vodId);
  const out: AuthorSuggestion[] = [];
  const index = (name: string) => out.findIndex((s) => s.name.toLowerCase() === name.toLowerCase());
  const channels = [...new Set(mine.flatMap((v) => (v.channel !== null && fits(v.channel) ? [v.channel] : [])))];
  for (const name of channels.sort((a, b) => cmp(a.toLowerCase(), b.toLowerCase())).slice(0, MOST_SUGGESTIONS))
    if (index(name) < 0) out.push({ name, streamer: true, messages: 0 });
  const counts = new Map<string, { name: string; messages: number }>();
  for (const v of mine)
    for (const { line } of v.chat)
      if (fits(line.author)) {
        const key = line.author.toLowerCase();
        const seen = counts.get(key) ?? { name: line.author, messages: 0 };
        seen.messages++;
        counts.set(key, seen);
      }
  const chatters = [...counts.values()]
    .sort((a, b) => b.messages - a.messages || cmp(a.name.toLowerCase(), b.name.toLowerCase()))
    .slice(0, MOST_SUGGESTIONS);
  for (const { name, messages } of chatters) {
    const i = index(name);
    if (i >= 0) out[i].messages = messages;
    else if (out.length < MOST_SUGGESTIONS) out.push({ name, streamer: false, messages });
  }
  return out;
}

/** Strings compared as SQLite compares them: by code unit, not by locale. */
const cmp = (a: string, b: string) => (a < b ? -1 : a > b ? 1 : 0);
