// The arithmetic behind the player and its timeline: which caption is up,
// the waveform's columns and its gaps, where a frame step or a cut lands, the stretches
// cuts make, and the timeline's ticks.

import type { Cue, Stretch } from "./api";

/** Levels per second in a VOD's waveform (crates/core peaks.rs). */
export const PEAKS_RATE = 10;

/** The caption up at `time`, if any. `cues` are in order and don't overlap. */
export function cueAt(cues: Cue[], time: number): Cue | null {
  let lo = 0;
  let hi = cues.length;
  // The first cue starting after `time`; the one before it is the candidate.
  while (lo < hi) {
    const mid = (lo + hi) >> 1;
    if (cues[mid].start <= time) lo = mid + 1;
    else hi = mid;
  }
  const cue = cues[lo - 1];
  return cue && time < cue.end ? cue : null;
}

/**
 * The waveform squeezed into `columns` columns, each the loudest level (0 to 1)
 * in its stretch of `duration` seconds, from `start` on. Levels past the end of
 * `levels` are 0.
 */
export function columns(levels: Uint8Array, duration: number, columns: number, start = 0): Float32Array {
  const out = new Float32Array(Math.max(0, columns));
  if (!levels.length || !(duration > 0)) return out;
  const perColumn = (duration * PEAKS_RATE) / columns;
  const first = start * PEAKS_RATE;
  for (let c = 0; c < columns; c++) {
    const from = Math.floor(first + c * perColumn);
    const to = Math.min(levels.length, Math.max(from + 1, Math.floor(first + (c + 1) * perColumn)));
    let max = 0;
    for (let i = from; i < to; i++) if (levels[i] > max) max = levels[i];
    out[c] = max / 255;
  }
  return out;
}

/**
 * Where a VOD from a site has no waveform yet, in order: its levels are read
 * from the audio fetched to transcribe each stretch (crates/core peaks.rs
 * `merge`), so they're there for what's transcribed, and all of a request
 * whose audio is here (ready or transcribing, or paused or failed after it
 * came); elsewhere they're 0, as silence is, hence asked of its stretches
 * rather than read from its levels.
 */
export function waveformGaps(stretches: Stretch[], duration: number): { start: number; end: number }[] {
  const heard = stretches
    .map((s) => ({
      start: s.start,
      end:
        s.status === "done" || s.status === "ready" || s.status === "transcribing" || s.audio
          ? (s.end ?? duration)
          : (s.reached ?? s.start),
    }))
    .filter((s) => s.end > s.start)
    .sort((a, b) => a.start - b.start);
  const gaps = [];
  let at = 0;
  for (const s of heard) {
    // Less than a level apart: no gap.
    if (s.start - at >= 1 / PEAKS_RATE) gaps.push({ start: at, end: s.start });
    at = Math.max(at, s.end);
  }
  if (duration - at >= 1 / PEAKS_RATE) gaps.push({ start: at, end: duration });
  return gaps;
}

/** The number of the frame showing at `time`, at `fps`: its start counts
 *  as it, though a frame's start (k / fps) comes out a hair below. */
export function frameIndex(time: number, fps: number): number {
  return Math.floor(time * fps + 1e-3);
}

/** The number of the frame edge nearest `time`, at `fps`: where something
 *  dragged or moved between frames settles. */
export function edgeIndex(time: number, fps: number): number {
  return Math.round(time * fps);
}

/**
 * Where `frames` frames on from `time` lands, at `fps`. A quarter of a frame
 * into it, so the frame shown is that one whichever way the player rounds,
 * and stepping again counts from the same frame.
 */
export function stepTime(time: number, frames: number, fps: number): number {
  const frame = frameIndex(time, fps) + frames;
  return Math.max(0, (frame + 0.25) / fps);
}

/** The frame rate assumed until a player says (a site's player never does). */
export const DEFAULT_FPS = 30;

/** A quarter of a frame after a cut at `cut`, within 0..`duration`: where to
 *  seek to show the frame it starts, whichever way the player rounds. */
export function inFrame(cut: number, fps: number, duration: number): number {
  return Math.min(duration, cut + 0.25 / fps);
}

/** Seconds between labeled ticks: the first step that leaves room for a label. */
const STEPS = [1, 2, 5, 10, 15, 30, 60, 120, 300, 600, 900, 1800, 3600, 7200, 14400];

/** The tick step for `span` seconds drawn `width` pixels wide, labels at least 64 px apart. */
export function tickStep(span: number, width: number): number {
  const fits = (step: number) => (step / span) * width >= 64;
  return STEPS.find(fits) ?? STEPS[STEPS.length - 1];
}

/**
 * Where the frame showing at `time` starts, at `fps`: a mark goes there, a cut
 * between it and the frame before, so the stretches either side of it never
 * share a frame.
 */
export function frameStart(time: number, fps: number): number {
  return Math.max(0, frameIndex(time, fps) / fps);
}

/**
 * The moment a selection's `edge` at `at` shows: its start's frame, or for
 * its end the frame before (the last one in: the end is where the next
 * starts), at `fps`.
 */
export function edgeShows(edge: "start" | "end", at: number, fps: number): number {
  return edge === "end" ? frameStart(Math.max(0, at - 1 / fps), fps) : at;
}

/** A mark at `time` moved `frames` frames on (back, if negative), within 0..`duration`. */
export function nudge(time: number, frames: number, fps: number, duration: number): number {
  return Math.min(duration, Math.max(0, (edgeIndex(time, fps) + frames) / fps));
}

