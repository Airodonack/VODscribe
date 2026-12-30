<script lang="ts">
  import "desktop/app.css";
  import "../site.css";
  import Icon from "desktop/lib/Icon.svelte";
  import Logo from "desktop/lib/Logo.svelte";
  import { page } from "$app/state";
  import { AUTHOR, PREMIUM, SOURCE } from "#lib/links.js";
  import { siteBar } from "#lib/siteBar.svelte.ts";

  let { children } = $props();
  // A VOD's page is the player itself: a one-line bar, the view filling the
  // rest of the window, no footer and no page scroll (VodView.svelte).
  const full = $derived(page.route.id === "/v/[platform]/[id]");
  // The site's sections, each marked in the nav while open: VODscriptions (the
  // page for streamers, and everything under it), and VODscribe (the app's:
  // every other page). The account control is the third; until sign-in
  // exists it opens a card saying so.
  const premium = $derived(page.url.pathname === PREMIUM || page.url.pathname.startsWith(`${PREMIUM}/`));
  /** What a screen reader says of the open section's link: that it's this page, or only that this page is in it. */
  const currentFor = (href: string) => (page.url.pathname === href ? "page" : "true");

  // The card opens under the account button, its right edge on the button's,
  // kept inside the window's 16px gutter.
  let account: HTMLButtonElement;
  function place(event: ToggleEvent) {
    if (event.newState !== "open") return;
    const card = event.currentTarget as HTMLElement;
    const box = account.getBoundingClientRect();
    card.style.top = `${box.bottom + window.scrollY + 8}px`;
    card.style.right = `${Math.max(16, document.documentElement.clientWidth - box.right)}px`;
  }
</script>

