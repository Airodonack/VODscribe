use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::Instant;

use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::tools::{self, YtDlp};
use crate::{kick, playable};

mod pieces;
mod section;

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct VodInfo {
    /// "youtube", "twitch", "kick", or yt-dlp's extractor name for other sites.
    pub platform: String,
    pub platform_id: String,
    pub url: String,
    pub title: String,
    pub channel: Option<String>,
    /// The channel's login (Twitch's, Kick's slug) or handle, as the site
    /// gives it, beside `channel`, its display name, which can differ (a
    /// Twitch name in another script). The streamer's picture goes by it.
    #[serde(default)]
    pub channel_login: Option<String>,
    /// The channel's page, as the site gives it (yt-dlp's `uploader_url` or
    /// `channel_url`): https on the VOD's own site only (`channel_page`),
    /// for a site whose channels' addresses can't be built from a login.
    #[serde(default)]
    pub channel_url: Option<String>,
    pub duration: Option<f64>,
    pub thumbnail: Option<String>,
    /// YYYY-MM-DD
    pub published: Option<String>,
    /// When the VOD started, as an RFC 3339 time in UTC to the second
    /// (`2026-10-14T18:00:05Z`), if known. As the site gives it here (see
    /// `started_by_site`); the library keeps a better one when the chat gives
    /// one (`db::Db::set_chat_start`).
    #[serde(default)]
    pub started_at: Option<String>,
}

fn platform_of(extractor_key: &str) -> String {
    let key = extractor_key.to_lowercase();
    // Other sites, whose names only start as Kick's and YouTube's do: their
    // videos are kept to play here, as any other site's.
    if ["kicker", "kickstarter", "youtubewebarchive"].contains(&key.as_str()) {
        return key;
    }
    for p in ["youtube", "twitch", "kick"] {
        if key.starts_with(p) {
            return p.to_string();
        }
    }
    key
}

/// What a stream still running is answered with, whether yt-dlp or Kick
/// (`kick::finished`) says it is.
pub(crate) const STILL_LIVE: &str = "That stream is still live. Add it once the VOD is available.";

pub fn parse_info(json: &Value) -> Result<VodInfo> {
    let s = |k: &str| json.get(k).and_then(Value::as_str).map(str::to_string);
    if s("_type").as_deref() == Some("playlist") {
        bail!("That's a playlist or channel link. Paste a link to a single VOD.");
    }
    if json.get("is_live").and_then(Value::as_bool) == Some(true) {
        bail!(STILL_LIVE);
    }
    // Digits only: slicing at byte positions would panic inside a multi-byte character.
    let published = s("upload_date")
        .filter(|d| d.len() == 8 && d.bytes().all(|b| b.is_ascii_digit()))
        .map(|d| format!("{}-{}-{}", &d[..4], &d[4..6], &d[6..]));
    let extractor = s("extractor_key").unwrap_or_default();
    // A Twitch clip's "id" is a number of its own, which Twitch's VOD lookups
    // would take for a VOD's; it goes by its slug instead (see `twitch`).
    let id = if extractor == "TwitchClips" { s("display_id").or_else(|| s("id")) } else { s("id") };
    let url = s("webpage_url").or_else(|| s("original_url")).context("yt-dlp returned no URL")?;
    // The uploader's login and page are the channel's only when the uploader
    // is the channel: a Twitch clip's uploader is whoever clipped it.
    let uploader_is_channel = s("channel").is_none() || s("channel") == s("uploader");
    // The uploader's page first: YouTube's goes by the handle (/@name), its
    // channel_url by the channel's id.
    let channel_url = [s("uploader_url").filter(|_| uploader_is_channel), s("channel_url")]
        .into_iter()
        .flatten()
        .find_map(|page| channel_page(&page, &url));
    Ok(VodInfo {
        platform: platform_of(&extractor),
        platform_id: id.context("yt-dlp returned no video id")?,
        url,
        title: s("title").unwrap_or_else(|| "Untitled".into()),
        channel: s("channel").or_else(|| s("uploader")),
        channel_login: s("uploader_id").filter(|_| uploader_is_channel),
        channel_url,
        duration: json.get("duration").and_then(Value::as_f64),
        thumbnail: s("thumbnail"),
        published,
        started_at: started_by_site(json, &extractor),
    })
}

/// `page` as a channel's page for the VOD at `vod_url`: an https link with a
/// plain host (no user, no port) on the VOD's own site (its host, or one
/// under it, either without "www." or "m."). None for anything else: the
/// info is the site's word, but a link the app offers must go where the VOD
/// came from.
pub fn channel_page(page: &str, vod_url: &str) -> Option<String> {
    fn site(url: &str) -> Option<String> {
        let rest = url.strip_prefix("https://")?;
        let host = rest.split(['/', '?', '#']).next()?.to_ascii_lowercase();
        let plain = !host.is_empty()
            && host.split('.').all(|label| !label.is_empty())
            && host.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-');
        plain.then(|| host.strip_prefix("www.").or_else(|| host.strip_prefix("m.")).unwrap_or(&host).to_string())
    }
    let clean = page.len() <= 2048 && !page.chars().any(|c| c.is_whitespace() || c.is_control() || c == '\\');
    let (own, vods) = (site(page)?, site(vod_url)?);
    (clean && own.contains('.') && (own == vods || own.ends_with(&format!(".{vods}")))).then(|| page.to_string())
}

