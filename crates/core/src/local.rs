//! Video and audio files on this computer, added by dropping them on the app.
//! They're transcribed where they are: the app reads them but never copies,
//! moves or deletes them.

use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, SystemTime};

use anyhow::{Context, Result, bail};

use crate::fetch::VodInfo;
use crate::{joined, tools};

/// The `platform` of a local file's VOD.
pub const PLATFORM: &str = "local";

/// The file types VODscribe adds and plays, by extension, with the media type
/// the player is told. Anything else is refused, so a program can't be added
/// (and later "opened", which would run it). The app's file picker and its
/// media server use this list too.
pub const MEDIA_TYPES: &[(&str, &str)] = &[
    ("mp4", "video/mp4"),
    ("m4v", "video/mp4"),
    ("mkv", "video/x-matroska"),
    ("webm", "video/webm"),
    ("mov", "video/quicktime"),
    ("avi", "video/x-msvideo"),
    ("ts", "video/mp2t"),
    ("flv", "video/x-flv"),
    ("mp3", "audio/mpeg"),
    ("m4a", "audio/mp4"),
    ("aac", "audio/mp4"),
    ("wav", "audio/wav"),
    ("flac", "audio/flac"),
    ("ogg", "audio/ogg"),
    ("opus", "audio/ogg"),
];

/// The media type of `path` by its extension, if it's one of `MEDIA_TYPES`.
pub fn media_type(path: &Path) -> Option<&'static str> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    MEDIA_TYPES.iter().find(|(e, _)| *e == ext).map(|(_, mime)| *mime)
}

/// Whether `path` has one of the `MEDIA_TYPES` extensions.
pub fn is_media(path: &Path) -> bool {
    media_type(path).is_some()
}

/// Whether `path` came with letters no text has (a Linux disk may hold them,
/// as an old zip's names), made U+FFFD on the way: no file is there by it.
fn misnamed(path: &Path) -> bool {
    path.to_string_lossy().contains('\u{fffd}') && !path.exists()
}

/// The error of a file that can't be read whenever it's tried (`probe`): of no
/// type VODscribe uses, or with nothing in it that ffmpeg finds. Any other of
/// its errors (ffmpeg can't be run, the file can't be opened) may be gone the
/// next time.
#[derive(Debug)]
pub struct Unreadable(String);

impl std::fmt::Display for Unreadable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Unreadable {}

/// What ffmpeg's details say of a file it read and found nothing in: its
/// input opened (with no stream), or why it's no media.
const NOTHING_IN_IT: &[&str] =
    &["Input #0", "Invalid data found", "File ended prematurely", "End of file", "Format not on whitelist"];

/// Why the system refused to open file `name` (`e`), and what to do about it
/// before the user does `again` ("add it again"). None for a reason that's
/// best said in the system's words.
fn refused(name: &str, e: &std::io::Error, again: &str) -> Option<String> {
    // Windows' sharing and lock violations. ffmpeg calls them "Permission
    // denied", as it does a file the user has no right to.
    if cfg!(windows) && matches!(e.raw_os_error(), Some(32 | 33)) {
        return Some(format!("Another program is using {name}. Close it there, then {again}."));
    }
    if e.kind() != std::io::ErrorKind::PermissionDenied {
        return None;
    }
    // "Operation not permitted": macOS' privacy settings, where a file's own
    // permissions are "Permission denied".
    if cfg!(target_os = "macos") && e.raw_os_error() == Some(1) {
        return Some(format!(
            "macOS isn't letting VODscribe open {name}. Allow it in System Settings › Privacy & Security, then {again}."
        ));
    }
    Some(format!("VODscribe isn't allowed to open {name}. Check the file's permissions, then {again}."))
}

/// Why `name`, the file at `path`, which ffmpeg found no picture and no sound
/// in, can't be used, by what ffmpeg said of it (`details`): it read it and
/// there's none, it's no media as it is, or it couldn't be read, with why. The
/// system is asked why it refuses (`refused`, with `again`), as ffmpeg's
/// words don't tell its reasons apart.
fn nothing_found(name: &str, path: &Path, details: &str, again: &str) -> String {
    if details.contains("Input #0") {
        return format!("{name} has no picture and no sound.");
    }
    if NOTHING_IN_IT.iter().any(|said| details.contains(said)) {
        return format!("{name} can't be read. It may be damaged, or still being recorded or copied.");
    }
    if let Some(why) = std::fs::File::open(path).err().and_then(|e| refused(name, &e, again)) {
        return why;
    }
    let last = details.trim().lines().last().unwrap_or_default();
    match last.rsplit_once(": ").map_or(last, |(_, why)| why).trim_end_matches('.') {
        "" => format!("{name} can't be opened."),
        why => format!("{name} can't be opened: {why}."),
    }
}

/// `nothing_found` of `path`, which `media` found no picture and no sound in
/// as it was to play.
pub fn why_nothing(ffmpeg: &Path, path: &Path) -> Result<String> {
    let mut cmd = tools::command(ffmpeg);
    tools::ffmpeg_allow(&mut cmd, &tools::sound_decoders(path))
        .args(["-hide_banner", "-nostdin", "-i"])
        .arg(path)
        .stdin(Stdio::null());
    let out = tools::output(&mut cmd).context("run ffmpeg")?;
    Ok(nothing_found(&tools::shown(path), path, &String::from_utf8_lossy(&out.stderr), "play it again"))
}

