// A VOD's captions over the app's own player's picture: a file's
// (NativePlayer.svelte), or a site's under its player (embedBridge.ts).
// Nothing of the page can draw there, so the screen does (screenOverlay.ts).

import { captions } from "./captions.svelte";
import { cueAt } from "./media";
import { prefs } from "./playerPrefs.svelte";
import * as overlay from "./screenOverlay";

/** The player's box, in CSS pixels, and whether it's full screen. */
export interface Box {
  width: number;
  height: number;
  fullscreen: boolean;
}

/** Box `el` as it is now. */
export function boxOf(el: HTMLElement): Box {
  const { width, height } = el.getBoundingClientRect();
  return { width, height, fullscreen: !!el.closest(".fullscreen") };
}

/** VOD `vodId`'s captions over the picture, until `stop`. Read again as the
 *  VOD changes (captions.svelte.ts), so one opened before it's transcribed
 *  shows its captions once it is. */
export function pictureCaption(vodId: number) {
  const unwatch = captions.watch(vodId);
  // What's drawn: `show` is called each frame, and draws only what's new.
  let drawn = "";
  return {
    /** Shows the caption at `time` in `box`, if captions are on: above
     *  `clear` pixels at the bottom (a site's controls), or `note` in its
     *  place while there's one. */
    show(time: number, box: Box, { clear = 0, note = null }: { clear?: number; note?: string | null } = {}) {
      const { width, height, fullscreen } = box;
      const sized = width > 0 && height > 0;
      const text = sized && !note && prefs.captions ? (cueAt(captions.of(vodId), time)?.text ?? null) : null;
      const key = JSON.stringify([sized && note, text, width, height, fullscreen, clear]);
      if (key === drawn) return;
      drawn = key;
      if (sized && note) overlay.show(overlay.hint(note, width, height));
      else overlay.show(text ? overlay.caption(text, width, height, fullscreen, clear) : null);
    },
    /** Nothing over the picture any more. */
    stop() {
      unwatch();
      overlay.show(null);
    },
  };
}
