<script lang="ts">
  import "../app.css";
  import App from "#lib/App.svelte";
  import LibraryProblem from "#lib/LibraryProblem.svelte";
  import NewerLibrary from "#lib/NewerLibrary.svelte";
  import { api } from "#lib/api.ts";
  import { middleClick } from "#lib/middleClick.ts";

  // Whether the library opened; if it didn't, the recovery screen instead of
  // the app, which needs it, or the one that says it needs a newer version.
  // Asked once, before anything else: nothing shows until it's answered
  // (marked, for the tests to time).
  performance.mark("library-asked");
  const asked = Promise.all([api.libraryProblem().catch(() => null), needsNewer().catch(() => null)]).finally(() =>
    performance.mark("library-answered"),
  );
  // The busy cursor (app.html) goes once App has the library in; without App, now.
  void asked.then(([error, newer]) => {
    if (error || newer) document.documentElement.classList.remove("starting");
  });

  /** The library that needs a newer version, if it does, with where this copy gets one (null: from us). */
  async function needsNewer() {
    const newer = await api.newerLibrary();
    return newer && { copy: newer.copy, from: await api.updatesFrom().catch(() => null) };
  }
</script>

<svelte:window onauxclick={middleClick} />

<svelte:head>
  <title>VODscribe</title>
</svelte:head>

{#await asked then [problem, newer]}
  {#if problem}
    <LibraryProblem error={problem.error} wrong={problem.wrong} />
  {:else if newer}
    <NewerLibrary copy={newer.copy} from={newer.from} />
  {:else}
    <App />
  {/if}
{/await}
