// What of a VOD is transcribed, and what is asked to be (crates/core
// stretches.rs, read with `transcript_stretches`): for the transcript's rows
// where there are no lines yet (Transcript.svelte), Transcribe the rest, how
// much a row says is transcribed (VodRow.svelte), and where a site VOD's
// waveform has no levels yet (Scrubber.svelte).

import type { EditStretches, Status, Stretch, Vod, api } from "./api";

/** A request's status in words, as a VOD's row and the transcript's rows say it; none for done or nothing asked. */
export const statusLabel: Record<Status, string> = {
  queued: "Waiting to download",
  downloading: "Downloading",
  ready: "Waiting to transcribe",
  transcribing: "Transcribing",
  paused: "Paused",
  done: "",
  error: "Failed",
  none: "",
};

/** The download a request waits for, its audio here, and why it failed, if
 *  it did; null with none to wait for (speechModel.svelte.ts). */
export type Wait = { what: "speech model" | "GPU add-on"; failed: string | null } | null;

/** `statusLabel` for a request of VOD `vod`: one whose file is on this
 *  computer, its own or its video kept, has nothing to wait to download. */
export const statusOf = (status: Status, vod: Pick<Vod, "platform" | "media"> | null) =>
  statusLabel[status === "queued" && vod && onDisk(vod) ? "ready" : status];

/** Whether transcribing `vod` downloads nothing (crates/core pipeline.rs `audio_for`). */
export const onDisk = (vod: Pick<Vod, "platform" | "media">) => vod.platform === "local" || !!vod.media;

/** Whether `request` (a VOD's row has the status and error of the one it
 *  shows) waits for its site, which couldn't be reached: it's tried again by
 *  itself (apps/desktop worker.rs `Away`). */
export const waitsForSite = (request: Pick<Vod, "status" | "error">) => request.status === "queued" && !!request.error;

/** What's said of one, pointed at. */
export const KEEPS_TRYING = "The site can't be reached. VODscribe keeps trying.";

/** Why the graphics card didn't take `request`, or didn't finish it, if so:
 *  paused, it's the user's to try again or have the processor do it; ready,
 *  it waits for the processor (apps/desktop worker.rs `Refused`). */
export const refusedBy = (request: Pick<Vod, "status" | "error">): string | null =>
  request.status === "paused" || request.status === "ready" ? request.error : null;

/** The state of `request`, of VOD `vod`, in words: its status, or that it waits
 *  for its site, or, its audio here, for a download (`wait`). */
export function requestSays(
  request: Pick<Vod, "status" | "error">,
  vod: Pick<Vod, "platform" | "media"> | null,
  wait: Wait = null,
): string {
  if (waitsForSite(request)) return "Waiting for a connection";
  if (request.status !== "ready" || wait === null) return statusOf(request.status, vod);
  return wait.failed === null ? `Waiting for the ${wait.what}` : `The ${wait.what} didn't download`;
}

/** Whether `request`, as far as it's got (`live`), is a part of a VOD with
 *  none of its sound in yet: that's read with an ffmpeg, which may have to
 *  download first (ffmpeg.svelte.ts). All of a VOD needs none. */
export const partToCome = (
  request: Pick<Stretch, "start" | "end"> | null,
  live: Pick<Vod, "status" | "progress">,
): boolean =>
  live.status === "downloading" && !live.progress && !!request && !(request.start <= 0 && request.end === null);

/** Which step a request `progress` done (0 to 1) is at: at each its lines are
 *  read again, and the captions. Close together at first, when nothing's
 *  there yet and there's little to read; ten hours' first is in seconds. */
export const lineStep = (progress: number) => Math.floor(Math.sqrt(progress) * 60);

/** Ranges this close count as touching (crates/core stretches.rs `EDGE`):
 *  a VOD's length from its site and the end of its audio differ by a little. */
const EDGE = 0.5;

/** A part of a VOD with no lines yet: one a request will transcribe, or one nobody asked for. */
export interface Gap {
  start: number;
  /** null: to the VOD's end. */
  end: number | null;
  /** The request that will transcribe it, if one does. */
  request: Stretch | null;
  /** On an edit's timeline (`editGaps`): the stretch of its VOD it is. */
  of?: { vodId: number; start: number; end: number };
  /** Whether `request` was asked from this edit, so is its to stop. */
  mine?: boolean;
}

