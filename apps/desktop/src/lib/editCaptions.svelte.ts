// The open edit's captions, on its timeline, from its pieces' transcripts
// (EditView.svelte): asked for again at each change to its pieces, and to a
// VOD it uses (a stretch of it transcribed), one read at a time and the
// newest winning (latest.ts), so nudges a held key makes don't line up reads.
// While captions are off, only whether there are any.

import { api, type Cue } from "./api";
import { edits } from "./edits.svelte";
import { latest } from "./latest";
import { prefs } from "./playerPrefs.svelte";

export class EditCaptions {
  cues = $state.raw<Cue[]>([]);

  /** Reads them for as long as the component (or effect) it's made in lasts. */
  constructor() {
    // Only its id: the edit is another at each news of it, a mark's too.
    const open = $derived(edits.open?.id);
    const reads = latest<number, Cue[]>({
      fetch: (id) => api.editCaptions(id, prefs.captions),
      got: (cues) => (this.cues = cues),
      failed: (e) => console.error("captions", e),
    });
    // Another edit's go at once, not when its own are read.
    $effect(() => {
      void open;
      this.cues = [];
    });
    $effect(() => {
      const id = open;
      void edits.pieces;
      void edits.vodNews;
      void prefs.captions;
      if (id === undefined) reads.clear();
      else reads.want(id);
    });
    // Closed: an answer still on its way is let go.
    $effect(() => () => reads.clear());
  }
}