/// Network shares and device paths (\\server\share, \\?\UNC\, \\.\): opening
/// one can make Windows sign in to someone else's server with the user's credentials.
/// Windows reads either slash in each place (\/server/share), and \??\ as \\?\.
pub(crate) fn is_remote(path: &Path) -> bool {
    let slashes = ['/', '\\'];
    let path = path.to_string_lossy();
    path.strip_prefix(slashes).is_some_and(|rest| rest.starts_with(slashes) || rest.starts_with(r"??\"))
}

/// What the user is to do again, of a file that couldn't be added (`refused`).
const ADD_AGAIN: &str = "add it again";

/// How long ffmpeg may read a file being added. It takes a moment, but macOS may
/// ask the user first, and one kept online only (OneDrive's, iCloud's) is
/// downloaded as it's opened.
const READING: Duration = Duration::from_secs(10 * 60);

/// Reads a file's details with ffmpeg, refusing anything with neither a
/// picture nor sound (a video without sound is kept to play and edit, with
/// nothing to transcribe).
/// The file's absolute path is its id, so adding it twice finds the first one.
/// One no other try would read is refused as `Unreadable`.
/// Its `thumbnail` is empty if there's no picture in it to take one from.
/// Given up once `cancel` is set (`Canceled`), and on a drive that doesn't
/// answer (`looks::answers`, `READING`): what's added next waits for this one.
pub fn probe(ffmpeg: &Path, path: &Path, cancel: &AtomicBool) -> Result<VodInfo> {
    if is_remote(path) {
        bail!("{} is on another computer. Copy it to this one first.", tools::shown(path));
    }
    let no_media =
        |path: &Path| Unreadable(format!("{} isn't a video or audio file VODscribe can use.", tools::shown(path)));
    if !is_media(path) {
        return Err(no_media(path).into());
    }
    if !crate::looks::answers(path, cancel) {
        if cancel.load(Ordering::Relaxed) {
            return Err(crate::Canceled.into());
        }
        bail!("{} can't be opened: its drive isn't answering.", tools::shown(path));
    }
    if misnamed(path) {
        bail!("{} has letters in its name VODscribe can't read. Rename it, then add it again.", tools::shown(path));
    }
    let decoders = tools::sound_decoders(path);
    // dunce gives plain C:\ paths on Windows, not \\?\C:\.
    let path = dunce::canonicalize(path).map_err(|e| {
        let name = tools::shown(path);
        match refused(&name, &e, ADD_AGAIN) {
            Some(why) => anyhow::anyhow!(why),
            None => anyhow::Error::new(e).context(format!("{name} can't be opened.")),
        }
    })?;
    if !is_media(&path) {
        return Err(no_media(&path).into());
    }
    if !path.is_file() {
        bail!("{} isn't a file.", tools::shown(&path));
    }
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    // With no output, ffmpeg prints the file's details to stderr and exits with an error.
    let mut cmd = tools::command(ffmpeg);
    tools::ffmpeg_allow(&mut cmd, &decoders).args(["-hide_banner", "-nostdin", "-i"]).arg(&path);
    let limit = tools::limit_of(ffmpeg, READING);
    let Some(out) = tools::output_within(&mut cmd, limit, cancel).context("run ffmpeg")? else {
        if cancel.load(Ordering::Relaxed) {
            return Err(crate::Canceled.into());
        }
        bail!("{} took too long to read. Its drive may not be answering.", tools::shown(&path));
    };
    let details = String::from_utf8_lossy(&out.stderr);
    let streams = parse_streams(&details);
    if !streams.audio && !streams.picture {
        let nothing = nothing_found(&name, &path, &details, ADD_AGAIN);
        if NOTHING_IN_IT.iter().any(|said| details.contains(said)) {
            return Err(Unreadable(nothing).into());
        }
        bail!(nothing);
    }
    let title = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or(name);
    Ok(VodInfo {
        platform: PLATFORM.into(),
        platform_id: path.to_string_lossy().into_owned(),
        url: path.to_string_lossy().into_owned(),
        title,
        channel: None,
        channel_login: None,
        channel_url: None,
        duration: length_said(ffmpeg, &path, &details, &decoders, None, cancel)?,
        thumbnail: (!streams.picture).then(String::new),
        published: None,
        started_at: None,
    })
}

/// `codecs`, given up once `cancel` is set (`Canceled`): ffmpeg waits for
/// ever for a file on a drive that's gone, such as a network one. It finds no
/// stream only in a file ffmpeg read (`NOTHING_IN_IT`). An ffmpeg that can't
/// start, can't open the file just now or is stopped partway, as a quit stops
/// it, is an error: the file may be whole, and is to be kept.
pub fn codecs_until(ffmpeg: &Path, path: &Path, cancel: &AtomicBool) -> Result<crate::playable::Streams> {
    let mut cmd = tools::command(ffmpeg);
    tools::ffmpeg_allow(&mut cmd, &tools::sound_decoders(path)).args(["-hide_banner", "-nostdin", "-i"]).arg(path);
    let out = tools::output_within(&mut cmd, Duration::MAX, cancel).context("run ffmpeg")?.ok_or(crate::Canceled)?;
    let details = String::from_utf8_lossy(&out.stderr);
    let streams = parse_codecs(&details);
    let found = streams.video.is_some() || streams.audio.is_some();
    if !found && !NOTHING_IN_IT.iter().any(|said| details.contains(said)) {
        let why = details.trim().lines().last().unwrap_or("ffmpeg stopped without a word");
        bail!("{} couldn't be read: {why}", tools::shown(path));
    }
    Ok(streams)
}

/// The codecs of `path`'s first video and audio streams, as ffmpeg names them
/// (cover art, an "attached pic", isn't video).
pub fn codecs(ffmpeg: &Path, path: &Path) -> Result<crate::playable::Streams> {
    let mut cmd = tools::command(ffmpeg);
    tools::ffmpeg_allow(&mut cmd, &tools::sound_decoders(path))
        .args(["-hide_banner", "-nostdin", "-i"])
        .arg(path)
        .stdin(Stdio::null());
    let out = tools::output(&mut cmd).context("run ffmpeg")?;
    Ok(parse_codecs(&String::from_utf8_lossy(&out.stderr)))
}

fn parse_codecs(details: &str) -> crate::playable::Streams {
    let first = |kind: &str| {
        details
            .lines()
            .filter(|l| l.trim_start().starts_with("Stream #") && !is_cover(l))
            .find_map(|l| l.split_once(kind)?.1.split([' ', ',', '(']).next().map(str::to_string))
            .filter(|c| !c.is_empty())
    };
    crate::playable::Streams { video: first(": Video: "), audio: first(": Audio: ") }
}

/// The frame rate of `path`'s first video stream, as ffmpeg reads it; None
/// for sound alone.
pub fn frame_rate(ffmpeg: &Path, path: &Path) -> Result<Option<f64>> {
    let mut cmd = tools::command(ffmpeg);
    tools::ffmpeg_allow(&mut cmd, &tools::sound_decoders(path))
        .args(["-hide_banner", "-nostdin", "-i"])
        .arg(path)
        .stdin(Stdio::null());
    let out = tools::output(&mut cmd).context("run ffmpeg")?;
    Ok(parse_frame_rate(&String::from_utf8_lossy(&out.stderr)))
}

/// What's in a media file, for putting it in a sequence (render.rs).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Media {
    /// Its first video stream's size and frame rate, if it has a picture.
    pub picture: Option<Picture>,
    /// The rate that picture's frames come at while they come steadily, where
    /// its own is an average (`Picture::fps`): a screen recording's, which has
    /// none while nothing moves.
    pub steady: Option<f64>,
    pub audio: bool,
    /// Its length in seconds (`length`).
    pub duration: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Picture {
    /// Its size as shown: a phone's upright video, stored on its side with a
    /// display matrix saying so, is taller than wide.
    pub width: u32,
    pub height: u32,
    /// It has a display matrix, which ffmpeg follows (turns or mirrors each
    /// frame) unless told not to; its size is the turned one.
    pub turned: bool,
    pub fps: f64,
    /// How its YUV is turned into RGB, as the stream says.
    pub colour: Colour,
}

/// How a picture's YUV values are turned into RGB: the matrix its stream
/// declares, and whether its values take the full 0-255 (JPEG's, "pc") or
/// the limited 16-235 of video ("tv").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Colour {
    pub matrix: Matrix,
    pub full_range: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Matrix {
    Bt601,
    Bt709,
    Bt2020,
}

impl Colour {
    /// What a stream that declares nothing is read as: limited BT.601,
    /// as ffmpeg's own conversion to RGB reads it.
    pub const UNTAGGED: Colour = Colour { matrix: Matrix::Bt601, full_range: false };

    /// The colour ffmpeg's details give in a video stream's line: the pixel
    /// format and what's in brackets after it, as in "yuv420p(tv, bt709,
    /// progressive)" or "yuvj420p(pc, bt470bg/unknown/unknown)" (the first
    /// of three slashed is the matrix). An RGB stream (a PNG's "rgb24(pc,
    /// gbr/…)") is turned into YUV by ffmpeg with BT.601, as untagged.
    fn of(line: &str) -> Colour {
        let Some(format) = fields(line).nth(1) else { return Colour::UNTAGGED };
        let (name, tags) = format.split_once('(').unwrap_or((format, ""));
        let tags: Vec<&str> = tags.trim_end_matches(')').split(',').map(str::trim).collect();
        let matrix = tags
            .iter()
            .find_map(|t| match t.split('/').next() {
                Some("bt709") => Some(Matrix::Bt709),
                Some("bt2020nc" | "bt2020c") => Some(Matrix::Bt2020),
                _ => None,
            })
            .unwrap_or(Matrix::Bt601);
        Colour { matrix, full_range: tags.contains(&"pc") || name.trim().starts_with("yuvj") }
    }
}

/// A stream line's fields after "Video: ", split at the commas that aren't
/// in brackets: the codec, the pixel format, the size, …
fn fields(line: &str) -> impl Iterator<Item = &str> {
    let rest = line.split_once(": Video: ").map_or("", |(_, rest)| rest);
    let mut depth = 0i32;
    rest.split(move |c: char| {
        depth += (c == '(') as i32 - (c == ')') as i32;
        c == ',' && depth == 0
    })
    .map(str::trim)
}

/// How long `path` is, in seconds, if ffmpeg can tell.
pub fn length(ffmpeg: &Path, path: &Path) -> Option<f64> {
    media(ffmpeg, path).ok()?.duration
}

/// What's in `path` (`Media`), as ffmpeg reads it.
pub fn media(ffmpeg: &Path, path: &Path) -> Result<Media> {
    media_until(ffmpeg, path, None, &AtomicBool::new(false))
}

/// `media`, whose wait for a length that has to be counted (`length_said`) is
/// given up once `cancel` is set (`Canceled`). `known` is how long the file was
/// found to be before, for where counting it takes too long.
pub fn media_until(ffmpeg: &Path, path: &Path, known: Option<f64>, cancel: &AtomicBool) -> Result<Media> {
    let mut cmd = tools::command(ffmpeg);
    // The picture's decoders too: most files say how their colours are meant
    // in the picture itself, which ffmpeg reads with those alone.
    tools::ffmpeg_allow_for(&mut cmd, &tools::decoders(path), path)
        .args(["-hide_banner", "-nostdin", "-i"])
        .arg(path)
        .stdin(Stdio::null());
    let version = version(path);
    let out = tools::output(&mut cmd).context("run ffmpeg")?;
    let details = String::from_utf8_lossy(&out.stderr);
    if seeks_late(path) && ended(&out) {
        COPIES.lock().unwrap().insert(path.to_path_buf(), (version, can_copy(&details)));
    }
    let duration = length_said(ffmpeg, path, &details, &tools::sound_decoders(path), known, cancel)?;
    Ok(Media { duration, ..parse_media(&details) })
}

fn parse_media(details: &str) -> Media {
    let streams = || details.lines().filter(|l| l.trim_start().starts_with("Stream #"));
    let mut lines = details.lines();
    let video = lines.find(|l| is_picture(l));
    // What's said of the stream follows it, to the next one.
    let turn = turn_of(lines.take_while(|l| !l.trim_start().starts_with("Stream #")));
    let picture = video.and_then(|line| {
        // "…, yuv420p(tv, bt709), 1920x1080 [SAR 1:1 DAR 16:9], 6000 kb/s, 30 fps, …"
        let size = line.split([',', ' ']).find_map(|w| {
            let (w, h) = w.split_once('x')?;
            Some((w.parse::<u32>().ok()?, h.parse::<u32>().ok()?)).filter(|(w, h)| *w > 0 && *h > 0)
        })?;
        // A quarter turn either way, to the degree, as ffmpeg takes it.
        let sideways = turn.is_some_and(|t| t.abs().round() % 180.0 == 90.0);
        let (width, height) = if sideways { (size.1, size.0) } else { size };
        Some(Picture {
            width,
            height,
            turned: turn.is_some(),
            fps: parse_frame_rate(line).unwrap_or(30.0),
            colour: Colour::of(line),
        })
    });
    let steady = video.and_then(steady_rate);
    Media {
        picture,
        steady,
        audio: streams().any(|l| l.contains(": Audio: ")),
        duration: parse_streams(details).duration,
    }
}

/// How long `path` is, by ffmpeg's `details` of it; for a Matroska file whose
/// header doesn't say, by where it ends (`mkv::length`); and for sound alone
/// whose length ffmpeg doesn't know (`unsure`), by how much there is
/// (`counted`, with `decoders`). That's waited for `COUNTING` at most, and
/// `known` taken then, or else what ffmpeg says; where it says nothing, up to
/// `READING`. Given up once `cancel` is set (`Canceled`).
fn length_said(
    ffmpeg: &Path,
    path: &Path,
    details: &str,
    decoders: &str,
    known: Option<f64>,
    cancel: &AtomicBool,
) -> Result<Option<f64>> {
    let streams = parse_streams(details);
    let said = streams.duration.or_else(|| {
        // The app's 0 is the file's first timestamp (`seek`).
        let said = details.lines().find_map(|l| l.trim().strip_prefix("Duration: N/A, start: "));
        let start = said.and_then(|rest| rest.split(',').next()?.parse::<f64>().ok()).unwrap_or(0.0);
        Some(crate::mkv::length(path)? - start).filter(|length| *length > 0.0)
    });
    if !streams.audio || streams.picture || said.is_some() && !unsure(path, details) {
        return Ok(said);
    }
    let limit = if said.is_some() { COUNTING } else { READING };
    let counted = counted(ffmpeg, path, decoders, limit, cancel);
    if cancel.load(Ordering::Relaxed) {
        return Err(crate::Canceled.into());
    }
    Ok(counted.or(known).or(said))
}

/// How long a file's sound may take to count (`counted`) while whoever opened
/// or added it waits: hours of it are read in a second, but for a slow drive.
const COUNTING: Duration = Duration::from_secs(10);

/// Whether the length in ffmpeg's `details` of `path` may not be its own. It
/// takes an Ogg file's from its last page, which in a web radio's recording,
/// one stream after another (`is_joined`), counts from the start of the last; and an MPEG-TS
/// file's from its first and last times, which don't go on evenly where two
/// were joined.
fn unsure(path: &Path, details: &str) -> bool {
    details.lines().any(|l| l.starts_with("Input #0, mpegts,"))
        || is_joined(path)
        || GUESSED.iter().any(|said| details.contains(said))
}

/// What ffmpeg says where it takes a file's length from its first seconds'
/// bitrate, an MP3's with no count of its frames or AAC's as it comes (.aac):
/// at a bitrate that varies it can be off by a third, and what's past it wasn't
/// played. And where an MP3 doesn't hold what its header counts: cut short, it
/// played on in silence.
const GUESSED: [&str; 2] = ["Estimating duration from bitrate", "filesize and duration do not match"];

/// What `counted` found of each file, so that not each opening of one reads all of it.
static COUNTED: LazyLock<Mutex<HashMap<PathBuf, (Version, f64)>>> = LazyLock::new(Default::default);

/// How long the sound of `path` was found to be by reading all of it, if it
/// was since the app started (as `media` or `probe` reads a file that doesn't
/// say) and the file is as it was: no guess of ffmpeg's.
pub fn counted_length(path: &Path) -> Option<f64> {
    let known = COUNTED.lock().unwrap().get(path).copied();
    known.filter(|(of, _)| *of == version(path)).map(|(_, length)| length)
}

/// How long the sound of `path` is, by reading all of it, undecoded (a third
/// of a second for an hour of it): for a file that doesn't say. Of an Ogg of
/// several streams it's what its pages say, if they're as they should be
/// (`joined::links`); one counted whose streams' sample rates differ comes out
/// too long or too short. None if it
/// can't be read, or not within `limit`, or once `cancel` is set.
fn counted(ffmpeg: &Path, path: &Path, decoders: &str, limit: Duration, cancel: &AtomicBool) -> Option<f64> {
    if let Some(length) = counted_length(path) {
        return Some(length);
    }
    let version = version(path);
    if let Some(links) = joined::links(ffmpeg, path, limit, cancel).ok()? {
        let length = joined::length(&links);
        COUNTED.lock().unwrap().insert(path.to_path_buf(), (version, length));
        return Some(length);
    }
    let mut cmd = tools::command(ffmpeg);
    // (Quiet: of a damaged file it can complain at each packet, several times
    // the file's size in all.)
    cmd.args(["-hide_banner", "-nostdin", "-loglevel", "quiet", "-progress", "pipe:1"]);
    tools::ffmpeg_allow(&mut cmd, decoders)
        .arg("-i")
        .arg(path)
        .args(["-map", "0:a:0", "-c", "copy", "-f", "null", "pipe:1"]);
    let out = tools::output_within(&mut cmd, tools::limit_of(ffmpeg, limit), cancel).ok()??;
    let said = String::from_utf8_lossy(&out.stdout);
    let last = said.lines().rev().find_map(|l| l.strip_prefix("out_time_us=")?.trim().parse::<f64>().ok())?;
    let length = Some(last / 1e6).filter(|length| out.status.success() && *length > 0.0)?;
    COUNTED.lock().unwrap().insert(path.to_path_buf(), (version, length));
    Some(length)
}

/// Whether the file at `path` is as it was at `since` (seconds since 1970, as
/// `Vod::added_at`), by its time of change.
pub fn unchanged_since(path: &Path, since: i64) -> bool {
    let changed = std::fs::metadata(path).and_then(|m| m.modified()).ok();
    let changed = changed.map(|t| t.duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs()));
    changed.is_some_and(|changed| i64::try_from(changed).is_ok_and(|changed| changed <= since))
}

/// How far a stream's display matrix turns it, in degrees, in what ffmpeg
/// says of the stream (`lines`); None without one. ffmpeg names the matrix
/// "displaymatrix" or, since version 8, "Display Matrix". One that mirrors is
/// said by its turn alone (0 or 180), so any at all counts.
fn turn_of<'a>(mut lines: impl Iterator<Item = &'a str>) -> Option<f64> {
    lines.find_map(|l| {
        let l = l.trim_start();
        let said = l.strip_prefix("displaymatrix: ").or_else(|| l.strip_prefix("Display Matrix: "))?;
        said.strip_prefix("rotation of ")?.split(' ').next()?.parse().ok()
    })
}

