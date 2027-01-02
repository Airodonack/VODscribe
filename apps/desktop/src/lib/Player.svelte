<script lang="ts">
  import ChannelDisc from "./ChannelDisc.svelte";
  import { channelCard, showCard } from "./streamers.svelte";
  import { onDestroy, tick, untrack } from "svelte";
  import { api, type Vod } from "./api";
  import { captions } from "./captions.svelte";
  import { ask } from "./ask";
  import { clips } from "./clips.svelte";
  import { edits } from "./edits.svelte";
  import { ffmpeg } from "./ffmpeg.svelte";
  import ClipStrip from "./ClipStrip.svelte";
  import { cuts, markKey } from "./cuts.svelte";
  import { carry, exportStretch, stretchAt, vodOut } from "./dragout";
  import { pressToDrag } from "./pressToDrag";
  import { actionsFor, copyVodLink } from "./actions";
  import { cueAt, frameStart, isUnplayable } from "./media";
  import PermissionNote from "./PermissionNote.svelte";
  import Popover from "./Popover.svelte";
  import PlayerBar, { toggleMute, type BarControls } from "./PlayerBar.svelte";
  import PlayerPanel from "./PlayerPanel.svelte";
  import { PlayerReading } from "./playerReading.svelte";
  import { prefs } from "./playerPrefs.svelte";
  import Scrubber from "./Scrubber.svelte";
  import Icon from "./Icon.svelte";
  import { Hold } from "./hold.svelte";
  import Thumb from "./Thumb.svelte";
  import TranscribeFrom from "./TranscribeFrom.svelte";
  import { DEMO, demoOff, keysForApp } from "./demo";
  import { is, keyHint, labelOf } from "./keys.svelte";
  import { forPlayer, isEscape, transportKey, vodShortcuts } from "./playerKeys";
  import { canEmbed, createPlayer, drawsOwnCaptions, playsHere, type EmbeddedPlayer } from "./embed";
  import { ownPlayer } from "./ownPlayer.svelte";
  import {
    copyLinkTitle,
    formatFraction,
    formatTime,
    isTwitchClip,
    keepsVideo,
    os,
    playbackHint,
    playsFromFile,
    siteName,
  } from "./platform";
  import { nav } from "./nav.svelte";
  import { drivePlayer } from "./drivePlayer.svelte";
  import { legendBindings } from "./copyPaste";
  import { hideNote, noteHidden } from "./permission";
  import { videoDownloads } from "./videos.svelte";
  import { carryChosen, chosenClips, chosenSegments, clipSegments, removeChosenClips } from "./bulk";
  import { snippets } from "./selection.svelte";
  import { speechModel } from "./speechModel.svelte";
  import { gaps, transcribeChoices, transcribeRest, transcribeStretchOf } from "./stretches";
  import { shortMode } from "./shortMode.svelte";
  import { toast } from "./toasts.svelte";

  // One instance per VOD (the parent keys it by id). `at` is a jump (a search
  // result, a transcript line, a source link), a fresh object each time, so
  // jumping to the same timestamp twice still seeks; null opens it where its
  // playhead was left this session (nav.svelte.ts), or at its start.
  // `swap`: short mode may swap this player for the transcript (App.svelte's
  // `swappable`); when it may not, the player stays and offers no swap.
  let { vod, at, swap }: { vod: Vod; at: { time: number; play: boolean } | null; swap: boolean } = $props();
  const start = untrack(() => {
    const doc = { kind: "vod" as const, id: vod.id };
    return at?.time ?? nav.bringBack(doc)?.time ?? nav.lastSeen(doc)?.time ?? 0;
  });
  // Where it opened, or was last jumped to: where Play starts the player.
  let from = $state(start);

  // A site without a player the app can show plays its VODs only here, once
  // their video is downloaded: Play asks first (the rights note), as Keep
  // video does, then downloads it; it plays once it's in (`vod.media`).
  videoDownloads.start();
  const download = $derived(keepsVideo(vod) && !vod.media);
  /** The VOD, if its video can be dragged out: whole on this computer, and not in the web demo. */
  const outgoing = $derived(!DEMO && playsFromFile(vod) ? vod : null);
  const downloading = $derived(videoDownloads.progress.get(vod.id));
  const downloadError = $derived(videoDownloads.errors.get(vod.id));
  // It comes in as a section of all of it (videos.rs), from the start on:
  // the timeline is darker past what plays, as an edit's footage still to
  // come is. Downloaded whole instead, none of it plays till it's all in.
  const notIn = $derived.by(() => {
    if (!download || downloading === undefined || !duration) return [];
    const f = edits.fetching.get(vod.id);
    const all = f && f.from <= 0.001 && f.to >= duration - 0.5 && !videoDownloads.playsOnceIn.has(vod.id);
    const upTo = all ? (edits.usable(vod.id) ?? 0) : 0;
    return [{ start: 0, end: duration, done: Math.max(0, Math.min(duration, upTo)) }];
  });
  // Its first section is read with an ffmpeg that's to come first; downloaded whole, it needs none.
  const getting = $derived(
    download && downloading === 0 && !videoDownloads.playsOnceIn.has(vod.id) ? ffmpeg.said : null,
  );
  let playButton = $state<HTMLElement>();
  let askingDownload = $state(false);
  function playByDownloading() {
    if (downloading !== undefined) return;
    if (noteHidden()) return void startDownload();
    askingDownload = true;
    // Its site is asked about it while the note is read, which takes seconds,
    // so the video begins to come in once it's answered. Nothing is downloaded.
    if (!DEMO) void api.lookAhead(vod.id).catch(() => {});
  }
  function answerDownload(yes: boolean, hide: boolean) {
    askingDownload = false;
    if (!yes) return;
    if (hide) hideNote();
    startDownload();
  }
  /** Downloads its video and plays it as it comes in: the app's own player
   *  takes it from now (embed.ts), waiting where it hasn't come yet. */
  async function startDownload() {
    cantStream = false;
    void videoDownloads.keep(vod.id);
    await tick();
    activate(from);
  }
  // Coming in, and none of it plays till it's all in: the app's own player
  // streams only a video whose length is known (player.rs `so_far`), or it
  // has said it can't stream this one (`activate`'s `failed`).
  let cantStream = $state(false);
  const onceIn = $derived(download && downloading !== undefined && (!vod.duration || cantStream));

  // Collapsing hides the video but keeps the player loaded; a jump reopens it.
  // In short mode (shortMode.svelte.ts) the player and the transcript take
  // turns instead, and the choice stays: a jump or another VOD doesn't undo it.
  let collapsed = $state(false);
  const hidden = $derived(shortMode.on ? swap && shortMode.pane : collapsed);
  function toggleHidden() {
    if (shortMode.on) shortMode.pane = !shortMode.pane;
    else collapsed = !collapsed;
  }
  const toggleLabel = $derived(hidden ? "Show player" : shortMode.on ? "Show transcript and chat" : "Hide player");

  // Clicking the timestamp copies a link to the playhead's moment on the VOD's site.
  let copied = $state<"ok" | "failed" | null>(null);
  let copiedTimer: ReturnType<typeof setTimeout> | undefined;
  async function copyLink() {
    copied = (await copyVodLink(vod, now)) ? "ok" : "failed";
    clearTimeout(copiedTimer);
    copiedTimer = setTimeout(() => (copied = null), 1500);
  }

  const site = $derived(siteName(vod));
  // The app asks the site itself for these ones' streams (embed.ts), which a web page can't:
  // in the web demo Play is grayed out, and nothing else starts them (`activate`).
  const streamed = $derived(vod.platform === "kick" || isTwitchClip(vod));
  const playOff = $derived(
    streamed
      ? demoOff(`The web demo can't play ${isTwitchClip(vod) ? "Twitch clips" : "Kick VODs"}. The app does.`)
      : {},
  );

  const isLocal = $derived(vod.source_path !== null);
  let error = $state<string | null>(null);
  // Audio alone (a podcast, a song): a bar with the controls, not a 16:9 frame.
  // Known from the file type; a file whose type didn't say is found out once
  // loaded (the app's own player says: `soundOnly`).
  let detected = $state(false);
  // Follows the VOD: one opened while still downloading learns once it's done.
  let audioOnly = $derived(vod.audio_only || detected);
  // The app's own player, for a file played here, steps a frame at a time.
  const framed = $derived(playsHere(vod) && !audioOnly);

  // The player loads on demand: until then the VOD's (local) thumbnail stands in,
  // so selecting a VOD contacts nobody. Clicking it, a timestamp, or play starts it.
  let active = $state(false);
  let host = $state<HTMLDivElement>();
  let player = $state.raw<EmbeddedPlayer | null>(null);
  // What's asked of the player while there's none to take it: it's loading
  // (`active`), or its video plays only once it's in (`onceIn`). Play, pause
  // and jumps change it, and the player takes it as it comes.
  let pending = $state.raw<{ time: number; play: boolean } | null>(null);
  let destroyed = false;
  // Counts the players asked for: an older one, taken down as it loaded, has no say.
  let asked = 0;

  /** Starts the player at `time`. With none to start (a site without one, its
   *  video not asked for; one the web demo can't play), that's where Play starts it. */
  async function activate(time: number, play = true) {
    if (active) return;
    from = time;
    pending = canEmbed(vod) && !(DEMO && streamed) ? { time, play } : null;
    if (!pending || onceIn) return;
    active = true;
    error = null;
    const mine = ++asked;
    const gone = () => destroyed || mine !== asked;
    // It didn't start, or its file can't go on: Play starts another, from
    // where this one was (to be). Its video still coming in, it starts once
    // that's in.
    const failed = (e: unknown) => {
      const wanted = pending ?? { time: player?.time() ?? time, play: play || !!player?.playing() };
      stop(wanted.time);
      error = e instanceof Error ? e.message : String(e);
      if (!download || downloading === undefined) return;
      cantStream = true;
      pending = wanted;
    };
    const file = playsHere(vod);
    await tick();
    if (gone()) return;
    const making =
      host &&
      createPlayer(host, vod, time, play, (e) => {
        if (gone()) return;
        // A site's player may go on by itself, or at the next Play (embed.ts `videoPlayer`).
        if (file && e !== null) failed(e);
        else error = e;
      });
    if (!making) return stop(pending?.time ?? time);
    making.then(
      (p) => {
        // Closed while loading: don't leave an invisible player running.
        if (gone()) return p.destroy();
        player = p;
        // Now, not at the next frame's reading: a strip shown for a frame would move what's under it.
        drawsCaptions = p.drawsCaptions?.() ?? false;
        // Muted on the bar before it was made: it starts muted (its volume
        // and speed it takes from what was set, playerPrefs.svelte.ts).
        if (firstMuted) p.volume?.setMuted(true);
        firstMuted = false;
        const wanted = pending ?? { time, play };
        pending = null;
        if (wanted.time !== time) p.seek(wanted.time, wanted.play);
        if (wanted.play !== play && wanted.play !== p.playing()) p.togglePlay();
        // Now, not at the next frame's reading: the bar said Play for that
        // frame (longer on a busy machine), though it's to play.
        reading.read(p);
        const video = host?.querySelector("video, audio");
        video?.addEventListener("loadedmetadata", () => {
          if (video instanceof HTMLVideoElement && video.videoWidth === 0) detected = true;
        });
      },
      (e) => gone() || failed(e),
    );
  }

  /** Takes the player down, or the one loading: Play starts another at `time`. */
  function stop(time: number) {
    asked++;
    if (player) firstMuted = player.volume?.muted() ?? false;
    player?.destroy();
    player = null;
    active = false;
    pending = null;
    from = time;
  }

  // Its video in now, what waited for that starts; its download failed or
  // stopped, Play asks for it again.
  $effect(() => {
    if (!pending || active || onceIn) return;
    const { time, play } = pending;
    untrack(() => activate(time, play));
  });

  /** Moves the playhead, playing there if `play`, else as it was, starting
   *  the player if it isn't yet. */
  function go(time: number, play: boolean) {
    // No further than its end: a site's player stops there, which its clock
    // would take for a report from before the jump (playerClock.ts). (A
    // downloaded video can go on a moment past the length its site gave.)
    const end = Math.max(vod.duration ?? 0, playerDuration);
    if (end > 0) time = Math.min(time, end);
    reading.at(time);
    if (player) {
      player.seek(time, play);
      // Now, as the time is, not at the next frame's reading: the bar said
      // Play for that frame (longer on a busy machine), though it plays.
      reading.playing = player.playing();
    } else if (pending) pending = { time, play: play || pending.play };
    else activate(time, play);
  }

  // Opened by a jump (a search result or transcript line): start straight away.
  // Later jumps arrive as a new `at` object.
  let handled = untrack(() => at);
  untrack(() => handled?.play && activate(handled.time));
  // A file or a kept video opens in the app's own player at once, paused:
  // the stage shows the frame at the playhead, and Play starts from the
  // frames already decoded, with no wait. One VOD is open at a time, so
  // one decoder; closing the VOD lets it go. A site's VOD still waits for
  // Play (nothing of the site's loads before), and so does sound alone.
  if (untrack(() => playsFromFile(vod) && playsHere(vod) && !vod.audio_only))
    void ownPlayer.ask().then((own) => {
      if (own && !destroyed) activate(from, false);
    });
  $effect(() => {
    if (at === handled) return;
    handled = at;
    if (!at) return;
    const { time, play } = at;
    collapsed = false;
    untrack(() => go(time, play));
  });

  cuts.open(untrack(() => vod.id));
  clips.open(
    untrack(() => vod.id),
    untrack(() => !playsFromFile(vod)),
  );

  /** Plays from `time` (a clip's play button), starting the player if it isn't yet. */
  function playFrom(time: number) {
    collapsed = false;
    go(time, true);
  }

  // Its clips are cut from its file once that's here (or downloaded again,
  // once it's deleted).
  const fromSite = $derived(!playsFromFile(vod));
  $effect(() => {
    const site = fromSite;
    untrack(() => clips.open(vod.id, site));
  });

  // A VOD whose video has just been downloaded switches to the app's own
  // player, where it was and as it was (playing or not). Its video deleted,
  // it goes on in its site's only if it was playing: nothing of the site's
  // loads before Play.
  let here = untrack(() => playsHere(vod));
  $effect(() => {
    const now = playsHere(vod);
    // Still loading: looked at again once it's in (this reads `player`).
    if (active && !player) return;
    if (now === here) return;
    here = now;
    // Till the new player says: not as the one before it did.
    drawsCaptions = now;
    // Nothing left to show here: neither the bar nor the keys to leave full screen with.
    if (!canEmbed(vod)) fullscreen = false;
    if (!player) return;
    const time = player.time();
    const play = player.playing();
    stop(time);
    error = null;
    if (now || play) untrack(() => activate(time, play));
  });

  // A VOD played in the app's own player shows its sound and speed on the
  // bar from the moment it opens, though the player is made a moment
  // after (a file's as it opens; one played in the web view on the first
  // Play): what's set meanwhile is what it starts with. The volume and speed are
  // every player's (playerPrefs.svelte.ts); muted is kept till it's made
  // (and from one player to the next, as a download switches it). A
  // site's VOD shows its sound alone till Play makes its player (nothing
  // of the site's is loaded before), which then starts at it (embed.ts);
  // its speed, where it has one, is its player's.
  let firstMuted = $state(false);
  const first: BarControls = {
    volume: {
      get: () => prefs.volume() ?? 1,
      muted: () => firstMuted,
      set(volume) {
        prefs.setVolume(volume);
        firstMuted = volume === 0;
      },
      setMuted: (muted) => (firstMuted = muted),
    },
    rate: { get: () => prefs.speed() ?? 1, set: (rate) => prefs.setSpeed(rate) },
  };
  const firstSound: BarControls = { volume: first.volume };
  const controls = $derived(player ?? (playsHere(vod) ? first : canEmbed(vod) ? firstSound : null));

  // The transcript's lines as captions, for the captions button (greyed
  // till a part is transcribed) and, where the player doesn't draw them
  // over its picture (a site's own: embed.ts `drawsCaptions`), for the
  // strip under it. Read again as the VOD changes (captions.svelte.ts): a
  // stretch transcribed brings its captions.
  const watchingCaptions = captions.watch(untrack(() => vod.id));
  const cues = $derived(captions.of(vod.id));
  // Whether they've been read: until then, whether there are any is told
  // by what of the VOD is transcribed.
  const cuesRead = $derived(captions.read(vod.id));

  // What the controls show, read from the player every frame (playerReading.svelte.ts).
  const reading = new PlayerReading(start);
  // The sound and speed it'll start with, shown from the first paint, not
  // the first frame, which may come late (a busy machine, a window in the
  // back): till then the bar showed full volume and 1×.
  $effect.pre(() => {
    if (!player && controls) reading.readSound(controls);
  });
  // Whether the player draws the captions itself, over its picture: known
  // before it opens (and then read from it), so under a site's player the
  // strip's room is kept from the start, and nothing below moves on Play.
  let drawsCaptions = $state(untrack(() => playsHere(vod)));
  drawsOwnCaptions(untrack(() => vod)).then((draws) => !player && !destroyed && (drawsCaptions = draws));
  let playerDuration = $state(0);
  // Whether the player was asked to play and won't (`EmbeddedPlayer.refused`).
  let refused = $state(false);
  drivePlayer(reading, () => ({ kind: "vod", id: vod.id }), {
    player: () => player,
    // Before there's a player, the sound and speed it'll start with.
    idle: () => controls && reading.readSound(controls),
    each(p) {
      playerDuration = p.duration?.() ?? 0;
      drawsCaptions = p.drawsCaptions?.() ?? false;
      refused = p.refused?.() ?? false;
      if (p.soundOnly?.()) detected = true;
    },
  });
  // A site's player that won't start on the app's Play (Twitch's, for
  // reasons of its own: startWatch.ts) starts only on its own Play: a toast
  // asks for that till it plays, at the window's bottom, below the bar and
  // never over their player. Gone with this VOD (onDestroy) or its player
  // (a download switching it).
  let refusedToast: number | null = null;
  $effect(() => {
    if (!player) refused = false;
  });
  $effect(() => {
    if (refused) refusedToast = toast.stay(`Press Play in ${site}'s player to start it.`);
    else if (refusedToast !== null) {
      toast.drop(refusedToast);
      refusedToast = null;
    }
  });
  // The caption in the strip under a site's player (never over it); the
  // strip, empty, before the player opens. Kept from the first frame for a
  // VOD with a transcript, before its captions are read: shown only once
  // they were, it pushed everything below down a moment after opening.
  const hasCues = $derived(cuesRead ? cues.length > 0 : vod.transcribed !== "none");
  const stripShown = $derived(!drawsCaptions && prefs.captions && hasCues);
  const stripCue = $derived(stripShown ? (player ? (cueAt(cues, reading.now)?.text ?? "") : "") : null);
  // Ours in the strip, a site's own captions in its player go off (embed.ts):
  // captions show once. Only once ours are read and there are some: the strip
  // kept on a guess before that, theirs went off for a transcript with no
  // cues, and none showed anywhere.
  $effect(() => player?.stripCaptions?.(stripShown && cuesRead));
  const now = $derived(reading.now);
  // The chapter playing, named in the header where there's room for it.
  const chapterNow = $derived(cuts.isOf({ kind: "vod", id: vod.id }) ? cuts.chapterAt(now) : undefined);
  // (Asked to play and still loading, it plays, as far as the bar is concerned.)
  const playing = $derived(player ? reading.playing : !!pending?.play);
  const fps = $derived(reading.fps);
  // The VOD's length as the site said, or as the player found when the site didn't say.
  const duration = $derived(vod.duration || playerDuration);
  // How long its timeline is, for what selects all of it (Ctrl+A: bulk.ts).
  $effect(() => {
    if (cuts.isOf({ kind: "vod", id: vod.id })) cuts.length = duration;
  });

  /** Moves the playhead, starting the player there (paused) if it isn't yet. */
  const seekTo = (time: number) => go(time, false);

  function togglePlay() {
    if (player) player.togglePlay();
    else if (pending) pending = { ...pending, play: !pending.play };
    else activate(from);
  }
  const pause = () => (player ? player.playing() : pending?.play) && togglePlay();

  // What a pill hovered in the clip bar (ClipStrip.svelte) is of this VOD: a
  // clip's stretch, or what an edit plays of it; or, with neither, what the
  // edit whose source link led here plays of it.
  const editRanges = $derived.by(() => {
    if (clips.hovered) return [clips.hovered];
    const lit = edits.lit?.vodId === vod.id ? edits.lit.editId : null;
    const id = edits.hovered ?? lit;
    return id === null ? [] : (edits.list.find((e) => e.id === id)?.ranges.filter((r) => r.vod_id === vod.id) ?? []);
  });

  // Clip (C): the stretch the playhead is in becomes a clip, a pill in the clip
  // bar. Hovering the button lights the stretch up on the timeline.
  let clipButton = $state<HTMLElement>();
  /** The header's name of the VOD: always there, where the button isn't. */
  let heading = $state<HTMLElement>();
  let clipHover = $state(false);
  const stretch = $derived(duration ? stretchAt(now, duration) : undefined);

  /** A time to the hundredth of a second, for marks: 1:02:03.25. */
  const precise = (t: number) => formatFraction(t, 2);

  // The line beside the controls: a fact or two (the shortcuts list says how,
  // and the line is kept for what's to come). ≈ marks times a site's player
  // can only show roughly: not where the picture is the app's, a file's or
  // one under a site's player, which is also where captions are drawn over it.
  const context = $derived.by(() => {
    const approx = playsHere(vod) || drawsCaptions ? "" : "≈ ";
    const span = (a: number, b: number) => `${approx}${formatTime(a)}–${formatTime(b)} (${formatTime(b - a)})`;
    const picked = cuts.selection;
    if (picked && cuts.selectedEdge) return `${approx}${precise(picked[cuts.selectedEdge])}`;
    if (picked) return span(picked.start, picked.end);
    const selected = cuts.all.find((m) => m.id === cuts.selected);
    if (selected) return `${approx}${precise(selected.start)}${selected.text ? ` · ${selected.text}` : ""}`;
    if (stretch && between) return span(stretch.start, stretch.end);
    return "";
  });
  // Whether the playhead's stretch lies between two cuts (not the VOD's start or end).
  const between = $derived(
    !!stretch &&
      cuts.list.some((m) => Math.abs(m.start - stretch.start) < 1e-6) &&
      cuts.list.some((m) => Math.abs(m.start - stretch.end) < 1e-6),
  );

  /** Split: cuts both ends of the selection, else cuts here (or takes away the cut here). */
  function split() {
    if (cuts.selection) cuts.cutSelection();
    // Selected only when paused: cuts placed while watching leave the keys to the playhead.
    else cuts.toggle(now, fps, !playing);
  }

  // The selection being clipped while its cuts are made: the selection is let
  // go at once, so Clip again meanwhile (C pressed twice) is that clip too,
  // not one of the stretch the playhead is in by the cuts there were before.
  let cutting: Promise<{ start: number; end: number } | null> | null = null;
  /** Clip: the stretches picked on the timeline, each a clip (bulk.ts); else
   *  the selection, else the stretch the playhead is in (with no cuts, the
   *  whole video), as a clip in the clip bar. */
  async function makeClip() {
    if (chosenSegments().length) return clipSegments();
    let range;
    if (cuts.selection) {
      const cut = (cutting = cuts.cutSelection());
      try {
        range = await cut;
      } finally {
        if (cutting === cut) cutting = null;
      }
    } else range = cutting ? await cutting : stretch;
    if (range) await exportStretch(range.start, range.end);
  }
  const canClip = $derived(!!cuts.selection || !!stretch || chosenSegments().length > 0);

  // Transcribe: T, or the first entry of the captions button's menu, which
  // that button right-clicked, or pressed and held, opens (hold.svelte.ts):
  // the selection, or the stretches picked between cuts; else the whole VOD,
  // or what of it isn't transcribed yet (stretches.ts `transcribeRest`), or
  // all of it again once all of it is, after asking (as the library row's
  // Transcribe again: it replaces it all), unless some of it is being
  // transcribed again already (`again`).
  // The menu's other entries are how much from the playhead
  // (TranscribeFrom.svelte). Hovering an entry lights up on the timeline what
  // it would transcribe, as hovering Clip does. The bar had a Transcribe
  // button of its own till 0.7.2; it was seldom used, so it went for a
  // simpler bar, at the cost of a right-click for the few who want it.
  let transcribeFrom = $state(0);
  const transcribeHold = new Hold(
    "[data-choice]",
    (item) => item.click(),
    // Where the menu was opened: the stretch starts there, though the video plays on.
    () => {
      transcribeFrom = now;
      transcribeHover = null;
      readUntranscribed();
    },
  );
  let transcribeError = $state<string | null>(null);
  // The menu's entry hovered: "lead" for the first (TranscribeFrom.svelte), else a from-here choice's key.
  let transcribeHover = $state<string | null>(null);
  // The parts not transcribed nor asked for yet: read as the menu opens, for the rest to light up.
  let untranscribed = $state.raw<{ start: number; end: number }[]>([]);
  // Read for none transcribed too: the whole VOD asked for already (T pressed
  // once) leaves nothing to light, as nothing's left to ask.
  function readUntranscribed() {
    if (vod.transcribed === "all") return;
    const id = vod.id;
    api.transcriptStretches(id).then(
      (s) => {
        if (id !== vod.id) return;
        const end = vod.duration ?? duration;
        untranscribed = gaps(s, vod.duration)
          .filter((g) => !g.request)
          .map((g) => ({ start: g.start, end: g.end ?? end }));
      },
      (e) => console.error("stretches", e),
    );
  }
  // What's selected to transcribe: the selection (I and O), else the
  // stretches picked between cuts (bulk.ts), each asked for in turn.
  const chosenRanges = $derived.by(() => {
    if (cuts.selection) return [cuts.selection];
    return chosenSegments().map((s) => ({ start: s.start, end: s.end }));
  });
  const transcribes = $derived.by(() => {
    if (chosenRanges.length) return chosenRanges;
    if (vod.transcribed !== "all") return untranscribed;
    return duration ? [{ start: 0, end: duration }] : [];
  });
  // The entry under the pointer while the button's held: lit as one hovered is.
  const heldOver = $derived(transcribeHold.pointed?.dataset.choice ?? null);
  const transcribeLit = $derived.by(() => {
    const key = transcribeHold.open ? (heldOver ?? transcribeHover) : null;
    if (key === null) return [];
    if (key === "lead") return transcribes;
    const choice = transcribeChoices(transcribeFrom, vod.duration).find((c) => c.key === key);
    if (!choice) return [];
    const { start, end } = transcribeStretchOf(choice, transcribeFrom, vod.duration);
    const to = end ?? vod.duration ?? duration;
    return to > start ? [{ start, end: to }] : [];
  });
  // On the timeline, while Clip or an entry of the Transcribe menu is hovered: what it would act on.
  const lit = $derived.by(() => {
    if (clipHover && canClip && !chosenSegments().length) {
      const range = cuts.selection ?? stretch;
      return range ? [range] : [];
    }
    return transcribeLit;
  });
  // Whether the app takes all of it again now (vods.rs `retranscribe_vod`): with nothing of it asked for.
  const again = $derived(["done", "error", "none"].includes(vod.status));
  const transcribeLead = $derived(
    chosenRanges.length
      ? {
          label: "Transcribe selection",
          title: "Transcribe the selection, replacing any lines there",
        }
      : vod.transcribed === "some"
        ? { label: "Transcribe the rest", title: "Transcribe what isn't transcribed yet" }
        : vod.transcribed === "all"
          ? again
            ? { label: "Transcribe again…", title: "Transcribe the whole VOD again, replacing its transcript" }
            : undefined
          : { label: "Transcribe VOD", title: "Transcribe the whole VOD" },
  );
  async function transcribe() {
    transcribeError = null;
    // As it is now: picking may change while the requests go, or while it's asked what to download.
    const ranges = chosenRanges;
    const { id } = vod;
    const now = vod;
    try {
      if (ranges.length)
        await speechModel.whenReady(async () => {
          for (const r of ranges) await api.transcribeStretch(id, r.start, r.end);
        });
      // The rest: of a VOD with none transcribed, all of it, unless that's
      // asked for already (pressed again while it waits).
      else if (now.transcribed !== "all") await speechModel.whenReady(() => transcribeRest(now, api));
      else if (!again) transcribeError = "Only finished VODs can be transcribed again.";
      else if (
        await ask(
          `Transcribe “${vod.title}” again? Its current transcript will be replaced, and the audio may need to download again.`,
          "Transcribe again",
        )
      )
        await speechModel.whenReady(() => api.retranscribeVod(id));
    } catch (e) {
      transcribeError = String(e);
    }
  }

  // Clip dragged rather than clicked: the lit-up stretch carried, as a clip's
  // pill is (dragout.ts carry), or each one picked (bulk.ts), with no key held: onto an edit or the clip
  // bar, or past the window's edge into another app. Pressed and let go in
  // place, it's a click; the let-go of a drag landing on the button again
  // isn't one (pressToDrag).
  function onClipDrag(e: PointerEvent) {
    const from = clipButton?.getBoundingClientRect() ?? new DOMRect(e.clientX, e.clientY);
    if (chosenSegments().length) {
      clipHover = false;
      void carryChosen(from, e.clientX, e.clientY);
      return;
    }
    const picked = cuts.selection;
    const range = picked ? { start: frameStart(picked.start, fps), end: frameStart(picked.end, fps) } : stretch;
    if (!range || range.end <= range.start) return;
    clipHover = false;
    carry({
      vod,
      start: range.start,
      end: range.end,
      ownPlayer: playsFromFile(vod),
      from,
      x: e.clientX,
      y: e.clientY,
    });
  }

  // Full screen (the panel's, PlayerPanel.svelte): the player shown.
  let fullscreen = $state(false);
  function setFullscreen(on: boolean) {
    fullscreen = on;
    if (on) collapsed = false;
  }

  onDestroy(() => {
    destroyed = true;
    clearTimeout(copiedTimer);
    watchingCaptions();
    player?.destroy();
    if (refusedToast !== null) toast.drop(refusedToast);
    // The note asks about this VOD's clip.
    clips.answer(false);
  });

  // Keyboard control for whichever player is open. Keys pressed while the
  // player's own iframe has focus go to that player instead. Which key does
  // what is the map's (keys.svelte.ts); Escape is always Escape.
  function onKey(e: KeyboardEvent) {
    if (!forPlayer(e) || !canEmbed(vod) || !keysForApp()) return;
    // B cuts, as in video editors (also with Ctrl, or ⌘ on a Mac), C
    // makes a clip (bare: Ctrl+C is copy), and T transcribes, as the
    // captions button's menu first offers.
    const cut = is(e, "cut.here");
    const clip = is(e, "clip.make");
    if (cut || clip || is(e, "transcribe.here")) {
      // Held down, it's one press.
      if (e.repeat) return e.preventDefault();
      collapsed = false;
      if (cut) split();
      else if (clip) makeClip();
      else transcribe();
      e.preventDefault();
      return;
    }
    // I and O put the selection's in and out points at the playhead, as in
    // video editors; with none, I or O begins one.
    const end = is(e, "selection.in") ? "i" : is(e, "selection.out") ? "o" : null;
    if (end) {
      cuts.inOut(
        end,
        frameStart(now, fps),
        cuts.list.map((m) => m.start),
        duration,
      );
      e.preventDefault();
      return;
    }
    // Shift with a letter is the player's own: captions (C) and mute (M).
    if (is(e, "captions.toggle") || is(e, "mute.toggle")) {
      if (e.repeat) return e.preventDefault();
      if (is(e, "captions.toggle")) prefs.toggleCaptions();
      else toggleMute(controls);
      e.preventDefault();
      return;
    }
    // M marks a highlight here (a marker, as in video editors), N starts a
    // chapter, each with its title to write.
    const highlight = is(e, "mark.highlight");
    if (highlight || is(e, "mark.chapter")) {
      if (!e.repeat) cuts.add(highlight ? "highlight" : "chapter", now, fps);
      collapsed = false;
      e.preventDefault();
      return;
    }
    // The selected mark (or the selection's edge): renamed, moved, taken away.
    if (markKey(e, { fps, length: duration, now, pause, seekTo })) {
      e.preventDefault();
      return;
    }
    // The clips picked in the clip bar go (a VOD's stretches picked aren't
    // removable: they're splits).
    if (is(e, "clips.remove") && chosenClips().length) {
      if (!e.repeat) void removeChosenClips();
      e.preventDefault();
      return;
    }
    const p = player;
    // No player, nor one loading (not played yet, or it failed): only Play,
    // which starts it, and full screen are for us; the arrows keep their
    // usual meaning (scrolling).
    if (!p && !pending && !is(e, "play.toggle") && !is(e, "fullscreen.toggle") && !(isEscape(e) && fullscreen)) return;
    const done = transportKey(
      e,
      {
        togglePlay,
        // As every other move of the playhead: the time shown goes there at once.
        seekBy: (s) => seekTo(Math.max(0, (p?.time() ?? pending?.time ?? 0) + s)),
        step: p?.step && ((n) => p.step!(n)),
        fullscreen,
        setFullscreen,
      },
      is,
    );
    // preventDefault also stops Space from clicking a focused button, such
    // as the search result that was just clicked.
    if (done) e.preventDefault();
  }
