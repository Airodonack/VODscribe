<script lang="ts">
  import ChannelDisc from "./ChannelDisc.svelte";
  import { settings as appSettings } from "./appSettings.svelte";
  import { hideNote, noteHidden } from "./permission";
  import PermissionNote from "./PermissionNote.svelte";
  import Popover from "./Popover.svelte";
  import { videoDownloads } from "./videos.svelte";
  import { edits } from "./edits.svelte";
  import { ffmpeg } from "./ffmpeg.svelte";
  // The contents of one library row: thumbnail, title, status and actions. The
  // row element itself (selection, dragging) belongs to Library, since
  // its animate: has to sit directly inside its keyed list.
  import { api, type Stretch, type Vod } from "./api";
  import { demoOff } from "./demo";
  import { ask } from "./ask";
  import Icon from "./Icon.svelte";
  import { keyHint } from "./keys.svelte";
  import { DEFAULT_HEIGHT, HEIGHTS, formatTime, hasSitePlayer, siteName, videoSize } from "./platform";
  import Progress from "./Progress.svelte";
  import Spinner from "./Spinner.svelte";
  import { speechModel } from "./speechModel.svelte";
  import {
    KEEPS_TRYING,
    covered as coveredBy,
    noteOf,
    onDisk,
    partToCome,
    refusedBy,
    requestDetail,
    requestSays,
    waitsForSite,
  } from "./stretches";
  import { deleteKeptVideo, deletingVideo, inEdits as inEditsOf, removing as removals } from "./removal.svelte";
  import { refreshing } from "./refresh.svelte";
  import Thumb from "./Thumb.svelte";
  import { transcribe } from "./bulk";
  import { offers } from "./offers.svelte";
  import { cancelAsks, deleteVideoAsks, hasFile, removeEntries, showVodFile, type RemoveAll } from "./actions";

  let {
    vod,
    reorderable,
    ontoggle,
    onkey,
    onremove,
    onerror,
    together,
    removeAll,
  }: {
    vod: Vod;
    /** Whether the row can be dragged (there's more than one). */
    reorderable: boolean;
    ontoggle: () => void;
    onkey: (e: KeyboardEvent) => void;
    /** Called before the VOD is removed (actions.ts `removeEntries`). */
    onremove: () => void;
    /** An action's error, or null when a new action starts. */
    onerror: (message: string | null) => void;
    /** Picked with others to transcribe (Library.svelte): how many, lighting them up, and transcribing them all. */
    together?: { count: number; lit: (on: boolean) => void; run: () => void };
    /** Picked with others: Remove takes them all. */
    removeAll?: RemoveAll;
  } = $props();

  // Nothing asked of it, and not all of it transcribed.
  const untouched = $derived(vod.status === "none");
  // Its stretches, read when the row says something of them: how much is
  // transcribed (for "some"), or the range of the request it shows. Read
  // again when what's asked changes, not at each progress event.
  // Null until they have been.
  let stretches = $state.raw<Stretch[] | null>(null);
  const wanted = $derived(vod.stretch !== null || (untouched && vod.transcribed === "some"));
  const asked = $derived(`${vod.stretch} ${vod.status === "none"} ${vod.transcribed} ${vod.waiting}`);
  $effect(() => {
    void asked;
    if (!wanted) return;
    let current = true;
    api.transcriptStretches(vod.id).then(
      (s) => current && (stretches = s),
      (e) => console.error("stretches", e),
    );
    return () => (current = false);
  });
  const covered = $derived.by(() => {
    const end = vod.duration ?? Infinity;
    return coveredBy(stretches ?? []).reduce((sum, [a, b]) => sum + Math.max(0, Math.min(b, end) - a), 0);
  });
  const request = $derived(stretches?.find((s) => s.id === vod.stretch) ?? null);
  // After the request's state: its range, unless it's all of it, and how many more wait.
  const detail = $derived(requestDetail(request, vod.duration, vod.waiting, formatTime));
  // Its sound is read with an ffmpeg that's to come first.
  const getting = $derived(partToCome(request, vod) ? ffmpeg.said : null);
  const active = $derived(vod.status === "downloading" || vod.status === "transcribing");
  speechModel.start();
  // Its audio is here, and what it needs to be transcribed, if that's to download first.
  const wait = $derived(speechModel.wait(vod));
  const noModel = $derived(!!wait?.failed);
  // Why the graphics card didn't take it: paused, for the user to say what next.
  const refused = $derived(vod.status === "paused" ? refusedBy(vod) : null);
  $effect(() => {
    if (refused !== null) speechModel.readLeft();
  });
  const showBar = $derived(active || (vod.status === "paused" && vod.progress > 0));
  const platform = $derived(siteName(vod));
  const note = $derived(noteOf(vod));
  // A kept video can be deleted at any time: a transcription running or
  // waiting is canceled first (delete_video).
  const keptVideo = $derived(!!vod.media);

  // The whole video of a YouTube, Twitch or Kick VOD, downloaded on request to
  // play and clip here (videos.svelte.ts); other sites keep theirs anyway.
  videoDownloads.start();
  // Sites without their own player only play here once it's downloaded.
  const canKeep = $derived(vod.platform !== "local");
  const keeping = $derived(videoDownloads.progress.get(vod.id));
  // One that plays as it comes in is read with an ffmpeg that may be to come first.
  const keepingSays = $derived(
    (keeping === 0 && !hasSitePlayer(vod) && !videoDownloads.playsOnceIn.has(vod.id) && ffmpeg.said) ||
      `Downloading the video, ${Math.round((keeping ?? 0) * 100)}%`,
  );
  const keepError = $derived(videoDownloads.errors.get(vod.id));
  const height = $derived(appSettings.value?.video_height ?? DEFAULT_HEIGHT);
  const sizeAt = (h: number) => (vod.duration ? `about ${videoSize(h, vod.duration / 3600)}` : "");
  const keepSize = $derived(sizeAt(height));
  // The quality picked in the note, for this download only.
  let pickedHeight = $state(DEFAULT_HEIGHT);
  let keepButton = $state<HTMLElement>();
  let asking = $state(false);
  function keep() {
    if (keeping !== undefined) {
      stopKeeping();
    } else if (noteHidden()) {
      videoDownloads.keep(vod.id);
    } else {
      pickedHeight = height;
      asking = true;
    }
  }
  function answer(download: boolean, hide: boolean) {
    asking = false;
    if (!download) return;
    // Not asked again: the quality picked becomes the one downloads use.
    if (hide) {
      hideNote();
      if (pickedHeight !== height) appSettings.update({ video_height: pickedHeight });
    }
    videoDownloads.keep(vod.id, pickedHeight);
  }
  /** A sentence about the edits with this VOD's clips, between `before` and `after`; empty if none. */
  const inEdits = (before: string, after: string) => inEditsOf(vod.id, before, after);

  async function stopKeeping() {
    if (
      await ask(
        `Stop downloading the video of “${vod.title}”? What's downloaded so far is deleted.`,
        "Stop",
        "Keep going",
      )
    ) {
      videoDownloads.stop(vod.id);
    }
  }

  /** Runs an action, reporting its error if it fails. */
  function act(action: Promise<unknown>) {
    onerror(null);
    action.catch((e) => onerror(String(e)));
  }
  /** `act` for one that asks for a transcription: what it needs is downloaded first, asked about if need be. */
  const actReady = (action: () => Promise<unknown>) => act(speechModel.whenReady(action));
  // (Of the VOD as it was clicked: another may be in its place by the answer.)
  const resume = (id = vod.id) => actReady(() => api.resumeVod(id));
  const retry = (id = vod.id) => actReady(() => api.retryVod(id));
  const again = (outdated?: boolean, id = vod.id) => actReady(() => api.retranscribeVod(id, outdated));

  const mayDownload = $derived(onDisk(vod) ? "" : ", and the audio may need to download again");

  // Only some of it transcribed, some of that by an older version: those
  // parts again, each a request, their lines replaced as the new ones come.
  async function retranscribeOutdated() {
    if (
      await ask(
        `Transcribe the parts of “${vod.title}” made with an older version again? Their lines will be replaced${mayDownload}.`,
        "Transcribe again",
      )
    ) {
      again(true);
    }
  }

  // The new transcript replaces the old one as it comes.
  async function retranscribe() {
    if (
      await ask(
        `Transcribe “${vod.title}” again? Its current transcript will be replaced${mayDownload}.`,
        "Transcribe again",
      )
    ) {
      again();
    }
  }

  // A kept video can be deleted to free up space. A site with its own player
  // plays it from there instead; any other site's plays here only once downloaded again.
  async function deleteVideo() {
    const clips = inEdits(" Its clips in ", " stay as they are, but can't be made longer without downloading again.");
    onerror(null);
    const told = await api.givenVideos().catch((e) => (onerror(String(e)), null));
    if (!told) return;
    const sure = await ask(deleteVideoAsks(vod, clips, told.vods.includes(vod.id)), "Delete video", "Keep");
    if (sure) act(deleteKeptVideo(vod, told));
  }

  async function cancel() {
    const stretches = await api.transcriptStretches(vod.id).catch(() => []);
    if (await ask(...cancelAsks(vod, stretches))) act(api.cancelVod(vod.id));
  }

  // Removing a VOD with a long transcript and busy chat takes a few seconds
  // (its text is erased, not just dropped); the row says so meanwhile, and
  // goes when it's done (removal.svelte.ts).
  const removing = $derived(removals.has(vod.id));
  // What edits use of its video is copied out before it's deleted, which can take minutes.
  const deletingItsVideo = $derived(deletingVideo.has(vod.id));
  // Refresh details asks its site, which can take seconds (refresh.svelte.ts).
  const refreshingDetails = $derived(refreshing.has(vod.id));
  // Its menu's "Check for a VODscription" asks the file host, which can take seconds too (offers.svelte.ts).
  const checkingOffer = $derived(offers.checking.has(vod.id));
  // Removing it asks as removing several picked does (actions.ts): a VOD that
  // edits use, whether its video goes too, the stretches they use kept first.
  async function remove() {
    onerror(null);
    if (removeAll) return removeAll.run();
    await removeEntries([vod], [], { onremove });
  }
