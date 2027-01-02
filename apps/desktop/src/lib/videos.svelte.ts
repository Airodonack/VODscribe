// Whole videos of YouTube, Twitch and Kick VODs downloaded on request, to play
// (and clip) here (src-tauri videos.rs): which are downloading, how far, and
// which failed. Their rows show it (VodRow.svelte).

import { SvelteMap, SvelteSet } from "svelte/reactivity";
import { api, events, type VideosLeft } from "./api";
import { DEMO } from "./demo";

/** Why a download failed, as the page says it: after "Couldn't download the video: ", which says already what the
 *  app does of a reason it has no words of its own for (crates/core fetch.rs `clean_error`), and before what to do. */
const why = (error: string) => error.replace(/^Couldn't get this video: /, "").replace(/[^.!?…]$/, "$&.");

class VideoDownloads {
  /** How far each download is, 0..1 (0 while waiting its turn). */
  progress = new SvelteMap<number, number>();
  /** Why a download failed, by VOD. */
  errors = new SvelteMap<number, string>();
  /** The VODs whose download plays only once it's all in: not streamed as
   *  it comes, so the timeline can't say how far it is. */
  playsOnceIn = new SvelteSet<number>();
  #started = false;

  /** Follows the downloads; the first caller starts it. */
  start() {
    if (this.#started || DEMO) return;
    this.#started = true;
    // Those heard of before the list answers: their news is newer than it (on
    // Linux an event from another thread can overtake an answer, page.rs), so
    // one that ended meanwhile isn't shown waiting again.
    const heard = new Set<number>();
    events.videoProgress(({ id, progress, error, streamed }) => {
      heard.add(id);
      if (progress === null) this.progress.delete(id);
      else this.progress.set(id, progress);
      if (progress === null || streamed) this.playsOnceIn.delete(id);
      else this.playsOnceIn.add(id);
      if (error) this.errors.set(id, why(error));
    });
    api.videoDownloads().then(
      (ids) => ids.forEach((id) => heard.has(id) || this.progress.has(id) || this.progress.set(id, 0)),
      (e) => console.error("video downloads", e),
    );
  }

  /** Downloads VOD `id`'s video, at most `height` tall (else the Storage setting). */
  async keep(id: number, height?: number) {
    this.errors.delete(id);
    this.progress.set(id, 0);
    try {
      await api.keepVideo(id, height);
    } catch (e) {
      this.progress.delete(id);
      this.errors.set(id, why(String(e)));
    }
  }

  stop(id: number) {
    api.stopVideo(id).catch((e) => this.errors.set(id, String(e)));
  }
}

export const videoDownloads = new VideoDownloads();

/** What Delete all downloaded videos asks of the `count` among them that other apps were given once, a paragraph
 *  of its own; empty if none. VODscribe can't know whether those apps use them still, and they go too. */
export function givenAsks(count: number): string {
  if (!count) return "";
  const were =
    count === 1
      ? "1 of them was once dragged into another app, which may still be using the file."
      : `${count} of them were once dragged into other apps, which may still be using the files.`;
  return `\n\n${were}`;
}

/** What Settings says of the videos Delete all downloaded videos left, if any. */
export function videosLeft({ stopping, coming, unkept, given }: VideosLeft): string | null {
  const notes: string[] = [];
  if (stopping)
    notes.push(
      `${stopping} kept: ${stopping === 1 ? "its transcription is" : "their transcriptions are"} still stopping. Try again in a moment.`,
    );
  if (unkept)
    notes.push(
      `${unkept} kept: what your edits use of ${unkept === 1 ? "it" : "them"} couldn't be kept (a full disk, say, or one that isn't connected). Try again later.`,
    );
  if (coming)
    notes.push(
      coming === 1
        ? "1 is still to come: transcribing its VOD downloads it."
        : `${coming} are still to come: transcribing their VODs downloads them.`,
    );
  if (given)
    notes.push(
      given === 1
        ? "1 video once dragged into another app stays in the videos folder, as that app may still be using it. Delete it there if you don't need it."
        : `${given} videos once dragged into other apps stay in the videos folder, as those apps may still be using them. Delete them there if you don't need them.`,
    );
  return notes.join(" ") || null;
}