/// When the site says a VOD started, from yt-dlp's info: a Twitch VOD's
/// `timestamp` (when Twitch made the video, about when the stream began),
/// or a YouTube livestream's `release_timestamp` (when it went live), also
/// while YouTube still makes its video (`post_live`). Not a clip's (when it
/// was clipped), an uploaded video's or another site's: those say when it was
/// put up, not recorded.
fn started_by_site(json: &Value, extractor: &str) -> Option<String> {
    let secs = |k: &str| json.get(k).and_then(Value::as_f64).filter(|t| t.is_finite() && *t > 0.0);
    let started = match extractor {
        "TwitchVod" => secs("timestamp"),
        "Youtube" if matches!(json.get("live_status").and_then(Value::as_str), Some("was_live" | "post_live")) => {
            secs("release_timestamp")
        }
        _ => None,
    };
    started.map(crate::db::utc_time)
}

/// What a link to add leads to: `probe`'s answer (a Kick clip's is all Kick
/// says of it), and for a Kick VOD what yt-dlp doesn't say of it, asked of
/// Kick (`kick::finished`): the picture, and for a VOD not among its channel's
/// 30 newest its title, channel and length too. Without a length its chat can't be fetched, nor its times
/// shown, so such a VOD is only added once Kick has answered.
pub fn look_up(yt_dlp: &YtDlp, url: &str, info_path: &Path, cancel: &AtomicBool) -> Result<VodInfo> {
    let info = probe(yt_dlp, url, info_path, cancel)?;
    let known = info.channel.is_some() && info.duration.is_some_and(|d| d > 0.0);
    if kick::parse_vod_url(url).is_none() || (known && info.thumbnail.is_some()) {
        return Ok(info);
    }
    let link = url.to_string();
    let kick = match crate::net::unless_canceled(cancel, move || kick::finished(&link)) {
        Ok((kick, _)) => kick,
        Err(e) if known && !crate::is_canceled(&e) => {
            eprintln!("Kick VOD {}'s picture: {e:#}", info.platform_id);
            return Ok(info);
        }
        Err(e) => return Err(e),
    };
    Ok(VodInfo {
        // yt-dlp makes a title up where it has no channel either.
        title: if info.channel.is_some() { info.title } else { kick.title },
        channel: info.channel.or(kick.channel),
        channel_login: info.channel_login.or(kick.channel_login),
        duration: info.duration.filter(|d| *d > 0.0).or(kick.duration),
        thumbnail: info.thumbnail.or(kick.thumbnail),
        published: info.published.or(kick.published),
        ..info
    })
}

/// Fetches metadata and saves yt-dlp's info JSON to `info_path`, so the later
/// download reuses it instead of resolving the URL a second time. A Kick
/// clip is asked of Kick alone (`kick::clip`), as yt-dlp can't read those.
/// `cancel` stops it (yt-dlp can take a while to look a link up).
pub fn probe(yt_dlp: &YtDlp, url: &str, info_path: &Path, cancel: &AtomicBool) -> Result<VodInfo> {
    if kick::parse_clip_url(url).is_some() {
        let (info, raw) = from_kick(yt_dlp, url, kick::clip, cancel)?;
        crate::fresh::write(info_path, raw)?;
        return Ok(info);
    }
    let (info, raw) = match dump_json(yt_dlp.command(), url, cancel) {
        // What the app won't add of what yt-dlp read (a stream still live)
        // isn't asked of Kick again.
        Ok((json, raw)) => (parse_info(&json)?, raw),
        // yt-dlp couldn't read a Kick VOD's link, as its releases before
        // Kick's new VODs can't. Resolve it ourselves and have yt-dlp treat
        // the manifest as a plain HLS stream. Kick's own answer says best why
        // it can't be had.
        Err(e) if kick::parse_vod_url(url).is_some() && !crate::is_canceled(&e) => {
            from_kick(yt_dlp, url, kick::finished, cancel)?
        }
        Err(e) => return Err(e),
    };
    crate::fresh::write(info_path, raw)?;
    Ok(info)
}

/// The details of the Kick VOD or clip at `url`, and yt-dlp's of its stream,
/// where `ask` (`kick::finished`, `kick::clip`) says that is.
fn from_kick(
    yt_dlp: &YtDlp,
    url: &str,
    ask: fn(&str) -> Result<(VodInfo, String)>,
    cancel: &AtomicBool,
) -> Result<(VodInfo, Vec<u8>)> {
    let link = url.to_string();
    let (info, stream) = crate::net::unless_canceled(cancel, move || ask(&link))?;
    // Checked like any link, which leaves a plain host to compare exactly.
    let stream = crate::net::public_url(&stream)?;
    if !is_kick_host(&stream) {
        bail!("Kick answered with a stream somewhere other than Kick.");
    }
    // A plain HLS stream, which only the generic extractor reads; the link is
    // Kick's own answer, not one pasted in.
    Ok((info, dump_json(yt_dlp.command_any_extractor(), &stream, cancel)?.1))
}

/// Whether `url` (as `net::public_url` returns it) is https on kick.com or a subdomain.
fn is_kick_host(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else { return false };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host = authority.rsplit_once('@').map_or(authority, |(_, h)| h).split(':').next().unwrap_or_default();
    host == "kick.com" || host.ends_with(".kick.com")
}

