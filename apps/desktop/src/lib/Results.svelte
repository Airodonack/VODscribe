<script lang="ts">
  import { api, type SearchHit, type Vod } from "./api";
  import { demoNames } from "./demo";
  import { formatTime } from "./platform";
  import { byFit, hitKey } from "./results";
  import type { Sources } from "./SearchFilter.svelte";
  import { transcribeRest } from "./stretches";
  import Icon from "./Icon.svelte";

  let {
    hits,
    truncated,
    waiting,
    more,
    stopped,
    vods,
    query,
    scope,
    sources,
    onplay,
    onreveal,
    onclearscope,
  }: {
    hits: SearchHit[];
    truncated: boolean;
    /** Something else is asked for by now, and not answered yet. */
    waiting: boolean;
    /** The words apart are still being looked for (api.ts `SearchResponse`). */
    more: boolean;
    /** They weren't looked for everywhere. */
    stopped: boolean;
    vods: Map<number, Vod>;
    /** What these are the matches for: not what the box says by now. */
    query: string;
    /** The VOD the search was limited to, if any. */
    scope: Vod | undefined;
    /** What was looked through. */
    sources: Sources;
    onplay: (vodId: number, time: number) => void;
    /** A match double-clicked: shown where it is, in its VOD's transcript or chat. */
    onreveal: (hit: SearchHit) => void;
    onclearscope: () => void;
  } = $props();

  /** Audio and chat matches side by side, as beside the transcript. */
  const columns = $derived(sources.audio && sources.chat);

  let fits = $derived(byFit(hits));
  let vodCount = $derived(new Set(hits.map((hit) => hit.vod_id)).size);
  // Cut short, the matches are only the first found: other VODs may have some too.
  const moreVods = $derived(truncated && !scope && vodCount < vods.size);

  // Of the words not in quotes: a phrase in them is whole whichever it is.
  // (That matches are as typed shows, and is only read out.)
  const HEADINGS = {
    exact: "Exact matches",
    in_order: "Words in order, others between",
    any_order: "Words in any order",
    far: "Words further apart",
  };

  // In columns, each audio match with the chat matches from its time until the
  // next audio match's (hits are in time order within a VOD). Chat matches
  // before the first audio match get a row of their own.
  interface Row {
    audio: SearchHit | null;
    chat: SearchHit[];
  }
  function rowsOf(hits: SearchHit[]): Row[] {
    const rows: Row[] = [];
    for (const hit of hits) {
      if (hit.source === "speech") rows.push({ audio: hit, chat: [] });
      else {
        if (rows.length === 0) rows.push({ audio: null, chat: [] });
        rows[rows.length - 1].chat.push(hit);
      }
    }
    return rows;
  }

  // Search covers what's transcribed: where that isn't all, an empty search of the audio says so.
  let partly = $derived(sources.audio ? [...vods.values()].filter((v) => v.transcribed !== "all").length : 0);
  let error = $state<string | null>(null);
  // It's of the VOD it was asked for: another's results start without it.
  $effect(() => {
    void scope?.id;
    error = null;
  });

  function transcribeTheRest(vod: Vod) {
    error = null;
    transcribeRest(vod, api).catch((e) => {
      if (scope?.id === vod.id) error = String(e);
    });
  }
</script>

