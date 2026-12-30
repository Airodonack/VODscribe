// The search results' rows (Results.svelte).

import type { SearchHit } from "./api";

/** What tells `hit`'s row from the others of its VOD: Svelte draws no list
 *  with a key twice. Its id is its first line's, and another match can begin
 *  in that line and run on into the next, so how many lines it has counts too
 *  (the search gives one hit for the same lines: crates/core search.rs). */
export const hitKey = (hit: Pick<SearchHit, "source" | "id" | "lines">) => `${hit.source}-${hit.id}-${hit.lines}`;