/// yt-dlp's details of the video at `url`. A channel or playlist answers as
/// one without its videos (`--playlist-items 0`): it's refused (`parse_info`),
/// and looking up each of its videos first took minutes, and failed at one
/// that's private.
fn dump_json(mut cmd: std::process::Command, url: &str, cancel: &AtomicBool) -> Result<(Value, Vec<u8>)> {
    cmd.args(["-J", "--no-playlist", "--playlist-items", "0", "--no-warnings", "--", url])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = tools::spawn(&mut cmd).context("run yt-dlp")?;
    let _tracked = child.track();
    let read = |mut pipe: Box<dyn std::io::Read + Send>| {
        std::thread::spawn(move || {
            let mut out = Vec::new();
            let _ = pipe.read_to_end(&mut out);
            out
        })
    };
    let stdout = read(child.stdout.take().unwrap());
    let stderr = read(child.stderr.take().unwrap());
    // Polled, so a stop takes effect while yt-dlp is still looking.
    let status = loop {
        if cancel.load(Ordering::Relaxed) {
            child.kill_tree();
            return Err(crate::Canceled.into());
        }
        if let Some(status) = child.try_wait()? {
            break status;
        }
        std::thread::sleep(tools::STOP_POLL);
    };
    let (stdout, stderr) = (stdout.join().unwrap_or_default(), stderr.join().unwrap_or_default());
    if !status.success() {
        bail!("{}", clean_error(&String::from_utf8_lossy(&stderr)));
    }
    let json = serde_json::from_slice(&stdout).context("parse yt-dlp output")?;
    Ok((json, stdout))
}

const PROGRESS: &str = "[vodscribe]";
const FILE: &str = "[vodscribe-file]";
/// The bitrate (kbit/s) of what's to be downloaded, printed once it's chosen.
const RATE: &str = "[vodscribe-rate]";

/// What to download: the smallest stream that carries audio, to transcribe;
/// or a video to keep and play here, chosen by a yt-dlp format selection
/// (`playable::Playable::selector`), its streams merged with `ffmpeg`.
#[derive(Clone, Copy)]
pub enum Wanted<'a> {
    Audio,
    Video {
        selector: &'a str,
        ffmpeg: &'a Path,
    },
    /// Only `start`..`end` seconds of a video (a clip), in an MP4; or, if
    /// `matroska`, in Matroska, which can be read while it's written (`mkv`).
    /// `ffmpeg` reads it from the site: one from `tools::ffmpeg_for_links`.
    /// With `sound_only`, the picture isn't written (a stretch to transcribe,
    /// from `audio_selector`). With `to_end`, `end` is where the site says the
    /// video ends, and what there is past that is downloaded too (`PAST_END`).
    Section {
        selector: &'a str,
        ffmpeg: &'a Path,
        start: f64,
        end: f64,
        to_end: bool,
        matroska: bool,
        sound_only: bool,
    },
}

impl Wanted<'_> {
    /// How long it is, for a section.
    fn section(&self) -> Option<f64> {
        match self {
            Wanted::Section { start, end, .. } => Some(end - start),
            _ => None,
        }
    }
}

/// How far past the end its site gives a video is downloaded, in seconds.
/// Sites give lengths in whole seconds, up to a second or so short (by their
/// videos: Twitch, Kick, YouTube and Dailymotion). No further: a stream still
/// on has no end.
const PAST_END: f64 = 10.0;

/// The smallest stream that carries audio: audio-only when offered (YouTube,
/// Twitch), otherwise the lowest quality muxed stream. Web streams only.
pub fn audio_selector() -> String {
    format!("{}/{}", playable::with_web("ba"), playable::with_web("w"))
}

/// yt-dlp's arguments for the ffmpeg writing a section: dropping what's
/// before its start (`drop_before`), in Matroska, without the picture.
fn section_output(drop_before: bool, matroska: bool, sound_only: bool) -> Vec<String> {
    let options: Vec<&str> = [(drop_before, "-ss 0"), (matroska, "-f matroska"), (sound_only, "-vn")]
        .into_iter()
        .filter_map(|(on, option)| on.then_some(option))
        .collect();
    if options.is_empty() {
        return Vec::new();
    }
    vec!["--downloader-args".into(), format!("ffmpeg_o:{}", options.join(" "))]
}

/// ffmpeg's arguments for files it reads after a download (merging, fixing
/// up), and nothing else: the app's lists, with picture decoders, which
/// merging needs to read a video's format.
fn ffmpeg_reading_files() -> String {
    format!(
        "ffmpeg_i:-format_whitelist {} -codec_whitelist {},{} -protocol_whitelist file",
        tools::FFMPEG_FORMATS,
        tools::FFMPEG_AUDIO,
        tools::FFMPEG_PICTURE
    )
}

/// ffmpeg's arguments for a stream it reads from a site: over https only
/// (`section_protocols`; no local files, nor plain http), through `proxy` if
/// there's one, and only the formats and codecs the app reads anyway, HLS
/// playlists among them.
fn ffmpeg_reading_links(proxy: Option<&OsStr>) -> String {
    format!(
        "ffmpeg_i:-protocol_whitelist {} -format_whitelist {},hls -codec_whitelist {},{}",
        section_protocols(proxy),
        tools::FFMPEG_FORMATS,
        tools::FFMPEG_AUDIO,
        tools::FFMPEG_PICTURE
    )
}

