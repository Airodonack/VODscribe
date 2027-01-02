// What the library's list of jobs says (Jobs.svelte): the line under its
// button, and each job's line in the list. The jobs are desktop job_list.rs's.

import type { Job } from "./api";

const counted = (n: number, one: string, many: string) => `${n} ${n === 1 ? one : many}`;

const coming = (job: Job) => (job.error === null ? "Downloading" : "Couldn't download");

/** The button's line: the clips being made, the edits being rendered, then
 *  what's being erased, then the edits being transcribed, then what's being
 *  received, then the speech model, then Deno, then the GPU add-on, a newer
 *  ffmpeg or Deno said before that ("Making 2
 *  clips · Rendering 1 edit · Erasing 1 removed VOD · Transcribing 1 edit ·
 *  Receiving 1 file · Downloading the speech model · Downloading the YouTube
 *  helper · Downloading the GPU add-on"); empty with no jobs. A speech model
 *  or GPU add-on that failed to download says so. `ffmpeg` (what's said while that
 *  downloads: ffmpeg.svelte.ts) comes first of all if one waits for it: a long
 *  line is cut at its end, and its percent would be. */
export function summary(jobs: Job[], ffmpeg: string | null = null): string {
  const of = (kind: Job["kind"]) => jobs.filter((j) => j.kind === kind).length;
  const [clips, edits, erasing, receiving] = [of("clip"), of("edit"), of("erase"), of("receive")];
  const parts = [];
  if (ffmpeg && jobs.some(footageToCome)) parts.push(ffmpeg);
  if (clips) parts.push(`Making ${counted(clips, "clip", "clips")}`);
  if (edits) parts.push(`Rendering ${counted(edits, "edit", "edits")}`);
  if (erasing) parts.push(`Erasing ${counted(erasing, "removed VOD", "removed VODs")}`);
  if (of("transcribe")) parts.push(`Transcribing ${counted(of("transcribe"), "edit", "edits")}`);
  if (receiving) parts.push(`Receiving ${counted(receiving, "file", "files")}`);
  const model = jobs.find((j) => j.kind === "model");
  if (model) parts.push(`${coming(model)} the speech model`);
  if (of("deno")) parts.push("Downloading the YouTube helper");
  const newer = jobs.find((j) => j.kind === "newer");
  if (newer) parts.push(`Downloading a newer ${newer.id === 0 ? "video reader" : "YouTube helper"}`);
  const addon = jobs.find((j) => j.kind === "addon");
  if (addon) parts.push(`${coming(addon)} the GPU add-on`);
  return parts.join(" · ");
}

/** Whether `job` is a clip or an edit begun, none of it made yet: its
 *  footage may be to come, and that waits for an ffmpeg downloading. */
const footageToCome = (job: Job) => job.running && (job.kind === "clip" || job.kind === "edit") && !job.progress;

/** A job's line under its name: what it's doing and how far, that it waits, its
 *  turn or for ffmpeg (`ffmpeg`, as in `summary`), or why it failed. */
export function jobLine(job: Job, ffmpeg: string | null = null): string {
  if (job.error !== null) return `Failed · ${job.error}`;
  if (!job.running) return "Waiting";
  if (ffmpeg && footageToCome(job)) return ffmpeg;
  const doing = {
    erase: "Erasing",
    transcribe: "Transcribing",
    edit: "Rendering",
    receive: "Receiving",
    clip: "Making the clip",
    model: "Downloading",
    deno: "Downloading",
    newer: "Downloading",
    addon: "Downloading",
  }[job.kind];
  return job.progress === null ? `${doing}…` : `${doing} · ${Math.round(job.progress * 100)}%`;
}

/** What pointing at a job's Cancel says: what comes of it, where that isn't plain. */
export function cancelHint({ kind, awaited }: Pick<Job, "kind" | "awaited">): string {
  if (kind === "erase") return "Cancel: the rest is erased when VODscribe next starts";
  if (kind === "model" || awaited) return "Cancel: transcriptions waiting for it are paused";
  if (kind === "deno") return "Cancel: it downloads when VODscribe next starts";
  if (kind === "newer") return "Cancel: the one you have stays in use";
  return "Cancel";
}

/** Whether `job` is of a queue beside the clips': an erasure or a transcription. */
export const isBeside = (job: Job) => job.kind === "erase" || job.kind === "transcribe";

/** The clips and edits waiting, in their order: the ones that can be dragged
 *  (files being received and downloads never wait). */
export const waitingJobs = (jobs: Job[]) => jobs.filter((j) => (j.kind === "clip" || j.kind === "edit") && !j.running);

/** The ids of the clips and edits waiting, in their order. */
export const waitingIds = (jobs: Job[]) => waitingJobs(jobs).map((j) => j.id);

/** `jobs` with the clips and edits waiting put in the order of `ids` (as dragged), till the news says so. */
export function inOrder(jobs: Job[], ids: number[]): Job[] {
  const waiting = waitingJobs(jobs);
  const moved = ids.map((id) => waiting.find((j) => j.id === id)).filter((j) => j !== undefined);
  let next = 0;
  return jobs.map((j) => (waiting.includes(j) && moved.length === waiting.length ? moved[next++] : j));
}
