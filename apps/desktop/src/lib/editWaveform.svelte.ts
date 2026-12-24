// The open edit's waveform (EditView.svelte): each stretch it plays, of its
// VOD's levels, end to end. A VOD's levels are read once, and again as it
// changes: a site's come with the audio fetched to transcribe it.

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
    const peaksOf = new Map<number, Promise<Uint8Array>>();
    // The changes to VODs whose levels were read.
    let news = $state(0);
    $effect(() => {
      const listening = events.vod((vod) => {
        if (peaksOf.delete(vod.id)) news++;
      });
      return () => void listening.then((stop) => stop());
    });
    let asked = 0;
    $effect(() => {
      void news;
      const mine = ++asked;
      Promise.all(
        heard().map(({ vodId, from, length }) => {
          let got = peaksOf.get(vodId);
          if (!got) peaksOf.set(vodId, (got = api.peaks(vodId).catch(() => new Uint8Array())));
          return got.then((levels) => {
            const n = Math.max(0, Math.round(length * PEAKS_RATE));
            const first = Math.floor(from * PEAKS_RATE);
            const part = new Uint8Array(n);
            part.set(levels.subarray(first, first + n));
            return part;
          });
        }),
      ).then((parts) => {
        if (mine !== asked) return;
        const all = new Uint8Array(parts.reduce((n, p) => n + p.length, 0));
        let at = 0;
        for (const p of parts) {
          all.set(p, at);
          at += p.length;
        }
        this.levels = all.some((l) => l > 0) ? all : new Uint8Array();
      });
    });
  }
}
