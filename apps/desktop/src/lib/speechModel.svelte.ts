// The speech model's download as the transcriptions waiting for it see it:
// a job in the list while it isn't here (desktop speech_model.rs). A VOD's
// row and the transcript say what a request waits for, and offer to try again
// (VodRow.svelte, Transcript.svelte); the list itself is Jobs.svelte's.

import { api, events, type Job } from "./api";
import { DEMO } from "./demo";
import type { ModelWait } from "./stretches";

class SpeechModel {
  /** Its job in the list: downloading, or failed; null with none. */
  #job = $state.raw<Job | null>(null);
  #started = false;

  /** Follows the download; the first caller starts it. */
  start() {
    if (this.#started || DEMO) return;
    this.#started = true;
    const take = (jobs: Job[]) => (this.#job = jobs.find((j) => j.kind === "model") ?? null);
    // News that comes before the first list is newer than it.
    let heard = false;
    events
      .jobs((jobs) => {
        heard = true;
        take(jobs);
      })
      .catch((e) => console.error("speech model", e));
    api.listJobs().then(
      (jobs) => {
        if (!heard) take(jobs);
      },
      (e) => console.error("speech model", e),
    );
  }

  /** What a transcription waits for it to do; null, nothing. */
  get wait(): ModelWait {
    if (!this.#job) return null;
    return this.#job.error === null ? "coming" : "failed";
  }

  /** Why it failed, if it did. */
  get error(): string | null {
    return this.#job?.error ?? null;
  }

  /** Tries it again; how it goes shows as it goes. */
  retry() {
    api.downloadSpeechModel(true).catch((e) => console.error("speech model", e));
  }
}

export const speechModel = new SpeechModel();
