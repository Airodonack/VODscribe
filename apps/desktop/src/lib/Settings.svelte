<script lang="ts">
  // Settings, a section at a time; which one is shown, and the list of them,
  // are settingsWindow.svelte.ts's, so a section can be opened from elsewhere.
  import { CODEC_NAMES, QUALITY_NAMES } from "./dragout";
  import { codecChoices } from "./codecs";
  import Controls from "./Controls.svelte";
  import EmoteProviders from "./EmoteProviders.svelte";
  import { settings as appSettings } from "./appSettings.svelte";
  import { Attempt } from "./attempt.svelte";
  import { onDestroy, onMount } from "svelte";
  import { ask } from "./ask";
  import {
    api,
    events,
    type ClipCodec,
    type ClipQuality,
    type Device,
    type DownloadProgress,
    type FfmpegCodecs,
    type GivenVideos,
    type GpuStatus,
    type UnlistenFn,
  } from "./api";
  import Icon from "./Icon.svelte";
  import { LICENSES, PRIVACY, SUPPORT } from "./links";
  import { openLink, openOutside } from "./openLink";
  import DeleteAll from "./DeleteAll.svelte";
  import DownloadStep from "./DownloadStep.svelte";
  import Progress from "./Progress.svelte";
  import { DEFAULT_HEIGHT, HEIGHTS, formatBytes, os, videoSize } from "./platform";
  import { foundVodscription, shows } from "./asks";
  import Tip from "./Tip.svelte";
  import { CANNOT, updates } from "./updates.svelte";
  import { givenAsks, videosLeft } from "./videos.svelte";
  import { SECTIONS, settingsWindow } from "./settingsWindow.svelte";

  /** `oncleared`: Repair is over, having deleted all it does (`whole`) or stopped partway: setup may be needed. */
  let { oncleared }: { oncleared: (whole: boolean) => void } = $props();

  let device = $derived<Device>(appSettings.value?.device ?? "cpu");
  let themeChoice = $derived(appSettings.value?.theme ?? "system");
  const THEMES = [
    { id: "system", label: "System", icon: "monitor" },
    { id: "light", label: "Light", icon: "sun" },
    { id: "dark", label: "Dark", icon: "moon" },
  ] as const;
  let cacheBytes = $state<number | null>(null);
  let mediaBytes = $state<number | null>(null);
  let videoHeight = $derived(appSettings.value?.video_height ?? DEFAULT_HEIGHT);
  let clipCodec = $derived<ClipCodec>(appSettings.value?.clip_codec ?? "h264");
  let clipQuality = $derived<ClipQuality>(appSettings.value?.clip_quality ?? "standard");
  /** The clip codecs offered, each with the file it goes in (crates/core `ClipCodec::format`) and its help line. */
  const CODECS = [
    {
      id: "h264",
      format: "mp4",
      label: CODEC_NAMES.h264,
      hint: "Small files that nearly every video editor and player opens.",
    },
    {
      id: "h265",
      format: "mp4",
      label: CODEC_NAMES.h265,
      hint: "Smaller files, but some editors and Windows players can't open them.",
    },
    {
      id: "dnxhr",
      format: "mov",
      label: CODEC_NAMES.dnxhr,
      hint: "Large files that scrub smoothly in DaVinci Resolve and Premiere.",
    },
    {
      id: "prores",
      format: "mov",
      label: CODEC_NAMES.prores,
      hint: "Large files that scrub smoothly in Final Cut and other Apple editors.",
    },
  ] as const;
  // The formats the ffmpeg in use can't make, greyed out (codecs.ts); asked
  // each time the section opens, as the ffmpeg may have changed meanwhile.
  // Only the latest answer applies, as with `refresh`.
  // Null until the first answer, which comes in a moment: a format clicked
  // meanwhile is held, and picked then unless it's one of them.
  let missingCodecs = $state<FfmpegCodecs | null>(null);
  let heldPick: (typeof CODECS)[number] | null = null;
  let askedCodecs = 0;
  $effect(() => {
    if (settingsWindow.section !== "encoding") return;
    const n = ++askedCodecs;
    api
      .missingClipCodecs()
      .catch((): FfmpegCodecs => ({ missing: [], own: true }))
      .then((ffmpeg) => {
        if (n !== askedCodecs) return;
        missingCodecs = ffmpeg;
        const held = heldPick;
        heldPick = null;
        if (held && !ffmpeg.missing.includes(held.id)) pickCodec(held);
      });
  });
  let codecs = $derived(codecChoices(CODECS, clipCodec, missingCodecs));
  function pickCodec(c: (typeof CODECS)[number]) {
    appSettings.update({ clip_codec: c.id, clip_format: c.format });
  }
  const QUALITIES = [
    { id: "proxy", label: QUALITY_NAMES.proxy },
    { id: "standard", label: QUALITY_NAMES.standard },
    { id: "high", label: QUALITY_NAMES.high },
  ] as const;
  let askForAnnotations = $derived(appSettings.value?.ask_for_annotations ?? true);
  let loadCastPictures = $derived(appSettings.value?.load_cast_pictures ?? true);
  // The notes that can be stopped (asks.ts): each switch on while its note shows.
  let askBeforeDownloading = $derived(shows(appSettings.value, "ask_before_downloading"));
  let suggestMov = $derived(shows(appSettings.value, "suggest_mov_for_resolve"));
  // What's done with a VODscription found after an add (asks.ts); the offer's
  // "Don't ask again" picks Use it or Don't use it.
  let foundVodscriptionIs = $derived(foundVodscription(appSettings.value));
  const FOUND = [
    { id: "ask", label: "Ask" },
    { id: "always", label: "Use it" },
    { id: "never", label: "Don't use it" },
  ] as const;
  // The video clips and edits fetched from sites: how much is kept (mostly what edits use).
  let footageBytes = $state<number | null>(null);
  let footageNote = $state<string | null>(null);
  const deleteFootage = new Attempt(async () => {
    footageNote = null;
    await api.clearFootage();
    asked++;
    footageBytes = await api.footageBytes();
    if (footageBytes) footageNote = "What's left is in use, mostly by your edits.";
  });
  // The files of deleted clips, kept for undo: what they take.
  let heldBytes = $state<number | null>(null);
  const deleteHeld = new Attempt(async () => {
    try {
      await api.deleteHeldClips();
    } finally {
      // One that couldn't be deleted leaves the rest gone.
      asked++;
      heldBytes = await api.heldClipsSize().catch(() => heldBytes);
    }
  });
  async function deleteHeldClips() {
    const ok = await ask(
      `Delete the files of the clips you've deleted${heldBytes ? ` (${formatBytes(heldBytes)})` : ""}? ` +
        "Undo then has to make those clips again, and can't if their video is gone.",
      "Delete the files",
      "Keep",
    );
    if (ok) await deleteHeld.run();
  }
  // The copy of the library from before 0.7.5 changed it: what it takes. It's
  // the only way back to an older version, so nothing else deletes it.
  let oldLibraryBytes = $state<number | null>(null);
  const deleteCopy = new Attempt(async () => {
    await api.deleteOldLibrary();
    oldLibraryBytes = await api.oldLibrarySize();
  });
  async function deleteOldLibrary() {
    const ok = await ask(
      `Delete the copy of your library from before 0.7.5${oldLibraryBytes ? ` (${formatBytes(oldLibraryBytes)})` : ""}? ` +
        "Without it there's no going back to an older version of VODscribe with your library. The library you use now stays.",
      "Delete the copy",
      "Keep",
    );
    if (ok) await deleteCopy.run();
  }
  let gpu = $state<GpuStatus | null>(null);
  // Bytes the processor still needs to transcribe: 0 with its speech model here.
  let processorNeeds = $state(0);
  let step = $state<DownloadProgress | null>(null);
  // The GPU add-on's, in Transcription; what else can fail says why beside its own button (`Attempt`).
  let error = $state<string | null>(null);
  const unlisten: UnlistenFn[] = [];
  let timer: ReturnType<typeof setInterval> | undefined;

  // Refreshes overlap (every 5 s, and on gpu-done): only the latest asked
  // applies, so one asked before the add-on finished can't bring its bar back,
  // nor one asked before videos were deleted their size.
  let asked = 0;
  async function refresh() {
    const n = ++asked;
    const [status, processor, cache, media, footage, held, oldLibrary] = await Promise.all([
      api.gpuStatus(),
      api.processorBytes(),
      api.cacheSize(),
      api.mediaSize(),
      api.footageBytes().catch(() => null),
      api.heldClipsSize().catch(() => null),
      api.oldLibrarySize().catch(() => null),
    ]);
    if (n !== asked) return;
    gpu = status;
    processorNeeds = processor;
    // Opened partway through a download: start from where it is, not a blank
    // bar until the next progress event (which can be a while between files).
    if (gpu.installing && !step && gpu.progress) step = gpu.progress;
    if (!gpu.installing) step = null;
    cacheBytes = cache;
    mediaBytes = media;
    footageBytes = footage;
    heldBytes = held;
    oldLibraryBytes = oldLibrary;
  }

  const openVideos = new Attempt(() => api.openVideosDir());
  const openData = new Attempt(() => api.openDataDir());
  const openFiles = new Attempt(() => api.openFilesDir());
  // Said here: a toast is behind this window.
  const openPrivacy = new Attempt(() => openOutside(PRIVACY));
  const openLicenses = new Attempt(() => openOutside(LICENSES));
  const openSupport = new Attempt(() => openOutside(SUPPORT));

  let videosNote = $state<string | null>(null);
  // What was said of those other apps were given, as it was asked: only they go too.
  let told: GivenVideos | null = null;
  const deleteVideos = new Attempt(async () => {
    videosNote = null;
    videosNote = videosLeft(await api.deleteAllVideos(told));
    asked++;
    mediaBytes = await api.mediaSize();
  });
  async function deleteAllVideos() {
    told = await api.givenVideos().catch(() => null);
    const ok = await ask(
      `Delete all downloaded videos${mediaBytes ? ` (${formatBytes(mediaBytes)})` : ""}? Transcripts, clips and what your edits use stay; ` +
        "VODs from Kick, Twitch and YouTube then play from their sites, and others have to be downloaded again to play. " +
        "Downloads under way stop, and so does transcribing from a video, keeping what's transcribed so far." +
        givenAsks(told?.vods.length ?? 0),
      "Delete videos",
      "Keep",
    );
    if (ok) await deleteVideos.run();
  }

  // Every setting back as it starts; the library and everything in it stay.
  async function resetSettings() {
    const ok = await ask(
      "Put every setting back as it was when VODscribe was new? Your library, transcripts, clips, edits and videos stay.",
      "Reset",
      "Keep",
    );
    if (ok) await appSettings.reset();
  }

  const repair = new Attempt(async () => {
    let whole = false;
    try {
      await api.clearCache();
      whole = true;
    } finally {
      oncleared(whole);
    }
  });
  async function clearCache() {
    const amount = cacheBytes ? ` ${formatBytes(cacheBytes)}` : "";
    const ok = await ask(
      `Repair VODscribe? This deletes the parts it downloaded to run${amount ? ` (${amount.trim()})` : ""}, and any ` +
        "unfinished downloads, then sets it up again. Transcriptions in progress are paused. Your library, transcripts, " +
        "chats and kept videos stay. What transcribing needs downloads again when you next transcribe.",
      "Repair",
    );
    if (!ok) return;
    await repair.run();
    await refresh();
  }

  // Settings can close before this async setup finishes; anything set up
  // after that is torn down straight away.
  let destroyed = false;
  const keep = (u: UnlistenFn) => (destroyed ? u() : unlisten.push(u));

  onMount(async () => {
    await appSettings.load();
    keep(await events.gpuProgress((progress) => (step = progress)));
    keep(await events.ytDlpProgress((progress) => (ytDlpStep = progress)));
    keep(
      await events.gpuDone((e) => {
        step = null;
        error = e;
        refresh();
      }),
    );
    await refresh();
    // Free VRAM changes as other programs use the GPU.
    if (!destroyed) timer = setInterval(refresh, 5000);
  });
  onDestroy(() => {
    destroyed = true;
    clearInterval(timer);
    unlisten.forEach((u) => u());
  });

  let dataDir = $state<string | null>(null);
  api.dataDir().then(
    (d) => (dataDir = d),
    () => {},
  );
  let filesDir = $state<string | null>(null);
  api.filesDir().then(
    (d) => (filesDir = d),
    () => {},
  );

  async function choose(d: Device) {
    await appSettings.update({ device: d });
  }

  // Platforms change often enough that an old yt-dlp stops working.
  let updating = $state(false);
  let ytDlpStatus = $state<string | null>(null);
  // The step under way, named like the GPU add-on's: signature check, download, install.
  let ytDlpStep = $state<DownloadProgress | null>(null);
  async function updateYtDlp() {
    if (updating) return;
    updating = true;
    ytDlpStatus = null;
    try {
      ytDlpStatus = await api.updateYtDlp();
    } catch (e) {
      ytDlpStatus = String(e);
    } finally {
      updating = false;
      ytDlpStep = null;
    }
  }

  async function install() {
    error = null;
    // With nothing here to transcribe with, it's what's chosen to: as the first transcription's question has it.
    if (processorNeeds) await choose("gpu");
    await api.installGpuPack().catch((e) => (error = String(e)));
    await refresh();
  }

  // Bytes of the add-on already here while it isn't installed: what a failed
  // install left, or what an update didn't change. An install goes on from them.
  let partial = $derived(gpu && !gpu.installed ? gpu.downloaded_bytes : 0);

  async function remove() {
    const then = processorNeeds
      ? `The next VOD you transcribe then needs a download of about ${formatBytes(processorNeeds)}.`
      : "VODs will be transcribed with the processor.";
    const question = partial
      ? `Remove the ${formatBytes(partial)} of the GPU add-on downloaded so far? ${then}`
      : `Remove the GPU add-on? ${then}`;
    if (!(await ask(question, "Remove", "Keep"))) return;
    error = null;
    try {
      await api.removeGpuPack();
      // Only once it's gone: refused, as while a VOD is transcribed with it, the GPU stays chosen.
      if (device === "gpu") await choose("cpu");
    } catch (e) {
      error = String(e);
    }
    await refresh();
  }

  // The card's whole memory is less than the smallest job needs free.
  let tooSmall = $derived(!!gpu?.gpu && gpu.gpu.total_mb < gpu.min_free_mb);

  // Why GPU can't be chosen right now, if it can't.
  let blocker = $derived.by(() => {
    if (!gpu) return "Checking…";
    if (!gpu.supported) return "Not available on this kind of computer.";
    if (!gpu.worker) return "This version of VODscribe can't use graphics cards.";
    if (!gpu.gpu) return "No NVIDIA graphics card found.";
    if (tooSmall) return `Needs a graphics card with at least ${Math.ceil(gpu.min_free_mb / 1024)} GB of memory.`;
    if (partial) return `Needs the rest of the GPU add-on, about ${formatBytes(gpu.download_bytes)}.`;
    if (!gpu.installed) return `Needs the GPU add-on, a one-time download of about ${formatBytes(gpu.download_bytes)}.`;
    return null;
  });
  // Too little of the card's memory is free for a VOD, by what else uses it:
  // said to who chose the card, not while a VOD of ours is what's on it.
  let full = $derived(
    device === "gpu" && blocker === null && !gpu?.transcribing && gpu?.gpu && gpu.gpu.free_mb < gpu.min_free_mb,
  );
  // Not for a card too small for it, but to remove what's here of it.
  let offerPack = $derived(gpu?.supported && gpu.worker && gpu.gpu && (!tooSmall || gpu.installed || partial));
