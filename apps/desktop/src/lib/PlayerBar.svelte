<script module lang="ts">
  import type { EmbeddedPlayer } from "./embed";
  import { prefs } from "./playerPrefs.svelte";

  /** What the bar sets: the player's sound and speed, where it has them
   *  (or, before it's made, what it will start with: Player.svelte). */
  export type BarControls = Pick<EmbeddedPlayer, "volume" | "rate">;

  /** Mutes or unmutes `player`, if it has a volume (playerPrefs.svelte.ts). */
  export function toggleMute(player: BarControls | null | undefined) {
    if (player?.volume) prefs.toggleMute(player.volume);
  }
</script>

<script lang="ts">
  // The row of controls under every player's timeline (the VOD's, Player.svelte;
  // an edit's, EditView.svelte): play, the time, the panel's own actions (Split
  // and Clip, or what an edit has instead) with a line of context, then
  // sound, speed, captions (a VOD's with a menu of how much to transcribe),
  // the keyboard legend's button (the legend opens under this row:
  // PlayerPanel.svelte), full screen and hiding the video, where the player
  // has them: at the lower right, where video players keep their view toggles.

  import type { Snippet } from "svelte";
  import { settings } from "./appSettings.svelte";
  import Icon from "./Icon.svelte";
  import { Hold } from "./hold.svelte";
  import { frameIndex } from "./media";
  import { keyHint } from "./keys.svelte";
  import { formatTime } from "./platform";
  import Popover from "./Popover.svelte";
  import { load, save } from "./stored";

  let {
    player,
    playing,
    now,
    duration,
    volume,
    muted,
    rate,
    fps,
    captionsAvailable,
    transcribed = false,
    edit = false,
    captionsOn,
    fullscreen,
    canFullscreen,
    ontoggleplay,
    onfullscreen,
    actions,
    captions,
    hide,
  }: {
    player: BarControls | null;
    playing: boolean;
    /** Where the picture is (PlayerReading.actual): the time shown, by frame and as a clock. */
    now: number;
    duration: number;
    volume: number;
    muted: boolean;
    rate: number;
    /** The player's frame rate, for the time by frame. */
    fps: number;
    captionsAvailable: boolean;
    /** Whether all of it is transcribed: with no captions then, transcribing gives none. */
    transcribed?: boolean;
    /** Whether it's an edit's, which has no Transcribe. */
    edit?: boolean;
    captionsOn: boolean;
    fullscreen: boolean;
    canFullscreen: boolean;
    ontoggleplay: () => void;
    onfullscreen: (on: boolean) => void;
    /** The panel's own buttons and line of context, after the time. */
    actions?: Snippet;
    /** A menu on the captions button, right-clicked or pressed and held
     *  (hold.svelte.ts): a VOD's, of how much to transcribe (Player.svelte).
     *  `title` is added to the button's; `menu` is given the button, its anchor.
     *  With a menu the button can be pressed with no captions too, for it. */
    captions?: { hold: Hold; title: string; menu: Snippet<[HTMLElement | undefined]> };
    /** Hides the video, and the bar with it (a VOD's player; shown again
     *  from its header, Player.svelte). */
    hide?: { label: string; run: () => void };
  } = $props();

  // The time by frame (the clock small under it), or as a clock: clicking it
  // switches, and the choice is kept.
  const BY_FRAME = "vodscribe.timeByFrame";
  let byFrame = $state(load(BY_FRAME) === "1");
  function toggleByFrame() {
    byFrame = !byFrame;
    save(BY_FRAME, byFrame ? "1" : "0");
  }
  const frame = (seconds: number) => String(frameIndex(seconds, fps));

  // The keyboard legend open or closed, a setting (PlayerPanel.svelte shows it).
  const showKeys = $derived(settings.value?.show_keys ?? false);
  // As a value, not worked out from the settings: settings.update works a
  // change out again when its save's turn comes, which would toggle it back.
  const toggleKeys = () => settings.update({ show_keys: !showKeys });

  // A volume of 0 is muted, whether the player calls it so or not.
  const silent = $derived(muted || volume === 0);

  const SPEEDS = [1, 1.25, 1.5, 2, 0.5, 0.75];
  function nextSpeed() {
    player?.rate?.set(SPEEDS[(SPEEDS.indexOf(rate) + 1) % SPEEDS.length]);
  }

  // The speed button right-clicked, or pressed and held, opens a menu of the
  // speeds above it (hold.svelte.ts); a plain click still steps to the next speed.
  let speedButton = $state<HTMLElement>();
  const speedHold = new Hold("[data-speed]", (item) => player?.rate?.set(Number(item.dataset.speed)));
  function onSpeedClick() {
    if (!speedHold.held) nextSpeed();
  }

  // The captions button: a click turns them on or off, once there are any;
  // the panel's menu, if it has one, opens as the speeds' does.
  let captionsButton = $state<HTMLElement>();
  function onCaptionsClick() {
    if (captions?.hold.held || !captionsAvailable) return;
    prefs.toggleCaptions();
  }
  const captionsTitle = $derived(
    `${
      !captionsAvailable
        ? edit
          ? "This edit has no captions"
          : transcribed
            ? "This VOD has no captions"
            : "Transcribe to get captions"
        : captionsOn
          ? `Hide captions${keyHint("captions.toggle")}`
          : `Show captions${keyHint("captions.toggle")}`
    }${captions ? `. ${captions.title}` : ""}`,
  );

  // A web view without container queries (macOS 12's, for one): there the bar reads its
  // column's width itself (as the query would: PlayerPanel.svelte's
  // .controls, its content box) for the same narrow layouts, by class.
  let bar = $state<HTMLElement>();
  let column = $state<number | null>(null);
  $effect(() => {
    const parent = bar?.parentElement;
    if (!parent || CSS.supports("container-type: inline-size")) return;
    const seen = new ResizeObserver(([entry]) => (column = entry.contentRect.width));
    seen.observe(parent);
    return () => seen.disconnect();
  });
