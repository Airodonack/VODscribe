//! Rendering an edit: pieces of media files (stretches of clips, say), one
//! after another, as one file encoded as clips are (`ClipEncoding`: MP4, or
//! MOV for editors). Each piece is trimmed to the frame, its picture and
//! sound at their own times in its file, brought to one picture size and
//! frame rate (scaled to fit, with black bars) and one sound format, then
//! they're joined. A piece without sound gets silence, and one without a
//! picture a black one; one without a file at all (a hole: its footage is
//! gone) both. An edit with no pictures at all makes sound alone (an M4A, or
//! a WAV).

use std::fmt::Write;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{Context, Result, bail};

use crate::local::{self, Media, Picture};
use crate::settings::ClipEncoding;
use crate::{joined, tools};

/// A stretch of a media file, `start` to `end` seconds into it; with no
/// file, a hole as long, black and silent.
#[derive(Debug, Clone, PartialEq)]
pub struct Piece {
    pub source: Option<PathBuf>,
    pub start: f64,
    pub end: f64,
}

/// The picture an edit's rendered at: as given, or else its first picture's.
pub fn picture_of(sources: &[Media], given: Option<Picture>) -> Option<Picture> {
    // At the rate its frames come at, not their average, or what moves in it,
    // and in every other piece, would lose most of its frames.
    let first = sources.iter().find_map(|m| Some(Picture { fps: m.steady.unwrap_or(m.picture?.fps), ..m.picture? }))?;
    // Even sizes, which 4:2:0 and 4:2:2 need.
    let even = |n: u32| n.max(2) & !1;
    let p = given.unwrap_or(first);
    Some(Picture { width: even(p.width), height: even(p.height), fps: if p.fps > 0.0 { p.fps } else { 30.0 }, ..p })
}

/// How far before a piece its file is read from, or a little more: from the
/// keyframe before that, for the frame showing as the piece starts, which
/// can be seconds older where the picture stands still. (An MPEG-TS file's
/// is from further back, `local::read_from`, and an MP4's can be:
/// `local::lead`.)
const READ_BEFORE: f64 = 1.0;

/// The most pieces one ffmpeg is given; an edit of more is made in parts,
/// which are joined. Each piece is an input of its own, with what it may be
/// read by and its filters: 1,500 characters, besides its path, of the 32,767
/// a command line may have on Windows. It has decoders of its own too, all
/// there from the start, so this is also what bounds a long edit's memory.
const AT_ONCE: usize = 16;

/// Seconds a cut's time is moved earlier, so neither rounding nor a time base
/// puts a frame that starts there before it (as in `clips::cut`).
const EARLY: f64 = 0.0005;

/// How long a picture is held past its last frame, at most: a piece can
/// start long after that, where a file's sound goes on without one. ffmpeg
/// needs an end to it, though the piece's comes first.
const HELD: f64 = 3600.0;

/// ffmpeg's filtergraph for `pieces`, each `(input, start, end)` (no input:
/// a hole), of inputs holding `inputs`, at `picture` (None: sound alone).
/// Its outputs are [v] (with a picture) and [a].
///
/// Picture and sound keep their times from the piece's start, so they stay in
/// step whichever of them starts late or has a part missing. Where the
/// picture has no frame, the one showing is held (the first one, before it):
/// a screen recording has none while it stands still. Where the sound has
/// none, there's silence. But a picture that starts within a frame of the
/// piece's start starts with it: a file's frames fall anywhere between two
/// times (21 ms after the sound's, in ffmpeg's own .ts files), and one held
/// for part of a frame would be shown twice.
///
/// Each piece begins and ends on a frame of the edit, the one nearest its own
/// time there, so what a piece's length leaves over isn't added up over the
/// pieces. `before` is how long the edit is up to these. Its sound is moved
/// by as much as that is off, half a frame at most, and two stretches that
/// follow on in their file still do.
pub fn graph(pieces: &[(Option<usize>, f64, f64)], inputs: &[Media], picture: Option<Picture>, before: f64) -> String {
    const HOLE: Media = Media { picture: None, steady: None, audio: false, duration: None };
    const STEREO: &str = "aformat=sample_fmts=fltp:channel_layouts=stereo";
    let mut g = String::new();
    // Where the piece begins in the edit, by its time and by its frame.
    let nearest = |time: f64| picture.map_or(0.0, |p| (time * p.fps).round());
    let (mut at, mut frame) = (before, nearest(before));
    for (i, &(input, start, end)) in pieces.iter().enumerate() {
        let media = input.map_or(HOLE, |n| inputs[n]);
        let input = input.unwrap_or(0);
        let from = (start - EARLY).max(0.0);
        // Its length as it's made, and how much later than its time it begins.
        let (mut length, mut later) = (end - start, 0.0);
        if let Some(p) = picture {
            let (w, h, fps) = (p.width, p.height, p.fps);
            let frames = (nearest(at + length) - frame).max(1.0);
            later = frame / fps - at;
            at += length;
            frame += frames;
            length = frames / fps;
            if media.picture.is_some() {
                // (Held before the times are set: that takes the picture's
                // rate from it, by which it's held.)
                let _ = write!(
                    g,
                    "[{input}:v:0]tpad=stop_duration={:.0}:stop_mode=clone,{},\
                     fps={fps}:start_time=0,trim=end_frame={frames},\
                     scale={w}:{h}:force_original_aspect_ratio=decrease,pad={w}:{h}:(ow-iw)/2:(oh-ih)/2,\
                     setsar=1,format=yuv420p[v{i}];",
                    length + HELD,
                    local::showing_from(from, from)
                );
            } else {
                let lasts = (frames - 0.5) / fps;
                let _ = write!(g, "color=c=black:s={w}x{h}:r={fps}:d={lasts:.6},format=yuv420p[v{i}];");
            }
        }
        let silence = format!("anullsrc=r=48000:cl=stereo,atrim=duration={length:.6},{STEREO}");
        if media.audio {
            // Silence is put in before the sound and in it, and joined on
            // after it: with none of the piece's sound there at all, ffmpeg
            // has no format for it, and fails or waits for ever.
            let from = from + later;
            let to = from + length;
            let _ = write!(
                g,
                "[{input}:a:0]atrim=start={from:.6}:end={to:.6},asetpts=PTS-({from:.6})/TB,\
                 aresample=48000:async=1:first_pts=0,{STEREO}[s{i}];{silence}[q{i}];\
                 [s{i}][q{i}]concat=v=0:a=1,atrim=end={length:.6}[a{i}];"
            );
        } else {
            let _ = write!(g, "{silence}[a{i}];");
        }
    }
    for i in 0..pieces.len() {
        if picture.is_some() {
            let _ = write!(g, "[v{i}]");
        }
        let _ = write!(g, "[a{i}]");
    }
    let v = picture.is_some() as u8;
    let _ = write!(g, "concat=n={}:v={v}:a=1", pieces.len());
    g.push_str(if picture.is_some() { "[v][a]" } else { "[a]" });
    g
}

