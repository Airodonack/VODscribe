use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, SystemTime};

use anyhow::{Context, Result, bail};
use serde::Deserialize;

use crate::Paths;
use crate::db::{Db, Status, VideoLeft, Vod};
use crate::fetch;
use crate::footage;
use crate::stretches::Stretch;
use crate::tools::{self, YtDlp};
use crate::transcript::{Segment, Segmenter, Word};

/// Stream URLs in a saved info JSON expire (YouTube's after about 6 hours, others
/// sooner), so a download that starts later than this probes the VOD again.
const INFO_MAX_AGE: Duration = Duration::from_secs(30 * 60);

pub struct Tools<'a> {
    /// Not needed for local files.
    pub yt_dlp: Option<&'a YtDlp>,
    pub ffmpeg: &'a Path,
}

/// How to launch a `vodscribe-worker` process.
#[derive(Clone, Debug)]
pub struct WorkerSpec {
    pub program: PathBuf,
    /// Recorded on the VOD, so transcripts from older models can be flagged.
    pub model_id: &'static str,
    pub model_dir: PathBuf,
    /// "cpu" or "cuda".
    pub provider: &'static str,
    /// Chunks per decode call; see `asr::Parallelism::batch`.
    pub batch: usize,
    /// Extra directories for the dynamic linker (the GPU pack's libraries).
    pub lib_dirs: Vec<PathBuf>,
}

pub struct Transcription {
    pub worker: WorkerSpec,
    /// Used if `worker` fails, e.g. the GPU runs out of memory.
    pub fallback: Option<WorkerSpec>,
}

/// Something worth telling the user that isn't an error.
pub type Notice<'a> = &'a mut dyn FnMut(String);

/// Where `audio_for` found a stretch's audio.
#[derive(Debug, PartialEq)]
pub enum Source {
    /// The VOD's whole audio: its file on this computer or its kept video
    /// (`downloaded` false), or audio in the work dir, found there from
    /// another request or downloaded now (`downloaded`).
    Whole { path: PathBuf, downloaded: bool },
    /// A section downloaded for the stretch alone, its 0 at `start`.
    Section { path: PathBuf, start: f64 },
}

impl Source {
    /// The audio to transcribe from.
    pub fn audio(self) -> Audio {
        match self {
            Source::Whole { path, .. } => Audio { path, offset: 0.0 },
            Source::Section { path, start } => Audio { path, offset: start },
        }
    }
}

/// Deletes request `stretch_id`'s section of audio, and any part of one.
pub fn remove_section(paths: &Paths, vod_id: i64, stretch_id: i64) {
    let stem = paths.source_section_stem(vod_id, stretch_id);
    remove_work_prefix(&paths.work(), &stem.file_name().unwrap_or_default().to_string_lossy());
}

/// Gets the audio to transcribe `stretch` from, the first way that works:
///
/// 1. a file on this computer, or the VOD's kept video, read in place (the
///    worker reads just the stretch of it);
/// 2. the VOD's whole audio, already in the work dir for another request;
/// 3. a section of the VOD for the stretch alone (yt-dlp's
///    `--download-sections`): sites serve audio over https or HLS, which
///    ffmpeg fetches only the needed parts of;
/// 4. the VOD's whole audio, downloaded as for a request for all of it,
///    when the section fails for any reason but a stop. A request for all
///    of it goes straight here.
///
/// Footage already here (sections downloaded for edits, `footage::find`)
/// could serve too, ahead of 3; it's left for when the takeover's footage
/// registers in the same lookup.
#[allow(clippy::too_many_arguments)]
pub fn audio_for(
    db: &mut Db,
    vod: &Vod,
    stretch: &Stretch,
    tools: &Tools,
    paths: &Paths,
    video: Option<(&crate::playable::Playable, u32)>,
    cancel: &AtomicBool,
    mut report: impl FnMut(Status, f64),
) -> Result<Source> {
    // Lines it would cut through are transcribed again whole.
    let stretch = &db.snap_stretch(stretch.id)?;
    // A local file is transcribed where it is: there's nothing to download.
    if let Some(source) = &vod.source_path {
        return Ok(Source::Whole { path: crate::local::source(source)?, downloaded: false });
    }
    // A VOD whose video is kept (always, for sites without their own player;
    // on request, for the others): transcribed from that video, once it's here.
    if let Some(kept) = db.media_path(vod.id)?.map(PathBuf::from).filter(|p| p.is_file()) {
        return Ok(Source::Whole { path: kept, downloaded: false });
    }
    if let Some(whole) = db.audio_path(vod.id)?.map(PathBuf::from).filter(|p| p.is_file()) {
        return Ok(Source::Whole { path: whole, downloaded: false });
    }
    db.set_stretch_status(stretch.id, Status::Downloading, 0.0, None)?;
    report(Status::Downloading, 0.0);
    let end = stretch.end.or(vod.info.duration.filter(|_| stretch.start > 0.0));
    if let Some(end) = end.filter(|_| !stretch.is_whole()) {
        match download_section(vod, stretch.id, (stretch.start, end), tools, paths, cancel, &mut report) {
            Ok(path) => return Ok(Source::Section { path, start: stretch.start }),
            Err(e) if crate::is_canceled(&e) => return Err(e),
            Err(e) => {
                eprintln!(
                    "VOD {}: its section {}-{end} didn't download, so all of it does: {e:#}",
                    vod.id, stretch.start
                );
                remove_section(paths, vod.id, stretch.id);
            }
        }
    }
    let whole = stretch.is_whole();
    let path = download(db, vod, tools, paths, video.filter(|_| whole), cancel, report)?;
    Ok(Source::Whole { path, downloaded: true })
}

