// The open edit's captions, on its timeline, from its pieces' transcripts
// (EditView.svelte): asked for again at each change to the edit, and to a
// VOD it uses (a stretch of it transcribed).

import { api, type Cue } from "./api";
import { edits } from "./edits.svelte";

export class EditCaptions {
  cues = $state.raw<Cue[]>([]);

  /** Reads them for as long as the component (or effect) it's made in lasts. */
  constructor() {
    // The edit itself: the list it is in is another at any edit's news.
    const edit = $derived(edits.open);
    $effect(() => {
      const id = edit?.id;
      void edit?.revision;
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