/// Renders `pieces` one after another into `out` (an MP4, or an M4A if none
/// has a picture), at `picture` or the first piece's, with `chapters` (start,
/// title; a WAV has none), reporting progress from 0 to 1. `out` is replaced
/// only once the new one is whole.
#[allow(clippy::too_many_arguments)]
pub fn render(
    ffmpeg: &Path,
    pieces: &[Piece],
    picture: Option<Picture>,
    chapters: &[(f64, String)],
    encoding: ClipEncoding,
    out: &Path,
    cancel: &AtomicBool,
    progress: impl FnMut(f64),
) -> Result<PathBuf> {
    encode_pieces(ffmpeg, pieces, picture, chapters, encoding, out, cancel, progress)
}

/// `chapters` (start, title) of a video `length` seconds long, as an ffmpeg
/// metadata file: each to the next one's start, the last to the end.
pub fn chapters_file(chapters: &[(f64, String)], length: f64) -> String {
    // =, ;, # and \ are escaped with a backslash in a value; a title's
    // control characters (line ends among them, which would end its line
    // there) are spaces.
    let escaped = |text: &str| {
        let mut out = String::new();
        for c in text.chars() {
            if matches!(c, '=' | ';' | '#' | '\\') {
                out.push('\\');
            }
            out.push(if c.is_control() { ' ' } else { c });
        }
        // ffmpeg reads a backslash at a line's end as escaping the line end
        // (an escaped one too), and the next chapter would be lost: a space after.
        if out.ends_with('\\') {
            out.push(' ');
        }
        out
    };
    let ms = |t: f64| (t.clamp(0.0, length) * 1000.0).round() as i64;
    let mut out = String::from(";FFMETADATA1\n");
    for (i, (start, title)) in chapters.iter().enumerate() {
        let end = chapters.get(i + 1).map_or(length, |(next, _)| *next);
        if ms(end) <= ms(*start) {
            continue;
        }
        let _ = write!(
            out,
            "[CHAPTER]\nTIMEBASE=1/1000\nSTART={}\nEND={}\ntitle={}\n",
            ms(*start),
            ms(end),
            escaped(title)
        );
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn encode_pieces(
    ffmpeg: &Path,
    pieces: &[Piece],
    given: Option<Picture>,
    chapters: &[(f64, String)],
    encoding: ClipEncoding,
    out: &Path,
    cancel: &AtomicBool,
    mut progress: impl FnMut(f64),
) -> Result<PathBuf> {
    if pieces.is_empty() {
        bail!("There's nothing to render.");
    }
    if let Some(p) = pieces.iter().find(|p| p.end.partial_cmp(&p.start) != Some(std::cmp::Ordering::Greater)) {
        bail!("A piece has to end after it starts ({} to {}).", p.start, p.end);
    }
    // Each file read once for what it holds; each piece an input of its own,
    // read from a little before it, so a piece hours into a file starts at once.
    let split = by_stream(ffmpeg, pieces, cancel)?;
    let mut read: Vec<(&Path, Media)> = Vec::new();
    let mut inputs = Vec::new();
    for (p, stream) in &split {
        let Some(source) = &p.source else {
            inputs.push((p, None));
            continue;
        };
        let media = match read.iter().find(|(s, _)| *s == source) {
            Some((_, m)) => *m,
            None => {
                let m = local::media(ffmpeg, source).with_context(|| format!("read {}", tools::shown(source)))?;
                read.push((source, m));
                m
            }
        };
        let seeks_late = local::seeks_late(source);
        let (mut hushed, mut jumps) = (false, false);
        let seek = if stream.is_some() {
            (p.start - joined::BEFORE).max(0.0)
        } else if seeks_late {
            // (Listing its packets takes a while, over many pieces.)
            if cancel.load(Ordering::Relaxed) {
                return Err(crate::Canceled.into());
            }
            let read = local::read_from(ffmpeg, source, p.start, p.end, cancel)?;
            (hushed, jumps) = (read.hushed, read.jumps);
            read.at
        } else {
            local::seek_to(source, p.start - READ_BEFORE.max(local::lead(source, p.start)))
        };
        let both = media.picture.is_some() && media.audio;
        let seek = if both { local::or_start(ffmpeg, source, seek) } else { seek };
        inputs.push((p, Some(Input { source, stream: stream.as_ref(), media, seek, hushed, jumps })));
    }
    let media: Vec<Media> = inputs.iter().filter_map(|(_, input)| Some(input.as_ref()?.media)).collect();
    let picture = picture_of(&media, given);
    let length: f64 = pieces.iter().map(|p| p.end - p.start).sum();
    // Named for what it holds, found only now: sound alone is an .m4a or .wav
    // (beside, not over, a file of that name already there).
    let named = out.with_extension(crate::clips::extension(picture.is_none(), encoding.format()));
    let out = &match (named != out, named.parent(), named.file_name()) {
        (true, Some(dir), Some(name)) if named.exists() => crate::clips::unique_path(dir, &name.to_string_lossy()),
        _ => named,
    };

    let dir = out.parent().context("no folder for the video")?;
    std::fs::create_dir_all(dir)?;
    let name = out.file_name().context("no file name for the video")?.to_string_lossy();
    let part = dir.join(format!(".{name}.part"));
    let mut args = crate::clips::output_args(encoding, picture.is_some());
    // What's made on the way, gone once this is done, however it ends.
    let mut on_the_way = OnTheWay::default();
    // How much of the work is done by when the video itself is made.
    let mut done = 0.0;
    // Made in parts, one ffmpeg makes them all: their picture is joined as it is.
    let _same = (inputs.len() > AT_ONCE).then(|| crate::deps::keep(ffmpeg));
    let (mut cmd, sources, streams) = if inputs.len() <= AT_ONCE {
        reading(ffmpeg, &inputs, picture, 0.0)
    } else {
        done = 0.95;
        let mut before = 0.0;
        for (n, some) in inputs.chunks(AT_ONCE).enumerate() {
            let (mut cmd, _, streams) = reading(ffmpeg, some, picture, before);
            cmd.args(streams).args(part_args(&args)).args(["-progress", "pipe:1", "-y"]).arg(&part);
            let lasts: f64 = some.iter().map(|(p, _)| p.end - p.start).sum();
            let made = on_the_way.file(dir.join(format!(".{name}.{}.part", n + 1)));
            let progress = |p: f64| progress((before + p * lasts) / length * done);
            tools::encode(cmd, &part, made, lasts, cancel, progress, "the video")?;
            before += lasts;
        }
        let list = parts_list(&on_the_way.0)?;
        let listed = on_the_way.file(dir.join(format!(".{name}.parts.part")));
        crate::fresh::write(listed, list)?;
        args = joined_args(&args);
        joining(ffmpeg, listed, picture.is_some())
    };
    // The chapters, from a metadata file of their own read as the last input
    // (a WAV keeps none).
    let wav = out.extension().is_some_and(|e| e == "wav");
    let with_chapters = !chapters.is_empty() && !wav;
    if with_chapters {
        let marks = on_the_way.file(dir.join(format!(".{name}.chapters")));
        crate::fresh::write(marks, chapters_file(chapters, length))?;
        cmd.args(["-format_whitelist", "ffmetadata", "-protocol_whitelist", "file", "-f", "ffmetadata", "-i"])
            .arg(marks);
    }
    cmd.args(streams);
    // The output's tags and chapters are none of the sources' (`output_args`);
    // with chapters, the metadata file's instead, which has only those (its
    // chapters' titles come only with its metadata, not after a -1).
    let chapters_input = sources.to_string();
    if with_chapters {
        for pair in args.chunks_mut(2) {
            if matches!(pair, ["-map_metadata" | "-map_chapters", "-1"]) {
                pair[1] = &chapters_input;
            }
        }
    }
    cmd.args(args);
    cmd.args(["-progress", "pipe:1", "-y"]).arg(&part);
    let progress = |p: f64| progress(done + p * (1.0 - done));
    tools::encode(cmd, &part, out, length, cancel, progress, "the video")?;
    Ok(out.clone())
}

/// `pieces`, each of an Ogg of several streams (`joined`) made one piece for
/// each stream it's in: that stream's bytes, and the piece's times in it. The
/// last goes on past the file's end, in silence, as far as the piece did.
fn by_stream(ffmpeg: &Path, pieces: &[Piece], cancel: &AtomicBool) -> Result<Vec<(Piece, Option<Range<u64>>)>> {
    let mut split = Vec::new();
    for piece in pieces {
        let links = match &piece.source {
            Some(source) => joined::links(ffmpeg, source, std::time::Duration::MAX, cancel)?,
            None => None,
        };
        let Some(links) = links else {
            split.push((piece.clone(), None));
            continue;
        };
        let mut at = piece.start;
        for (n, link) in links.iter().enumerate() {
            let to = if n + 1 == links.len() { piece.end } else { piece.end.min(link.to) };
            // (Not one of a rounding's length.)
            if to > at + 1e-6 {
                let (start, end) = ((at - link.from).max(0.0), to - link.from);
                split.push((Piece { source: piece.source.clone(), start, end }, Some(link.bytes.clone())));
                at = to;
            }
        }
    }
    Ok(split)
}

/// A piece's file as ffmpeg's read it: what it holds, and from where, in
/// seconds.
struct Input<'a> {
    source: &'a Path,
    /// Which bytes of it are read, as a file of their own (`by_stream`).
    stream: Option<&'a Range<u64>>,
    media: Media,
    seek: f64,
    /// Whether its sound stops for long, and whether its times jump
    /// (`local::ReadFrom`).
    hushed: bool,
    jumps: bool,
}

/// An ffmpeg that reads `pieces`, how many inputs that makes, and the options
/// that join them into a picture (at `picture`) and sound to encode. The edit
/// is `before` seconds long up to them (`graph`).
fn reading(
    ffmpeg: &Path,
    pieces: &[(&Piece, Option<Input>)],
    picture: Option<Picture>,
    before: f64,
) -> (Command, usize, Vec<String>) {
    let mut cmd = tools::command(ffmpeg);
    cmd.args(["-hide_banner", "-nostdin", "-loglevel", "error"]);
    // (For all of them or none: where one jumps, a hush in another stays
    // taken for a jump.)
    let read = || pieces.iter().filter_map(|(_, input)| input.as_ref());
    if read().any(|input| input.hushed) && !read().any(|input| input.jumps) {
        cmd.args(local::NO_JUMP);
    }
    // Each input limited on its own: what's allowed is set for the next
    // input only, and a second piece's file would otherwise be read with
    // any format and decoder ffmpeg has.
    let (mut at, mut media) = (Vec::new(), Vec::new());
    for (piece, input) in pieces {
        let Some(input) = input else {
            at.push((None, 0.0, piece.end - piece.start));
            continue;
        };
        at.push((Some(media.len()), piece.start - input.seek, piece.end - input.seek));
        media.push(input.media);
        match input.stream {
            Some(_) => joined::allow(&mut cmd, input.source),
            None => tools::ffmpeg_allow_for(&mut cmd, &tools::decoders(input.source), input.source),
        };
        // The frames from the keyframe on (`READ_BEFORE`).
        cmd.args(local::from_keyframe(input.source));
        cmd.args(local::seek(input.source, input.seek)).arg("-i");
        match input.stream {
            Some(stream) => cmd.arg(joined::input(input.source, stream)),
            None => cmd.arg(input.source),
        };
    }
    let mut streams = vec!["-filter_complex".to_string(), graph(&at, &media, picture, before)];
    for stream in picture.map(|_| "[v]").into_iter().chain(["[a]"]) {
        streams.extend(["-map".to_string(), stream.to_string()]);
    }
    (cmd, media.len(), streams)
}

/// The same (`reading`) for the parts of an edit in `list` (`parts_list`).
/// Their picture is encoded already, to be copied (`joined_args`).
fn joining(ffmpeg: &Path, list: &Path, picture: bool) -> (Command, usize, Vec<String>) {
    let mut cmd = tools::command(ffmpeg);
    cmd.args(["-hide_banner", "-nostdin", "-loglevel", "error", "-format_whitelist", "concat,mov"])
        .args(["-codec_whitelist", &tools::decoders(list)])
        .args(["-protocol_whitelist", "file", "-f", "concat", "-safe", "0", "-i"])
        .arg(list);
    let mut streams = if picture { vec!["-map", "0:v:0"] } else { Vec::new() };
    // A part's sound can be a little shorter than its picture; the next one's
    // starts with its picture.
    streams.extend(["-map", "0:a:0", "-af", "aresample=async=1:min_hard_comp=0.001:first_pts=0"]);
    (cmd, 1, streams.into_iter().map(str::to_string).collect())
}

/// `args` (`clips::output_args`) for a part of an edit: a MOV, which holds
/// every picture an edit can have, and its sound not encoded yet, as that
/// can't be cut at any sample once it is.
fn part_args<'a>(args: &[&'a str]) -> Vec<&'a str> {
    let changed = args.chunks(2).flat_map(|pair| match pair {
        ["-c:a", _] => vec!["-c:a", "pcm_s16le"],
        ["-f", _] => vec!["-f", "mov"],
        ["-b:a" | "-movflags", _] => Vec::new(),
        _ => pair.to_vec(),
    });
    changed.collect()
}

