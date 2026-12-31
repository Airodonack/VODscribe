//! Clips and edits of files whose picture or sound starts late, ends early,
//! or is missing for a while: each has what its file has at the moment asked,
//! in step, for as long as asked. Made with the real ffmpeg from files that
//! mark each whole second with a flash, whose brightness says which, and a
//! beep, and read back. Skipped where there's no ffmpeg on PATH, except where
//! VODSCRIBE_TESTS_NEED_ALL is set (CI).

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::AtomicBool;

use vodscribe_core::clips::cut;
use vodscribe_core::local;
use vodscribe_core::render::{Piece, render};
use vodscribe_core::settings::{ClipCodec, ClipEncoding, ClipQuality};

const RATE: usize = 48_000;

/// How long a source is, in seconds.
const LONG: u32 = 9;

/// How far a flash or a beep may be from its moment: a frame at 30 a second,
/// and the 21 ms that AAC puts before a sound.
const NEAR: f64 = 0.055;

/// White for the first tenth of each second, brighter each second.
const FLASH: &str = "nullsrc=s=64x64:r=30:d=9,geq=lum='if(lt(mod(T\\,1)\\,0.1)\\,60+15*floor(T)\\,16)':cb=128:cr=128";

/// A tone in the first tenth of each second, from a hundredth of it on: an
/// MP4 has its sound up to a millisecond off, and a stretch ending on the
/// second then still has none of it.
const BEEP: &str = "aevalsrc='if(between(mod(t\\,1)\\,0.01\\,0.1)\\,0.5*sin(2*PI*1000*t)\\,0)':s=48000:d=9";

/// What's missing of a file: the filters its picture and its sound go
/// through, and whether second `n` still has its flash, and its beep.
struct Kind {
    name: &'static str,
    picture: &'static str,
    sound: &'static str,
    flashes: fn(u32) -> bool,
    beeps: fn(u32) -> bool,
}

const PLAIN: Kind =
    Kind { name: "nothing missing", picture: "null", sound: "anull", flashes: |_| true, beeps: |_| true };
const LATE_SOUND: Kind = Kind { name: "late sound", sound: "atrim=start=2.9", beeps: |n| n >= 3, ..PLAIN };
const GAP: Kind = Kind {
    name: "a gap in the sound",
    sound: "aselect='lt(t\\,2.9)+gte(t\\,4.9)'",
    beeps: |n| !(3..5).contains(&n),
    ..PLAIN
};
const SHORT_SOUND: Kind = Kind { name: "sound that ends", sound: "atrim=end=5", beeps: |n| n < 5, ..PLAIN };
const LATE_PICTURE: Kind = Kind { name: "a late picture", picture: "trim=start=2.5", flashes: |n| n >= 3, ..PLAIN };
const STILL: Kind = Kind {
    name: "a still picture",
    picture: "select='lt(t\\,2)+gte(t\\,5)'",
    flashes: |n| !(2..5).contains(&n),
    ..PLAIN
};
const SHORT_PICTURE: Kind = Kind { name: "a picture that ends", picture: "trim=end=5", flashes: |n| n < 5, ..PLAIN };

const KINDS: [Kind; 7] = [PLAIN, LATE_SOUND, GAP, SHORT_SOUND, LATE_PICTURE, STILL, SHORT_PICTURE];

/// Stretches with a gap's start in them, its end, all of it, and none, and
/// one from before a late picture that ends before it.
const SPANS: [(f64, f64); 5] = [(0.0, 3.0), (1.5, 6.0), (3.5, 7.0), (6.0, 8.0), (0.5, 2.0)];

const MP4: ClipEncoding = ClipEncoding { codec: ClipCodec::H264, quality: ClipQuality::Proxy };
const MOV: ClipEncoding = ClipEncoding { codec: ClipCodec::Prores, quality: ClipQuality::Proxy };

/// A folder of files, gone with it.
struct Files(PathBuf);