</script>

<svelte:window onkeydown={onKey} />

<PlayerPanel
  bind:fullscreen
  shortcuts={vodShortcuts(framed, os, legendBindings)}
  controls={canEmbed(vod) && !hidden ? vodControls : undefined}
  {stage}
  {below}
>
  {#snippet head()}
    <div class="info" bind:this={heading}>
      <strong title={vod.title}>{vod.title}</strong>
      <span class="meta muted">
        <span class="platform {vod.platform}">{site}</span>
        {#if vod.channel}<span class="sep">·</span><button
            type="button"
            class="channel"
            onclick={(e) => showCard(e, channelCard(vod))}><ChannelDisc {vod} size={16} />{vod.channel}</button
          >{/if}
        {#if vod.duration}<span class="sep">·</span>{formatTime(vod.duration)}{/if}
      </span>
      {#if chapterNow?.text}
        <span class="chapter-now" title="Chapter: {chapterNow.text}"
          >{#if chapterNow.icon}<span class="icon" aria-hidden="true">{chapterNow.icon}</span
            >{/if}{chapterNow.text}</span
        >
      {/if}
      <!-- Where the playhead is, once it has left the start. -->
      {#if now > 0 && isLocal}
        <span class="stamp"><span class="time">{formatTime(now)}</span></span>
      {:else if now > 0}
        <button
          class="stamp"
          class:copied={copied === "ok"}
          class:failed={copied === "failed"}
          onclick={copyLink}
          title={copyLinkTitle(vod)}
        >
          <span class="time">{formatTime(now)}</span>
          <Icon name={copied === "ok" ? "check" : copied === "failed" ? "error" : "copy"} size={12} />
          {#if copied}<span class="copied-text">{copied === "ok" ? "Copied" : "Couldn't copy"}</span>{/if}
        </button>
      {/if}
    </div>
  {/snippet}
  {#snippet headEnd()}
    <!-- Its file's folder, or its page on its site, at the playhead (actions.ts, as its row's menu has them):
         the page as a link, so it can be dragged to a browser or a chat; the folder's button drags out the
         file, once the whole video is here. -->
    {#each actionsFor( { kind: "vod", vod, at: now } ).filter((a) => a.id === "folder" || a.id === "open") as action (action.id)}
      {#if action.href}
        <a class="open" href={action.href} onclick={(e) => (e.preventDefault(), action.run())}>
          {action.label}
          <Icon name="external" size={12} />
        </a>
      {:else}
        <button
          class="link open"
          class:out={outgoing}
          use:pressToDrag={vodOut(outgoing)}
          onclick={action.run}
          title={outgoing ? "Or drag the video from here into an editor or a folder" : undefined}>{action.label}</button
        >
      {/if}
    {/each}
    <!-- Hidden, the bar goes with the picture, so what brings them back is here
         (its other half is in the bar, PlayerBar.svelte's `hide`). -->
    {#if canEmbed(vod) && (!shortMode.on || swap) && hidden}
      <button
        class="icon collapse"
        onclick={toggleHidden}
        aria-expanded="false"
        aria-label={toggleLabel}
        title={toggleLabel}
      >
        <Icon name="player-show" size={16} />
      </button>
    {/if}
  {/snippet}
</PlayerPanel>

<!-- Up whenever a clip waits for its answer, as no other is made meanwhile
     (clips.svelte.ts `make`): one can be asked for with no Clip button to show
     it at, by a highlight pulled out of the window with the player hidden. -->
<Popover
  bind:open={() => !!clips.asking, (open) => !open && clips.answer(false)}
  anchor={clipButton ?? heading}
  label="Before downloading a clip"
  width={340}
  asks
>
  <PermissionNote action="Download clip" onanswer={(download, hide) => clips.answer(download, hide)} />
</Popover>

{#snippet stage()}
  {#if canEmbed(vod)}
    <div class="stage" class:collapsed={hidden} class:audio={audioOnly}>
      <div class="frame" class:audio={audioOnly} class:own={active && playsHere(vod)}>
        {#if active}
          <div class="host" bind:this={host}></div>
        {:else if audioOnly}
          <button
            class="poster bar"
            onclick={togglePlay}
            aria-label="Play {vod.title}"
            disabled={!!pending?.play}
            {...playOff}
          >
            <Icon name={pending?.play ? "download" : "play"} size={16} /> Play from {formatTime(from)}
          </button>
        {:else}
          <button
            class="poster"
            onclick={togglePlay}
            aria-label="Play {vod.title}"
            disabled={!!pending?.play}
            {...playOff}
          >
            {#if vod.thumb}<Thumb name={vod.thumb} />{/if}
            <span class="play"><Icon name={pending?.play ? "download" : "play"} size={26} /></span>
          </button>
        {/if}
      </div>
    </div>
    {#if stripCue !== null && !hidden}
      <!-- A site's player can't be drawn over: its captions show under it,
           a line kept for them (so nothing below moves as they change). -->
      <p class="caption-strip" aria-live="off">{stripCue}</p>
    {/if}
  {:else if download}
    <div class="stage">
      <div class="frame">
        <button
          class="poster"
          bind:this={playButton}
          onclick={playByDownloading}
          aria-label="Play {vod.title}"
          disabled={downloading !== undefined}
        >
          {#if vod.thumb}<Thumb name={vod.thumb} />{/if}
          <span class="play"><Icon name={downloading !== undefined ? "download" : "play"} size={26} /></span>
        </button>
      </div>
    </div>
    <Popover bind:open={askingDownload} anchor={playButton} label="Before downloading the video" width={340} asks>
      <PermissionNote action="Download video" onanswer={answerDownload}>
        <p class="muted">
          {site} has no player VODscribe can show. The video plays here as it downloads, and stays until you delete it.
        </p>
      </PermissionNote>
    </Popover>
  {/if}
{/snippet}

{#snippet transcribeMenu(anchor: HTMLElement | undefined)}
  <TranscribeFrom
    bind:open={transcribeHold.open}
    {anchor}
    {vod}
    from={transcribeFrom}
    above
    lead={transcribeLead && { ...transcribeLead, key: labelOf("transcribe.here"), run: transcribe }}
    pointed={heldOver}
    onhover={(key) => (transcribeHover = key)}
    onerror={(e) => (transcribeError = e)}
  />
{/snippet}

{#snippet vodControls()}
  {#if duration}
    <Scrubber
      {vod}
      memo={{ kind: "vod", id: vod.id }}
      {duration}
      time={now}
      shown={reading.shown}
      {fps}
      highlight={lit}
      ranges={editRanges}
      current={between ? stretch : null}
      ownPlayer={playsFromFile(vod)}
      pending={notIn}
      onpause={pause}
      onseek={seekTo}
    />
  {/if}
  <PlayerBar
    player={controls}
    {playing}
    now={reading.actual}
    {duration}
    volume={reading.volume}
    muted={reading.muted}
    rate={reading.rate}
    {fps}
    captionsAvailable={cues.length > 0}
    transcribed={vod.transcribed === "all"}
    captionsOn={prefs.captions}
    {fullscreen}
    canFullscreen
    ontoggleplay={togglePlay}
    onfullscreen={setFullscreen}
    hide={!shortMode.on || swap ? { label: toggleLabel, run: toggleHidden } : undefined}
    captions={DEMO
      ? undefined
      : { hold: transcribeHold, title: `Right-click to transcribe${keyHint("transcribe.here")}`, menu: transcribeMenu }}
  >
    {#snippet actions()}
      <button
        class="action split"
        class:picking={!!cuts.selection}
        onclick={split}
        title={cuts.selection
          ? `Cut both ends of the selection${keyHint("cut.here")}`
          : `Cut here, between this frame and the one before; each stretch between cuts can become a clip${keyHint("cut.here")}`}
      >
        <Icon name="scissors" size={14} /> Split {#if labelOf("cut.here")}<kbd>{labelOf("cut.here")}</kbd>{/if}
      </button>
      <button
        class="action clip"
        class:picking={!!cuts.selection}
        bind:this={clipButton}
        use:pressToDrag={{ press: () => canClip, start: onClipDrag }}
        onclick={makeClip}
        onmouseenter={() => (clipHover = true)}
        onmouseleave={() => (clipHover = false)}
        disabled={!canClip}
        {...demoOff(
          "The web demo can't make clips. In the app, this cuts the lit-up stretch into a video file of its own.",
        )}
        title="Clip the lit-up stretch (or each one selected), to the clip bar{keyHint(
          'clip.make',
        )}: with no cuts, the whole video. Or drag it: onto an edit, or straight into your video editor."
      >
        <Icon name="film" size={14} /> Clip {#if labelOf("clip.make")}<kbd>{labelOf("clip.make")}</kbd>{/if}
      </button>
      {#if transcribeError}
        <span class="context error-text" role="alert" title={transcribeError}>{transcribeError}</span>
      {:else}
        <span class="context muted" title={context}>{context}</span>
      {/if}
    {/snippet}
  </PlayerBar>
{/snippet}

{#snippet below()}
  {#if canEmbed(vod)}
    <!-- Streamed, the timeline says how far it's in (`notIn`). -->
    {#if getting}
      <p class="muted note">{getting}.</p>
    {:else if download && downloading !== undefined && videoDownloads.playsOnceIn.has(vod.id)}
      <p class="muted note">Downloading the video, {Math.round(downloading * 100)}%. It plays once it's in.</p>
    {/if}
    {#if !hidden && (clips.shown.length || clips.carryingAny || edits.forVod(vod.id).length || snippets.size)}
      <ClipStrip {vod} ownPlayer={playsFromFile(vod)} onplay={playFrom} />
    {/if}
    {#if error}
      <p class="error-text note" role="alert">
        {error}
        {#if isLocal}
          <button class="link" onclick={() => api.openFile(vod.id).catch((e) => (error = String(e)))}
            >Open it in your video player</button
          >
        {:else if vod.media && isUnplayable(error)}
          {playbackHint()} Meanwhile, use “Open on {site}”.
        {/if}
      </p>
    {/if}
  {:else}
    <!-- Its site has no player the app can show, so its video is downloaded to
         play (`keepsVideo`). One short line: the note before downloading says
         why, and “Open on …” is in the header. -->
    <p class="muted note">
      {#if downloading !== undefined || (keepsVideo(vod) && vod.status === "downloading")}
        Downloading the video{downloading ? `, ${Math.round(downloading * 100)}%` : ""}. It plays once it's in.
      {:else if downloadError}
        <span class="error-text" role="alert">Couldn't download the video: {downloadError}</span> Press Play to try again.
      {:else}
        Press Play to download the video and watch it here.
      {/if}
    </p>
  {/if}
{/snippet}

<style>
  /* Full screen: the picture as large as fits (PlayerPanel.svelte). */
  :global(.fullscreen) .stage {
    display: flex;
  }

  :global(.fullscreen) .frame {
    flex: 1;
    width: 100%;
    max-height: none;
    aspect-ratio: auto;
  }

  .split :global(svg) {
    color: var(--cut);
  }

  /* A selection (made on the timeline or in the transcript) waits to be cut
     or clipped: Split and Clip take its color. (:not(:disabled) to win
     over the bar's own style for its buttons.) */
  .split.picking:not(:disabled),
  .clip.picking:not(:disabled) {
    color: var(--pick);
    background: color-mix(in srgb, var(--pick) 14%, transparent);
  }

  .split.picking :global(svg),
  .clip.picking :global(svg) {
    color: var(--pick);
  }

  .clip :global(svg) {
    color: var(--accent);
  }

  .info {
    flex: 1;
    min-width: 0;
    display: flex;
    gap: 10px;
    align-items: baseline;
  }

  .info strong {
    min-width: 0;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .meta {
    flex: none;
    font-size: 12px;
    white-space: nowrap;
  }

  /* The channel's picture and name, opening the streamer's card: as the text beside it reads. */
  .meta .channel {
    display: inline;
    padding: 0;
    border: none;
    background: none;
    font-size: inherit;
    cursor: pointer;
  }

  .meta .channel:hover {
    color: var(--text);
    text-decoration: underline;
  }

  /* A phone (the website's VOD page): the title over its details, and the
     actions without their keys, which a phone hasn't got. */
  @media (max-width: 560px) {
    .info {
      flex-wrap: wrap;
      row-gap: 2px;
    }

    .info strong {
      flex-basis: 100%;
    }

    .action kbd {
      display: none;
    }
  }

  /* The chapter playing: the first to give way when the header is narrow. */
  .chapter-now {
    flex: 0 4 auto;
    min-width: 0;
    font-size: 12px;
    color: var(--chapter);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .chapter-now .icon {
    margin-right: 4px;
    font-family: "Apple Color Emoji", "Segoe UI Emoji", "Noto Color Emoji", sans-serif;
  }

  .stamp {
    flex: none;
    gap: 4px;
    height: 22px;
    padding: 0 6px;
    border: none;
    background: none;
    color: var(--muted);
    font-size: 12px;
    border-radius: var(--radius-sm);
  }

  .stamp:hover:not(:disabled) {
    background: var(--surface-2);
    color: var(--text);
  }

  .stamp.copied {
    color: var(--ok);
  }

  .stamp.failed {
    color: var(--danger);
  }

  .open {
    display: inline-flex;
    align-items: center;
    gap: 4px;
  }

  .open.out {
    cursor: grab;
  }

  /* As button.link (app.css), for the site's page. */
  a.open {
    color: var(--muted);
    font-size: 12px;
    text-decoration: none;
    border-radius: 3px;
  }

  a.open:hover {
    color: var(--text);
    text-decoration: underline;
  }

  .stage {
    background: var(--stage);
  }

  /* Short mode, the player alone in the column (App.svelte): the picture as
     large as fits, as in full screen. */
  :global(.alone) .stage {
    display: flex;
    flex: 1;
    min-height: 0;
  }

  :global(.alone) .frame {
    flex: 1;
    width: 100%;
    max-height: none;
    aspect-ratio: auto;
  }

  /* Hidden, not unmounted: the player keeps its state and keeps playing. */
  .stage.collapsed {
    display: none;
  }

  .frame {
    aspect-ratio: 16 / 9;
    /* The website's demo, a window within a page, sets a smaller share of its own height. */
    max-height: var(--player-max-height, 44vh);
    margin: 0 auto;
  }

  /* The app's own player sizes its picture itself (LocalPlayer.svelte). */
  .frame.own {
    aspect-ratio: auto;
    max-height: none;
  }

  .host {
    width: 100%;
    height: 100%;
  }

  /* A site's player gets a layer of its own. In the flow, a frame whose
     height has a fraction can round a pixel into the controls under it,
     which paint over that row (their container query makes them a stacking
     context); Twitch then counts its player as covered and won't autoplay
     ("style visibility"), seen in a Windows web view 781 px tall. */
  .frame:not(.own) .host {
    position: relative;
    isolation: isolate;
  }

  /* Audio alone: the controls in the panel's own colors, at their own height,
     rather than floating on a video's black stage. */
  .stage.audio {
    background: var(--surface);
    padding: 0 16px 8px;
  }

  .frame.audio {
    aspect-ratio: auto;
    height: auto;
    max-height: none;
  }

  .frame.audio .host {
    height: auto;
  }

  /* Audio alone, full screen: black, its captions large in the middle (LocalPlayer.svelte). */
  :global(.fullscreen) .stage.audio {
    background: #000;
    padding: 0;
  }

  :global(.fullscreen) .frame.audio .host {
    height: 100%;
  }

  .poster.bar {
    height: 40px;
    border-radius: var(--radius);
    align-items: center;
    justify-content: center;
    gap: 8px;
    background: var(--surface-2);
    color: var(--text);
    font-size: 13px;
  }

  .poster.bar:hover {
    background: var(--accent);
    color: var(--accent-text);
  }

  .poster {
    position: relative;
    display: flex;
    width: 100%;
    height: 100%;
    padding: 0;
    border: none;
    border-radius: 0;
    background: #000;
    overflow: hidden;
  }

  .poster :global(img) {
    opacity: 0.85;
    transition: opacity 0.15s;
  }

  .poster:hover :global(img) {
    opacity: 1;
  }

  .play {
    position: relative;
    z-index: 1;
    margin: auto;
    width: 64px;
    height: 64px;
    border-radius: 50%;
    display: flex;
    align-items: center;
    justify-content: center;
    padding-left: 4px;
    background: rgb(0 0 0 / 0.6);
    color: #fff;
    transition:
      transform 0.15s,
      background 0.15s;
  }

  .poster:hover .play {
    transform: scale(1.06);
    background: var(--accent);
  }

  .note {
    margin: 0;
    padding: 0 16px 12px;
  }

  /* Two lines' room, the longest cut short: on the stage's dark, as the
     captions over the app's own picture are. */
  .caption-strip {
    display: -webkit-box;
    -webkit-box-orient: vertical;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    overflow: hidden;
    box-sizing: content-box;
    height: calc(2 * 1.35em);
    margin: 0;
    padding: 6px 16px;
    background: var(--stage);
    color: var(--stage-text);
    font-size: 14px;
    line-height: 1.35;
    text-align: center;
  }

  :global(.fullscreen) .caption-strip {
    font-size: 22px;
  }

  @media (prefers-reduced-motion: reduce) {
    .play {
      transition: background 0.15s;
    }
  }
</style>
