<script lang="ts">
  import { untrack } from "svelte";
  import Modal from "./Modal.svelte";
  import { offers } from "./offers.svelte";

  // The offer of a VOD's published annotations (offers.svelte.ts): Use or
  // Not now, and after an add "Don't ask again", as the other notes have it
  // (ResolveNote.svelte): ticked, the answer given is kept (Use: used
  // unasked from now on; Not now, Escape or closing: not offered). Already brought in
  // and unchanged, it says so and offers to replace them anyway. In place of a
  // transcript made on this computer it says that too, with no "Don't ask
  // again": that's asked every time.

  // Either answer can be kept, so where it's changed, not "turned back on".
  const WHERE_CHANGED = "You can change this in Settings › Privacy.";

  let open = $state(false);
  let hide = $state(false);
  $effect(() => {
    open = offers.shown !== null;
  });
  // A new offer starts with the box clear.
  $effect(() => {
    if (offers.shown) hide = false;
  });
  // Closed by Escape, the close button or the backdrop: Not now.
  $effect(() => {
    if (!open && offers.shown) offers.close(hide);
  });

  const shown = $derived(offers.shown);
  // Come by itself, or in place of a transcript made here (the file host
  // takes a while to answer whoever asked), it has the focus on its text, so
  // a Space or Enter meant for what was being typed doesn't press Use.
  const onText = $derived(!!shown && (shown.afterAdd || shown.offer.local_transcript));
  // So has one that turns out, as Use is pressed, to be in place of a
  // transcript made here: an Enter held down doesn't press Use again.
  let text = $state<HTMLElement>();
  $effect(() => {
    if (shown?.offer.local_transcript) untrack(() => text)?.focus();
  });
</script>

<Modal bind:open label="VODscription found" small>
  {#if shown}
    <div
      class="offer"
      role="group"
      aria-labelledby="offer-title"
      aria-describedby="offer-said offer-warning"
      tabindex="-1"
      data-autofocus={onText ? "" : undefined}
      bind:this={text}
    >
      <p class="title" id="offer-title">{shown.vod.title}</p>
      <p id="offer-said">
        {#if shown.offer.up_to_date && shown.unasked}
          When last checked, this VOD had the latest VODscription.
        {:else if shown.offer.up_to_date}
          This VOD has the latest VODscription already.
        {:else if shown.offer.newer}
          A newer VODscription is available for this VOD.
        {:else}
          A VODscription is available for this VOD: a transcript, chapters and highlights.
        {/if}
      </p>
      {#if shown.offer.local_transcript && !shown.offer.up_to_date}
        <p class="warn-text" id="offer-warning" role="alert">This replaces the transcript made on this computer.</p>
      {/if}
      {#if shown.unasked}<p class="muted small">{shown.unasked}</p>{/if}
      <p class="muted small">
        The chapters and highlights you made stay.
        {#if shown.afterAdd}To find it, VODscribe sent only the VOD's site and id.{/if}
      </p>
      {#if shown.afterAdd && !shown.offer.local_transcript}
        <label><input type="checkbox" bind:checked={hide} disabled={offers.busy} /> Don't ask again</label>
        {#if hide}<p class="muted">{WHERE_CHANGED}</p>{/if}
      {/if}
      {#if offers.error}<p class="error-text" role="alert">{offers.error}</p>{/if}
      <div class="buttons">
        <button onclick={() => offers.close(hide)} disabled={offers.busy}>Not now</button>
        <button
          class="primary"
          data-autofocus={onText ? undefined : ""}
          onclick={() => offers.use(hide)}
          disabled={offers.busy}
        >
          {offers.busy ? "Getting it…" : shown.offer.up_to_date ? "Replace anyway" : "Use"}
        </button>
      </div>
    </div>
  {/if}
</Modal>

<style>
  .offer {
    padding: 16px;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .offer:focus {
    outline: none;
  }

  p {
    margin: 0;
  }

  .title {
    font-weight: 600;
    overflow-wrap: anywhere;
  }

  .small {
    font-size: 12px;
  }

  label {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .buttons {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
    margin-top: 8px;
  }
</style>
