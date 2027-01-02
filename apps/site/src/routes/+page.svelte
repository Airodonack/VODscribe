<script lang="ts">
  import { onMount } from "svelte";
  import Icon from "desktop/lib/Icon.svelte";
  import Demo from "#lib/Demo.svelte";
  import DownloadNote from "#lib/DownloadNote.svelte";
  import {
    DOWNLOADS,
    detectMacChip,
    detectOs,
    primaryDownload,
    type Download,
    type MacChip,
    type Os,
  } from "#lib/downloads.js";
  import { PREMIUM, SOURCE, SUPPORT_EMAIL, UNSIGNED } from "#lib/links.js";

  // The main button offers this visitor's OS; every installer is listed below it.
  let os = $state<Os | null>(null);
  let macChip = $state<MacChip | null>(null);
  onMount(() => {
    os = detectOs();
    if (os === "mac") detectMacChip().then((chip) => (macChip = chip));
  });
  let primary = $derived(os ? primaryDownload(os, macChip) : undefined);
  /** Whether `d` is for this visitor's computer, as far as the browser says. */
  const mine = (d: Download) => d.os === os && (!macChip || d.url.includes(`macos-${macChip}`));
  // Which download's heads-up is open (DownloadNote): the download itself goes ahead.
  let note = $state<Os | null>(null);

  const FAQ = [
    {
      q: "Is it free?",
      a: "Yes: no account, no ads, no trial. A channel pays for its VODscription, and viewers see it for free.",
      link: { text: "About VODscriptions", href: PREMIUM },
    },
    {
      q: "Do my VODs or transcripts get uploaded anywhere?",
      a: "No. VODscribe downloads a VOD's audio and transcribes it on your computer, where transcripts and searches stay. It collects nothing about how you use it.",
    },
    {
      q: "Which VODs can it transcribe?",
      a: "Kick, Twitch and YouTube past broadcasts, highlights and uploads, Kick and Twitch clips, and video and audio files on your computer. Links from over a thousand other sites work too, from Rumble and Dailymotion to SoundCloud, their video kept on your computer to play.",
    },
    {
      q: "Can I use the clips in my editor?",
      a: "Yes. Drag a clip or a picked stretch out of the window into your editor or a folder, or use Show in folder on the clip. Clips are MP4 (H.264 and AAC), which nearly every editor reads; Settings › Encoding can make them MOV (DNxHR), which scrubs more smoothly and DaVinci Resolve needs on Linux.",
    },
    {
      q: "Does it show the chat?",
      a: "Yes, for Kick, Twitch and YouTube livestreams: the replay sits beside the transcript, in step with it, and search covers it too. A timeline shows how busy chat was and can mark the laughs, hype, subs and tips, or any words and emotes you choose.",
    },
    {
      q: "Which languages does it understand?",
      a: "English and 24 other European languages, with NVIDIA's Parakeet speech model. It's very good with clear speech, though names and game terms are sometimes misspelled.",
    },
    {
      q: "How fast is it?",
      a: "A recent processor transcribes an hour of VOD in minutes. On Windows and Linux, an NVIDIA graphics card with the free GPU add-on is several times faster.",
    },
    {
      q: "Why does Windows or macOS warn me before opening it?",
      a: `VODscribe ${UNSIGNED} On Windows, choose More info, then Run anyway; on a Mac, drag it into Applications, open it, choose Done (not Move to Trash), then Open Anyway in System Settings › Privacy & Security and again when macOS asks, and enter your password. On macOS 14 or earlier, Control-click it in Applications and choose Open.`,
    },
    {
      q: "Something's broken, or I have an idea. Where do I say so?",
      a: `Email problems to ${SUPPORT_EMAIL}, or post them on the issue tracker, where ideas go too.`,
      link: { text: "Get support", href: "/support" },
    },
    {
      q: "Can I see the code?",
      a: "Yes. VODscribe is source-available under the Functional Source License: read it, build it, change it for yourself; just don't sell a competing product from it. Each version becomes Apache 2.0 two years after release.",
      link: { text: "See the code on GitHub", href: SOURCE },
    },
  ];
</script>

