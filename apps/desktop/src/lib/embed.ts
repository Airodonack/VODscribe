// Controllers for the platforms' players. YouTube and Twitch run in sandboxed
// iframes on their own origins and are driven over postMessage, using the same
// messages their embed scripts send, so no third-party script runs in the app's
// window (where it could reach the app's commands). They still give a real
// seek(), so jumping between timestamps doesn't reload the player.
//
// In a build with the embed-takeover feature (off in releases: the sites'
// terms forbid it), where the app's own player can draw, a YouTube or Twitch
// VOD's picture is the app's, under their player (bridge): their player stays
// on top, with its controls, ads and all, and what it fetches the app's
// player plays, frame-exact (embed_shim.js in their frame, embed.rs).
// Otherwise their player plays it alone, as served.

import { ownPlayer } from "./ownPlayer.svelte";
import { cueAt, elementSound, unplayable } from "./media";
import { landingSeeks } from "./mediaSeek";
import { OwnStatus } from "./ownStatus";
import { HeldMute } from "./heldMute";
import { HeldPlay } from "./heldPlay";
import { StartWatch } from "./startWatch";
import { Starting } from "./starting";
import { settling } from "./settle";
import { Clock } from "./playerClock";
import { mount, unmount } from "svelte";
import { invoke } from "@tauri-apps/api/core";
import Screen from "./Screen.svelte";
import { api, events, type Vod } from "./api";
import { captions } from "./captions.svelte";
import * as overlay from "./screenOverlay";
import { prefs } from "./playerPrefs.svelte";
import LocalPlayer from "./LocalPlayer.svelte";
import NativePlayer from "./NativePlayer.svelte";
import { isTwitchClip, keepsVideo, os, twitchId, twitchTime } from "./platform";
import { videoDownloads } from "./videos.svelte";

export interface EmbeddedPlayer {
  seek(seconds: number, play: boolean): void;
  /** Current position in seconds. */
  time(): number;
  /** Whether it's playing (or about to: buffering). */
  playing(): boolean;
  togglePlay(): void;
  /** Steps `frames` frames on (back, if negative), paused. Only where frames can be told apart. */
  step?(frames: number): void;
  /** How long it is, where the player knows (it can differ from what the site said). */
  duration?(): number;
  /** Its frame rate, where known exactly (the app's own player). */
  fps?(): number | null;
  /** Where the frame on screen is, where the player knows (the app's own;
   *  null: none shows). The playhead follows it; `time` may run ahead. */
  shown?(): number | null;
  /** When its last seek settled (performance.now()), null till then (the
   *  app's own player, also where it draws a site's picture:
   *  playerReading.svelte.ts); undefined where the player doesn't say. */
  settled?(): number | null | undefined;
  /** Its sound, where the app's controls set it (0..1): through a site's
   *  API where it has one, read back from its reports (its own controls may
   *  change it too). */
  volume?: { get(): number; muted(): boolean; set(volume: number): void; setMuted(muted: boolean): void };
  /** Its speed, where the app's controls set it (Twitch's API has none). */
  rate?: { get(): number; set(rate: number): void };
  /** Whether it was asked to play and won't (Twitch's, for reasons of its
   *  own: startWatch.ts): only a press on its own Play starts it. */
  refused?(): boolean;
  /** Whether it draws the transcript's captions itself, over its picture
   *  (the app's own player, or its picture under a site's). Where it
   *  doesn't, the player's panel shows them in a strip under the player,
   *  never over a site's (Player.svelte). */
  drawsCaptions?(): boolean;
  /** Told whether the app's captions show in the strip under it, where it
   *  has captions of its own to turn off meanwhile (YouTube's). */
  stripCaptions?(on: boolean): void;
  destroy(): void;
}

/** A frame for a site's player; `plain`, the script the app puts in every
 *  frame (embed_shim.js) leaves it alone: the site's player plays by itself. */
function sandboxedFrame(el: HTMLElement, src: string, plain = true): HTMLIFrameElement {
  const frame = document.createElement("iframe");
  if (plain) frame.name = PLAIN;
  // Scripts run on the player's own origin; it can't navigate the app or open windows.
  frame.setAttribute("sandbox", "allow-scripts allow-same-origin allow-presentation");
  frame.setAttribute("allow", "autoplay; fullscreen; encrypted-media; picture-in-picture");
  frame.setAttribute("allowfullscreen", "");
  frame.referrerPolicy = "strict-origin-when-cross-origin";
  // A block, not inline: an inline frame sits on a text line, whose descender
  // space pushes it past the bottom of its box.
  frame.style.cssText = "display: block; width: 100%; height: 100%; border: 0";
  frame.src = src;
  el.appendChild(frame);
  return frame;
}

/**
 * Listens for messages from `frame` (and only it), and resolves with `player`
 * once `onMessage` says one was its ready message, or after a timeout so
 * commands still go through if that never comes.
 */
function connect(
  frame: HTMLIFrameElement,
  origin: string,
  onMessage: (data: unknown) => boolean,
  player: (cleanup: () => void) => EmbeddedPlayer,
): Promise<EmbeddedPlayer> {
  return new Promise((resolve) => {
    let done = false;
    const finish = () => {
      if (done) return;
      done = true;
      clearTimeout(timeout);
      resolve(p);
    };
    const listener = (e: MessageEvent) => {
      if (e.source !== frame.contentWindow || e.origin !== origin) return;
      if (onMessage(e.data)) finish();
    };
    const timeout = setTimeout(finish, 10_000);
    window.addEventListener("message", listener);
    const p = player(() => {
      window.removeEventListener("message", listener);
      clearTimeout(timeout);
      frame.remove();
    });
  });
}