/** `ranges` in order and apart, the empty ones left out, those `edge` or less apart as one. */
function joined(ranges: [number, number][], edge: number): [number, number][] {
  const out: [number, number][] = [];
  for (const [a, b] of ranges.filter(([a, b]) => b > a).sort((x, y) => x[0] - y[0])) {
    const last = out.at(-1);
    if (last && a <= last[1] + edge) last[1] = Math.max(last[1], b);
    else out.push([a, b]);
  }
  return out;
}

/** What `ranges` leave of 0..`end`, in order: the parts longer than `edge`. */
function between(ranges: [number, number][], end: number, edge: number): [number, number][] {
  const out: [number, number][] = [];
  let at = 0;
  for (const [a, b] of joined(ranges, edge)) {
    if (Math.min(a, end) > at + edge) out.push([at, Math.min(a, end)]);
    at = Math.max(at, b);
  }
  if (at + edge < end) out.push([at, end]);
  return out;
}

/** What request `s` transcribed: all of a done one, else as far as it
 *  reached. An end of Infinity is the VOD's. */
const transcribed = (s: Stretch): [number, number] => [
  s.start,
  s.status === "done" ? (s.end ?? Infinity) : (s.reached ?? s.start),
];

/** The ranges `stretches` transcribed, in order and apart: the done ones, and
 *  what requests have reached (crates/core `covered`). An end of Infinity is the VOD's. */
export function covered(stretches: Stretch[]): [number, number][] {
  return joined(stretches.map(transcribed), EDGE);
}

/**
 * Where a VOD from a site, `duration` long, has no waveform yet, in order:
 * its levels are read from the audio fetched to transcribe each stretch
 * (crates/core peaks.rs `merge`), so they're there for what's transcribed,
 * and all of a request whose audio is here (ready or transcribing, or paused
 * or failed after it came): more than `gaps` counts, which goes by lines.
 * Elsewhere they're 0, as silence is, hence asked of its stretches rather
 * than read from its levels. `level` is how long one lasts (media.ts
 * `PEAKS_RATE`): less than that apart is no gap.
 */
export function waveformGaps(stretches: Stretch[], duration: number, level: number): { start: number; end: number }[] {
  const heard = stretches.map((s): [number, number] =>
    s.status === "ready" || s.status === "transcribing" || s.audio ? [s.start, s.end ?? Infinity] : transcribed(s),
  );
  // Just under a level: a gap of exactly one is a gap.
  return between(heard, duration, level - 1e-6).map(([start, end]) => ({ start, end }));
}

/** The parts of a VOD `duration` long (null: unknown) that `stretches` don't
 *  cover, split where requests will transcribe them, in time order. */
export function gaps(stretches: Stretch[], duration: number | null): Gap[] {
  const end = duration !== null && duration > 0 ? duration : Infinity;
  const open = between(stretches.map(transcribed), end, EDGE);
  // What each request has still to do: from where it reached to its end.
  const asked = stretches
    .filter((s) => s.status !== "done")
    .map((s) => ({ request: s, from: Math.max(s.start, s.reached ?? s.start), to: s.end ?? Infinity }))
    .sort((a, b) => a.from - b.from);
  const out: Gap[] = [];
  // One that runs to the VOD's end ends there whatever its length turns out to be.
  const push = (start: number, to: number, request: Stretch | null) =>
    out.push({ start, end: to >= end ? null : to, request });
  for (const [a, b] of open) {
    let from = a;
    for (const { request, from: rFrom, to: rTo } of asked) {
      const [s, e] = [Math.max(rFrom, from), Math.min(rTo, b)];
      if (e - s <= EDGE) continue;
      if (s > from + EDGE) push(from, s, null);
      push(s > from + EDGE ? s : from, e, request);
      from = e;
    }
    if (b - from > EDGE) push(from, b, null);
  }
  return out;
}

/** The gaps the transcript shows as rows of their own (`gaps`), for a VOD
 *  `transcribed` that much with `lines` lines so far: none before anything is
 *  transcribed or asked for (the empty state offers that instead), but once
 *  some is, even with no lines (silence, music), so the rest can be asked for. */
