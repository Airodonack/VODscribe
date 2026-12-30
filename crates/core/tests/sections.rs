//! Thumbnails, clips and edits made from a section of a VOD (what the app
//! downloads of a YouTube, Twitch or Kick VOD to make them from) show
//! exactly the frames asked for. Made with the real ffmpeg, the section as
//! yt-dlp has ffmpeg make one, from a VOD whose every frame's brightness
//! says its number, and read back. Skipped where there's no ffmpeg on PATH,
//! except where VODSCRIBE_TESTS_NEED_ALL is set (CI).

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::AtomicBool;

use vodscribe_core::clips::cut;
use vodscribe_core::footage::{keep, section_stem, sections};
use vodscribe_core::local;
use vodscribe_core::render::{Piece, render};
use vodscribe_core::settings::ClipEncoding;

const WIDTH: usize = 64;
const HEIGHT: usize = 36;

/// Brightnesses there are: frame 25 looks as frame 0 does.
const LEVELS: usize = 25;

/// The VODs' frame rates.
const RATES: [(&str, f64); 3] = [("30", 30.0), ("30000/1001", 30000.0 / 1001.0), ("60", 60.0)];

/// Where the sections are cut, in seconds of the VOD: between its keyframes,
/// which are 30 frames apart.
const CUTS: [f64; 3] = [1.317, 1.45, 1.683];

/// The same of the VODs that are a stream of pieces (`Files::stream`).
const STREAM_RATES: [(&str, f64); 2] = [("60", 60.0), ("60000/1001", 60000.0 / 1001.0)];
const STREAM_CUTS: [f64; 2] = [3.317, 4.45];

/// A folder of files, gone with it.
struct Files(PathBuf);

impl Drop for Files {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn ffmpeg() -> &'static Path {
    Path::new("ffmpeg")
}

fn ran(args: &[&str]) -> bool {
    let mut cmd = Command::new(ffmpeg());
    cmd.args(["-hide_banner", "-nostdin", "-v", "error", "-y"]).args(args);
    cmd.status().is_ok_and(|s| s.success())
}

