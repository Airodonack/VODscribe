// VODscribe's own ffmpeg as it downloads, the first time a site's video is read
// on a computer whose ffmpeg is too old for that (crates/core tools.rs
// `ffmpeg_for_links`). What waits for it, with nothing of its own in yet, says
// so in place of what it does: it's over a hundred MB.

import { events } from "./api";

class FfmpegDownload {
  /** How far it is, 0..1; null when it isn't downloading. */
  progress = $state<number | null>(null);
  /** What's said by all that waits for it, in setup's words; null when it isn't downloading. */
  said = $derived(this.progress === null ? null : `Downloading ffmpeg, ${Math.round(this.progress * 100)}%`);
  #started = false;

  /** Follows it; the first caller starts it. */
  start() {
    if (this.#started) return;
    this.#started = true;
    events.ffmpegProgress((progress) => (this.progress = progress));
  }
}

export const ffmpeg = new FfmpegDownload();