{#snippet match(hit: SearchHit)}
  <button
    class="row"
    class:from-chat={hit.source === "chat"}
    onclick={() => onplay(hit.vod_id, hit.time)}
    ondblclick={() => onreveal(hit)}
    title="Play from {formatTime(hit.time)}; double-click to show it in the {hit.source === 'chat'
      ? 'chat'
      : 'transcript'}"
  >
    <span class="time">{formatTime(hit.time)}</span>
    <span class="text">
      {#if hit.source === "chat"}{#if !columns}<span class="chat-icon" title="Written in chat"
            ><Icon name="message" size={12} /></span
          >{/if}<span class="chat-author" style:--author={hit.color} title={demoNames()}>{hit.author}</span>{/if}
      {#each hit.parts as part, i (i)}{#if part.hit}<mark>{part.text}</mark>{:else}{part.text}{/if}{/each}
    </span>
  </button>
{/snippet}

<div class="results" class:columns class:waiting aria-busy={waiting}>
  {#if hits.length > 0}
    <p class="summary muted" role="status">
      <strong>{hits.length}{truncated ? "+" : ""}</strong> match{hits.length === 1 ? "" : "es"} for
      <strong>“{query}”</strong>
      in {vodCount}{moreVods ? "+" : ""} VOD{vodCount === 1 && !moreVods ? "" : "s"}{#if more}. Looking for more…{/if}
    </p>
    {#if columns}
      <div class="line heads">
        <span class="eyebrow">Audio</span>
        <span class="eyebrow chat-head">Chat</span>
      </div>
    {/if}
  {:else if more}
    <p class="summary muted">Looking for more…</p>
  {/if}
  {#each fits as { fit, vods: groups } (fit)}
    <h2 class="eyebrow fit" class:unseen={fit === "exact"}>{HEADINGS[fit]}</h2>
    {#each groups as group (group.vodId)}
      {@const vod = vods.get(group.vodId)}
      <section>
        {#if !scope}
          <h3>
            {#if vod}<span class="platform {vod.platform}"></span>{/if}
            <span class="title" title={vod?.title}>{vod?.title ?? "Removed VOD"}</span>
            <span class="n muted">{group.hits.length}</span>
          </h3>
        {/if}
        {#if columns}
          {#each rowsOf(group.hits) as row (row.audio ? hitKey(row.audio) : `lead-${group.vodId}`)}
            <div class="line">
              {#if row.audio}{@render match(row.audio)}{:else}<span></span>{/if}
              <div class="chat">
                {#each row.chat as hit (hitKey(hit))}{@render match(hit)}{/each}
              </div>
            </div>
          {/each}
        {:else}
          {#each group.hits as hit (hitKey(hit))}{@render match(hit)}{/each}
        {/if}
      </section>
    {/each}
  {/each}
  <!-- Known only once every row is in: over them, it would push them down a line. -->
  {#if truncated}
    <p class="summary muted">
      Showing the first {hits.length}{#if stopped}, and not everything was searched for words apart{/if}; add a word to
      narrow it down.
    </p>
  {/if}
  {#if hits.length === 0 && !more}
    <div class="none">
      <span class="glyph muted"><Icon name="search" size={22} /></span>
      <p role="status">
        No matches for <strong>“{query}”</strong>{#if scope}{" "}in <strong>{scope.title}</strong>{/if}.
      </p>
      <p class="muted">
        Words are looked for near each other, in any order, and a phrase in quotes exactly as typed. Try fewer words, or
        a longer Within in the filter.
      </p>
      {#if scope && sources.audio && scope.transcribed !== "all"}
        <p class="muted">
          Only {sources.chat ? "chat and " : ""}the transcribed parts are searched.
          <!-- With a request waiting or under way, the rest is already asked for, or soon will be. -->
          {#if scope.status === "none"}
            {@const vod = scope}
            <button class="link accent" onclick={() => transcribeTheRest(vod)}>Transcribe the rest</button>
          {/if}
        </p>
        {#if error}<p class="error-text" role="alert">{error}</p>{/if}
      {:else if !scope && partly}
        <p class="muted">
          {partly}
          {partly === 1 ? "VOD isn't" : "VODs aren't"} fully transcribed: only
          {sources.chat ? `${partly === 1 ? "its" : "their"} chat and ` : ""}the transcribed parts are searched.
        </p>
      {/if}
      {#if scope}
        <button onclick={onclearscope}>Search all VODs</button>
      {/if}
    </div>
  {/if}
</div>

<style>
  .results {
    padding: 10px 20px 32px;
    max-width: 960px;
  }

  /* The next search is taking a while: these are the last one's. */
  .results.waiting {
    opacity: 0.5;
    transition: opacity 0.2s 0.5s;
  }

  .none {
    margin: 10vh auto;
    max-width: 420px;
    text-align: center;
  }

  .none p {
    margin: 0 0 10px;
  }

  .glyph {
    width: 44px;
    height: 44px;
    margin-bottom: 10px;
  }

  .summary {
    font-size: 12px;
    margin: 4px 0 12px;
  }

  .summary strong {
    color: var(--text);
    font-weight: 600;
  }

  section {
    margin-bottom: 20px;
  }

  .fit {
    margin: 4px 0;
  }

  .unseen {
    position: absolute;
    width: 1px;
    height: 1px;
    overflow: hidden;
    clip-path: inset(50%);
  }

  h3 {
    position: sticky;
    top: 0;
    z-index: 1;
    display: flex;
    gap: 8px;
    align-items: baseline;
    margin: 0 -20px 4px;
    padding: 6px 20px;
    font-size: 13px;
    background: var(--bg);
  }

  h3 .title {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .n {
    font-weight: 400;
    font-variant-numeric: tabular-nums;
  }

  .text {
    min-width: 0;
  }

  .row.from-chat .text {
    font-size: 13px;
  }

  .results.columns {
    max-width: 1320px;
  }

  /* As beside the transcript (Transcript.svelte). */
  .line {
    display: grid;
    grid-template-columns: minmax(0, 3fr) minmax(0, 2fr);
    gap: 16px;
  }

  .chat {
    border-left: 1px solid var(--border);
    padding-left: 18px;
    min-width: 0;
  }

  .heads {
    margin-bottom: 4px;
  }

  .heads .chat-head {
    padding-left: 17px;
  }

  .chat-icon {
    color: var(--muted);
    margin-right: 6px;
  }
</style>