/// Where VOD `vod`'s info JSON is (`Paths::source_info`), probed again
/// first if it's older than its URLs last, or a link (never the app's, and
/// gone once the download starts: `fresh::clear_links`).
fn fresh_info(yt_dlp: &YtDlp, vod: &Vod, paths: &Paths, cancel: &AtomicBool) -> Result<PathBuf> {
    fs::create_dir_all(paths.work())?;
    let info = paths.source_info(vod.id);
    let fresh = fs::symlink_metadata(&info).is_ok_and(|m| {
        let young = |t| SystemTime::now().duration_since(t).unwrap_or_default() < INFO_MAX_AGE;
        m.is_file() && m.modified().is_ok_and(young)
    });
    if !fresh {
        fetch::probe(yt_dlp, &vod.info.url, &info, cancel)?;
    }
    Ok(info)
}

/// Downloads `start`..`end` seconds of a VOD's audio alone, for request
/// `stretch_id`, in Matroska, its 0 at `start`. Returns its path.
fn download_section(
    vod: &Vod,
    stretch_id: i64,
    (start, end): (f64, f64),
    tools: &Tools,
    paths: &Paths,
    cancel: &AtomicBool,
    report: &mut impl FnMut(Status, f64),
) -> Result<PathBuf> {
    let yt_dlp = tools.yt_dlp.context(fetch::NO_YT_DLP)?;
    let info = fresh_info(yt_dlp, vod, paths, cancel)?;
    let selector = fetch::audio_selector();
    let wanted = fetch::Wanted::Section {
        selector: &selector,
        ffmpeg: tools.ffmpeg,
        start,
        end,
        matroska: true,
        sound_only: true,
    };
    let out = paths.source_section_stem(vod.id, stretch_id);
    fetch::download_or_reprobe(yt_dlp, &vod.info.url, &info, &out, wanted, cancel, |f| report(Status::Downloading, f))
}

/// Downloads a VOD's whole audio, resuming a partial download, or, with
/// `video`, its video to keep (sites without their own player). Returns its path.
fn download(
    db: &mut Db,
    vod: &Vod,
    tools: &Tools,
    paths: &Paths,
    video: Option<(&crate::playable::Playable, u32)>,
    cancel: &AtomicBool,
    mut report: impl FnMut(Status, f64),
) -> Result<PathBuf> {
    let keep = video.filter(|_| keeps_video(&vod.info.platform));
    let yt_dlp = tools.yt_dlp.context(fetch::NO_YT_DLP)?;
    let info = fresh_info(yt_dlp, vod, paths, cancel)?;
    let selector = keep.map(|(playable, height)| playable.selector(height));
    let (out, wanted) = match &selector {
        Some(selector) => {
            fs::create_dir_all(paths.media())?;
            (paths.source_video_stem(vod.id), fetch::Wanted::Video { selector, ffmpeg: tools.ffmpeg })
        }
        None => (paths.source_audio_stem(vod.id), fetch::Wanted::Audio),
    };
    let mut fetched = || {
        fetch::download_or_reprobe(yt_dlp, &vod.info.url, &info, &out, wanted, cancel, |f| {
            report(Status::Downloading, f)
        })
    };
    let Some((playable, _)) = keep else { return fetched() };
    claim_media(db, paths, vod.id)?;
    let kept = fetched().and_then(|file| keep_downloaded(db, vod, tools, paths, playable, file));
    // Kept, stopped or failed: only a whole file still there is the VOD's.
    let _ = release_media(db, paths, vod.id);
    kept
}

/// Records `file`, VOD `vod`'s video just downloaded among the kept ones, as
/// its kept video. Its path, or where it was moved to if it isn't kept.
fn keep_downloaded(
    db: &Db,
    vod: &Vod,
    tools: &Tools,
    paths: &Paths,
    playable: &crate::playable::Playable,
    file: PathBuf,
) -> Result<PathBuf> {
    // Kept to play only if what arrived plays here: sites only claim their
    // codecs. Otherwise it's still transcribed, from the work dir, and goes
    // with the rest of the work files after.
    let streams = crate::local::codecs(tools.ffmpeg, &file)?;
    if playable.plays(&streams) {
        db.set_media_path(vod.id, Some(&file.to_string_lossy()))?;
        return Ok(file);
    }
    eprintln!("VOD {}: {streams:?} doesn't play here, so it isn't kept", vod.id);
    let ext = file.extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_default();
    let moved = paths.source_audio(vod.id, &ext);
    fs::rename(&file, &moved)?;
    Ok(moved)
}

/// The sites whose own players the app embeds. The page's hasSitePlayer
/// (platform.ts) is checked to list the same.
pub const SITE_PLAYERS: [&str; 3] = ["youtube", "twitch", "kick"];

/// Whether a VOD from `platform` has its video kept to play here: any site but
/// those with embeds of their own (and files on this computer, played in place).
pub fn keeps_video(platform: &str) -> bool {
    !SITE_PLAYERS.contains(&platform) && platform != crate::local::PLATFORM
}

