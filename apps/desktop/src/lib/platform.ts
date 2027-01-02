import type { Vod } from "./api";

/** This computer's OS, for shortcuts, drops and install instructions. */
export const os: "windows" | "mac" | "linux" =
  typeof navigator === "undefined" || !/Win|Mac/.test(navigator.platform)
    ? "linux"
    : /Win/.test(navigator.platform)
      ? "windows"
      : "mac";

/** Where a drag over the window is in the page, from where the window's own
 *  drag events say (`at`: src-tauri drop_target `Event`, and Tauri's), in a
 *  window of scale `windowScale` (Tauri's `scaleFactor`). Windows says it in
 *  the screen's pixels, macOS in points and GTK in its own pixels, each
 *  `windowScale` of the screen's; a page's pixel is `devicePixelRatio` of
 *  them, more than `windowScale` where text is made larger (GTK). */
export function dragPoint(at: { x: number; y: number }, windowScale: number): [x: number, y: number] {
  const size = (os === "windows" ? 1 : windowScale) / devicePixelRatio;
  return [at.x * size, at.y * size];
}

/** ["a", "b", "c"] -> "a, b and c"; one alone as it is, none "". */
export function listed(items: string[]): string {
  return items.length > 1 ? `${items.slice(0, -1).join(", ")} and ${items.at(-1)}` : (items[0] ?? "");
}

/** 3.4e9 -> "3.4 GB", 9.5e8 -> "950 MB"; anything at all is 1 MB at least. */
export function formatBytes(bytes: number): string {
  const mb = Math.round(bytes / 1e6);
  return mb >= 1000 ? `${(bytes / 1e9).toFixed(1)} GB` : `${bytes > 0 ? Math.max(1, mb) : 0} MB`;
}

/** The whole second a time is written as: cut to the second, not rounded, but
 *  not just under: from one frame's time to another's lands a hair below. */
const wholeSecond = (seconds: number) => Math.max(0, Math.floor(seconds + 1e-6));

/** 3725 -> "1:02:05", 65 -> "1:05": its whole second (`wholeSecond`). */
export function formatTime(seconds: number): string {
  const s = wholeSecond(seconds);
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  const sec = String(s % 60).padStart(2, "0");
  return h > 0 ? `${h}:${String(m).padStart(2, "0")}:${sec}` : `${m}:${sec}`;
}

/** From `start` to `end`: 65, 130 -> "1:05–2:10". */
export function formatSpan(start: number, end: number): string {
  return `${formatTime(start)}–${formatTime(end)}`;
}

/** `seconds` to `digits` places, cut (not rounded) as a frame's time should
 *  be, but not just under: frame starts (k/fps) land a hair below. 1:02:03.25. */
export function formatFraction(seconds: number, digits: number): string {
  const scale = 10 ** digits;
  const n = Math.floor(Math.max(0, seconds) * scale + 1e-6);
  return `${formatTime(Math.floor(n / scale))}.${String(n % scale).padStart(digits, "0")}`;
}

/** 3725 -> "1h2m5s", 65 -> "0h1m5s": the format Twitch uses in URLs and its
 *  player, its hours always given. Every Twitch link the app makes uses it. */
export function twitchTime(seconds: number): string {
  const s = Math.max(0, Math.floor(seconds));
  return `${Math.floor(s / 3600)}h${Math.floor((s % 3600) / 60)}m${s % 60}s`;
}

/** A Twitch video's id as its address has it: yt-dlp prefixes VOD ids with
 *  "v", Twitch's URLs and player don't. Only a "v" before a number goes, so a
 *  clip's slug keeps its own. crates/core annotations.rs `twitch_number` is
 *  the same rule. */
export const twitchNumber = (id: string) => id.replace(/^v(?=\d)/, "");

/** `vod`'s Twitch id as its address has it (`twitchNumber`). */
export const twitchId = (vod: Vod) => twitchNumber(vod.platform_id);

/** A Twitch clip goes by its slug, where a VOD's id is a number; no id is neither. crates/core twitch.rs `is_clip` is the same rule. */
export const isTwitchClip = (vod: Vod) => vod.platform === "twitch" && !/^v?\d*$/.test(vod.platform_id);

/** A Kick clip's id says it's one, where a VOD's is a UUID. crates/core kick.rs `is_clip` is the same rule. */
export const isKickClip = (vod: Vod) => vod.platform === "kick" && vod.platform_id.startsWith("clip_");

/** Whether the chat replay a site had none of when it was asked may be there
 *  by now: `vod` was added within two days of its stream. YouTube takes a
 *  while to put up a livestream's, and Twitch to say which broadcast a clip
 *  of a stream still going is from, as Kick may. Not an uploaded video, which has none. */