const YOUTUBE = "https://www.youtube-nocookie.com";

async function youtube(el: HTMLElement, vod: Vod, time: number, play: boolean): Promise<EmbeddedPlayer> {
  const ours = await bridgeable(vod);
  const params = new URLSearchParams({
    enablejsapi: "1",
    origin: location.origin,
    start: String(Math.floor(time)),
    autoplay: play ? "1" : "0",
    playsinline: "1",
    rel: "0",
    // The app's controls and timeline stand in for the player's own.
    controls: "0",
    disablekb: "1",
    fs: "0",
  });
  const embedUrl = () => `${YOUTUBE}/embed/${encodeURIComponent(vod.platform_id)}?${params}`;
  const frame = sandboxedFrame(el, embedUrl(), !ours);
  frame.title = "YouTube player";
  // Their plain player (fallen back, or never ours): its own captions and all.
  let plain = !ours;
  const bridged = ours
    ? bridge(
        el,
        frame,
        YOUTUBE,
        vod,
        time,
        (at, playing) => {
          plain = true;
          // The reloaded player loads its captions module again.
          captionsLoaded = captionsOff = false;
          params.set("start", String(Math.floor(at)));
          params.set("autoplay", playing ? "1" : "0");
          reloadPlain(frame, embedUrl());
          listening();
        },
        (at) => command("seekTo", [at, true]),
      )
    : null;
  const clock = new Clock(time, play, { waitsForPlayer: true });
  const starting = new Starting(play);
  // Its sound as last set in any player, till it says (`remembered`).
  const sound = { volume: prefs.volume() ?? 1, muted: false, rate: 1 };
  const post = (message: object) =>
    frame.contentWindow?.postMessage(JSON.stringify({ ...message, id: 1, channel: "widget" }), YOUTUBE);
  const command = (func: string, args: unknown[] = []) => post({ event: "command", func, args });
  // The player only reports to a page that has said it's listening, which is
  // heard only once its frame has loaded: said till it answers, however long
  // that takes.
  let saying: ReturnType<typeof setInterval> | undefined;
  const listening = () => {
    clearInterval(saying);
    saying = setInterval(() => post({ event: "listening" }), 250);
  };
  listening();
  // Whether it's to play: as last asked, or as it was last seen (playing,
  // paused, at its end). What it says as it loads or buffers is neither.
  let plays = play;
  const pause = () => {
    plays = false;
    command("pauseVideo");
  };
  // Whether their captions module has loaded, and whether it was turned
  // off since (or since ours last came on).
  let captionsLoaded = false;
  let captionsOff = false;
  // Whether ours show in the strip under their plain player (Player.svelte).
  let inStrip = false;
  const theirsOff = () => {
    if (captionsOff || !captionsLoaded) return;
    captionsOff = true;
    command("setOption", ["captions", "track", {}]);
    command("unloadModule", ["captions"]);
  };

  return connect(
    frame,
    YOUTUBE,
    (raw) => {
      let data: {
        event?: string;
        info?: {
          currentTime?: number;
          playerState?: number;
          volume?: number;
          muted?: boolean;
          playbackRate?: number;
          namespaces?: string[];
        };
      };
      try {
        data = typeof raw === "string" ? JSON.parse(raw) : (raw as typeof data);
      } catch {
        return false;
      }
      // State 1 is "playing", 3 is "buffering" (moving soon, not yet), 2 is
      // paused, 0 at its end.
      const state = data.info?.playerState;
      const moving = typeof state === "number" ? state === 1 : undefined;
      if (state === 1) plays = true;
      else if (state === 2 || state === 0) {
        plays = false;
        starting.stopped();
      }
      const playing = typeof state === "number" ? [1, 3].includes(state) : undefined;
      heard(clock, starting, pause, data.info?.currentTime, moving, playing);
      if (typeof data.info?.volume === "number") sound.volume = data.info.volume / 100;
      if (typeof data.info?.muted === "boolean") sound.muted = data.info.muted;
      if (typeof data.info?.playbackRate === "number") {
        sound.rate = data.info.playbackRate;
        clock.setSpeed(sound.rate);
      }
      // Its sound as it changes (its volume and muted, read above), and
      // their ads: told to us once we ask (addEventListener through their API).
      if (data.event === "onReady") {
        command("addEventListener", ["onVolumeChange"]);
        remembered((volume) => command("setVolume", [Math.round(volume * 100)]));
      }
      if (data.event === "onReady" && bridged) {
        command("addEventListener", ["onAdStart"]);
        command("addEventListener", ["onAdEnd"]);
      }
      if (data.event === "onAdStart") bridged?.adStarted();
      if (data.event === "onAdEnd") bridged?.adEnded();
      // Where ours show, over our picture (bridge) or in the strip under
      // their plain player, theirs are turned off, through their player's
      // own API, once, when it says its captions module has loaded
      // (apiInfoDelivery naming it), so captions show once. Turned on again
      // in their player, they stay; with ours off, theirs are left alone.
      if (data.event === "apiInfoDelivery" && data.info?.namespaces?.includes("captions")) {
        captionsLoaded = true;
        if (!plain || inStrip) theirsOff();
      }
      const ready = data.event === "onReady" || data.event === "initialDelivery";
      if (ready) clearInterval(saying);
      return ready;
    },
    (cleanup) => ({
      ...clocked(
        clock,
        {
          seek: (seconds, play) => {
            bridged?.asked();
            starting.sought();
            command("seekTo", [seconds, true]);
            // Not played yet, or at its end, a seek starts it.
            if (!play && !plays) command("pauseVideo");
          },
          play: () => {
            plays = true;
            command("playVideo");
          },
          pause,
        },
        starting,
        bridged,
      ),
      volume: {
        get: () => sound.volume,
        muted: () => sound.muted,
        set(volume) {
          sound.volume = volume;
          prefs.setVolume(volume);
          command("setVolume", [Math.round(volume * 100)]);
          if (sound.muted && volume > 0) this.setMuted(false);
        },
        setMuted(muted) {
          sound.muted = muted;
          command(muted ? "mute" : "unMute");
        },
      },
      rate: {
        get: () => sound.rate,
        set(rate) {
          sound.rate = rate;
          clock.setSpeed(rate);
          command("setPlaybackRate", [rate]);
        },
      },
      drawsCaptions: () => bridged?.drawing() ?? false,
      stripCaptions(on) {
        if (on === inStrip) return;
        inStrip = on;
        // Ours on again: theirs, turned on meanwhile, go off again.
        if (!on) captionsOff = false;
        else if (plain) theirsOff();
      },
      destroy: () => {
        bridged?.stop();
        clearInterval(saying);
        cleanup();
      },
    }),
  );
}