/// Whether `line` is of a stream of pictures: video, not cover art (`is_cover`).
fn is_picture(line: &str) -> bool {
    line.trim_start().starts_with("Stream #") && line.contains(": Video: ") && !is_cover(line)
}

/// Whether a stream's `line` is of cover art: an "attached pic" or, as a
/// podcast's cover is in a Matroska section of it (copied there as any
/// stream), a JPEG or PNG with no rate a video has, only a timebase ("30k
/// fps, 1k tbr").
fn is_cover(line: &str) -> bool {
    let still = [": Video: mjpeg", ": Video: png"].iter().any(|codec| line.contains(codec));
    line.contains("(attached pic)") || (still && rate_of(line).is_none())
}

fn parse_frame_rate(details: &str) -> Option<f64> {
    rate_of(details.lines().find(|l| is_picture(l))?)
}

/// The frame rate in a video stream's `line`.
fn rate_of(line: &str) -> Option<f64> {
    // "…, 1920x1080, 6000 kb/s, 29.97 fps, 29.97 tbr, …". Rates ffmpeg shows
    // as "120k" are a timebase, not a picture rate: unknown. So is "1k",
    // which it says of a browser's screen recording (WebM, its frames unevenly
    // apart) as of a high-speed camera's file: an edit made at 1000 frames a
    // second for the first would be far worse than the second at the usual 30.
    let shown = line.split(", ").find_map(|part| part.strip_suffix(" fps")?.parse::<f64>().ok())?;
    (shown > 0.0).then(|| exact_rate(shown))
}

