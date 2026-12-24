//! Video and audio files on this computer, added by dropping them on the app.
//! They're transcribed where they are: the app reads them but never copies,
//! moves or deletes them.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{LazyLock, Mutex};
use std::time::SystemTime;

use anyhow::{Context, Result, bail};

use crate::fetch::VodInfo;
use crate::tools;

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

/// Network shares and device paths (\\server\share, \\?\UNC\, \\.\): opening
/// one can make Windows sign in to someone else's server with the user's credentials.
fn is_remote(path: &Path) -> bool {
    let p = path.to_string_lossy();
    p.starts_with("\\\\") || p.starts_with("//")
}

/// Reads a file's details with ffmpeg, refusing anything with neither a
/// picture nor sound (a video without sound is kept to play and edit, with
/// nothing to transcribe).
/// The file's absolute path is its id, so adding it twice finds the first one.
pub fn probe(ffmpeg: &Path, path: &Path) -> Result<VodInfo> {
    if is_remote(path) {
        bail!("{} is on another computer. Copy it to this one first.", tools::shown(path));
    }
    if !is_media(path) {
        bail!("{} isn't a video or audio file VODscribe can use.", tools::shown(path));
    }
    // dunce gives plain C:\ paths on Windows, not \\?\C:\.
    let path = dunce::canonicalize(path).with_context(|| format!("{} can't be opened.", tools::shown(path)))?;
    if !is_media(&path) {
        bail!("{} isn't a video or audio file VODscribe can use.", tools::shown(&path));
    }
    if !path.is_file() {
        bail!("{} isn't a file.", tools::shown(&path));
    }
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    // With no output, ffmpeg prints the file's details to stderr and exits with an error.
    let mut cmd = tools::command(ffmpeg);
    tools::ffmpeg_allow(&mut cmd, tools::FFMPEG_AUDIO)
        .args(["-hide_banner", "-nostdin", "-i"])
        .arg(&path)
        .stdin(Stdio::null());
    let out = tools::output(&mut cmd).context("run ffmpeg")?;
    let details = String::from_utf8_lossy(&out.stderr);
    let streams = parse_streams(&details);
    if !streams.audio && !streams.picture {
        bail!("{name} has no picture and no sound.");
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
        duration: streams.duration,
        thumbnail: None,
        published: None,
        started_at: None,
    })
}

/// The codecs of `path`'s first video and audio streams, as ffmpeg names them
/// (cover art, an "attached pic", isn't video).
pub fn codecs(ffmpeg: &Path, path: &Path) -> Result<crate::playable::Streams> {
    let mut cmd = tools::command(ffmpeg);
    tools::ffmpeg_allow(&mut cmd, tools::FFMPEG_AUDIO)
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
            .filter(|l| l.trim_start().starts_with("Stream #") && !l.contains("(attached pic)"))
            .find_map(|l| l.split_once(kind)?.1.split([' ', ',', '(']).next().map(str::to_string))
            .filter(|c| !c.is_empty())
    };
    crate::playable::Streams { video: first(": Video: "), audio: first(": Audio: ") }
}