<div class="shell" class:full>
  <a class="skip" href="#main">Skip to the page</a>
  <header class="top">
    <a class="brand" href="/">
      <Logo size={28} tile />
      <span>VODscribe</span>
    </a>
    {#if full && siteBar.note}
      <p class="note muted">{siteBar.note}</p>
    {/if}
    <nav>
      {#if full && siteBar.review}
        {@const review = siteBar.review}
        <!-- A verdict and a note on each chapter and highlight, kept in this browser (review.svelte.ts). -->
        <span class="review-tools">
          <button
            class="open"
            class:on={review.on}
            aria-pressed={review.on}
            onclick={() => (review.on = !review.on)}
            title="Say whether each chapter and highlight is right, with notes, to export">Review</button
          >
          {#if review.on}
            <button class="open" onclick={() => review.export()} title="Save what's said as a JSONL file"
              >Export verdicts</button
            >
            <button
              class="open"
              onclick={() => confirm("Clear every verdict and note on this VOD?") && review.clear()}
              title="Forget every verdict and note on this VOD">Clear</button
            >
          {/if}
        </span>
      {/if}
      {#if full && siteBar.pick}
        <button class="open" onclick={siteBar.pick}>Open a file…</button>
      {/if}
      <a class="section" class:current={!premium} href="/" aria-current={premium ? undefined : currentFor("/")}
        >VODscribe</a
      >
      <a class="section" class:current={premium} href={PREMIUM} aria-current={premium ? currentFor(PREMIUM) : undefined}
        >VODscriptions</a
      >
      <!-- No account yet: the button opens a card saying sign-in is coming. -->
      <button class="account" bind:this={account} popovertarget="signin-soon">
        <span class="face"><Icon name="user" size={15} /></span>
        <span class="words">Sign in</span>
      </button>
      <div id="signin-soon" class="soon" popover="auto" ontoggle={place}>
        <p class="soon-title">Sign-in is coming soon</p>
        <p class="muted">Accounts will let your channel share VODscriptions and give others access.</p>
      </div>
    </nav>
  </header>

  {@render children()}

  {#if !full}
    <footer>
      <span>Made with <span class="heart">❤︎</span> by {AUTHOR}</span>
      <a href="/releases">Releases</a>
      <a href="/support">Support</a>
      <a href="/privacy">Privacy</a>
      <a href="/licenses">Licenses</a>
      <a href={SOURCE} target="_blank" rel="noopener">Source</a>
    </footer>
  {/if}
</div>

<style>
  /* Tab's first stop, for getting past the header: out of sight until it has the focus. */
  .skip {
    position: absolute;
    z-index: 10;
    top: 8px;
    left: 8px;
    padding: 8px 14px;
    border: 1px solid var(--border);
    border-radius: var(--radius);
    background: var(--surface);
  }

  .skip:not(:focus) {
    clip-path: inset(50%);
  }

  .top {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 16px;
    max-width: 1180px;
    margin: 0 auto;
    padding: 18px 24px;
  }

  .shell.full {
    display: flex;
    flex-direction: column;
    height: 100dvh;
    overflow: hidden;
    /* The bar's height, which the view under it subtracts from the window's. */
    --bar-h: 48px;
  }

  .shell.full .top {
    flex: none;
    box-sizing: border-box;
    height: var(--bar-h);
    max-width: none;
    margin: 0;
    padding: 0 16px;
    border-bottom: 1px solid var(--border);
  }

  /* Where the window is too narrow for a VOD's page's buttons, Review's too,
     they slide sideways. */
  .shell.full nav {
    align-self: stretch;
    min-width: 0;
    overflow-x: auto;
    scrollbar-width: none;
  }

  /* On a phone they keep the bar to themselves. */
  @media (max-width: 480px) {
    .shell.full .section {
      display: none;
    }
  }

  .note {
    flex: 1;
    min-width: 0;
    margin: 0;
    overflow: hidden;
    font-size: 13px;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .open {
    font-size: 13px;
    padding: 3px 10px;
    white-space: nowrap;
  }

  .review-tools {
    display: flex;
    gap: 6px;
  }

  .open.on {
    background: var(--accent-soft);
    border-color: var(--accent);
  }

  nav {
    align-items: center;
  }

  .brand {
    display: flex;
    align-items: center;
    gap: 10px;
    color: var(--text);
    font-weight: 700;
    font-size: 17px;
    text-decoration: none;
  }

  nav {
    display: flex;
    gap: 20px;
    font-size: 14px;
  }

  nav a {
    color: var(--muted);
    text-decoration: none;
    white-space: nowrap;
  }

  @media (max-width: 480px) {
    .top {
      padding: 16px;
    }

    nav {
      gap: 14px;
    }

    .note {
      display: none;
    }
  }

  /* A phone's width holds the logo, the two sections and the face: the
     brand's word and Sign in's are left to screen readers. */
  @media (max-width: 480px) {
    .brand span,
    .account .words {
      position: absolute;
      width: 1px;
      height: 1px;
      overflow: hidden;
      clip-path: inset(50%);
      white-space: nowrap;
    }
  }

  nav a:hover,
  nav a.current {
    color: var(--text);
  }

  /* The section open: its name in the text's colour, underlined in the accent. */
  nav a.current {
    text-decoration: underline;
    text-decoration-color: var(--accent);
    text-decoration-thickness: 2px;
    text-underline-offset: 6px;
  }

  .account {
    display: flex;
    align-items: center;
    gap: 7px;
    padding: 0;
    border: none;
    background: none;
    border-radius: 999px;
    color: var(--muted);
    font-size: 14px;
    white-space: nowrap;
  }

  .account:hover,
  .account:has(+ .soon:popover-open) {
    background: none;
    color: var(--text);
  }

  .account:hover .face,
  .account:has(+ .soon:popover-open) .face {
    border-color: var(--accent);
    color: var(--text);
  }

  /* Signed out: an anonymous face where a signed-in visitor's picture will be. */
  .face {
    display: grid;
    place-items: center;
    width: 26px;
    height: 26px;
    border: 1px solid var(--border);
    border-radius: 50%;
    background: var(--surface-2);
    color: var(--muted);
  }

  /* The card: placed by place() on the page, so it scrolls with the header,
     and closed by Escape or a click outside. */
  .soon {
    position: absolute;
    inset: auto;
    box-sizing: border-box;
    width: max-content;
    max-width: min(300px, calc(100vw - 32px));
    margin: 0;
    padding: 14px 16px;
    border: 1px solid var(--border);
    border-radius: var(--radius);
    background: var(--surface);
    box-shadow: var(--shadow);
    color: var(--text);
    font-size: 14px;
    white-space: normal;
  }

  .soon p {
    margin: 0;
  }

  .soon .soon-title {
    margin-bottom: 4px;
    font-weight: 600;
  }

  footer {
    display: flex;
    flex-wrap: wrap;
    justify-content: center;
    gap: 8px 22px;
    padding: 40px 24px 48px;
    border-top: 1px solid var(--border);
    color: var(--muted);
    font-size: 13px;
  }

  footer a {
    color: var(--muted);
  }

  footer a:hover {
    color: var(--text);
  }

  .heart {
    color: #e5484d;
  }
</style>
