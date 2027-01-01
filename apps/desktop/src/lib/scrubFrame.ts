// Where the timeline's thumbnail (ScrubFrame.svelte) and its time tip go,
// which moment they show, and how fast it moves: the arithmetic, apart, to
// test.

/** The thumbnail's height in CSS pixels: inside the timeline's 48 px bar. */
export const FRAME_HEIGHT = 44;
/** How far in from the timeline's ends the tip's middle stays, alone. */
export const TIP_INSET = 28;
/** While a storyboard is still being made, a stored frame stands in for the one at or before the pointer if it's
 *  within this many pixels of the pointer's time (or the storyboard's interval). */
export const NEAR_PX = 30;

/** The gap between the hover line and the thumbnail beside it. */
export const FRAME_GAP = 8;

/**
 * Where the thumbnail (`frame` pixels wide) and the tip (`tip` wide) go for
 * the hover line at `x` on a timeline `width` wide: their left edges. The
 * tip is centred on the line, kept `TIP_INSET` from the ends, and a wide one
 * (a title) whole between them. The thumbnail
 * sits to the left of the line, `FRAME_GAP` off it, so it never stands
 * under the pointer; where the timeline's left end leaves it no room it
 * sits to the right instead, and it never passes the right end.
 */
export function place(x: number, width: number, tip: number, frame: number) {
  const middle = Math.min(Math.max(x, TIP_INSET), width - TIP_INSET);
  const over = Math.max(0, Math.min(middle - tip / 2, width - tip));
  if (frame <= 0) return { frame: null, tip: over };
  const left = x - FRAME_GAP - frame;
  const at = left >= 0 ? left : Math.max(0, Math.min(x + FRAME_GAP, width - frame));
  return { frame: at, tip: over };
}

/** Seconds `NEAR_PX` pixels cover on a timeline showing `span` seconds `width` pixels wide. */
export function nearWithin(span: number, width: number): number {
  return width > 0 ? (span / width) * NEAR_PX : 0;
}

/** An animation frame, near enough, in ms: a little under a 60 Hz screen's, so a move each frame counts alone. */
const TICK_MS = 12;

/** How far the moment under the pointer moves per animation frame. */
export class Pace {
  /** When the animation frame being counted began, the moment before it, and the last moment. */
  #began = NaN;
  #from = NaN;
  #last = NaN;

  /** The moment is `time` now (`now`, in ms): the seconds it moved in this animation frame, NaN for the first. */
  moved(time: number, now: number): number {
    if (!(now - this.#began < TICK_MS)) {
      this.#began = now;
      this.#from = this.#last;
    }
    this.#last = time;
    return Math.abs(time - this.#from);
  }
}