/// The VOD a file in the work folder belongs to: `<id>.…`, or `<title> [<id>]`
/// followed by its extension or a download's part suffixes. Not a kept video,
/// whose folder holds files that aren't the app's too (`own_media`).
fn owner(name: &str) -> Option<i64> {
    let digits = |s: &str| s.parse::<i64>().ok().filter(|_| s.bytes().all(|b| b.is_ascii_digit()));
    // The last " [digits]" followed by the end or a dot (titles have no square
    // brackets), looked for first: a title can start with digits and a dot.
    let mut found = None;
    let mut rest = name;
    while let Some(at) = rest.find(" [") {
        let after = &rest[at + 2..];
        if let Some((id, tail)) = after.split_once(']')
            && (tail.is_empty() || tail.starts_with('.'))
            && let Some(id) = digits(id)
        {
            found = Some(id);
        }
        rest = after;
    }
    found.or_else(|| name.split_once('.').and_then(|(id, _)| digits(id)))
}

/// The VOD whose kept video's download left file `name` unfinished:
/// `<id>.….part`, a fragment beside it (`….part-Frag7`) or yt-dlp's notes on
/// one (`….ytdl`), at the name downloads have now (`Paths::source_video_stem`).
/// Or a video being copied or cut into its place there, `.<id>.<ext>.part`
/// (`tools::encode`). Not `<title> [<id>]`, theirs till 0.7.1, which is also
/// what yt-dlp names a download someone makes with it, nor a name with a
/// space (`12. My talk.mp4.part`): the app's have none.
fn unfinished(name: &str) -> Option<i64> {
    let hidden = name.strip_prefix('.');
    let (id, rest) = hidden.unwrap_or(name).split_once('.')?;
    if rest.contains(char::is_whitespace) || (hidden.is_some() && !rest.ends_with(".part")) {
        return None;
    }
    let fragment = |end: &str| {
        let number = end.strip_prefix("part-Frag");
        number.is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    };
    let (_, end) = rest.rsplit_once('.')?;
    if !matches!(end, "part" | "ytdl") && !fragment(end) {
        return None;
    }
    id.parse::<i64>().ok().filter(|n| n.to_string() == id)
}

/// Removes from `Paths::media` what downloads left unfinished (`unfinished`)
/// for VODs no longer in the library, whose VODs are `vods` and whose next
/// one gets id `next` (`Db::next_vod_id`): left by a crash, say, as one was
/// removed. Files of VODs still there stay, as a paused download carries on
/// from its parts.
///
/// The folder can be opened from Settings, so what's in it may be someone's
/// own, and only what's shown to be a download's goes. A whole video stays:
/// nothing in it or its name says who put it there, and a removed VOD's is
/// deleted by its row, which is kept till its files are gone (the app's
/// `erase_source`). So does a file with an id the library never gave a VOD.
/// Nor does a link go, which no download leaves, nor a file a VOD was added
/// from (none should be named as these are: adding one is refused).
pub fn tidy_media(paths: &Paths, vods: &[Vod], next: i64) {
    let Ok(entries) = fs::read_dir(paths.media()) else { return };
    let sources = vods.iter().filter_map(|v| fs::canonicalize(v.source_path.as_ref()?).ok());
    let sources: std::collections::HashSet<PathBuf> = sources.collect();
    for entry in entries.flatten() {
        let Some(id) = unfinished(&entry.file_name().to_string_lossy()) else { continue };
        // (An entry's type is its own, not its target's.)
        let removed = (1..next).contains(&id) && vods.iter().all(|v| v.id != id);
        if removed
            && entry.file_type().is_ok_and(|t| t.is_file())
            && fs::canonicalize(entry.path()).is_ok_and(|path| !sources.contains(&path))
        {
            let _ = fs::remove_file(entry.path());
        }
    }
}

/// Fills in the channel's login and page of `vods` added before the library
/// kept them, from the info JSON still kept for them (`Paths::source_info`;
/// one is removed once its VOD is transcribed): only the VOD's own (the same
/// site and video), and only what's missing. Nothing kept, nothing known.
pub fn fill_channels(db: &Db, paths: &Paths, vods: &[Vod]) {
    let lacking = vods
        .iter()
        .filter(|v| v.source_path.is_none() && (v.info.channel_login.is_none() || v.info.channel_url.is_none()));
    for vod in lacking {
        let Ok(raw) = fs::read(paths.source_info(vod.id)) else { continue };
        let Ok(info) =
            serde_json::from_slice(&raw).map_err(anyhow::Error::from).and_then(|json| fetch::parse_info(&json))
        else {
            continue;
        };
        if (info.platform.as_str(), info.platform_id.as_str())
            != (vod.info.platform.as_str(), vod.info.platform_id.as_str())
        {
            continue;
        }
        let _ = db.fill_channel(vod.id, info.channel_login.as_deref(), info.channel_url.as_deref());
    }
}

