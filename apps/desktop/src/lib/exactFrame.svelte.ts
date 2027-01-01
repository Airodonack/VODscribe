// The exact frame of the moment the timeline's pointer rests on, from the
// app's own player (player_preview), for the thumbnail (ScrubFrame.svelte's
// `exact`) to show over the storyboard's keyframe. Asked for once the
// pointer has stood still a moment, or at once while it moves slowly (less
// than a frame of the video per animation frame, as it does zoomed in: the
// player keeps the frames around the last one at hand). One request at a
// time, the newest moment winning. Moving slowly, the frame shown stays till
// the next one comes; moving faster lets it go.

import { api, type Doc } from "./api";
import { latest } from "./latest";
import { FRAME_HEIGHT, Pace } from "./scrubFrame";

/** How long the pointer stands still before the exact frame is asked for, in ms. */
export const REST_MS = 120;

/** The exact frame of a moment: its time, and its picture. */
type Frame = { time: number; image: ImageBitmap } | null;

export class ExactFrame {
  frame = $state.raw<Frame>(null);
  #wanted: { doc: Doc; time: number } | null = null;
  #timer: ReturnType<typeof setTimeout> | undefined;
  #pace = new Pace();
  #asking = latest<{ doc: Doc; time: number }, Frame>({
    async fetch(want) {
      const ratio = typeof devicePixelRatio === "number" ? devicePixelRatio : 1;
      const tall = Math.ceil(FRAME_HEIGHT * ratio);
      const got = await api.playerPreview(want.doc, want.time, tall * 4, tall);
      return got?.exact ? { time: got.time, image: await createImageBitmap(got.pixels) } : null;
    },
    got: (frame) => (this.frame = frame),
    free: (frame) => frame?.image.close(),
    // Moving slowly, one just behind the pointer beats none.
    between: true,
    // Not in the app (the site's demo), or the player closed meanwhile: the storyboard's frame shows.
    failed: () => (this.frame = null),
  });

  /** The moment shown is `time` of `doc` (none: nothing shows), at `fps` frames a second;
   *  `resting`: only asked for at rest, however slowly the moment moves. */
  want(doc: Doc | undefined, time: number | null, fps: number, resting = false) {
    if (!doc || time === null) {
      this.#pace = new Pace();
      return this.clear();
    }
    const w = this.#wanted;
    const same = !!w && w.doc.kind === doc.kind && w.doc.id === doc.id;
    if (same && w.time === time) return;
    const want = { doc, time };
    const slow = this.#pace.moved(time, performance.now()) * fps < 1;
    if (same && slow && !resting) {
      clearTimeout(this.#timer);
      this.#wanted = want;
      this.#asking.want(want);
      return;
    }
    // Moved on: the frame shown, or coming, goes.
    this.clear();
    this.#wanted = want;
    this.#timer = setTimeout(() => this.#asking.want(want), REST_MS);
  }

  clear() {
    clearTimeout(this.#timer);
    this.#wanted = null;
    this.frame = null;
    this.#asking.clear();
  }
}
