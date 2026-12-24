// Tab from the transcript's header (TranscriptHead.svelte) into its lines.
// The header stays at the top while the lines scroll under it, so what
// follows it in the page are the first lines laid out, about 1000 px above
// those in view (Transcript.svelte), where the web view's own Tab went, the
// transcript with it. Tab from the header's last control goes to the first
// line in view instead, and Shift+Tab straight after back to that control;
// from there on, Tab and Shift+Tab go line by line.

import { isTab } from "./keymap";

/** What shows of the transcript: `lines` holds them, `covered` px of the view
 *  under the header are the headings pinned there, and it ends at `bottom`. */
export type LinesView = { lines: HTMLElement; covered: number; bottom: number };

/** Where Tab may stop. */
const STOPS = "button, a[href], input, select, textarea, [tabindex]";
/** A line, clicked to play from it (Transcript.svelte). */
const LINES = ".line > button.row:not(.chapter-head)";
/** A line that brought itself into view can be this far under a heading (px). */
const SLACK = 3;

/** What Tab stops at in `el`, in order. */
const stops = (el: HTMLElement) =>
  [...el.querySelectorAll<HTMLElement>(STOPS)].filter(
    (s) => s.tabIndex >= 0 && !s.matches(":disabled") && s.getClientRects().length > 0,
  );

/** The first of `els`, in order, properly in view between `top` and `bottom`,
 *  at least half of it (or half the view, for one that long): one that starts
 *  there, or else one that only reaches in. Not one with a pixel or two
 *  showing, where the focus couldn't be seen. */
export function firstBetween<T extends { getBoundingClientRect(): { top: number; bottom: number } }>(
  els: T[],
  top: number,
  bottom: number,
): T | undefined {
  const shown = els.filter((el) => {
    const b = el.getBoundingClientRect();
    return Math.min(b.bottom, bottom) - Math.max(b.top, top) >= Math.min(b.bottom - b.top, bottom - top) / 2;
  });
  return shown.find((el) => el.getBoundingClientRect().top >= top - SLACK) ?? shown[0];
}

/** On what holds the header (`.head`) and the lines: Tab between them, as
 *  above. `view` says what shows now; null while nothing does. */
export function tabToView(node: HTMLElement, view: () => LinesView | null) {
  /** The control Tab left, and what it went to. */
  let went: { from: HTMLElement; to: HTMLElement } | null = null;
  function onKey(e: KeyboardEvent) {
    if (!isTab(e) || e.ctrlKey || e.metaKey || e.defaultPrevented) return;
    const before = went;
    went = null;
    const head = node.querySelector<HTMLElement>(":scope > .head");
    if (!head) return;
    const controls = stops(head);
    let to: HTMLElement | undefined;
    if (e.shiftKey) {
      if (before && before.to === e.target && controls.includes(before.from)) to = before.from;
    } else if (e.target === controls.at(-1)) {
      const shows = view();
      if (!shows) return;
      const top = head.getBoundingClientRect().bottom + shows.covered;
      // No line properly there (a part not transcribed, one line's long chat): what else is.
      to =
        firstBetween([...shows.lines.querySelectorAll<HTMLElement>(LINES)], top, shows.bottom) ??
        firstBetween(stops(shows.lines), top, shows.bottom);
      if (to) went = { from: e.target as HTMLElement, to };
    }
    if (!to) return;
    e.preventDefault();
    // In view already: the web view isn't to scroll it clear of the header.
    to.focus({ preventScroll: true });
  }
  node.addEventListener("keydown", onKey);
  return { destroy: () => node.removeEventListener("keydown", onKey) };
}