/** Tells a site's player, once it takes commands, the volume last set in
 *  any player (or on the bar before it was made), if one was: it starts at
 *  its own, whatever the app's bar says. Through `tell` alone, so a muted
 *  start (their autoplay rule, or the bar's) stays muted. */
function remembered(tell: (volume: number) => void) {
  const volume = prefs.volume();
  if (volume !== null) tell(volume);
}

/** What a site's player reported, told to its clock: where it is (if it
 *  said), whether it's moving, and whether it's playing (buffering counts).
 *  One paused as it loaded that plays all the same is told to `pause` again. */
function heard(
  clock: Clock,
  starting: Starting,
  pause: () => void,
  at: unknown,
  moving: boolean | undefined,
  playing: boolean | undefined,
) {
  // The state first: a position said with a change of it is judged as after
  // the change (taken exactly, not as agreeing with where it ran to).
  if (playing !== undefined) {
    clock.playing = starting.heard(playing, !!moving);
    if (playing && !clock.playing) pause();
  }
  if (typeof at === "number") clock.heardAt(at, moving);
  else if (moving !== undefined) clock.heardMoving(moving);
}

/** What a site's player answers from its clock, given how to tell it to
 *  seek (`play`: to play there), play and pause (it says where it is only
 *  now and then), and whether it refuses to start: it's not playing then,
 *  though its Play may still stand (on a Mac it's sent late, heldPlay.ts).
 *  Where the app's player draws its picture (`bridged`), the
 *  frame shown and the frame rate are that player's, exactly; else as near
 *  as the site's reports say. */
function clocked(
  clock: Clock,
  tell: { seek(seconds: number, play: boolean): void; play(): void; pause(): void; refused?(): boolean },
  starting: Starting,
  bridged: ReturnType<typeof bridge> | null,
) {
  return {
    seek(seconds: number, play: boolean) {
      if (play) starting.ask(true);
      tell.seek(seconds, play);
      if (play) tell.play();
      // (Without `play` it goes on as it was: playing, if it did.)
      clock.asked(seconds, play || clock.playing);
    },
    time: () => clock.now(),
    shown: () => (bridged?.drawing() ? bridged.own.shown() : clock.shown()),
    fps: () => (bridged?.drawing() ? bridged.own.fps() : null),
    // Where the app's player draws the picture, the frame shown is its own
    // while the time is their player's clock, which may run a little ahead
    // of it after a seek and never come within a frame: the readout's hold
    // ends a moment after the app's player answered the seek, as for the
    // app's own player (playerReading.svelte.ts `holds`).
    settled: () => (bridged?.drawing() ? bridged.settled() : undefined),
    playing() {
      const refused = tell.refused?.() ?? false;
      if (refused) starting.stopped();
      if (refused || starting.lapsed()) clock.playing = false;
      return clock.playing;
    },
    togglePlay() {
      starting.ask(!clock.playing);
      if (clock.playing) tell.pause();
      else tell.play();
      clock.set(clock.now());
      clock.playing = !clock.playing;
    },
  };
}

const TWITCH = "https://player.twitch.tv";
// From Twitch's embed script (player.twitch.tv/js/embed/v1.js).
const TWITCH_PROXY = "twitch-embed-player-proxy";
const TWITCH_PAUSE = 2;
const TWITCH_PLAY = 3;
const TWITCH_SEEK = 4;
const TWITCH_SET_MUTED = 10;
const TWITCH_SET_VOLUME = 11;
/** How long after its last change of size Twitch's player, refusing to start
 *  on a Mac, is played again: by then it has seen it, and an edge being
 *  dragged is let go. */
const RESIZED_MS = 1000;

