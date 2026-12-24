<!--
  "Delete all VODscribe data" in Settings › Help. The button only opens the
  list of what goes and what stays; deleting takes the word typed as well as
  the button, so no run of clicks or Enters gets there. Escape closes
  Settings, and the list with it. The app then starts again and deletes
  everything before it opens anything (erase.rs).
-->
<script lang="ts">
  import { tick } from "svelte";
  import { api, type EraseListing } from "./api";
  import { WORD, confirms, goes, stays, type Line } from "./deleteAll";
  import { formatBytes } from "./platform";

  let open = $state(false);
  let listing = $state<EraseListing | null>(null);
  let typed = $state("");
  let deleting = $state(false);
  let error = $state<string | null>(null);
  let panel = $state<HTMLElement>();
  let title = $state<HTMLElement>();
  let opener = $state<HTMLButtonElement>();

  async function show() {
    open = true;
    listing = null;
    typed = "";
    error = null;
    try {
      listing = await api.eraseListing();
    } catch (e) {
      error = String(e);
    }
    await tick();
    panel?.scrollIntoView({ block: "nearest" });
    // The button that had the focus is gone: from the title, Tab goes on
    // into the list, and a screen reader reads from there.
    title?.focus({ preventScroll: true });
  }

  async function keep() {
    open = false;
    await tick();
    opener?.focus();
  }

  async function erase() {
    if (deleting || !listing || listing.blocked.length || !confirms(typed)) return;
    deleting = true;
    error = null;
    try {
      // Answered as the app goes: it stays "Deleting…" till then.
      await api.eraseEverything(WORD);
    } catch (e) {
      error = String(e);
      deleting = false;
    }
  }
</script>

{#snippet lines(all: Line[])}
  <ul>
    {#each all as line}
      <li>
        <span>{line.text}</span>
        {#if line.note}<span class="muted">{line.note}</span>{/if}
        {#if line.size}<span class="size">{line.size}</span>{/if}
      </li>
    {/each}
  </ul>
{/snippet}

{#if !open}
  <button class="danger-outline" bind:this={opener} onclick={show}>Delete all VODscribe data…</button>
  <p class="muted hint">Deletes your library and everything else VODscribe made, then starts it again as new.</p>
{:else}
  <div class="panel" role="group" aria-labelledby="delete-all-title" bind:this={panel}>
    <p class="title" id="delete-all-title" tabindex="-1" bind:this={title}>Delete all VODscribe data?</p>
    {#if listing?.blocked.length}
      <p class="label">Before VODscribe can delete everything:</p>
      {@render lines(listing.blocked.map((text) => ({ text })))}
    {:else if listing}
      <p class="label">This deletes{listing.total ? ` ${formatBytes(listing.total)}` : ""}:</p>
      {@render lines(goes(listing))}
      <p class="label">This stays:</p>
      {@render lines(stays(listing))}
      <p>
        <strong>It can't be undone.</strong> Anything in progress stops, and VODscribe closes for a moment, then starts again
        as new.
      </p>
      <label>
        Type <strong>{WORD}</strong> to confirm
        <input type="text" bind:value={typed} disabled={deleting} autocomplete="off" spellcheck="false" />
      </label>
    {/if}
    {#if error}<p class="error-text" role="alert">{error}</p>{/if}
    <div class="buttons">
      <button onclick={keep} disabled={deleting}>Keep everything</button>
      {#if listing?.blocked.length || (error && !listing)}
        <button onclick={show}>Look again</button>
      {:else}
        <button class="danger-outline" onclick={erase} disabled={deleting || !listing || !confirms(typed)}>
          {deleting ? "Deleting…" : "Delete everything"}
        </button>
      {/if}
      <!-- Here from the start, so what it comes to say is read out. -->
      <span class="muted" role="status"
        >{deleting ? "VODscribe is closing…" : listing || error ? "" : "Looking at what there is…"}</span
      >
    </div>
  </div>
{/if}

<style>
  .panel {
    display: grid;
    gap: 8px;
    width: 100%;
    box-sizing: border-box;
    padding: 12px;
    border: 1px solid var(--danger);
    border-radius: var(--radius);
    font-size: 13px;
  }

  p {
    margin: 0;
  }

  .title {
    font-weight: 600;
  }

  .title:focus {
    outline: none;
  }

  li {
    overflow-wrap: anywhere;
  }

  .error-text {
    white-space: pre-line;
  }

  ul {
    display: grid;
    gap: 4px;
    margin: 0;
    padding-left: 18px;
  }

  .size {
    color: var(--muted);
    white-space: nowrap;
  }

  .size::before {
    content: "· ";
  }

  label {
    display: grid;
    justify-items: start;
    gap: 4px;
  }

  .buttons {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
  }
</style>
