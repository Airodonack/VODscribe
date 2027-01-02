<script lang="ts">
  // An edit's row in the library's list, among the VODs (Library.svelte),
  // shaped like theirs (VodRow.svelte): it opens the edit. While a clip is
  // carried (dragout.ts), it's somewhere to drop it: a + over it, lit up when
  // the clip is over it.

  import { untrack } from "svelte";
  import { api, type Edit } from "./api";
  import { hasVideo, removeEntries, showEditFile, type RemoveAll } from "./actions";
  import { clips } from "./clips.svelte";
  import { edits } from "./edits.svelte";
  import Icon from "./Icon.svelte";
  import { latest } from "./latest";
  import { keyHint } from "./keys.svelte";
  import { formatTime } from "./platform";
  import { copying } from "./showing";
  import Spinner from "./Spinner.svelte";

  let {
    edit,
    reorderable,
    onopen,
    onkey,
    removeAll,
  }: {
    edit: Edit;
    reorderable: boolean;
    onopen: () => void;
    onkey: (e: KeyboardEvent) => void;
    /** Picked with others: Delete takes them all. */
    removeAll?: RemoveAll;
  } = $props();

  const progress = $derived(edits.progress.get(edit.id));

  // Its picture: its first frame (edit_thumb), kept until the next one's in;
  // asked again when its first piece changes, or footage of it comes in.
  // One asked at a time, the newest winning (latest.ts).
  let picture = $state<string | null>(null);
  const first = $derived.by(() => {
    const r = edit.ranges[0];
    return r ? `${r.vod_id} ${r.start} ${edits.footage.get(r.vod_id) ?? 0}` : null;
  });
  const asking = latest<number, string>({
    async fetch(id) {
      const bytes = await api.editThumb(id);
      // None yet (its footage isn't here): the one before stays, as on a failure.
      if (!bytes.length) throw new Error("no picture yet");
      return URL.createObjectURL(new Blob([bytes as BlobPart]));
    },
    got: (url) => (picture = url),
    free: (url) => URL.revokeObjectURL(url),
  });
  $effect(() => {
    if (first === null) {
      picture = null;
      untrack(() => asking.clear());
    } else asking.want(untrack(() => edit.id));
  });
  $effect(() => () => asking.clear());
  const meta = $derived.by(() => {
    if (edit.pieces === 0) return "Empty";
    const what = `${edit.pieces} piece${edit.pieces === 1 ? "" : "s"} · ${formatTime(edit.length)}`;
    if (edit.status === "cutting") return `${what} · rendering${progress ? ` ${Math.round(progress * 100)}%` : "…"}`;
    if (copying(edit.id)) return `${what} · copying…`;
    if (edit.status === "error") return `${what} · couldn't render`;
    if (edit.status === "ready") return `${what} · ${edit.current ? "rendered" : "changed since rendered"}`;
    return what;
  });

  /** Delete edit: asked as for several picked (actions.ts). */
  const remove = () => (removeAll ? removeAll.run() : void removeEntries([], [edit]));
</script>

<button
  class="main"
  onclick={onopen}
  onkeydown={onkey}
  title={clips.carryingAny
    ? `Drop to add ${clips.carried > 1 ? "them" : "it"} to the end of “${edit.title}”`
    : reorderable
      ? `Drag to reorder${keyHint("library.rowUp", "library.rowDown")}`
      : undefined}
>
  <span class="thumb">
    {#if picture}<img src={picture} alt="" />{:else}<Icon name="film" size={18} />{/if}
    {#if edit.length}<span class="duration">{formatTime(edit.length)}</span>{/if}
  </span>
  <span class="text">
    <!-- A clip carried over the row: the row's own words, on dropping it. -->
    <span class="title" title={clips.carryingAny ? undefined : edit.title}>{edit.title}</span>
    <span class="meta muted" class:bad={edit.status === "error"}>
      <span class="kind">Edit</span><span class="sep">·</span>{meta}
    </span>
  </span>
  {#if edit.status === "cutting"}<Spinner size={12} />{/if}
</button>
<div class="actions" role="group" aria-label={edit.title}>
  {#if hasVideo(edit)}
    <button
      class="row-act"
      onclick={() => showEditFile(edit)}
      aria-disabled={copying(edit.id)}
      title={copying(edit.id)
        ? "Copying…"
        : edit.status === "ready"
          ? "Show the rendered video in its folder"
          : "Show the video from before in its folder"}
      aria-label={copying(edit.id) ? "Copying…" : "Show in folder"}
    >
      {#if copying(edit.id)}<Spinner size={12} />{:else}<Icon name="folder" size={15} />{/if}
    </button>
  {/if}
  <button
    class="row-act"
    onclick={remove}
    title={removeAll?.label ?? "Delete edit"}
    aria-label={removeAll?.label ?? "Delete edit"}
  >
    <Icon name="trash" size={15} />
  </button>
</div>
<!-- Over the whole row, its buttons too, while a clip is carried: where it drops. -->
{#if clips.carryingAny}
  <span class="drop" class:target={edits.dropTarget === edit.id} data-edit-drop={edit.id}>
    <Icon name="plus" size={22} />
  </span>
{/if}

<style>
  .main {
    display: flex;
    gap: 10px;
    width: 100%;
    text-align: left;
    border: none;
    background: none;
    padding: 0;
    white-space: normal;
    align-items: flex-start;
  }

  .thumb {
    position: relative;
    flex: none;
    width: 80px;
    aspect-ratio: 16 / 9;
    border-radius: var(--radius-sm);
    background: color-mix(in srgb, var(--accent) 16%, var(--surface-3));
    color: var(--accent);
    display: flex;
    align-items: center;
    justify-content: center;
  }

  .thumb img {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    object-fit: cover;
    border-radius: inherit;
  }

  .duration {
    position: absolute;
    right: 3px;
    bottom: 3px;
    padding: 0 4px;
    border-radius: 3px;
    background: rgb(0 0 0 / 0.75);
    color: #fff;
    font-size: 10px;
    font-variant-numeric: tabular-nums;
  }

  .text {
    display: flex;
    flex-direction: column;
    gap: 2px;
    min-width: 0;
    flex: 1;
  }

  .title {
    font-weight: 600;
    font-size: 13px;
    line-height: 1.35;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .meta {
    font-size: 12px;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .meta.bad {
    color: var(--danger);
  }

  .kind {
    color: var(--accent);
  }

  .sep {
    margin: 0 4px;
  }

  /* While a clip is carried: a + over the row, solid when the clip is over it. */
  .drop {
    position: absolute;
    inset: 3px;
    z-index: 2;
    display: flex;
    align-items: center;
    justify-content: center;
    border: 1px dashed color-mix(in srgb, var(--accent) 60%, transparent);
    border-radius: var(--radius-sm);
    background: color-mix(in srgb, var(--surface) 55%, transparent);
    color: var(--accent);
  }

  .drop.target {
    border-style: solid;
    background: color-mix(in srgb, var(--accent) 12%, transparent);
  }

  .actions {
    display: flex;
    gap: 2px;
    justify-content: flex-end;
    margin-top: 4px;
    margin-right: -6px;
  }
</style>