async function twitch(
  el: HTMLElement,
  vod: Vod,
  time: number,
  play: boolean,
  onerror?: (message: string | null) => void,
): Promise<EmbeddedPlayer> {
  if (isTwitchClip(vod)) return twitchClip(el, vod, time, play, onerror);
  const ours = await bridgeable(vod);
  // On a Mac it's opened paused, and played once it has loaded: played
  // sooner, it freezes the window (heldPlay.ts).
  const held = new HeldPlay(
    (late) => {
      starting.ask(true);
      if (late) start.told();
      command(TWITCH_PLAY);
    },
    os === "mac" && !ours,
  );
  const params = new URLSearchParams({
    video: twitchId(vod),
    // Twitch refuses to play unless `parent` names the embedding page's host.
    parent: location.hostname || "localhost",
    referrer: location.href,
    time: twitchTime(time),
    autoplay: String(play && !held.waits),
  });
  const frame = sandboxedFrame(el, `${TWITCH}/?${params}`, !ours);
  frame.title = "Twitch player";
  const bridged = ours
    ? bridge(
        el,
        frame,
        TWITCH,
        vod,
        time,
        (at, playing) => {
          params.set("time", twitchTime(at));
          held.reloaded(os === "mac");
          params.set("autoplay", String(playing && !held.waits));
          reloadPlain(frame, `${TWITCH}/?${params}`);
          resumeAt = at;
          start.reloaded();
          if (playing) start.play();
          if (playing && held.waits) held.play();
        },
        (at) => command(TWITCH_SEEK, at),
      )
    : null;
  const clock = new Clock(time, play, { waitsForPlayer: true });
  const starting = new Starting(play);
  // Opened at `time`, as if sought there: as it loads, it says it's at the
  // start (0) for a second or so, set aside till it's seen at `time`, so the
  // playhead and I and O stay where the page put it.
  clock.asked(time, play);
  // Its sound as it last said (their own controls set it too), or as last
  // set in any player till it says (`remembered`); it has no speed to set.
  const sound = { volume: prefs.volume() ?? 1 };
  // Whether the volume last set has been told to it, once it's ready.
  let told = false;
  // Its mute: one set before it's ready (on the bar before Play) is sent
  // again once it is, as it takes none till then (heldMute.ts).
  const mute = new HeldMute();
  // Where their plain player, reloaded, is to go on from (bridge), till it does.
  let resumeAt: number | null = null;
  // Whether it refuses to start: opened to play (autoplay), that's the first ask.
  const start = new StartWatch();
  if (play) start.play();
  if (play && held.waits) held.play();
  const command = (eventName: number, params: unknown = null) =>
    frame.contentWindow?.postMessage({ eventName, params, namespace: TWITCH_PROXY }, TWITCH);
  // One that refuses, too small mostly, starts by itself once it's big
  // enough, but not one opened paused, as on a Mac: its size changed while
  // it refuses, it's told Play again. (It has loaded by then: heldPlay.ts.)
  let resized: ReturnType<typeof setTimeout> | undefined;
  const sizes =
    os === "mac"
      ? new ResizeObserver(() => {
          clearTimeout(resized);
          resized = setTimeout(() => start.refused() && held.play(), RESIZED_MS);
        })
      : null;
  sizes?.observe(frame);
  const pause = () => {
    start.pause();
    held.pause();
    command(TWITCH_PAUSE);
  };

  return connect(
    frame,
    TWITCH,
    (raw) => {
      const data = raw as {
        namespace?: string;
        eventName?: string;
        params?: { currentTime?: number; playback?: string; volume?: number; muted?: boolean };
      };
      if (data?.namespace === TWITCH_PROXY && data.eventName === "UPDATE_STATE") {
        const playback = data.params?.playback;
        if (typeof playback === "string") start.heard(playback);
        if (typeof data.params?.volume === "number") sound.volume = data.params.volume;
        if (typeof data.params?.muted === "boolean") mute.heard(data.params.muted);
        // Reloaded plain (bridge), it now and then starts from the start
        // whatever its URL said (seen in macOS's WebKit): sent where it was, once.
        const now = data.params?.currentTime;
        if (resumeAt !== null && playback === "Playing" && typeof now === "number") {
          if (Math.abs(now - resumeAt) > 3) command(TWITCH_SEEK, resumeAt);
          resumeAt = null;
        }
        const moving = playback ? playback === "Playing" : undefined;
        heard(
          clock,
          starting,
          pause,
          data.params?.currentTime,
          moving,
          playback ? ["Playing", "Buffering"].includes(playback) : undefined,
        );
        if (typeof now === "number") held.heardAt(now);
        return true;
      }
      const ready =
        data?.namespace === "twitch-embed" && (data.eventName === "ready" || data.eventName === "video.ready");
      if (ready) held.ready();
      // Told once it's ready, not at its first report: till then it takes
      // no volume, and puts its own (the last set on Twitch) in place.
      if (ready && !told) {
        told = true;
        remembered((volume) => command(TWITCH_SET_VOLUME, volume));
        const held = mute.ready();
        if (held !== null) command(TWITCH_SET_MUTED, held);
      }
      return ready;
    },
    (cleanup) => ({
      ...clocked(
        clock,
        {
          seek: (seconds) => {
            bridged?.asked();
            // Sent elsewhere: where a plain reload was to go on from no longer counts.
            resumeAt = null;
            command(TWITCH_SEEK, seconds);
          },
          play: () => {
            start.play();
            held.play();
          },
          pause,
          refused: () => start.refused(),
        },
        starting,
        bridged,
      ),
      refused: () => start.refused(),
      volume: {
        get: () => sound.volume,
        muted: () => mute.muted,
        set(volume) {
          sound.volume = volume;
          prefs.setVolume(volume);
          command(TWITCH_SET_VOLUME, volume);
          if (mute.muted && volume > 0) this.setMuted(false);
        },
        setMuted(muted) {
          mute.set(muted);
          command(TWITCH_SET_MUTED, muted);
        },
      },
      drawsCaptions: () => bridged?.drawing() ?? false,
      destroy: () => {
        sizes?.disconnect();
        clearTimeout(resized);
        held.stop();
        bridged?.stop();
        cleanup();
      },
    }),
  );
}