/// What ffmpeg may read a section's stream over: https, `crypto`, which it
/// reads pieces encrypted with a key through (AES-128 HLS), over https too,
/// and `httpproxy`, its own protocol for https behind a `proxy`. That only
/// there: a playlist can name it too, and with it any host on the local
/// network.
fn section_protocols(proxy: Option<&OsStr>) -> &'static str {
    if proxy.is_some_and(|proxy| !proxy.is_empty()) { "https,tls,tcp,crypto,httpproxy" } else { "https,tls,tcp,crypto" }
}

/// Has the ffmpeg that yt-dlp (`cmd`) hands streams to read them through the
/// proxy yt-dlp itself reads https links through, by the environment `var`,
/// and returns it, if there's one. ffmpeg looks at `http_proxy` alone, and at
/// `no_proxy` only in small letters. It takes only an `http://` proxy: past
/// any other it connects directly, so another is an error.
fn stream_proxy(cmd: &mut Command, var: impl Fn(&str) -> Option<OsString>) -> Result<Option<OsString>> {
    // The name in small letters counts first, even when it's set to nothing.
    let either = |name: &str| var(name).or_else(|| var(&name.to_uppercase())).filter(|v| !v.is_empty());
    let without = either("no_proxy");
    if let Some(sites) = &without {
        cmd.env("no_proxy", sites);
    }
    // yt-dlp's own order for an https link.
    let Some(mut proxy) = ["https_proxy", "http_proxy", "all_proxy"].into_iter().find_map(either) else {
        return Ok(None);
    };
    if without.is_some_and(|sites| sites == "*") {
        return Ok(None);
    }
    // One without a scheme is an HTTP one.
    if !proxy.to_string_lossy().contains("://") {
        let mut whole = OsString::from("http://");
        whole.push(&proxy);
        proxy = whole;
    }
    if !proxy.to_string_lossy().starts_with("http://") {
        bail!(PROXY_NOT_HTTP);
    }
    cmd.env("http_proxy", &proxy);
    Ok(Some(proxy))
}

/// The message when a section can't be read through the computer's proxy.
const PROXY_NOT_HTTP: &str = "VODscribe can download part of a VOD only through an http:// proxy, and this computer uses \
                              another kind. Set one in https_proxy.";

/// `download`, probing `url` again (into `info_path`) and trying once more if
/// the site refuses: the probe's media URLs are tied to a session the site may
/// have soured on (YouTube answers 403 past the first kilobyte of such URLs),
/// and a new probe is a new session. The file is on the disk itself, whole
/// (`db::flush_file`: seconds, perhaps, so call it with no lock held).
pub fn download_or_reprobe(
    yt_dlp: &YtDlp,
    url: &str,
    info_path: &Path,
    out_stem: &Path,
    wanted: Wanted,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(f64),
) -> Result<PathBuf> {
    let file = match download_with(false, yt_dlp, info_path, out_stem, wanted, cancel, &mut on_progress) {
        Err(e) if is_refused(&e) => {
            probe(yt_dlp, url, info_path, cancel)?;
            download(yt_dlp, info_path, out_stem, wanted, cancel, on_progress)
        }
        result => result,
    }?;
    // Before the library or the file's name says it's there: what's there is
    // taken as whole from then on, and a power cut in the half minute the
    // system may take to write it out left it empty or cut short.
    crate::db::flush_file(&file)?;
    Ok(file)
}

/// How yt-dlp waits before it asks again after a connection failed (or the
/// site did): 1, 2, 4 and 8 seconds, then 10 each time, over a minute in all.
/// It asks ten times, and told nothing it asks them all at once, so a few
/// seconds without a network failed a download.
const RETRY_SLEEP: [&str; 2] = ["--retry-sleep", "http:exp=1:10"];

/// The message when yt-dlp is needed and missing.
pub const NO_YT_DLP: &str = "The video downloader isn't installed yet.";

/// Downloads what's `wanted`, reporting a 0..1 fraction. Returns the path of
/// the downloaded file, which is all of it: a whole download that comes in
/// pieces fails at the first it can't get, unless that's one the site hasn't
/// got (`pieces::Lacking`), and a section that comes in with some missing,
/// breaks off or stops coming in is downloaded once more, then fails, unless
/// that's how the site has it (`section::Missing::is_the_sites`). An interrupted
/// download resumes, and a finished one is reused, when called again with
/// the same `out_stem`; a section starts over. A link among its files is
/// taken away first, never written through.
pub fn download(
    yt_dlp: &YtDlp,
    info_path: &Path,
    out_stem: &Path,
    wanted: Wanted,
    cancel: &AtomicBool,
    on_progress: impl FnMut(f64),
) -> Result<PathBuf> {
    download_with(true, yt_dlp, info_path, out_stem, wanted, cancel, on_progress)
}