/// The VOD that file `name` of `Paths::work` was downloaded for, if it's named
/// exactly as the app has yt-dlp name one: what the site said of it
/// (`Paths::source_info`, `source_video_info`), its audio (`source_audio`) or a
/// section of that (`source_section`), either's `.temp` as ffmpeg puts it
/// right, and what's unfinished of them (`.part`, `.part-Frag7`, `.ytdl`).
/// yt-dlp is asked for one format (`fetch::audio_selector`), so it names no
/// file for one of two (`.f251`).
fn downloaded_for(name: &str) -> Option<i64> {
    let video = name.strip_prefix("video-");
    let (id, rest) = video.unwrap_or(name).split_once('.')?;
    let vod = id.parse::<i64>().ok().filter(|n| *n > 0 && n.to_string() == id)?;
    if video.is_some() || rest == "info.json" {
        return (rest == "info.json").then_some(vod);
    }
    let number = |s: &str| s.parse::<u64>().is_ok_and(|n| n.to_string() == s);
    let rest = match rest.split_once('.') {
        Some((section, file)) if section.strip_prefix('s').is_some_and(number) => file,
        _ => rest,
    };
    let rest = rest.strip_prefix("temp.").unwrap_or(rest);
    let (ext, unfinished) = rest.split_once('.').map_or((rest, None), |(ext, left)| (ext, Some(left)));
    let fragment =
        |left: &str| left.strip_prefix("part-Frag").is_some_and(|n| number(n.strip_suffix(".part").unwrap_or(n)));
    let named = crate::local::MEDIA_TYPES.iter().any(|(e, _)| *e == ext)
        && unfinished.is_none_or(|left| left == "part" || left == "ytdl" || fragment(left));
    named.then_some(vod)
}

/// Removes from `Paths::work` and `Paths::source_footage` what was downloaded
/// for VODs not in the library, whose VODs are `vods`: left by a crash, or by
/// a power cut that undid a VOD's add. The next VOD added is given that one's
/// number, and would take these for its own: another VOD's sound for its
/// transcript, say. So before any VOD can be added.
///
/// Only files named exactly as the app names them (`downloaded_for`,
/// `footage::section_for`), never a link, which no download leaves, nor a file
/// a VOD was added from.
pub fn tidy_downloads(paths: &Paths, vods: &[Vod]) {
    tidy_downloads_in(&paths.work(), downloaded_for, vods);
    tidy_downloads_in(&paths.source_footage(), footage::section_for, vods);
}

/// `tidy_downloads` in `dir`, where `vod_of` says which VOD a file is of by its
/// name.
fn tidy_downloads_in(dir: &Path, vod_of: fn(&str) -> Option<i64>, vods: &[Vod]) {
    let added_from = |file: &Path| {
        let Ok(file) = fs::canonicalize(file) else { return true };
        vods.iter().filter_map(|v| fs::canonicalize(v.source_path.as_ref()?).ok()).any(|source| source == file)
    };
    let Ok(entries) = fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let Some(id) = vod_of(&entry.file_name().to_string_lossy()) else { continue };
        // (An entry's type is its own, not its target's.)
        if vods.iter().all(|v| v.id != id) && entry.file_type().is_ok_and(|t| t.is_file()) && !added_from(&entry.path())
        {
            let _ = fs::remove_file(entry.path());
        }
    }
}

/// A site's VOD's "Refresh details" (its row's menu): asks VOD `vod_id`'s
/// site about it again and keeps what the site now names of its channel,
/// its login and page (`Db::refresh_channel`). The site's own API answers
/// first (`channel_by_api`), in under a second; failing that, or for a site
/// with none, yt-dlp does (`fetch::probe`), which takes seconds.
/// Nothing else changes: not its title, length or anything the library has
/// of it besides. The look-up's info JSON goes to a file of its own
/// (`Paths::temp_probe`), removed after, so a download or transcription
/// under way, and any later, find the VOD's own (`Paths::source_info`) as
/// it was. Fails, changing nothing, when the site can't be asked or says
/// the video's gone, or answers with another video. The VOD as it is then.
///
/// Later it may refresh the video's other details from the site too, such
/// as its description, which VODscribe doesn't show yet.
pub fn refresh_details(
    db: &std::sync::Mutex<Db>,
    yt_dlp: &YtDlp,
    paths: &Paths,
    vod_id: i64,
    cancel: &AtomicBool,
) -> Result<Vod> {
    let gone = || anyhow::anyhow!("That VOD is gone.");
    let vod = db.lock().unwrap().vod(vod_id)?.ok_or_else(gone)?;
    if vod.source_path.is_some() || vod.info.platform == crate::local::PLATFORM {
        bail!("A file on this computer has no site to ask.");
    }
    let channel = match channel_by_api(&vod.info, cancel) {
        Some(Ok(channel)) => channel,
        // yt-dlp can't read Kick's VOD links yet: `fetch::probe` would ask
        // it, fail, then ask Kick again.
        Some(Err(e)) if vod.info.platform == "kick" => return Err(e),
        // The site's answer is the same either way, slower: the video gone
        // says so in yt-dlp's words.
        fast => {
            if let Some(Err(e)) = fast
                && cfg!(debug_assertions)
            {
                eprintln!("refresh {} {} by its API: {e:#}", vod.info.platform, vod.info.platform_id);
            }
            fs::create_dir_all(paths.work())?;
            let nanos = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default().as_nanos();
            let probe = paths.temp_probe(nanos);
            let probed = fetch::probe(yt_dlp, &vod.info.url, &probe, cancel);
            let _ = fs::remove_file(&probe);
            let info = probed?;
            if (info.platform.as_str(), info.platform_id.as_str())
                != (vod.info.platform.as_str(), vod.info.platform_id.as_str())
            {
                bail!("The site answered with another video, so nothing changed.");
            }
            (info.channel_login, info.channel_url)
        }
    };
    let db = db.lock().unwrap();
    db.refresh_channel(vod_id, channel.0.as_deref(), channel.1.as_deref())?;
    db.vod(vod_id)?.ok_or_else(gone)
}

