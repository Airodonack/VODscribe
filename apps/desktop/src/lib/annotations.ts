// The annotations file: what a VOD's transcript, chapters, highlights, cast
// and activity look like when they come from outside the app, as one JSON
// per VOD. The app imports it from a file or a URL; the website's per-VOD
// page fetches it. The chat comes as a second file beside it, in the shape
// the app's chat already uses (ChatMessage), so a page is usable before the
// chat arrives. Nothing in here says where a file was made: `produced.build`
// is an opaque id for telling runs apart.

/** The file's `format` field; `version` counts breaking changes to the shape. */
export const ANNOTATIONS_FORMAT = "vodscribe-annotations";
export const ANNOTATIONS_VERSION = 1;

export type AnnotationsSource = {
  platform: "twitch" | "youtube" | "kick" | string;
  /** The platform's own id, as the app stores it (Twitch "v2906977264"). */
  id: string;
  channel: string;
  title: string;
  /** Seconds. */
  duration: number;
  /** When the VOD started (its time 0), ISO 8601, when known: the app keeps it as the VOD's `started_at` if nothing better says. */
  recorded_at: string | null;
};

export type AnnotatedWord = { text: string; start: number; end: number };

export type AnnotatedSegment = {
  id: number;
  start: number;
  end: number;
  text: string;
  words: AnnotatedWord[];
  /** A cast member's `name`, when the text makes the speaker plain. */
  speaker?: string;
};

export type Chapter = {
  start: number;
  title: string;
  /** What the chapter is about, as one emoji (a game, cooking, a drive…), shown as given beside its title. */
  icon?: string;
};

/**
 * The kinds of highlight there are, each with the one emoji it shows as (in
 * the app's pane and on its timeline, and on the website's VOD page). The
 * kind's word is what a file carries; the emoji is only how it's drawn, so a
 * file may carry a kind not listed here: it shows as `UNKNOWN_GLYPH` and keeps
 * its word. All are old enough to draw on every system.
 */
export const HIGHLIGHT_GLYPHS = {
  funny: "😂",
  hype: "🔥",
  drama: "🍿",
  wholesome: "💛",
  clutch: "🎯",
  fail: "💀",
  scary: "👻",
  rage: "😡",
  sad: "😢",
  cringe: "😬",
  lore: "📜",
  chat: "💬",
  music: "🎵",
  milestone: "🏆",
  /** A moment worth seeing rather than hearing: a play, a face, a scene. */
  visual: "👀",
} as const;

/** What a highlight of a kind not in `HIGHLIGHT_GLYPHS` shows as. */
export const UNKNOWN_GLYPH = "⭐";

/** A highlight's kind: one of `HIGHLIGHT_GLYPHS`', or another a newer file brings. */
export type HighlightKind = keyof typeof HIGHLIGHT_GLYPHS | string;

/** The emoji a highlight of `kind` shows as, its word in any case. */
export function highlightGlyph(kind: string | null | undefined): string {
  const key = kind?.trim().toLowerCase() ?? "";
  return Object.prototype.hasOwnProperty.call(HIGHLIGHT_GLYPHS, key)
    ? HIGHLIGHT_GLYPHS[key as keyof typeof HIGHLIGHT_GLYPHS]
    : UNKNOWN_GLYPH;
}

export type Highlight = {
  start: number;
  end: number;
  title: string;
  kind: HighlightKind;
  why: string;
  /** Who is in it: cast members' `name`s, or their aliases. */
  cast?: string[];
};

export type CastRole = "streamer" | "friend" | "chatter" | "in-game character" | "other" | string;

/** The sites a cast member's account can be on. */
export const ACCOUNT_PLATFORMS = ["twitch", "kick", "youtube"] as const;

/**
 * Where a cast member streams: the site, and their login there (Twitch's and
 * Kick's channel name; YouTube's "@handle" or channel id). Never a picture's
 * address: pictures are asked for when shown (accounts.ts).
 */
export type Account = { platform: (typeof ACCOUNT_PLATFORMS)[number]; login: string };

export type CastMember = {
  name: string;
  aliases: string[];
  role: CastRole;
  /** The streamer behind a character, by their public name, when it isn't `name`. */
  player?: string;
  account?: Account;
  /** The id of their streamer card (the player's, for a character), when there is one: streamers.ts. */
  streamer?: string;
};

/** A video on a site: the platform, and its own id there (Twitch's "v2906990586"). */
export type Video = { platform: Account["platform"]; id: string };