/** What brings a <video> its data (videoPlayer). */
interface Source {
  /** Loads again, after it gave up. */
  again(): void;
  stop?(): void;
}

/** A plain <video> in `el`, under the app's controls, for streams from a site
 *  (Kick, Twitch clips). `attach` points it at its source, which calls
 *  `failed`, with what to say, when it gives up without the <video> knowing. */
function videoPlayer(
  el: HTMLElement,
  time: number,
  play: boolean,
  attach: (video: HTMLMediaElement, failed: (message: string) => void) => Source,
  onerror?: (message: string | null) => void,
): EmbeddedPlayer {
  const video = document.createElement("video");
  video.playsInline = true;
  // A click on the picture plays or pauses, as on the app's own player.
  video.addEventListener("click", () => togglePlay());
  video.style.cssText = "display: block; width: 100%; height: 100%; background: #000";
  // Its source gave up: it loads again on the next Play or seek, or once
  // the computer is back online (`again`).
  let gaveUp = false;
  const failed = (message: string) => {
    gaveUp = true;
    onerror?.(message);
  };
  video.addEventListener("error", () => failed(unplayable(video.error)));
  // A later successful play (after a retry or seek) clears an earlier error.
  video.addEventListener("playing", () => onerror?.(null));
  // As last set, in any player (or on the bar before this one was made).
  video.volume = prefs.volume() ?? 1;
  el.appendChild(video);
  const source = attach(video, failed);
  const seeks = landingSeeks(video);
  // Where it was before a seek: the element says it's at the new place at
  // once, before it has the picture there. Null while it has shown none.
  let before: number | null = null;
  const seekTo = (seconds: number) => {
    if (seeks.wanted() === null && !video.seeking)
      before = video.readyState < video.HAVE_CURRENT_DATA ? null : video.currentTime;
    seeks.seek(seconds);
  };
  const now = () => seeks.wanted() ?? video.currentTime;
  const again = () => {
    if (!gaveUp) return;
    gaveUp = false;
    onerror?.(null);
    const [at, playing] = [now(), !video.paused];
    source.again();
    // Loaded anew, it's at its start, paused.
    if (video.currentTime !== at) seekTo(at);
    if (playing) video.play().catch(() => {});
  };
  window.addEventListener("online", again);
  const start = () => {
    again();
    video.play().catch(() => {});
  };
  // Given up on, it plays what it still has, then stands, though not paused.
  const playing = () => !video.paused && !(gaveUp && (video.error || video.readyState < video.HAVE_FUTURE_DATA));
  const togglePlay = () => (playing() ? video.pause() : start());
  if (time > 0) seekTo(time);
  if (play) start();
  return {
    seek(seconds, play) {
      again();
      seekTo(seconds);
      if (play) start();
    },
    time: now,
    shown: () => (seeks.wanted() !== null || video.seeking ? before : video.currentTime),
    playing,
    togglePlay,
    duration: () => (Number.isFinite(video.duration) ? video.duration : 0),
    volume: elementSound(
      () => video,
      (volume) => prefs.setVolume(volume),
    ),
    rate: { get: () => video.playbackRate, set: (rate) => (video.playbackRate = rate) },
    destroy() {
      window.removeEventListener("online", again);
      source.stop?.();
      // Its download too: a <video> taken off the page while it loads goes on fetching.
      video.removeAttribute("src");
      video.load();
      video.remove();
    },
  };
}

/** The file at `src`, which the <video> loads by itself. */
function fileSource(video: HTMLMediaElement, src: string): Source {
  video.src = src;
  return { again: () => video.load() };
}

/** Where Kick says VOD `vod`'s stream is, for now: the address doesn't last. */
async function kickStream(vod: Vod): Promise<string> {
  const variants = await api.kickStream(vod.url);
  // 720p is plenty for a preview pane and keeps bandwidth down.
  const pick = variants.filter((v) => v.height <= 720).sort((a, b) => b.height - a.height)[0] ?? variants[0];
  if (!pick) throw new Error("Kick didn't return a playable stream for this VOD.");
  return pick.url;
}

/** Kick has no VOD embed, so play its HLS stream in a plain <video>. */
async function kick(
  el: HTMLElement,
  vod: Vod,
  time: number,
  play: boolean,
  onerror?: (message: string | null) => void,
): Promise<EmbeddedPlayer> {
  const stream = await kickStream(vod);
  // Loaded only when a Kick VOD plays, which keeps it out of the website's demo.
  const { default: Hls } = await import("hls.js");
  return videoPlayer(
    el,
    time,
    play,
    (video, failed) => {
      if (!Hls.isSupported()) return fileSource(video, stream);
      const hls = new Hls({ startPosition: time });
      // What it gives up on (after some tries of its own) it says here
      // alone, and then loads nothing till it's asked to.
      let decoding = false;
      hls.on(Hls.Events.ERROR, (_, { fatal, type }) => {
        if (!fatal) return;
        decoding = type === Hls.ErrorTypes.MEDIA_ERROR;
        failed(decoding ? unplayable(null) : "Kick's video isn't loading. Press Play to try again.");
      });
      hls.loadSource(stream);
      hls.attachMedia(video);
      let stopped = false;
      return {
        again() {
          const at = video.currentTime;
          if (decoding || video.error) hls.recoverMediaError();
          // On from where it is; or, its playlist never in, from Kick's word on.
          if (hls.levels.length) return hls.startLoad(at);
          kickStream(vod).then(
            (stream) => {
              if (stopped) return;
              // (Another address takes the <video> back to its start, paused.)
              const playing = !video.paused;
              hls.loadSource(stream);
              if (playing) video.play().catch(() => {});
            },
            (e) => {
              if (!stopped) failed(String(e));
            },
          );
        },
        stop() {
          stopped = true;
          hls.destroy();
        },
      };
    },
    onerror,
  );
}