/// The rate a video stream's `line` gives as its frames' own (`tbr`, the one
/// their times fit) where the one it gives for the whole file is lower and
/// none a file is made at. (A usual rate is believed: interlaced video of 25
/// frames can say 50 there. And 120 isn't: a phone's video that went from 24
/// frames to 30, as in the dark, says that there, which both fit.)
fn steady_rate(line: &str) -> Option<f64> {
    let shown = |unit: &str| line.split(", ").find_map(|part| part.strip_suffix(unit)?.parse::<f64>().ok());
    let usual = |rate: f64| [23.98, 24.0, 25.0, 29.97, 30.0, 47.95, 48.0, 50.0, 59.94, 60.0].contains(&rate);
    let (average, steady) = (shown(" fps")?, shown(" tbr")?);
    (usual(steady) && steady > average && !usual(average)).then(|| exact_rate(steady))
}

/// The exact rate behind ffmpeg's two decimals: 23.98, 29.97 and 59.94 are
/// 24000/1001, 30000/1001 and 60000/1001, and stepping or decoding at the
/// rounded rate would repeat a frame every few minutes.
fn exact_rate(shown: f64) -> f64 {
    let whole = (shown * 1.001).round();
    let ntsc = whole * 1000.0 / 1001.0;
    if shown.fract() != 0.0 && (shown - ntsc).abs() < 0.006 { ntsc } else { shown }
}

/// How far before the time asked an MPEG-TS file's picture is read from.
/// ffmpeg seeks in one (it has no index) to the packet nearest the time,
/// keyframe or not, and its decoder then waits for the next keyframe: the
/// first frame out was the next keyframe's, up to a GOP after the time (a
/// paused seek showed a frame from later, and steps within the GOP stood
/// still on it). Read from here, a keyframe before the time is reached
/// where keyframes are this close or closer: two seconds for Twitch's and
/// most streams', a little over four for OBS's default at 60 fps. It costs
/// up to this much more decoding at each seek, in those files only.
pub const SEEK_BACK: f64 = 5.0;

/// The same for a clip or an edit's piece: further, since a picture that
/// starts late there is lost for good (with no keyframe inside, all of it),
/// and a few seconds more of decoding matter less than at a seek. The
/// default of x264, and of OBS with it, is a keyframe every 250 frames: 8.3
/// seconds at 30 fps, 10.4 at 24. (`read_from`, where a file's times jump.)
const CUT_BACK: f64 = 12.0;

/// Whether ffmpeg's seek in `path` can land after a keyframe it should
/// have started from: MPEG-TS, the one format the app takes without an
/// index of its keyframes (`SEEK_BACK`).
pub fn seeks_late(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("ts"))
}

/// How far before `time` the picture of `path` is read from, for what shows
/// then, what's before it dropped: `SEEK_BACK` in an MPEG-TS file, `lead` in
/// any other.
pub fn read_back(path: &Path, time: f64) -> f64 {
    if seeks_late(path) { SEEK_BACK } else { lead(path, time) }
}

/// How far before `time` to send ffmpeg in `path`, for it not to start from a
/// keyframe that shows only later (`mp4::early`): 0 for any time in most files.
/// Just before a keyframe with an open GOP (as x265 makes them, the app's own
/// H.265 clips among them) it's a few frames' time, and in a picture that stands
/// still up to one, as long as it has stood.
pub fn lead(path: &Path, time: f64) -> f64 {
    let indexed = |e: &std::ffi::OsStr| ["mp4", "m4v", "mov"].iter().any(|mp4| e.eq_ignore_ascii_case(mp4));
    if !path.extension().is_some_and(indexed) {
        return 0.0;
    }
    // To a millisecond before the keyframe is gone to, for a seek rounded to one.
    let least = |early: &Early| {
        let here = early.iter().filter(|times| times.start - 0.001 <= time && time < times.end);
        here.map(|times| time - times.start + 0.001).fold(0.0, f64::max)
    };
    let version = version(path);
    if let Some((of, early)) = EARLY_IN.lock().unwrap().get(path)
        && *of == version
    {
        return least(early);
    }
    let early = crate::mp4::early(path).unwrap_or_default();
    let lead = least(&early);
    EARLY_IN.lock().unwrap().insert(path.to_path_buf(), (version, early));
    lead
}

/// `mp4::early` of the files `lead` was asked of, so that not each seek in one
/// reads its index again.
static EARLY_IN: LazyLock<Mutex<HashMap<PathBuf, (Version, Early)>>> = LazyLock::new(Default::default);
type Early = Vec<Range<f64>>;

/// A picture that comes sooner than this after the moment asked for (in
/// seconds) is the file's next frame, and what's asked for starts with it. One
/// that comes later stood still there, or hadn't begun. (Longer than a frame
/// lasts at 24 a second. Not told by the file's own rate, which is an average:
/// of one that stands still for minutes, a few frames a second.)
pub(crate) const A_FRAME: f64 = 0.05;

/// ffmpeg's filter for a picture to start with the frame showing `at` seconds
/// into what's read. One that stands still there has none of its own at that
/// time, and the next can be seconds later, so what comes before is read too
/// (`from_keyframe`, `read_back`). All that's before `before` (`at`, less any
/// leeway for a time on a frame's own) is put at 0, for an `fps` with
/// `start_time=0` after this to hold the last of. The first frame after that
/// says how far each is moved: it's at 0 itself if it's the next (`A_FRAME`).
pub fn showing_from(before: f64, at: f64) -> String {
    let next = before + A_FRAME;
    let moved = format!("if(ld(1),ld(0),st(1,1)*st(0,if(lt(T,{next:.6}),PTS,{at:.6}/TB)))");
    format!("setpts='if(lt(T,{before:.6}),0,PTS-{moved})'")
}