</script>

<!-- Not "row": that's the transcript's lines, styled app-wide. -->
<div
  class="bar"
  bind:this={bar}
  class:narrow={column !== null && column <= 560}
  class:narrower={column !== null && column <= 440}
>
  <button
    class="control"
    onclick={ontoggleplay}
    aria-label={playing ? "Pause" : "Play"}
    title={playing ? "Pause" : "Play"}
  >
    <Icon name={playing ? "pause" : "play"} size={16} />
  </button>
  <!-- The time takes the room of the longest it can be (the length, under it
       unseen), so nothing beside it moves. -->
  <button class="time" onclick={toggleByFrame} title={byFrame ? "Show the time as a clock" : "Show the time by frame"}>
    {#if byFrame}
      <!-- Frame over clock, in columns: the times now right-aligned, the
           slashes over each other, the lengths left-aligned. -->
      <span class="stack">
        <span class="now"
          ><span class="widest" aria-hidden="true">{frame(duration)}</span><span>{frame(now)}</span></span
        >
        <span class="slash">/</span>
        <span>{frame(duration)}</span>
        <span class="now clock"
          ><span class="widest" aria-hidden="true">{formatTime(duration)}</span><span>{formatTime(now)}</span></span
        >
        <span class="slash clock">/</span>
        <span class="clock">{formatTime(duration)}</span>
      </span>
    {:else}
      <span
        ><span class="now"
          ><span class="widest" aria-hidden="true">{formatTime(duration)}</span><span>{formatTime(now)}</span></span
        >
        / {formatTime(duration)}</span
      >
    {/if}
  </button>
  {@render actions?.()}
  {#if player?.volume}
    <button
      class="control"
      onclick={() => toggleMute(player)}
      aria-label={silent ? "Unmute" : "Mute"}
      title={`${silent ? "Unmute" : "Mute"}${keyHint("mute.toggle")}`}
    >
      <Icon name={silent ? "volume-off" : "volume"} size={16} />
    </button>
    <!-- Let go by the pointer, it gives the keys back to the player; used by keyboard, it keeps them. -->
    <input
      class="volume"
      type="range"
      min="0"
      max="1"
      step="0.05"
      value={muted ? 0 : volume}
      oninput={(e) => player?.volume && prefs.slide(player.volume, Number(e.currentTarget.value))}
      onchange={() => prefs.slideEnd()}
      onpointerup={(e) => e.currentTarget.blur()}
      aria-label="Volume"
    />
  {/if}
  {#if player?.rate}
    <button
      class="control speed"
      bind:this={speedButton}
      onpointerdown={speedHold.down}
      oncontextmenu={speedHold.menu}
      onclick={onSpeedClick}
      aria-expanded={speedHold.open}
      title="Playback speed (right-click for a list)">{rate}×</button
    >
    <Popover bind:open={speedHold.open} anchor={speedButton} label="Playback speed" width={84} padding={4} above>
      <div class="speeds">
        {#each [...SPEEDS].sort((a, b) => b - a) as s (s)}
          <button
            data-speed={s}
            class:current={s === rate}
            class:pointed={speedHold.pointed?.dataset.speed === String(s)}
            aria-pressed={s === rate}
            onclick={() => {
              player?.rate?.set(s);
              speedHold.open = false;
            }}
            >{#if s === rate}<Icon name="check" size={12} />{/if}<span>{s}×</span></button
          >
        {/each}
      </div>
    </Popover>
  {/if}
  <!-- Always there, in a VOD's bar and an edit's alike, so the bar stays put;
       with no captions (nothing transcribed yet), off: grayed, and disabled
       unless it has a menu, which a disabled button couldn't open. -->
  <button
    class="control"
    class:on={captionsOn && captionsAvailable}
    class:off={!captionsAvailable}
    bind:this={captionsButton}
    onpointerdown={captions?.hold.down}
    oncontextmenu={captions?.hold.menu}
    onclick={onCaptionsClick}
    disabled={!captionsAvailable && !captions}
    aria-disabled={!captionsAvailable}
    aria-pressed={captionsOn && captionsAvailable}
    aria-expanded={captions ? captions.hold.open : undefined}
    aria-label="Captions"
    title={captionsTitle}
  >
    <Icon name="captions" size={16} />
  </button>
  {@render captions?.menu(captionsButton)}
  <!-- Full screen hides the legend, so its button goes too. -->
  {#if !fullscreen}
    <button
      class="control keys"
      class:on={showKeys}
      onclick={toggleKeys}
      aria-expanded={showKeys}
      aria-label="Keyboard shortcuts"
      title="Keyboard shortcuts"
    >
      <Icon name="keyboard" size={16} />
    </button>
  {/if}
  {#if canFullscreen}
    <button
      class="control"
      onclick={() => onfullscreen(!fullscreen)}
      aria-label={fullscreen ? "Exit full screen" : "Full screen"}
      title={fullscreen ? "Exit full screen (Esc)" : `Full screen${keyHint("fullscreen.toggle")}`}
    >
      <Icon name={fullscreen ? "minimize" : "maximize"} size={16} />
    </button>
  {/if}
  <!-- At the far right, where the header's Show player is once the video is
       hidden; full screen has nothing to show then, so it's not there. -->
  {#if hide && !fullscreen}
    <button class="control collapse" onclick={hide.run} aria-expanded="true" aria-label={hide.label} title={hide.label}>
      <Icon name="player-hide" size={16} />
    </button>
  {/if}
</div>

<style>
  .bar {
    display: flex;
    align-items: center;
    gap: 4px;
    height: var(--controls-height);
    margin: 0 -6px;
  }

  .control {
    flex: none;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    min-width: 30px;
    height: 30px;
    padding: 0 6px;
    border: none;
    border-radius: var(--radius-sm);
    background: none;
    color: inherit;
  }

  .control:hover:not(:disabled) {
    background: var(--surface-2);
  }

  .control.on {
    color: var(--accent);
  }

  /* As a disabled button (app.css), for the captions button with a menu. */
  .control.off {
    opacity: 0.5;
  }

  /* The panel's actions (Split, Clip…): labelled, with their keys, but
     otherwise like the other controls. */
  .bar :global(.action) {
    flex: none;
    display: inline-flex;
    align-items: center;
    gap: 5px;
    height: 30px;
    padding: 0 6px;
    border: none;
    border-radius: var(--radius-sm);
    background: none;
    color: inherit;
    font-size: 12px;
  }

  .bar :global(.action:hover:not(:disabled)) {
    background: var(--surface-2);
  }

  .bar :global(.action:disabled) {
    opacity: 0.45;
  }

  .bar :global(.action kbd) {
    min-width: 0;
    padding: 0 4px;
    font-size: 10px;
    line-height: 15px;
    color: var(--muted);
  }

  /* A line of context after the actions: brief facts. */
  .bar :global(.context) {
    flex: 1;
    min-width: 0;
    padding: 0 8px;
    font-size: 12px;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .speed {
    font-size: 12px;
    font-variant-numeric: tabular-nums;
    min-width: 42px;
  }

  /* The speeds held open from the speed button, fastest at the top. */
  .speeds {
    display: flex;
    flex-direction: column;
  }

  .speeds button {
    display: grid;
    grid-template-columns: 14px auto;
    align-items: center;
    padding: 5px 8px;
    border: none;
    border-radius: var(--radius-sm);
    background: none;
    font-size: 12px;
    font-variant-numeric: tabular-nums;
    text-align: left;
  }

  .speeds button span {
    grid-column: 2;
  }

  .speeds button:hover,
  .speeds button.pointed {
    background: var(--surface-2);
  }

  .speeds .current {
    color: var(--accent);
  }

  .time {
    flex: none;
    padding: 0 6px;
    border: none;
    background: none;
    font: inherit;
    font-size: 12px;
    font-variant-numeric: tabular-nums;
    color: var(--muted);
    white-space: nowrap;
    cursor: pointer;
    gap: 0;
    line-height: 1.2;
  }

  .stack {
    display: grid;
    grid-template-columns: auto auto auto;
    align-items: baseline;
  }

  .stack .now {
    justify-self: end;
  }

  .slash {
    padding: 0 0.35em;
    text-align: center;
  }

  .time:hover {
    color: var(--text);
  }

  .clock {
    font-size: 9px;
  }

  .now {
    display: inline-grid;
    justify-items: end;
  }

  .now > span {
    grid-area: 1 / 1;
  }

  .widest {
    visibility: hidden;
  }

  .volume {
    flex: none;
    width: 64px;
    accent-color: var(--accent);
  }

  /* A narrow column (a phone, or a short window's player beside the
     library): no keyboard to show the keys of, either. Sized by the column
     (PlayerPanel.svelte's .controls), not the window, so the buttons at the
     right end, hiding the video and full screen, never go past its edge. */
  @container (max-width: 560px) {
    .volume,
    .speed,
    .keys,
    .bar :global(.action kbd) {
      display: none;
    }

    .bar {
      gap: 0;
    }

    .bar :global(.action) {
      padding: 0 4px;
    }
  }

  /* Narrower still: the actions as their icons alone (named by their
     tooltips, and still to screen readers). */
  @container (max-width: 440px) {
    .bar :global(.action) {
      gap: 0;
      font-size: 0;
    }
  }

  /* The same two, where there are no container queries. */
  .bar.narrow .volume,
  .bar.narrow .speed,
  .bar.narrow .keys,
  .bar.narrow :global(.action kbd) {
    display: none;
  }

  .bar.narrow {
    gap: 0;
  }

  .bar.narrow :global(.action) {
    padding: 0 4px;
  }

  .bar.narrower :global(.action) {
    gap: 0;
    font-size: 0;
  }
</style>
