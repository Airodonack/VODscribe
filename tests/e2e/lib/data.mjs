// The app's data folders, emptied before each scenario so each starts as a
// new install would, but for the downloaded tools and speech model (bin,
// models, gpu), which setup would only fetch again.
//
// This deletes a library. It refuses unless E2E_RESET_DATA=1, or the folder
// has no library yet. On Linux it never touches the home's own data folder,
// whatever is set (refuseOwnLibrary): XDG_DATA_HOME says where else. On
// Windows and macOS the app's folder can't be moved: run on a test machine.

import { execFileSync } from "node:child_process";
import {
  closeSync,
  copyFileSync,
  existsSync,
  mkdirSync,
  openSync,
  readdirSync,
  readFileSync,
  readSync,
  realpathSync,
  renameSync,
  rmSync,
  statSync,
} from "node:fs";
import { homedir, userInfo } from "node:os";
import path from "node:path";
import { DatabaseSync } from "node:sqlite";

const ID = "app.vodscribe";
const KEPT = new Set(["bin", "models", "gpu"]);

/** The app's data folder in home folder `home` on Linux, where no XDG_DATA_HOME says otherwise. */
const inHome = (home) => path.join(home, ".local", "share", ID);

/**
 * The app's data folders: [roaming, local], the same folder but on Windows.
 * Throws where one isn't absolute: the app takes a relative XDG_DATA_HOME
 * for none at all and opens the library in the home folder, while the
 * folder emptied here would be another.
 */
export function dataDirs() {
  const dirs = foldersNamed();
  const relative = dirs.find((dir) => !path.isAbsolute(dir));
  if (relative)
    throw new Error(
      `the data folder ${relative} isn't an absolute path: the app would leave it and open the library in the home folder` +
        (process.platform === "linux" ? ` (XDG_DATA_HOME is "${process.env.XDG_DATA_HOME}")` : ""),
    );
  return dirs;
}

function foldersNamed() {
  switch (process.platform) {
    case "win32":
      return [path.join(process.env.APPDATA, ID), path.join(process.env.LOCALAPPDATA, ID)];
    case "darwin":
      return [path.join(homedir(), "Library", "Application Support", ID)];
    default:
      return [process.env.XDG_DATA_HOME ? path.join(process.env.XDG_DATA_HOME, ID) : inHome(homedir())];
  }
}

/** Where `at` really is, its links followed as far as it exists. */
function real(at) {
  try {
    return realpathSync(at);
  } catch {
    const up = path.dirname(at);
    return up === at ? at : path.join(real(up), path.basename(at));
  }
}

/**
 * Throws, on Linux, when the tests would work in the home's own data folder
 * (`homes`: HOME's and the user's), where a person's library is, whatever
 * E2E_RESET_DATA says: XDG_DATA_HOME not set or naming it, or a link to it
 * in its place, or in that of the tools the tests swap for stand-ins (bin,
 * models, gpu).
 */
export function refuseOwnLibrary(homes = homeFolders()) {
  const dirs = dataDirs();
  if (process.platform !== "linux") return;
  const own = homes.map((home) => real(inHome(home)));
  for (const at of dirs.flatMap((dir) => [dir, ...[...KEPT].map((kept) => path.join(dir, kept))])) {
    const there = real(at);
    if (own.some((mine) => there === mine || there.startsWith(mine + path.sep)))
      throw new Error(
        `the tests would run in this home's own data folder (${at}${there === at ? "" : ` is ${there}`}): ` +
          "set XDG_DATA_HOME to a folder of their own, an absolute path",
      );
  }
}

/** The home folders of whoever runs this: HOME's, and the one the system has for the user. */
function homeFolders() {
  const homes = [homedir()];
  try {
    homes.push(userInfo().homedir);
  } catch {
    // A user the system has no entry for (a container's).
  }
  return homes;
}

/** The app's library: its database in the data folder (`dataDirs`). */
export const libraryPath = () => path.join(dataDirs()[0], "library.sqlite");

/** The folder shared by VODs added before each had its own (`Paths::shared`): the local data. */
export const sharedHome = () => dataDirs().at(-1);

/**
 * The folder VOD `id`'s files are in, one in it for each kind (`media`,
 * `thumbs`, `clips`), as its row in the library has it (`Paths::vod_home`).
 */