/** A Twitch clip: its video, in a plain <video>, which (unlike Twitch's clip
 *  embed) can be told where to play from. */
async function twitchClip(
  el: HTMLElement,
  vod: Vod,
  time: number,
  play: boolean,
  onerror?: (message: string | null) => void,
): Promise<EmbeddedPlayer> {
  const src = await api.twitchClipVideo(vod.platform_id);
  return videoPlayer(el, time, play, (video) => fileSource(video, src), onerror);
}

/** A file on this computer in the app's own player (NativePlayer.svelte); or
 *  where that can't draw yet, or the file is sound alone, streamed by the
 *  app's local media server into the webview's (LocalPlayer.svelte). */
async function local(
  el: HTMLElement,
  vod: Vod,
  time: number,
  play: boolean,
  onerror?: (message: string | null) => void,
): Promise<EmbeddedPlayer> {
  // Its video still downloading (a site without its own player): only the
  // app's own player plays it as it comes in (player.rs `streamed`).
  if (!vod.media && vod.platform !== "local" && !(await ownPlayer.ask()))
    throw new Error("The video plays here once it's downloaded.");
  if (!vod.audio_only && (await ownPlayer.ask())) {
    const player = mount(NativePlayer, { target: el, props: { vod, start: time, autoplay: play, onerror } });
    return {
      seek: player.seek,
      time: player.currentTime,
      playing: player.isPlaying,
      togglePlay: player.togglePlay,
      step: player.step,
      duration: player.mediaDuration,
      fps: player.frameRate,
      shown: player.shownTime,
      settled: player.seekSettled,
      volume: player.sound,
      rate: player.speed,
      drawsCaptions: () => true,
      destroy: () => unmount(player),
    };
  }
  const src = await api.mediaUrl(vod.id);
  const player = mount(LocalPlayer, {
    target: el,
    props: { vod, src, start: time, autoplay: play, audio: vod.audio_only, onerror },
  });
  return {
    seek: player.seek,
    time: player.currentTime,
    playing: player.isPlaying,
    togglePlay: player.togglePlay,
    step: player.step,
    duration: player.mediaDuration,
    fps: player.frameRate,
    volume: player.sound,
    rate: player.speed,
    drawsCaptions: () => true,
    destroy: () => unmount(player),
  };
}

type CreatePlayer = (
  el: HTMLElement,
  vod: Vod,
  time: number,
  play: boolean,
  onerror?: (message: string | null) => void,
) => Promise<EmbeddedPlayer>;

const players: Record<string, CreatePlayer> = {
  youtube,
  twitch,
  kick,
  local,
};

/** Whether `vod`, from a site without its own player, has its video
 *  downloading: it plays in the app's own player as it comes in. */
const downloadingToPlay = (vod: Vod) => keepsVideo(vod) && videoDownloads.progress.has(vod.id);

/** A kept video, played like a local file; a VOD from a site, in the
 *  platform's player (with the app's picture under it, where it can). */
function playerFor(vod: Vod): CreatePlayer | undefined {
  if (vod.media || downloadingToPlay(vod)) return local;
  return Object.hasOwn(players, vod.platform) ? players[vod.platform] : undefined;
}

/** The name a site's frame gets when its player is to play by itself:
 *  embed_shim.js, in every frame, then leaves it alone. */
const PLAIN = "vodscribe-plain";

/** Loads `url` in `frame` as their plain player (`PLAIN`), by way of a
 *  blank page: a URL that differs only after its "#" wouldn't load anew. */
function reloadPlain(frame: HTMLIFrameElement, url: string) {
  frame.name = PLAIN;
  frame.addEventListener("load", () => (frame.src = `${url}#${PLAIN}`), { once: true });
  frame.src = "about:blank";
}

/** Whether VOD `vod`'s picture can be the app's, under its site's player:
 *  the app's player draws here, and it's a picture (not sound alone) of a
 *  known length (a stream still going on may not say yet). */
async function bridgeable(vod: Vod): Promise<boolean> {
  return !vod.audio_only && (vod.duration ?? 0) > 0 && (await takeover()) && (await ownPlayer.ask());
}

/** Whether this build takes a site's VOD's picture into the app's player at
 *  all (embed.rs embed_takeover; off in releases, for the sites' terms). */
let asked: Promise<boolean> | null = null;
const takeover = () => (asked ??= invoke<boolean>("embed_takeover").catch(() => false));

/** Appends waiting to reach the app at most: past it, it can't keep up. */
const MOST_PENDING = 400;

// What the frames' script reported lately, for the tests
// (tests/e2e/scenarios/site-embed.mjs; not its appends).
const reports: unknown[] = [];
(window as unknown as { __vodscribeEmbed: { reports: unknown[] } }).__vodscribeEmbed = { reports };
const report = (m: object) => {
  reports.push(m);
  if (reports.length > 300) reports.splice(0, reports.length - 300);
};

/** What the site's player in `frame` (at `origin`) appends goes to the app's
 *  player (embed.rs), which shows it under the page in the frame's place;
 *  their player's play, pause, seeks, sound and speed drive it, and its time
 *  is told back to the frame (embed_shim.js). An ad their player plays
 *  itself; what can't be played as the VOD has `reload` bring their plain
 *  player back where it was. */