/// VOD `vod`'s channel, its login and page, from its site's own API, which
/// answers in under a second where yt-dlp takes seconds; each checks it
/// answered for this video. None for a site or a video it can't be asked
/// about, so yt-dlp is. Each gives what yt-dlp would of the channel, or
/// fails, so a refresh keeps the same either way:
/// - Kick (`kick::resolve`): the login, its slug, and no page. Its failure
///   is the refresh's: yt-dlp can't read Kick's VOD links yet.
/// - Twitch, a VOD (`twitch::vod_channel`): the login, and no page, as
///   yt-dlp names none for a Twitch VOD. Not a clip: yt-dlp names whoever
///   clipped it, which isn't kept.
/// - YouTube (`youtube::channel`, oEmbed): the handle and its page. A
///   channel with no plain handle fails, and yt-dlp is asked.
fn channel_by_api(vod: &fetch::VodInfo, cancel: &AtomicBool) -> Option<Result<(Option<String>, Option<String>)>> {
    let id = vod.platform_id.as_str();
    match vod.platform.as_str() {
        "kick" if crate::kick::parse_vod_url(&vod.url).is_some() => {
            Some(crate::kick::resolve(&vod.url).and_then(|(info, _)| {
                anyhow::ensure!(info.platform_id == id, "The site answered with another video, so nothing changed.");
                Ok((info.channel_login, info.channel_url))
            }))
        }
        "twitch" if !crate::twitch::is_clip(id) => {
            Some(crate::twitch::vod_channel(id, cancel).map(|login| (Some(login), None)))
        }
        "youtube" if crate::youtube::is_video_id(id) => {
            Some(crate::youtube::channel(id, cancel).map(|(handle, page)| (Some(handle), Some(page))))
        }
        _ => None,
    }
}

/// The VOD whose download makes file `name` on its way to a kept video, whole
/// as it is: `<id>.<ext>` itself, or before yt-dlp joins them the streams it's
/// made of (`<id>.f137.mp4`, `<id>.f251.webm`) and what it joins them into
/// (`<id>.temp.mp4`).
fn downloaded(name: &str) -> Option<i64> {
    let (id, rest) = name.split_once('.')?;
    let stream = |middle: &str| {
        let format = middle.strip_prefix('f').filter(|f| !f.contains(char::is_whitespace));
        middle == "temp" || format.is_some_and(|f| f.bytes().any(|b| b.is_ascii_digit()))
    };
    let made = rest.rsplit_once('.').is_none_or(|(middle, _)| stream(middle));
    id.parse::<i64>().ok().filter(|n| made && n.to_string() == id && crate::local::is_media(Path::new(name)))
}

/// What a file among the kept videos is to its VOD (`own_files`).
#[derive(Clone, Copy, PartialEq)]
enum Own {
    /// The video its row says it has.
    Kept,
    /// A whole one its row knows of otherwise (`VideoLeft`).
    Left,
    /// What a download of it left unfinished.
    Part,
}

/// `own_media`, with what each file is.
fn own_files(db: &Db, paths: &Paths, vod_id: i64) -> Result<Vec<(Own, PathBuf)>> {
    let is_file = |path: &PathBuf| fs::symlink_metadata(path).is_ok_and(|m| m.is_file());
    let left = db.video_left(vod_id)?;
    let mut own: Vec<(Own, PathBuf)> = Vec::new();
    own.extend(db.media_path(vod_id)?.map(PathBuf::from).filter(is_file).map(|file| (Own::Kept, file)));
    if let Some(VideoLeft::Deleting(ext)) = &left {
        own.extend(Some(paths.source_video(vod_id, ext)).filter(is_file).map(|file| (Own::Left, file)));
    }
    for entry in fs::read_dir(paths.media()).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let what = if unfinished(&name) == Some(vod_id) {
            Own::Part
        } else if left == Some(VideoLeft::Downloading) && downloaded(&name) == Some(vod_id) {
            Own::Left
        } else {
            continue;
        };
        let path = entry.path();
        // (An entry's type is its own, not its target's.)
        if entry.file_type().is_ok_and(|t| t.is_file()) && own.iter().all(|(_, p)| *p != path) {
            own.push((what, path));
        }
    }
    if own.is_empty() {
        return Ok(own);
    }
    // Only sources named as one of them are looked at: another may be on a drive that's slow or away.
    let named = |path: &Path| path.file_name().map(|n| n.to_ascii_lowercase());
    let sources: Vec<PathBuf> = db.source_paths()?.into_iter().map(PathBuf::from).collect();
    let sources: Vec<PathBuf> = sources
        .into_iter()
        .filter(|source| own.iter().any(|(_, path)| named(path) == named(source)))
        .filter_map(|source| fs::canonicalize(source).ok())
        .collect();
    own.retain(|(_, path)| fs::canonicalize(path).map_or(sources.is_empty(), |path| !sources.contains(&path)));
    Ok(own)
}