impl Drop for Files {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl Files {
    /// None to skip the test: no ffmpeg (or it has no x264).
    fn new(name: &str) -> Option<Files> {
        let dir = std::env::temp_dir().join(format!("vodscribe-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let files = Files(dir);
        if files.source(&PLAIN, "tried.mp4", &[]).is_none() {
            assert!(std::env::var_os("VODSCRIBE_TESTS_NEED_ALL").is_none(), "ffmpeg couldn't make a file");
            eprintln!("skipped: no ffmpeg (or no x264)");
            return None;
        }
        Some(files)
    }

    /// A file of `kind`, 9 s at 30 fps with a keyframe each two.
    fn source(&self, kind: &Kind, name: &str, encoder: &[&str]) -> Option<PathBuf> {
        let path = self.0.join(name);
        Command::new("ffmpeg")
            .args(["-hide_banner", "-nostdin", "-v", "error", "-y"])
            .args(["-f", "lavfi", "-i", FLASH, "-f", "lavfi", "-i", BEEP])
            .args(["-vf", kind.picture, "-fps_mode", "vfr", "-af", kind.sound])
            .args(["-c:v", "libx264", "-preset", "veryfast", "-crf", "10", "-g", "60", "-bf", "0", "-c:a", "aac"])
            .args(encoder)
            .arg(&path)
            .status()
            .is_ok_and(|s| s.success())
            .then_some(path)
    }

    fn cut(&self, source: &Path, span: (f64, f64), encoding: ClipEncoding) -> Made {
        let out = self.0.join(if encoding == MOV { "clip.mov" } else { "clip.mp4" });
        cut(ffmpeg(), source, &out, span, false, encoding, &AtomicBool::new(false), |_| {}).unwrap();
        Made::read(&out)
    }

    fn render(&self, pieces: &[(&Path, f64, f64)]) -> Made {
        let pieces: Vec<Piece> =
            pieces.iter().map(|&(path, start, end)| Piece { source: Some(path.into()), start, end }).collect();
        let (out, never) = (self.0.join("edit.mp4"), AtomicBool::new(false));
        render(ffmpeg(), &pieces, None, &[], MP4, &out, &never, |_| {}).unwrap();
        Made::read(&out)
    }
}

fn ffmpeg() -> &'static Path {
    Path::new("ffmpeg")
}

/// What a file holds: each frame's time and brightness, and its sound.
struct Made {
    frames: Vec<(f64, f64)>,
    samples: Vec<i16>,
}

impl Made {
    fn read(path: &Path) -> Made {
        let ffmpeg = |args: &[&str]| {
            let mut cmd = Command::new("ffmpeg");
            cmd.args(["-hide_banner", "-nostdin", "-i"]).arg(path).args(args).output().unwrap()
        };
        let shown = ffmpeg(&["-map", "0:v:0", "-vf", "format=gray,showinfo", "-f", "null", "-"]).stderr;
        let shown = String::from_utf8_lossy(&shown);
        let after = |line: &str, name: &str| {
            let rest = line.split_once(name)?.1.trim_start();
            rest.split([' ', ']']).next()?.parse::<f64>().ok()
        };
        let frames = shown.lines().filter_map(|l| Some((after(l, "pts_time:")?, after(l, "mean:[")?))).collect();
        let sound = ["-map", "0:a:0", "-af", "aresample=48000:first_pts=0", "-ac", "1", "-f", "s16le", "pipe:1"];
        let sound = ffmpeg(&sound).stdout;
        let samples = sound.as_chunks::<2>().0.iter().map(|b| i16::from_le_bytes(*b)).collect();
        Made { frames, samples }
    }

    /// When each flash comes, and which second's it is.
    fn flashes(&self) -> Vec<(f64, u32)> {
        let bright = |luma: f64| luma > 40.0;
        let starts =
            (0..self.frames.len()).filter(|&i| bright(self.frames[i].1) && (i == 0 || !bright(self.frames[i - 1].1)));
        // Gray is full range, video's luma isn't.
        starts
            .map(|i| (self.frames[i].0, ((self.frames[i].1 * 219.0 / 255.0 + 16.0 - 60.0) / 15.0).round() as u32))
            .collect()
    }