</script>

<!-- Why `attempt` didn't work, under its button. -->
{#snippet failure(attempt: Attempt)}
  {#if attempt.error}<p class="error-text hint" role="alert">{attempt.error}</p>{/if}
{/snippet}

<div class="settings">
  <nav aria-label="Settings sections">
    {#each SECTIONS as s (s.id)}
      <button
        class:on={settingsWindow.section === s.id}
        aria-current={settingsWindow.section === s.id ? "true" : undefined}
        data-autofocus={settingsWindow.section === s.id ? "" : undefined}
        onclick={() => (settingsWindow.section = s.id)}
        ><Icon name={s.icon} size={16} /><span class="name">{s.label}</span></button
      >
    {/each}
  </nav>
  <div class="pane">
    <!-- A change or Reset that wasn't saved, or settings that can't be read: whichever section it was asked in. -->
    {#if appSettings.error}<p class="error-text unsaved" role="alert">{appSettings.error}</p>{/if}
    {#if settingsWindow.section === "transcription"}
      <section>
        <span class="eyebrow">Transcribe with</span>
        <div class="options" role="radiogroup" aria-label="Transcribe with">
          <label class="option" class:checked={device === "cpu"}>
            <input type="radio" name="device" checked={device === "cpu"} onchange={() => choose("cpu")} />
            <span class="option-text">
              <span class="option-title">Processor <span class="muted">(CPU)</span></span>
              <span class="muted"
                >Works on any computer.{#if processorNeeds}
                  Downloads about {formatBytes(processorNeeds)} when you next transcribe with it.{/if}</span
              >
            </span>
          </label>
          <label class="option" class:checked={device === "gpu"} class:disabled={blocker !== null}>
            <input
              type="radio"
              name="device"
              checked={device === "gpu"}
              disabled={blocker !== null}
              onchange={() => choose("gpu")}
            />
            <span class="option-text">
              <span class="option-title">
                Graphics card <span class="muted">(GPU)</span>
                {#if gpu?.gpu}<span class="muted detail">{gpu.gpu.name}</span>{/if}
              </span>
              <span class="muted">
                {#if blocker}{blocker}{:else}NVIDIA only. Several times faster.{/if}
              </span>
            </span>
          </label>
        </div>
        {#if full && gpu}
          <p class="hint warn-text">
            <Icon name="warning" size={13} /> Your graphics card has too little memory free{processorNeeds
              ? " to transcribe"
              : ", so VODs use the processor for now"}. They need {formatBytes(gpu.min_free_mb * 1e6)} of it.
          </p>
        {/if}

        {#if offerPack}
          {#if step || gpu?.installing}
            <div class="progress">
              <!-- The exact component, for the people who chose the GPU add-on. -->
              <DownloadStep
                progress={step}
                waiting="Downloading the GPU add-on"
                oncancel={() => api.cancelGpuInstall().catch((e) => (error = String(e)))}
              />
            </div>
          {:else if partial && gpu}
            <p class="hint muted">
              {formatBytes(partial)} of {formatBytes(partial + gpu.download_bytes)} downloaded
            </p>
            {#if !tooSmall}
              <button onclick={install}><Icon name="download" size={14} /> Download the rest of the GPU add-on</button>
            {/if}
            <button class="link" onclick={remove}>Remove what's downloaded</button>
          {:else if !gpu?.installed}
            <button onclick={install}
              ><Icon name="download" size={14} /> Download GPU add-on (about {formatBytes(
                gpu?.download_bytes ?? 0,
              )})</button
            >
          {:else}
            <p class="verified">
              <Tip
                text="VODscribe checked that every file is exactly what was published, so nothing was damaged or tampered with."
              >
                <Icon name="shield" size={12} /> GPU add-on installed and checked
              </Tip>
            </p>
            <button class="link" onclick={remove}>Remove GPU add-on</button>
          {/if}
        {:else if gpu?.downloaded_bytes && !gpu.installing}
          <!-- Its card taken out, or not found: the add-on is no use, and can still be removed. -->
          <button class="link" onclick={remove}>Remove GPU add-on</button>
        {/if}
        {#if error}<p class="error-text hint" role="alert">{error}</p>{/if}
        <p class="muted hint">Changes apply from the next VOD.</p>
      </section>
    {:else if settingsWindow.section === "appearance"}
      <section>
        <span class="eyebrow">Appearance</span>
        <p class="label">Theme</p>
        <div class="segmented" role="radiogroup" aria-label="Theme">
          {#each THEMES as t (t.id)}
            <button
              role="radio"
              aria-checked={themeChoice === t.id}
              class:on={themeChoice === t.id}
              onclick={() => appSettings.update({ theme: t.id })}
            >
              <Icon name={t.icon} size={14} />
              {t.label}
            </button>
          {/each}
        </div>
        <p class="label">Chat emotes</p>
        <EmoteProviders />
      </section>
    {:else if settingsWindow.section === "controls"}
      <Controls />
    {:else if settingsWindow.section === "storage"}
      <section>
        <span class="eyebrow">Storage</span>
        <p class="label">Downloaded videos</p>
        <p class="muted hint">
          Videos kept here to play and clip: those of VODs from sites other than Kick, Twitch and YouTube, and of those
          three when downloaded with the download button on their row{mediaBytes
            ? `. They use ${formatBytes(mediaBytes)}`
            : ""}. Delete one with the crossed-out camera in its row to free up space; its transcript stays.
        </p>
        <div class="segmented" role="radiogroup" aria-label="Video quality">
          {#each HEIGHTS as h (h)}
            <button
              role="radio"
              aria-checked={videoHeight === h}
              class:on={videoHeight === h}
              onclick={() => appSettings.update({ video_height: h })}
            >
              {h}p
            </button>
          {/each}
        </div>
        <p class="muted hint">
          Up to {videoHeight}p, for kept videos and clips. An hour is about {videoSize(videoHeight)}. Applies to videos
          downloaded from now on.
        </p>
        <div class="row-buttons">
          <button onclick={() => openVideos.run()}>Open folder</button>
          <button class="danger-outline" onclick={deleteAllVideos} disabled={deleteVideos.running || !mediaBytes}>
            {deleteVideos.running ? "Deleting…" : "Delete all downloaded videos…"}
          </button>
        </div>
        {@render failure(openVideos)}
        {@render failure(deleteVideos)}
        {#if videosNote}<p class="muted hint">{videosNote}</p>{/if}
        <p class="label">Fetched video</p>
        <p class="muted hint">
          Clips and edits of VODs from Kick, Twitch and YouTube fetch the stretches of video they need. What your edits
          use is kept, as the site may not have it any more; the rest goes about an hour after its last use, and is
          fetched again if needed.{footageBytes ? ` Fetched video takes ${formatBytes(footageBytes)} now.` : ""}
        </p>
        <button
          class="danger-outline"
          onclick={() => deleteFootage.run()}
          disabled={deleteFootage.running || !footageBytes}
        >
          {deleteFootage.running ? "Deleting…" : "Delete fetched video"}
        </button>
        {@render failure(deleteFootage)}
        {#if footageNote}<p class="muted hint">{footageNote}</p>{/if}
        {#if heldBytes}
          <p class="label">Deleted clips</p>
          <p class="muted hint">
            When you delete a clip whose video isn't on this computer, its file is kept so undo can bring it back. It
            goes when VODscribe next starts, or sooner once undo can't reach it. Deleted clips take {formatBytes(
              heldBytes,
            )} now.
          </p>
          <button class="danger-outline" onclick={deleteHeldClips} disabled={deleteHeld.running}>
            {deleteHeld.running ? "Deleting…" : "Delete their files…"}
          </button>
          {@render failure(deleteHeld)}
        {/if}
        {#if oldLibraryBytes}
          <p class="label">Library from before 0.7.5</p>
          <p class="muted hint">
            0.7.5 changed your library: 0.7.4 won't open it now, and earlier versions open it but miss the files of
            newer VODs. This copy from before is the way back to them, and goes in the library's place before you start
            one. It takes {formatBytes(oldLibraryBytes)}, holds what you've deleted since too, and stays until you
            delete it here.
          </p>
          <button class="link" onclick={() => openLink(`${SUPPORT}#older-version`)}
            >How to go back <Icon name="external" size={12} /></button
          >
          <button class="danger-outline" onclick={deleteOldLibrary} disabled={deleteCopy.running}>
            {deleteCopy.running ? "Deleting…" : "Delete the copy…"}
          </button>
          {@render failure(deleteCopy)}
        {/if}
      </section>
    {:else if settingsWindow.section === "encoding"}
      <section>
        <span class="eyebrow">Encoding</span>
        <p class="label">Clips and edits are made as</p>
        <div class="segmented" role="radiogroup" aria-label="Clip format">
          {#each codecs.shown as c (c.id)}
            <!-- Greyed out but not disabled, so its title shows on hover. -->
            <button
              role="radio"
              aria-checked={c.on}
              aria-disabled={c.greyed}
              class:on={c.on}
              class:greyed={c.greyed}
              title={c.why}
              onclick={() => {
                if (missingCodecs === null) heldPick = c;
                else if (c.pickable) pickCodec(c);
              }}
            >
              {c.label}
            </button>
          {/each}
        </div>
        <p class="muted hint">{codecs.hint}</p>
        <p class="label">Quality</p>
        <div class="segmented" role="radiogroup" aria-label="Clip quality">
          {#each QUALITIES as q (q.id)}
            <button
              role="radio"
              aria-checked={clipQuality === q.id}
              class:on={clipQuality === q.id}
              onclick={() => appSettings.update({ clip_quality: q.id })}
            >
              {q.label}
            </button>
          {/each}
        </div>
        <p class="muted hint">A clip or edit made in another format or quality is made again when next dragged out.</p>
        {#if os === "linux"}
          <label class="toggle">
            <input
              type="checkbox"
              checked={suggestMov}
              onchange={(e) => appSettings.update({ suggest_mov_for_resolve: e.currentTarget.checked })}
            />
            Ask about MOV when dropping on Resolve
          </label>
          <p class="muted hint">Resolve on Linux can't open MP4 clips.</p>
        {/if}
      </section>
    {:else if settingsWindow.section === "updates"}
      <section>
        <span class="eyebrow">Updates</span>
        {#if updates.from}
          <p class="muted hint">
            This copy gets its updates from {updates.from}, so VODscribe doesn't check for them.
          </p>
        {:else if !updates.asks}
          <p class="muted hint">{CANNOT}</p>
        {:else}
          <p class="muted hint">
            VODscribe checks at every start and once a day, and downloads new versions. They install only when you say
            so.
          </p>
          {#if updates.ready}
            <button class="primary" onclick={() => updates.install()} aria-disabled={updates.installing}>
              {updates.installing ? "Updating…" : `Restart to update to ${updates.ready.version}`}
            </button>
          {:else}
            <button
              onclick={() => updates.check(true)}
              aria-disabled={updates.checking || updates.downloading !== null}
            >
              {updates.checking
                ? "Checking…"
                : updates.downloading
                  ? `Downloading ${updates.downloading}…`
                  : "Check for updates"}
            </button>
            {#if updates.downloading}
              <Progress value={updates.progress ?? 0} indeterminate={updates.progress === null} />
            {/if}
          {/if}
        {/if}
        {#if updates.error}
          <p class="error-text hint" role="alert">{updates.error}</p>
        {:else if updates.status}
          <p class="muted hint">{updates.status}</p>
        {/if}
      </section>
      <section>
        <span class="eyebrow">Video downloader</span>
        <p class="muted hint">If VODs from a site stop downloading, updating usually fixes it.</p>
        <button onclick={updateYtDlp} aria-disabled={updating}
          >{updating ? "Updating…" : "Update video downloader"}</button
        >
        {#if updating && ytDlpStep}
          <DownloadStep progress={ytDlpStep} bar={false} />
        {:else if ytDlpStatus}
          <p class="muted hint step">{ytDlpStatus}</p>
        {/if}
      </section>
    {:else if settingsWindow.section === "privacy"}
      <section>
        <span class="eyebrow">Privacy & security</span>
        <p class="hint">
          Your transcripts, audio and searches stay on this computer. There's no account, and VODscribe doesn't collect
          anything about how you use it.
        </p>
        <p class="muted hint">
          VODscribe only goes online to get the VODs you add, to play them, to download the parts it needs to run{!updates.asks
            ? ""
            : ", to check for updates and download them"}, to show the emotes of the providers you turn on in Appearance
          and, unless you turn them off below, to look for VODscriptions and streamers' cards and to show streamers'
          pictures. Those parts{updates.asks ? " and updates" : ""} are checked before they're used, to make sure they haven't
          been tampered with. Video files from your computer never leave it.
        </p>
        <label class="toggle">
          <input
            type="checkbox"
            checked={askForAnnotations}
            onchange={(e) => appSettings.update({ ask_for_annotations: e.currentTarget.checked })}
          />
          Enable VODscription annotations for VODs
        </label>
        <p class="muted hint">
          It sends a VOD's site and its id on that site and, for a streamer's card, whose it is. Nothing else.
        </p>
        <p class="label apart">When a VODscription is found</p>
        <div class="segmented" role="radiogroup" aria-label="When a VODscription is found">
          {#each FOUND as f (f.id)}
            <button
              role="radio"
              aria-checked={foundVodscriptionIs === f.id}
              class:on={foundVodscriptionIs === f.id}
              onclick={() => appSettings.update({ use_vodscription: f.id })}
            >
              {f.label}
            </button>
          {/each}
        </div>
        <p class="muted hint">After you add or refresh a VOD. Its gift button always offers it.</p>
        <label class="toggle">
          <input
            type="checkbox"
            checked={loadCastPictures}
            onchange={(e) => appSettings.update({ load_cast_pictures: e.currentTarget.checked })}
          />
          Enable streamer pictures from img.vodscribe.com
        </label>
        <p class="muted hint">
          It gets the streamer's site and login, and your IP address, and passes you on to Twitch's or Kick's own
          picture. Off, their initials show in the transcript and Cast instead, and nothing beside a channel's name.
        </p>
        <label class="toggle">
          <input
            type="checkbox"
            checked={askBeforeDownloading}
            onchange={(e) => appSettings.update({ ask_before_downloading: e.currentTarget.checked })}
          />
          Ask before downloading from a site
        </label>
        <p class="muted hint">A reminder to download only what you have permission to use.</p>
        {#if dataDir}
          <p class="muted hint">Your library is in:</p>
          <code class="path">{dataDir}</code>
        {/if}
        <div class="row-buttons">
          <button onclick={() => openData.run()}>Open folder</button>
        </div>
        {@render failure(openData)}
        {#if filesDir}
          <p class="muted hint">Its clips and videos are in:</p>
          <code class="path">{filesDir}</code>
          <div class="row-buttons">
            <button onclick={() => openFiles.run()}>Open folder</button>
          </div>
          {@render failure(openFiles)}
        {/if}
        <div class="row-buttons">
          <button class="link" onclick={() => openPrivacy.run()}
            >More about privacy <Icon name="external" size={12} /></button
          >
          <button class="link" onclick={() => openLicenses.run()}>Licenses <Icon name="external" size={12} /></button>
        </div>
        {@render failure(openPrivacy)}
        {@render failure(openLicenses)}
      </section>
    {:else if settingsWindow.section === "help"}
      <section>
        <span class="eyebrow">Help</span>
        <p class="muted hint">Something broken? Got an idea?</p>
        <button class="link" onclick={() => openSupport.run()}
          >Get help or report a problem <Icon name="external" size={12} /></button
        >
        {@render failure(openSupport)}
      </section>
      <!-- What can't be taken back: its own subsection, marked so. -->
      <section>
        <span class="eyebrow">Reset and repair</span>
        <button class="danger-outline" onclick={resetSettings}>Reset settings…</button>
        <p class="muted hint">
          Puts every setting back as it was when VODscribe was new. Your library, transcripts, clips and videos stay.
        </p>
        <button
          class="danger-outline"
          onclick={clearCache}
          disabled={repair.running || step !== null || gpu?.installing}
        >
          {repair.running ? "Repairing VODscribe…" : "Repair VODscribe…"}
        </button>
        {@render failure(repair)}
        <p class="muted hint">
          Repair deletes{processorNeeds ? "" : " the speech model,"}{gpu?.downloaded_bytes ? " the GPU add-on," : ""} tools
          and unfinished downloads{cacheBytes !== null ? ` (${formatBytes(cacheBytes)} in all)` : ""}, then sets
          VODscribe up again. Your library, transcripts, chats and videos stay.
        </p>
        <DeleteAll />
      </section>
    {/if}
  </div>
</div>

<style>
  /* The section list on the left, the chosen section beside it, each scrolling on its own. */
  .settings {
    display: grid;
    grid-template-columns: 160px minmax(0, 1fr);
    height: 100%;
  }

  nav {
    display: flex;
    flex-direction: column;
    gap: 2px;
    padding: 8px;
    border-right: 1px solid var(--border);
    overflow-y: auto;
  }

  nav button {
    display: flex;
    align-items: center;
    justify-content: flex-start;
    gap: 8px;
    padding: 6px 8px;
    border: none;
    background: none;
    color: var(--muted);
    font-size: 13px;
    text-align: left;
  }

  nav button:hover:not(.on) {
    background: var(--surface-2);
    color: var(--text);
  }

  nav button.on {
    background: var(--accent-soft);
    color: var(--text);
  }

  .pane {
    overflow-y: auto;
  }

  /* Stays in sight wherever the section is scrolled to. */
  .unsaved {
    position: sticky;
    top: 0;
    z-index: 1;
    margin: 0;
    padding: 8px 16px;
    border-bottom: 1px solid var(--border);
    background: var(--surface);
    font-size: 12px;
  }

  /* A narrow window: the list becomes a row of icons over the section. */
  @media (max-width: 520px) {
    .settings {
      grid-template-columns: minmax(0, 1fr);
      grid-template-rows: auto minmax(0, 1fr);
    }

    nav {
      flex-direction: row;
      justify-content: space-around;
      border-right: none;
      border-bottom: 1px solid var(--border);
    }

    nav button {
      justify-content: center;
      padding: 6px 10px;
    }

    /* Out of sight, still the button's name. */
    .name {
      position: absolute;
      width: 1px;
      height: 1px;
      overflow: hidden;
      clip-path: inset(50%);
      white-space: nowrap;
    }
  }

  section {
    display: grid;
    /* One column as wide as the panel, so a long row wraps instead of widening it. */
    grid-template-columns: minmax(0, 1fr);
    gap: 8px;
    padding: 14px 16px;
    justify-items: start;
  }

  .step {
    font-size: 12px;
  }

  .verified {
    display: flex;
    align-items: center;
    gap: 5px;
    margin: 0;
    font-size: 12px;
    color: var(--ok);
  }

  .path {
    font-size: 11px;
    word-break: break-all;
  }

  .toggle {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-top: 12px;
  }

  .row-buttons {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px 14px;
  }

  section + section {
    border-top: 1px solid var(--border);
  }

  .options {
    display: grid;
    gap: 6px;
    width: 100%;
  }

  .option {
    display: flex;
    gap: 10px;
    align-items: flex-start;
    padding: 8px 10px;
    border: 1px solid var(--border);
    border-radius: var(--radius);
    cursor: pointer;
    font-size: 12px;
  }

  .option:hover:not(.disabled) {
    background: var(--surface-2);
  }

  .option.checked {
    border-color: var(--accent);
    background: var(--accent-soft);
  }

  .option.disabled {
    cursor: default;
    opacity: 0.65;
  }

  .option input {
    margin: 2px 0 0;
  }

  .option-text {
    display: grid;
    gap: 1px;
    min-width: 0;
  }

  .option-title {
    font-size: 13px;
    font-weight: 600;
  }

  .detail {
    display: block;
    font-weight: 400;
  }

  .label {
    margin: 0 0 6px;
    font-size: 13px;
  }

  /* A label among the switches: as far from the one above as a switch is. */
  .label.apart {
    margin-top: 12px;
  }

  /* A row of choices, the chosen one filled (theme, video quality, clip format and quality, a VODscription found). */
  .segmented {
    display: inline-flex;
    margin-bottom: 12px;
    border: 1px solid var(--border);
    border-radius: var(--radius);
    overflow: hidden;
  }

  .segmented button {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    padding: 4px 10px;
    font-size: 12px;
    border: none;
    border-radius: 0;
    background: none;
    color: var(--muted);
  }

  .segmented button + button {
    border-left: 1px solid var(--border);
  }

  /* Inside the button: the row cuts what's around it. */
  .segmented button:focus-visible {
    outline-offset: -2px;
  }

  .segmented button.on {
    color: var(--text);
    background: var(--accent-soft);
  }

  /* A codec the ffmpeg in use can't make, faded as a disabled button is. */
  .segmented button.greyed {
    opacity: 0.5;
    cursor: default;
  }

  .hint {
    margin: 0;
    font-size: 12px;
    display: flex;
    gap: 5px;
    align-items: center;
  }

  .progress {
    display: grid;
    gap: 4px;
    font-size: 12px;
    width: 100%;
  }
</style>
