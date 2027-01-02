<script lang="ts">
  import { HELP_MAILTO, ISSUES, SUPPORT_EMAIL } from "#lib/links.js";
</script>

<svelte:head>
  <title>Privacy · VODscribe</title>
  <link rel="canonical" href="https://vodscribe.com/privacy" />
  <meta property="og:title" content="Privacy · VODscribe" />
  <meta property="og:image" content="https://vodscribe.com/og.jpg" />
  <meta
    name="description"
    content="What VODscribe and vodscribe.com do with your data: your library stays on your computer."
  />
</svelte:head>

<main class="prose" id="main">
  <h1>Privacy</h1>
  <p class="muted">Last updated December 24, 2026</p>

  <p>
    VODscribe works on your computer, not in the cloud. There's no account, and neither the app nor this website
    collects anything about you or how you use them.
  </p>

  <h2>The app</h2>
  <ul>
    <li>
      Your library, transcripts, chat replays, timeline layers and searches are stored only on your computer, in
      VODscribe's data folder (Settings shows where). Video files you add from your computer are read where they are,
      and never uploaded. One dragged in from an app that hands over a copy, such as a zip folder or Photos, is saved in
      the data folder too.
    </li>
    <li>
      Before an update changes how the library is stored, VODscribe keeps a copy of it in the same folder, in case the
      update goes wrong. The copy holds what the library held then, including transcripts deleted since, and is removed
      after 30 days. The one kept before 0.7.5 changes the library isn't: it's the only way back to an older version, so
      it stays until you delete it in Settings → Storage.
    </li>
    <li>
      Settings › Help has a "Delete all VODscribe data" button. It deletes your library and what else VODscribe made or
      downloaded. It first lists what it leaves, such as the video files you added from your computer and clips other
      apps may be using.
    </li>
    <li>VODscribe has no analytics, telemetry or crash reporting.</li>
  </ul>
  <p>It goes online only to:</p>
  <ul>
    <li>
      <strong>Get the VODs you add.</strong> It downloads their details and audio from Kick, Twitch or YouTube, or from the
      site the link is on, the way your browser would. From other sites it downloads the video too, and keeps it on your computer
      to play there, until you delete it or the VOD. When you ask, it downloads a VOD's video, or the parts of it you clip
      or edit, from the same place. For a Twitch VOD it also asks Twitch (gql.twitch.tv) which parts are muted, and again
      as you play it. It only follows links to the internet, never ones to your computer or your local network.
    </li>
    <li>
      <strong>Get their chat.</strong> For Kick and Twitch VODs it reads the chat replay from those sites, as their own pages
      do (web.kick.com and gql.twitch.tv); for YouTube, through the video downloader. Emotes in chat are images from Kick,
      Twitch or YouTube (files.kick.com, static-cdn.jtvnw.net, yt3.ggpht.com), each fetched once and then kept on your computer.
    </li>
    <li>
      <strong>Show the emotes chat types as words, if you turn that on.</strong> Off until you turn on 7TV, BetterTTV or FrankerFaceZ
      in Settings › Appearance. Then, for a Kick or Twitch VOD's chat, it asks the ones you turned on (7tv.io, api.betterttv.net,
      api.frankerfacez.com) which emotes that channel has, by the channel's id (looked up from Twitch, or from kick.com),
      at most once a day per channel. Their images come from those services (cdn.7tv.app, cdn.betterttv.net, cdn.frankerfacez.com)
      and are kept on your computer like the others.
    </li>
    <li>
      <strong>Play them.</strong> YouTube and Twitch VODs play in those sites' own players, which load only when you play
      one. YouTube's player is its privacy-enhanced version (youtube-nocookie.com). Kick VODs and clips stream straight from
      Kick's servers, and Twitch clips from Twitch's, with a link Twitch signs for each viewing (from gql.twitch.tv). Videos
      from other sites play from your computer.
    </li>
    <li>
      <strong>Look for VODscriptions, unless you turn it off.</strong> When you add a Kick, Twitch or YouTube VOD, refresh
      its details or check for one yourself, it asks dl.vodscribe.com whether a VODscription (a transcript, chapters, highlights
      and who's speaking) is published for it, naming only the site and the VOD's id there. At every start it also downloads
      from there one small list of every VOD with a VODscription (again only when the list has changed) and checks your library
      against it on your computer; only a VOD that seems to be on it is asked about, the same way. If you choose to use one,
      it downloads it from there. Turn it off in Settings › Privacy.
    </li>
    <li>
      <strong>Show a streamer's card, unless you turn VODscriptions off.</strong> When you click a streamer's name or picture,
      or refresh a VOD's details, it asks dl.vodscribe.com for their card (their channels, other names and pages), naming
      the streamer. It may first download a small list of who has one.
    </li>
    <li>
      <strong>Show the pictures of the streamers VODscriptions and cards name, unless you turn it off.</strong> For each,
      it asks img.vodscribe.com, which gets the streamer's site and login and your IP address, and sends the app on to Twitch's
      or Kick's own picture (static-cdn.jtvnw.net, files.kick.com). They're kept only as the app's web view keeps any image.
      Turn it off in Settings › Privacy, and their initials show instead.
    </li>
    <li>
      <strong>Download what it needs to run.</strong> On first run, when you ask, and once it needs one it lacks: the video
      downloader (yt-dlp, from GitHub), the video reader (FFmpeg, from GitHub or ffmpeg.martin-riedl.de), the YouTube helper
      (Deno, from GitHub). Once you say so, the first time you transcribe: the speech model (from dl.vodscribe.com) or, for
      your graphics card, the GPU add-on (from GitHub and NVIDIA's packages on PyPI) and its own model (from dl.vodscribe.com).
      Every file is checked against a known fingerprint before it's used. On a Windows computer without WebView2, which shows
      VODscribe's window, the installer gets it from Microsoft.
    </li>
    <li>
      <strong>Check for updates.</strong> At every start and once a day, and once more if that fails, it fetches a small file
      from dl.vodscribe.com that names the latest version, then that version's update if yours is older. Updates install only
      when you say so, and only if they're signed with VODscribe's key.
    </li>
  </ul>
  <p>
    Those sites see what any website sees when you visit: your IP address and what was requested. dl.vodscribe.com is
    hosted by Cloudflare and keeps no logs of its own.
  </p>

  <h2>This website</h2>
  <p>
    vodscribe.com sets no cookies and runs no analytics or ads. It's hosted by Cloudflare, which handles requests to it
    like any web host. The demo runs entirely in your browser; its YouTube and Twitch players load from those sites only
    when you play a VOD. Its chat is a real stream's, with the name of everyone in it replaced by a made-up one. The VOD
    pages here and the VODscriptions page's demo load their annotations from dl.vodscribe.com, and clicking a streamer's
    name or picture, in any demo, asks there for their card. The pictures of the streamers they name come from
    img.vodscribe.com, which gets the streamer's site and login and your IP address, and passes your browser on to
    Twitch's or Kick's own picture. What you change in the demo or write in a review is kept in your browser and never
    sent. This site's email links only open your own mail app.
  </p>

  <h2>Questions</h2>
  <p>
    Email <a href={HELP_MAILTO}>{SUPPORT_EMAIL}</a> about your data or to have it removed, or open an issue on
    <a href={ISSUES} target="_blank" rel="noopener">GitHub</a>.
  </p>
</main>
