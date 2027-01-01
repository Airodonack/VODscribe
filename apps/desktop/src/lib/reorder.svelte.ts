// Drag-to-reorder for a vertical list of rows keyed by id, with the library's
// move keys (keymap.ts `library.rowUp`, `library.rowDown`: Alt+↑/↓ unless
// changed) as the keyboard equivalent.
//
// The list reorders live as the dragged row passes its neighbours' midpoints,
// and the dragged row follows the pointer. Layout positions come from
// offsetTop, which ignores the transforms of rows that are still gliding
// (the list uses animate:reorder.glide). offsetTop is measured from the
// nearest positioned ancestor, so the list must be positioned (e.g.
// relative). Items can be added or removed mid-drag: new
// ones go on top, as they do in the library.

import { flip } from "svelte/animate";
import { tick } from "svelte";
import { edgeStep } from "./edgeScroll";
import { is } from "./keys.svelte";
import { lessMotion } from "./motion";

interface Drag {
  id: number;
  order: number[];
  moved: boolean;
  /** How far the dragged row is drawn from its slot, in px. */
  dy: number;
}

/** How long a row that's moved takes to its new place, in ms. */
const GLIDE = 150;
/** Pointer travel before a press counts as a drag rather than a click. */
const THRESHOLD = 4;

export class Reorder {
  /** The scrolling list element (`bind:this`). */
  list: HTMLElement | undefined = undefined;
  /** Each row's element by id (`bind:this`). */
  rows: Record<number, HTMLElement | null> = {};
  #drag = $state<Drag | null>(null);
  #suppressClick = false;
  /** The rows a drag or key press has moved, till the last of them has its place. */
  #moved = new Set<number>();
  #settled: ReturnType<typeof setTimeout> | undefined;

  /**
   * @param ids the items' ids in their current order
   * @param commit called with the new order when a drag or key press changes it
   */
  constructor(
    private ids: () => number[],
    private commit: (ids: number[]) => void,
  ) {}

  /** The ids in display order, which is the live order during a drag. */
  get order(): number[] {
    return this.#drag?.moved ? this.#drag.order : this.ids();
  }

  /** Whether row `id` is the one being dragged. */
  lifted(id: number) {
    return !!this.#drag?.moved && this.#drag.id === id;
  }

  /** The transform that keeps the dragged row under the pointer. */
  transform(id: number) {
    return this.lifted(id) ? `translateY(${this.#drag!.dy}px)` : null;
  }

  /**
   * The list's animation (`animate:reorder.glide={id}`): the rows a drag or key
   * press moves glide to their places. The others go there at once: when a row
   * grows, comes or goes, all those under it move, and each one still gliding
   * at the next such change costs a layout of the whole list. None does with
   * less motion asked for.
   */
  glide = (row: Element, places: { from: DOMRect; to: DOMRect }, id: number) =>
    // The dragged row follows the pointer.
    this.#moved.has(id) && !this.lifted(id) && !lessMotion() ? flip(row, places, { duration: GLIDE }) : { duration: 0 };

  /** Rows `ids` are being moved: they glide. */
  #moves(...ids: number[]) {
    for (const id of ids) this.#moved.add(id);
    clearTimeout(this.#settled);
    this.#settled = setTimeout(() => this.#moved.clear(), GLIDE);
  }

  /** Swallows the click that ends a drag, so it doesn't also select the row (use as onclickcapture). */
  clickCapture = (e: MouseEvent) => {
    if (this.#suppressClick) {
      e.stopPropagation();
      e.preventDefault();
    }
  };

  /** `order` minus ids removed since it was taken, plus any added (on top). */
  #reconcile(order: number[]) {
    const ids = this.ids();
    const kept = order.filter((id) => ids.includes(id));
    return [...ids.filter((id) => !kept.includes(id)), ...kept];
  }

  /** Starts tracking a press on row `id`; it becomes a drag once the pointer moves. */
  start(e: PointerEvent, id: number) {
    const list = this.list;
    const row = this.rows[id];
    if (e.button !== 0 || this.ids().length < 2 || !list || !row) return;
    if (row.offsetParent !== list)
      console.warn("Reorder: the list must be positioned, or rows land in the wrong place");
    const startY = e.clientY;
    const grab = e.clientY - row.getBoundingClientRect().top;
    let pointerY = startY;
    let frame = 0;
    this.#drag = { id, order: this.ids(), moved: false, dy: 0 };

    const step = () => {
      const drag = this.#drag;
      if (!drag) return;
      const order = this.#reconcile(drag.order);
      if (order.length !== drag.order.length || order.some((x, i) => x !== drag.order[i])) drag.order = order;
      const self = this.rows[drag.id];
      if (!order.includes(drag.id) || !self) return end();

      const box = list.getBoundingClientRect();
      list.scrollTop += edgeStep(pointerY, box.top, box.bottom);

      // The pointer in the list's content coordinates.
      const y = pointerY - box.top + list.scrollTop;
      // Rows that haven't rendered yet have no midpoint, so they're never swapped with.
      const mid = (x: number) => {
        const el = this.rows[x];
        return el ? el.offsetTop + el.offsetHeight / 2 : NaN;
      };
      const top = y - grab;
      const bottom = top + self.offsetHeight;
      const o = drag.order;
      const i = o.indexOf(drag.id);
      if (i > 0 && top < mid(o[i - 1])) {
        this.#moves(o[i - 1]);
        [o[i - 1], o[i]] = [o[i], o[i - 1]];
      } else if (i < o.length - 1 && bottom > mid(o[i + 1])) {
        this.#moves(o[i + 1]);
        [o[i + 1], o[i]] = [o[i], o[i + 1]];
      }
      tick().then(() => {
        const el = this.#drag && this.rows[this.#drag.id];
        if (this.#drag && el) this.#drag.dy = y - grab - el.offsetTop;
      });
      frame = requestAnimationFrame(step);
    };

    const move = (e: PointerEvent) => {
      pointerY = e.clientY;
      const drag = this.#drag;
      if (drag && !drag.moved && Math.abs(pointerY - startY) > THRESHOLD) {
        drag.moved = true;
        document.body.classList.add("dragging");
        frame = requestAnimationFrame(step);
      }
    };

    const end = () => {
      cancelAnimationFrame(frame);
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", end);
      window.removeEventListener("pointercancel", end);
      document.body.classList.remove("dragging");
      const drag = this.#drag;
      if (drag?.moved) {
        this.#suppressClick = true;
        setTimeout(() => (this.#suppressClick = false));
        // Let go of between two places, it glides to its own.
        this.#moves(drag.id);
        const order = this.#reconcile(drag.order);
        const ids = this.ids();
        if (order.some((x, i) => x !== ids[i])) this.commit(order);
      }
      this.#drag = null;
    };

    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", end);
    window.addEventListener("pointercancel", end);
  }

  /** A move key moves row `id` one place, unless it's at that end of the
   *  list. Returns whether `e` was one: nothing else is to answer it. */
  key(e: KeyboardEvent, id: number): boolean {
    const by = is(e, "library.rowUp") ? -1 : is(e, "library.rowDown") ? 1 : 0;
    if (!by) return false;
    e.preventDefault();
    const order = this.ids();
    const i = order.indexOf(id);
    const j = i + by;
    if (i < 0 || j < 0 || j >= order.length) return true;
    [order[i], order[j]] = [order[j], order[i]];
    this.#moves(order[i], order[j]);
    this.commit(order);
    return true;
  }
}