/// `args` for an edit's parts joined: their picture copied.
fn joined_args<'a>(args: &[&'a str]) -> Vec<&'a str> {
    let changed = args.chunks(2).flat_map(|pair| match pair {
        ["-c:v", _] => vec!["-c:v", "copy"],
        ["-preset" | "-crf" | "-pix_fmt" | "-profile:v" | "-x265-params" | "-force_key_frames", _] => Vec::new(),
        _ => pair.to_vec(),
    });
    changed.collect()
}

/// `parts`, one after another, as ffmpeg's concat demuxer reads them.
fn parts_list(parts: &[PathBuf]) -> Result<Vec<u8>> {
    let mut list = b"ffconcat version 1.0\n".to_vec();
    for part in parts {
        let part = std::path::absolute(part)?;
        list.extend(b"file '");
        for &byte in part.as_os_str().as_encoded_bytes() {
            // In quotes, all but a quote is as it's written.
            list.extend(if byte == b'\'' { &b"'\\''"[..] } else { std::slice::from_ref(&byte) });
        }
        list.extend(b"'\n");
    }
    Ok(list)
}

/// Files made on the way to an edit's video, deleted with this.
#[derive(Default)]
struct OnTheWay(Vec<PathBuf>);

impl OnTheWay {
    fn file(&mut self, path: PathBuf) -> &Path {
        self.0.push(path);
        self.0.last().expect("the one just added")
    }
}

