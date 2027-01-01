// Stands in for @tauri-apps/api/core in the demo (vite.config.ts). Commands
// the demo can answer go to the backend; the rest only work in the app, and
// their controls are grayed out (apps/desktop/src/lib/demo.ts).

import * as backend from "./backend";
import { storedId } from "./annotated";
import { annotated } from "./annotations";
import type { Mark as PageMark, SearchFilter } from "desktop/lib/api.ts";
import { changed, movedTo } from "desktop/lib/markSources.ts";
import { cardId } from "desktop/lib/annotations.ts";

type Args = Record<string, unknown>;

const layer = (id: string, name: string, color: string, terms: string[], visible: boolean) => ({
  id,
  name,
  color,
  terms: terms.map((text) => ({ text, emote: null })),
  visible,
  channel: null,
});
let timeline = {
  layers: [
    layer("laughter", "Laughter", "#f59e0b", ["KEKW", "LUL", "OMEGALUL", "LMAO", "LOL", "ICANT"], true),
    layer("hype", "Hype", "#ec4899", ["Pog", "PogChamp", "POGGERS", "PogU", "W"], false),
    layer("clip", "Clip it", "#ef4444", ["clip", "clipped", "clip it"], false),
  ],
  events: [] as string[],
  marks: { user: true, imported: true },
};

type Mark = {
  id: number;
  vod_id: number;
  kind: string;
  start: number;
  text: string | null;
  end?: number | null;
  category?: string | null;
  note?: string | null;
  icon?: string | null;
  source?: string;
};
let marks: Mark[] = [];
let lastMark = 0;

// A VOD page's chapters and highlights are its marks, as an import of its
// annotations makes them in the app (list_marks): there from the first time
// they're asked for, and changed for this visit only, as the visitor's own are.
const seeded = new Set<number>();
/** The open VOD's, as its file has them. */
let inFile: Mark[] = [];
function seedMarks(vodId: number) {
  const open = annotated();
  if (open?.vod.id !== vodId || seeded.has(vodId)) return;
  seeded.add(vodId);
  const before = marks.length;
  const from = { vod_id: vodId, source: "annotations" };
  for (const c of open.chapters)
    marks.push({ ...from, id: ++lastMark, kind: "chapter", start: c.start, text: c.title, icon: c.icon ?? null });
  for (const h of open.highlights)
    marks.push({
      ...from,
      id: ++lastMark,
      kind: "highlight",
      start: h.start,
      text: h.title,
      end: h.end,
      category: h.kind,
      note: h.why,
      // As the app's import keeps it: names trimmed, blanks left out, none at all left out.
      ...(h.cast?.some((n) => n.trim()) ? { cast: h.cast.map((n) => n.trim()).filter(Boolean) } : {}),
    });
  inFile = marks.slice(before).map((m) => ({ ...m }));
}

/** The chapters and highlights the file of VOD `vodId`, the one open, came with, whatever the visitor
 *  moves, renames or adds after: what its review judges (review.svelte.ts). */
export function marksInFile(vodId: number): PageMark[] {
  seedMarks(vodId);
  return inFile.filter((m) => m.vod_id === vodId) as PageMark[];
}

