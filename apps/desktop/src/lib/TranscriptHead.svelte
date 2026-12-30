<script lang="ts" module>
  /** The switch between the transcript and the chapters and highlights, on a
   *  window too narrow for their column (App.svelte). */
  export type PaneTabs = {
    /** Which shows: the transcript, or the pane in its place. */
    open: "transcript" | "annotations";
    /** The pane's segment: "Highlights", "Chapters" or "Chapters & highlights". */
    label: string;
    /** The pane has something to show; without, its segment is greyed and can't be picked. */
    enabled: boolean;
    onopen: (to: "transcript" | "annotations") => void;
    /** The pointer rests on the pane's segment: it may be opened next. */
    onnear?: () => void;
  };
</script>

<script lang="ts">
  import { tick } from "svelte";
  import { api, type CastMember, type Mark, type Stretch, type Vod } from "./api";
  import { castDetail, isVoice, speakerColor } from "./annotated";
  import { showCard } from "./streamers.svelte";
  import { cuts } from "./cuts.svelte";
  import { displayName } from "./castNames";
  import Popover from "./Popover.svelte";
  import { chatMayCome, formatSpan } from "./platform";
  import type { EventKind } from "./events";
  import CastDisc from "./CastDisc.svelte";
  import Icon from "./Icon.svelte";
  import Spinner from "./Spinner.svelte";
  import Timeline from "./Timeline.svelte";
  import { restOver } from "./resting";

  // The transcript view's header (Transcript.svelte), across the transcript and
  // the minimap: how far transcription is, the chat's status and its Chat
  // button, and the Timeline button (without chat, once there are chapters or
  // highlights to hide and show). On a window too narrow for the chapters
  // and highlights' column, its label is the switch between the transcript
  // and them. An edit's (no `vod`) has its line count,
  // its Chat button, and the Timeline button of the VOD with most time in it.
  let {
    vod,
    cast = [],
    stretch = null,
    timelineVod,
    lineCount,
    chatCount,
    chatRead = true,
    chatProgress,
    chatError = $bindable(),
    hasChat,
    showChat,
    noChat,
    ontoggle,
    emotes,
    counts,
    eventCounts,
    named,
    height = $bindable(),
    tabs = null,
  }: {
    vod: Vod | null;
    /** Who's in the VOD, from an annotations import: the Cast button lists them. */
    cast?: CastMember[];
    /** The stretch being transcribed, if any. */
    stretch?: Stretch | null;
    /** Whose Timeline panel it shows: the VOD, or an edit's with most time in it. */
    timelineVod: Vod | null;
    lineCount: number;
    /** Messages in the chat (so far, while it's fetched). */
    chatCount: number;
    /** Whether the chat's count has been read: until then it isn't shown, rather than 0. */
    chatRead?: boolean;
    /** How far the chat fetch is, 0 to 1, when known. */
    chatProgress: number | null;
    chatError: string | null;
    /** Whether the VOD's platform has chat replays. */
    hasChat: boolean;
    showChat: boolean;
    /** The VOD has no chat replay (it wasn't a livestream, say). */
    noChat: boolean;
    ontoggle: () => void;
    emotes: Map<string, string>;
    counts: Map<string, number>;
    eventCounts: Map<EventKind, number>;
    /** The chapters and highlights on it, hidden ones too: with some, there's a Timeline button without chat as well. */
    named: Mark[];
    /** The header's height, for what's laid out below it. */
    height: number;
    tabs?: PaneTabs | null;
  } = $props();

  // The switch's two segments are tabs: ← and → between them, as tabs go,
  // the keyboard's focus going with the one picked. Focused without a scroll:
  // the header is always in view, but the web view counts it as covered (the
  // transcript's scroll padding) and moved the transcript to show it, at
  // times after App.svelte had put its scroll back.
  let switchEl = $state<HTMLElement>();
  function onSwitchKey(e: KeyboardEvent) {
    if (!tabs?.enabled || (e.key !== "ArrowLeft" && e.key !== "ArrowRight")) return;
    e.preventDefault();
    tabs.onopen(tabs.open === "transcript" ? "annotations" : "transcript");
    void tick().then(() =>
      switchEl?.querySelector<HTMLElement>('[aria-selected="true"]')?.focus({ preventScroll: true }),
    );
  }

  // Why the chat fetch stopped, short enough for the header: the site's own
  // words, after what the app was doing ("Twitch wouldn't give the chat:
  // service error"); the whole of it in the tooltip.
  const chatWhy = $derived.by(() => {
    const full = vod?.chat_error?.trim() ?? "";
    const why = full.split(": ").at(-1) ?? "";
    return why.length > 48 ? `${why.slice(0, 48).replace(/\s+\S*$/, "")}…` : why;
  });

  // Which stretch is being transcribed; the whole VOD needs no saying.
  const span = $derived(
    stretch && !(stretch.start <= 0 && stretch.end === null)
      ? `${formatSpan(stretch.start, stretch.end ?? vod?.duration ?? 0)} · `
      : "",
  );

  let castOpen = $state(false);
  let castAnchor = $state<HTMLElement>();
  // The Cast list's cards link to their streams at the playhead, when it's this VOD's.
  const playhead = $derived(vod && cuts.vodId === vod.id ? cuts.now : null);