export function vodHome(id) {
  const db = new DatabaseSync(libraryPath(), { readOnly: true });
  try {
    const row = db.prepare("SELECT folder FROM vods WHERE id = ?").get(id);
    if (!row) throw new Error(`no VOD ${id} in the library`);
    return path.join(sharedHome(), String(row.folder ?? ""));
  } finally {
    db.close();
  }
}

/** Where VOD `id`'s kept video is, with extension `ext` (`Paths::source_video`). */
export const keptVideo = (id, ext) => path.join(vodHome(id), "media", `${id}.${ext}`);

/** Each site's link to its video `id`, as a VOD added by its link holds it. */
const SITE_LINKS = {
  twitch: (id) => `https://www.twitch.tv/videos/${id}`,
  youtube: (id) => `https://www.youtube.com/watch?v=${id}`,
  kick: (id) => `https://kick.com/vodscribe/videos/${id}`,
  dailymotion: (id) => `https://www.dailymotion.com/video/${id}`,
};

/** The columns of a VOD `makeSiteVod` sets beside its site's, by the names it takes them by. */
const SITE_VOD_COLUMNS = {
  title: "title",
  channel: "channel",
  duration: "duration",
  chat: "chat",
  chatError: "chat_error",
};

/**
 * Makes VOD `id` (a file added here) `platform`'s video `platformId`, as if
 * added by its link, without the network: its file gone from it (and any
 * video kept for it), its chat known to have none unless `fields` says
 * (`chat: null` has the app fetch it at its next start). `fields` may also
 * set its `title`, `channel`, `duration`, `chatError` and `video` (a file
 * copied in as the video kept for it, as a download leaves it). With the
 * app stopped, as it reads the library at start.
 *
 * @param {number} id
 * @param {string} platform
 * @param {string} platformId
 * @param {{ title?: string, channel?: string | null, duration?: number, chat?: string | null,
 *   chatError?: string | null, video?: string }} [fields]
 */
export function makeSiteVod(id, platform, platformId, fields = {}) {
  const link = SITE_LINKS[platform];
  if (!link) throw new Error(`no link for a ${platform} VOD`);
  const set = {
    platform,
    platform_id: platformId,
    url: link(platformId),
    source_path: null,
    received_ext: null,
    video_ext: null,
    media_path: null,
    chat: "none",
  };
  const { video, ...rest } = fields;
  if (video) {
    const ext = path.extname(video).slice(1);
    mkdirSync(path.dirname(keptVideo(id, ext)), { recursive: true });
    copyFileSync(video, keptVideo(id, ext));
    // Its extension, and its full path beside it as the app writes them
    // (`Db::set_media_path`): without the path, the app takes the video as
    // one a version before 0.7.2 forgot (`library::settle`).
    set.video_ext = ext;
    set.media_path = keptVideo(id, ext);
  }
  for (const [name, value] of Object.entries(rest)) {
    const column = SITE_VOD_COLUMNS[name];
    if (!column) throw new Error(`makeSiteVod doesn't set ${name}`);
    set[column] = value;
  }
  const db = new DatabaseSync(libraryPath());
  try {
    const columns = Object.keys(set);
    const done = db
      .prepare(`UPDATE vods SET ${columns.map((c) => `${c} = ?`).join(", ")} WHERE id = ?`)
      .run(...columns.map((c) => set[c]), id);
    if (done.changes !== 1) throw new Error(`no VOD ${id} in the library to make ${platform}'s`);
  } finally {
    db.close();
  }
}

/**
 * Records `keptVideo(id, ext)` as the video kept for VOD `id`, as a download
 * does (`Db::set_media_path`): what says that file is the app's, to delete
 * with the VOD. With the app stopped.
 *
 * @param {number} id
 * @param {string} ext
 */
export function recordVideo(id, ext) {
  const db = new DatabaseSync(libraryPath());
  try {
    const set = db.prepare("UPDATE vods SET video_ext = ?, media_path = ? WHERE id = ?");
    if (set.run(ext, keptVideo(id, ext), id).changes !== 1) throw new Error(`no VOD ${id} in the library`);
  } finally {
    db.close();
  }
}