/// The frame rate of `path`'s first video stream, as ffmpeg reads it; None
/// for sound alone.
pub fn frame_rate(ffmpeg: &Path, path: &Path) -> Result<Option<f64>> {
    let mut cmd = tools::command(ffmpeg);
    tools::ffmpeg_allow(&mut cmd, tools::FFMPEG_AUDIO)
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
    pub audio: bool,
    /// Its length in seconds, as ffmpeg reads it.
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

/// What's in `path` (`Media`), as ffmpeg reads it.
pub fn media(ffmpeg: &Path, path: &Path) -> Result<Media> {
    let mut cmd = tools::command(ffmpeg);
    tools::ffmpeg_allow_for(&mut cmd, tools::FFMPEG_AUDIO, path)
        .args(["-hide_banner", "-nostdin", "-i"])
        .arg(path)
        .stdin(Stdio::null());
    let version = version(path);
    let out = tools::output(&mut cmd).context("run ffmpeg")?;
    let details = String::from_utf8_lossy(&out.stderr);
    if seeks_late(path) {
        COPIES.lock().unwrap().insert(path.to_path_buf(), (version, can_copy(&details)));
    }
    Ok(parse_media(&details))
}

fn parse_media(details: &str) -> Media {
    let streams = || details.lines().filter(|l| l.trim_start().starts_with("Stream #"));
    let mut lines = details.lines();
    let video = lines
        .find(|l| l.trim_start().starts_with("Stream #") && l.contains(": Video: ") && !l.contains("(attached pic)"));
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
    Media { picture, audio: streams().any(|l| l.contains(": Audio: ")), duration: parse_streams(details).duration }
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

fn parse_frame_rate(details: &str) -> Option<f64> {
    let line = details
        .lines()
        .find(|l| l.trim_start().starts_with("Stream #") && l.contains(": Video: ") && !l.contains("(attached pic)"))?;
    // "…, 1920x1080, 6000 kb/s, 29.97 fps, 29.97 tbr, …". Rates ffmpeg shows
    // as "120k" are a timebase, not a picture rate: unknown.
    let shown = line.split(", ").find_map(|part| part.strip_suffix(" fps")?.parse::<f64>().ok())?;
    (shown > 0.0).then(|| exact_rate(shown))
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
/// seconds at 30 fps, 10.4 at 24.
pub const CUT_BACK: f64 = 12.0;

/// Whether ffmpeg's seek in `path` can land after a keyframe it should
/// have started from: MPEG-TS, the one format the app takes without an
/// index of its keyframes (`SEEK_BACK`).
pub fn seeks_late(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("ts"))
}

/// How far before a time asked the picture of `path` is read from, what's
/// before the time then dropped: `SEEK_BACK` in an MPEG-TS file, `lead` in any
/// other.
pub fn read_back(path: &Path) -> f64 {
    if seeks_late(path) { SEEK_BACK } else { lead(path) }
}

/// How long before one of its keyframes a frame of `path` can be for which
/// ffmpeg's seek starts from that keyframe, too late to give it (`mp4::lead`):
/// 0 for most files, a few frames' time for one with open GOPs (as x265 makes
/// them, the app's own H.265 clips among them). A seek that much earlier starts
/// from the keyframe before. At most `LONGEST_LEAD`.
pub fn lead(path: &Path) -> f64 {
    let indexed = |e: &std::ffi::OsStr| ["mp4", "m4v", "mov"].iter().any(|mp4| e.eq_ignore_ascii_case(mp4));
    if !path.extension().is_some_and(indexed) {
        return 0.0;
    }
    let version = version(path);
    let known = LEADS.lock().unwrap().get(path).copied();
    if let Some((_, lead)) = known.filter(|(of, _)| *of == version) {
        return lead;
    }
    // Times written to the millisecond are up to two off, which is no lead;
    // and a millisecond more, for a seek rounded to one.
    let lead = crate::mp4::lead(path).filter(|lead| *lead > 0.003).map_or(0.0, |lead| (lead + 0.001).min(LONGEST_LEAD));
    LEADS.lock().unwrap().insert(path.to_path_buf(), (version, lead));
    lead
}

/// The most `lead` says. Open GOPs need less: sixteen frames, the most x264 and
/// x265 put between two others, are 0.67 s at 24 a second. A keyframe after a
/// picture that stood still waits as long as that did, and every seek in the
/// file would be read from as far back, for the times in that still alone. (An
/// edit's pieces are read from this far back in any file: render.rs,
/// `READ_BEFORE`.)
const LONGEST_LEAD: f64 = 1.0;

/// `lead` of the files it was asked for, so that not each seek in one reads
/// its index again.
static LEADS: LazyLock<Mutex<HashMap<PathBuf, (Version, f64)>>> = LazyLock::new(Default::default);

/// ffmpeg's options for reading `path` from `seconds` into it, to go before
/// its `-i`. ffmpeg counts them from the file's first timestamp, which for
/// most files is what the app calls 0. A VOD's section
/// (`footage::is_footage`) has its 0 where it was cut and its first
/// timestamp at the first sound or picture kept after that: milliseconds
/// later, or seconds, where a stream has both together and nothing is kept
/// before its next keyframe. Every seek landed that much late. There ffmpeg
/// is told that the seconds are the file's own.
pub fn seek(path: &Path, seconds: f64) -> Vec<String> {
    let mut options = vec!["-ss".to_string(), format!("{seconds:.6}")];
    if crate::footage::is_footage(path) {
        options.extend(["-seek_timestamp".to_string(), "1".to_string()]);
    }
    options
}

/// What to ask ffmpeg for besides the sound of `path`, or besides its picture,
/// and keep nothing of: the other one. ffmpeg takes an MPEG-TS file to start
/// where the first of the streams it's asked for does. Asked for one alone,
/// it would say that it starts at 0 though it starts seconds after the other,
/// and the two would play out of step. Nothing, for other files, and where
/// ffmpeg can't copy the other (`can_copy`).
pub(crate) const PICTURE_BESIDE: [&str; 9] = ["-map", "0:v:0", "-c", "copy", "-t", "0", "-f", "null", "-"];
pub(crate) const SOUND_BESIDE: [&str; 9] = ["-map", "0:a:0", "-c", "copy", "-t", "0", "-f", "null", "-"];

/// `PICTURE_BESIDE`, for ffmpeg reading the sound of `path`.
pub fn picture_beside(ffmpeg: &Path, path: &Path) -> &'static [&'static str] {
    if copies(ffmpeg, path).picture { &PICTURE_BESIDE } else { &[] }
}

/// `SOUND_BESIDE`, for ffmpeg reading the picture of `path`.
pub fn sound_beside(ffmpeg: &Path, path: &Path) -> &'static [&'static str] {
    if copies(ffmpeg, path).sound { &SOUND_BESIDE } else { &[] }
}

