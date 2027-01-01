// The seeks of a site's player whose picture the app's player draws
// (embedBridge.ts): which it made on its own, and when the app's player
// answered the last one the app's controls asked for.

import { SEEK_GIVE_UP } from "./playerClock";

/** How long after resuming its player may seek itself to the start, and how
 *  long a seek the app's controls asked for may take to be made (ms). */
const LATELY = 2000;

export class TheirSeeks {
  #duration: number | null;
  /** When their player last resumed, and when the app's controls last asked it to seek. */
  #resumedAt = -Infinity;
  #askedAt = -Infinity;
  /** When the app's player answered the seek that followed the last asked. */
  #settledAt: number | null = -Infinity;
  /** The seeks passed on to the app's player, counted: the last is the latest. */
  #passed = 0;

  /** Of a VOD `duration` seconds long, if that's known. */
  constructor(duration: number | null) {
    this.#duration = duration;
  }

  /** Their player resumed. */
  resumed() {
    this.#resumedAt = performance.now();
  }

  /** The app's controls asked their player to seek. */
  asked() {
    this.#askedAt = performance.now();
    this.#settledAt = null;
  }

  /** Whether a seek to `to` from `at` is one nobody asked for. Twitch's
   *  player, resumed after a pause, now and then seeks itself to the very
   *  start while what it stands in for is elsewhere (never by itself,
   *  alone). A seek to the start just after resuming, not asked for, from
   *  well into the VOD and not from its end, is that. */
  spurious(to: number, at: number): boolean {
    const now = performance.now();
    return (
      to < 0.5 &&
      at > 2 &&
      now - this.#resumedAt < LATELY &&
      now - this.#askedAt > LATELY &&
      // (Their stream may end a little before the VOD's length says.)
      !(this.#duration && at > this.#duration - 3)
    );
  }

  /** A seek of theirs passed on to the app's player, answered by `reply`. */
  passedOn(reply: Promise<unknown>) {
    const mine = ++this.#passed;
    const answered = (ok: boolean) => {
      if (mine === this.#passed && this.#settledAt === null) this.#settledAt = ok ? performance.now() : -Infinity;
    };
    reply.then(
      () => answered(true),
      () => answered(false),
    );
  }

  /** When the app's player answered the seek their player made after the
   *  app's controls last asked for one (performance.now()), null while it's
   *  out, -Infinity if it failed, none was asked, or their player hasn't
   *  made it for so long that it won't (one asked during an ad, say). */
  settled(): number | null {
    if (this.#settledAt === null && performance.now() - this.#askedAt > SEEK_GIVE_UP * 1000) return -Infinity;
    return this.#settledAt;
  }
}