export function chatMayCome(vod: Vod): boolean {
  const isClip = isTwitchClip(vod) || isKickClip(vod);
  const from = vod.platform === "youtube" ? vod.started_at : isClip ? vod.published : null;
  const after = from ? vod.added_at - Date.parse(from) / 1000 : -1;
  return after >= 0 && after < 2 * 24 * 60 * 60;
}

export const platformName: Record<string, string> = {
  youtube: "YouTube",
  twitch: "Twitch",
  kick: "Kick",
  local: "Local file",
};

/** What to call something being added (a link or a file path) while it is:
 *  a link without its scheme, a file by its name. */
export function labelOf(item: string): string {
  item = item.trim();
  if (/^https?:\/\//i.test(item)) return item.replace(/^https?:\/\/(www\.)?/i, "");
  return item.split(/[\\/]/).pop() || item;
}

/** What to call where `vod` is from: the platform's name, or for any other
 *  site yt-dlp knows, its web address ("soundcloud.com"). */
export function siteName(vod: Vod): string {
  const known = platformName[vod.platform];
  if (known) return known;
  try {
    return new URL(vod.url).hostname.replace(/^www\./, "");
  } catch {
    return vod.platform;
  }
}

/** `item` of a drop, a path or a link, as it was before the web view on Linux
 *  decoded it: a link's spaces are encoded again, or it would end at the
 *  first. (Which other characters were encoded isn't known.) */
export function asDropped(item: string): string {
  return /^https?:\/\//i.test(item) ? item.replace(/\s/g, (space) => encodeURIComponent(space)) : item;
}

/** Whether `vod` is from a site whose own player plays it here (YouTube, Twitch, Kick). */
// Both lists are checked against crates/core (pipeline::SITE_PLAYERS,
// settings::DEFAULT_VIDEO_HEIGHT) by its tests.
export const hasSitePlayer = (vod: Vod) => ["youtube", "twitch", "kick"].includes(vod.platform);

/** Whether `vod`'s video is kept to play here: a site with no embed of its
 *  own (crates/core pipeline.rs `keeps_video`). */
export const keepsVideo = (vod: Vod) => !hasSitePlayer(vod) && vod.platform !== "local";

/** Whether `vod` came from a site, which can be asked about it again: not
 *  a file on this computer (one added, or received from another app). */
export const fromSite = (vod: Vod) => vod.source_path === null && vod.platform !== "local";

/** Whether `vod` is a file here (on this computer, or its video kept):
 *  its frames are read, and its clips cut, from that, not downloaded. */
export const playsFromFile = (vod: Vod) => !!vod.media || vod.platform === "local";

/** What to try when a video won't play here, for this computer's system. */
export function playbackHint(): string {
  const ua = navigator.userAgent;
  if (/Windows/i.test(ua)) return "Windows can't play this video's format.";
  if (/Mac OS X|Macintosh/i.test(ua)) return "macOS can't play this video's format.";
  return (
    "This computer is missing the codecs for this video's format. On Fedora, install them from RPM Fusion " +
    "(gstreamer1-plugin-libav); on Ubuntu and Debian, install gstreamer1.0-libav. Then restart VODscribe."
  );
}

/** Whether a link to `platform`'s VODs can say a time to start at: not
 *  Kick's (none is documented; it ignores one), which open at the start. */
export const linksHaveTime = (platform: string) => platform !== "kick";

/** `url`, a site's own, over https: the app opens no other links
 *  (capabilities/default.json), and a VOD added by an http one has that for
 *  its address. */
const overHttps = (url: string) => url.replace(/^http:/i, "https:");

/** Link to the VOD on its own site, at `time` (where its links can say one,
 *  `linksHaveTime`). povs.ts `povUrl` builds another stream's the same way. */
export function watchUrl(vod: Vod, time: number): string {
  const t = Math.max(0, Math.floor(time));
  switch (vod.platform) {
    case "youtube":
      return `https://www.youtube.com/watch?v=${encodeURIComponent(vod.platform_id)}&t=${t}s`;
    case "twitch":
      // A clip's page has no time to start from.
      if (isTwitchClip(vod)) return overHttps(vod.url);
      return `https://www.twitch.tv/videos/${twitchId(vod)}?t=${twitchTime(t)}`;
    case "kick":
      return overHttps(vod.url);
    default: {
      const url = new URL(overHttps(vod.url));
      url.searchParams.set("t", String(t));
      return url.toString();
    }
  }
}

/** A time as links say it, in seconds ("83", "83s", "1m23s", "1h2m3s"); null for anything else. */
function timeIn(text: string | null): number | null {
  const said = text && text.match(/^(?:(\d+)h)?(?:(\d+)m)?(?:(\d+)s?)?$/i);
  if (!said) return null;
  const [h, m, s] = said.slice(1).map((part) => Number(part ?? 0));
  const time = h * 3600 + m * 60 + s;
  return Number.isSafeInteger(time) ? time : null;
}

/** The names YouTube's and Twitch's links give their time by, the first that says one taken. */
const TIME_NAMES = ["t", "start", "time_continue"];

/**
 * The moment `link` asks for, in seconds (null if none), and the link without
 * it, which is the one to add. YouTube and Twitch say it in the query or after
 * the `#`. Kick's links have none (`linksHaveTime`), nor has a Twitch clip's.
 * Any other site's is read where `watchUrl` puts it, and its link left whole:
 * its `t` may be the site's own, part of which video it is.
 */
export function momentOf(link: string): { link: string; at: number | null } {
  const none = { link, at: null };
  let url: URL;
  try {
    url = new URL(link);
  } catch {
    return none;
  }
  const on = (...sites: string[]) => sites.some((s) => url.hostname === s || url.hostname.endsWith(`.${s}`));
  if (on("kick.com") || (on("twitch.tv") && !/\/v(ideos?)?\/\d/.test(url.pathname))) return none;
  if (!on("twitch.tv", "youtube.com", "youtu.be", "youtube-nocookie.com"))
    return { link, at: timeIn(url.searchParams.get("t")) };
  const hash = new URLSearchParams(url.hash.slice(1));
  const given = [url.searchParams, hash].flatMap((from) =>
    TIME_NAMES.filter((name) => from.has(name)).map((name) => ({ from, name, time: timeIn(from.get(name)) })),
  );
  if (!given.length) return none;
  for (const { from, name } of given) from.delete(name);
  if (given.some(({ from }) => from === hash)) url.hash = hash.toString();
  return { link: url.toString(), at: given.find(({ time }) => time !== null)?.time ?? null };
}

/** What the stamp beside a VOD's title copies, as its tooltip says it: a
 *  link to the moment, or where links can't say one, the VOD's. */
export function copyLinkTitle(vod: Vod): string {
  if (isTwitchClip(vod)) return "Copy a link to this VOD (Twitch clips' links can't say a time)";
  return linksHaveTime(vod.platform)
    ? "Copy a link to this moment"
    : `Copy a link to this VOD (${siteName(vod)}'s links can't say a time)`;
}

/** The video heights a download can be capped at (Settings → Storage). */
export const HEIGHTS = [480, 720, 1080];
/** The height downloads are capped at until another is picked (crates/core settings.rs `video_height`). */
export const DEFAULT_HEIGHT = 1080;

/** Roughly how many GB an hour of video takes at each height, as sites encode it. */
const HOUR_GB: Record<number, [number, number]> = { 480: [0.7, 1.2], 720: [1.5, 2.5], 1080: [3, 5] };

/** About how much `hours` of video at `height` takes, as "3 to 5 GB" (or MB, under a GB). */
export function videoSize(height: number, hours = 1): string {
  const [low, high] = (HOUR_GB[height] ?? HOUR_GB[DEFAULT_HEIGHT]).map((gb) => gb * hours);
  if (high < 1) {
    const mb = (gb: number) => Math.max(1, Math.round((gb * 1000) / 10) * 10);
    return `${mb(low)} to ${mb(high)} MB`;
  }
  const round = (gb: number) => String(gb < 10 ? Math.round(gb * 10) / 10 : Math.round(gb));
  return `${round(low)} to ${round(high)} GB`;
}

/**
 * Chapters as YouTube reads them in a video's description: a line each, its
 * start then its title ("0:00 Intro"). YouTube shows them only when the first
 * is at 0:00, there are three or more, and each is at least 10 seconds long.
 */
export function chaptersText(chapters: { start: number; text: string | null }[]): string {
  // A title's own line breaks (one from an annotations file may have them,
  // shown as spaces) would start lines YouTube reads as chapters of their own.
  const title = (text: string | null) => text?.replace(/\s+/g, " ") ?? "Untitled chapter";
  return chapters.map((c) => `${formatTime(c.start)} ${title(c.text)}`).join("\n");
}

/** What's said once `chapters` of a video `length` seconds long (0: not known) are copied so: that
 *  they're for YouTube, or why it wouldn't show them, by the times `chaptersText` writes (`wholeSecond`). */
export function chaptersSaid(chapters: { start: number }[], length: number): string {
  const starts = chapters.map((c) => wholeSecond(c.start));
  const only = "Copied. YouTube shows chapters only when";
  if (starts[0] > 0) return `${only} the first is at 0:00.`;
  if (starts.length < 3) return `${only} there are three or more.`;
  const ends = [...starts.slice(1), length ? wholeSecond(length) : Infinity];
  if (starts.some((start, i) => ends[i] - start < 10)) return `${only} each is 10 seconds or longer.`;
  return "Copied, for the video's description on YouTube.";
}
