<!--
  How "Delete all VODscribe data" went, where there's more to say than that
  all is gone (App.svelte's toast): what couldn't be deleted, what stayed and
  where, and what to do. Over the app or its setup, whichever the start came
  to. Only Done says it's been read (erase.rs `erase_seen`): closed any other
  way, or not looked at, it's here again at the next start, and it says so. The
  focus is on the text, so an Enter pressed as the app opens doesn't close it.
-->
<script lang="ts">
  import { api, type EraseOutcome } from "./api";
  import { isAll, some, titleOf, whyStays } from "./deleteAll";
  import Icon from "./Icon.svelte";
  import Modal from "./Modal.svelte";

  let { outcome = $bindable() }: { outcome: EraseOutcome | null } = $props();

  let open = $state(true);
  let trying = $state(false);
  let status = $state("");
  let error = $state<string | null>(null);

  async function again() {
    if (trying) return;
    trying = true;
    error = null;
    status = "Trying again…";
    try {
      const now = await api.eraseAgain();
      status = now && isAll(now) ? "All VODscribe data was deleted." : now?.left.length ? "Some still can't be." : "";
      outcome = now;
    } catch (e) {
      status = "";
      error = String(e);
    }
    trying = false;
  }

  function show(path: string) {
    error = null;
    api.openErased(path).catch((e) => (error = String(e)));
  }

  async function done() {
    if (trying) return;
    open = false;
    await api.eraseSeen().catch(() => {});
    outcome = null;
  }
</script>

{#snippet row(path: string, text: string)}
  <li>
    <div>
      <code>{path}</code>
      <span class="muted">{text}</span>
    </div>
    <button onclick={() => show(path)} aria-label="Open folder of {path}">Open folder</button>
  </li>
{/snippet}

{#snippet more(count: number)}
  {#if count}<li class="muted">and {count.toLocaleString("en-US")} more</li>{/if}
{/snippet}

{#if outcome}
  <Modal bind:open label={titleOf(outcome)} small>
    {@const left = some(outcome.left)}
    {@const stays = some(outcome.stays)}
    <div class="outcome" tabindex="-1" data-autofocus>
      {#if outcome.note}<p>{outcome.note}</p>{/if}
      {#if outcome.left.length}
        <p>
          These couldn't be deleted. Close any app that has them open, then try again. VODscribe also tries when it
          starts.
        </p>
        <ul>
          {#each left.rows as file (file.path)}{@render row(file.path, file.error)}{/each}
          {@render more(left.more)}
        </ul>
      {/if}
      {#if outcome.web}
        <p>The cookies of the sites' players couldn't be deleted. VODscribe tries again when it next starts.</p>
      {/if}
      {#if outcome.stays.length}
        <p>These stayed:</p>
        <ul>
          {#each stays.rows as one}{@render row(one.path, whyStays(one))}{/each}
          {@render more(stays.more)}
        </ul>
      {/if}
      {#if outcome.deleted}<p class="muted">You'll see this each time VODscribe starts, until you choose Done.</p>{/if}
      {#if error}<p class="error-text" role="alert"><Icon name="error" size={14} /> {error}</p>{/if}
      <div class="buttons">
        <span class="muted" role="status">{status}</span>
        {#if outcome.left.length}<button onclick={again} aria-disabled={trying}>Try again</button>{/if}
        <button class="primary" onclick={done} aria-disabled={trying}>Done</button>
      </div>
    </div>
  </Modal>
{/if}

<style>
  .outcome {
    display: flex;
    flex-direction: column;
    gap: 10px;
    padding: 16px;
    font-size: 13px;
  }

  .outcome:focus {
    outline: none;
  }

  p {
    margin: 0;
  }

  ul {
    display: grid;
    gap: 8px;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  li {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 10px;
  }

  li > div {
    display: grid;
    gap: 2px;
    min-width: 0;
  }

  li button {
    flex: none;
  }

  code {
    overflow-wrap: anywhere;
    user-select: text;
  }

  .buttons {
    display: flex;
    align-items: center;
    justify-content: flex-end;
    gap: 8px;
  }

  .buttons [role="status"] {
    margin-right: auto;
  }
</style>
