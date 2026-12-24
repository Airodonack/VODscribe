<script lang="ts">
  import "../app.css";
  import App from "#lib/App.svelte";
  import LibraryProblem from "#lib/LibraryProblem.svelte";
  import NewerLibrary from "#lib/NewerLibrary.svelte";
  import { api } from "#lib/api.ts";

  // Whether the library opened; if it didn't, the recovery screen instead of
  // the app, which needs it, or the one that says it needs a newer version.
  // Asked once, before anything else: nothing shows until it's answered
  // (marked, for the tests to time).
  performance.mark("library-asked");
  const asked = Promise.all([api.libraryProblem().catch(() => null), api.newerLibrary().catch(() => null)]).finally(
    () => performance.mark("library-answered"),
  );
</script>

<svelte:head>
  <title>VODscribe</title>
</svelte:head>

{#await asked then [error, newer]}
  {#if error}
    <LibraryProblem {error} />
  {:else if newer}
    <NewerLibrary copy={newer.copy} />
  {:else}
    <App />
  {/if}
{/await}