/// Which of a file's picture and sound ffmpeg can copy.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Copies {
    picture: bool,
    sound: bool,
}

/// Of a file's length and time of change, by which one that's changed is known.
type Version = Option<(u64, Option<SystemTime>)>;

/// What `media` found of the MPEG-TS files it read, so that not each seek in
/// one reads it again.
static COPIES: LazyLock<Mutex<HashMap<PathBuf, (Version, Copies)>>> = LazyLock::new(Default::default);

fn version(path: &Path) -> Version {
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

/// The frame showing at `time` seconds into `path`, as a JPEG `width` pixels
/// wide, turned as its display matrix says.
pub fn frame(ffmpeg: &Path, path: &Path, time: f64, width: u32) -> Result<Vec<u8>> {
    let time = time.max(0.0);
    // Some files are read from further back and the frames before `time`
    // dropped (a millisecond's leeway, for a time on a frame's own): see
    // `read_back`.
    let back = read_back(path);
    // Any other from half a millisecond early, as a clip is cut
    // (`clips::cut`): rounded past a frame's own time, it gave the next one.
    let seek = (time - if back > 0.0 { back } else { 0.0005 }).max(0.0);
    let mut filters = format!("scale={width}:-2");
    if back > 0.0 && seek < time {
        filters = format!("trim=start={:.6},setpts=PTS-STARTPTS,{filters}", (time - seek - 1e-3).max(0.0));
    }
    let mut cmd = tools::command(ffmpeg);
    tools::ffmpeg_allow_for(&mut cmd, &format!("{},{}", tools::FFMPEG_AUDIO, tools::FFMPEG_PICTURE), path)
        .args(["-hide_banner", "-nostdin", "-loglevel", "error"])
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
        details
            .lines()
            .any(|l| l.trim_start().starts_with("Stream #") && l.contains(kind) && !l.contains("(attached pic)"))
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

#[cfg(test)]
mod tests;