/// The files among the kept videos (`Paths::media`) that are VOD `vod_id`'s,
/// to delete with it. The folder can be opened from Settings, and what's in
/// it may be someone's own, so no whole video is taken for the VOD's by its
/// name: it's the one the VOD's row says it has, or had till its deletion
/// began, or one made by a download that was recorded before it began
/// (`claim_media`). Only what a download leaves unfinished is known by its
/// name (`unfinished`). Never a link or a folder, nor a file a VOD was added
/// from.
pub fn own_media(db: &Db, paths: &Paths, vod_id: i64) -> Result<Vec<PathBuf>> {
    Ok(own_files(db, paths, vod_id)?.into_iter().map(|(_, path)| path).collect())
}

/// Deletes VOD `vod_id`'s kept video, and any part of one (`own_media`); and
/// whether some of it is still here (on Windows a file that's open can't be
/// deleted). Its row then goes on knowing it's the VOD's, to delete later.
pub fn remove_media(db: &Db, paths: &Paths, vod_id: i64) -> Result<bool> {
    for file in own_media(db, paths, vod_id)? {
        let _ = fs::remove_file(file);
    }
    release_media(db, paths, vod_id)?;
    Ok(!own_media(db, paths, vod_id)?.is_empty())
}

/// VOD `vod_id`'s video is about to be made at its name among the kept ones
/// (`Paths::source_video_stem`), downloaded or cut: recorded first, so a
/// whole file there is known to be the VOD's, killed before it's recorded as
/// kept or not. Fails if a file, folder or link that isn't the VOD's has the
/// name: a download would take it for its video, finished, and a video moved
/// into place would replace it.
pub fn claim_media(db: &Db, paths: &Paths, vod_id: i64) -> Result<()> {
    let own = own_media(db, paths, vod_id)?;
    for entry in fs::read_dir(paths.media()).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        // `71.MP4` too, the same file as `71.mp4` on Windows and macOS.
        let lower = name.to_ascii_lowercase();
        let whole = lower.split('.').count() == 2 && downloaded(&lower) == Some(vod_id);
        if whole && !own.contains(&entry.path()) {
            bail!(
                "There's already a file named {name} in the videos folder. \
                 Open the folder from Settings and move the file somewhere else."
            );
        }
    }
    db.claim_video(vod_id)
}

/// VOD `vod_id`'s download or deletion is over: no whole video but the one
/// it says it has is its, unless one is still here (`VideoLeft`).
pub fn release_media(db: &Db, paths: &Paths, vod_id: i64) -> Result<()> {
    if db.video_left(vod_id)?.is_some() && own_files(db, paths, vod_id)?.iter().all(|(own, _)| *own != Own::Left) {
        db.release_video(vod_id)?;
    }
    Ok(())
}

/// At the start, before anything runs on the library: finishes what an end
/// partway left of the VODs' kept videos (`VideoLeft`). A video being
/// deleted is deleted. One downloaded and not recorded yet stays for the
/// download asked for, which finds it whole; it's deleted when none is. Not
/// those of VODs removed, which their erasure deletes.
pub fn finish_media(db: &Db, paths: &Paths) -> Result<()> {
    let wanted = db.wanted_videos()?;
    for id in db.videos_left()? {
        let deleting = db.video_left(id)? != Some(VideoLeft::Downloading);
        let asked = wanted.iter().any(|&(vod, _)| vod == id) || !db.requests(id)?.is_empty();
        if db.media_path(id)?.is_some() {
            // Kept again since, by an older version.
            db.release_video(id)?;
        } else if deleting || !asked {
            remove_media(db, paths, id)?;
        } else {
            release_media(db, paths, id)?;
        }
    }
    Ok(())
}

/// The file VOD `vod`'s download is being written to, as it is: the biggest
/// of yt-dlp's part files (`fetch::part_files`) at either of `download`'s
/// stems, the kept video's (`Paths::source_video_stem`) and the audio's
/// (`Paths::source_audio_stem`). None when no download has begun, or it has
/// finished.
pub fn partial_download(paths: &Paths, vod: &Vod) -> Option<PathBuf> {
    let stems = [paths.source_video_stem(vod.id), paths.source_audio_stem(vod.id)];
    stems.iter().flat_map(|stem| fetch::part_files(stem)).max_by_key(|(_, len)| *len).map(|(path, _)| path)
}

/// The file VOD `id` is on this computer as, finished or not: the one it
/// plays from (`Db::playable_path`), else its download so far
/// (`partial_download`).
pub fn file_on_disk(db: &Db, paths: &Paths, id: i64) -> Result<Option<PathBuf>> {
    if let Some(path) = db.playable_path(id)? {
        return Ok(Some(path.into()));
    }
    Ok(db.vod(id)?.and_then(|vod| partial_download(paths, &vod)))
}

/// Sets `vod.partial`: whether its download so far is a file to show. Only
/// a download that's begun and not finished is looked for on disk, so a
/// library's list reads a folder for those alone.
pub fn mark_partial(paths: &Paths, vod: &mut Vod) {
    vod.partial = vod.source_path.is_none()
        && !vod.media
        && matches!(vod.status, Status::Queued | Status::Downloading | Status::Paused | Status::Error)
        && partial_download(paths, vod).is_some();
}

/// Audio to transcribe a stretch from: a file, and the VOD's time at its 0
/// (a section's start; 0 for the VOD's whole audio).
pub struct Audio {
    pub path: PathBuf,
    pub offset: f64,
}

