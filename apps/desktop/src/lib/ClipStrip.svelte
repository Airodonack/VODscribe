<script lang="ts">
  // The clip bar: the open VOD's clips as pills under the player. Clicking one
  // picks it, as in a file manager; its play button plays the VOD from the
  // clip's start; double-clicking it (or Enter on its name, picked) opens it
  // in the editor; its rename key (F2 unless changed) on its name renames it.
  // Once its file is made, it drags out of the window (into a video editor or
  // a folder: that saves a copy), or onto an edit in the library's list (or on "Make new edit" there). Each
  // edit using this VOD is a link here too; on an edit's bar, the links are
  // the VODs its pieces come from (`links`).
  // The wheel scrolls the bar sideways, and so does a drag with the middle
  // button pressed, anywhere on it.
  // Hovering a pill lights up its stretch on the timeline, or for an edit's
  // link, what the edit plays of the VOD. An edit's clip bar (no `vod`)
  // has its clips of stretches of the edit: dragged, they go as picked ones
  // do (bulk.ts `carrySnippets`), into an edit or out as files.
  //
  // Dragging a pill's edge makes the clip shorter or longer there, by its
  // first piece's start or its last one's end, without opening it; the pill
  // is the clip to scale, so its own width dragged is the clip's own length.
  // An end that can't move (`Ends`) has no edge to drag; Escape calls the
  // drag off.
  //
  // Ctrl-click (⌘ on a Mac) or Shift-click pills to pick several, or drag a
  // box over them from empty space in the bar (selection.svelte.ts). The
  // keys and buttons are the same for several as for one: C or Clip makes a
  // clip of each stretch picked, Delete takes what's picked, and a pill
  // picked with others carries them all when dragged (bulk.ts `carryChosen`).
  // Without a mouse, A (keymap.ts `edit.addTo`) asks which edit what's picked
  // (pills and stretches of the timeline) goes in (AddToEdit.svelte), as on a
  // highlight's row.

  import { onDestroy, tick, untrack } from "svelte";
  import { api, type Clip, type Ends, type OuterEnd, type Vod } from "./api";
  import { clips } from "./clips.svelte";
  import { cuts, pillDragged } from "./cuts.svelte";
  import { carry } from "./dragout";
  import { dragEdge } from "./pillEdge";
  import { holds, pressToDrag, type Pressed } from "./pressToDrag";
  import Icon from "./Icon.svelte";
  import { formatFraction, formatSpan, formatTime } from "./platform";
  import Spinner from "./Spinner.svelte";
  import { edits } from "./edits.svelte";
  import { ffmpeg } from "./ffmpeg.svelte";
  import { is, keyHint, labelOf } from "./keys.svelte";
  import { carryChosen, carrySnippets, chosenPuts } from "./bulk";
  import AddToEdit from "./AddToEdit.svelte";
  import { copying } from "./showing";
  import { forPlayer } from "./playerKeys";
  import { background, dragBox, howOf, overlaps, snippets, type Snippet } from "./selection.svelte";

  let {
    vod,
    ownPlayer = false,
    onplay,
    links,
  }: {
    vod?: Vod;
    ownPlayer?: boolean;
    /** Plays the VOD from `time` (a pill's play button; a VOD's clip bar only). */
    onplay?: (time: number) => void;
    /** Links of the bar's owner's own, where a VOD's bar has its edits' links. */
    links?: import("svelte").Snippet;
  } = $props();

  const itemOf = (clip: Clip): Snippet => ({ kind: "clip", id: clip.id });
  /** A click on a pill picks it alone (as in a file manager; on the one
   *  picked alone, lets it go), a Ctrl-click with the others, a Shift-click
   *  the run to it (Ctrl+Shift-click adding the run). Its buttons and its
   *  name being edited keep their clicks. */
  function onChipClick(e: MouseEvent, clip: Clip) {
    if ((e.target as HTMLElement).closest(".act, .grip, input")) return;
    // A double-click's second click doesn't pick (the double-click opens it).
    // (The click a drag leaves behind never comes here: pressToDrag.)
    if (e.detail > 1) return;
    const how = howOf(e);
    if (how === "plain") snippets.only(itemOf(clip));
    else snippets.click(itemOf(clip), how, clips.shown.map(itemOf));
  }
  function onChipDoubleClick(e: MouseEvent, clip: Clip) {
    if (!(e.target as HTMLElement).closest(".act, .grip, input")) edits.openEdit(clip.id);
  }
  /** The pills a box drawn over the bar touches, in their order. */
  const boxed = (box: DOMRect) =>
    [...(strip?.querySelectorAll<HTMLElement>(".chip[data-clip]") ?? [])]
      .filter((pill) => overlaps(box, pill.getBoundingClientRect()))
      .map((pill): Snippet => ({ kind: "clip", id: Number(pill.dataset.clip) }));
  let strip = $state<HTMLElement>();
  // A clip picked that's gone another way (its own ×) goes from the set too.
  $effect(() => {
    const ids = new Set(clips.shown.map((c) => c.id));
    snippets.keep((i) => i.kind !== "clip" || ids.has(i.id));
  });

  // Back from a clip open in the editor: its pill picked here, in view. Once
  // the bar's timeline is open too, whose opening lets go of what was picked.
  $effect(() => {
    const id = clips.pick;
    if (id === null || !cuts.isOf(clips.doc) || !clips.shown.some((c) => c.id === id)) return;
    clips.pick = null;
    untrack(() => snippets.set([{ kind: "clip", id }]));
    strip?.querySelector(`.chip[data-clip="${id}"]`)?.scrollIntoView({ block: "nearest", inline: "nearest" });
  });

  let renaming = $state<number | null>(null);
  let draft = $state("");

  function startRename(clip: Clip) {
    renaming = clip.id;
    draft = clip.title;
  }

  function finishRename(clip: Clip) {
    if (renaming !== clip.id) return;
    renaming = null;
    if (draft.trim() && draft.trim() !== clip.title) clips.rename(clip.id, draft);
  }

  /** Renaming over, by key: the name has the keys again, as before it was written. */
  async function backToName(clip: Clip) {
    await tick();
    strip?.querySelector<HTMLElement>(`.chip[data-clip="${clip.id}"] .name`)?.focus();
  }

  function focus(el: HTMLInputElement) {
    el.focus();
    el.select();
  }

  /** Picked with others (more clips, or stretches on the timeline): a drag of it carries them all. */
  const withOthers = (clip: Clip) => snippets.size > 1 && snippets.has(itemOf(clip));

  // A clip's chip drags out once the pointer moves with the button down,
  // made or still being made (its file goes where it's let go once it's
  // made: dragout.ts), not one that failed (one picked with others carries
  // what's picked; picked alone, it goes as it would unpicked); the click
  // that may follow a drag doesn't pick it (pressToDrag).
  function canDrag(e: PointerEvent, clip: Clip) {
    const goes = clip.status !== "error" || withOthers(clip);
    return goes && !(e.target as HTMLElement).closest(".act, .grip, input");
  }

  // The pill hovered, and its clip's ends: asked for as it's hovered, and
  // again as the clip changes, or a resize of it is refused (`asks`). Its
  // edges can be dragged once they're known.
  let over = $state<number | null>(null);
  let ends = $state.raw<Ends | null>(null);
  let asks = $state(0);
  const overRevision = $derived(clips.shown.find((c) => c.id === over)?.revision);
  $effect(() => {
    void asks;
    ends = null;
    if (over === null || overRevision === undefined) return;
    let stale = false;
    api.clipEnds(over).then(
      (now) => !stale && (ends = now),
      (e) => console.error("clip ends", e),
    );
    return () => (stale = true);
  });

  /** A pill's edge being dragged: its clip's end as it was pressed, and where it is now. */
  interface Sizing {
    clip: Clip;
    side: "start" | "end";
    from: OuterEnd;
    at: number;
    /** How wide the pill was pressed (it stays so), and how long its clip played. */
    width: number;
    length: number;
  }
  let sizing = $state.raw<Sizing | null>(null);
  /** Calls off the drag of an edge, if one is on. */
  let stopSizing = () => {};
  onDestroy(() => stopSizing());
  function onGripDown(e: PointerEvent, clip: Clip, side: "start" | "end") {
    const from = ends?.[side];
    const pill = (e.currentTarget as HTMLElement).closest(".chip");
    const length = clip.length ?? clip.end - clip.start;
    if (e.button !== 0 || !from || !pill || length <= 0) return;
    const pressed: Sizing = { clip, side, from, at: from[side], width: pill.getBoundingClientRect().width, length };
    stopSizing = dragEdge(e, { move: (by) => onSizing(pressed, by), over: sizingOver });
  }
  function onSizing(s: Sizing, by: number) {
    const at = pillDragged(s.from, s.side, by, s, cuts.fps)[s.side];
    sizing = { ...s, at };
    // Its stretch as it would be, lit on the VOD's timeline (one changed in the editor has more than one).
    if (vod && s.clip.plain) clips.hovered = { start: s.clip.start, end: s.clip.end, [s.side]: at };
  }
  /** Over: made as long as it was dragged to, or left as it was (`keep` false). */
  async function sizingOver(keep: boolean) {
    const s = sizing;
    if (!s) return;
    sizing = null;
    clips.hovered = null;
    if (!keep || s.at === s.from[s.side]) return;
    // Known again once the clip has changed: a drag begun before that would go from where it was.
    ends = null;
    await clips.resize(s.clip.id, s.side, s.from.piece, s.at);
    if (!ends) asks++;
  }
  /** How long the clip being resized would play. */
  const sizedLength = (s: Sizing) => s.length + (s.side === "end" ? s.at - s.from.end : s.from.start - s.at);

  // The middle button pressed anywhere on the bar (a pill too) and dragged:
  // the bar scrolls with the pointer, as if held. Nothing's picked or carried.
  let pan = $state<{ x: number; left: number } | null>(null);
  function onBarDown(e: PointerEvent) {
    if (e.button !== 1 || !strip || (e.target as HTMLElement).closest("input")) return;
    pan = { x: e.clientX, left: strip.scrollLeft };
  }
  // Not the system's own use of the middle button, scrolling by the
  // pointer's distance (Windows). Linux's, pasting, comes as it's let go
  // (textFocus.ts `middlePastesInFieldOnly`).
  function onBarMouseDown(e: MouseEvent) {
    if (e.button === 1 && !(e.target as HTMLElement).closest("input")) e.preventDefault();
  }

  // The wheel over the bar scrolls it sideways (it has nowhere to go up or
  // down); one turned sideways (or Shift held, where that's how it's sent)
  // scrolls it as ever. Ctrl and the wheel stay the system's.
  function onWheel(e: WheelEvent) {
    if (!strip || e.ctrlKey || Math.abs(e.deltaY) <= Math.abs(e.deltaX)) return;
    if (strip.scrollWidth <= strip.clientWidth) return;
    const unit =
      e.deltaMode === WheelEvent.DOM_DELTA_LINE
        ? 40
        : e.deltaMode === WheelEvent.DOM_DELTA_PAGE
          ? strip.clientWidth
          : 1;
    strip.scrollLeft += e.deltaY * unit;
    e.preventDefault();
  }

  function onPointerMove(e: PointerEvent) {
    if (!pan || !strip) return;
    // Its release missed (it happened outside the window): over.
    if (!holds(e, 1)) pan = null;
    else strip.scrollLeft = pan.left - (e.clientX - pan.x);
  }
  function onChipDrag(e: PointerEvent, clip: Clip, { x, y }: Pressed) {
    const from = document.querySelector(`.chip[data-clip="${clip.id}"]`)?.getBoundingClientRect() ?? new DOMRect(x, y);
    // Picked with others: all of what's picked goes, wherever it's dropped.
    if (withOthers(clip)) return carryChosen(from, e.clientX, e.clientY);
    // On an edit's clip bar, as what's picked would go: into an edit, or out of the window as its file.
    if (!vod) return carrySnippets([itemOf(clip)], from, e.clientX, e.clientY);
    carry({
      vod,
      start: clip.start,
      end: clip.end,
      title: clip.title,
      clip: clip.id,
      ownPlayer,
      from,
      x: e.clientX,
      y: e.clientY,
    });
  }
  // Each edit with pieces of this VOD: a link to it. An edit's pieces are
  // copies, so the pills are the bar's own, and deleting one changes no edit.
  const linked = $derived(vod ? edits.forVod(vod.id) : []);

  /** Why a clip couldn't be made (`error`), and what to do. One whose video is
   *  gone says what itself, and clipping the stretch again isn't it (src-tauri
   *  edits.rs `refusal`). */
  function whyNot(error: string): string {
    if (/” (isn't where it was on this computer|was deleted)\./.test(error)) return error;
    return `${error.replace(/\.$/, "")}. Clip the stretch again${keyHint("clip.make")} to retry.`;
  }

  function describe(clip: Clip): string {
    if (clip.status === "error") return `Couldn't make this clip: ${whyNot(clip.error ?? "unknown error")}`;
    if (clip.status === "cutting") return (!clips.progress.get(clip.id) && ffmpeg.said) || "Making the clip…";
    if (clip.status === "waiting") return "Waiting to be made";
    return clip.title;
  }

  // Its key (A unless changed), with something picked: which edit it goes in.
  let adding = $state(false);
  function onKey(e: KeyboardEvent) {
    if (!is(e, "edit.addTo") || !snippets.size || !forPlayer(e)) return;
    e.preventDefault();
    if (!e.repeat) adding = true;
  }
</script>

<svelte:window onkeydown={onKey} onpointermove={onPointerMove} onpointerup={() => (pan = null)} />

<!-- The pointer's own ways of scrolling it (the wheel, a middle-button drag); the keys are its pills'. -->
<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
<div
  class="strip clip-bar"
  class:over={clips.overBar}
  class:panning={pan !== null}
  role="group"
  aria-label="Clips"
  bind:this={strip}
  onpointerdown={onBarDown}
  onmousedown={onBarMouseDown}
  onwheel={onWheel}
  use:dragBox={{ set: snippets, hits: boxed, onempty: background }}
>
  {#each linked as edit (edit.id)}
    <button
      class="chip edit-link"
      onclick={() => edits.openEdit(edit.id)}
      onmouseenter={() => (edits.hovered = edit.id)}
      onmouseleave={() => edits.hovered === edit.id && (edits.hovered = null)}
      title="“{edit.title}” uses this VOD where it lights up on the timeline · open the edit"
    >
      <Icon name="film" size={13} />
      <span class="name">{edit.title}</span>
      <Icon name="external" size={11} />
    </button>
  {/each}
  {@render links?.()}
  {#each clips.shown as clip (clip.id)}
    {@const progress = clips.progress.get(clip.id)}
    {@const picked = snippets.has(itemOf(clip))}
    {@const n = snippets.number(itemOf(clip))}
    {@const size = sizing?.clip.id === clip.id ? sizing : null}
    <!-- Its buttons have the focus and the keys. -->
    <!-- svelte-ignore a11y_interactive_supports_focus -->
    <div
      class="chip {clip.status}"
      class:chosen={picked}
      class:sizing={!!size}
      style:width={size ? `${size.width}px` : null}
      role="option"
      aria-selected={picked}
      data-clip={clip.id}
      title="{vod ? formatSpan(clip.start, clip.end) : formatTime(clip.length ?? 0)} · {describe(clip)}{clip.status !==
      'error'
        ? ' · drag it into a video editor or a folder'
        : ''}{over === clip.id && (ends?.start || ends?.end)
        ? ', drag an edge to resize it'
        : ''} · double-click to open it in the editor"
      use:pressToDrag={{ press: (e) => canDrag(e, clip), start: (e, at) => onChipDrag(e, clip, at) }}
      onclickcapture={(e) => onChipClick(e, clip)}
      ondblclick={(e) => onChipDoubleClick(e, clip)}
      onmouseenter={() => {
        over = clip.id;
        if (vod && !sizing) clips.hovered = { start: clip.start, end: clip.end };
      }}
      onmouseleave={() => {
        if (over === clip.id) over = null;
        if (!sizing) clips.hovered = null;
      }}
    >
      {#if over === clip.id && renaming !== clip.id}
        <!-- The pointer's own way of resizing it; in the editor, a piece's edge takes , and . once pressed. -->
        {#each ["start", "end"] as const as side (side)}
          {#if ends?.[side]}
            <!-- svelte-ignore a11y_no_static_element_interactions -->
            <span class="grip {side}" data-grip={side} onpointerdown={(e) => onGripDown(e, clip, side)}></span>
          {/if}
        {/each}
      {/if}
      {#if onplay}
        <button
          class="act play"
          onclick={() => onplay(clip.start)}
          title="Play from the clip's start"
          aria-label="Play {clip.title}"
        >
          <Icon name="play" size={12} />
        </button>
      {/if}
      <span class="time" class:after-play={!!onplay}>
        {#if n !== null}<span class="order">{n}</span>{/if}
        <span class="length"
          >{size ? formatFraction(sizedLength(size), 1) : formatTime(clip.length ?? clip.end - clip.start)}</span
        >
      </span>
      {#if renaming === clip.id}
        <input
          class="name"
          bind:value={draft}
          use:focus
          onblur={() => finishRename(clip)}
          onkeydown={(e) => {
            if (e.key === "Enter") finishRename(clip);
            else if (e.key === "Escape") renaming = null;
            if (renaming === null) void backToName(clip);
            e.stopPropagation();
          }}
          aria-label="Clip name"
          autocorrect="off"
          autocapitalize="off"
          spellcheck="false"
        />
      {:else}
        <!-- Clicked, it has the keys: Enter opens the clip in the editor once
             it's picked (as a click picks it), else renames it, as the
             rename key does. While an edge is dragged it says where that is,
             and keeps them. -->
        <span
          class="name"
          role="button"
          tabindex="0"
          title="Double-click to open it in the editor{labelOf('clip.rename')
            ? ` · ${labelOf('clip.rename')} renames it`
            : ''}"
          onkeydown={(e) => {
            if (e.key !== "Enter" && !is(e, "clip.rename")) return;
            // Held down, it's one press: the one that ended a rename, too.
            if (!e.repeat) {
              if (e.key === "Enter" && picked) edits.openEdit(clip.id);
              else startRename(clip);
            }
            e.preventDefault();
            e.stopPropagation();
          }}>{size ? `${size.side === "start" ? "Starts" : "Ends"} at ${formatFraction(size.at, 1)}` : clip.title}</span
        >
      {/if}
      {#if clip.status === "cutting"}
        <Spinner size={11} />
      {:else if clip.status === "error"}
        <span class="bad" role="img" aria-label={describe(clip)}><Icon name="error" size={13} /></span>
      {/if}
      <!-- One that couldn't be made again still has the file it had. -->
      {#if clip.status === "ready" || (clip.status === "error" && clip.file_path)}
        {@const show = clip.status === "ready" ? "Show in folder" : "Show the clip from before in its folder"}
        {@const slow = copying(clip.id)}
        <!-- One button throughout, which keeps the focus. -->
        <button
          class="act"
          class:slow
          onclick={() => clips.show(clip.id)}
          aria-disabled={slow}
          title={slow ? undefined : show}
          aria-label={slow ? undefined : show}
        >
          {#if slow}<Spinner size={11} /> Copying…{:else}<Icon name="folder" size={13} />{/if}
        </button>
      {/if}
      <button class="act" onclick={() => clips.remove(clip.id)} title="Delete clip" aria-label="Delete clip">
        <Icon name="x" size={13} />
      </button>
      {#if progress !== undefined && progress > 0}
        <span class="progress" style:width="{progress * 100}%"></span>
      {:else if clip.status === "cutting"}
        <!-- Under way, how far not known yet: a stripe that moves. -->
        <span class="progress busy"></span>
      {/if}
    </div>
  {/each}
  {#if clips.carrying && !clips.shown.some((c) => c.start === clips.carrying?.start && c.end === clips.carrying?.end)}
    <span class="drop muted">Drop here to keep it as a clip</span>
  {:else if clips.carried && clips.overBar}
    <span class="drop muted">Let go to keep them as clips</span>
  {:else if !clips.shown.length}
    <!-- Shown with no clips yet (a stretch picked, say): what the bar is for. -->
    <span class="drop muted">Drop clips here to make them</span>
  {/if}
</div>

<AddToEdit bind:open={adding} anchor={strip} items={chosenPuts} />

<style>
  /* A link to an edit with pieces of this VOD: tinted, dashed, with an arrow. */
  .chip.edit-link {
    gap: 6px;
    padding: 0 10px;
    border-style: dashed;
    border-color: color-mix(in srgb, var(--accent) 55%, var(--border));
    background: var(--accent-soft);
    color: var(--text);
    font-size: 12px;
    cursor: pointer;
  }

  .chip.edit-link :global(svg) {
    flex: none;
    color: var(--accent);
  }

  .chip.edit-link:hover {
    border-style: solid;
  }

  .strip.over {
    background: color-mix(in srgb, var(--accent) 10%, transparent);
    box-shadow: inset 0 0 0 1px var(--accent);
  }

  .drop {
    font-size: 12px;
    padding: 0 6px;
    white-space: nowrap;
  }

  .strip {
    user-select: none;
    -webkit-user-select: none;
    display: flex;
    align-items: center;
    gap: 6px;
    min-height: 40px;
    padding: 6px 16px;
    /* The page's own scrollbar (app.css), below the pills. Not
       scrollbar-width: thin, which WebKitGTK draws as an overlay whose hit
       area covers the lower half of the bar: a pill's middle, and its
       buttons, then reach the bar instead of the pill. */
    overflow-x: auto;
  }

  .chip {
    position: relative;
    flex: none;
    display: flex;
    align-items: center;
    gap: 2px;
    max-width: 260px;
    height: 28px;
    padding: 0 2px 0 0;
    border: 1px solid var(--border);
    border-radius: 14px;
    background: var(--surface-2);
    overflow: hidden;
  }

  /* Inside what has the keys: the pill cuts what's around it. */
  .chip :focus-visible {
    outline-offset: -2px;
  }

  .chip.ready {
    cursor: grab;
  }

  /* Its edges, to resize it by: over its round ends, above its buttons there. */
  .grip {
    position: absolute;
    top: 0;
    bottom: 0;
    width: 6px;
    z-index: 1;
  }

  .grip:hover {
    background: color-mix(in srgb, var(--accent) 45%, transparent);
  }

  .grip.start {
    left: 0;
    cursor: w-resize;
  }

  .grip.end {
    right: 0;
    cursor: e-resize;
  }

  .chip.sizing {
    border-color: var(--accent);
    cursor: ew-resize;
  }

  /* Scrolled by a middle-button drag: held, wherever the pointer is. */
  .strip.panning,
  .strip.panning :global(*) {
    cursor: grabbing;
  }

  /* Picked (a click; Ctrl- or Shift-click, or a box, for several). */
  .chip.chosen {
    border-color: var(--accent);
    background: var(--accent-soft);
    box-shadow: inset 0 0 0 1px var(--accent);
  }

  .time .order {
    margin-right: 5px;
  }

  .chip.error {
    border-color: var(--danger);
  }

  .chip.waiting .name {
    color: var(--muted);
  }

  .time {
    flex: none;
    display: flex;
    align-items: center;
    height: 100%;
    padding: 0 8px 0 10px;
    color: var(--accent);
    font-size: 12px;
    font-variant-numeric: tabular-nums;
  }

  /* The play button first, at the pill's round end; the length close by it. */
  .act.play {
    margin-left: 3px;
    color: var(--accent);
  }

  .time.after-play {
    padding-left: 2px;
  }

  .name {
    min-width: 0;
    padding: 0 4px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: 12px;
  }

  input.name {
    user-select: text;
    -webkit-user-select: text;
    width: 160px;
    height: 22px;
    padding: 0 6px;
  }

  .act {
    flex: none;
    width: 22px;
    height: 22px;
    padding: 0;
    border: none;
    border-radius: 50%;
    background: none;
    color: var(--muted);
    display: inline-flex;
    align-items: center;
    justify-content: center;
  }

  .act:hover {
    background: var(--surface-3);
    color: var(--text);
  }

  /* It says so, as wide as its words. */
  .act.slow {
    width: auto;
    padding: 0 6px;
    gap: 4px;
    font-size: 12px;
  }

  .bad {
    display: inline-flex;
    color: var(--danger);
    padding: 0 2px;
  }

  .progress {
    position: absolute;
    left: 0;
    bottom: 0;
    height: 2px;
    background: var(--accent);
    transition: width 0.25s linear;
  }

  .progress.busy {
    width: 30%;
    animation: busy 1.2s ease-in-out infinite;
  }

  @keyframes busy {
    from {
      left: -30%;
    }
    to {
      left: 100%;
    }
  }

  /* With reduced motion, as Progress.svelte's. */
  @keyframes fade {
    from {
      opacity: 0.6;
    }
    to {
      opacity: 0.2;
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .progress {
      transition: none;
    }

    .progress.busy {
      width: 100%;
      animation: fade 1.5s ease-in-out infinite alternate;
    }
  }
</style>
