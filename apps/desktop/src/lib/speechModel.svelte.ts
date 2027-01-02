// What transcribing downloads, as the page sees it: the speech model for the
// processor, or the GPU add-on, each a job in the list (desktop
// speech_model.rs). Before a transcription is asked for, the user is asked
// which to download, if one is needed and they haven't said (`whenReady`,
// which every button and key that transcribes goes through). A VOD's row and
// the transcript say what a request waits for, with Try again if it failed
// (VodRow.svelte, Transcript.svelte), and offer the processor for one the
// graphics card didn't take; the list itself is Jobs.svelte's.

import { api, events, type Job, type TranscriptionNeeds, type Vod } from "./api";
import { settings } from "./appSettings.svelte";
import { ask, choose } from "./ask";
import { DEMO } from "./demo";
import { formatBytes } from "./platform";
import { refusedBy, type Wait } from "./stretches";

class SpeechModel {
  /** The downloads in the list, one that failed among them. */
  #jobs = $state.raw<Job[]>([]);
  /** Bytes the processor still needs to transcribe (`processorNeeds`). */
  #left = $state<number | null>(null);
  #started = false;
  #asking: Promise<boolean> | null = null;

  /** Follows the downloads; the first caller starts it. */
  start() {
    if (this.#started || DEMO) return;
    this.#started = true;
    const take = (jobs: Job[]) => (this.#jobs = jobs.filter((j) => j.kind === "model" || j.kind === "addon"));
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

  /** The download `request` waits for, its audio here; null, none. One the
   *  graphics card didn't take waits for the speech model. */
  #awaitedBy(request: Pick<Vod, "status" | "error">): Job | null {
    if (request.status !== "ready") return null;
    const model = this.#jobs.find((j) => j.kind === "model");
    if (refusedBy(request) !== null) return model ?? null;
    const awaited = this.#jobs.filter((j) => j.awaited);
    return awaited.find((j) => j.error === null) ?? awaited[0] ?? null;
  }

  /** What `request` waits for, for `requestSays`; null, nothing that downloads. */
  wait(request: Pick<Vod, "status" | "error">): Wait {
    const job = this.#awaitedBy(request);
    return job && { what: job.kind === "addon" ? "GPU add-on" : "speech model", failed: job.error };
  }

  /** Downloads again what `request` waits for, which failed; how it goes shows as it goes. */
  retry(request: Pick<Vod, "status" | "error">) {
    const job = this.#awaitedBy(request);
    if (job) this.again(job.kind);
  }

  /** Downloads the speech model or the GPU add-on again, by its job. */
  again(kind: Job["kind"]) {
    const begun = kind === "addon" ? api.installGpuPack() : api.downloadSpeechModel();
    begun.catch((e) => console.error("speech model", e));
  }

  /** Reads what the processor still needs, for `useProcessor`: as a row offers it. */
  readLeft() {
    api.processorBytes().then(
      (bytes) => (this.#left = bytes),
      (e) => console.error("speech model", e),
    );
  }

  /** The button that has the processor do what the graphics card didn't take, with what it downloads first. */
  get useProcessor(): string {
    return this.#left ? `Use processor (${formatBytes(this.#left)})` : "Use processor";
  }

  /**
   * Does `run`, which asks for a transcription (one, or several at once), with
   * what it needs here or on its way; else the user is asked what to download,
   * and it runs once that has begun, or never, if they cancel. Asked for
   * meanwhile, others wait for the same answer: there's one question, however
   * many times T is pressed.
   */
  async whenReady<T>(run: () => Promise<T>): Promise<T | undefined> {
    this.#asking ??= this.#ask().finally(() => (this.#asking = null));
    return (await this.#asking) ? run() : undefined;
  }

  async #ask(): Promise<boolean> {
    const needs = await api.transcriptionNeeds();
    if (!needs) return true;
    const device = await this.#choose(needs);
    if (!device) return false;
    await settings.load();
    if (settings.value?.device !== device) {
      await settings.update({ device });
      // Not saved, it would download one and wait for the other.
      if (settings.error) throw settings.error;
    }
    await (device === "gpu" ? api.installGpuPack() : api.downloadSpeechModel());
    return true;
  }

  /** What the user picks of `needs`; null, neither. */
  async #choose({ processor_bytes, card }: TranscriptionNeeds): Promise<"cpu" | "gpu" | null> {
    const processor = `about ${formatBytes(processor_bytes)}`;
    if (!card) {
      const yes = await ask(`Transcribing needs a one-time download of ${processor}.`, "Download", "Cancel", "info");
      return yes ? "cpu" : null;
    }
    const [useCard, useProcessor] = ["Use graphics card", "Use processor"];
    const answer = await choose(
      "Transcribing needs a one-time download.\n\n" +
        `Your graphics card (${card.name}) is several times faster, and needs about ${formatBytes(card.bytes)}. ` +
        `Your processor needs ${processor}.`,
      useCard,
      useProcessor,
      "Cancel",
      "info",
    );
    return answer === null ? null : answer === useCard ? "gpu" : "cpu";
  }
}

export const speechModel = new SpeechModel();