/// `download`, with details looked up just now (`fresh`) or a while ago. A
/// piece refused then may be one whose address has run out, so it isn't gone
/// past, nor taken for the end of a section, but refused, for a new look-up
/// to tell.
fn download_with(
    fresh: bool,
    yt_dlp: &YtDlp,
    info_path: &Path,
    out_stem: &Path,
    wanted: Wanted,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(f64),
) -> Result<PathBuf> {
    // yt-dlp checks who it reads from; the ffmpeg it hands a section to may not.
    if let Wanted::Section { ffmpeg, .. } = wanted
        && !tools::may_read_links(yt_dlp.bin_dir(), ffmpeg)
    {
        bail!(tools::UNCHECKED);
    }
    // How often each piece the site may lack couldn't be got.
    let mut lacking = HashMap::new();
    let mut count = None;
    // What the section before lacked.
    let mut before: Option<section::Missing> = None;
    let mut cut_off = false;
    loop {
        let mut ran = run(yt_dlp, info_path, out_stem, wanted, cancel, &mut on_progress)?;
        if ran.stalled {
            // Stopped as it ended, it may have left a file, which isn't whole.
            if let Some(file) = finished_file(out_stem) {
                crate::fresh::remove(&file)?;
            }
            if std::mem::replace(&mut cut_off, true) {
                bail!(CUT_OFF);
            }
            continue;
        }
        if ran.ended_well {
            // The printed path is the reliable way to find the file; if it got lost,
            // the finished download is still the one file named after `out_stem`.
            let file = ran.file.or_else(|| finished_file(out_stem));
            let file = file.context("yt-dlp finished without producing a file")?;
            let why = ran.heard.why.take();
            let Some(missing) = wanted.section().and_then(|length| ran.heard.missing(&file, length)) else {
                return Ok(file);
            };
            eprintln!("{} came in with some missing: {missing:?}", tools::shown(&file));
            if before.as_ref().is_some_and(|before| missing.is_the_sites(before, fresh)) {
                return Ok(file);
            }
            // Or it would be used as it is the next time.
            crate::fresh::remove(&file)?;
            if before.replace(missing).is_some() {
                bail!(cut_off_by(why));
            }
            continue;
        }
        if ran.heard.cut_off() {
            if std::mem::replace(&mut cut_off, true) {
                bail!(cut_off_by(ran.heard.why));
            }
            continue;
        }
        // Said only as pieces come in, which none may the second time.
        count = ran.pieces.or(count);
        if let Some(piece) = pieces::gave_up(out_stem, &ran.log, count)? {
            if piece.refused && !fresh {
                bail!(REFUSED);
            }
            let goes = lacking.entry(piece.at()).or_insert(0);
            *goes += 1;
            if *goes <= 2 {
                // It may be refused for a moment only: once more from there first.
                if *goes == 2 {
                    piece.go_past()?;
                }
                continue;
            }
        }
        ran.log.extend(ran.heard.why.map(|why| format!("ERROR: {why}")));
        return Err(failed(&ran.log));
    }
}

/// The message when a section's download breaks off partway each time.
const CUT_OFF: &str = "The download was cut off partway. Check your internet connection and try again.";

/// `CUT_OFF`, or what the site answered instead of the rest, if that's `why`.
fn cut_off_by(why: Option<String>) -> String {
    let answered = why.filter(|why| why.starts_with("HTTP error "));
    answered.map_or(CUT_OFF.into(), |why| clean_error(&format!("ERROR: {why}")))
}

/// What a run of yt-dlp came to.
struct Ran {
    ended_well: bool,
    /// The file it says it made.
    file: Option<PathBuf>,
    /// What it said, but for its progress.
    log: Vec<String>,
    /// How many pieces the file it was downloading comes in, if it does.
    pieces: Option<u32>,
    /// What ffmpeg said, downloading a section.
    heard: section::Heard,
    /// Stopped, with nothing more of the section coming in, or some of it
    /// lost on the way.
    stalled: bool,
}