/// Transcribes `stretch` of the audio, writing segments to the index as they
/// are produced, in place of the lines it transcribes over, so partial
/// results are searchable during a long run. Picks up where it reached, so
/// a paused or interrupted job resumes.
#[allow(clippy::too_many_arguments)]
pub fn transcribe(
    db: &mut Db,
    vod: &Vod,
    stretch: &Stretch,
    ffmpeg: &Path,
    audio: &Audio,
    transcription: &Transcription,
    cancel: &AtomicBool,
    report: &mut impl FnMut(Status, f64),
    notice: Notice,
) -> Result<()> {
    // A video without sound has nothing to transcribe: done, with no lines.
    // Nothing found at all is a file ffmpeg couldn't read, not a silent one.
    let streams = crate::local::codecs(ffmpeg, &audio.path)?;
    if streams.audio.is_none() && streams.video.is_none() {
        bail!("{} couldn't be read.", tools::shown(&audio.path));
    }
    if streams.audio.is_none() {
        db.set_stretch_model(stretch.id, Some(transcription.worker.model_id))?;
        db.finish_stretch(stretch.id)?;
        report(Status::Done, 1.0);
        return Ok(());
    }
    let attempt = |spec: &WorkerSpec, db: &mut Db, report: &mut dyn FnMut(Status, f64)| {
        run_worker(db, vod, stretch.id, spec, ffmpeg, audio, cancel, report)
    };
    // A paused or interrupted job resumes where it reached, but never after
    // lines from an older model (or from before models were recorded): it
    // starts again from its start, over them.
    if stretch.from() > stretch.start && !stretch.model.as_deref().is_some_and(crate::model::is_current) {
        db.set_reached(stretch.id, None)?;
    }
    let mut used = &transcription.worker;
    db.set_stretch_model(stretch.id, Some(used.model_id))?;
    let replaced = match attempt(used, db, report) {
        Ok(replaced) => replaced,
        Err(e) => {
            let Some(fallback) = &transcription.fallback else { return Err(e) };
            if cancel.load(Ordering::Relaxed) {
                return Err(e);
            }
            eprintln!("GPU transcription failed: {e:#}");
            notice("The graphics card ran into a problem, so the rest was transcribed with the processor.".into());
            used = fallback;
            db.set_stretch_model(stretch.id, Some(used.model_id))?;
            // What the failed run replaced isn't known: counted as some.
            attempt(used, db, report)?.max(1)
        }
    };
    db.finish_stretch(stretch.id)?;
    // The lines transcribed over, out of the search index too.
    if replaced > 0 {
        db.tidy_segments()?;
    }
    report(Status::Done, 1.0);
    Ok(())
}

/// Deletes everything in `work_dir` belonging to a VOD: its info JSON, the
/// audio, and any partial download fragments.
pub fn remove_work_files(work_dir: &Path, vod_id: i64) {
    let Ok(entries) = fs::read_dir(work_dir) else { return };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if owner(&name) == Some(vod_id) {
            let _ = fs::remove_file(entry.path());
        }
    }
}

/// The VODs that files in `dir` (the work folder) belong to, as
/// `remove_work_files` finds them. Not folders: the app makes none there.
pub fn file_owners(dir: &Path) -> std::collections::HashSet<i64> {
    let Ok(entries) = fs::read_dir(dir) else { return Default::default() };
    let files = entries.flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_file()));
    files.filter_map(|e| owner(&e.file_name().to_string_lossy())).collect()
}

/// The numbers files or folders in `dir` are named with as a VOD's are
/// (`<id>.…`, or `.<id>.…` while one is made), whoever put them there: ids
/// not to give a VOD (`Db::id_for_vod`).
pub fn numbered(dir: &Path) -> std::collections::HashSet<i64> {
    let Ok(entries) = fs::read_dir(dir) else { return Default::default() };
    let id = |name: &str| {
        let (id, _) = name.strip_prefix('.').unwrap_or(name).split_once('.')?;
        id.parse::<i64>().ok().filter(|n| n.to_string() == id)
    };
    entries.flatten().filter_map(|e| id(&e.file_name().to_string_lossy())).collect()
}

/// Deletes the files in `work_dir` named `prefix` and then a dot or a dash
/// (a download's pieces: `clip-12.info.json`, `clip-12-1000-2000.mp4.part`),
/// not another's whose name only starts the same (`clip-123.info.json`).
pub fn remove_work_prefix(work_dir: &Path, prefix: &str) {
    let Ok(entries) = fs::read_dir(work_dir) else { return };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.strip_prefix(prefix).is_some_and(|rest| rest.starts_with(['.', '-'])) && entry.path().is_file() {
            let _ = fs::remove_file(entry.path());
        }
    }
}

#[derive(Deserialize)]
struct WorkerLine {
    #[serde(default)]
    end: Option<f64>,
    #[serde(default)]
    words: Vec<Word>,
}