/**
 * Another streamer's VOD that ran alongside this one: whose (`player`, by
 * their public name, and `account`), which video, when it started (`start`,
 * ISO 8601) and how long it is (`duration`, seconds). A moment `t` seconds
 * into this VOD is `source.recorded_at + t - start` seconds into it (povs.ts).
 */
export type Pov = { player: string; account: Account; video: Video; start: string; duration: number };

export type ActivityKind = "game" | "just chatting" | "event" | "break" | string;

export type Activity = { start: number; end: number; kind: ActivityKind; name?: string };

export type Annotations = {
  format: typeof ANNOTATIONS_FORMAT;
  version: number;
  source: AnnotationsSource;
  produced: { at: string; build: string; models?: Record<string, string> };
  transcript: { segments: AnnotatedSegment[]; corrected: number };
  chapters: Chapter[];
  highlights: Highlight[];
  cast: CastMember[];
  activity: Activity[];
  /** Other points of view, when the file has them. */
  povs?: Pov[];
  /**
   * What the VOD is part of, by the ids streamer cards name their sections by
   * ("nopixel": an event, a server, a game): a card shows a section only in a
   * VOD that names it (streamers.ts). Ids as `cardId` takes them.
   */
  contexts?: string[];
};

/**
 * The most a file may bring, as crates/core annotations.rs has them: well
 * past what the longest VOD's annotations have, short of what would hold
 * the app up. `MAX_TEXT` is any one text's length in characters.
 */
export const LIMITS = {
  segments: 200_000,
  words: 2_000,
  chapters: 2_000,
  highlights: 5_000,
  cast: 1_000,
  /** A cast member's other names, and the people a highlight names. */
  names: 100,
  activity: 10_000,
  povs: 1_000,
  contexts: 100,
  text: 10_000,
  /** A chat file's messages, and one message's parts. */
  messages: 2_000_000,
  parts: 1_000,
} as const;

/** `n` as it's written out: "200,000". */
export const count = (n: number) => n.toLocaleString("en-US");

const listLength = (value: unknown) => (Array.isArray(value) ? value.length : 0);

/** Whether `s` is longer than `LIMITS.text` characters (not UTF-16 units, as crates/core counts them). */
function longText(s: string): boolean {
  if (s.length <= LIMITS.text) return false;
  let n = 0;
  for (const _ of s) if (++n > LIMITS.text) return true;
  return false;
}

/** Whether any text in `value` (a key or a string, at any depth) is longer than `LIMITS.text` characters. */
export function hasLongText(value: unknown): boolean {
  const left: unknown[] = [value];
  while (left.length) {
    const v = left.pop();
    if (typeof v === "string") {
      if (longText(v)) return true;
    } else if (Array.isArray(v)) {
      // One at a time: a spread of a long list overflows the call's arguments.
      for (const item of v) left.push(item);
    } else if (typeof v === "object" && v !== null)
      for (const [k, item] of Object.entries(v)) {
        if (longText(k)) return true;
        left.push(item);
      }
  }
  return false;
}

/**
 * Throws, with a message for the user, if annotations file `v` brings more
 * than the app takes (`LIMITS`). crates/core annotations.rs `within_limits`
 * is the same rule.
 */
function withinLimits(v: Record<string, unknown>) {
  const tooBig = (what: string): never => {
    throw new Error(`This annotations file is too big: ${what}.`);
  };
  const segments = (v.transcript as Record<string, unknown> | undefined)?.segments;
  const lists: [unknown, number, string][] = [
    [segments, LIMITS.segments, "lines"],
    [v.chapters, LIMITS.chapters, "chapters"],
    [v.highlights, LIMITS.highlights, "highlights"],
    [v.cast, LIMITS.cast, "people in its cast"],
    [v.activity, LIMITS.activity, "stretches of activity"],
    [v.povs, LIMITS.povs, "other points of view"],
    [v.contexts, LIMITS.contexts, "contexts"],
  ];
  for (const [list, max, what] of lists) if (listLength(list) > max) tooBig(`it has more than ${count(max)} ${what}`);
  const nested: [unknown, string, number, string][] = [
    [segments, "words", LIMITS.words, "a line has more than {} words"],
    [v.highlights, "cast", LIMITS.names, "a highlight names more than {} people"],
    [v.cast, "aliases", LIMITS.names, "a cast member has more than {} other names"],
  ];
  for (const [list, inner, max, what] of nested)
    if (Array.isArray(list) && list.some((item) => listLength((item as Record<string, unknown> | null)?.[inner]) > max))
      tooBig(what.replace("{}", count(max)));
  if (hasLongText(v)) tooBig(`a text in it is longer than ${count(LIMITS.text)} characters`);
}