/// Runs yt-dlp once for `download`.
fn run(
    yt_dlp: &YtDlp,
    info_path: &Path,
    out_stem: &Path,
    wanted: Wanted,
    cancel: &AtomicBool,
    on_progress: &mut impl FnMut(f64),
) -> Result<Ran> {
    let template = format!(
        "download:{PROGRESS} %(progress.downloaded_bytes)s %(progress.total_bytes)s \
         %(progress.total_bytes_estimate)s %(progress.fragment_index)s %(progress.fragment_count)s"
    );
    let mut cmd = yt_dlp.command();
    cmd.arg("--load-info-json").arg(info_path);
    let proxy = stream_proxy(&mut cmd, |name| std::env::var_os(name));
    let audio = audio_selector();
    match wanted {
        // Audio-only when offered (YouTube, Twitch); otherwise the lowest quality muxed stream.
        // HLS downloads aren't remuxed: only the audio is used, and ffmpeg reads the raw stream.
        // Web streams only, fetched by yt-dlp itself, as for video. HLS it
        // can't read (some encrypted streams) it hands to an ffmpeg all the
        // same, whichever it finds, with nothing to stop a playlist sending it
        // to an address on the local network: that one reads files only.
        Wanted::Audio => cmd
            .args(["-f", &audio, "--fixup", "never", "--downloader", "m3u8:native"])
            .args(pieces::GIVE_UP)
            .arg("--downloader-args")
            .arg(ffmpeg_reading_files()),
        // Kept to play: video and audio in one MP4, which every webview reads;
        // a single file in a container none read (Flash video, QuickTime) is
        // rewrapped as one.
        // yt-dlp's own ffmpeg runs (merging, fixing up HLS) read what the site
        // sent, so they get the app's lists too, with picture decoders, which
        // merging needs to read a video's format; and HLS is fetched by
        // yt-dlp itself. What it can't read (as for the sound) this ffmpeg
        // fetches as it does a section, if it checks who it reads from and
        // can use the computer's proxy.
        Wanted::Video { selector, ffmpeg } => cmd
            .args(["-f", selector, "--merge-output-format", "mp4", "--remux-video", "flv>mp4/mov>mp4"])
            .args(["--downloader", "m3u8:native"])
            .args(pieces::GIVE_UP)
            .arg("--downloader-args")
            .arg(match &proxy {
                Ok(proxy) if tools::may_read_links(yt_dlp.bin_dir(), ffmpeg) => ffmpeg_reading_links(proxy.as_deref()),
                _ => ffmpeg_reading_files(),
            })
            .arg("--postprocessor-args")
            .arg(ffmpeg_reading_files())
            .arg("--ffmpeg-location")
            .arg(ffmpeg),
        // A section is the one download yt-dlp always hands to ffmpeg, which
        // seeks in the stream itself.
        // Matroska keeps what ffmpeg's seek reads before `start` (from the
        // keyframe before it), where MP4 hides it, so the file's 0 wouldn't be
        // `start`: it's dropped (`-ss 0` on the output).
        // yt-dlp ends every section where the site says the video does,
        // whatever's asked for (`inf` too), so the last one's length is said
        // to ffmpeg itself, after yt-dlp's own: of two `-t`, the later counts.
        Wanted::Section { selector, ffmpeg, start, end, to_end, matroska, sound_only } => cmd
            .args(["-f", selector, "--merge-output-format", "mp4"])
            .arg("--download-sections")
            .arg(format!("*{start:.3}-{end:.3}"))
            .arg("--downloader-args")
            .arg(format!(
                "{} {}{}",
                ffmpeg_reading_links(proxy?.as_deref()),
                section::OPTIONS,
                if to_end { format!(" -t {:.3}", end - start + PAST_END) } else { String::new() }
            ))
            // (From the VOD's start there's nothing before to drop, and the
            // copy, which can only start at a keyframe, would lose the first
            // one, a hair before 0, and the picture till the next.)
            // Sound only: the picture isn't written.
            .args(section_output(matroska && start > 0.0, matroska, sound_only))
            .arg("--postprocessor-args")
            .arg(ffmpeg_reading_files())
            .arg("--ffmpeg-location")
            .arg(ffmpeg),
    };
    // A section is downloaded by ffmpeg, which yt-dlp reports nothing of until
    // it's done; its progress is gauged from the part files' growth against
    // the size the stream's bitrate makes of its length.
    let section = wanted.section();
    if section.is_some() {
        cmd.args(["--print", &format!("before_dl:{RATE}%(tbr)s")]);
    }
    let mut expected: Option<f64> = None;
    cmd.args(["-N", "8", "--no-mtime", "--newline", "--progress"])
        .args(["--progress-template", &template])
        .args(RETRY_SLEEP)
        // A runaway download (a stream that never ends) stops instead of filling the disk.
        .args(["--max-filesize", "40G"])
        .args(["--print", &format!("after_move:{FILE}%(filepath)s"), "-o"])
        .arg(format!("{}.%(ext)s", out_stem.display()))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    crate::fresh::clear_links(out_stem)?;
    pieces::settle(out_stem)?;
    let mut child = tools::spawn(&mut cmd).context("start yt-dlp")?;
    let _tracked = child.track();

    // Where progress lands depends on yt-dlp's flags, so read both streams.
    let (tx, rx) = mpsc::channel::<String>();
    let readers = [
        tools::send_lines(child.stdout.take().unwrap(), tx.clone()),
        tools::send_lines(child.stderr.take().unwrap(), tx),
    ];

    let mut file = None;
    let mut log = Vec::new();
    let mut count = None;
    let mut heard = section::Heard::default();
    let mut coming = section::Coming::new(Instant::now());
    let mut stalled = false;
    loop {
        // Wake regularly so a stop takes effect even while yt-dlp is quiet.
        let line = match rx.recv_timeout(tools::STOP_POLL) {
            Ok(line) => line,
            Err(mpsc::RecvTimeoutError::Timeout) => String::new(),
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        };
        if cancel.load(Ordering::Relaxed) {
            child.kill_tree();
            return Err(crate::Canceled.into());
        }
        if let Some(bytes) = expected {
            let written = part_bytes(out_stem);
            if written > 0 {
                on_progress((written as f64 / bytes).min(0.98));
            }
        }
        if heard.broke_off(Instant::now()) {
            child.kill_tree();
            stalled = true;
            break;
        }
        if line.is_empty() {
            continue;
        }
        if let Some(rate) = line.strip_prefix(RATE) {
            // kbit/s for the section's seconds; a format without a bitrate stays unknown.
            expected = rate.trim().parse::<f64>().ok().filter(|r| *r > 0.0).zip(section).map(|(r, s)| r * 125.0 * s);
            continue;
        }
        if let Some(rest) = line.strip_prefix(PROGRESS) {
            if let Some(f) = parse_progress(rest) {
                on_progress(f);
            }
            count = rest.split_whitespace().nth(4).and_then(|n| n.parse().ok()).or(count);
        } else if let Some(said) = line.strip_prefix(FILE) {
            let said = PathBuf::from(said.trim());
            if said.parent() == out_stem.parent() && said.is_file() {
                file = Some(said);
            }
        } else if let Some(said) = section::said(&line).filter(|_| section.is_some()) {
            // Not kept: a stream with something wrong in it can have it say
            // so of each frame.
            heard.hear(said);
            if coming.stalls(said, Instant::now(), || part_bytes(out_stem)) {
                child.kill_tree();
                stalled = true;
                break;
            }
        } else {
            log.push(line);
        }
    }
    for r in readers {
        let _ = r.join();
    }
    Ok(Ran { ended_well: child.wait()?.success(), file, log, pieces: count, heard, stalled })
}

