// The open edit's captions, on its timeline, from its pieces' transcripts
// (EditView.svelte): asked for again at each change to its pieces, and to a
// VOD it uses (a stretch of it transcribed).

import { api, type Cue } from "./api";
import { edits } from "./edits.svelte";

export class EditCaptions {
  cues = $state.raw<Cue[]>([]);

  /** Reads them for as long as the component (or effect) it's made in lasts. */
  constructor() {
    // Only its id: the edit is another at each news of it, a mark's too.
    const open = $derived(edits.open?.id);
    // Another edit's go at once, not when its own are read.
    $effect(() => {
      void open;
      this.cues = [];
    });
    $effect(() => {
      const id = open;
      void edits.pieces;
      void edits.vodNews;
      if (id === undefined) return;
      // An answer that comes after a newer read was asked for is let go.
      let stale = false;
      api.editCaptions(id).then(
        (cues) => !stale && (this.cues = cues),
        (e) => console.error("captions", e),
      );
      return () => (stale = true);
    });
  }
}