impl Files {
    fn new(name: &str) -> Files {
        let dir = std::env::temp_dir().join(format!("vodscribe-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Files(dir)
    }

    /// A VOD whose picture and sound a site has apart, as YouTube does.
    fn vod(&self, rate: &str) -> Option<PathBuf> {
        self.made("vod.mp4", (rate, 12), "30", "0", &[])
    }

    /// A VOD that's a stream of pieces with picture and sound together, as
    /// Twitch has them. Its keyframes are 181 frames apart: a section of it is
    /// read from the next one after its cut, the sound before that left out as
    /// well.
    fn stream(&self, rate: &str) -> Option<PathBuf> {
        self.made("vod.m3u8", (rate, 12), "181", "0.1", &["-f", "hls", "-hls_time", "3", "-hls_list_size", "0"])
    }

    /// `seconds` of a VOD at `rate`, a keyframe every `apart` frames, with
    /// sound, which starts `sound` seconds in: `name`, written with `format`'s
    /// options. None to skip the test: no ffmpeg (or it has no x264).
    fn made(
        &self,
        name: &str,
        (rate, seconds): (&str, u32),
        apart: &str,
        sound: &str,
        format: &[&str],
    ) -> Option<PathBuf> {
        let path = self.0.join(name);
        let picture = format!(
            "color=black:s={WIDTH}x{HEIGHT}:r={rate}:d={seconds},format=yuv420p,geq=lum='16+8*mod(N\\,{LEVELS})':cb=128:cr=128"
        );
        let x264 = ["-c:v", "libx264", "-qp", "0", "-g", apart, "-bf", "2", "-pix_fmt", "yuv420p"];
        let tone = format!("sine=d={seconds}");
        let inputs = ["-f", "lavfi", "-i", &picture, "-itsoffset", sound, "-f", "lavfi", "-i", &tone];
        let made = ran(&[&inputs[..], &x264[..], format, &["-c:a", "aac", path.to_str().unwrap()][..]].concat());
        if !made {
            assert!(std::env::var_os("VODSCRIBE_TESTS_NEED_ALL").is_none(), "ffmpeg couldn't make a VOD");
            eprintln!("skipped: no ffmpeg (or no x264)");
        }
        made.then_some(path)
    }

    /// The section of `vod` from `from` seconds on, named as the app names
    /// one, in a folder named as its own (`footage::is_footage`), and made
    /// with the options yt-dlp gives ffmpeg for it (`fetch::Wanted::Section`):
    /// read from the keyframe before `from`, copied, and what's before `from`
    /// dropped. Its first timestamp is that of the first sound or picture
    /// left, after its 0.
    fn section(&self, vod: &Path, from: f64) -> PathBuf {
        let dir = self.0.join("footage");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(format!("{}.mkv", section_stem(7, from, from + 60.0)));
        let (at, vod, out) = (format!("{from:.3}"), vod.to_str().unwrap(), path.to_str().unwrap());
        assert!(ran(&["-ss", &at, "-i", vod, "-c", "copy", "-ss", "0", "-f", "matroska", out]), "a section from {at}");
        path
    }
}

/// The number, up to `LEVELS`, of each frame of `file` (or of the picture
/// `piped`).
fn numbers(file: &Path, piped: &[u8]) -> Vec<usize> {
    let mut cmd = Command::new(ffmpeg());
    cmd.args(["-hide_banner", "-v", "error", "-i"]).arg(file).args(["-map", "0:v:0", "-fps_mode", "passthrough"]);
    cmd.args(["-vf", &format!("scale={WIDTH}:{HEIGHT}:out_range=tv")]);
    cmd.args(["-f", "rawvideo", "-pix_fmt", "yuv420p", "pipe:1"]);
    let mut child = cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(piped).unwrap();
    let out = child.wait_with_output().unwrap().stdout;
    let frames = out.as_chunks::<{ WIDTH * HEIGHT * 3 / 2 }>().0;
    frames.iter().map(|frame| (usize::from(frame[WIDTH * HEIGHT / 2 + WIDTH / 2]) + 4 - 16) / 8).collect()
}

/// The numbers of `count` frames of the VOD from frame `first` on.
fn from(first: usize, count: usize) -> Vec<usize> {
    (first..first + count).map(|frame| frame % LEVELS).collect()
}

/// Checks the thumbnails, a clip and an edit made of `section`, cut at
/// `cut_at` from a VOD at `rate` frames a second: the VOD's frames from
/// `first` on that are asked for, and no others.
fn gives(files: &Files, section: &Path, cut_at: f64, rate: f64, first: usize, what: &str) {
    let never = AtomicBool::new(false);
    // Frame `n` of the VOD, in seconds into the section.
    let at = |n: usize| n as f64 / rate - cut_at;

    for n in [first, first + 7, first + 40] {
        let jpeg = local::frame(ffmpeg(), section, at(n), WIDTH as u32).unwrap();
        assert_eq!(numbers(Path::new("pipe:0"), &jpeg), from(n, 1), "{what}: frame {n}'s thumbnail");
    }

    let clip = files.0.join("clip.mp4");
    let range = (at(first + 3), at(first + 18));
    cut(ffmpeg(), section, &clip, range, false, ClipEncoding::default(), &never, |_| {}).unwrap();
    assert_eq!(numbers(&clip, &[]), from(first + 3, 15), "{what}: a clip");

    let edit = files.0.join("edit.mp4");
    let piece = |a, b| Piece { source: Some(section.to_path_buf()), start: at(a), end: at(b) };
    let pieces = [piece(first + 60, first + 70), piece(first + 5, first + 20)];
    render(ffmpeg(), &pieces, None, &[], ClipEncoding::default(), &edit, &never, |_| {}).unwrap();
    let both = [from(first + 60, 10), from(first + 5, 15)].concat();
    assert_eq!(numbers(&edit, &[]), both, "{what}: an edit");
}

/// "The frame showing at `time` seconds into `path`" (core local.rs,
/// `frame`), "they start and end on the exact frame asked for" (core
/// clips.rs's module doc) and "Each piece is trimmed to the frame" (core
/// render.rs's module doc), of a section as of any other file. A section's
/// first timestamp is after its 0, and ffmpeg's seek counts from it unless
/// told otherwise (core local.rs, `seek`): each frame was one or two later.
#[test]
fn a_section_gives_the_frames_asked_for() {
    let files = Files::new("sections");
    for (name, rate) in RATES {
        let Some(vod) = files.vod(name) else { return };
        for cut_at in CUTS {
            let section = files.section(&vod, cut_at);
            gives(&files, &section, cut_at, rate, (4.0 * rate) as usize, &format!("{name} fps, cut at {cut_at}"));
        }
    }
}

/// So does one whose picture and sound both start at the VOD's next keyframe:
/// seconds after its 0 (core local.rs, `seek`: "or seconds, where a stream has
/// both together"), by which each frame was late.
#[test]
fn a_section_that_starts_seconds_late_gives_the_frames_asked_for() {
    let files = Files::new("sections-stream");
    for (name, rate) in STREAM_RATES {
        let Some(vod) = files.stream(name) else { return };
        for cut_at in STREAM_CUTS {
            let section = files.section(&vod, cut_at);
            gives(&files, &section, cut_at, rate, (6.2 * rate) as usize, &format!("{name} fps, cut at {cut_at}"));
        }
    }
}

/// So does a stretch kept of a downloaded video that's deleted (footage.rs
/// `keep`: "copied as it is into a section in `dir`, as one downloaded has
/// it"): one in the middle, one from the video's very start, where the sound
/// begins a little before the picture and ffmpeg can drop the first keyframe,
/// and one of a video whose keyframes are further apart than a section
/// begins before what it's for, which is read from further back.
#[test]
fn a_stretch_kept_of_a_video_gives_the_frames_asked_for() {
    let files = Files::new("sections-kept");
    let dir = files.0.join("footage");
    // The keyframes' distance, the stretch kept, and where its section is to start.
    let cases = [("250", (50.0, 56.0), 20.0), ("250", (2.0, 8.0), 0.0), ("4200", (45.0, 49.0), 0.0)];
    for (i, (apart, (start, end), from)) in cases.into_iter().enumerate() {
        let what = format!("{start} to {end}, a keyframe every {apart} frames");
        let only_there = ["-sc_threshold", "0"];
        let Some(vod) = files.made(&format!("{i}.mp4"), ("60", 70), apart, "0", &only_there) else { return };
        let id = i as i64 + 1;
        keep(ffmpeg(), &vod, &dir, id, &[(start, end)], Some(70.0)).unwrap();
        let kept = sections(&dir, id);
        assert_eq!(kept.iter().map(|(_, from, _)| *from).collect::<Vec<_>>(), [from], "{what}: where it starts");
        gives(&files, &kept[0].0, from, 60.0, (start * 60.0) as usize, &what);
    }
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), cases.len(), "a part file left");
}