export function shownGaps(
  stretches: Stretch[],
  duration: number | null,
  transcribed: Vod["transcribed"],
  lines: number,
): Gap[] {
  const found = gaps(stretches, duration);
  return lines > 0 || transcribed !== "none" || found.some((g) => g.request) ? found : [];
}

/** A stretch an edit plays, in its order: `start`..`end` of VOD `vod_id`; a
 *  `hole`'s footage is gone. (media.ts `playedSpans` of its pieces.) */
export type Played = { vod_id: number; start: number; end: number; hole: boolean };

/** The parts of an edit that plays `played`, one after another, not
 *  transcribed, on its timeline, from what of its VODs is (`parts`): a VOD's
 *  gaps where its pieces play them, pieces that meet as one. A hole has
 *  none, nor has a VOD not in `parts` (gone). A request paused or failed
 *  that was asked elsewhere isn't on its way: the part is as if not asked for. */
export function editGaps(played: Played[], parts: EditStretches[]): Gap[] {
  const of = new Map(
    parts.map((p) => {
      const mine = new Set(p.mine);
      const stopped = (s: Stretch) => (s.status === "paused" || s.status === "error") && !mine.has(s.id);
      // What a stopped one has transcribed so far stays so.
      const seen = p.stretches.map((s): Stretch =>
        stopped(s) ? { ...s, status: "done", end: s.reached ?? s.start } : s,
      );
      return [p.vod_id, { mine, gaps: gaps(seen, null) }];
    }),
  );
  const out: Gap[] = [];
  let at = 0;
  for (const span of played) {
    const vod = span.hole ? undefined : of.get(span.vod_id);
    for (const gap of vod?.gaps ?? []) {
      const [a, b] = [Math.max(gap.start, span.start), Math.min(gap.end ?? Infinity, span.end)];
      if (b - a <= EDGE) continue;
      const [start, end] = [at + a - span.start, at + b - span.start];
      const last = out.at(-1);
      if (
        last?.of?.vodId === span.vod_id &&
        last.request?.id === gap.request?.id &&
        Math.abs(last.of.end - a) <= EDGE &&
        Math.abs((last.end ?? Infinity) - start) <= EDGE
      ) {
        last.end = end;
        last.of.end = b;
        continue;
      }
      const mine = gap.request !== null && !!vod?.mine.has(gap.request.id);
      out.push({ start, end, request: gap.request, mine, of: { vodId: span.vod_id, start: a, end: b } });
    }
    at += span.end - span.start;
  }
  return out;
}

/** Whether nothing an edit plays is transcribed or asked for, its `gaps`
 *  being all of it but holes: the empty state offers all of it at once. */
export function editUntouched(played: Played[], parts: EditStretches[], gaps: Gap[]): boolean {
  const spans = played.filter((s) => !s.hole && parts.some((p) => p.vod_id === s.vod_id));
  const total = spans.reduce((sum, s) => sum + s.end - s.start, 0);
  const open = gaps.reduce((sum, g) => sum + (g.end ?? Infinity) - g.start, 0);
  return gaps.length > 0 && gaps.every((g) => !g.request) && total - open <= EDGE * spans.length;
}

/** What stands where the transcript of an edit without a line goes, nothing in it being left to transcribe: that
 *  nothing is said in what it plays (`played`), or in what's transcribed of it (`parts`), the rest being gone. */
export function editWithoutLines(played: Played[], parts: EditStretches[]): string {
  const of = new Map(parts.map((p) => [p.vod_id, covered(p.stretches)]));
  const transcribed = ({ vod_id, start, end }: Played) =>
    (of.get(vod_id) ?? []).reduce((sum, [a, b]) => sum + Math.max(0, Math.min(b, end) - Math.max(a, start)), 0);
  if (played.every((p) => p.end - p.start - transcribed(p) <= EDGE)) return "Nothing is said in this edit.";
  return played.some((p) => transcribed(p) > 0)
    ? "Nothing is said in what's transcribed of this edit."
    : "Not transcribed.";
}

/** `vod`'s note, as its row says it. What it's transcribed with is noted as that starts (worker.rs `transcribe`): said
 *  as going on till it's done, and not at all of a VOD with nothing transcribed (canceled before its first line). */