    /// When each beep comes: where it's loud after a twentieth of a second
    /// that wasn't.
    fn beeps(&self) -> Vec<f64> {
        let (mut found, mut quiet) = (Vec::new(), RATE);
        for (i, sample) in self.samples.iter().enumerate() {
            if sample.unsigned_abs() < 3000 {
                quiet += 1;
                continue;
            }
            if quiet > RATE / 20 {
                found.push(i as f64 / RATE as f64);
            }
            quiet = 0;
        }
        found
    }

    /// It has each flash and beep the `pieces` of its files have, at their
    /// moments, a picture from its start, and is as long as they are.
    fn holds(&self, what: &str, pieces: &[(&Kind, f64, f64)]) {
        let (mut flashes, mut beeps, mut length) = (Vec::new(), Vec::new(), 0.0);
        for (kind, start, end) in pieces {
            // (One that's on as the piece starts is there from its start.)
            for n in (0..LONG).filter(|&n| f64::from(n) + 0.09 > *start && f64::from(n) < end - 0.15) {
                let at = length + (f64::from(n) - start).max(0.0);
                flashes.extend((kind.flashes)(n).then_some((at, n)));
                beeps.extend((kind.beeps)(n).then_some(at));
            }
            length += end - start;
        }
        let near = |a: f64, b: f64| (a - b).abs() < NEAR;
        let seen = self.flashes();
        let same = seen.len() == flashes.len() && seen.iter().zip(&flashes).all(|(a, b)| near(a.0, b.0) && a.1 == b.1);
        assert!(same, "{what}: flashes {seen:?}, not {flashes:?}");
        let heard = self.beeps();
        let same = heard.len() == beeps.len() && heard.iter().zip(&beeps).all(|(a, b)| near(*a, *b));
        assert!(same, "{what}: beeps {heard:?}, not {beeps:?}");
        let first = self.frames.first().expect("a picture").0;
        assert!(first < 0.001, "{what}: the first frame comes at {first}");
    }

