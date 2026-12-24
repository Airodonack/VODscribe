// The open edit's waveform (EditView.svelte): each stretch it plays, of its
// VOD's levels, where it is on the edit's timeline. A VOD's levels are read
// once, and again as it changes: a site's come with the audio fetched to
// transcribe it.

import { api, events } from "./api";
import { PEAKS_RATE } from "./media";

/** A stretch an edit plays: of VOD `vodId`, from `from`, `length` long (seconds). */
export interface Heard {
  vodId: number;
  from: number;
  length: number;
}

export class EditWaveform {
  levels = $state.raw<Uint8Array>(new Uint8Array());

  /** Reads them for as long as the component (or effect) it's made in lasts;
   *  `heard`, what the edit plays, is followed as it changes. */
  constructor(heard: () => Heard[]) {
    // Each VOD's levels as last read, and the newest read of them.
    const read = new Map<number, Uint8Array>();
    const peaksOf = new Map<number, Promise<Uint8Array>>();
    // The changes to VODs whose levels were read.
    let news = $state(0);
    $effect(() => {
      const listening = events.vod((vod) => {
        if (peaksOf.delete(vod.id)) news++;
      });
      return () => void listening.then((stop) => stop());
    });
    let stretches: Heard[] = [];
    $effect(() => {
      void news;
      stretches = heard();
      for (const { vodId } of stretches) {
        if (peaksOf.has(vodId)) continue;
        const got = api.peaks(vodId).catch(() => new Uint8Array());
        peaksOf.set(vodId, got);
        got.then((levels) => {
          if (peaksOf.get(vodId) !== got) return;
          read.set(vodId, levels);
          show();
        });
      }
      show();
    });
    // What's read so far: a long recording's, minutes to read the first
    // time, holds up no other's.
    const show = () => {
      const total = stretches.reduce((sum, s) => sum + s.length, 0);
      const all = new Uint8Array(Math.round(total * PEAKS_RATE));
      let at = 0;
      for (const { vodId, from, length } of stretches) {
        // From its own time to the next one's: each length rounded by itself
        // would add up, and draw the last pieces' seconds away from them.
        const start = Math.round(at * PEAKS_RATE);
        at += length;
        const first = Math.floor(from * PEAKS_RATE);
        const levels = read.get(vodId)?.subarray(first, first + Math.round(at * PEAKS_RATE) - start);
        if (levels) all.set(levels, start);
      }
      this.levels = all.some((l) => l > 0) ? all : new Uint8Array();
    };
  }
}