/** The app's folder of tools (yt-dlp, ffmpeg), where a stand-in for one goes: the app looks nowhere else first. */
const tools = () => path.join(dataDirs().at(-1), "bin");

/** The line every yt-dlp stand-in of the tests carries (siteVod.mjs, scenarios/download-play.mjs). */
export const YT_DLP_STAND_IN = "stand-in for yt-dlp";

/**
 * Puts the real yt-dlp back in `bin` (the data folder's) where a run that
 * died left a stand-in there: the stand-ins are put back in a `finally`
 * that a killed run never reaches, and one left in place answers every
 * site's lookup in every run after (one sat on a runner for days). The real
 * one moved aside (yt-dlp.e2e-real) comes back; with none, the stand-in is
 * removed, and setup downloads yt-dlp again. And what a stand-in is told to
 * say goes with it (yt-dlp.gone, siteVod.mjs `siteSaysGone`). Says what it
 * did, or null.
 */
export function putBackYtDlp(bin = tools()) {
  const ytDlp = path.join(bin, "yt-dlp");
  const real = path.join(bin, "yt-dlp.e2e-real");
  rmSync(`${ytDlp}.gone`, { force: true });
  if (existsSync(ytDlp) && !isStandIn(ytDlp)) return null;
  if (existsSync(real)) {
    renameSync(real, ytDlp);
    return `put the real yt-dlp back over a test's stand-in in ${bin}`;
  }
  if (!existsSync(ytDlp)) return null;
  rmSync(ytDlp, { force: true });
  return `removed a test's yt-dlp stand-in from ${bin}: setup downloads yt-dlp again`;
}

/** Whether `file` is one of the tests' stand-ins: its first lines, not the whole (the real one is tens of MB). */
function isStandIn(file) {
  const fd = openSync(file, "r");
  try {
    const head = Buffer.alloc(512);
    return head
      .subarray(0, readSync(fd, head, 0, head.length, 0))
      .toString("latin1")
      .includes(YT_DLP_STAND_IN);
  } finally {
    closeSync(fd);
  }
}

/**
 * Empties the data folders but for the tools and models (KEPT). Refuses a
 * folder that holds a library unless E2E_RESET_DATA=1, and the home's own
 * always (refuseOwnLibrary).
 */
export function resetData() {
  refuseOwnLibrary();
  const dirs = [...new Set(dataDirs())];
  const library = dirs.map((d) => path.join(d, "library.sqlite")).find(existsSync);
  if (library && process.env.E2E_RESET_DATA !== "1") {
    throw new Error(`${library} exists: set E2E_RESET_DATA=1 to let the test delete it (and the rest of the library)`);
  }
  for (const dir of dirs) {
    if (!existsSync(dir)) continue;
    for (const name of readdirSync(dir)) {
      if (!KEPT.has(name)) removeForSure(path.join(dir, name));
    }
  }
}

/**
 * Deletes `target` (a file or a folder), trying for up to 20 s: on Windows
 * the last app's WebView2 processes can hold its folder for some seconds
 * after it's gone ("EPERM, Permission denied: ...\EBWebView"), and node's
 * own retries don't always cover that (eleven scenarios failed in a second
 * once, 2026-10-23).
 */
function removeForSure(target) {
  const until = Date.now() + 20_000;
  for (;;) {
    try {
      rmSync(target, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
      return;
    } catch (e) {
      if (Date.now() >= until) throw e;
      Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 250);
    }
  }
}

/**
 * Puts the library and settings release `version` left (`fixtures`'
 * library-<version>.sqlite and settings-<version>.json, made by
 * make-old-library.mjs) in the data folder, each of `places`' placeholders
 * in its files' paths made a folder here ({ "{FIXTURES}": fixtures }).
 */
export function oldLibrary(fixtures, version, places) {
  const dir = dataDirs()[0];
  mkdirSync(dir, { recursive: true });
  const library = path.join(dir, "library.sqlite");
  copyFileSync(path.join(fixtures, `library-${version}.sqlite`), library);
  copyFileSync(path.join(fixtures, `settings-${version}.json`), path.join(dir, "settings.json"));
  const db = new DatabaseSync(library);
  swapFolders(db, places);
  db.close();
}

