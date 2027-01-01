// The search results' rows (Results.svelte), and a search's two answers.

import type { Fit, SearchHit, SearchResponse } from "./api";

/** What tells `hit`'s row from the others of its VOD: Svelte draws no list
 *  with a key twice. Its id is its first line's, and another match can begin
 *  in that line and run on into the next, so how many lines it has counts too
 *  (the search gives one hit for the same lines: crates/core search.rs). */
export const hitKey = (hit: Pick<SearchHit, "source" | "id" | "lines">) => `${hit.source}-${hit.id}-${hit.lines}`;

/** `hits` as the page lists them: by how they fit, the best first, and in
 *  each fit by VOD. They arrive in that order, so grouping consecutive runs is
 *  enough. A VOD is in each fit it has matches of. */
export function byFit<H extends Pick<SearchHit, "fit" | "vod_id">>(hits: H[]) {
  const fits: { fit: Fit; vods: { vodId: number; hits: H[] }[] }[] = [];
  for (const hit of hits) {
    if (fits.at(-1)?.fit !== hit.fit) fits.push({ fit: hit.fit, vods: [] });
    const vods = fits[fits.length - 1].vods;
    if (vods.at(-1)?.vodId !== hit.vod_id) vods.push({ vodId: hit.vod_id, hits: [] });
    vods[vods.length - 1].hits.push(hit);
  }
  return fits;
}

/** Runs searches in two parts, each `show`n as it comes: the matches as typed,
 *  which come soon, and then, if words are to be looked for apart (`more`), all
 *  there are, those first still. None as typed shows too, so that the last
 *  search's rows don't stay under the new words. The search whose results are
 *  up, run again (more of a VOD is transcribed, the library is reordered), is
 *  asked for all at once: no row goes and comes back. */
export function inTwo<Found extends SearchResponse>(show: (found: Found) => void) {
  let up: string | null = null;
  return {
    /** Runs `search` (its words and filter, as one string). An answer no
     *  longer `wanted` isn't shown, nor the rest asked for. */
    async run(search: string, ask: (exact: boolean) => Promise<Found>, wanted: () => boolean) {
      for (const exact of up === search ? [false] : [true, false]) {
        const found = await ask(exact);
        if (!wanted()) return;
        up = search;
        show(found);
        if (!found.more) return;
      }
    },
    /** No search's results are up now. */
    cleared() {
      up = null;
    },
  };
}
