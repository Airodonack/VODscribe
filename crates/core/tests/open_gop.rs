//! Thumbnails, clips and edits of a file with open GOPs, where the frames
//! just before a keyframe can be decoded only from the keyframe before it,
//! show exactly the frames asked for. ffmpeg's own seek to one starts from the
//! keyframe after it (core mp4.rs's module doc). Made with the real ffmpeg,
//! from files whose every frame's brightness says its number, and read back.
//! Skipped where there's no ffmpeg on PATH or it lacks the encoder, except
//! where VODSCRIBE_TESTS_NEED_ALL is set (CI).

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::AtomicBool;

use vodscribe_core::clips::cut;
use vodscribe_core::local;
use vodscribe_core::render::{Piece, render};
use vodscribe_core::settings::ClipEncoding;

const WIDTH: usize = 64;
const HEIGHT: usize = 64;

/// Brightnesses there are: frame 25 looks as frame 0 does.
const LEVELS: usize = 25;

/// The files' frames a second.
const RATE: f64 = 30.0;

/// A keyframe every 60 frames, with the four before it decoded after it.
const OPEN: &str = "open-gop=1:keyint=60:min-keyint=60:scenecut=0:b-adapt=0:bframes=4:log-level=error";

/// The encoders that make open GOPs, and what they take `OPEN` by.
const ENCODERS: [(&str, &str); 2] = [("libx265", "-x265-params"), ("libx264", "-x264-params")];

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

impl Files {
    fn new(name: &str) -> Files {
        let dir = std::env::temp_dir().join(format!("vodscribe-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Files(dir)
    }

    /// 8 s of numbered frames by `encoder`, with sound; None to skip the test.
    fn open_gops(&self, (encoder, takes): (&str, &str)) -> Option<PathBuf> {
        let path = self.0.join(format!("{encoder}.mp4"));
        let picture = format!(
            "color=black:s={WIDTH}x{HEIGHT}:r={RATE}:d=8,format=yuv420p,geq=lum='16+8*mod(N\\,{LEVELS})':cb=128:cr=128"
        );
        let made = Command::new(ffmpeg())
            .args(["-hide_banner", "-nostdin", "-v", "error", "-y"])
            .args(["-f", "lavfi", "-i", &picture, "-f", "lavfi", "-i", "sine=d=8"])
            .args(["-c:v", encoder, takes, OPEN, "-pix_fmt", "yuv420p", "-c:a", "aac"])
            .arg(&path)
            .status()
            .is_ok_and(|s| s.success());
        if !made {
            let need = std::env::var_os("VODSCRIBE_TESTS_NEED_ALL").is_some();
            assert!(!need, "ffmpeg couldn't make a file by {encoder}");
            eprintln!("skipped: no ffmpeg (or no {encoder})");
        }
        made.then_some(path)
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

/// The numbers of `count` frames from frame `first` on.
fn from(first: usize, count: usize) -> Vec<usize> {
    (first..first + count).map(|frame| frame % LEVELS).collect()
}

/// The start of frame `n`, in seconds.
fn at(n: usize) -> f64 {
    n as f64 / RATE
}

/// "The frame showing at `time` seconds into `path`" (core local.rs, `frame`),
/// of each frame around the keyframe 120. Those from 117 or 116 to 119 were the
/// keyframe.
#[test]
fn a_thumbnail_just_before_a_keyframe_is_the_frame_there() {
    let files = Files::new("open-gop-frame");
    for encoder in ENCODERS {
        let Some(file) = files.open_gops(encoder) else { return };
        for n in 114..=121 {
            let jpeg = local::frame(ffmpeg(), &file, at(n), WIDTH as u32).unwrap();
            assert_eq!(numbers(Path::new("pipe:0"), &jpeg), from(n, 1), "{}: frame {n}", encoder.0);
        }
    }
}

/// "They start and end on the exact frame asked for" (core clips.rs's module
/// doc). A clip from just before a keyframe began with nothing but its sound:
/// its picture started at the keyframe.
#[test]
fn a_clip_from_just_before_a_keyframe_has_all_its_frames() {
    let files = Files::new("open-gop-clip");
    for encoder in ENCODERS {
        let Some(file) = files.open_gops(encoder) else { return };
        for first in [117, 119, 120] {
            let clip = files.0.join("clip.mp4");
            let range = (at(first), at(first + 15));
            cut(ffmpeg(), &file, &clip, range, false, ClipEncoding::default(), &AtomicBool::new(false), |_| {})
                .unwrap();
            assert_eq!(numbers(&clip, &[]), from(first, 15), "{}: a clip from frame {first}", encoder.0);
        }
    }
}

/// "Each piece is trimmed to the frame" (core render.rs's module doc), one from
/// just before a keyframe too, and one a second after such a frame, where its
/// file is read from (core render.rs, `READ_BEFORE`).
#[test]
fn an_edits_piece_from_just_before_a_keyframe_has_all_its_frames() {
    let files = Files::new("open-gop-edit");
    for encoder in ENCODERS {
        let Some(file) = files.open_gops(encoder) else { return };
        let edit = files.0.join("edit.mp4");
        let starts = [118, 148, 119, 60];
        let pieces = starts.map(|n| Piece { source: Some(file.clone()), start: at(n), end: at(n + 10) });
        let never = AtomicBool::new(false);
        render(ffmpeg(), &pieces, None, &[], ClipEncoding::default(), &edit, &never, |_| {}).unwrap();
        assert_eq!(numbers(&edit, &[]), starts.map(|n| from(n, 10)).concat(), "{}", encoder.0);
    }
}
