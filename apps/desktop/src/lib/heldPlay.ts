// A Play that waits until a site's player has loaded (Twitch's, on a Mac:
// embed.ts). Played before it has gone to where it starts, about a quarter
// of a second after it says it's ready, Twitch's player pauses itself over
// and over in macOS's web view, and the whole window stands still. It says
// it's there by its place: 0 till then, and from then on where it starts
// (0.01 at the very start).

/** How long after it's ready a Play waits at most, if the player never says
 *  its place: less than `StartWatch` gives it to start. Three VODs said it
 *  0.8 to 0.9 s after they were ready (macOS 27, 2026-12-29). */
export const LOADS_MS = 4000;

export class HeldPlay {
  #waits: boolean;
  #held = false;
  #timer: ReturnType<typeof setTimeout> | undefined;
  #send: (late: boolean) => void;

  /** `send` tells the player to play, `late` if that had waited; `waits`: whether it has yet to load. */
  constructor(send: (late: boolean) => void, waits: boolean) {
    this.#send = send;
    this.#waits = waits;
  }

  /** Whether a Play would wait now. */
  get waits() {
    return this.#waits;
  }

  /** Asked to play: at once, or once it has loaded. */
  play() {
    if (this.#waits) this.#held = true;
    else this.#send(false);
  }

  /** Asked to pause: nothing to play once it has loaded. */
  pause() {
    this.#held = false;
  }

  /** The player is ready for commands: it loads from now. */
  ready() {
    if (this.#waits) this.#timer ??= setTimeout(() => this.#loaded(), LOADS_MS);
  }

  /** The player said where it is. */
  heardAt(seconds: number) {
    if (this.#waits && seconds > 0) this.#loaded();
  }

  /** Its frame is loaded again, and `waits` for it as at first. */
  reloaded(waits: boolean) {
    this.stop();
    this.#waits = waits;
  }

  /** The player is closed, or loaded anew: a Play held is dropped. */
  stop() {
    clearTimeout(this.#timer);
    this.#timer = undefined;
    this.#held = false;
  }

  #loaded() {
    const held = this.#held;
    this.stop();
    this.#waits = false;
    if (held) this.#send(true);
  }
}