/**
 * Reads a parsed JSON value as an annotations file, checking the shape the
 * app relies on; the message of the error it throws is for the user.
 */
export function parseAnnotations(value: unknown): Annotations {
  const bad = (what: string): never => {
    throw new Error(`This isn't a VODscribe annotations file: ${what}.`);
  };
  if (typeof value !== "object" || value === null) bad("not an object");
  const v = value as Record<string, unknown>;
  // A field missing or null is said as none, as the app says it.
  if (v.format == null) bad("it has no format");
  if (v.format !== ANNOTATIONS_FORMAT) bad(`its format is ${JSON.stringify(v.format)}`);
  if (v.version == null) bad("it has no version");
  if (v.version !== ANNOTATIONS_VERSION) bad(`version ${JSON.stringify(v.version)} isn't ${ANNOTATIONS_VERSION}`);
  withinLimits(v);
  const source = (v.source ?? {}) as Record<string, unknown>;
  if (typeof source.platform !== "string" || typeof source.id !== "string") bad("no source platform and id");
  if (typeof source.duration !== "number") bad("no duration");
  for (const key of ["channel", "title", "recorded_at"])
    if (source[key] != null && typeof source[key] !== "string") bad(`its ${key} isn't a text`);
  const transcript = v.transcript as Record<string, unknown> | undefined;
  if (!transcript || !Array.isArray(transcript.segments)) bad("no transcript segments");
  for (const key of ["chapters", "highlights", "cast", "activity"]) if (!Array.isArray(v[key])) bad(`no ${key} list`);
  // A highlight's cast may be left out, but what's there is a list of names (as the app's import reads it).
  for (const h of v.highlights as { cast?: unknown }[])
    if (h?.cast !== undefined && !(Array.isArray(h.cast) && h.cast.every((n) => typeof n === "string")))
      bad("a highlight's cast isn't a list of names");
  // What the file may leave out is filled in as crates/core annotations.rs fills it in (its
  // `#[serde(default)]`s are the rule): a segment's words, a highlight's why and cast, a cast member's aliases.
  const segments = (transcript!.segments as Record<string, unknown>[]).map((g) =>
    typeof g !== "object" || g === null ? g : { ...g, words: g.words ?? [] },
  );
  const highlights = (v.highlights as Record<string, unknown>[]).map((h) =>
    typeof h !== "object" || h === null ? h : { ...h, why: h.why ?? "", cast: h.cast ?? [] },
  );
  // A chapter's icon that isn't one emoji is left out, rather than the file refused.
  const chapters = (v.chapters as Record<string, unknown>[]).map((c) => {
    if (typeof c !== "object" || c === null || !("icon" in c)) return c;
    const { icon, ...rest } = c;
    const one = oneEmoji(icon);
    return one ? { ...rest, icon: one } : rest;
  });
  // A cast member's player that isn't a name, or account on a site not listed
  // or with a login that can't be one, is left out rather than the file refused.
  const cast = (v.cast as Record<string, unknown>[]).map((m) => {
    if (typeof m !== "object" || m === null) return m;
    const { player, account, streamer, ...rest } = m;
    const name = typeof player === "string" ? player.trim() : "";
    const tied = readAccount(account);
    const card = cardId(streamer);
    return {
      ...rest,
      aliases: rest.aliases ?? [],
      ...(name ? { player: name } : {}),
      ...(tied ? { account: tied } : {}),
      ...(card ? { streamer: card } : {}),
    };
  });
  // What the page can't show one of these without, as the app's import can't read it without.
  const each = (list: unknown[], what: string, texts: string[], numbers: string[]) => {
    for (const one of list as (Record<string, unknown> | null)[]) {
      const missing =
        texts.find((key) => typeof one?.[key] !== "string") ?? numbers.find((key) => typeof one?.[key] !== "number");
      if (missing) bad(`${what} has no ${missing}`);
    }
  };
  each(segments, "a line", ["text"], ["start", "end"]);
  for (const line of segments) each(line!.words as unknown[], "a word", ["text"], ["start", "end"]);
  each(chapters, "a chapter", ["title"], ["start"]);
  each(highlights, "a highlight", ["title", "kind"], ["start", "end"]);
  each(cast, "a cast member", ["name", "role"], []);
  each(v.activity as unknown[], "an activity", ["kind"], ["start", "end"]);
  // Other points of view may be left out, and one that can't be read is, rather than the file refused.
  const povs = Array.isArray(v.povs) ? v.povs.map(readPov).filter((p): p is Pov => p !== null) : [];
  // So may its contexts, and one that isn't an id is.
  const contexts = Array.isArray(v.contexts)
    ? [...new Set(v.contexts.map(cardId).filter((c): c is string => c !== null))]
    : [];
  return { ...v, transcript: { ...transcript, segments }, chapters, highlights, cast, povs, contexts } as Annotations;
}