/// Where to seek to in `path` to read it from `seconds` on: there, but in
/// the first quarter second of a Flash video its start, what's before
/// `seconds` then dropped. ffmpeg seeks a little earlier than it's asked
/// where a picture has B-frames (3/23 s), and where that's before a Flash
/// video's first keyframe, it goes to the second, seconds later. And its start
/// for an Ogg file of several streams that isn't read one by one
/// (`joined::links`); one that is, is read from the stream that's there.
pub fn seek_to(path: &Path, seconds: f64) -> f64 {
    let flash = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("flv"));
    if flash && seconds < 0.25 || is_joined(path) { 0.0 } else { seconds.max(0.0) }
}

/// Whether `path` is an Ogg file of several streams one after another, as a
/// web radio's recording is, a stream for each song: somewhere after its start
/// another begins, or goes on. ffmpeg's seek in one loses all but
/// the stream it lands in, each of which counts from 0 again, so its streams
/// are read one by one (`joined`).
pub fn is_joined(path: &Path) -> bool {
    static KNOWN: LazyLock<Mutex<HashMap<PathBuf, (Version, bool)>>> = LazyLock::new(Default::default);
    if !path.extension().is_some_and(|e| ["ogg", "opus"].iter().any(|ogg| e.eq_ignore_ascii_case(ogg))) {
        return false;
    }
    let version = version(path);
    if let Some((of, joined)) = KNOWN.lock().unwrap().get(path)
        && *of == version
    {
        return *joined;
    }
    let Ok(joined) = joined(path) else { return false };
    KNOWN.lock().unwrap().insert(path.to_path_buf(), (version, joined));
    joined
}

/// `is_joined`, by the pages at five places in the file, of which there's a
/// whole one at each. All of a file's streams that play at once begin at its
/// start, and the pages of each are numbered from there on. So it's joined
/// where a page is of another stream, or its number isn't past those before it:
/// a radio's jingle, the same file sent first and last, is one stream by its name.
/// (Two of one name are still taken for one stream where the first is short
/// and ends before the second place looked at: the numbers only go up.)
fn joined(path: &Path) -> std::io::Result<bool> {
    use std::io::{Read, Seek, SeekFrom};

    use crate::joined::{MARK, PAGE, Page};
    /// Enough for a whole page wherever in one it starts.
    const LOOK: u64 = 2 * PAGE as u64;
    /// How many marks that begin no page are looked at in each place: each
    /// costs a checksum, and a file could be made of them.
    const FALSE: usize = 32;
    let mut file = std::fs::File::open(path)?;
    let size = file.metadata()?.len();
    // The last page's number in each of its streams, by theirs.
    let (mut numbers, mut starting) = (HashMap::<[u8; 4], u32>::new(), true);
    // Where the last page seen ends.
    let mut past = 0;
    let quarter = size / 4;
    for place in [0, quarter, 2 * quarter, 3 * quarter, size.saturating_sub(LOOK)] {
        let place = place.max(past);
        let mut bytes = Vec::new();
        file.seek(SeekFrom::Start(place))?;
        file.by_ref().take(LOOK).read_to_end(&mut bytes)?;
        let (mut at, mut not) = (0, 0);
        while let Some(next) = bytes[at..].windows(MARK.len()).position(|w| w == MARK).filter(|_| not < FALSE) {
            at += next;
            let Some(page) = Page::at(&bytes[at..]) else {
                (at, not) = (at + 1, not + 1);
                continue;
            };
            starting &= page.begins();
            if starting {
                numbers.insert(page.stream(), page.number());
            } else if page.begins() || numbers.get(&page.stream()).is_none_or(|last| page.number() <= *last) {
                return Ok(true);
            } else {
                numbers.insert(page.stream(), page.number());
            }
            at += page.size();
            past = place + at as u64;
        }
    }
    Ok(false)
}

/// ffmpeg's option, to go before `seek`'s, to be given the picture of `path`
/// from the keyframe it starts from, not only the frames from the time sought
/// on: the one showing there can be seconds older. An MPEG-TS file has no
/// keyframe to go by, and is read from further back (`read_back`).
pub fn from_keyframe(path: &Path) -> Option<&'static str> {
    (!seeks_late(path)).then_some("-noaccurate_seek")
}

/// ffmpeg's options for reading `path` from `seconds` into it, to go before
/// its `-i`. For its start there are none: ffmpeg seeks by the picture's
/// keyframes, so a seek to 0 leaves out the sound before a picture that
/// starts late, and in a Flash video everything before the second keyframe
/// (`seek_to`).
///
/// ffmpeg counts the seconds from the file's first timestamp, which for
/// most files is what the app calls 0. A VOD's section
/// (`footage::is_footage`) has its 0 where it was cut and its first
/// timestamp at the first sound or picture kept after that: milliseconds
/// later, or seconds, where a stream has both together and nothing is kept
/// before its next keyframe. Every seek landed that much late. There ffmpeg
/// is told that the seconds are the file's own.
pub fn seek(path: &Path, seconds: f64) -> Vec<String> {
    let section = crate::footage::is_footage(path);
    if seconds <= 0.0 && !section {
        return Vec::new();
    }
    let mut options = vec!["-ss".to_string(), format!("{seconds:.6}")];
    if section {
        options.extend(["-seek_timestamp".to_string(), "1".to_string()]);
    }
    options
}

/// Where to read `path` from for its picture and its sound from `seconds` on:
/// there, or from its start where its picture begins only after that
/// (`picture_starts`). ffmpeg's seek would go on to where it begins, and leave
/// out the sound till then. (Not an MPEG-TS file's, or a VOD's section's,
/// whose times count from where it was cut: `seek`.)
pub fn or_start(ffmpeg: &Path, path: &Path, seconds: f64) -> f64 {
    let sought = seconds >= LATE_PICTURE || seeks_late(path) || crate::footage::is_footage(path);
    if !sought && seconds > 0.0 && seconds < picture_starts(ffmpeg, path) { 0.0 } else { seconds }
}

/// The sound a file is played, cut and transcribed by: its first track, as
/// ffmpeg's `-map` names it, if it has any. Left to choose, ffmpeg takes the
/// track marked as the default or the one with the most channels, so words
/// and waveform were of another track than the one heard. (An edit's file is
/// made of the same one: render.rs `graph`.)
pub const SOUND: &str = "0:a:0?";

/// What to ask ffmpeg for besides the sound of `path`, or besides its picture,
/// and keep nothing of: the other one. ffmpeg takes an MPEG-TS file to start
/// where the first of the streams it's asked for does. Asked for one alone,
/// it would say that it starts at 0 though it starts seconds after the other,
/// and the two would play out of step. Nothing, for other files, and where
/// ffmpeg can't copy the other (`can_copy`).
///
/// The picture goes by all along, not just its start ("-t 0"). Sound that
/// starts more than `JUMP` after the last picture seen is taken for a jump in
/// the file's times, and heard at once, but with `NO_JUMP`. (A picture that
/// starts so late in sound that goes on isn't found by `media`, and none is
/// played.)
pub(crate) const PICTURE_BESIDE: [&str; 7] = ["-map", "0:v:0", "-c", "copy", "-f", "null", "-"];
pub(crate) const SOUND_BESIDE: [&str; 9] = ["-map", "0:a:0", "-c", "copy", "-t", "0", "-f", "null", "-"];

/// `PICTURE_BESIDE`, for ffmpeg reading the sound of `path`.
pub fn picture_beside(ffmpeg: &Path, path: &Path) -> &'static [&'static str] {
    if copies(ffmpeg, path).picture { &PICTURE_BESIDE } else { &[] }
}

/// `SOUND_BESIDE`, for ffmpeg reading the picture of `path`.
pub fn sound_beside(ffmpeg: &Path, path: &Path) -> &'static [&'static str] {
    if copies(ffmpeg, path).sound { &SOUND_BESIDE } else { &[] }
}

/// How far into a file its picture is looked for (`picture_starts`), and the
/// sound before it read from the file's start.
pub const LATE_PICTURE: f64 = 10.0;

/// What `picture_starts` found of each file, so that not each seek in one asks
/// again.
static STARTS: LazyLock<Mutex<HashMap<PathBuf, (Version, f64)>>> = LazyLock::new(Default::default);

