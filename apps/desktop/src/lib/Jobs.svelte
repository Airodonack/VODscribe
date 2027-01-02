<script lang="ts">
  // The jobs under way, at the bottom of the library (as a file manager
  // shows its copies): the clips and edits being made, one at a time, the
  // removed VODs being erased and the edits being transcribed beside them,
  // files dropped on the window being received, and the speech model, the
  // YouTube helper (Deno) and the GPU add-on downloading (desktop
  // job_list.rs). A line says what's going on, with the progress of what's
  // being made; clicked, it opens the list above it: each job with its name,
  // what it's doing and how far, and Cancel; past three, "N more" shows the
  // rest. The clips and edits waiting can be dragged into another order. A
  // speech model or GPU add-on that didn't download stays, with why and Try again. Shown
  // only while there's something to show.
  import { onMount } from "svelte";
  import { api, events, type Job } from "./api";
  import { DEMO } from "./demo";
  import { ffmpeg } from "./ffmpeg.svelte";
  import Icon from "./Icon.svelte";
  import { cancelHint, inOrder, isBeside, jobLine, summary, waitingIds, waitingJobs } from "./jobs";
  import Popover from "./Popover.svelte";
  import Progress from "./Progress.svelte";
  import { Reorder } from "./reorder.svelte";
  import { speechModel } from "./speechModel.svelte";
  import Spinner from "./Spinner.svelte";

  let jobs = $state<Job[]>([]);
  let open = $state(false);
  let button = $state<HTMLElement>();
  let width = $state(260);

  onMount(() => {
    // The web demo makes nothing.
    if (DEMO) return;
    let stop: (() => void) | undefined;
    let gone = false;
    // News that comes before the first list is newer than it.
    let heard = false;
    events
      .jobs((list) => {
        heard = true;
        jobs = list;
      })
      .then(
        (u) => (gone ? u() : (stop = u)),
        () => {},
      );
    api.listJobs().then(
      (list) => !heard && (jobs = list),
      () => {},
    );
    return () => {
      gone = true;
      stop?.();
    };
  });

  // With nothing left, the list closes with its button.
  $effect(() => {
    if (!jobs.length) open = false;
  });

  /** How many the list shows until "N more" is clicked. */
  const SHOWN = 3;
  // All shown once "N more" is clicked, till the list closes.
  let expanded = $state(false);
  $effect(() => {
    if (!open) expanded = false;
  });

  // Those begun, one that failed among them.
  const running = $derived(jobs.filter((j) => j.kind !== "erase" && (j.running || j.error !== null)));
  /** The one whose progress the button shows. */
  const first = $derived(running.find((j) => j.running));
  // Erasures, and the transcriptions waiting: neither can be dragged.
  const beside = $derived(jobs.filter((j) => isBeside(j) && !(j.kind === "transcribe" && j.running)));
  const byId = $derived(new Map(waitingJobs(jobs).map((j) => [j.id, j])));

  // The clips and edits waiting, dragged into another order: shown so at
  // once, and the queue told.
  const reorder = new Reorder(
    () => waitingIds(jobs),
    (ids) => {
      jobs = inOrder(jobs, ids);
      void api.reorderJobs(ids).catch((e) => console.error("reorder jobs", e));
    },
  );
  const waiting = $derived(reorder.order.map((id) => byId.get(id)).filter((j) => j !== undefined));

  // Folded, the first three: those being made, then those waiting, then
  // those beside them (erased, or to be transcribed). The waiting ones
  // folded away aren't drawn, so a dragged row goes no further than the last shown (Reorder skips rows
  // that aren't drawn).
  const hidden = $derived(expanded ? 0 : Math.max(0, jobs.length - SHOWN));
  const shownRunning = $derived(expanded ? running : running.slice(0, SHOWN));
  const shownWaiting = $derived(expanded ? waiting : waiting.slice(0, SHOWN - shownRunning.length));
  const shownBeside = $derived(expanded ? beside : beside.slice(0, SHOWN - shownRunning.length - shownWaiting.length));

  // It leaves the list with the news that it's out of the queue (one being
  // made, once its ffmpeg has ended).
  const cancel = (job: Job) => void api.cancelJob(job.kind, job.id).catch((e) => console.error("cancel job", e));
  // Only what transcribing downloads fails and stays; the news says how it goes.
  const retry = (job: Job) => speechModel.again(job.kind);
</script>

