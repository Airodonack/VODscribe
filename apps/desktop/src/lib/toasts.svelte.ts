// A short message at the bottom of the window (Toast.svelte): what was just
// done, with something to do about it ("Piece removed · Undo"). One at a time;
// a new one replaces it, and it goes after a few seconds, but not from under
// the pointer or the focus (its Undo about to be pressed). What went wrong
// (`error`: the marks', an edit's, a clip bar's) shows the same way wherever
// the user is, and stays until it's dismissed, replaced, or put right; so
// does what asks for something still to be done (`stay`: a site's Play).
// What went wrong and is told only once, as at the start, takes its turn
// (`errorInTurn`), since two can come together.

const SHOWN_FOR = 6000;
/** How soon one that had the pointer or the focus then is looked at again. */
const LET_ALONE = 1000;

export interface Shown {
  message: string;
  /** A button in it: its label, and what it does; `newest` if that's to the
   *  newest change (Undo, Redo), so not once there's a newer (`changed`). */
  action?: { label: string; run: () => void; newest?: boolean };
  /** Counts what's shown, so an older one's timer leaves a newer one alone. */
  seq: number;
  /** Whether it's something that went wrong. */
  error?: boolean;
}

class Toasts {
  shown = $state<Shown | null>(null);
  #seq = 0;
  #timer: ReturnType<typeof setTimeout> | undefined;
  /** What waits for the one shown to go (`errorInTurn`). */
  #waiting: Pick<Shown, "message" | "action">[] = [];

  /** Shows `message` for a few seconds; returns which it is, for `drop`. */
  show(message: string, action?: Shown["action"]): number {
    clearTimeout(this.#timer);
    const seq = ++this.#seq;
    this.shown = { message, action, seq };
    this.#timer = setTimeout(() => this.#pass(seq), SHOWN_FOR);
    return seq;
  }

  /** Toast `seq` has had its few seconds: it goes once it's let alone. */
  #pass(seq: number) {
    if (this.shown?.seq !== seq) return;
    if (globalThis.document?.querySelector(".toast:is(:hover, :focus-within)"))
      this.#timer = setTimeout(() => this.#pass(seq), LET_ALONE);
    else this.hide();
  }

  /** As `show`, but until it's dismissed or replaced (or `drop`ped): it
   *  asks for something still to be done. Its number, for `drop`. */
  stay(message: string): number {
    clearTimeout(this.#timer);
    const seq = ++this.#seq;
    this.shown = { message, seq };
    return seq;
  }

  /** As `show`, unless `message` is up now: then it's left as it is, so the
   *  same words don't come again while they show; its number either way. */
  showUnlessUp(message: string): number {
    const up = this.shown;
    if (up && !up.error && up.message === message) return up.seq;
    return this.show(message);
  }

  /** Shows what went wrong, until it's dismissed or replaced (or `drop`ped);
   *  returns which it is, for `drop`. */
  error(message: string, action?: Shown["action"]): number {
    clearTimeout(this.#timer);
    const seq = ++this.#seq;
    this.shown = { message, action, seq, error: true };
    return seq;
  }

  /** As `error`, but once what's shown now has gone, rather than in its
   *  place: for what's told only once, and would be lost with it. */
  errorInTurn(message: string, action?: Shown["action"]) {
    if (this.shown) this.#waiting.push({ message, action });
    else this.error(message, action);
  }

  /** Hides toast `seq` (`show`, `error`), if it's still the one shown: what
   *  it said no longer holds (what went wrong was put right, say). */
  drop(seq: number) {
    if (this.shown?.seq === seq) this.hide();
  }

  /** Something is being changed: the button for the change before it (Undo) goes, its words stay. */
  changed() {
    if (this.shown?.action?.newest) this.shown = { ...this.shown, action: undefined };
  }

  hide() {
    clearTimeout(this.#timer);
    this.shown = null;
    const next = this.#waiting.shift();
    if (next) this.error(next.message, next.action);
  }
}

export const toast = new Toasts();