function bridge(
  el: HTMLElement,
  frame: HTMLIFrameElement,
  origin: string,
  vod: Vod,
  time: number,
  reload: (at: number, playing: boolean) => void,
  seekTheirs: (at: number) => void,
): {
  stop: () => void;
  /** What the app's player last said of itself (the frame shown, its rate). */
  own: OwnStatus;
  /** Whether the app's player draws the picture still (not fallen back). */
  drawing: () => boolean;
  /** The app's controls asked their player to seek. */
  asked: () => void;
  /** When the app's player answered the seek their player made after the
   *  app's controls last asked for one (performance.now()), null while it's
   *  out, -Infinity if it failed or none was asked. */
  settled: () => number | null;
  adStarted: () => void;
  adEnded: () => void;
} {
  let stopped = false;
  // When an ad's source was last handed to their element (embed_shim.js), so
  // their player plays it itself.
  let handedAt = -Infinity;
  // Whether the app's player plays, as it last said.
  let playing = false;
  // When their player last resumed, and when the app's controls last asked it to seek.
  let resumedAt = -Infinity;
  let askedAt = -Infinity;
  // When the app's player answered the seek that followed the last asked
  // (`settled`), and which of the seeks passed on is the latest.
  let settledAt: number | null = -Infinity;
  let seeks = 0;
  /** Twitch's player, resumed after a pause, now and then seeks itself to
   *  the very start while what it stands in for is elsewhere (never by
   *  itself, alone). A seek to the start just after resuming, not asked
   *  for, from well into the VOD and not from its end, is that. */
  const spurious = (to: number) =>
    to < 0.5 &&
    at > 2 &&
    performance.now() - resumedAt < 2000 &&
    performance.now() - askedAt > 2000 &&
    // (Their stream may end a little before the VOD's length says.)
    !(vod.duration && at > vod.duration - 3);
  el.style.position = "relative";
  // Our screen's box goes under their frame, never over it: their player stays
  // on top, and the picture shows through it from under the page.
  el.style.isolation = "isolate";
  const host = document.createElement("div");
  host.style.cssText = "position: absolute; inset: 0; pointer-events: none; z-index: -1";
  el.insertBefore(host, el.firstChild);
  // Light till their document says (a site's player that says nothing is light).
  frame.style.colorScheme = "light";
  const screen = mount(Screen, { target: host, props: { under: true } });
  // The session embed.rs keeps for this VOD: its token goes with each append and the close.
  let token: number | null = null;
  const opened = invoke<number>("embed_open", { vodId: vod.id, at: time }).then(
    (t) => void (token = t),
    (e) => {
      console.warn("embed_open", e);
      fallback("the app's player didn't open");
    },
  );
  // Their element played or paused, passed on to the app's player once it
  // stands (settle.ts: Twitch plays and pauses at once on a user's play);
  // reported, for the tests.
  const playOrPause = settling((play) => {
    report({ kind: "told", playing: play });
    (play ? api.playerPlay() : api.playerPause()).catch(() => {});
  });
  // Appends go one at a time, in the order they came: each follows on from
  // the last. Too many waiting, and the app can't keep up: their player alone.
  let appends: Promise<unknown> = opened;
  let pending = 0;
  const listener = (e: MessageEvent) => {
    if (e.source !== frame.contentWindow || e.origin !== origin) return;
    const m = (
      e.data as {
        vodscribeShim?: {
          kind: string;
          event?: string;
          time?: number;
          paused?: boolean;
          volume?: number;
          muted?: boolean;
          rate?: number;
          id?: number;
          type?: string;
          init?: boolean;
          ranges?: [number, number][];
          complete?: boolean;
          bytes?: ArrayBuffer;
          cover?: number;
          scheme?: string;
        };
      } | null
    )?.vodscribeShim;
    if (!m || stopped) return;
    if (m.kind !== "append") report(m);
    if (m.kind === "loaded") {
      frame.contentWindow?.postMessage({ vodscribeVod: { duration: vod.duration ?? 0 } }, origin);
      return;
    }
    if (m.kind === "error") console.warn("embed frame", m);
    if (m.kind === "ad") {
      // Their element plays the ad, over our picture; ours waits for the VOD's next source.
      handedAt = performance.now();
      playOrPause.stop();
      api.playerPause().catch(() => {});
      return;
    }
    if (m.kind === "mismatch") return fallback("a source that isn't the VOD's");
    if (m.kind === "scheme" && typeof m.scheme === "string") {
      // Their frame in their document's own colour scheme: one that differs
      // is drawn on an opaque background (a dark app, a light player: grey).
      frame.style.colorScheme = m.scheme === "normal" ? "light" : m.scheme;
      return;
    }
    if (m.kind === "controls") {
      // Their controls over the bottom of the picture: our captions above them.
      controlsCover = m.cover ?? 0;
      return;
    }
    void opened.then(() => {
      if (stopped) return;
      if (m.kind === "append" && m.bytes) {
        const bytes = m.bytes;
        if (++pending > MOST_PENDING) return fallback("appends piling up");
        appends = appends.then(() => {
          pending--;
          if (stopped || token === null) return;
          return invoke("embed_append", bytes, {
            headers: {
              "x-session": String(token),
              "x-buffer": String(m.id ?? 0),
              "x-type": m.type ?? "",
              "x-init": m.init ? "1" : "0",
              "x-ranges": JSON.stringify(m.ranges ?? []),
              "x-complete": m.complete ? "1" : "0",
            },
          }).catch((e) => {
            console.warn("embed_append", e);
            report({ kind: "appendError", message: String(e) });
          });
        });
      } else if (m.kind === "media" && m.event === "play") {
        resumedAt = performance.now();
        playOrPause.want(true);
      } else if (m.kind === "media" && m.event === "pause") playOrPause.want(false);
      else if (m.kind === "media" && m.event === "seek" && typeof m.time === "number") {
        // Their player sent back where it was, as a viewer would.
        if (spurious(m.time)) {
          report({ kind: "restored", from: m.time, to: at });
          seekTheirs(at);
          return;
        }
        const mine = ++seeks;
        api.playerSeek(m.time, m.paused === false).then(
          () => mine === seeks && settledAt === null && (settledAt = performance.now()),
          () => mine === seeks && settledAt === null && (settledAt = -Infinity),
        );
      }
      // The sound is the app's player's: their element is silent.
      else if (m.kind === "media" && m.event === "volume")
        api.playerSetVolume(m.muted ? 0 : (m.volume ?? 1)).catch(() => {});
      else if (m.kind === "media" && m.event === "rate" && typeof m.rate === "number")
        api.playerSetSpeed(m.rate).catch(() => {});
    });
  };
  window.addEventListener("message", listener);
  // Statuses can arrive out of order (a command's reply and the events
  // travel apart): only a newer one is told, or a late "playing" would
  // undo a pause.
  const own = new OwnStatus();
  // Our captions, drawn over our picture (under their frame, as it is): the
  // cue at the player's time, again whenever it, the box or full screen changes.
  // Read again as the VOD changes (captions.svelte.ts): a VOD just added gets
  // its transcript (so its captions) after it opens.
  const watchingCaptions = captions.watch(vod.id);
  let at = time;
  let drawn = "";
  let controlsCover = 0;
  const caption = () => {
    if (stopped) return;
    const r = host.getBoundingClientRect();
    const fullscreen = !!host.closest(".fullscreen");
    const text = prefs.captions && r.width && r.height ? (cueAt(captions.of(vod.id), at)?.text ?? null) : null;
    const key = JSON.stringify([text, r.width, r.height, fullscreen, controlsCover]);
    if (key === drawn) return;
    drawn = key;
    overlay.show(text ? overlay.caption(text, r.width, r.height, fullscreen, controlsCover) : null);
  };
  let tick = requestAnimationFrame(function each() {
    // Their frame gone (the page moved on while it was still loading): so is this.
    if (!frame.isConnected) return stop();
    caption();
    tick = requestAnimationFrame(each);
  });
  const told = events.playerTime((status) => {
    if (!own.take(status)) return;
    at = status.time;
    playing = status.playing;
    frame.contentWindow?.postMessage(
      { vodscribeClock: { time: status.time, playing: status.playing && status.running && !status.waiting } },
      origin,
    );
  });
  const stop = () => {
    if (stopped) return;
    stopped = true;
    playOrPause.stop();
    cancelAnimationFrame(tick);
    overlay.show(null);
    window.removeEventListener("message", listener);
    void told.then((unlisten) => unlisten());
    watchingCaptions();
    unmount(screen);
    host.remove();
    // Only this session's: a later VOD's is left be.
    void opened.then(() => token !== null && invoke("embed_close", { token }));
    if (hooks.__vodscribeFallback === hook) delete hooks.__vodscribeFallback;
  };
  // Something of theirs we can't play as the VOD (an ad in its stream, a
  // source of another length): their plain player from here, reloaded where
  // it was, and nothing more of ours this time (no picture, no keeping).
  const fallback = (reason: string) => {
    if (stopped) return;
    report({ kind: "fallback", reason });
    const [where, was] = [at, playing];
    stop();
    reload(where, was);
  };
  // For the tests (tests/e2e/scenarios/site-embed.mjs): what an ad in the stream would do.
  const hooks = window as unknown as { __vodscribeFallback?: () => void };
  const hook = () => fallback("asked (test)");
  hooks.__vodscribeFallback = hook;
  return {
    stop,
    own,
    drawing: () => !stopped,
    asked: () => {
      askedAt = performance.now();
      settledAt = null;
    },
    settled: () => settledAt,
    // An ad began (their player said): the frame hands new sources to their
    // element. If none comes, the ad is in the stream itself: fall back.
    adStarted: () => {
      frame.contentWindow?.postMessage({ vodscribeAd: true }, origin);
      const began = performance.now();
      setTimeout(() => {
        if (handedAt < began - 5000) fallback("an ad in the stream");
      }, 3000);
    },
    adEnded: () => frame.contentWindow?.postMessage({ vodscribeAd: false }, origin),
  };
}

/** Creates a player inside `el`, or returns null if there's nothing to play here. */
export function createPlayer(
  el: HTMLElement,
  vod: Vod,
  time: number,
  play: boolean,
  onerror?: (message: string | null) => void,
): Promise<EmbeddedPlayer> | null {
  return playerFor(vod)?.(el, vod, time, play, onerror) ?? null;
}

export const canEmbed = (vod: Vod) => playerFor(vod) !== undefined;

/** Whether `vod`'s player will draw the transcript's captions itself
 *  (`EmbeddedPlayer.drawsCaptions`), known before it opens: a file here, or
 *  a YouTube or Twitch VOD whose picture is the app's (bridge). */
export async function drawsOwnCaptions(vod: Vod): Promise<boolean> {
  const player = playerFor(vod);
  if (player === local) return true;
  return (player === youtube || (player === twitch && !isTwitchClip(vod))) && (await bridgeable(vod));
}

/** Whether `vod` plays in the app's own player alone: a file here. */
export const playsHere = (vod: Vod) => playerFor(vod) === local;