/// Whether a file `has` seconds long, meant to be `of` seconds, lacks some:
/// more than the last frame's start and a site rounding a VOD's length
/// account for.
pub(crate) fn is_short(has: f64, of: f64) -> bool {
    has < of - (of / 100.0).max(5.0)
}

/// Deletes the finished download to `out_stem` of a VOD `duration` seconds
/// long, if it's shorter than that: till 0.7.3 one whose site stopped
/// answering partway could end so, and would now be used as all of it.
pub fn drop_short(ffmpeg: &Path, out_stem: &Path, duration: Option<f64>) -> Result<()> {
    let Some((file, duration)) = finished_file(out_stem).zip(duration) else { return Ok(()) };
    let has = crate::local::probe(ffmpeg, &file, &AtomicBool::new(false)).ok().and_then(|info| info.duration);
    if let Some(has) = has.filter(|has| is_short(*has, duration)) {
        eprintln!("{} has {has} s of {duration}, so it's downloaded again", tools::shown(&file));
        crate::fresh::remove(&file)?;
    }
    Ok(())
}

/// Bytes in the part files of a download to `out_stem` (`<stem>.….part`).
fn part_bytes(out_stem: &Path) -> u64 {
    part_files(out_stem).iter().map(|(_, len)| len).sum()
}

/// The numbers `<n>` that folder `dir` has part files of downloads to
/// (`<n>.….part`): `part_files`, for many asked at once.
pub(crate) fn numbered_parts(dir: &Path) -> HashSet<i64> {
    let Ok(entries) = std::fs::read_dir(dir) else { return HashSet::new() };
    let number = |e: &std::fs::DirEntry| {
        let name = e.file_name();
        let name = name.to_string_lossy();
        let (stem, _) = name.split_once('.').filter(|_| name.ends_with(".part"))?;
        let number: i64 = stem.parse().ok()?;
        // As it's written, which `007` and `+7` aren't.
        (number.to_string() == stem && e.metadata().is_ok_and(|m| m.is_file())).then_some(number)
    };
    entries.flatten().filter_map(|e| number(&e)).collect()
}

/// The part files of a download to `out_stem` (`<stem>.….part`), with their sizes.
pub fn part_files(out_stem: &Path) -> Vec<(PathBuf, u64)> {
    let (Some(dir), Some(stem)) = (out_stem.parent(), out_stem.file_name().and_then(|n| n.to_str())) else {
        return Vec::new();
    };
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    entries
        .flatten()
        .filter(|e| {
            let name = e.file_name();
            let name = name.to_string_lossy();
            name.strip_prefix(stem).is_some_and(|r| r.starts_with('.')) && name.ends_with(".part")
        })
        .filter_map(|e| Some((e.path(), e.metadata().ok().filter(|m| m.is_file())?.len())))
        .collect()
}

/// The finished download for `out_stem` (`<stem>.<ext>`), ignoring yt-dlp's
/// partial and metadata files, if there's exactly one.
fn finished_file(out_stem: &Path) -> Option<PathBuf> {
    let (dir, stem) = (out_stem.parent()?, out_stem.file_name()?.to_str()?);
    let mut found = std::fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).filter(|p| {
        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
        p.is_file()
            && name.strip_prefix(stem).and_then(|r| r.strip_prefix('.')).is_some_and(|ext| !ext.contains('.'))
            && !name.ends_with(".part")
            && !name.ends_with(".ytdl")
    });
    let file = found.next()?;
    found.next().is_none().then_some(file)
}

fn parse_progress(rest: &str) -> Option<f64> {
    let v: Vec<Option<f64>> = rest.split_whitespace().map(|s| s.parse().ok()).collect();
    let get = |i: usize| v.get(i).copied().flatten().filter(|x| *x > 0.0);
    let done = get(0);
    if let (Some(d), Some(t)) = (done, get(1).or(get(2))) {
        return Some((d / t).min(1.0));
    }
    // Fragmented (HLS) downloads often only know fragment counts.
    match (get(3), get(4)) {
        (Some(i), Some(n)) => Some((i / n).min(1.0)),
        _ => None,
    }
}

/// What a download failed with, from what yt-dlp said of it (`clean_error`):
/// the system's own error if the disk is full, which the download can wait
/// out (`db::unsaved`). It's told by its number too, as the words can be in
/// the computer's language.
fn failed(log: &[String]) -> anyhow::Error {
    let why = clean_error(&log.join("\n"));
    let full = ["No space left on device", "[Errno 28]", "[WinError 112]"];
    if log.iter().any(|line| line.starts_with("ERROR: ") && full.iter().any(|said| line.contains(said))) {
        return std::io::Error::new(std::io::ErrorKind::StorageFull, why).into();
    }
    anyhow!(why)
}