    /// It `holds` them, with frames to its end, as an edit has.
    fn is(&self, what: &str, pieces: &[(&Kind, f64, f64)]) {
        self.holds(what, pieces);
        let length: f64 = pieces.iter().map(|(_, start, end)| end - start).sum();
        let ends = self.frames.last().unwrap().0 + 1.0 / 30.0;
        assert!((ends - length).abs() < 0.02, "{what}: the last frame ends at {ends} of {length}");
    }
}

/// "its picture and sound at their own times in its file" (core render.rs's
/// module doc): pieces whose sound starts late or stops for a while, or whose
/// picture does, or that have none of one, are in step and as long as asked,
/// and so is what comes after them.
#[test]
fn an_edit_has_each_piece_in_step_whatever_its_file_lacks() {
    let Some(files) = Files::new("gaps-edit") else { return };
    let plain = files.source(&PLAIN, "plain.mp4", &[]).unwrap();
    for ext in ["mp4", "mkv", "ts"] {
        for kind in &KINDS {
            let source = files.source(kind, &format!("source.{ext}"), &[]).unwrap();
            let mut pieces = vec![(plain.as_path(), 1.0, 2.0)];
            pieces.extend(SPANS.iter().map(|&(start, end)| (source.as_path(), start, end)));
            pieces.push((&plain, 2.0, 3.0));
            let held = |path| if path == plain.as_path() { &PLAIN } else { kind };
            let kinds: Vec<_> = pieces.iter().map(|&(path, start, end)| (held(path), start, end)).collect();
            files.render(&pieces).is(&format!("{}, .{ext}", kind.name), &kinds);
        }
    }
}

/// "they start and end on the exact frame asked for" (core clips.rs's module
/// doc), with a picture from their start and their sound in step, in an MP4
/// and in a MOV, whose sound has no times of its own (`cut`).
#[test]
fn a_clip_is_in_step_whatever_its_file_lacks() {
    let Some(files) = Files::new("gaps-clip") else { return };
    for (ext, kinds, encoding) in [("mp4", &KINDS[..], MP4), ("ts", &KINDS[..], MP4), ("mp4", &KINDS[1..3], MOV)] {
        for kind in kinds {
            let source = files.source(kind, &format!("source.{ext}"), &[]).unwrap();
            for (start, end) in SPANS {
                let what = format!("{}, .{ext}, {start} to {end}, {:?}", kind.name, encoding.codec);
                files.cut(&source, (start, end), encoding).holds(&what, &[(kind, start, end)]);
            }
        }
    }
}

/// A clip of sound alone has it at its moments too, and is as long as asked,
/// where it starts before the file's sound does, or while there's none (core
/// clips.rs, `cut`).
#[test]
fn a_clip_of_sound_alone_keeps_the_silence_it_starts_with() {
    let Some(files) = Files::new("gaps-sound") else { return };
    let mut wrong = Vec::new();
    for (ext, encoding, name) in
        [("mp4", MP4, "a.m4a"), ("mkv", MP4, "b.m4a"), ("ts", MP4, "c.m4a"), ("ts", MOV, "d.wav")]
    {
        for kind in [&LATE_SOUND, &GAP] {
            let source = files.source(kind, &format!("source.{ext}"), &[]).unwrap();
            for (start, end) in SPANS {
                let seconds = (0..LONG).filter(|&n| (kind.beeps)(n)).map(f64::from);
                let beeps: Vec<f64> = seconds.filter(|n| (start..end - 0.15).contains(n)).map(|n| n - start).collect();
                if beeps.is_empty() {
                    continue;
                }
                let (out, never) = (files.0.join(name), AtomicBool::new(false));
                let what = format!("{}, .{ext}, {start} to {end}, {name}", kind.name);
                if let Err(e) = cut(ffmpeg(), &source, &out, (start, end), true, encoding, &never, |_| {}) {
                    wrong.push(format!("{what}: {e:#}"));
                    continue;
                }
                let made = Made::read(&out);
                let (heard, long) = (made.beeps(), made.samples.len() as f64 / RATE as f64);
                let same = heard.len() == beeps.len() && heard.iter().zip(&beeps).all(|(a, b)| (a - b).abs() < NEAR);
                if !same || (long - (end - start)).abs() > 0.1 {
                    wrong.push(format!("{what}: beeps {heard:.2?} in {long:.2} s, not {beeps:?}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// "An MPEG-TS file's is from further back, `local::read_from`, and an MP4's can
/// be: `local::lead`" (core render.rs, `READ_BEFORE`): in one with B-frames, a
/// keyframe that comes after a still is gone to for any time in it, and it was
/// what an edit's piece and a clip from there began with.
#[test]
fn a_still_before_a_keyframe_is_held_in_an_mp4_with_b_frames() {
    let Some(files) = Files::new("gaps-still") else { return };
    // The still is after the first 60 frames, so a keyframe ends it: none are
    // put where the flashes are, as at a cut.
    let source = files.source(&STILL, "source.mp4", &["-bf", "3", "-sc_threshold", "0"]).unwrap();
    for (start, end) in [(3.5, 7.0), (2.5, 4.5)] {
        let what = format!("{start} to {end}");
        files.render(&[(&source, start, end)]).is(&format!("edit, {what}"), &[(&STILL, start, end)]);
        files.cut(&source, (start, end), MP4).holds(&format!("clip, {what}"), &[(&STILL, start, end)]);
    }
}

/// The start of a Flash video whose frames are out of order (B-frames),
/// where ffmpeg's seeks land a keyframe late (core local.rs, `seek_to`): a
/// clip and an edit have it, and a still shows it.
#[test]
fn a_flash_videos_first_seconds_are_there() {
    let Some(files) = Files::new("gaps-flv") else { return };
    let source = files.source(&PLAIN, "source.flv", &["-bf", "2"]).unwrap();
    for start in [0.0, 1.0 / 30.0, 0.2, 1.0] {
        let what = format!("from {start}");
        files.cut(&source, (start, start + 1.5), MP4).holds(&format!("clip, {what}"), &[(&PLAIN, start, start + 1.5)]);
        files.render(&[(&source, start, 3.0)]).is(&format!("edit, {what}"), &[(&PLAIN, start, 3.0)]);
    }
    let still = files.0.join("still.jpg");
    std::fs::write(&still, local::frame(ffmpeg(), &source, 0.0, 64).unwrap()).unwrap();
    assert_eq!(Made::read(&still).flashes(), [(0.0, 0)], "the still at 0 is another moment's");
}

/// "they start and end on the exact frame asked for" (core clips.rs's module
/// doc): no frame too many where a file's times are rounded (Matroska's, to
/// the millisecond), and none too few where they're a little late (a .ts
/// file's).
#[test]
fn a_clip_has_as_many_frames_as_asked() {
    let Some(files) = Files::new("gaps-frames") else { return };
    for ext in ["mp4", "mkv", "ts", "flv"] {
        let source = files.source(&PLAIN, &format!("source.{ext}"), &[]).unwrap();
        for frame in [30, 31, 32, 47, 58, 61] {
            let (start, end) = (f64::from(frame) / 30.0, f64::from(frame + 40) / 30.0);
            let made = files.cut(&source, (start, end), MP4);
            assert_eq!(made.frames.len(), 40, ".{ext}, from frame {frame}");
        }
    }
}

/// "Each piece begins and ends on a frame of the edit, the one nearest its
/// own time there" (core render.rs, `graph`): the last of forty pieces that
/// aren't whole frames comes at its time, picture and sound, and an edit of
/// that many, made in parts, is the same as one of a few.
#[test]
fn forty_pieces_are_as_long_as_they_say_together() {
    let Some(files) = Files::new("gaps-many") else { return };
    let mp4 = files.source(&PLAIN, "a.mp4", &[]).unwrap();
    let ts = files.source(&PLAIN, "b.ts", &[]).unwrap();
    for length in [1.0, 1.011, 0.989] {
        let pieces: Vec<(&Path, f64, f64)> = (0..40)
            .map(|n| (if n % 3 == 2 { ts.as_path() } else { mp4.as_path() }, f64::from(n % 7) + 0.5))
            .map(|(path, start)| (path, start, start + length))
            .collect();
        let made = files.render(&pieces);
        let kinds: Vec<_> = pieces.iter().map(|&(_, start, end)| (&PLAIN, start, end)).collect();
        made.is(&format!("forty pieces of {length} s"), &kinds);
    }
}

/// "At the rate its frames come at, not their average" (core render.rs,
/// `picture_of`): an edit whose first file stands still for a third of its
/// length has all the frames it has where it moves.
#[test]
fn an_edit_of_a_file_that_stands_still_has_all_its_frames() {
    let Some(files) = Files::new("gaps-rate") else { return };
    for ext in ["mp4", "mkv"] {
        let still = files.source(&STILL, &format!("source.{ext}"), &[]).unwrap();
        assert_eq!(files.render(&[(&still, 6.0, 8.0)]).frames.len(), 60, ".{ext}");
    }
}

/// "Refused where the file has nothing at all" (core clips.rs, `cut`), and
/// nothing is left of it.
#[test]
fn a_clip_of_nothing_is_refused() {
    let Some(files) = Files::new("gaps-nothing") else { return };
    for ext in ["mp4", "ts", "flv"] {
        let source = files.source(&PLAIN, &format!("source.{ext}"), &[]).unwrap();
        let out = files.0.join("nothing.mp4");
        let made = cut(ffmpeg(), &source, &out, (12.0, 14.0), false, MP4, &AtomicBool::new(false), |_| {});
        let error = format!("{:#}", made.expect_err("made of nothing"));
        assert!(error.starts_with("There's nothing to see or hear at 0:12 in "), ".{ext}: {error}");
        assert!(!out.exists(), ".{ext}");
    }
}