{#snippet inner(job: Job)}
  <span class="text">
    <span class="label" title={job.label}>{job.label}</span>
    {#if job.error === null}
      <span class="muted line">{jobLine(job, ffmpeg.said)}</span>
    {:else}
      <span class="error-text line" role="alert">{jobLine(job, ffmpeg.said)}</span>
    {/if}
    {#if job.running}
      <Progress thin value={job.progress ?? 0} indeterminate={job.progress === null} />
    {/if}
  </span>
  {#if job.error !== null}
    <button class="row-act retry" onclick={() => retry(job)} title="Try again" aria-label="Try again: {job.label}">
      <Icon name="redo" size={15} />
    </button>
  {/if}
  <button class="row-act cancel" onclick={() => cancel(job)} title={cancelHint(job)} aria-label="Cancel {job.label}">
    <Icon name="x" size={15} />
  </button>
{/snippet}

{#if jobs.length}
  <div class="jobs-bar" bind:clientWidth={width}>
    <button
      class="open"
      bind:this={button}
      onclick={() => (open = !open)}
      aria-expanded={open}
      aria-label="Jobs: {summary(jobs, ffmpeg.said)}"
      title={open ? "Hide the jobs" : "Show the jobs"}
    >
      {#if jobs.some((j) => j.error === null)}<Spinner size={12} />{:else}<Icon name="warning" size={13} />{/if}
      <span class="summary">{summary(jobs, ffmpeg.said)}</span>
      <Icon name={open ? "chevron-down" : "chevron-up"} size={14} />
    </button>
    {#if first}
      <Progress thin value={first.progress ?? 0} indeterminate={first.progress === null} />
    {/if}
  </div>
{/if}

<Popover bind:open anchor={button} label="Jobs" width={Math.max(220, width - 16)} padding={4} above>
  <div class="jobs" role="list" aria-label="Jobs">
    <!-- (Keyed by kind too: a file received, a clip and the downloads may share an id.) -->
    {#each shownRunning as job (`${job.kind}-${job.id}`)}
      <div class="job" role="listitem" data-job="{job.kind}-{job.id}">{@render inner(job)}</div>
    {/each}
    <div class="waiting" bind:this={reorder.list}>
      {#each shownWaiting as job (job.id)}
        <!-- Dragged anywhere but its Cancel to move it in the queue. -->
        <div
          class="job movable"
          class:lifted={reorder.lifted(job.id)}
          role="listitem"
          data-job="{job.kind}-{job.id}"
          title="Drag to make it sooner or later"
          style:transform={reorder.transform(job.id)}
          bind:this={reorder.rows[job.id]}
          animate:reorder.glide={job.id}
          onclickcapture={reorder.clickCapture}
          onpointerdown={(e) => {
            if (!(e.target as HTMLElement).closest("button")) reorder.start(e, job.id);
          }}
        >
          {@render inner(job)}
        </div>
      {/each}
    </div>
    {#each shownBeside as job (`${job.kind}-${job.id}`)}
      <div class="job" role="listitem" data-job="{job.kind}-{job.id}">{@render inner(job)}</div>
    {/each}
  </div>
  {#if hidden}
    <button class="more" onclick={() => (expanded = true)}>
      {hidden} more <Icon name="chevron-down" size={14} />
    </button>
  {/if}
</Popover>

<style>
  /* Under the library's list, its rows' look: a line of small muted text. */
  .jobs-bar {
    flex: none;
    display: flex;
    flex-direction: column;
    gap: 4px;
    padding: 6px 8px 8px;
    border-top: 1px solid var(--border);
    background: var(--surface);
  }

  .open {
    display: flex;
    align-items: center;
    gap: 8px;
    width: 100%;
    padding: 4px;
    border: none;
    border-radius: var(--radius-sm);
    background: none;
    color: var(--muted);
    font-size: 12px;
    font-weight: 400;
    text-align: left;
  }

  .open:hover:not(:disabled) {
    background: var(--bg);
    color: var(--text);
  }

  /* Under the first three, as a menu's last choice. */
  .more {
    display: flex;
    align-items: center;
    gap: 4px;
    width: 100%;
    margin-top: 2px;
    padding: 6px 8px;
    border: none;
    border-radius: var(--radius-sm);
    background: none;
    color: var(--muted);
    font-size: 12px;
    font-weight: 400;
    text-align: left;
  }

  .more:hover:not(:disabled) {
    background: var(--bg);
    color: var(--text);
  }

  .summary {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  /* As a menu's choices: rows lit under the pointer. */
  .jobs,
  .waiting {
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  /* Rows' offsetTop is measured from here; see Reorder. */
  .waiting {
    position: relative;
  }

  .job {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 8px 6px 8px 8px;
    border-radius: var(--radius-sm);
    background: var(--surface);
  }

  .job:hover {
    background: var(--bg);
  }

  .job:hover .row-act {
    opacity: 1;
  }

  .movable {
    cursor: grab;
    user-select: none;
    -webkit-user-select: none;
  }

  .job.lifted {
    z-index: 1;
    cursor: grabbing;
    box-shadow: var(--shadow);
  }

  .text {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 3px;
  }

  .label {
    font-weight: 600;
    font-size: 13px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .line {
    font-size: 12px;
  }

  .cancel,
  .retry {
    flex: none;
  }
</style>