</script>

<button
  class="main"
  class:removing
  onclick={ontoggle}
  onkeydown={onkey}
  title={reorderable ? `Drag to reorder${keyHint("library.rowUp", "library.rowDown")}` : undefined}
>
  <span class="thumb {vod.platform}">
    <!-- The platform tile shows until (and unless) the thumbnail covers it. -->
    <Icon name="play" size={14} />
    {#if vod.thumb}<Thumb name={vod.thumb} />{/if}
    {#if vod.duration}<span class="duration">{formatTime(vod.duration)}</span>{/if}
  </span>
  <span class="text">
    <span class="title" title={vod.title}>{vod.title}</span>
    <span class="meta muted">
      <span class="platform {vod.platform}">{platform}</span>
      {#if vod.channel}<span class="sep">·</span><ChannelDisc {vod} size={14} />{vod.channel}{/if}
    </span>
  </span>
</button>

{#if removing}
  <div class="status-area">
    <span class="status">
      <Spinner label="Removing" />
      Removing…
    </span>
  </div>
{:else if deletingItsVideo || refreshingDetails || checkingOffer || vod.status !== "done" || showBar || vod.error || vod.outdated || note}
  <div class="status-area">
    {#if untouched}
      <span class="status muted">
        {vod.transcribed === "some" && vod.duration && stretches
          ? `Transcribed ${formatTime(covered)} of ${formatTime(vod.duration)}`
          : vod.transcribed === "some"
            ? "Partly transcribed"
            : "Not transcribed"}
      </span>
    {:else if vod.status !== "done"}
      <span
        class="status"
        class:active
        class:error-text={vod.status === "error" || noModel}
        title={waitsForSite(vod) ? KEEPS_TRYING : undefined}
      >
        {#if active}<span class="pulse" aria-hidden="true"></span>{/if}
        {#if vod.status === "error" || noModel}<Icon name="error" size={13} />{/if}
        {#if getting}{getting}{:else}{requestSays(vod, vod, wait)}{#if showBar}<span class="pct"
              >{Math.round(vod.progress * 100)}%</span
            >{/if}{/if}{detail}
      </span>
    {/if}
    {#if showBar}
      <Progress value={getting ? (ffmpeg.progress ?? 0) : vod.progress} paused={vod.status === "paused"} thin />
    {/if}
    {#if noModel}
      <span class="note error-text why">{wait?.failed}</span>
    {:else if refused}
      <span class="note why">{refused}</span>
      <span class="note">
        <button class="link accent" onclick={() => resume()}>Try again</button> ·
        <button class="link accent" onclick={() => act(api.useProcessor(vod.id))}>{speechModel.useProcessor}</button>
      </span>
    {:else if vod.status === "error" && vod.error}
      <span class="note error-text" title={vod.error}>{vod.error}</span>
    {:else if vod.outdated}
      <span
        class="note warn-text"
        title="VODscribe's speech recognition has improved since this was made. Transcribe it again for a better transcript."
      >
        <Icon name="warning" size={13} />
        {vod.status === "done" || untouched ? "Made with an older version" : "Will restart with the newer version"}
      </span>
    {:else if note}
      <span class="note muted" title={note}>{note}</span>
    {/if}
    {#if deletingItsVideo}
      <span class="status">
        <Spinner label="Deleting the video" />
        Deleting the video…
      </span>
    {/if}
    <!-- Asking its site, or the file host, can take seconds, beside whatever else it's doing: said under that, which stays. -->
    {#if refreshingDetails}
      <span class="status">
        <Spinner label="Refreshing details" />
        Refreshing details…
      </span>
    {/if}
    {#if checkingOffer}
      <span class="status">
        <Spinner label="Checking for a VODscription" />
        Checking for a VODscription…
      </span>
    {/if}
  </div>
{/if}

<div class="actions" class:removing inert={removing} role="group" aria-label={vod.title}>
  <!-- Published annotations for it (offers.svelte.ts): at the left, apart from what's done to the VOD itself. -->
  {#if vod.annotations === "available"}
    {@const label = vod.annotations_newer
      ? "A newer VODscription is available for this VOD"
      : "Get the VODscription for this VOD"}
    <button
      class="row-act gift"
      class:newer={vod.annotations_newer}
      onclick={() => void offers.gift(vod)}
      disabled={offers.asking}
      title={label}
      aria-label={label}
    >
      <Icon name="gift" size={15} />
    </button>
  {/if}
  {#if untouched}
    <!-- Clicking is the decision: no question. The rest is each part not transcribed. -->
    {@const label = together
      ? `Transcribe all ${together.count} picked`
      : vod.transcribed === "some"
        ? "Transcribe the rest"
        : "Transcribe"}
    <!-- Picked with others: hovered, all it would transcribe light up; clicked, they're all asked for. -->
    <button
      class="row-act"
      onclick={() => (together ? together.run() : act(transcribe(vod)))}
      onmouseenter={() => together?.lit(true)}
      onmouseleave={() => together?.lit(false)}
      onfocus={() => together?.lit(true)}
      onblur={() => together?.lit(false)}
      title={label}
      aria-label={label}
      {...demoOff("The web demo can't transcribe. In the app, this transcribes the VOD.")}
    >
      <Icon name="captions" size={15} />
    </button>
    {#if vod.outdated}
      <button
        class="row-act warn"
        onclick={retranscribeOutdated}
        title="Transcribe again with the newer version: the parts made with an older one"
        aria-label="Transcribe again"
        {...demoOff("The web demo can't transcribe. In the app, this transcribes the VOD again.")}
      >
        <Icon name="redo" size={15} />
      </button>
    {/if}
  {:else if vod.status === "error"}
    <button class="row-act" onclick={() => retry()} title="Try again" aria-label="Try again">
      <Icon name="redo" size={15} />
    </button>
  {:else if vod.status === "paused"}
    <!-- Resuming an outdated transcript starts over, like transcribing again. -->
    {#if !refused}
      <button
        class="row-act"
        class:warn={vod.outdated}
        onclick={() => resume()}
        title={vod.outdated ? "Resume (starts over with the newer version)" : "Resume"}
        aria-label="Resume"
      >
        <Icon name="play" size={15} />
      </button>
    {/if}
    <button class="row-act" onclick={cancel} title="Cancel" aria-label="Cancel">
      <Icon name="x" size={15} />
    </button>
  {:else if vod.status !== "done"}
    {#if noModel}
      <button
        class="row-act"
        onclick={() => speechModel.retry(vod)}
        title="Download the {wait?.what} again"
        aria-label="Download the {wait?.what} again"
      >
        <Icon name="redo" size={15} />
      </button>
    {/if}
    <button class="row-act" onclick={() => act(api.pauseVod(vod.id))} title="Pause" aria-label="Pause">
      <Icon name="pause" size={15} />
    </button>
    <button class="row-act" onclick={cancel} title="Cancel" aria-label="Cancel">
      <Icon name="x" size={15} />
    </button>
  {:else}
    <button
      class="row-act"
      class:warn={vod.outdated}
      onclick={retranscribe}
      title={vod.outdated ? "Transcribe again with the newer version" : "Transcribe again"}
      aria-label="Transcribe again"
      {...demoOff("The web demo can't transcribe. In the app, this transcribes the VOD again.")}
    >
      <Icon name="redo" size={15} />
    </button>
  {/if}
  {#if canKeep && !vod.media}
    <button
      class="row-act keep"
      class:failed={keepError}
      bind:this={keepButton}
      onclick={keep}
      title={keeping !== undefined
        ? `${keepingSays}. Click to stop.`
        : keepError
          ? `Couldn't download the video: ${keepError} Click to try again.`
          : hasSitePlayer(vod)
            ? `Download the video, up to ${height}p${keepSize ? `, ${keepSize}` : ""}. It then plays here, exact to the frame.`
            : `Download the video, up to ${height}p${keepSize ? `, ${keepSize}` : ""}. It plays here as it downloads.`}
      aria-label={keeping !== undefined ? "Stop downloading the video" : "Download the video"}
      {...demoOff("The web demo can't download videos. In the app, this downloads the VOD's video to clip it.")}
    >
      {#if keeping !== undefined}
        <svg class="ring" viewBox="0 0 20 20" aria-hidden="true">
          <circle cx="10" cy="10" r="7.5" class="track" />
          <circle cx="10" cy="10" r="7.5" class="done" style:stroke-dasharray="{keeping * 47.1} 47.1" />
        </svg>
      {:else}
        <Icon name={keepError ? "warning" : "download"} size={15} />
      {/if}
    </button>
  {/if}
  {#if hasFile(vod)}
    <button
      class="row-act"
      onclick={() => showVodFile(vod)}
      title="Show the file in its folder"
      aria-label="Show in folder"
    >
      <Icon name="folder" size={15} />
    </button>
  {/if}
  {#if keptVideo && !deletingItsVideo}
    <button
      class="row-act"
      onclick={deleteVideo}
      title={`Delete the video kept on this computer${vod.transcribed === "none" ? "" : " (the transcript stays)"}`}
      aria-label="Delete video"
    >
      <Icon name="video-off" size={15} />
    </button>
  {/if}
  <button
    class="row-act"
    onclick={remove}
    title={removeAll?.label ?? "Remove"}
    aria-label={removeAll?.label ?? "Remove"}
    {...demoOff("The web demo keeps its VODs. In the app, this removes a VOD and its transcript.")}
  >
    <Icon name="trash" size={15} />
  </button>
</div>

<!-- Only while it asks: each one listens to the whole window, and there can be thousands of rows. -->
{#if canKeep && asking}
  <Popover bind:open={asking} anchor={keepButton} label="Before downloading the video" width={340} asks>
    <PermissionNote
      action="Download video"
      hideLabel="Don't ask again{pickedHeight !== height ? ` (and download at ${pickedHeight}p from now on)` : ''}"
      onanswer={answer}
    >
      <div class="quality" role="radiogroup" aria-label="Video quality">
        {#each HEIGHTS as h (h)}
          <button
            role="radio"
            aria-checked={pickedHeight === h}
            class:on={pickedHeight === h}
            onclick={() => (pickedHeight = h)}>{h}p</button
          >
        {/each}
      </div>
      <p class="muted">
        Up to {pickedHeight}p{sizeAt(pickedHeight) ? `, ${sizeAt(pickedHeight)}` : ""}. It's kept until you delete it.
      </p>
    </PermissionNote>
  </Popover>
{/if}

<style>
  /* Being removed: faded, and its actions out of reach. */
  .removing {
    opacity: 0.5;
  }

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
    background: var(--surface-3);
    color: var(--muted);
    display: flex;
    align-items: center;
    justify-content: center;
    overflow: hidden;
  }

  .thumb.youtube {
    background: color-mix(in srgb, var(--youtube) 18%, var(--surface-3));
  }

  .thumb.twitch {
    background: color-mix(in srgb, var(--twitch) 22%, var(--surface-3));
  }

  .thumb.kick {
    background: color-mix(in srgb, var(--kick) 20%, var(--surface-3));
  }

  .duration {
    position: absolute;
    right: 3px;
    bottom: 3px;
    padding: 0 4px;
    border-radius: 3px;
    background: rgb(0 0 0 / 0.75);
    color: #fff;
    font-family: var(--mono);
    font-size: 10px;
    line-height: 16px;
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
    display: -webkit-box;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    -webkit-box-orient: vertical;
    overflow: hidden;
  }

  .meta {
    font-size: 12px;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .status-area {
    display: flex;
    flex-direction: column;
    gap: 4px;
    margin-top: 7px;
    font-size: 12px;
  }

  .status {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  /* Why the speech model it waits for didn't download; it may hold a link. */
  .why {
    overflow-wrap: anywhere;
  }

  .pct {
    color: var(--muted);
    font-variant-numeric: tabular-nums;
  }

  .pulse {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: var(--accent);
    animation: pulse 1.6s ease-in-out infinite;
  }

  @keyframes pulse {
    50% {
      opacity: 0.35;
    }
  }

  /* Notes wrap, so an error reads in full. */
  .note {
    display: flex;
    align-items: flex-start;
    gap: 5px;
    min-width: 0;
    line-height: 1.4;
  }

  .note :global(svg) {
    flex: none;
  }

  .actions {
    display: flex;
    gap: 2px;
    justify-content: flex-end;
    margin-top: 4px;
    margin-right: -6px;
  }

  .row-act.gift {
    position: relative;
    margin-right: auto;
    color: var(--accent);
  }

  /* Newer than what it brought in: a dot on the gift, as on an app icon with news. */
  .row-act.gift.newer::after {
    content: "";
    position: absolute;
    top: 3px;
    right: 3px;
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: var(--accent);
  }

  /* The video's download: where Delete video is once it's here. */
  .row-act.keep {
    display: inline-flex;
    align-items: center;
    justify-content: center;
  }

  .row-act.failed {
    color: var(--warn);
  }

  .ring {
    width: 15px;
    height: 15px;
    transform: rotate(-90deg);
  }

  .ring circle {
    fill: none;
    stroke-width: 2.5;
  }

  .ring .track {
    stroke: var(--surface-3);
  }

  .ring .done {
    stroke: var(--accent);
    transition: stroke-dasharray 0.25s linear;
  }

  .quality {
    display: flex;
    gap: 6px;
  }

  .quality button {
    flex: 1;
    height: 28px;
    font-size: 12px;
  }

  .quality button.on {
    border-color: var(--accent);
    background: var(--accent-soft);
    color: var(--text);
  }

  .row-act.warn {
    color: var(--warn);
  }

  @media (prefers-reduced-motion: reduce) {
    .ring .done {
      transition: none;
    }
  }
</style>
