<script lang="ts">
  // An address with no page (Cloudflare serves 404.html for it, the site's
  // empty shell, whose router then shows this), or a page that failed.
  import { page } from "$app/state";
  import { SUPPORT_EMAIL } from "#lib/links.js";

  const missing = $derived(page.status === 404);
</script>

<svelte:head>
  <title>{missing ? "Page not found" : "Something went wrong"} · VODscribe</title>
</svelte:head>

<main class="prose" id="main">
  <h1>{missing ? "Page not found" : "Something went wrong"}</h1>
  {#if missing}
    <p>There's no page at this address. It may have moved, or the link may be cut short.</p>
  {:else}
    <p>This page couldn't be shown. Reload it, and if it still fails, tell us at {SUPPORT_EMAIL}.</p>
  {/if}
  <p><a href="/">VODscribe's home page</a> · <a href="/support">Support</a></p>
</main>