/**
 * `value` as a streamer card's id or a context's: lowercase letters, digits,
 * `_` and `-`, a letter or digit first, at most 64; trimmed; null for
 * anything else. It names a file on the file host. crates/core
 * annotations.rs `card_id` is the same rule.
 */
export function cardId(value: unknown): string | null {
  if (typeof value !== "string") return null;
  const id = value.trim();
  return /^[a-z0-9][a-z0-9_-]{0,63}$/.test(id) ? id : null;
}

/**
 * `value` as another point of view: a player's name, an account `readAccount`
 * takes, a video on a listed platform with an id of letters, digits and `_-`,
 * a start that reads as a time and a length that is one; trimmed; null for
 * anything else. crates/core annotations.rs `Pov::read` is the same rule.
 */
export function readPov(value: unknown): Pov | null {
  if (typeof value !== "object" || value === null) return null;
  const { player, account, video, start, duration } = value as Record<string, unknown>;
  const tied = readAccount(account);
  if (typeof player !== "string" || !player.trim() || !tied) return null;
  if (typeof video !== "object" || video === null) return null;
  const { platform, id } = video as Record<string, unknown>;
  if (typeof platform !== "string" || typeof id !== "string") return null;
  const site = platform.trim().toLowerCase();
  if (!(ACCOUNT_PLATFORMS as readonly string[]).includes(site) || !/^[A-Za-z0-9_-]+$/.test(id.trim())) return null;
  if (typeof start !== "string" || !RFC3339.test(start.trim()) || Number.isNaN(Date.parse(start.trim()))) return null;
  if (typeof duration !== "number" || !Number.isFinite(duration) || duration <= 0) return null;
  return {
    player: player.trim(),
    account: tied,
    video: { platform: site as Account["platform"], id: id.trim() },
    start: start.trim(),
    duration,
  };
}

/** A time as crates/core chat.rs `parse_time` reads one: "2026-10-21T18:57:20Z", with seconds' fraction or an offset. */
const RFC3339 = /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(\.\d+)?(Z|[+-]\d{2}:\d{2})$/;

/**
 * `value` as crates/core `Db::set_start_if_unknown` keeps a file's time: in
 * UTC to the nearest second ("2026-10-14T18:00:06Z"); null for a time with no
 * zone (no telling when it was) or none at all.
 */
export function utcSecond(value: string | null | undefined): string | null {
  const time = value?.trim() ?? "";
  const ms = RFC3339.test(time) ? Date.parse(time) : NaN;
  if (Number.isNaN(ms)) return null;
  return new Date(Math.round(ms / 1000) * 1000).toISOString().replace(".000Z", "Z");
}

/**
 * `value` as a cast member's account: a listed platform and a login of
 * letters, digits and `_.-`, not only dots (which a path would read as
 * itself or its parent), a YouTube handle with its "@" first; trimmed; null
 * for anything else. crates/core annotations.rs `Account::read` is the same
 * rule.
 */
export function readAccount(value: unknown): Account | null {
  if (typeof value !== "object" || value === null) return null;
  const { platform, login } = value as Record<string, unknown>;
  if (typeof platform !== "string" || typeof login !== "string") return null;
  const site = platform.trim().toLowerCase();
  const name = login.trim();
  if (!(ACCOUNT_PLATFORMS as readonly string[]).includes(site)) return null;
  if (!(site === "youtube" ? /^@?[A-Za-z0-9_.-]+$/ : /^[A-Za-z0-9_.-]+$/).test(name)) return null;
  if (/^@?\.+$/.test(name)) return null;
  return { platform: site as Account["platform"], login: name };
}

/**
 * `value` as a chapter's icon: one emoji (a single character as the reader
 * sees it, of no letter or digit and not plain ASCII), trimmed; null for
 * anything else. crates/core annotations.rs `one_emoji` is the same rule.
 */
export function oneEmoji(value: unknown): string | null {
  if (typeof value !== "string") return null;
  const s = value.trim();
  if (!s || /^[ -~]*$/.test(s) || /[\p{L}\p{N}\p{Cc}\p{Z}]/u.test(s)) return null;
  const graphemes = [...new Intl.Segmenter(undefined, { granularity: "grapheme" }).segment(s)];
  return graphemes.length === 1 ? s : null;
}
