// The focus of a panel opened over the page (Popover.svelte). It's last in
// the page, after every line of the transcript, so Tab from what opened it
// doesn't come to it: opened by a key, or asking something that must be
// answered, it takes the focus, and what had it gets it back once it closes.
// The panel itself has it, not its first control: a key still held, or a
// Space meant for the player, mustn't press Cancel. Tab goes on to that one.
// node --test apps/desktop/src/lib/Popover.test.mjs

import { tick } from "svelte";

/** Whether a key was pressed last, not the pointer: what opens now, a key opened. */
let byKey = false;
if (typeof window !== "undefined") {
  window.addEventListener("keydown", () => (byKey = true), true);
  window.addEventListener("pointerdown", () => (byKey = false), true);
}

const nothingHasIt = () => !document.activeElement || document.activeElement === document.body;

/** As a panel opens; `asks`: it's a question. */
export class PanelFocus {
  /** What had the focus before. */
  #before = document.activeElement as HTMLElement | null;
  #takes: boolean;
  #panel: HTMLElement | undefined;

  constructor(asks: boolean) {
    this.#takes = asks || byKey;
  }

  /** It's drawn: the focus goes into it, unless what's in it has taken it (a menu's first choice). */
  drawn(panel: HTMLElement | undefined) {
    this.#panel = panel;
    if (!this.#takes || !panel || panel.contains(document.activeElement)) return;
    // Only now can it have the focus: one a click opened would get it from a
    // click on its words (on a Mac, on its buttons too), and the player's keys with it.
    panel.tabIndex = -1;
    panel.focus({ preventScroll: true });
  }

  /** It closes, and is still in the page: a focus in it would go with it. One
   *  a click put there, in a panel a click opened, isn't given back: the keys
   *  are the player's again. Nor is what gets it scrolled to: a transcript's
   *  line clicked a while ago mustn't take the reader back there. */
  closing() {
    if (!(this.#takes || byKey) || !this.#panel?.contains(document.activeElement)) return;
    const to = this.#before;
    void tick().then(() => {
      if (to?.isConnected && nothingHasIt()) to.focus({ preventScroll: true });
    });
  }
}
