// What of a VOD is transcribed, and what is asked to be (crates/core
// stretches.rs, read with `transcript_stretches`): for the transcript's rows
// where there are no lines yet (Transcript.svelte), Transcribe the rest, how
// much a row says is transcribed (VodRow.svelte), and where a site VOD's
// waveform has no levels yet (Scrubber.svelte).

import type { Status, Stretch, Vod, api } from "./api";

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

/** How the speech model's download is, for the transcriptions that wait for
 *  it: on its way, failed, or null, it's here (speechModel.svelte.ts). */
export type ModelWait = "coming" | "failed" | null;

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

/** The state of `request`, of VOD `vod`, in words: its status, or that it waits
 *  for its site, or, its audio here, for the speech model (`model`). */
export function requestSays(
  request: Pick<Vod, "status" | "error">,
  vod: Pick<Vod, "platform" | "media"> | null,
  model: ModelWait = null,
): string {
  if (waitsForSite(request)) return "Waiting for a connection";
  if (request.status !== "ready" || model === null) return statusOf(request.status, vod);
  return model === "coming" ? "Waiting for the speech model" : "The speech model didn't download";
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

/** What stands where the transcript of an edit without a line goes: that nothing is said in its `pieces`, or that
 *  not all they play is transcribed, by the stretches of their VODs (`of`, by VOD), or that it's coming, where requests
 *  waiting or running have all that's lacking. What it uses of a VOD out of the library (`listed`) can't be
 *  transcribed any more. */
export function editWithoutLines(
  pieces: { vod_id: number; start: number; end: number }[],
  of: Map<number, Stretch[]>,
  listed: (vod: number) => boolean,
): string {
  const transcribed = ({ vod_id, start, end }: (typeof pieces)[number]) =>
    covered(of.get(vod_id) ?? []).reduce((sum, [a, b]) => sum + Math.max(0, Math.min(b, end) - Math.max(a, start)), 0);
  const lacking = pieces.filter((p) => p.end - p.start - transcribed(p) > EDGE);
  if (!lacking.length) return "Nothing is said in this edit.";
  const asked = ({ request }: Gap) => request !== null && request.status !== "paused" && request.status !== "error";
  const coming = ({ vod_id, start, end }: (typeof pieces)[number]) =>
    gaps(of.get(vod_id) ?? [], null).every(
      (gap) => asked(gap) || Math.min(gap.end ?? Infinity, end) - Math.max(gap.start, start) <= EDGE,
    );
  // As the page of a VOD being transcribed says (Transcript.svelte).
  if (lacking.every(coming)) return "The transcript appears here as it is produced.";
  const said = pieces.some((p) => transcribed(p) > 0)
    ? "Nothing is said in what's transcribed of this edit."
    : "Not transcribed yet.";
  if (!lacking.some((p) => listed(p.vod_id))) return said;
  const vods = pieces.every((p) => p.vod_id === pieces[0].vod_id) ? "VOD" : "VODs";
  return `${said} Transcribe the ${vods} it uses to read what's said here.`;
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