/// How many seconds into `path` its picture's first keyframe is; `LATE_PICTURE`
/// where ffmpeg finds none by then, as in a file of sound alone, little of
/// which is read to get that far. A copy cut out of a video without encoding it
/// again can start with seconds of sound alone.
pub fn picture_starts(ffmpeg: &Path, path: &Path) -> f64 {
    let version = version(path);
    let known = STARTS.lock().unwrap().get(path).copied();
    if let Some((_, starts)) = known.filter(|(of, _)| *of == version) {
        return starts;
    }
    // By the file's own times (`-copyts`). By those ffmpeg makes, an MPEG-TS
    // file's picture that's over `JUMP` after the last sound seen is pulled
    // back to that, and the last seen can be the first: ffmpeg drops the sound
    // once `sound_beside` has what it wants.
    let mut cmd = tools::command(ffmpeg);
    cmd.args(["-hide_banner", "-nostdin", "-loglevel", "error", "-copyts", "-start_at_zero"]);
    cmd.args(["-t", &LATE_PICTURE.to_string()]);
    tools::ffmpeg_allow_for(&mut cmd, &tools::decoders(path), path)
        .arg("-i")
        .arg(path)
        .args(sound_beside(ffmpeg, path))
        // (V: not a cover, which a file of sound can have.)
        .args(["-map", "0:V:0", "-c", "copy", "-frames:v", "1", "-f", "framecrc", "pipe:1"])
        .stdin(Stdio::null());
    let Ok(out) = tools::output(&mut cmd) else { return LATE_PICTURE };
    let listed = String::from_utf8_lossy(&out.stdout);
    let starts = parse_packets(&listed).first().map_or(LATE_PICTURE, |first| first.shown);
    if ended(&out) {
        STARTS.lock().unwrap().insert(path.to_path_buf(), (version, starts));
    }
    starts
}

/// Whether ffmpeg ended by itself, its work done or refused, and so says what
/// a file is: not stopped by the system, out of memory say (no code), nor
/// crashed (Windows, a negative one).
fn ended(out: &std::process::Output) -> bool {
    out.status.code().is_some_and(|code| code >= 0)
}

/// Which of a file's picture and sound ffmpeg can copy.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Copies {
    picture: bool,
    sound: bool,
}

/// Of a file's length and time of change, by which one that's changed is known.
pub(crate) type Version = Option<(u64, Option<SystemTime>)>;

/// What `media` found of the MPEG-TS files it read, so that not each seek in
/// one reads it again.
static COPIES: LazyLock<Mutex<HashMap<PathBuf, (Version, Copies)>>> = LazyLock::new(Default::default);

pub(crate) fn version(path: &Path) -> Version {
    std::fs::metadata(path).ok().map(|m| (m.len(), m.modified().ok()))
}

/// What ffmpeg can copy of `path`, an MPEG-TS file; nothing of any other.
fn copies(ffmpeg: &Path, path: &Path) -> Copies {
    if !seeks_late(path) {
        return Copies::default();
    }
    let known = || {
        let known = COPIES.lock().unwrap().get(path).copied();
        known.filter(|(of, _)| *of == version(path)).map(|(_, copies)| copies)
    };
    known().or_else(|| media(ffmpeg, path).ok().and_then(|_| known())).unwrap_or_default()
}

/// What ffmpeg can copy, by its `details` of the file: a picture whose size
/// it found, and sound whose rate it did. It finds neither where the stream
/// begins far into the file, and would refuse to start on the other too.
fn can_copy(details: &str) -> Copies {
    let sound = details.lines().find(|l| l.trim_start().starts_with("Stream #") && l.contains(": Audio: "));
    Copies { picture: parse_media(details).picture.is_some(), sound: sound.is_some_and(|l| l.contains(" Hz")) }
}

/// The longest step on, in seconds, that ffmpeg takes as a pause in an
/// MPEG-TS file's times (its `-dts_delta_threshold`). A longer one is a jump,
/// which ffmpeg takes out of the times as it reads across it.
pub(crate) const JUMP: f64 = 10.0;

/// The same for a step back, which is never a pause: a shorter one is only
/// one segment's sound running a little over the next's.
const JUMP_BACK: f64 = 0.1;

/// ffmpeg's option for a file whose sound stops for longer than `JUMP`, with
/// no jump in it (`ReadFrom::hushed`), or whose jumps are looked for here
/// (`steady`): no step on is one. ffmpeg would take the hush for a jump, and
/// lose the sound after it or put it seconds early. It's one for all that an
/// ffmpeg reads.
pub const NO_JUMP: [&str; 2] = ["-dts_delta_threshold", "1000000"];

/// ffmpeg's options, to go before all others, for reading the sound of `path`
/// with its times as they are (`NO_JUMP`), in an MPEG-TS file: `audio::Sound`
/// tells a jump from a hush where it comes to one (`jumped`), so that no file
/// has to be looked through before it's read.
pub fn steady(path: &Path) -> &'static [&'static str] {
    if seeks_late(path) { &NO_JUMP } else { &[] }
}

/// How much of the time from `from` to `to`, where the sound of the MPEG-TS
/// file `path` has none, is a jump in the file's times, in seconds: what its
/// picture leaves out there too. While that goes on, it's a hush. With no
/// picture to go by, or none that can be listed, ffmpeg's word is taken: a
/// step on of over `JUMP` is a jump. `cancel` ends the looking, which reads
/// the file from `from` to `to`: what ffmpeg has just read to get there.
pub fn jumped(ffmpeg: &Path, path: &Path, from: f64, to: f64, cancel: &AtomicBool) -> f64 {
    let back = (from - SEEK_BACK).max(0.0);
    let read = packets(ffmpeg, path, &BOTH[..2], back, to + 1.0, true, cancel).ok().flatten().unwrap_or_default();
    left_out(&read, from, to).unwrap_or(if to - from > JUMP { to - from } else { 0.0 })
}

/// How much of the time from `from` to `to` a picture of these packets leaves
/// out in steps on of over `JUMP`; None without any.
fn left_out(packets: &[Packet], from: f64, to: f64) -> Option<f64> {
    let mut picture = packets.iter().map(|p| (p.at, p.at + p.lasts));
    let (_, mut last) = picture.next()?;
    let mut out = 0.0;
    for (at, end) in picture.chain([(to, to)]) {
        if at - last > JUMP {
            out += (at.min(to) - last.max(from)).max(0.0);
        }
        last = end;
    }
    Some(out)
}

/// Where to read an MPEG-TS file from for a clip or a piece (`read_from`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ReadFrom {
    /// In seconds.
    pub at: f64,
    /// Whether the sound stops for so long, from there to the clip's end, that
    /// ffmpeg may take it for a jump (`NO_JUMP`).
    pub hushed: bool,
    /// Whether there's a jump on the way.
    pub jumps: bool,
}

/// Where to read an MPEG-TS file from, in seconds, for a clip or a piece
/// from `start` to `end`: `CUT_BACK` before it, or only from the last jump
/// in the file's times where that's nearer (a recorder that left out an ad
/// break, or began again). Read from before a jump, what's after it comes
/// at other times than the file says, and than the player's seek finds it
/// at. A `start` well inside a jump, at a time the file doesn't have, is
/// read from where the player reads it (`SEEK_BACK`), to show the same.
/// Refused where the file has nothing to show there. Given up once `cancel`
/// is set (`Canceled`): it's read to `end`, which can be hours on.
pub fn read_from(ffmpeg: &Path, path: &Path, start: f64, end: f64, cancel: &AtomicBool) -> Result<ReadFrom> {
    let back = (start - CUT_BACK).max(0.0);
    // (Where it can't be listed, ffmpeg says why when it makes the clip.)
    let Some(read) = packets(ffmpeg, path, &BOTH, back, end, true, cancel)? else {
        return Ok(ReadFrom { at: back, hushed: false, jumps: false });
    };
    let inside = well_inside_a_jump(&read, start);
    let from = match last_jump(&read, start) {
        _ if inside => (start - SEEK_BACK).max(0.0),
        Some((jump, true)) => jump,
        Some((jump, false)) => before_or_from(ffmpeg, path, back, jump, start, end, cancel)?,
        None => back,
    };
    let soon = end.min(start + 0.5);
    if inside || !read.iter().any(|p| p.at <= soon && p.shown + p.lasts > start) {
        // A pause, a jump or the file's end: what would the clip have? It
        // comes within the longest pause, if there's anything. (The jump's
        // end just after `start` doesn't say: ffmpeg takes the jump out, and
        // what's after it can come before the clip.)
        let read = packets(ffmpeg, path, &BOTH, from, end.min(start + JUMP + 0.5), false, cancel)?;
        if read.is_some_and(|read| !read.iter().any(|p| p.shown + p.lasts > start - from)) {
            // (`clips::cut` asks from half a millisecond early.)
            let at = crate::clips::stamp(start + 0.001);
            bail!("There's nothing to see or hear at {at} in {}.", tools::shown(path));
        }
    }
    let on: Vec<Packet> = read.iter().copied().filter(|p| p.at >= from).collect();
    Ok(ReadFrom { at: from, hushed: hushed(&read), jumps: inside || last_jump(&on, end).is_some() })
}

