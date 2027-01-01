<!--
  Shown instead of the app when its library won't open (recovery.rs): what
  went wrong, and what can be done. Nothing here deletes anything: starting
  a new library sets the old one aside (its file and the folders named for
  its rows, `db::set_aside`), kept for recovering or for a bug report. On
  Windows those are in two folders, the file in the roaming one and its
  videos and clips in the local one, so the page names both. If another app
  has one of its files open, nothing moves and the error says which, under
  the buttons. When the library's file isn't what's wrong (`wrong`: the disk
  is full, say), there's only trying again.
-->
<script lang="ts">
  import { onMount } from "svelte";
  import { getCurrentWindow } from "@tauri-apps/api/window";
  import { openUrl } from "@tauri-apps/plugin-opener";
  import { relaunch } from "@tauri-apps/plugin-process";
  import { api, type LibraryProblem } from "./api";
  import Icon from "./Icon.svelte";
  import Logo from "./Logo.svelte";
  import { SUPPORT } from "./links";
  import { os } from "./platform";
  import { theme } from "./theme.svelte";
  import UpdateBanner from "./UpdateBanner.svelte";
  import { updates } from "./updates.svelte";

  let { error, wrong }: LibraryProblem = $props();

  /** What's wrong, and what to do before trying again. */
  const SAYS = {
    library: {
      title: "Your library couldn't be opened",
      lead: "VODscribe can't read the file that holds your VODs, transcripts, clips and edits.",
      retry: "If something else had the file open, or the drive it's on was away, it may open now.",
    },
    full: {
      title: "Your disk is full",
      lead: "VODscribe needs some room on it to open your library.",
      retry: "Free up some space first, then your library opens as it was.",
    },
    busy: {
      title: "Your library is in use",
      lead: "Another program is using the file that holds your VODs, transcripts, clips and edits.",
      retry: "Close that program first, or wait until it's done.",
    },
    other: {
      title: "Your library couldn't be opened",
      lead: "Something VODscribe needs to open it isn't there or can't be used.",
      retry: "If it's on a drive that was away, connect the drive first.",
    },
  };
  let says = $derived(SAYS[wrong]);
  let aside = $derived(wrong === "library");

  let busy = $state(false);
  let failed = $state<string | null>(null);

  onMount(() => {
    // The settings live beside the library, so the system's theme.
    theme.apply("system");
    void getCurrentWindow()
      .show()
      .catch(() => {});
    // A newer version may open it.
    return updates.start();
  });

  async function startNew() {
    busy = true;
    failed = null;
    try {
      await api.setLibraryAside();
      await relaunch();
    } catch (e) {
      failed = String(e);
      busy = false;
    }
  }

  /** Does what a button says, or says why it can't. */
  const tried = (what: Promise<unknown>) => {
    failed = null;
    what.catch((e) => (failed = String(e)));
  };
</script>

<UpdateBanner />
<div class="problem">
  <div class="brand">
    <Logo size={26} tile />
    <span class="name">VODscribe</span>
  </div>
  <h1>{says.title}</h1>
  <p class="muted lead">{says.lead} Nothing has been deleted.</p>
  <pre class="error">{error}</pre>

  <div class="choices">
    <div class="choice">
      <button class:primary={!aside} onclick={() => tried(relaunch())} disabled={busy}>Try again</button>
      <p class="muted">{says.retry}</p>
    </div>
    {#if aside}
      <div class="choice">
        <button class="primary" onclick={startNew} disabled={busy}>Start a new library</button>
        {#if os === "windows"}
          <p class="muted">
            Starts empty. The old library moves to folders named <code>library-broken-</code> with the date, so it can
            be recovered or sent with a bug report: its file to the one in <code>AppData\Roaming</code>, its videos and
            clips to the one in <code>AppData\Local</code>.
          </p>
        {:else}
          <p class="muted">
            Starts empty. The old library moves to a folder beside it, named <code>library-broken-</code> with the date, its
            videos and clips with it, so it can be recovered or sent with a bug report.
          </p>
        {/if}
      </div>
    {/if}
  </div>

  {#if failed}
    <p class="error-text" role="alert"><Icon name="error" size={14} /> {failed}</p>
  {/if}

  <div class="links">
    <button class="link" onclick={() => tried(api.showLibrary())}>Show the file</button>
    <button class="link" onclick={() => tried(openUrl(SUPPORT))}>Report the problem</button>
  </div>
</div>

<style>
  .problem {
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
    margin: 0 0 14px;
  }

  .error {
    margin: 0 0 20px;
    padding: 10px 12px;
    border: 1px solid var(--border);
    border-radius: 8px;
    background: var(--surface);
    font-size: 12px;
    white-space: pre-wrap;
    word-break: break-word;
    user-select: text;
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
    min-width: 160px;
  }

  .choice p {
    margin: 4px 0 0;
    font-size: 13px;
  }

  .links {
    display: flex;
    gap: 16px;
  }
</style>
