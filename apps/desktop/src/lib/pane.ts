// Whether there's a chapters and highlights pane for what's open, and whether
// it's open (App.svelte): a column on a wide window, the transcript's tab on a
// narrow one. With only chapters removed from an edit to put back, the pane is
// there but closed, so its edge, its key and its tab open it; one open as the
// last was removed stays open. Either is for that edit until it's left, and
// changes nothing of the choice remembered (`Now.hidden`).

export interface Pane {
  /** The document it's for (`docKey`), if one is open and its marks read. */
  doc: string | null;
  /** Whether there's one: chapters or highlights, or some removed to put back. */
  shown: boolean;
  open: boolean;
  /** All it has is what's removed from the edit. */
  onlyRemoved: boolean;
  /** The user opened it for this edit as it had only that. */
  byHand: boolean;
}

export const NO_PANE: Pane = { doc: null, shown: false, open: false, onlyRemoved: false, byHand: false };

/** What's open now, for `paneNow`. */
export interface Now {
  doc: string | null;
  /** Its marks are being read: the pane stays as it was, so the centre isn't
   *  laid out twice, wide and then narrow again. */
  reading: boolean;
  /** Any chapters or highlights shown, and any removed to put back. */
  marks: boolean;
  removed: boolean;
  /** The choice remembered: the column hidden, or the transcript the tab open. */
  hidden: boolean;
}

/** The pane as it is `now`, and `was`. */
export function paneNow(was: Pane, now: Now): Pane {
  const { doc } = now;
  if (doc === null) return NO_PANE;
  if (now.reading) return was;
  const same = was.doc === doc;
  const byHand = same && was.byHand;
  if (now.marks) return { doc, shown: true, open: !now.hidden || byHand, onlyRemoved: false, byHand };
  if (now.removed) return { doc, shown: true, open: same && was.open, onlyRemoved: true, byHand };
  return { ...NO_PANE, doc };
}

/** `pane` opened or closed by the user. */
export function paneSet(pane: Pane, open: boolean): Pane {
  return { ...pane, open, byHand: open && pane.onlyRemoved };
}
