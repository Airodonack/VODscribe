<script lang="ts">
  // The app's own player for files played here (player.rs, crates/player):
  // the picture is drawn on the screen under this box (Screen.svelte), not
  // by the page, which keeps the controls. Its controls, timeline and full
  // screen are the player panel's (Player.svelte), as for every player;
  // mounted by embed.ts, which hands these functions over. Captions from
  // the transcript are drawn over the picture by the screen
  // (pictureCaption.ts): nothing of the page can draw over it. A site's VOD
  // of sound alone has no picture: no box, its captions a line of their own.

  import { onDestroy, onMount, untrack } from "svelte";
  import { api, type Vod } from "./api";
  import { captions } from "./captions.svelte";
  import { holdToCarry, stretchCarry } from "./dragout";
  import { cueAt } from "./media";
  import { afterClose, NativeDriver } from "./nativeDriver";
  import Screen from "./Screen.svelte";
  import SoundCaption from "./SoundCaption.svelte";
  import Thumb from "./Thumb.svelte";
  import { boxOf, pictureCaption } from "./pictureCaption";
  import { prefs } from "./playerPrefs.svelte";
  import { os } from "./platform";

  let {
    vod,
    start,
    autoplay,
    onerror,
  }: {
    vod: Vod;
    start: number;
    autoplay: boolean;
    onerror?: (message: string | null) => void;
  } = $props();

  // What the player says, and what's asked of it (nativeDriver.ts).
  const driver = new NativeDriver(
    untrack(() => start),
    untrack(() => autoplay),
  );
  const now = () => driver.time();

  let destroyed = false;
  /** Whether it's open and has shown a frame: till then the VOD's library
   *  picture stands in the box, rather than the screen's black. */
  let isOpen = false;
  let pictured = $state(false);
  // Its file type may not say it's sound alone: the player does, once open.
  let soundOnly = $state(false);
  const pictureless = $derived(vod.audio_only || soundOnly);
  /** How long a file's open may take before it's taken as waiting on macOS's
   *  question (milliseconds): one takes some 30 ms otherwise. */
  const ASKING_AFTER = 1000;

  /** The folder of the file, if it's one macOS asks the person's leave to
   *  read (Downloads, Desktop, Documents) the first time the app opens a file
   *  there: the open waits on their answer, the picture black meanwhile. */
  const guarded = $derived(
    os === "mac" ? /^\/Users\/[^/]+\/(Downloads|Desktop|Documents)\//.exec(vod.source_path ?? "")?.[1] : undefined,
  );
  /** That folder, while the open has taken long enough to be waiting on
   *  macOS's question. */
  let asking = $state<string | null>(null);
  let askingSoon: ReturnType<typeof setTimeout> | undefined;

  // The caption, over the picture (which it's read again for as the VOD
  // changes), and the box it's in as last measured; with no picture, the cue
  // at the player's time.
  const caption = pictureCaption(untrack(() => vod.id));
  let time = $state(untrack(() => start));
  const cue = $derived(pictureless && prefs.captions ? cueAt(captions.of(vod.id), time) : null);
  let box = { width: 0, height: 0, fullscreen: false };
  $effect(() => {
    const el = picture;
    if (!el) return;
    const sizes = new ResizeObserver(() => (box = boxOf(el)));
    sizes.observe(el);
    return () => sizes.disconnect();
  });

  onMount(() => {
    // As last set, in any player (or on the bar before this one was made).
    const saved = prefs.volume();
    if (saved !== null) driver.volume.set(saved);
    const rate = prefs.speed();
    if (rate !== null) driver.speed.set(rate);
    const folder = guarded;
    askingSoon = folder ? setTimeout(() => (asking = folder), ASKING_AFTER) : undefined;
    const answered = () => {
      clearTimeout(askingSoon);
      asking = null;
    };
    // Gone before the last view's player closed: not opened at all.
    afterClose(() => (destroyed ? Promise.reject(new Error("closed")) : api.playerOpen(vod.id, start, autoplay))).then(
      (opened) => {
        answered();
        if (destroyed) return;
        isOpen = true;
        driver.opened(opened);
        onerror?.(null);
      },
      // Closed before it opened (the page moved on): nothing to say.
      (e) => {
        answered();
        if (!destroyed) onerror?.(String(e));
      },
    );
    follow();
  });

  // Each frame, the caption at the player's time, which runs on smoothly
  // while playing; while the open waits on macOS's question, what it waits for.
  // Last, so one that can't be drawn stops neither the picture nor the next.
  let frame = 0;
  function follow() {
    if (destroyed) return;
    // Its first frame is on the screen (the player shows it before it says so).
    if (!pictured && isOpen && driver.shown() !== null) pictured = true;
    if (isOpen && driver.soundOnly()) soundOnly = true;
    frame = requestAnimationFrame(follow);
    time = now();
    caption.show(time, box, { note: asking && `Waiting for permission to read your ${asking} folder…` });
  }

  onDestroy(() => {
    destroyed = true;
    clearTimeout(askingSoon);
    cancelAnimationFrame(frame);
    press.stop();
    caption.stop();
    driver.destroy();
  });

  export const seek = (seconds: number, play: boolean) => driver.seek(seconds, play);
  export const currentTime = () => now();
  export const isPlaying = () => driver.playing();
  /** Where the frame on screen is, as the player last said (null: none shows). */
  export const shownTime = () => driver.shown();
  export const isSoundOnly = () => soundOnly;
  /** When the last seek settled (nativeDriver.ts). */
  export const seekSettled = () => driver.settled();
  export const mediaDuration = () => driver.length;
  export const frameRate = () => driver.fps;
  export const togglePlay = () => driver.togglePlay();
  /** Steps `frames` frames on (back, if negative), paused. */
  export const step = (frames: number) => {
    if (!pictureless) driver.step(frames);
  };

  export const sound = {
    get: () => driver.volume.get(),
    muted: () => driver.volume.muted(),
    set(v: number) {
      driver.volume.set(v);
      prefs.setVolume(v);
    },
    setMuted: (m: boolean) => driver.volume.setMuted(m),
  };

  export const speed = {
    get: () => driver.speed.get(),
    set(rate: number) {
      driver.speed.set(rate);
      prefs.setSpeed(rate);
    },
  };

  // A press held still on the picture carries the stretch the playhead is
  // in out (dragout.ts); a click plays or pauses.
  let picture = $state<HTMLDivElement>();
  const press = holdToCarry(
    // The VOD's length, as the timeline's: the file's may differ by a little.
    () => stretchCarry(vod, now(), vod.duration || mediaDuration(), picture),
    () => togglePlay(),
  );
</script>

<div class="player own-player" class:pictureless>
  <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
  <div class="picture" bind:this={picture} onclick={press.click} onpointerdown={press.down}>
    <!-- While macOS asks, the screen shows what it waits for (`asking`). -->
    <Screen hidden={!pictured && !asking} />
    {#if !pictured && vod.thumb}<Thumb name={vod.thumb} />{/if}
  </div>
  {#if cue}
    <SoundCaption text={cue.text} />
  {/if}
</div>

<style>
  .player {
    background: #000;
  }

  .pictureless {
    background: none;
  }

  .pictureless .picture {
    display: none;
  }

  /* Full screen, with no picture: the caption large in the middle of the black. */
  :global(.fullscreen) .pictureless {
    height: 100%;
    display: flex;
    align-items: center;
    justify-content: center;
  }
</style>