const commands: Record<string, (args: Args) => unknown> = {
  setup_status: () => ({
    yt_dlp: true,
    yt_dlp_managed: true,
    ffmpeg: true,
    ffmpeg_managed: true,
    model: true,
    js_runtime: true,
    js_runtime_managed: true,
    can_install_tools: true,
    // model::CPU_MODEL.total_bytes() in crates/core; setup isn't shown in the demo.
    model_bytes: 949_807_475,
    running: false,
  }),
  list_vods: () => backend.listVods(),
  library_order: async () => (await backend.listVods()).map((v) => ({ kind: "vod", id: v.id })),
  reorder_library: ({ items }) =>
    backend.reorder((items as { kind: string; id: number }[]).filter((i) => i.kind === "vod").map((i) => i.id)),
  search: ({ query, filter, exact }) => backend.search(query as string, (filter ?? {}) as SearchFilter, exact === true),
  author_suggestions: ({ prefix, vodId }) =>
    backend.authorSuggestions(prefix as string, (vodId as number | null) ?? null),
  transcript: ({ vodId, from, to }) =>
    backend.transcript(vodId as number, from as number | undefined, to as number | null | undefined),
  transcript_stretches: ({ vodId }) => backend.transcriptStretches(vodId as number),
  thumbnail: async ({ name }) => (await fetch(`/demo/thumbs/${encodeURIComponent(name as string)}`)).arrayBuffer(),
  get_settings: () => ({ device: "cpu" }),
  settings_set_aside: () => null,
  not_started: () => [],
  erase_outcome: () => null,
  // The page's small choices (the app keeps them in its data folder: crates/core
  // choices.rs), in this browser's storage, as the page kept them before.
  kept_choices: () => {
    const kept: Record<string, string> = {};
    try {
      for (let i = 0; i < localStorage.length; i++) {
        const key = localStorage.key(i);
        const value = key?.startsWith("vodscribe.") ? localStorage.getItem(key) : null;
        if (key && value !== null) kept[key] = value;
      }
    } catch {
      // No storage here (a private window): nothing remembered.
    }
    return kept;
  },
  keep_choice: ({ key, value }) => {
    try {
      localStorage.setItem(key as string, value as string);
    } catch {
      // Not remembered this time.
    }
  },
  self_updatable: () => true,
  updates_from: () => null,
  chat_overview: ({ vodId, duration, bins }) =>
    backend.chatOverview(vodId as number, duration as number, bins as number),
  chat_windows: ({ vodId, ranges, cap }) =>
    backend.chatWindows(vodId as number, ranges as [number, number][], cap as number),
  chat_emotes: ({ vodId }) => backend.chatEmotes(vodId as number),
  // 7TV, BTTV and FFZ emotes: none here, as the demo shows emotes by name.
  chat_word_emotes: () => [],
  chat_matches: ({ vodId, terms }) => backend.chatMatches(vodId as number, terms as string[][]),
  // The layers a new library starts with (crates/core layers.rs `defaults`), changed for this visit only.
  get_timeline: () => timeline,
  layers_set_aside: () => null,
  set_timeline: ({ timeline: next }) => void (timeline = next as typeof timeline),
  // Clips are made in the app only; marks on the timeline last this visit.
  list_clips: () => [],
  forget_gone_clips: () => {},
  // The transcript is beside the player here: no captions over it.
  captions: () => [],
  list_marks: ({ vodId }) => {
    seedMarks(vodId as number);
    // In time order, as the app gives them.
    return marks.filter((m) => m.vod_id === vodId).sort((a, b) => a.start - b.start || a.id - b.id);
  },
  // The cast's pictures come from the app's own server, unless the build names another.
  avatar_base: () => __AVATAR_BASE__,
  // A VOD page's cast, activity, other points of view and contexts, as the app keeps them from an import; none in the demo.
  vod_annotations: ({ vodId }) => {
    const open = annotated();
    return open && open.vod.id === vodId
      ? { cast: open.cast, activity: open.activity, povs: open.povs, contexts: open.contexts }
      : null;
  },
  // Streamer cards, from where the app has them; none to be had (offline, or the host's
  // answer without CORS headers) is none, and the card shows what the VOD knows.
  streamer_card: ({ id }) => {
    const card = cardId(id);
    return card ? jsonAt(`${CARDS}/streamers/${card}.json`) : null;
  },
  streamer_index: () => jsonAt(`${CARDS}/streamers.json`),
  add_mark: ({ vodId, time, kind, text }) => {
    const mark = {
      id: ++lastMark,
      vod_id: vodId as number,
      kind: (kind as string | undefined) ?? "cut",
      start: time as number,
      text: (text as string | null | undefined) ?? null,
    };
    marks.push(mark);
    return mark;
  },
  // An imported mark changed is the visitor's, as the app keeps it (crates/core db.rs `move_mark`).
  move_mark: ({ id, time }) => {
    const mark = marks.find((m) => m.id === id);
    if (mark) Object.assign(mark, movedTo(mark, time as number));
  },
  set_mark_text: ({ id, text }) => {
    const mark = marks.find((m) => m.id === id);
    if (mark) Object.assign(mark, changed(mark, { text: text as string | null }));
  },
  delete_mark: ({ id }) => void (marks = marks.filter((m) => m.id !== id)),
  cancel_mark: ({ id }) => void (marks = marks.filter((m) => m.id !== id)),
  // Edits are made in the app only.
  list_edits: () => [],
  // Waveforms made from each VOD's audio (scripts/export-demo.py --peaks).
  // A VOD opened from its annotations has the demo's waveform when it's one
  // of the demo's VODs, else the one published beside its annotations file
  // if there is one. None where there's no file: the timeline is flat.
  peaks: async ({ id }) => {
    const open = annotated();
    if (!open) return peaksAt(`/demo/${id}.peaks`);
    const { platform, platform_id } = open.vod;
    const same = (v: { platform: string; platform_id: string }) =>
      v.platform === platform && storedId(v.platform, v.platform_id) === storedId(platform, platform_id);
    const demo = (await backend.demoVods().catch(() => [])).find(same);
    if (demo) return peaksAt(`/demo/${demo.id}.peaks`);
    return open.peaks ? peaksAt(open.peaks) : new ArrayBuffer(0);
  },
};

/** Where streamer cards are published: the app's file host (crates/core annotations.rs `BASE_URL`). */
const CARDS = "https://dl.vodscribe.com";

/** The JSON at `url`, or null when it's missing or can't be fetched or read. */
async function jsonAt(url: string): Promise<unknown> {
  try {
    const res = await fetch(url);
    return res.ok ? await res.json() : null;
  } catch {
    return null;
  }
}

/** The waveform file at `url`, or none when it's missing or can't be fetched. */
async function peaksAt(url: string): Promise<ArrayBuffer> {
  try {
    const res = await fetch(url);
    // (A missing file can come back as the site's page.)
    const html = res.headers.get("content-type")?.startsWith("text/html");
    return res.ok && !html ? await res.arrayBuffer() : new ArrayBuffer(0);
  } catch {
    // Unreachable, or a host's answer without CORS headers.
    return new ArrayBuffer(0);
  }
}

export async function invoke<T>(cmd: string, args: Args = {}): Promise<T> {
  const command = commands[cmd];
  if (!command) throw "That only works in the app. Download VODscribe to try it.";
  return (await command(args)) as T;
}
