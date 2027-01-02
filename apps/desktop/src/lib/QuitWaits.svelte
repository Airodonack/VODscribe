<!--
  A quit that waits for the last change to be saved, on a disk that doesn't
  answer (quitting.rs): what's said meanwhile, and after a minute, when it
  couldn't be. Over whatever shows, so nothing more is changed, and only its
  button closes it, with the app. The app hears that it shows (`quitShown`),
  or it would end without it. The focus is on the text, so an Enter meant for
  what was there before doesn't give the change up.
-->
<script lang="ts">
  import { onMount, tick } from "svelte";
  import { api, events, type QuitWaits } from "./api";
  import Modal from "./Modal.svelte";

  const TEXTS: Record<QuitWaits, string> = {
    saving: "Saving your last change. The disk your library is on isn't answering.",
    unsaved: "Your last change couldn't be saved.",
  };

  let said = $state<QuitWaits | null>(null);

  onMount(() => {
    const listening = events.quitWaits(async (now) => {
      // What plays would be heard on under it, out of reach.
      if (!said) void api.playerPause().catch(() => {});
      said = now;
      await tick();
      void api.quitShown(now).catch(() => {});
    });
    return () => void listening.then((off) => off());
  });

  const quit = () => void api.quitNow().catch(() => {});
</script>

{#if said}
  <Modal open label="VODscribe" small closes={false}>
    <div class="waits" tabindex="-1" data-autofocus>
      <p role="status">{TEXTS[said]}</p>
      <div class="buttons">
        <button class:primary={said === "unsaved"} onclick={quit}>{said === "unsaved" ? "Quit" : "Quit anyway"}</button>
      </div>
    </div>
  </Modal>
{/if}

<style>
  .waits {
    display: flex;
    flex-direction: column;
    gap: 10px;
    padding: 16px;
    font-size: 13px;
  }

  .waits:focus {
    outline: none;
  }

  p {
    margin: 0;
  }

  .buttons {
    display: flex;
    justify-content: flex-end;
  }
</style>