impl Drop for OnTheWay {
    fn drop(&mut self) {
        for file in &self.0 {
            let _ = std::fs::remove_file(file);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::local::Colour;
    use crate::testkit::real;

    const VIDEO: Media = Media {
        picture: Some(Picture { width: 1920, height: 1080, turned: false, fps: 30.0, colour: Colour::UNTAGGED }),
        steady: None,
        audio: true,
        duration: None,
    };
    const SILENT: Media = Media {
        picture: Some(Picture { width: 1280, height: 720, turned: false, fps: 60.0, colour: Colour::UNTAGGED }),
        steady: None,
        audio: false,
        duration: None,
    };
    const SOUND: Media = Media { picture: None, steady: None, audio: true, duration: None };

    #[test]
    fn chapter_titles_stay_on_their_line() {
        let file = chapters_file(&[(0.0, "a\rb\n[CHAPTER]".into()), (1.0, "ends in \\".into())], 2.0);
        assert_eq!(
            file,
            ";FFMETADATA1\n[CHAPTER]\nTIMEBASE=1/1000\nSTART=0\nEND=1000\ntitle=a b [CHAPTER]\n\
             [CHAPTER]\nTIMEBASE=1/1000\nSTART=1000\nEND=2000\ntitle=ends in \\\\ \n"
        );
    }

    #[test]
    fn the_graph_trims_fits_and_joins_each_piece() {
        let p = picture_of(&[VIDEO, SILENT], None);
        assert_eq!(
            p,
            Some(Picture { width: 1920, height: 1080, turned: false, fps: 30.0, colour: Colour::UNTAGGED }),
            "the first one's"
        );
        let g = graph(
            &[(Some(0), 1.0, 2.5), (Some(1), 0.0, 1.0), (Some(2), 3.0, 4.0), (None, 0.0, 2.0)],
            &[VIDEO, SILENT, SOUND],
            p,
            0.0,
        );
        assert!(g.starts_with("[0:v:0]tpad=") && g.contains("fps=30:start_time=0,trim=end_frame=45,scale=1920:1080:"));
        assert!(!g.contains("[1:a:0]"), "no sound to take from the silent one");
        assert!(g.contains("anullsrc=r=48000:cl=stereo,atrim=duration=1.000000"));
        assert!(g.contains("color=c=black:s=1920x1080:r=30:d=0.983333,"), "a picture for sound alone");
        assert!(g.contains("color=c=black:s=1920x1080:r=30:d=1.983333,format=yuv420p[v3];anullsrc"), "a hole");
        assert!(g.ends_with("[v0][a0][v1][a1][v2][a2][v3][a3]concat=n=4:v=1:a=1[v][a]"));
        let sound = graph(&[(Some(0), 0.0, 1.0)], &[SOUND], None, 0.0);
        assert_eq!(
            sound,
            "[0:a:0]atrim=start=0.000000:end=1.000000,asetpts=PTS-(0.000000)/TB,\
             aresample=48000:async=1:first_pts=0,aformat=sample_fmts=fltp:channel_layouts=stereo[s0];\
             anullsrc=r=48000:cl=stereo,atrim=duration=1.000000,\
             aformat=sample_fmts=fltp:channel_layouts=stereo[q0];\
             [s0][q0]concat=v=0:a=1,atrim=end=1.000000[a0];[a0]concat=n=1:v=0:a=1[a]"
        );
        let odd = Picture { width: 1081, height: 1921, turned: false, fps: 0.0, colour: Colour::UNTAGGED };
        assert_eq!(
            picture_of(&[VIDEO], Some(odd)),
            Some(Picture { width: 1080, height: 1920, turned: false, fps: 30.0, colour: Colour::UNTAGGED })
        );
        assert_eq!(picture_of(&[SOUND], Some(odd)), None, "no picture to make");
    }

    /// "Each piece begins and ends on a frame of the edit, the one nearest
    /// its own time there" (`graph`), whichever run of ffmpeg makes it; "two
    /// stretches that follow on in their file still do".
    #[test]
    fn pieces_begin_and_end_on_the_edits_frames() {
        let p = picture_of(&[VIDEO], None);
        let pieces: Vec<_> = (0..40).map(|n| (Some(0), 1.0 + n as f64 * 1.01, 1.0 + (n + 1) as f64 * 1.01)).collect();
        let whole = graph(&pieces, &[VIDEO], p, 0.0);
        let parts = graph(&pieces[..16], &[VIDEO], p, 0.0) + &graph(&pieces[16..], &[VIDEO], p, 16.0 * 1.01);
        for g in [whole, parts] {
            let after = |name: &str| -> Vec<f64> {
                let found = g.split(name).skip(1).map(|rest| rest.split([',', ':']).next().unwrap().parse().unwrap());
                found.collect()
            };
            assert_eq!(after("trim=end_frame=").iter().sum::<f64>(), 1212.0, "40.4 s at 30");
            // Each one's sound goes on from where the one before it stopped.
            let starts = after("atrim=start=");
            let ends: Vec<f64> = g
                .split("atrim=start=")
                .skip(1)
                .map(|rest| rest.split(":end=").nth(1).unwrap().split(',').next().unwrap().parse().unwrap())
                .collect();
            assert_eq!(starts.len(), 40);
            assert!(
                starts[1..].iter().zip(&ends).all(|(start, end)| (start - end).abs() < 1e-5),
                "{starts:?} {ends:?}"
            );
        }
    }

    /// An edit of more pieces than one command line can say on Windows
    /// (32,767 characters) is made by several, and joined; what's made on the
    /// way goes, if it fails partway too (`AT_ONCE`, `OnTheWay`).
    #[test]
    fn an_edit_of_many_pieces_is_made_in_parts() {
        use crate::testkit::{self, Ffmpeg};
        let dir = crate::TempDir::new("render-parts");
        let ffmpeg = Ffmpeg::at(dir.join("bin/ffmpeg"));
        // Nearly as long as a path is on Windows.
        let folder = dir.join("d".repeat(230usize.saturating_sub(dir.as_os_str().len()).max(20)));
        let source = folder.join("vod.mp4");
        std::fs::create_dir_all(&folder).unwrap();
        testkit::Media::video(60.0).write(&source);
        let pieces: Vec<Piece> =
            (0..40).map(|n| Piece { source: Some(source.clone()), start: n as f64, end: n as f64 + 1.0 }).collect();
        let clips = dir.join("it's clips");
        let out = clips.join("5-1.mp4");
        let left = || std::fs::read_dir(&clips).unwrap().map(|e| e.unwrap().file_name()).collect::<Vec<_>>();
        // Stopped once it's `stop_at` of the way.
        let make = |stop_at: f64| {
            let (stop, mut seen) = (AtomicBool::new(false), Vec::new());
            let made = render(ffmpeg.path(), &pieces, None, &[], ClipEncoding::default(), &out, &stop, |p| {
                assert!(crate::deps::is_kept(ffmpeg.path()), "a newer ffmpeg could make the next part");
                seen.push(p);
                stop.store(p > stop_at, std::sync::atomic::Ordering::Relaxed);
            });
            made.map(|_| seen)
        };
        let seen = make(2.0).unwrap();
        assert_eq!(left(), ["5-1.mp4"]);
        assert!(seen.is_sorted() && seen.last() == Some(&1.0), "{seen:?}");
        let made: Vec<usize> = ffmpeg.runs().iter().map(|run| run.iter().map(|a| a.len() + 3).sum()).collect();
        assert!(made.iter().all(|&long| long < 32_767), "{made:?}");
        // Stopped at its second part, the first one made.
        std::fs::remove_file(&out).unwrap();
        assert!(crate::is_canceled(&make(0.4).unwrap_err()));
        assert!(left().is_empty(), "{:?}", left());
        assert!(!crate::deps::is_kept(ffmpeg.path()));
    }

    /// A link where ffmpeg writes a render, or where its chapters are
    /// written, is taken away, never written through (`tools::encode`:
    /// "Whatever file is at `part` is taken away first, so a link there, a
    /// hard one too, is never written through."; fresh.rs, `write`).
    #[test]
    fn a_link_where_an_edit_is_rendered_is_not_written_through() {
        use crate::testkit::{Ffmpeg, Theirs};
        let dir = crate::TempDir::new("render-link");
        let ffmpeg = Ffmpeg::at(dir.join("bin/ffmpeg"));
        let source = dir.join("vod.mp4");
        crate::testkit::Media::video(60.0).write(&source);
        let clips = dir.join("clips");
        let pieces = [Piece { source: Some(source), start: 10.0, end: 20.0 }];
        let chapters = [(0.0, "Intro".to_string())];
        for name in [".5-1.mp4.part", ".5-1.mp4.chapters"] {
            let theirs = Theirs::new();
            if !theirs.linked_at(&clips.join(name)) {
                return;
            }
            let (out, never) = (clips.join("5-1.mp4"), AtomicBool::new(false));
            let made =
                render(ffmpeg.path(), &pieces, None, &chapters, ClipEncoding::default(), &out, &never, |_| {}).unwrap();
            theirs.untouched();
            assert!(made.is_file() && !made.is_symlink(), "{name}");
        }
    }

    /// An edit stopped while its pieces are looked up is stopped there,
    /// before a .ts one's packets are listed (`local::read_from`).
    #[test]
    fn an_edit_stopped_while_its_pieces_are_read_reads_no_more() {
        use crate::testkit::{Ffmpeg, Gate};
        let dir = crate::TempDir::new("render-stopped");
        let ffmpeg = Ffmpeg::at(dir.join("bin/ffmpeg"));
        let source = dir.join("vod.ts");
        crate::testkit::Media::video(60.0).write(&source);
        let looked = Gate::new();
        ffmpeg.holds_details(&looked);
        let pieces = [10.0, 30.0].map(|start| Piece { source: Some(source.clone()), start, end: start + 5.0 });
        let (out, stop) = (dir.join("clips/5-1.mp4"), AtomicBool::new(false));
        let err = std::thread::scope(|s| {
            let running = s.spawn(|| {
                render(ffmpeg.path(), &pieces, None, &[], ClipEncoding::default(), &out, &stop, |_| {}).unwrap_err()
            });
            looked.reached();
            stop.store(true, Ordering::Relaxed);
            looked.open();
            running.join().unwrap()
        });
        assert!(crate::is_canceled(&err), "{err:#}");
        assert!(!ffmpeg.runs().iter().flatten().any(|arg| arg == "framecrc"), "{:?}", ffmpeg.runs());
    }

    /// Two files (one without sound, at another size and rate) joined: as
    /// long as their pieces, at the first's size, with sound throughout.
    /// Skipped where ffmpeg isn't installed.
    #[test]
    fn renders_pieces_of_files_into_one() {
        let (Some(ffmpeg), Some(ffprobe)) = (real::ffmpeg(), real::ffprobe()) else { return };
        let dir = crate::TempDir::new("render");
        let make = |name: &str, args: &[&str]| {
            let path = dir.join(name);
            let ok = std::process::Command::new(&ffmpeg).args(["-v", "error", "-y"]).args(args).arg(&path).status();
            assert!(ok.unwrap().success());
            path
        };
        let a = make(
            "a.mp4",
            &["-f", "lavfi", "-i", "testsrc2=size=320x180:rate=30:duration=6", "-f", "lavfi", "-i", "sine=duration=6"],
        );
        let b = make(
            "b.mp4",
            &["-f", "lavfi", "-i", "testsrc2=size=200x200:rate=25:duration=4", "-an", "-metadata", "artist=Someone"],
        );
        // A second piece in a format the app doesn't read is refused, as a first would be.
        let nut = make("c.nut", &["-f", "lavfi", "-i", "testsrc2=size=64x64:rate=25:duration=1", "-an"]);
        let refused = [
            Piece { source: Some(a.clone()), start: 0.0, end: 1.0 },
            Piece { source: Some(nut), start: 0.0, end: 0.5 },
        ];
        let bad = dir.join("out").join("bad.mp4");
        assert!(
            render(&ffmpeg, &refused, None, &[], ClipEncoding::default(), &bad, &AtomicBool::new(false), |_| {})
                .is_err()
        );
        let pieces = [
            Piece { source: Some(a.clone()), start: 1.0, end: 2.5 },
            Piece { source: Some(b), start: 0.0, end: 2.0 },
            // A hole: black and silent.
            Piece { source: None, start: 0.0, end: 0.5 },
            Piece { source: Some(a), start: 4.0, end: 5.0 },
        ];
        let out = dir.join("out").join("edit.mp4");
        let mut seen = Vec::new();
        let chapters = [(0.0, "Intro".to_string()), (2.0, "Part = two; #2".to_string())];
        render(&ffmpeg, &pieces, None, &chapters, ClipEncoding::default(), &out, &AtomicBool::new(false), |p| {
            seen.push(p)
        })
        .unwrap();
        assert_eq!(seen.last(), Some(&1.0));
        let probe = |args: &[&str]| {
            let o = std::process::Command::new(&ffprobe).args(["-v", "error"]).args(args).arg(&out).output().unwrap();
            String::from_utf8_lossy(&o.stdout).trim().to_string()
        };
        let tags = probe(&["-show_entries", "format_tags", "-of", "csv=p=0"]);
        assert!(!tags.contains("Someone"), "{tags}");
        let streams = probe(&["-show_entries", "stream=codec_type,width,height,duration", "-of", "csv=p=0"]);
        let video: Vec<&str> = streams.lines().find(|l| l.starts_with("video")).unwrap().split(',').collect();
        assert_eq!(&video[1..3], ["320", "180"], "{streams}");
        let seconds = |kind: &str| -> f64 {
            streams.lines().find(|l| l.starts_with(kind)).unwrap().rsplit(',').next().unwrap().parse().unwrap()
        };
        assert!((seconds("video") - 5.0).abs() < 0.05, "{streams}");
        assert!((seconds("audio") - 5.0).abs() < 0.06, "{streams}");
        assert!(!dir.join("out").join(".edit.mp4.part").exists());
        // Its chapters: each to the next's start, the last to the end, titles as written.
        let marks = probe(&["-show_entries", "chapter=start_time,end_time:chapter_tags=title", "-of", "csv=p=0"]);
        let marks: Vec<Vec<&str>> = marks.lines().map(|l| l.split(',').collect()).collect();
        assert_eq!(marks.len(), 2, "{marks:?}");
        assert_eq!(marks[0][2], "Intro", "{marks:?}");
        assert_eq!(marks[1][2..].join(","), "Part = two; #2", "{marks:?}");
        let time = |s: &str| s.parse::<f64>().unwrap();
        assert!((time(marks[0][1]) - 2.0).abs() < 0.01 && (time(marks[1][0]) - 2.0).abs() < 0.01, "{marks:?}");
        assert!((time(marks[1][1]) - 5.0).abs() < 0.01, "{marks:?}");
        assert!(!dir.join("out").join(".edit.mp4.chapters").exists());

        // Sound alone, asked for as a video file: named for what it holds.
        let tone = make("tone.m4a", &["-f", "lavfi", "-i", "sine=duration=2"]);
        let asked = dir.join("out").join("sound.mov");
        let pieces = [Piece { source: Some(tone), start: 0.0, end: 1.0 }];
        // (A WAV keeps no chapters: they're left out.)
        let chapters = [(0.0, "Tone".to_string())];
        let mov =
            ClipEncoding { codec: crate::settings::ClipCodec::Dnxhr, quality: crate::settings::ClipQuality::Proxy };
        let made = render(&ffmpeg, &pieces, None, &chapters, mov, &asked, &AtomicBool::new(false), |_| {}).unwrap();
        assert_eq!(made, dir.join("out").join("sound.wav"));
        assert!(made.is_file() && !asked.exists());
    }

    /// "Each piece is trimmed to the frame" (the module doc), where it ends
    /// as the picture stands still too: a screen recording has no frames
    /// there, and the piece is no longer for it. Skipped where ffmpeg isn't
    /// installed.
    #[test]
    fn a_piece_that_ends_between_two_far_frames_is_no_longer_than_asked() {
        let (Some(ffmpeg), Some(ffprobe)) = (real::ffmpeg(), real::ffprobe()) else { return };
        let dir = crate::TempDir::new("render-still");
        let make = |name: &str, picture: &str| {
            let path = dir.join(name);
            let ok = std::process::Command::new(&ffmpeg)
                .args(["-v", "error", "-y", "-f", "lavfi", "-i", picture, "-f", "lavfi", "-i", "sine=duration=6"])
                .args(["-fps_mode", "vfr"])
                .arg(&path)
                .status();
            assert!(ok.unwrap().success());
            path
        };
        let plain = make("plain.mp4", "testsrc2=size=160x90:rate=30:duration=6");
        for name in ["still.mp4", "still.mkv"] {
            // No frame from 2 s to 5 s.
            let still = make(name, "testsrc2=size=160x90:rate=30:duration=6,select='lt(t\\,2)+gte(t\\,5)'");
            let piece = |source: &PathBuf, start, end| Piece { source: Some(source.clone()), start, end };
            let pieces = [piece(&plain, 0.0, 1.0), piece(&still, 1.0, 3.0), piece(&plain, 1.0, 2.0)];
            let out = dir.join("edit.mp4");
            render(&ffmpeg, &pieces, None, &[], ClipEncoding::default(), &out, &AtomicBool::new(false), |_| {})
                .unwrap();
            let shown = ["-v", "error", "-show_entries", "stream=codec_type,duration,nb_frames", "-of", "csv=p=0"];
            let said = std::process::Command::new(&ffprobe).args(shown).arg(&out).output().unwrap();
            let said = String::from_utf8_lossy(&said.stdout).into_owned();
            let of = |kind: &str| -> Vec<f64> {
                let line = said.lines().find(|l| l.starts_with(kind)).unwrap();
                line.split(',').skip(1).map(|n| n.parse().unwrap()).collect()
            };
            assert_eq!(of("video")[1], 120.0, "{name}, frames of four seconds at 30: {said}");
            assert!((of("audio")[0] - 4.0).abs() < 0.06, "{name}: {said}");
        }
    }
}
