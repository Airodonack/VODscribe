<script lang="ts">
  // The caption of a player of sound alone (LocalPlayer.svelte,
  // NativePlayer.svelte): with no picture to draw it over, a line of its
  // own; in full screen, large in the middle of the black.
  let { text }: { text: string } = $props();
</script>

<p class="caption">{text}</p>

<style>
  .caption {
    margin: 0;
    padding: 8px 16px 0;
    font-size: 13px;
    line-height: 1.35;
    color: var(--stage-text);
    text-align: left;
  }

  /* A sound-only file's stage is the panel's own surface (Player.svelte,
     .stage.audio), light in the light theme: the panel's text, not the
     dark stage's. */
  :global(.stage.audio) .caption {
    color: var(--text);
  }

  :global(.fullscreen .stage.audio) .caption {
    max-width: 80%;
    padding: 0;
    font-size: 32px;
    text-align: center;
    color: #fff;
  }
</style>