</script>

<!-- Asks the site for the chat of VOD `id` again. -->
{#snippet again(id: number)}
  <button class="link accent" onclick={() => api.retryChat(id).catch((e) => (chatError = `Couldn't try again: ${e}`))}
    >Try again</button
  >
{/snippet}

<div class="head" bind:offsetHeight={height}>
  <div class="lead">
    {#if tabs}
      <!-- One control of two segments, greyed while the pane has nothing to show. -->
      <div
        class="switch"
        class:empty={!tabs.enabled}
        role="tablist"
        aria-label="Transcript, or {tabs.label.toLowerCase()}"
        bind:this={switchEl}
      >
        <button
          role="tab"
          id="tab-transcript"
          aria-selected={tabs.open === "transcript"}
          aria-controls="transcript-panel"
          tabindex={tabs.open === "transcript" ? 0 : -1}
          onclick={() => tabs.onopen("transcript")}
          onkeydown={onSwitchKey}>Transcript</button
        >
        <button
          role="tab"
          id="tab-annotations"
          aria-selected={tabs.open === "annotations"}
          aria-controls="annotations-panel"
          tabindex={tabs.open === "annotations" ? 0 : -1}
          disabled={!tabs.enabled}
          use:restOver={() => tabs.onnear?.()}
          title={tabs.enabled
            ? undefined
            : named.length
              ? "Its chapters and highlights are hidden: show them from Timeline"
              : "No chapters or highlights here"}
          onclick={() => tabs.onopen("annotations")}
          onkeydown={onSwitchKey}>{tabs.label}</button
        >
      </div>
    {/if}
    <p class="status muted" title={vod?.status === "transcribing" ? "New lines appear as they're produced" : undefined}>
      {#if !tabs}<span class="eyebrow">Transcript</span>{/if}
      {#if vod?.status === "transcribing"}
        <span class="sep">·</span><Spinner label="Transcribing" />
        Transcribing {span}{Math.round(vod.progress * 100)}%
      {:else if lineCount > 0}
        <span class="sep">·</span>{lineCount.toLocaleString("en-US")} line{lineCount === 1 ? "" : "s"}
      {/if}
    </p>
  </div>
  {#if cast.length}
    <div class="cast-anchor" bind:this={castAnchor}>
      <button
        class="cast-toggle"
        class:on={castOpen}
        onclick={() => (castOpen = !castOpen)}
        aria-expanded={castOpen}
        title="Who's in this VOD"
      >
        <Icon name="users" size={14} /> Cast <span class="muted">{cast.length}</span>
      </button>
      <Popover bind:open={castOpen} anchor={castAnchor} label="Cast" width={280}>
        <ul class="cast">
          <!-- By place: two people can go by one name. -->
          {#each cast as member, i (i)}
            {@const name = displayName(member)}
            {@const color = speakerColor(cast, member.name)}
            <!-- Their name and disc open their card, which has their links: their channel, and their
                 own stream at the playhead when it ran alongside. A text-to-speech voice has none. -->
            {@const open = isVoice(member)
              ? null
              : (e: MouseEvent) => showCard(e, { member, name, color, vod: vod ?? null, moment: playhead })}
            <li>
              <CastDisc {name} {color} {member} onopen={open} size={20} />
              <span class="who">
                {#if open}
                  <button type="button" class="name" onclick={open}>{name}</button>
                {:else}
                  <strong>{name}</strong>
                {/if}
                <span class="muted">{castDetail(member)}</span>
              </span>
            </li>
          {/each}
        </ul>
      </Popover>
    </div>
  {/if}
  {#if hasChat}
    <div class="chat-head">
      <span
        class="muted chat-status"
        class:count={vod?.chat !== "pending" && vod?.chat !== "none" && vod?.chat !== "failed" && !chatError}
        title={vod?.chat === "pending"
          ? `Fetching chat: ${chatCount.toLocaleString("en-US")} message${chatCount === 1 ? "" : "s"} so far`
          : undefined}
      >
        {#if vod?.chat === "pending"}
          <!-- Beside the Chat button, so the spinner and a percentage say enough. -->
          <Spinner label="Fetching chat" />
          {chatProgress !== null ? `${Math.round(chatProgress * 100)}%` : ""}
        {:else if vod?.chat === "none"}
          {#if chatError}<span class="error-text">{chatError}</span>{:else}No chat replay{/if}
          {#if chatMayCome(vod)}{@render again(vod.id)}{/if}
        {:else if vod?.chat === "failed"}
          <!-- What was fetched stays, and Try again carries on from where it stopped; if it can't, that's said instead. -->
          <span
            class="error-text"
            title={chatError ??
              `${(vod.chat_error ?? "The chat fetch failed").replace(/\.$/, "")}${chatCount > 0 ? `. ${chatCount.toLocaleString("en-US")} message${chatCount === 1 ? "" : "s"} fetched before it stopped; Try again fetches the rest.` : "."}`}
            >{chatError ??
              `${chatCount > 0 ? "Chat stopped partway" : "Couldn't fetch chat"}${chatWhy ? `: ${chatWhy}` : ""}`}</span
          >
          {@render again(vod.id)}
        {:else if chatError}
          <span class="error-text">{chatError}</span>
        {:else if chatRead}
          {chatCount.toLocaleString("en-US")} message{chatCount === 1 ? "" : "s"}
        {/if}
      </span>
      <button
        class="chat-toggle"
        class:on={showChat}
        onclick={ontoggle}
        disabled={noChat}
        aria-expanded={showChat}
        title={noChat ? "This VOD has no chat replay" : showChat ? "Hide chat" : "Show chat beside the transcript"}
      >
        <Icon name="message" size={14} /> Chat <Icon name={showChat ? "chevron-up" : "chevron-down"} size={14} />
      </button>
      {#if timelineVod}<Timeline vod={timelineVod} {emotes} {counts} {eventCounts} {named} />{/if}
    </div>
  {:else if timelineVod && named.length}
    <Timeline vod={timelineVod} chat={false} {emotes} {counts} {eventCounts} {named} />
  {/if}
</div>

<style>
  /* Across the transcript and the minimap, staying at the top while scrolling,
     so chat and the timeline can be changed from anywhere. */
  .head {
    position: sticky;
    top: 0;
    z-index: 2;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 8px 14px 8px 20px;
    background: var(--bg);
    border-bottom: 1px solid var(--border);
  }

  /* It takes the room the others leave, so its line count, read after the
     header first shows, moves none of them. */
  .lead {
    flex: 1;
    display: flex;
    align-items: center;
    min-width: 0;
  }

  /* The switch: one control in the header's buttons' style (Cast, Chat:
     the base button's border and radius, 12 px, 3px 8px), its two segments
     divided by the same border, the one showing in the accent colour, the
     other in the text's. With nothing in the pane, its border fades and its
     second segment is disabled as any button is (half opacity), while
     Transcript keeps the text's colour: it is what's showing. */
  .switch {
    flex: none;
    display: flex;
    border: 1px solid var(--border);
    border-radius: var(--radius);
    background: var(--surface);
  }

  .switch button {
    border: none;
    border-radius: 0;
    background: none;
    padding: 3px 8px;
    font-size: 12px;
    color: var(--text);
  }

  .switch button:first-child {
    border-radius: calc(var(--radius) - 1px) 0 0 calc(var(--radius) - 1px);
  }

  .switch button:last-child {
    border-left: 1px solid var(--border);
    border-radius: 0 calc(var(--radius) - 1px) calc(var(--radius) - 1px) 0;
  }

  .switch button:hover:not(:disabled, [aria-selected="true"]) {
    background: var(--surface-2);
  }

  .switch button[aria-selected="true"] {
    color: var(--accent);
  }

  .switch.empty,
  .switch.empty button:last-child {
    border-color: color-mix(in srgb, var(--border) 50%, transparent);
  }

  .switch.empty button[aria-selected="true"] {
    color: var(--text);
  }

  /* One line each, whatever the width: cut short rather than wrapped. */
  .status,
  .chat-status {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .status {
    margin: 0;
    font-size: 12px;
  }

  /* The chat's count has room for a big one from the start, its text to the
     right of it, so the buttons stay put as it's read (and as it grows while
     a fetch saves). */
  .chat-status.count {
    flex: 0 1 8.5em;
    text-align: right;
    font-variant-numeric: tabular-nums;
  }
  .chat-head {
    display: flex;
    align-items: center;
    gap: 10px;
    min-width: 0;
    font-size: 12px;
  }

  .cast-anchor {
    position: relative;
    flex: none;
  }

  .cast-toggle {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    font-size: 12px;
    padding: 3px 8px;
  }

  .cast-toggle.on {
    border-color: var(--accent);
  }

  .cast {
    list-style: none;
    margin: 0;
    padding: 0;
    display: grid;
    gap: 8px;
  }

  /* Each with the disc their lines have in the transcript, beside their name. */
  .cast li {
    display: flex;
    align-items: flex-start;
    gap: 8px;
  }

  .who {
    display: flex;
    flex-direction: column;
    min-width: 0;
    font-size: 13px;
  }

  .who .muted {
    font-size: 12px;
  }

  /* A name that opens their card: bold as the others, underlined under the pointer. */
  .who .name {
    padding: 0;
    border: none;
    background: none;
    font-weight: 700;
    text-align: left;
    cursor: pointer;
  }

  .who .name:hover {
    text-decoration: underline;
  }

  .chat-toggle {
    /* Keeps its size; the status beside it is what gets cut short. */
    flex: none;
    display: inline-flex;
    align-items: center;
    gap: 5px;
    font-size: 12px;
    padding: 3px 8px;
  }

  .chat-toggle:disabled {
    opacity: 0.5;
  }

  .chat-toggle.on {
    background: var(--accent-soft);
    border-color: transparent;
  }
</style>