<svelte:head>
  <title>VODscribe: from VOD to clip in a minute</title>
  <meta
    name="description"
    content="Paste a Twitch, YouTube or Kick link, spot the best moments at a glance and drag them straight into your editor. Free for Windows, macOS and Linux."
  />
  <meta property="og:title" content="VODscribe: from VOD to clip in a minute" />
  <meta
    property="og:description"
    content="Paste a Twitch, YouTube or Kick link, spot the best moments at a glance and drag them straight into your editor."
  />
  <meta property="og:type" content="website" />
  <meta property="og:url" content="https://vodscribe.com/" />
  <meta property="og:image" content="https://vodscribe.com/og.jpg" />
  <link rel="canonical" href="https://vodscribe.com/" />
  <meta name="twitter:card" content="summary_large_image" />
</svelte:head>

<main id="main">
  <section class="hero">
    <h1>From VOD to clip in a minute</h1>
    <p class="lead">
      Paste a link. Spot the best moments at a glance. Drag them straight into your editor. Free, forever.
    </p>
    <div class="ctas">
      <a class="button primary big" href={primary?.url ?? "#download"} onclick={() => (note = primary?.os ?? null)}>
        <Icon name="download" size={18} />
        {primary ? `Download for ${primary.label}` : os === "mac" ? "Download for macOS" : "Download"}
      </a>
    </div>
    <p class="small muted">Free for Windows, macOS and Linux</p>
  </section>

  <section class="demo">
    <p class="demo-intro">
      <strong>Try it here with the transcribed VODs below.</strong>
      <span class="muted"
        >Search them, or play one. The app transcribes your own, and any line you find is a clip a few keys later.</span
      >
    </p>
    <div class="wide">
      <Demo />
    </div>
    <div class="narrow">
      <img
        src="/screenshot.jpg"
        alt="VODscribe with a NASA VOD open and its transcript searched for “heat shield”"
        width="1132"
        height="623"
        loading="lazy"
      />
      <p class="caption">
        <strong>The live demo needs a bigger screen.</strong>
        <span class="muted">Open this page on a computer to try it.</span>
      </p>
    </div>
  </section>

  <section class="features">
    <div>
      <Icon name="scissors" size={22} />
      <h2>Clips straight into your editor</h2>
      <p class="muted">
        Mark a stretch on the timeline or pick lines in the transcript, then drag it into your editor or a folder.
        Several go out together, in order, and edits join pieces of one VOD or many.
      </p>
    </div>
    <div>
      <Icon name="layers" size={22} />
      <h2>Chapters and highlights</h2>
      <p class="muted">
        With a channel's VODscription, its VODs come with chapters, the moments chat reacted to and who was speaking, on
        the timeline and beside the transcript.
        <a href={PREMIUM}>About VODscriptions</a>
      </p>
    </div>
    <div>
      <Icon name="search" size={22} />
      <h2>Every word and chat message, searchable</h2>
      <p class="muted">
        Find every time a phrase was said or typed, across all your VODs, in the transcript and the chat replay beside
        it. A timeline shows where chat went wild.
      </p>
    </div>
    <div>
      <Icon name="shield" size={22} />
      <h2>Runs on your computer</h2>
      <p class="muted">
        No account, no uploads, nothing collected. Any recent computer will do, and an NVIDIA graphics card makes it
        several times faster.
      </p>
    </div>
  </section>

  <section class="download" id="download">
    <h2>Download VODscribe</h2>
    <ul class="files">
      {#each DOWNLOADS as d (d.url)}
        <li class:mine={mine(d)}>
          <a href={d.url} onclick={() => (note = d.os)}>
            <Icon name="download" size={16} />
            <span class="name"
              >{d.label}{#if mine(d)}<span class="spoken"> (this computer's)</span>{/if}</span
            >
            <span class="muted">{d.detail}</span>
          </a>
        </li>
      {/each}
    </ul>
    {#if os === "mac" && !macChip}
      <p class="small which">
        Not sure which Mac you have? In the Apple menu, choose About This Mac: a “Chip” line (M1, M2 and later) means
        Apple Silicon; a “Processor” line means Intel.
      </p>
    {/if}
    <p class="muted small">
      For 64-bit Windows 10 and 11, macOS 12.3 and later (Apple Silicon and Intel) and x86-64 Linux. On first run it
      downloads the tools it needs. The first transcription asks before it downloads the rest (about 950 MB). Each file
      is checked.
    </p>
  </section>

  <section class="faq">
    <h2>Questions</h2>
    {#each FAQ as item (item.q)}
      <details>
        <summary>{item.q}</summary>
        <p class="muted">
          {item.a}
          {#if item.link}<a href={item.link.href} rel="noopener">{item.link.text}</a>{/if}
        </p>
      </details>
    {/each}
  </section>
</main>

<DownloadNote bind:os={note} />

<style>
  main {
    max-width: 1180px;
    margin: 0 auto;
    padding: 0 24px;
  }

  section {
    margin: 0 auto 88px;
  }

  .hero {
    max-width: 760px;
    padding-top: 48px;
    text-align: center;
  }

  h1 {
    margin: 0 0 16px;
    font-size: clamp(34px, 6vw, 56px);
    line-height: 1.08;
    letter-spacing: -0.03em;
  }

  .lead {
    margin: 0 auto 28px;
    max-width: 600px;
    font-size: 19px;
    color: var(--muted);
  }

  .ctas {
    display: flex;
    flex-wrap: wrap;
    justify-content: center;
    gap: 12px;
    margin-bottom: 14px;
  }

  .button {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    border: 1px solid var(--border);
    border-radius: var(--radius);
    background: var(--surface);
    color: var(--text);
    text-decoration: none;
    font-weight: 600;
  }

  .button:hover {
    background: var(--surface-2);
  }

  .button.primary {
    background: var(--accent);
    border-color: var(--accent);
    color: var(--accent-text);
  }

  .button.primary:hover {
    filter: brightness(1.08);
  }

  .big {
    padding: 12px 22px;
    font-size: 16px;
  }

  .small {
    font-size: 13px;
  }

  .demo {
    text-align: center;
  }

  .demo-intro {
    margin: 0 0 14px;
  }

  .narrow {
    display: none;
  }

  /* The screenshot keeps its aspect box; the caption sits over it. */
  .narrow {
    position: relative;
    aspect-ratio: 1132 / 623;
    border: 1px solid var(--border);
    border-radius: 12px;
    overflow: hidden;
  }

  .narrow img {
    display: block;
    width: 100%;
    height: 100%;
    /* Blurred and darkened so it reads as a picture of the app, not a demo to
       tap. The scale hides the blur's soft edges. */
    filter: blur(3px) brightness(0.5);
    transform: scale(1.04);
  }

  .caption {
    position: absolute;
    top: 50%;
    left: 50%;
    transform: translate(-50%, -50%);
    width: max-content;
    max-width: calc(100% - 32px);
    margin: 0;
    padding: 12px 16px;
    border: 1px solid var(--border);
    border-radius: var(--radius);
    background: var(--surface);
    box-shadow: var(--shadow);
    line-height: 1.4;
  }

  .caption strong,
  .caption span {
    display: block;
  }

  @media (max-width: 820px) {
    .wide {
      display: none;
    }

    .narrow {
      display: block;
    }
  }

  .features {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(220px, 1fr));
    gap: 28px;
  }

  .features :global(svg) {
    color: var(--accent);
  }

  .features h2 {
    margin: 10px 0 6px;
    font-size: 16px;
  }

  .features p {
    margin: 0;
  }

  .download {
    max-width: 640px;
    text-align: center;
  }

  h2 {
    font-size: 28px;
    letter-spacing: -0.02em;
    margin: 0 0 20px;
  }

  .files {
    list-style: none;
    margin: 0 0 16px;
    padding: 0;
    border: 1px solid var(--border);
    border-radius: 10px;
    background: var(--surface);
    text-align: left;
  }

  .files li + li {
    border-top: 1px solid var(--border);
  }

  .files a {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 12px 16px;
    color: var(--text);
    text-decoration: none;
  }

  .files a:hover {
    background: var(--surface-2);
  }

  .files .name {
    font-weight: 600;
  }

  .files .muted {
    margin-left: auto;
    font-size: 13px;
    text-align: right;
  }

  .which {
    margin: 0 0 12px;
  }

  .files li.mine .name {
    color: var(--accent);
  }

  .faq {
    max-width: 720px;
  }

  details {
    border-bottom: 1px solid var(--border);
    padding: 14px 0;
  }

  summary {
    cursor: pointer;
    font-weight: 600;
  }

  details p {
    margin: 8px 0 0;
  }
</style>