/// Whether the sound stops for about `JUMP` or longer while the picture goes
/// on. For half as long, as ffmpeg can find it longer than it is: a recorder
/// may write the last of the sound only once there's more, long after the
/// picture of that time.
fn hushed(packets: &[Packet]) -> bool {
    let picture = packets.iter().filter(|p| p.stream == 0).map(|p| p.at).reduce(f64::max);
    let sound = packets.iter().filter(|p| p.stream == 1).map(|p| p.at);
    // (To where the picture ends, if there's sound at all: it may not come back.)
    let mut times: Vec<f64> = sound.collect();
    if !times.is_empty() {
        times.extend(picture);
    }
    times.windows(2).any(|two| two[1] - two[0] > JUMP / 2.0)
}

/// Whether the file has nothing for longer than a pause before `start`.
fn well_inside_a_jump(packets: &[Packet], start: f64) -> bool {
    !packets.iter().any(|p| p.at <= start && start - p.at <= JUMP)
}

/// Whether to read a clip from `back`, before a jump, or from the `jump`,
/// where the picture has no keyframe between the jump and `start`. Read from
/// the jump, its picture begins at the next keyframe. Read from before it, it
/// can be there at once, if at another moment; but where the times step back
/// ffmpeg makes a pause, and the clip can be all in that. So, from the jump
/// unless the picture comes sooner from before it.
fn before_or_from(
    ffmpeg: &Path,
    path: &Path,
    back: f64,
    jump: f64,
    start: f64,
    end: f64,
    cancel: &AtomicBool,
) -> Result<f64> {
    let picture = |own| -> Result<Vec<Packet>> {
        let mut read =
            packets(ffmpeg, path, &BOTH, back, end.min(start + JUMP + 0.5), own, cancel)?.unwrap_or_default();
        read.retain(|p| p.stream == 0);
        Ok(read)
    };
    let (crossed, own) = (picture(false)?, picture(true)?);
    let shown = crossed.iter().filter(|p| p.shown + p.lasts > start - back).map(|p| p.shown - (start - back));
    let keyframes = own.iter().filter(|p| p.key && p.at > start).map(|p| p.shown - start);
    let wait = shown.fold(f64::INFINITY, f64::min).max(0.0);
    Ok(if wait + 0.1 < keyframes.fold(f64::INFINITY, f64::min) { back } else { jump })
}

/// When the last jump by `start` ends, if there's one, and whether the file
/// can be read from there: whether the picture has a keyframe since, or
/// hasn't come back yet. The jump is the whole file's, or the picture's: the
/// sound alone can stop, or step back, where the picture has no keyframe.
fn last_jump(packets: &[Packet], start: f64) -> Option<(f64, bool)> {
    let mut last: [Option<f64>; 2] = [None; 2];
    // How long the picture's times have stood still.
    let mut stood = 0.0;
    // When the jump ends, and the first packet after it.
    let mut jump: Option<(f64, usize)> = None;
    for (i, p) in packets.iter().enumerate().filter(|(_, p)| p.at <= start) {
        let near = last.into_iter().flatten().reduce(f64::max);
        let before = last[p.stream].replace(p.at);
        let steps_on = |from: Option<f64>| from.is_some_and(|from| p.at - from > JUMP);
        // (The first is the picture, but in a file of sound alone.)
        let picture = p.stream == 0;
        if picture {
            let stands = before.is_some_and(|before| p.at - before < 1e-4);
            stood = if stands { stood + p.lasts } else { 0.0 };
        }
        if steps_on(near) {
            jump = Some((p.at, i));
        } else if picture && stood > JUMP_BACK {
            jump = Some((jump.map_or(p.at, |(at, _)| at.max(p.at)), i + 1));
        } else if picture && steps_on(before) {
            jump = match jump {
                // The sound's step on was this same jump's: it's read from
                // there, or from the picture where they're all but together.
                Some((at, after)) if before.is_some_and(|before| at > before) => {
                    Some((if p.at - at < 0.2 { p.at } else { at }, after))
                }
                _ => Some((p.at, i)),
            };
        }
    }
    let (at, after) = jump?;
    let mut picture = packets[after..].iter().filter(|p| p.stream == 0 && p.at <= start).peekable();
    Some((at, picture.peek().is_none() || picture.any(|p| p.key)))
}

/// A packet of a file's picture or sound, its times in seconds.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Packet {
    /// Which of the two (0 or 1).
    stream: usize,
    /// When it's decoded. Where a file's times step back these stand still,
    /// a tick apart, until they've caught up: ffmpeg lists none before the last.
    at: f64,
    shown: f64,
    lasts: f64,
    /// Whether it can be decoded without those before it.
    key: bool,
}

/// ffmpeg's names for a file's first picture and sound, if it has them, for
/// `packets`: the picture's first.
const BOTH: [&str; 4] = ["-map", "0:v:0?", "-map", "0:a:0?"];

/// The packets of `path`'s streams `of` (`BOTH`) from `from` to `to`
/// seconds, read but not decoded: at the file's `own` times, or at those
/// ffmpeg gives them when it makes something of the file from `from` on,
/// counted from there. None where ffmpeg fails.
fn packets(
    ffmpeg: &Path,
    path: &Path,
    of: &[&str],
    from: f64,
    to: f64,
    own: bool,
    cancel: &AtomicBool,
) -> Result<Option<Vec<Packet>>> {
    let mut cmd = tools::command(ffmpeg);
    cmd.args(["-hide_banner", "-nostdin", "-loglevel", "error"]);
    // (How long to list goes where a clip's length does, on the output, for
    // the times ffmpeg makes: on the input, it gives the sound after a jump
    // other times than it has in a clip.)
    let length = ["-t".to_string(), format!("{:.6}", to - from)];
    if own {
        cmd.args(["-copyts", "-start_at_zero"]).args(&length);
    }
    if from > 0.0 {
        cmd.args(["-ss", &format!("{from:.6}")]);
    }
    tools::ffmpeg_allow_for(&mut cmd, &tools::decoders(path), path).arg("-i").arg(path).args(of).args([
        "-c",
        "copy",
        "-copyinkf",
        "-copypriorss",
        "1",
    ]);
    if !own {
        cmd.args(&length);
    }
    cmd.args(["-f", "framecrc", "pipe:1"]);
    let out = tools::output_within(&mut cmd, Duration::MAX, cancel).context("run ffmpeg")?.ok_or(crate::Canceled)?;
    Ok(out.status.success().then(|| parse_packets(&String::from_utf8_lossy(&out.stdout))))
}

