// Scrolling a list while something dragged is held near its top or bottom:
// a row being reordered (reorder.svelte.ts), or what's carried over the
// library (dragout.ts), so an edit further up or down can be reached.

/** Distance from the list's edge at which dragging scrolls it. */
export const EDGE = 36;

/** How far a list from `top` to `bottom` on screen scrolls in a frame with the
 *  pointer at `y`: up (negative) near its top, down near its bottom, faster the
 *  nearer the edge or past it. */
export function edgeStep(y: number, top: number, bottom: number): number {
  if (y < top + EDGE) return -Math.ceil((top + EDGE - y) / 4);
  if (y > bottom - EDGE) return Math.ceil((y - bottom + EDGE) / 4);
  return 0;
}

/**
 * Scrolls the list `find` gives, frame by frame, while the pointer (`at`, on
 * screen) is over it near its top or bottom, even held still; `scrolled` is
 * told each time it moved, as what's under the pointer changed. Until the
 * function returned is called.
 */
export function scrollAtEdges(
  find: () => HTMLElement | null,
  at: () => { x: number; y: number },
  scrolled: () => void,
): () => void {
  const step = () => {
    frame = requestAnimationFrame(step);
    const list = find();
    if (!list) return;
    const { x, y } = at();
    const box = list.getBoundingClientRect();
    if (x < box.left || x > box.right || y < box.top || y > box.bottom) return;
    const was = list.scrollTop;
    list.scrollTop += edgeStep(y, box.top, box.bottom);
    if (list.scrollTop !== was) scrolled();
  };
  let frame = requestAnimationFrame(step);
  return () => cancelAnimationFrame(frame);
}