export function noteOf(vod: Pick<Vod, "note" | "status" | "transcribed">): string | null {
  if (!vod.note || !/transcribed with/i.test(vod.note)) return vod.note;
  if (vod.status === "transcribing")
    return vod.note.replace(/^Transcribed/, "Transcribing").replace("was transcribed", "is transcribed");
  return vod.transcribed === "none" ? null : vod.note;
}

/** What a VOD's row says after the state of the request it shows (`shown`,
 *  of a VOD `duration` long): the stretch's range, its times put as `format`
 *  says (platform.ts `formatTime`, passed in so node's tests load this module
 *  alone), unless it's all of it; and how many more requests wait. Empty with
 *  nothing to say. */
export function requestDetail(
  shown: Pick<Stretch, "start" | "end"> | null,
  duration: number | null,
  waiting: number,
  format: (seconds: number) => string,
): string {
  let out = "";
  const end = shown?.end ?? (duration || null);
  if (shown && !(shown.start <= 0 && shown.end === null)) {
    out += end !== null ? ` · ${format(shown.start)}–${format(end)}` : ` · from ${format(shown.start)}`;
  }
  if (waiting > 0) out += ` · ${waiting} more waiting`;
  return out;
}

/** Asks for every part of `vod` not transcribed, nor asked for yet, to be
 *  transcribed (Transcribe the rest): the requests that failed or are paused
 *  go on, as with Try again in its row, then one request a gap, in time order.
 *  The page's `api` is passed in, so node's tests can load this module (and
 *  give it one of their own) without the app's. */
export async function transcribeRest(
  vod: Vod,
  calls: Pick<typeof api, "transcriptStretches" | "transcribeStretch" | "retryVod">,
): Promise<void> {
  const left = gaps(await calls.transcriptStretches(vod.id), vod.duration);
  if (left.some((gap) => gap.request?.status === "error" || gap.request?.status === "paused"))
    await calls.retryVod(vod.id);
  for (const gap of left) {
    if (!gap.request) await calls.transcribeStretch(vod.id, gap.start, gap.end);
  }
}

/** Whether request `stretch`'s progress, now `status`, is for a VOD's row
 *  that shows request `shown` at `shownStatus`: the one it shows, or a
 *  running one while that one isn't running (crates/core `summarize` shows
 *  the first one running). Two running at once (one downloading as another
 *  transcribes) would otherwise take the row in turns at each event, and the
 *  transcript would read all its lines again at each turn. */
export function showsProgress(shown: number | null, shownStatus: Status, stretch: number, status: Status): boolean {
  const running = (s: Status) => s === "downloading" || s === "transcribing";
  return shown === stretch || (running(status) && !running(shownStatus));
}

/** A choice of the Transcribe menu (TranscribeFrom.svelte): a length in
 *  seconds from where it opened, on to the end, or all of it from the start. */
export type TranscribeChoice = { key: string; label: string; length?: number; whole?: boolean };
const TRANSCRIBE_CHOICES: TranscribeChoice[] = [
  { key: "300", label: "5 min", length: 300 },
  { key: "900", label: "15 min", length: 900 },
  { key: "3600", label: "1 hour", length: 3600 },
  { key: "end", label: "to the end" },
  { key: "whole", label: "the whole VOD", whole: true },
];

/** The stretch `choice` asks for from `from`, in a VOD `duration` long (if
 *  known): its end null when it runs on to the VOD's end. */
export function transcribeStretchOf(
  choice: TranscribeChoice,
  from: number,
  duration: number | null,
): { start: number; end: number | null } {
  if (choice.whole) return { start: 0, end: null };
  const end = choice.length === undefined ? null : from + choice.length;
  return { start: from, end: end !== null && duration && end >= duration ? null : end };
}

/** The Transcribe menu's choices from `from`, in a VOD `duration` long, each
 *  stretch once: near the end several lengths are all the rest of it, which
 *  "to the end" says, and from the start that is "the whole VOD". */
export function transcribeChoices(from: number, duration: number | null): TranscribeChoice[] {
  const stretch = (c: TranscribeChoice) => JSON.stringify(transcribeStretchOf(c, from, duration));
  return TRANSCRIBE_CHOICES.filter((c, i) => !TRANSCRIBE_CHOICES.slice(i + 1).some((d) => stretch(d) === stretch(c)));
}