fn parse_packets(listed: &str) -> Vec<Packet> {
    let mut ticks = [0.0; 2];
    let mut packets = Vec::new();
    for line in listed.lines() {
        // "#tb 0: 1/90000", a stream's tick; then a line for each packet,
        // "0,  48000,  51000,  1500,  2110, 0x9d1c3a5e, F=0x0": its stream,
        // and in ticks when it's decoded and shown and how long it lasts. Its
        // flags are left out for a keyframe, but not for a damaged one (0x3).
        if let Some((stream, tick)) = line.strip_prefix("#tb ").and_then(|l| l.split_once(": ")) {
            let tick = tick.split_once('/').and_then(|(n, d)| Some(n.parse::<f64>().ok()? / d.parse::<f64>().ok()?));
            if let (Ok(stream), Some(tick)) = (stream.parse::<usize>(), tick)
                && stream < ticks.len()
            {
                ticks[stream] = tick;
            }
            continue;
        }
        let fields: Vec<f64> = line.split(',').map_while(|f| f.trim().parse().ok()).collect();
        let &[stream, at, shown, lasts, ..] = fields.as_slice() else { continue };
        let stream = stream as usize;
        let Some(tick) = ticks.get(stream) else { continue };
        let flags = line.split(", ").find_map(|f| f.strip_prefix("F=0x"));
        let key = flags.is_none_or(|flags| u32::from_str_radix(flags, 16).is_ok_and(|flags| flags & 1 == 1));
        packets.push(Packet { stream, at: at * tick, shown: shown * tick, lasts: lasts * tick, key });
    }
    packets
}

/// The frame showing at `time` seconds into `path`, as a JPEG `width` pixels
/// wide, turned as its display matrix says.
pub fn frame(ffmpeg: &Path, path: &Path, time: f64, width: u32) -> Result<Vec<u8>> {
    let time = time.max(0.0);
    // Some files are read from further back: see `read_back`. Any other from
    // half a millisecond early, as a clip is cut (`clips::cut`): rounded past
    // a frame's own time, it gave the next one.
    let back = read_back(path, time);
    let seek = seek_to(path, time - if back > 0.0 { back } else { 0.0005 });
    // The frames up to `time` (a millisecond's leeway, for a time on a frame's
    // own) are all put at 0, and `fps` gives the last of them, once there's one
    // later or the last ends later: past the end there's none. (Its rate
    // matters little, for one frame.)
    let up_to = time - seek + 1e-3;
    let filters = format!("setpts='if(lt(T,{up_to:.6}),0,PTS)',fps=1000:start_time=0,scale={width}:-2");
    let mut cmd = tools::command(ffmpeg);
    tools::ffmpeg_allow_for(&mut cmd, &tools::decoders(path), path)
        .args(["-hide_banner", "-nostdin", "-loglevel", "error"])
        .args(from_keyframe(path))
        .args(self::seek(path, seek))
        .arg("-i")
        .arg(path)
        .args(sound_beside(ffmpeg, path))
        .args(["-frames:v", "1", "-vf", &filters, "-f", "image2pipe", "-c:v", "mjpeg", "pipe:1"])
        .stdin(Stdio::null());
    let out = tools::output(&mut cmd).context("run ffmpeg")?;
    if !out.status.success() || out.stdout.is_empty() {
        bail!("ffmpeg couldn't read a frame: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(out.stdout)
}

/// Whether `path` is inside `dir`, such as a file in the app's own data folder.
pub fn is_inside(path: &Path, dir: &Path) -> bool {
    let (Ok(path), Ok(dir)) = (dunce::canonicalize(path), dunce::canonicalize(dir)) else { return false };
    path.starts_with(dir)
}

struct Streams {
    duration: Option<f64>,
    audio: bool,
    /// A video stream that isn't cover art.
    picture: bool,
}

fn parse_streams(details: &str) -> Streams {
    let duration = details.lines().find_map(|l| {
        let rest = l.trim().strip_prefix("Duration: ")?;
        let hms = rest.split(',').next()?;
        let mut parts = hms.split(':').map(|p| p.parse::<f64>().ok());
        let (h, m, s) = (parts.next()??, parts.next()??, parts.next()??);
        Some(h * 3600.0 + m * 60.0 + s)
    });
    let stream = |kind: &str| {
        details.lines().any(|l| l.trim_start().starts_with("Stream #") && l.contains(kind) && !is_cover(l))
    };
    Streams { duration, audio: stream(": Audio:"), picture: stream(": Video:") }
}

/// A local VOD's file, if it's still where it was added.
pub fn source(path: &str) -> Result<PathBuf> {
    let path = PathBuf::from(path);
    if !path.is_file() {
        bail!("The file is no longer at {}.", tools::shown(&path));
    }
    Ok(path)
}

/// Whether the file at `path` ends before it says it does: a copy cut off,
/// which ffmpeg gives the length of the whole, written at its start. An MP4
/// or MOV says how long each of its parts is, an MKV or WebM how long all
/// after its header is. Any other isn't asked, one whose recorder never wrote
/// its lengths doesn't know, and one of more than `MOST_PARTS` isn't read on:
/// false.
pub fn ends_early(path: &Path) -> std::io::Result<bool> {
    let mut file = std::fs::File::open(path)?;
    let len = file.metadata()?.len();
    let head = read_at(&mut file, 0, 64)?;
    if head.starts_with(&EBML) {
        return Ok(matroska_end(&head).is_some_and(|end| end > len));
    }
    if head.get(4..8) != Some(b"ftyp") {
        return Ok(false);
    }
    let mut at = 0;
    let mut parts = 0;
    while at < len {
        parts += 1;
        if parts > MOST_PARTS {
            return Ok(false);
        }
        // A box: its length (1: it's in the eight bytes after its name; 0: to the end), its name.
        let head = read_at(&mut file, at, 16)?;
        let (Some(short), Some(name)) = (number(head.get(..4)), head.get(4..8)) else { return Ok(true) };
        // (Not a box's name: something else follows the last one.)
        if !name.iter().all(|b| (b' '..=b'~').contains(b) || *b == 0xa9) {
            return Ok(false);
        }
        let long = match short {
            1 => number(head.get(8..16)),
            _ => Some(short),
        };
        match long {
            Some(long) if long >= 8 => at = at.saturating_add(long),
            Some(_) => return Ok(false),
            None => return Ok(true),
        }
    }
    Ok(at > len)
}

/// The most parts of an MP4 `ends_early` goes through. A recording in pieces
/// of a second, four parts each, has 170,000 in 12 hours; one made to have
/// millions, small when packed, held the window up while they were read.
const MOST_PARTS: usize = 1_000_000;

/// The names of a Matroska file's two parts: its header, and the segment that
/// holds the rest.
const EBML: [u8; 4] = [0x1a, 0x45, 0xdf, 0xa3];
const SEGMENT: [u8; 4] = [0x18, 0x53, 0x80, 0x67];

/// Where a Matroska file that starts with `head` ends, as it says, if it does.
fn matroska_end(head: &[u8]) -> Option<u64> {
    // The length written at `at`, and where it ends. Its first byte's leading zeros count the
    // bytes that follow, and a one ends them; all ones after that is a length not known.
    let length = |at: usize| {
        let zeros = head.get(at)?.leading_zeros() as usize;
        let bytes = head.get(at..at + zeros + 1).filter(|_| zeros < 8)?;
        let all_ones = (1u64 << (7 * (zeros + 1))) - 1;
        let value = number(Some(bytes))? & all_ones;
        (value != all_ones).then_some((value, at + zeros + 1))
    };
    let (header, start) = length(EBML.len())?;
    let segment = start.checked_add(usize::try_from(header).ok()?)?;
    let start = segment.checked_add(SEGMENT.len())?;
    let (rest, start) = length(start).filter(|_| head.get(segment..start) == Some(&SEGMENT[..]))?;
    rest.checked_add(start as u64)
}

/// `bytes` as one number, the first the highest.
fn number(bytes: Option<&[u8]>) -> Option<u64> {
    Some(bytes?.iter().fold(0, |value, byte| value << 8 | u64::from(*byte)))
}

/// What's in `file` from `at` on, up to `most` bytes.
fn read_at(file: &mut std::fs::File, at: u64, most: u64) -> std::io::Result<Vec<u8>> {
    use std::io::{Read, Seek, SeekFrom};
    let mut bytes = Vec::new();
    file.seek(SeekFrom::Start(at))?;
    file.take(most).read_to_end(&mut bytes)?;
    Ok(bytes)
}

#[cfg(test)]
mod tests;
