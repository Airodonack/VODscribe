// The app's picture under a site's player, in a build with the
// embed-takeover feature (embed.ts says when). What the site's player in its
// frame appends goes to the app's player (embedSession.ts), which shows it
// under the page in the frame's place; the site's player's play, pause,
// seeks, sound and speed drive it (embedMessages.ts), and its time is told
// back to the frame (embed_shim.js). An ad the site's player plays itself.

import { mount, unmount } from "svelte";
import { api, events, type Vod } from "./api";
import { captions } from "./captions.svelte";
import { fromFrame, tellFrame, type MediaMessage } from "./embedMessages";
import { report } from "./embedReport";
import { openSession } from "./embedSession";
import { cueAt } from "./media";
import { OwnStatus } from "./ownStatus";
import { prefs } from "./playerPrefs.svelte";
import Screen from "./Screen.svelte";
import * as overlay from "./screenOverlay";
import { settling } from "./settle";
import { TheirSeeks } from "./theirSeeks";

export interface Bridge {
  stop(): void;
  /** What the app's player last said of itself (the frame shown, its rate). */
  own: OwnStatus;
  /** Whether the app's player draws the picture still (not fallen back). */
  drawing(): boolean;
  /** The app's controls asked their player to seek. */
  asked(): void;
  /** When the app's player answered it (`TheirSeeks.settled`). */
  settled(): number | null;
  adStarted(): void;
  adEnded(): void;
}

/** Puts the app's picture of `vod` under the site's player in `frame` (at
 *  `origin`), which is in `el`, from `time`. What can't be played as the VOD
 *  has `reload` bring their plain player back where it was; `seekTheirs`
 *  sends their player back to where it was. */
export function bridge(
  el: HTMLElement,
  frame: HTMLIFrameElement,
  origin: string,
  vod: Vod,
  time: number,
  reload: (at: number, playing: boolean) => void,
  seekTheirs: (at: number) => void,
): Bridge {
  let stopped = false;
  // Where the app's player is and whether it plays, as it last said.
  let at = time;
  let playing = false;
  // When an ad's source was last handed to their element (embed_shim.js), so
  // their player plays it itself.
  let handedAt = -Infinity;
  // How far their controls reach over the bottom of the picture.
  let controlsCover = 0;
  const seeks = new TheirSeeks(vod.duration);

  // The picture. Our screen's box goes under their frame, never over it:
  // their player stays on top, and the picture shows through it from under
  // the page.
  el.style.position = "relative";
  el.style.isolation = "isolate";
  const host = document.createElement("div");
  host.style.cssText = "position: absolute; inset: 0; pointer-events: none; z-index: -1";
  el.insertBefore(host, el.firstChild);
  // Light till their document says (a site's player that says nothing is light).
  frame.style.colorScheme = "light";
  const screen = mount(Screen, { target: host, props: { under: true } });

  const session = openSession(vod.id, time, (reason) => fallback(reason));

  // Their element played or paused, passed on to the app's player once it
  // stands (settle.ts: Twitch plays and pauses at once on a user's play);
  // reported, for the tests.
  const playOrPause = settling((play) => {
    report({ kind: "told", playing: play });
    (play ? api.playerPlay() : api.playerPause()).catch(() => {});
  });

  /** What their player did to its element, done to the app's player. */
  const follow = (m: MediaMessage) => {
    if (m.event === "play") {
      seeks.resumed();
      playOrPause.want(true);
    } else if (m.event === "pause") playOrPause.want(false);
    else if (m.event === "seek" && typeof m.time === "number") {
      // Their player sent back where it was, as a viewer would.
      if (seeks.spurious(m.time, at)) {
        report({ kind: "restored", from: m.time, to: at });
        seekTheirs(at);
        return;
      }
      seeks.passedOn(api.playerSeek(m.time, m.paused === false));
    }
    // The sound is the app's player's: their element is silent.
    else if (m.event === "volume") api.playerSetVolume(m.muted ? 0 : (m.volume ?? 1)).catch(() => {});
    else if (m.event === "rate" && typeof m.rate === "number") api.playerSetSpeed(m.rate).catch(() => {});
  };

  const listener = (e: MessageEvent) => {
    if (e.source !== frame.contentWindow || e.origin !== origin) return;
    const m = fromFrame(e.data);
    if (!m || stopped) return;
    if (m.kind !== "append") report(m);
    switch (m.kind) {
      case "loaded":
        tellFrame(frame, origin, { vodscribeVod: { duration: vod.duration ?? 0 } });
        return;
      case "error":
        console.warn("embed frame", m);
        return;
      case "ad":
        // Their element plays the ad, over our picture; ours waits for the VOD's next source.
        handedAt = performance.now();
        playOrPause.stop();
        api.playerPause().catch(() => {});
        return;
      case "mismatch":
        return fallback("a source that isn't the VOD's");
      case "scheme":
        // Their frame in their document's own colour scheme: one that differs
        // is drawn on an opaque background (a dark app, a light player: grey).
        if (typeof m.scheme === "string") frame.style.colorScheme = m.scheme === "normal" ? "light" : m.scheme;
        return;
      case "controls":
        // Their controls over the bottom of the picture: our captions above them.
        controlsCover = m.cover ?? 0;
        return;
      // The app's player takes these once it's open, in the order they came.
      case "append":
        void session.opened.then(() => !stopped && m.bytes && session.append(m));
        return;
      case "media":
        void session.opened.then(() => !stopped && follow(m));
    }
  };
  window.addEventListener("message", listener);

  // Our captions, drawn over our picture (under their frame, as it is): the
  // cue at the player's time, again whenever it, the box or full screen changes.
  // Read again as the VOD changes (captions.svelte.ts): a VOD just added gets
  // its transcript (so its captions) after it opens.
  const watchingCaptions = captions.watch(vod.id);
  let drawn = "";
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

  // Statuses can arrive out of order (a command's reply and the events
  // travel apart): only a newer one is told, or a late "playing" would
  // undo a pause.
  const own = new OwnStatus();
  const told = events.playerTime((status) => {
    if (!own.take(status)) return;
    at = status.time;
    playing = status.playing;
    tellFrame(frame, origin, {
      vodscribeClock: { time: status.time, playing: status.playing && status.running && !status.waiting },
    });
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
    session.close();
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
    asked: () => seeks.asked(),
    settled: () => seeks.settled(),
    // An ad began (their player said): the frame hands new sources to their
    // element. If none comes, the ad is in the stream itself: fall back.
    adStarted: () => {
      tellFrame(frame, origin, { vodscribeAd: true });
      const began = performance.now();
      setTimeout(() => {
        if (handedAt < began - 5000) fallback("an ad in the stream");
      }, 3000);
    },
    adEnded: () => tellFrame(frame, origin, { vodscribeAd: false }),
  };
}