/** The stretches `cuts` (seconds, any order) split 0..`duration` into. */
export function stretches(cuts: number[], duration: number): { start: number; end: number }[] {
  const edges = [0, ...cuts.filter((c) => c > 0 && c < duration).sort((a, b) => a - b), duration];
  const out = [];
  for (let i = 0; i + 1 < edges.length; i++)
    if (edges[i + 1] > edges[i]) out.push({ start: edges[i], end: edges[i + 1] });
  return out;
}

/** The stretch between `cuts` that `time` is in, of a VOD `duration` long; at
 *  the very end (or past it, as a site's player can be), the last one. */
export function stretchIn(cuts: number[], duration: number, time: number): { start: number; end: number } | undefined {
  const all = stretches(cuts, duration);
  return all.find((s) => time >= s.start && time < s.end) ?? (time >= duration ? all.at(-1) : undefined);
}

/**
 * What an edit's piece of `start`..`end` plays (crates/core edits.rs
 * `EditPiece::spans`): all of it, or nothing if it's a sliver under 0.04 s.
 */
export function playedSpans(start: number, end: number): [number, number][] {
  return end - start >= 0.04 ? [[start, end]] : [];
}

/** How long an edit's piece plays: its `playedSpans` end to end. */
export const playedLength = (piece: { start: number; end: number }) =>
  playedSpans(piece.start, piece.end).reduce((sum, [a, b]) => sum + b - a, 0);

/**
 * Where the stretch `from`..`to` of an edit's timeline starts in its VOD, for
 * pieces `pieces` played end to end (each its `playedSpans`): the VOD and the
 * stretch of it from there, no further than the piece it starts in. Undefined
 * past the edit's end.
 */
export function inEdit(
  pieces: { vod_id: number; start: number; end: number }[],
  from: number,
  to: number,
): { vodId: number; start: number; end: number } | undefined {
  let at = 0;
  for (const piece of pieces)
    for (const [a, b] of playedSpans(piece.start, piece.end)) {
      if (from < at + b - a - 1e-6) {
        const start = a + Math.max(0, from - at);
        return { vodId: piece.vod_id, start, end: Math.min(b, start + to - from) };
      }
      at += b - a;
    }
  return undefined;
}

/** Whether an edit plays the same at its moment `time` with pieces `now` as it did with `was`. */
export function playsSame(was: Parameters<typeof inEdit>[0], now: typeof was, time: number): boolean {
  const [a, b] = [inEdit(was, time, time), inEdit(now, time, time)];
  return a?.vodId === b?.vodId && Math.abs((a?.start ?? 0) - (b?.start ?? 0)) < 0.01;
}

/**
 * Where a VOD's moment first plays in an edit of `pieces` played end to end
 * (each its `playedSpans`); null where it doesn't. The pieces are gone
 * through once, not for each moment asked: a word's matches in a long chat
 * can be hundreds of thousands.
 */
export function firstPlays(pieces: { vod_id: number; start: number; end: number }[]) {
  // Each VOD's stretches that play, in its time and none over another: what
  // plays again is the earlier piece's. `at`: where `start` plays.
  const played = new Map<number, { from: number; to: number; start: number; at: number }[]>();
  let at = 0;
  for (const piece of pieces)
    for (const [start, end] of playedSpans(piece.start, piece.end)) {
      const before = played.get(piece.vod_id) ?? [];
      const now = [];
      let from = start;
      for (const s of before) {
        if (s.from > from && from < end) now.push({ from, to: Math.min(s.from, end), start, at });
        from = Math.max(from, s.to);
        now.push(s);
      }
      if (from < end) now.push({ from, to: end, start, at });
      played.set(piece.vod_id, now);
      at += end - start;
    }
  return (vodId: number, time: number): number | null => {
    const spans = played.get(vodId) ?? [];
    // The first that ends after it.
    let [low, high] = [0, spans.length];
    while (low < high) {
      const middle = (low + high) >> 1;
      if (spans[middle].to > time) high = middle;
      else low = middle + 1;
    }
    const s = spans[low];
    return s && s.from <= time ? s.at + time - s.start : null;
  };
}

/** What the web view's player says when a file won't play: that its format
 *  can't be (MEDIA_ERR_SRC_NOT_SUPPORTED), or that it couldn't be. */
export function unplayable(error: Pick<MediaError, "code"> | null | undefined): string {
  return error?.code === 4 ? "This video's format can't be played here." : "This video couldn't be played.";
}

/** Whether `message` is one `unplayable` gives (tests/e2e looks for them too). */
export const isUnplayable = (message: string) => /can't be played here\.|couldn't be played\./.test(message);

/**
 * A media element's volume control, muting by setting the volume to 0 and
 * back: WebKit lets an element be unmuted (`muted = false`) only from a
 * click, so a key (Shift+M) could mute but never unmute it.
 */
export function elementSound(element: () => HTMLMediaElement | undefined, saved?: (volume: number) => void) {
  let muted = false;
  let level = 1;
  return {
    get: () => (muted ? level : (element()?.volume ?? 1)),
    muted: () => muted,
    set(volume: number) {
      const e = element();
      if (!e) return;
      e.muted = false;
      e.volume = volume;
      [muted, level] = [volume === 0, volume];
      saved?.(volume);
    },
    setMuted(on: boolean) {
      const e = element();
      if (!e || on === muted) return;
      if (on) level = e.volume;
      e.muted = false;
      e.volume = on ? 0 : level;
      muted = on;
    },
  };
}
