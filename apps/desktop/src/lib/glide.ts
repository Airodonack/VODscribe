// The transcript's view as the page itself moves it (Transcript.svelte): put
// somewhere at once, or gliding there, so the eye can keep its place. A glide
// is the web view's own smooth scroll, and any write of the scroller's place
// ends one where it has got to, even a write of the place it's at already.
// So the moves the page makes go through here, and where a glide is going is
// known while it lasts.

/** How long a glide is given, in ms. */
export const GLIDE_MS = 1000;

/** What scrolls: the part of an element used here. */
export type Scroller = { scrollTop: number; scrollTo(to: ScrollToOptions): void };

/** The page's moves of `scroller()`. `over` is called when a glide's time is
 *  up, wherever it got to: something else may have ended it on its way. */
export function glides(scroller: () => Scroller | null, over: () => void) {
  let way: { from: number; to: number } | null = null;
  let timer: ReturnType<typeof setTimeout> | undefined;
  /** No glide is under way any more. */
  function end() {
    clearTimeout(timer);
    way = null;
  }
  return {
    end,
    /** Where the view is gliding to: null once it's there, when it isn't
     *  gliding, or scrolled elsewhere meanwhile (back up, say). */
    to(): number | null {
      const at = scroller()?.scrollTop;
      if (!way || at === undefined) return null;
      const { from, to } = way;
      const between = at >= Math.min(from, to) - 1 && at <= Math.max(from, to) + 1;
      return between && Math.abs(at - to) > 1 ? to : null;
    },
    /** Glides to `top`. */
    start(top: number) {
      const s = scroller();
      if (!s) return;
      end();
      way = { from: s.scrollTop, to: top };
      timer = setTimeout(() => {
        way = null;
        over();
      }, GLIDE_MS);
      s.scrollTo({ top, behavior: "smooth" });
    },
    /** Puts the view at `top` at once. */
    put(top: number) {
      const s = scroller();
      if (!s) return;
      end();
      s.scrollTop = top;
    },
  };
}
