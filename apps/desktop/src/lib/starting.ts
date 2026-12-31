// What a site's player was asked before it has started (embed.ts), against
// what it says of itself as it loads: made to play, YouTube's says it's
// unstarted and Twitch's idle, and each starts a moment later all the same.
// Taken at its word, the bar said Play in between, and a pause asked then
// was taken for one already made, or for a Play: it played on.

/** How long a Play stands from the player's first word, or from the ask if
 *  later, and for as long as it then says it's buffering. Twitch's plays
 *  3.0-4.3 s after Play (startWatch.ts), its first word somewhat into that.
 *  One that won't start (its web view allows no autoplay) is then taken at
 *  its word. A pause stands till it's done: on a slow connection the player
 *  may start long after. */
export const STARTS_MS = 5000;

export class Starting {
  /** What it was asked, while that stands; null: what it says does. */
  #asked: boolean | null;
  #until: number | null = null;
  /** Whether it was seen to play, paused though it was. */
  #ran = false;
  /** Whether it has started, or stopped as asked: at its word from then on,
   *  till it's sent elsewhere. */
  #done = false;
  /** Whether it last said it plays (buffering counts). */
  #said = false;
  #now: () => number;

  /** Made to play, or not: then it's at its word till it's asked to. */
  constructor(play: boolean, now: () => number = () => performance.now()) {
    this.#asked = play || null;
    this.#now = now;
  }

  /** Asked to play or to pause. */
  ask(play: boolean) {
    if (this.#done) return;
    this.#asked = play;
    if (this.#until !== null) this.#until = this.#now() + STARTS_MS;
  }

  /** It says whether it plays (buffering counts), and whether it's moving:
   *  whether it's to be taken as playing. */
  heard(playing: boolean, moving: boolean): boolean {
    this.#said = playing;
    this.#until ??= this.#now() + STARTS_MS;
    this.lapsed();
    const paused = this.#asked === false;
    if (moving && paused) this.#ran = true;
    else if (moving || (!playing && paused && this.#ran)) {
      this.#done = true;
      this.#asked = null;
    }
    return this.#asked ?? playing;
  }

  /** Sent elsewhere: until it plays there, a pause asked is held to as
   *  before it started. (A pause YouTube's was told 18 ms after a jump was
   *  lost: it buffered for 0.7 s, then played.) */
  sought() {
    this.#done = false;
    this.#ran = false;
  }

  /** It says it's paused, or at its end, which it never does for loading. */
  stopped() {
    this.#asked = null;
  }

  /** Whether a Play has just stopped standing, its time up: it doesn't play. */
  lapsed(): boolean {
    if (!this.#asked || this.#said || this.#until === null || this.#now() < this.#until) return false;
    this.#asked = null;
    return true;
  }
}