/** In `bin`, the app's ffmpeg, and where it's moved while a stand-in has its place. */
function ffmpegIn(bin) {
  const exe = process.platform === "win32" ? ".exe" : "";
  return { ffmpeg: path.join(bin, `ffmpeg${exe}`), aside: path.join(bin, `ffmpeg.e2e-real${exe}`) };
}

/**
 * Whether `file`, in the app's ffmpeg's place, is one of the tests'
 * stand-ins: a shell script, or on Windows a small program (drag-promise.mjs
 * builds it). The app's own is a program of tens of MB.
 */
function isFfmpegStandIn(file) {
  if (statSync(file).size > 1 << 20) return false;
  return process.platform === "win32" || readFileSync(file).subarray(0, 9).toString("latin1") === "#!/bin/sh";
}

/**
 * As putBackYtDlp, for a stand-in for ffmpeg (`ffmpegAside`): left in place,
 * every clip of every run after is made by it. With no real one aside it's
 * removed, and the app uses the one on PATH, as it did.
 */
export function putBackFfmpeg(bin = tools()) {
  const { ffmpeg, aside } = ffmpegIn(bin);
  // Windows: stand-ins put out of the way while they still ran (one that does yet is the next run's).
  for (const f of existsSync(bin) ? readdirSync(bin) : []) {
    if (!f.startsWith("ffmpeg.e2e-old-")) continue;
    try {
      rmSync(path.join(bin, f), { force: true });
    } catch {}
  }
  if (existsSync(ffmpeg) && !isFfmpegStandIn(ffmpeg)) return null;
  if (existsSync(aside)) {
    renameSync(aside, ffmpeg);
    return `put the real ffmpeg back over a test's stand-in in ${bin}`;
  }
  if (!existsSync(ffmpeg)) return null;
  rmSync(ffmpeg, { force: true });
  return `removed a test's ffmpeg stand-in from ${bin}`;
}

/**
 * Moves the app's ffmpeg aside in its tools, for a scenario to write a
 * stand-in at `ffmpeg` that passes what it doesn't change on to `real`: the
 * one aside, or PATH's if the app has none of its own. `putBack` ends it. A
 * stand-in a killed run left goes first: it's no real one to move aside. Not
 * over a start of the app: it would take the stand-in for a build behind its
 * pin, and download that in its place (newer_tools.rs).
 */
export function ffmpegAside(bin = tools()) {
  mkdirSync(bin, { recursive: true });
  putBackFfmpeg(bin);
  const { ffmpeg, aside } = ffmpegIn(bin);
  if (existsSync(ffmpeg)) renameSync(ffmpeg, aside);
  const windows = process.platform === "win32";
  const onPath = () =>
    execFileSync(windows ? "where.exe" : "sh", windows ? ["ffmpeg"] : ["-c", "command -v ffmpeg"], { encoding: "utf8" })
      .split(/\r?\n/)[0]
      .trim();
  let away = true;
  return {
    ffmpeg,
    real: existsSync(aside) ? aside : onPath(),
    putBack() {
      if (!away) return;
      away = false;
      // Windows can't delete one that still runs, only move it (deleted by the next putBackFfmpeg).
      if (windows && existsSync(ffmpeg)) renameSync(ffmpeg, path.join(bin, `ffmpeg.e2e-old-${Date.now()}.exe`));
      rmSync(ffmpeg, { force: true });
      if (existsSync(aside)) renameSync(aside, ffmpeg);
    },
  };
}

/**
 * Each of `places`' folders replaced by the other it names ({ from: to })
 * wherever the library `db` has it in a text: a file's path, and the id and
 * link of a VOD that is a file.
 */
export function swapFolders(db, places) {
  for (const { name: table } of db.prepare("SELECT name FROM sqlite_schema WHERE type = 'table'").all()) {
    const columns = db.prepare("SELECT name FROM pragma_table_info(?) WHERE type LIKE '%TEXT%'").all(table);
    for (const { name: column } of columns)
      for (const [from, to] of Object.entries(places))
        db.prepare(`UPDATE "${table}" SET "${column}" = replace("${column}", ?1, ?2) WHERE instr("${column}", ?1)`).run(
          from,
          to,
        );
  }
}
