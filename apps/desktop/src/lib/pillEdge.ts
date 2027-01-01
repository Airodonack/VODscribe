// A pill's edge dragged (ClipStrip.svelte), from its press to its release:
// how far the pointer has gone, once it's a drag (pressToDrag.ts), and
// whether what it did is kept. A release the page didn't see (outside the
// window) keeps it, as on the timeline; Escape calls it off, and does
// nothing else on the page. While it's on, embedded players don't take the
// pointer (app.css `timeline-drag`). The click a drag's release leaves is
// the drag's: the page doesn't get it. Another finger's moves and lift aren't
// this press's.

import { DRAG_SLOP, holds } from "./pressToDrag";

const CAPTURE = { capture: true };

export interface EdgeDrag {
  /** The pointer has gone `by` pixels to the right of the press (left, if negative). */
  move: (by: number) => void;
  /** The drag is over: kept, or called off. Not for a press that never was one. */
  over: (keep: boolean) => void;
}

/** Follows the press `down` on an edge until it's let go. Returns what calls it off. */
export function dragEdge(down: PointerEvent, on: EdgeDrag): () => void {
  let dragged = false;
  let done = false;
  down.preventDefault();

  const listen = (add: boolean) => {
    const how = add ? "addEventListener" : "removeEventListener";
    window[how]("pointermove", onMove as EventListener, CAPTURE);
    window[how]("pointerup", onUp as EventListener, CAPTURE);
    window[how]("pointercancel", onCancel as EventListener, CAPTURE);
    window[how]("keydown", onKey as EventListener, CAPTURE);
    document.body.classList[add ? "add" : "remove"]("timeline-drag");
  };
  const finish = (keep: boolean, held = false) => {
    if (done) return;
    done = true;
    listen(false);
    if (!dragged) return;
    swallowNextClick(held);
    on.over(keep);
  };
  const others = (e: PointerEvent) => e.pointerId !== down.pointerId;
  function onMove(e: PointerEvent) {
    if (others(e)) return;
    if (!holds(e)) return finish(true);
    const by = e.clientX - down.clientX;
    if (!dragged && Math.abs(by) < DRAG_SLOP) return;
    dragged = true;
    on.move(by);
  }
  const onUp = (e: PointerEvent) => void (others(e) || finish(true));
  const onCancel = (e: PointerEvent) => void (others(e) || finish(false));
  function onKey(e: KeyboardEvent) {
    if (e.key !== "Escape") return;
    stop(e);
    finish(false, true);
  }
  listen(true);
  return () => finish(false, true);
}

function stop(e: Event) {
  e.preventDefault();
  e.stopImmediatePropagation();
}

/** Keeps the click of a drag just over from the page: it comes with the
 *  release, which is still to come if the button's `held`. */
function swallowNextClick(held: boolean) {
  const RELEASE = ["pointerup", "pointercancel", "pointerdown"];
  const soon = () => {
    for (const type of RELEASE) window.removeEventListener(type, soon, CAPTURE);
    setTimeout(() => window.removeEventListener("click", stop, CAPTURE));
  };
  window.addEventListener("click", stop, CAPTURE);
  if (!held) return soon();
  for (const type of RELEASE) window.addEventListener(type, soon, CAPTURE);
}
