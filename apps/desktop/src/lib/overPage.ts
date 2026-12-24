// What's open over the page (Modal.svelte, Popover.svelte), in the order it
// opened. One can come over another, as an offer of annotations does over
// Settings or over a chapter's title being written, and each listens for keys
// on the window: only the one opened last takes Escape, and only the dialog
// opened last keeps Tab. Pure: node --test apps/desktop/src/lib/overPage.test.mjs.

type Over = { dialog: boolean };
let open: Over[] = [];

/** Something opened over the page; `dialog`: a window that has the keys while
 *  it's up (a Modal), rather than a panel by its button (a Popover). */
export function opened(dialog: boolean) {
  const mine: Over = { dialog };
  open.push(mine);
  const last = (of: Over[]) => of[of.length - 1] === mine;
  return {
    /** Whether an Escape is for it: nothing opened over it since. */
    hasEscape: () => last(open),
    /** Whether Tab stays in it: no dialog opened over it since. */
    hasTab: () => last(open.filter((o) => o.dialog)),
    closed: () => void (open = open.filter((o) => o !== mine)),
  };
}
