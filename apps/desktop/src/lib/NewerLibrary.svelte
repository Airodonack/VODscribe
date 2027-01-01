<!--
  Shown instead of the app when its library is marked for a newer version
  (recovery.rs, crates/core `newer`): this one could lose part of what's in
  it, so it says that, and opens and changes nothing.
-->
<script lang="ts">
  import { onMount } from "svelte";
  import { getCurrentWindow } from "@tauri-apps/api/window";
  import { openUrl } from "@tauri-apps/plugin-opener";
  import { api } from "./api";
  import Icon from "./Icon.svelte";
  import Logo from "./Logo.svelte";
  import { SITE, SUPPORT } from "./links";
  import { theme } from "./theme.svelte";
  import UpdateBanner from "./UpdateBanner.svelte";
  import { updates } from "./updates.svelte";

  /** `copy`: the library's copy from before the upgrade, by name, if there's one.
   *  `from`: where this copy of VODscribe gets its updates, if not from us (`api.updatesFrom`). */
  let { copy, from }: { copy: string | null; from: string | null } = $props();

  let failed = $state<string | null>(null);

  /** Does what a button says, or says why it can't. */
  const tried = (what: Promise<unknown>) => {
    failed = null;
    what.catch((e) => (failed = String(e)));
  };

  onMount(() => {
    // The library's settings wait with it, so the system's theme.
    theme.apply("system");
    void getCurrentWindow()
      .show()
      .catch(() => {});
    // The newer version may be offered right here.
    return updates.start();
  });
</script>

<UpdateBanner />
<div class="newer">
  <div class="brand">
    <Logo size={26} tile />
    <span class="name">VODscribe</span>
  </div>
  <h1>Your library needs a newer VODscribe</h1>
  <p class="muted lead">
    A newer version changed the file that holds your VODs, transcripts, clips and edits. This version could lose part of
    what's in it, so it doesn't open it. Your library is safe, and nothing in it has been changed.
  </p>

  <div class="choices">
    {#if from}
      <!-- The site's downloads aren't for this copy. -->
      <p class="from">Quit VODscribe, update it from {from}, then start it again. Your library opens as you left it.</p>
    {:else}
      <div class="choice">
        <button class="primary" onclick={() => tried(openUrl(SITE))}>Get the newest version</button>
        <p class="muted">Quit VODscribe, install it, then start it again. Your library opens as you left it.</p>
      </div>
    {/if}
    <div class="choice">
      <button onclick={() => tried(api.quit())}>Quit</button>
      <p class="muted">Leaves the library as it is, for the newer version.</p>
    </div>
  </div>

  {#if copy}
    <!-- Put over the library by hand, it's read together with the WAL the newer version's quit left. -->
    <p class="muted">
      A copy from before the upgrade, {copy}, is kept in the library's folder. Don't put it in the library's place
      yourself, as that can spoil both.
      <button class="link accent ask" onclick={() => tried(openUrl(`${SUPPORT}#older-version`))}>Ask us how.</button>
    </p>
    <button class="link" onclick={() => tried(api.showLibrary())}>Show the folder</button>
  {/if}

  {#if failed}
    <p class="error-text" role="alert"><Icon name="error" size={14} /> {failed}</p>
  {/if}
</div>

<style>
  .newer {
    max-width: 540px;
    margin: 9vh auto;
    padding: 0 24px;
  }

  .brand {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-bottom: 22px;
  }

  .name {
    font-weight: 700;
    font-size: 15px;
  }

  h1 {
    margin: 0 0 6px;
    font-size: 22px;
    line-height: 1.25;
    letter-spacing: -0.01em;
  }

  .lead {
    margin: 0 0 20px;
  }

  .choices {
    display: flex;
    flex-direction: column;
    gap: 14px;
    margin-bottom: 20px;
  }

  .choice {
    display: flex;
    align-items: flex-start;
    gap: 14px;
  }

  .choice button {
    flex: none;
    min-width: 180px;
  }

  .choice p {
    margin: 4px 0 0;
    font-size: 13px;
  }

  .from {
    margin: 0;
  }

  .ask {
    font-size: inherit;
  }
</style>