/// Runs one worker over request `stretch_id`'s stretch of `audio`, from
/// where it reached, writing segments as they stream in over the lines
/// there (`Db::replace_segments`). Returns how many lines it replaced.
#[allow(clippy::too_many_arguments)]
fn run_worker(
    db: &mut Db,
    vod: &Vod,
    stretch_id: i64,
    spec: &WorkerSpec,
    ffmpeg: &Path,
    audio: &Audio,
    cancel: &AtomicBool,
    report: &mut dyn FnMut(Status, f64),
) -> Result<usize> {
    let stretch = db.stretch(stretch_id)?.context("That request is gone.")?;
    let (start, end) = (stretch.from(), stretch.end);
    // Progress within the stretch.
    let length = end.or(vod.info.duration).map(|e| e - stretch.start).filter(|l| *l > 0.0);
    let fraction = |t: f64| length.map_or(0.0, |l| ((t - stretch.start) / l).clamp(0.0, 1.0));
    db.set_stretch_status(stretch_id, Status::Transcribing, fraction(start), None)?;
    report(Status::Transcribing, fraction(start));

    let mut cmd = tools::command(&spec.program);
    cmd.arg("--model").arg(&spec.model_dir).args(["--provider", spec.provider]);
    cmd.args(["--batch", &spec.batch.to_string()]);
    // It stops when its stdin closes (`_app_alive` below).
    cmd.arg("--exit-on-stdin-close");
    // The worker's times are the file's: a section's 0 is its start.
    cmd.arg("--ffmpeg").arg(ffmpeg).args(["--start", &format!("{:.3}", start - audio.offset)]);
    if let Some(end) = end {
        cmd.args(["--end", &format!("{:.3}", end - audio.offset)]);
    }
    cmd.arg(&audio.path);
    if !spec.lib_dirs.is_empty() {
        let var = if cfg!(windows) { "PATH" } else { "LD_LIBRARY_PATH" };
        let existing = std::env::var_os(var).unwrap_or_default();
        // An empty entry would mean the working directory to the loader.
        let paths =
            spec.lib_dirs.iter().cloned().chain(std::env::split_paths(&existing)).filter(|p| !p.as_os_str().is_empty());
        cmd.env(var, std::env::join_paths(paths)?);
    }
    cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = tools::spawn(&mut cmd).with_context(|| format!("start {}", tools::shown(&spec.program)))?;
    let _tracked = child.track();
    // Never written to: the worker stops when it closes, which it does
    // however this process ends, even where quitting's `stop_tracked` never
    // runs (a crash, a kill) or runs before the worker is tracked.
    let _app_alive = child.stdin.take();

    // sherpa-onnx logs to stderr; keep the tail for error messages.
    let stderr_thread = tools::drain(child.stderr.take().unwrap());

    // Wake regularly while waiting for output, so a stop kills the worker
    // promptly instead of waiting for its next batch.
    let (tx, rx) = mpsc::channel();
    tools::send_lines(child.stdout.take().unwrap(), tx);

    let mut segmenter = Segmenter::new();
    // The old lines from here on are still to be transcribed over.
    let mut over = start;
    let mut replaced = 0;
    let result = (|| -> Result<()> {
        loop {
            let line = match rx.recv_timeout(tools::STOP_POLL) {
                Ok(line) => Some(line),
                Err(mpsc::RecvTimeoutError::Timeout) => None,
                Err(mpsc::RecvTimeoutError::Disconnected) => return Ok(()),
            };
            if cancel.load(Ordering::Relaxed) {
                return Err(crate::Canceled.into());
            }
            let Some(line) = line else { continue };
            let line: WorkerLine = serde_json::from_str(&line).context("unreadable worker output")?;
            if let Some(batch_end) = line.end {
                let batch_end = batch_end + audio.offset;
                let words = line
                    .words
                    .into_iter()
                    .map(|w| Word { start: w.start + audio.offset, end: w.end + audio.offset, ..w })
                    .collect();
                let segments = segmenter.push(words);
                // Everything before the words held back is written: a stop
                // here resumes from them, even where they began batches ago
                // (a batch of silence since) and the old lines after them are
                // gone already.
                let reached = segmenter.pending_start().map_or(batch_end, |held| held.max(start));
                replaced += db.replace_segments(vod.id, stretch_id, (over, Some(batch_end)), &segments, reached)?;
                over = over.max(batch_end);
                report(Status::Transcribing, fraction(batch_end));
            }
        }
    })();
    if result.is_err() {
        child.kill_tree();
        // On a stop, the words held back are written too (the lines they
        // replace already went), so it ends, or resumes, where the audio
        // was transcribed to. Failing to (the app quitting) loses nothing:
        // it resumes from them.
        if let Some(held) = segmenter.finish().filter(|_| cancel.load(Ordering::Relaxed)) {
            let _ = db.replace_segments(vod.id, stretch_id, (over, Some(over)), &[held], over);
        }
        // Don't wait for the stderr reader: a process the worker started may
        // still hold the pipe open, and the error at hand is what matters.
        return result.map(|()| replaced);
    }
    let status = child.wait()?;
    let stderr = stderr_thread.join().unwrap_or_default();
    if !status.success() {
        let msg = tools::last_lines(&stderr, 3);
        bail!("{}", if msg.is_empty() { format!("worker exited with {status}") } else { msg });
    }
    let last: Vec<Segment> = segmenter.finish().into_iter().collect();
    let reached = end.unwrap_or_else(|| last.last().map_or(over, |s| s.end.max(over)));
    replaced += db.replace_segments(vod.id, stretch_id, (over, end), &last, reached)?;
    Ok(replaced)
}

#[cfg(all(test, unix))]
mod tests;