/// Turns yt-dlp's stderr into a message for people: a plain sentence for the
/// common failures, otherwise its last ERROR line, as it can say one for each
/// of hundreds of pieces (the end of its log goes to stderr).
pub(crate) fn clean_error(stderr: &str) -> String {
    clean_error_of("video", stderr)
}

/// `clean_error`, for `what` was being got.
pub(crate) fn clean_error_of(what: &str, stderr: &str) -> String {
    eprintln!("yt-dlp: {}", tools::last_lines(stderr, 10));
    let errors: Vec<&str> = stderr.lines().filter_map(|l| l.strip_prefix("ERROR: ")).collect();
    let all = if errors.is_empty() { tools::last_lines(stderr, 3) } else { errors.join("\n") };
    if let Some(known) = friendly(strip_tag(&all)) {
        return known.to_string();
    }
    let raw = errors.last().map_or(all, |last| tools::hide_home(last));
    format!("Couldn't get this {what}: {}", strip_tag(&raw))
}

/// Drops yt-dlp's "[extractor] video-id: " prefix, when the message starts with one.
fn strip_tag(raw: &str) -> &str {
    let Some(rest) = raw.strip_prefix('[').and_then(|r| r.split_once("] ")).map(|(_, rest)| rest) else {
        return raw;
    };
    rest.split_once(": ").filter(|(id, _)| !id.contains(' ')).map_or(rest, |(_, msg)| msg)
}

/// yt-dlp got an HTTP 403 for the media. YouTube ties its media URLs to the
/// session that produced them and sometimes limits a session to tiny ranges,
/// so a download that was refused usually works from a fresh probe.
pub const REFUSED: &str = "The site refused the download. Updating the video downloader in Settings often fixes this.";

/// The message when who answered isn't the site, by its certificate.
pub(crate) const NOT_THE_SITE: &str = "Something else answered in the site's place, so VODscribe didn't use it. A \
     security program, or a work or school network that reads web traffic, can do that.";

/// Whether `e` is the media being refused (`REFUSED`), which a new probe may fix.
pub fn is_refused(e: &anyhow::Error) -> bool {
    e.chain().any(|c| c.to_string() == REFUSED)
}

/// The message when a site couldn't be reached.
pub const NO_CONNECTION: &str = "Couldn't connect. Check your internet connection and try again.";

/// Whether `e` is a site that couldn't be reached (`NO_CONNECTION`): it says
/// nothing of the video, and is worth trying again later as it is.
pub fn is_offline(e: &anyhow::Error) -> bool {
    e.chain().any(|c| c.to_string() == NO_CONNECTION)
}

/// A plain sentence for the failures people actually hit, from the message
/// with its "[extractor] id:" prefix already removed.
fn friendly(msg: &str) -> Option<&'static str> {
    let m = msg.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| m.contains(w));
    let status = m.split("http error ").nth(1).and_then(|rest| rest.get(..3)).and_then(|code| code.parse::<u16>().ok());
    Some(match status {
        Some(404 | 410) => "That video isn't available. It may have been deleted or made private.",
        Some(429) => "The site is limiting downloads right now. Try again in a little while.",
        Some(403) => REFUSED,
        Some(500..=599) => "The site is having problems right now. Try again later.",
        _ if has(&["unsupported url", "is not a valid url", "no suitable extractor"]) => {
            "VODscribe can't use that link: it isn't a site the video downloader knows. Paste a link to a video page."
        }
        _ if has(&["no such option"]) => "The video downloader is out of date. Update it in Settings, then try again.",
        _ if has(&["private video", "video is private"]) => "That video is private.",
        _ if has(&[
            "members-only",
            "join this channel",
            "subscriber-only",
            "subscribers-only",
            "only available to subscribers",
        ]) =>
        {
            "That video is only for channel members or subscribers, so VODscribe can't get it."
        }
        _ if has(&["confirm your age", "age-restricted", "age restricted"]) => {
            "That video is age-restricted, so VODscribe can't get it."
        }
        _ if has(&["certificate_verify_failed"]) => NOT_THE_SITE,
        _ if has(&["not a bot"]) => "YouTube is asking to check that you're not a bot. Try again in a little while.",
        // After the specific cases: yt-dlp adds its sign-in hint ("Use
        // --cookies…") to private and age-restricted videos too.
        _ if has(&["--cookies", "logged-in", "log in to", "login required", "sign in to view"]) => {
            "That site wants you signed in to get this video, and VODscribe doesn't sign in to sites."
        }
        _ if has(&["requested format is not available"]) => {
            "The site has no form of that video VODscribe can download."
        }
        _ if has(&[
            "video unavailable",
            "video is unavailable",
            "has been removed",
            "does not exist",
            "no longer available",
        ]) =>
        {
            "That video isn't available. It may have been deleted or made private."
        }
        _ if has(&[
            "timed out",
            "name resolution",
            "failed to resolve",
            "network is unreachable",
            "connection refused",
            "connection reset",
            "connection aborted",
            "remote end closed",
            "more expected",
            // Its reason follows in the system's own words, which on Windows are its language's.
            "failed to establish a new connection",
        ]) =>
        {
            NO_CONNECTION
        }
        // yt-dlp goes on past a piece the site didn't give, then misses its file.
        _ if has(&["[errno 2]"]) && has(&["part-frag"]) => CUT_OFF,
        _ => return None,
    })
}

#[cfg(test)]
mod tests;
