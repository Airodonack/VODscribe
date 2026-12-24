// What the library's list of jobs says (Jobs.svelte): the line under its
// button, and each job's line in the list. The jobs are desktop job_list.rs's.

import type { Job } from "./api";

const counted = (n: number, one: string, many: string) => `${n} ${n === 1 ? one : many}`;

/** The button's line: the clips being made, the edits being rendered, then
 *  what's being erased, then what's being received, then the GPU add-on
 *  ("Making 2 clips · Rendering 1 edit · Erasing 1 removed VOD · Receiving
 *  1 file · Downloading the GPU add-on"); empty with no jobs. `ffmpeg` (what's
 *  said while that downloads: ffmpeg.svelte.ts) comes first of all if one waits
 *  for it: a long line is cut at its end, and its percent would be. */
export function summary(jobs: Job[], ffmpeg: string | null = null): string {
  const of = (kind: Job["kind"]) => jobs.filter((j) => j.kind === kind).length;
  const [clips, edits, erasing, receiving] = [of("clip"), of("edit"), of("erase"), of("receive")];
  const parts = [];
  if (ffmpeg && jobs.some(footageToCome)) parts.push(ffmpeg);
  if (clips) parts.push(`Making ${counted(clips, "clip", "clips")}`);
  if (edits) parts.push(`Rendering ${counted(edits, "edit", "edits")}`);
  if (erasing) parts.push(`Erasing ${counted(erasing, "removed VOD", "removed VODs")}`);
  if (receiving) parts.push(`Receiving ${counted(receiving, "file", "files")}`);
  if (of("addon")) parts.push("Downloading the GPU add-on");
  return parts.join(" · ");
}

/** Whether `job` is a clip or an edit begun, none of it made yet: its
 *  footage may be to come, and that waits for an ffmpeg downloading. */
const footageToCome = (job: Job) => job.running && (job.kind === "clip" || job.kind === "edit") && !job.progress;

/** A job's line under its name: what it's doing and how far, or that it waits,
 *  its turn or for ffmpeg (`ffmpeg`, as in `summary`). */
export function jobLine(job: Job, ffmpeg: string | null = null): string {
  if (!job.running) return "Waiting";
  if (ffmpeg && footageToCome(job)) return ffmpeg;
  const doing = {
    erase: "Erasing",
    edit: "Rendering",
    receive: "Receiving",
    clip: "Making the clip",
    addon: "Downloading",
  }[job.kind];
  return job.progress === null ? `${doing}…` : `${doing} · ${Math.round(job.progress * 100)}%`;
}

/** The clips and edits waiting, in their order: the ones that can be dragged
 *  (files being received and the GPU add-on never wait). */
export const waitingJobs = (jobs: Job[]) => jobs.filter((j) => j.kind !== "erase" && !j.running);

/** The ids of the clips and edits waiting, in their order. */
export const waitingIds = (jobs: Job[]) => waitingJobs(jobs).map((j) => j.id);

/** `jobs` with the clips and edits waiting put in the order of `ids` (as dragged), till the news says so. */
export function inOrder(jobs: Job[], ids: number[]): Job[] {
  const waiting = waitingJobs(jobs);
  const moved = ids.map((id) => waiting.find((j) => j.id === id)).filter((j) => j !== undefined);
  let next = 0;
  return jobs.map((j) => (waiting.includes(j) && moved.length === waiting.length ? moved[next++] : j));
}
