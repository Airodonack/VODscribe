//! Clips, edits and the sound a transcription reads, made from an MPEG-TS
//! file, which has no index: ffmpeg's seek in one lands past the keyframe it
//! should have started from (`local::SEEK_BACK`). Made with the real ffmpeg from files that say their
//! own time, the picture in bars and the sound in its pitch, and read back.
//! Skipped where there's no ffmpeg on PATH, except where
//! VODSCRIBE_TESTS_NEED_ALL is set (CI).

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::AtomicBool;

use vodscribe_core::audio::{SAMPLE_RATE, decode};
use vodscribe_core::clips::cut;
use vodscribe_core::render::{Piece, render};
use vodscribe_core::settings::ClipEncoding;

const WIDTH: usize = 256;
const HEIGHT: usize = 144;
const RATE: usize = 48_000;

/// Sixteen bars across the picture, white or black: the frame's time in
/// 600ths of a second, in binary.
const BARCODE: &str = "geq=lum='if(mod(floor(round(T*600)/pow(2\\,15-floor(X*16/W)))\\,2)\\,235\\,16)':cb=128:cr=128";

/// A tone 300 Hz high at 0 and 100 Hz higher each second.
const SWEEP: &str = "aevalsrc=0.5*sin(2*PI*(300*t+50*t*t)):s=48000:d=20";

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
        if files.source("tried.ts", "60", "60", "0", &[]).is_none() {
            assert!(std::env::var_os("VODSCRIBE_TESTS_NEED_ALL").is_none(), "ffmpeg couldn't make a file");
            eprintln!("skipped: no ffmpeg (or no x264)");
            return None;
        }
        Some(files)
    }

    /// 20 s at `rate` fps with a keyframe each `gop` frames, its picture
    /// starting `late` seconds after its sound.
    fn source(&self, name: &str, rate: &str, gop: &str, late: &str, rest: &[&str]) -> Option<PathBuf> {
        let path = self.0.join(name);
        let picture = format!("color=black:s={WIDTH}x{HEIGHT}:r={rate}:d=20,format=yuv420p,{BARCODE}");
        Command::new("ffmpeg")
            .args(["-hide_banner", "-nostdin", "-v", "error", "-y"])
            .args(["-itsoffset", late, "-f", "lavfi", "-i", &picture, "-f", "lavfi", "-i", SWEEP])
            .args(["-c:v", "libx264", "-preset", "ultrafast", "-sc_threshold", "0", "-g", gop, "-keyint_min", gop])
            .args(["-c:a", "aac"])
            .args(rest)
            .arg(&path)
            .status()
            .is_ok_and(|s| s.success())
            .then_some(path)
    }

    /// `end` seconds (45 at most) of a source at 60 fps with a keyframe each
    /// `gop` frames, its times from each of `jumps` on that many seconds ahead
    /// (behind, if less than 0), as where a recorder left out an ad break or
    /// lost the stream.
    fn jumping(&self, name: &str, gop: &str, jumps: &[(i32, f64)], end: i32) -> PathBuf {
        self.jumping_hushed(name, gop, jumps, end, 0..0)
    }

    /// The same, with no sound in the source's seconds `hush`.
    fn jumping_hushed(&self, name: &str, gop: &str, jumps: &[(i32, f64)], end: i32, hush: Range<i32>) -> PathBuf {
        let mut whole = Vec::new();
        let ends = jumps.iter().map(|&(at, _)| at).chain([end]);
        for ((from, ahead), to) in [(0, 0.0)].iter().chain(jumps).zip(ends) {
            let picture =
                format!("color=black:s={WIDTH}x{HEIGHT}:r=60:d=45,format=yuv420p,{BARCODE},trim=start={from}:end={to}");
            let heard = format!("aselect='not(gte(t,{})*lt(t,{}))'", hush.start, hush.end);
            let sound = format!("{},atrim=start={from}:end={to},{heard}", SWEEP.replace("d=20", "d=45"));
            let part = self.0.join("part.ts");
            let made = Command::new("ffmpeg")
                .args(["-hide_banner", "-nostdin", "-v", "error", "-y"])
                .args(["-f", "lavfi", "-i", &picture, "-f", "lavfi", "-i", &sound])
                .args(["-c:v", "libx264", "-preset", "ultrafast", "-sc_threshold", "0", "-g", gop, "-c:a", "aac"])
                .args(["-copyts", "-muxdelay", "0", "-muxpreload", "0"])
                .args(["-output_ts_offset", &(100.0 + ahead).to_string()])
                .arg(&part)
                .status();
            assert!(made.unwrap().success());
            whole.extend(std::fs::read(&part).unwrap());
        }
        let path = self.0.join(name);
        std::fs::write(&path, whole).unwrap();
        path
    }

    /// A clip of `source`, which has `rate` fps.
    fn cut(&self, source: &Path, rate: f64, (start, end): (f64, f64)) -> Made {
        let out = self.0.join("clip.mp4");
        let never = AtomicBool::new(false);
        cut(ffmpeg(), source, &out, (start, end), false, ClipEncoding::default(), &never, |_| {}).unwrap();
        Made::read(&out, rate)
    }

    /// An edit of `pieces`, the first of which has `rate` fps.
    fn render(&self, rate: f64, pieces: &[(&Path, f64, f64)]) -> Made {
        let pieces: Vec<Piece> =
            pieces.iter().map(|&(path, start, end)| Piece { source: Some(path.into()), start, end }).collect();
        let (out, never) = (self.0.join("edit.mp4"), AtomicBool::new(false));
        render(ffmpeg(), &pieces, None, &[], ClipEncoding::default(), &out, &never, |_| {}).unwrap();
        Made::read(&out, rate)
    }
}

fn ffmpeg() -> &'static Path {
    Path::new("ffmpeg")
}

/// What a file holds: each frame's bars as luma, from its 0 on (the first
/// held till it shows), and its sound, from its 0 on.
struct Made {
    rate: f64,
    frames: Vec<u8>,
    samples: Vec<i16>,
}

impl Made {
    fn read(path: &Path, rate: f64) -> Made {
        let out = |args: &[&str]| {
            let mut cmd = Command::new("ffmpeg");
            cmd.args(["-hide_banner", "-nostdin", "-v", "error", "-i"]).arg(path).args(args).arg("pipe:1");
            cmd.output().unwrap().stdout
        };
        let picture = format!("fps={rate}:start_time=0");
        let frames = out(&["-map", "0:v:0?", "-vf", &picture, "-f", "rawvideo", "-pix_fmt", "gray"]);
        let sound = out(&["-map", "0:a:0", "-af", "aresample=48000:first_pts=0", "-ac", "1", "-f", "s16le"]);
        let samples = sound.as_chunks::<2>().0.iter().map(|b| i16::from_le_bytes(*b)).collect();
        Made { rate, frames, samples }
    }

    /// The sound a transcription of `path` from `from` seconds to `to` reads.
    fn transcribed(path: &Path, from: f64, to: Option<f64>) -> Made {
        let (mut samples, never) = (Vec::new(), AtomicBool::new(false));
        decode(ffmpeg(), path, from, to, &never, |pcm| {
            samples.extend(pcm.iter().flat_map(|s| [(s * 32768.0) as i16; RATE / SAMPLE_RATE]));
            Ok(())
        })
        .unwrap();
        Made { rate: 60.0, frames: Vec::new(), samples }
    }

    /// The time in its source of the picture showing `at` seconds in.
    fn seen(&self, at: f64) -> Option<f64> {
        self.said((at * self.rate + 0.01) as usize)
    }

    /// The time in its source that frame `frame` says.
    fn said(&self, frame: usize) -> Option<f64> {
        let row = &self.frames.get(frame * WIDTH * HEIGHT..)?.get(HEIGHT / 2 * WIDTH..)?[..WIDTH];
        let ticks = (0..16).fold(0u32, |n, i| (n << 1) | u32::from(row[i * 16 + 8] > 125));
        Some(ticks as f64 / 600.0)
    }

    /// The time in its source of the sound heard `at` seconds in, by its
    /// pitch over the tenth of a second from there.
    fn heard(&self, at: f64) -> Option<f64> {
        let from = (at * RATE as f64) as usize;
        let part = self.samples.get(from..from + RATE / 10)?;
        // Where it rises through 0, between samples.
        let rises: Vec<f64> = (1..part.len())
            .filter(|&i| part[i - 1] < 0 && part[i] >= 0)
            .map(|i| {
                let (a, b) = (part[i - 1] as f64, part[i] as f64);
                i as f64 - b / (b - a)
            })
            .collect();
        let (first, last) = (rises.first()?, rises.last()?);
        let pitch = (rises.len() - 1) as f64 * RATE as f64 / (last - first);
        Some((pitch - 300.0) / 100.0 - (first + last) / 2.0 / RATE as f64)
    }

    /// `length` seconds from `at` on are the source's from `start` on, in
    /// picture (which began `late` seconds after the sound there, and is
    /// looked at from `seen_from` seconds in) and in sound. Near enough:
    /// ffmpeg's .ts file starts with the 21 ms AAC puts before the sound, so
    /// all in it is that much later than in its source, and a picture shows
    /// for a frame.
    fn holds(&self, what: &str, at: f64, start: f64, length: f64, late: f64, seen_from: f64) {
        for t in [seen_from, length / 2.0, length - 0.05] {
            let seen = self.seen(at + t).unwrap_or_else(|| panic!("{what}: no picture {t} s in"));
            assert!((seen + late - (start + t)).abs() < 0.03 + 1.0 / self.rate, "{what}: {t} s in shows {seen}");
        }
        for t in [0.05, length / 2.0, length - 0.15] {
            let heard = self.heard(at + t).unwrap_or_else(|| panic!("{what}: no sound {t} s in"));
            assert!((heard - (start + t)).abs() < 0.05, "{what}: {t} s in sounds as {heard}");
        }
    }
}

/// Spans of a file with a keyframe every 5 s: from its start, between
/// keyframes, on one, over one and with none inside.
const SPANS: [(f64, f64); 6] = [(0.0, 1.5), (2.0, 4.0), (5.0, 7.0), (7.3, 10.3), (6.0, 8.0), (12.05, 14.05)];

/// "they start and end on the exact frame asked for" (core clips.rs's module
/// doc), of a .ts file as of any other: its picture all there, in step with
/// its sound, wherever its keyframes and whatever its first timestamp.
#[test]
fn a_clip_of_a_ts_file_has_its_picture_and_sound_from_its_start() {
    let Some(files) = Files::new("ts-clip") else { return };
    // An MP4 to compare with; a .ts file from ffmpeg starts at 1.4 s, one
    // recorded partway into a stream anywhere.
    let kinds: [(&str, &[&str]); 3] = [("a.mp4", &[]), ("b.ts", &[]), ("c.ts", &["-output_ts_offset", "3600.123"])];
    for (name, rest) in kinds {
        let source = files.source(name, "60", "300", "0", rest).unwrap();
        for (start, end) in SPANS {
            files.cut(&source, 60.0, (start, end)).holds(
                &format!("{name}, {start}"),
                0.0,
                start,
                end - start,
                0.0,
                0.05,
            );
        }
    }
}

/// "Each piece is trimmed to the frame" (core render.rs's module doc), of a
/// .ts file as of any other, alone and among others.
#[test]
fn an_edit_s_pieces_of_a_ts_file_have_their_picture_and_sound() {
    let Some(files) = Files::new("ts-edit") else { return };
    let ts = files.source("a.ts", "60", "300", "0", &[]).unwrap();
    let mp4 = files.source("b.mp4", "60", "300", "0", &[]).unwrap();
    let mut pieces: Vec<(&Path, f64, f64)> = SPANS.iter().map(|&(start, end)| (ts.as_path(), start, end)).collect();
    pieces.insert(3, (mp4.as_path(), 3.0, 4.0));
    let made = files.render(60.0, &pieces);
    let mut at = 0.0;
    for (path, start, end) in pieces {
        made.holds(&format!("{}, {start}", path.display()), at, start, end - start, 0.0, 0.05);
        at += end - start;
    }
}

/// One stretch of a .ts file split in place has each of its frames once, in
/// order, and ends in step: "Each piece is trimmed to the frame" (core
/// render.rs's module doc), at the rates files have. ffmpeg's own have their
/// picture 21 ms after their sound, more than half a frame at 24 to 30 fps.
#[test]
fn an_edit_split_in_place_has_each_frame_of_a_ts_file_once() {
    let Some(files) = Files::new("ts-touching") else { return };
    for (name, rate) in [("24", 24.0), ("25", 25.0), ("30000/1001", 30000.0 / 1001.0), ("30", 30.0), ("60", 60.0)] {
        let ts = files.source(&format!("{}.ts", name.replace('/', "-")), name, "30", "0", &[]).unwrap();
        // Frames 48 to 144, in six pieces.
        let marks = [48.0, 60.0, 75.0, 90.0, 111.0, 130.0, 144.0].map(|frame| frame / rate);
        let pieces: Vec<_> = marks.windows(2).map(|m| (ts.as_path(), m[0], m[1])).collect();
        let made = files.render(rate, &pieces);
        let said: Vec<f64> = (0..).map_while(|frame| made.said(frame)).collect();
        assert_eq!(said.len(), 96, "{name} fps: {said:?}");
        for two in said.windows(2) {
            assert!((two[1] - two[0] - 1.0 / rate).abs() < 0.004, "{name} fps: {} then {}", two[0], two[1]);
        }
        let what = format!("{name} fps, the last piece");
        made.holds(&what, marks[5] - marks[0], marks[5], marks[6] - marks[5], 0.0, 0.0);
    }
}

/// Keyframes 250 frames apart, x264's default and so OBS's, are reached
/// too: over ten seconds at 24 fps (core local.rs, `CUT_BACK`).
#[test]
fn a_ts_file_s_keyframes_may_be_ten_seconds_apart() {
    let Some(files) = Files::new("ts-far-keyframes") else { return };
    let ts = files.source("a.ts", "24", "250", "0", &[]).unwrap();
    files.cut(&ts, 24.0, (10.2, 11.2)).holds("clip", 0.0, 10.2, 1.0, 0.0, 0.05);
    files.render(24.0, &[(ts.as_path(), 10.2, 11.2)]).holds("edit", 0.0, 10.2, 1.0, 0.0, 0.05);
}

/// From the start of a .ts file whose sound comes before its first picture,
/// a clip and an edit have that sound, in step with the picture (core
/// clips.rs, `cut`; render.rs, `graph`).
#[test]
fn a_ts_file_s_sound_before_its_first_picture_is_kept_in_step() {
    let Some(files) = Files::new("ts-late-picture") else { return };
    let ts = files.source("a.ts", "60", "300", "0.4", &[]).unwrap();
    files.cut(&ts, 60.0, (0.0, 2.0)).holds("clip", 0.0, 0.0, 2.0, 0.4, 0.5);
    files.render(60.0, &[(ts.as_path(), 0.0, 2.0)]).holds("edit", 0.0, 0.0, 2.0, 0.4, 0.5);
}

/// Where a .ts file's times jump, a clip and a piece have what the player
/// shows at the time asked, picture and sound: before the jump, inside it
/// (where the player reads on across it) and after it, by the file's own
/// times (core local.rs, `read_from`).
#[test]
fn a_jump_in_a_ts_file_s_times_moves_nothing_near_it() {
    let Some(files) = Files::new("ts-jump") else { return };
    // Each time asked, and the source's moment there.
    let on = [(12.0, 12.0), (18.0, 18.0), (24.0, 24.0), (38.0, 20.0), (46.0, 16.0), (49.5, 19.5), (54.0, 24.0)];
    let back = [(9.0, 9.0), (17.0, 22.0), (20.0, 25.0), (26.0, 31.0)];
    for (name, by, asked) in [("on.ts", 30.0, &on[..]), ("back.ts", -5.0, &back[..])] {
        let ts = files.jumping(name, "120", &[(15, by)], 45);
        let pieces: Vec<_> = asked.iter().map(|&(at, _)| (ts.as_path(), at, at + 2.0)).collect();
        let edit = files.render(60.0, &pieces);
        assert_eq!((0..).map_while(|frame| edit.said(frame)).count(), asked.len() * 120, "{name}");
        for (n, &(at, moment)) in asked.iter().enumerate() {
            let clip = files.cut(&ts, 60.0, (at, at + 2.0));
            for (made, from) in [(&clip, 0.0), (&edit, n as f64 * 2.0)] {
                for t in [0.1, 1.0, 1.8] {
                    let (seen, heard) = (made.seen(from + t), made.heard(from + t));
                    let right = |said: Option<f64>| said.is_some_and(|said| (said - moment - t).abs() < 0.1);
                    assert!(right(seen) && right(heard), "{name}, {at}, {t} s in: {seen:?}, {heard:?}");
                }
            }
        }
    }
}

/// A clip or a piece of a stretch where a .ts file has nothing fails in
/// words, and leaves no file (core local.rs, `read_from`: "Refused where the
/// file has nothing to show there").
#[test]
fn a_clip_where_a_ts_file_has_nothing_says_so() {
    let Some(files) = Files::new("ts-nothing") else { return };
    let ts = files.jumping("a.ts", "120", &[(15, 5.0)], 45);
    let short = files.jumping("b.ts", "120", &[(15, 30.0)], 18);
    let twice = files.jumping("c.ts", "120", &[(15, 30.0), (21, 24.0)], 45);
    let (never, clips) = (AtomicBool::new(false), files.0.join("clips"));
    // In the pause, then past the end; then just before a jump's end, which
    // is too near the file's for what's after it to come as late as asked; and
    // inside a jump, with a step back soon after it.
    let asked = [(&ts, 16.0, "0:16"), (&ts, 51.0, "0:51"), (&short, 44.7, "0:44"), (&twice, 23.0, "0:23")];
    for (ts, start, said) in asked {
        let end = start + 2.0;
        let nothing = format!("There's nothing to see or hear at {said} in ");
        let (clip, edit) = (clips.join("clip.mp4"), clips.join("edit.mp4"));
        let made = cut(ffmpeg(), ts, &clip, (start, end), false, ClipEncoding::default(), &never, |_| {});
        assert!(made.unwrap_err().to_string().starts_with(&nothing));
        let pieces =
            [(2.0, 4.0), (start, end)].map(|(start, end)| Piece { source: Some(ts.clone()), start, end }).to_vec();
        let made = render(ffmpeg(), &pieces, None, &[], ClipEncoding::default(), &edit, &never, |_| {});
        assert!(made.unwrap_err().to_string().starts_with(&nothing));
        assert!(!clip.exists() && !edit.exists());
    }
    // One that starts in the pause and goes on past it has what's after it,
    // at its own time: what showed before the pause is held until then.
    let made = files.cut(&ts, 60.0, (18.0, 23.0));
    let near = |said: Option<f64>, moment: f64| said.is_some_and(|said| (said - moment).abs() < 0.1);
    assert!(near(made.seen(3.0), 16.0) && near(made.heard(3.0), 16.0), "{:?}, {:?}", made.seen(3.0), made.heard(3.0));
    assert!(near(made.seen(1.0), 15.0) && made.heard(1.0).is_none(), "{:?}, {:?}", made.seen(1.0), made.heard(1.0));
}

/// Where the picture has no keyframe yet after a jump, or doesn't jump with
/// the sound, a clip and a piece have their picture all the same, or from the
/// next keyframe on (core local.rs, `last_jump`, `before_or_from`).
#[test]
fn a_jump_with_no_keyframe_after_it_takes_no_picture() {
    let Some(files) = Files::new("ts-jump-keyframes") else { return };
    // The sound alone stops from 2 to 13 s; the keyframes are ten seconds apart.
    let hush = files.source("hush.ts", "60", "600", "0", &["-af", "aselect='not(between(t,2,13))'"]).unwrap();
    files.cut(&hush, 60.0, (15.0, 17.0)).holds("clip", 0.0, 15.0, 2.0, 0.0, 0.05);
    files.render(60.0, &[(hush.as_path(), 15.0, 17.0)]).holds("edit", 0.0, 15.0, 2.0, 0.0, 0.05);
    // All goes back half a second at 8 s, with the next keyframe seconds off.
    // (ffmpeg makes a second of it.)
    let back = files.jumping("back.ts", "600", &[(8, -0.5)], 20);
    let (clip, edit) = (files.cut(&back, 60.0, (12.0, 14.0)), files.render(60.0, &[(back.as_path(), 12.0, 14.0)]));
    for (what, made) in [("clip", clip), ("edit", edit)] {
        for t in [0.1, 1.0, 1.8] {
            let (seen, heard) = (made.seen(t), made.heard(t));
            let near = |a: f64, b: f64, by: f64| (a - b).abs() < by;
            let right = seen.zip(heard).is_some_and(|(s, h)| near(s, h, 0.1) && near(s, 12.5 + t, 1.2));
            assert!(right, "{what}, {t} s in: {seen:?}, {heard:?}");
        }
    }
    // All goes back five seconds at 15 s, and the next keyframe is at 16. The
    // pause ffmpeg makes of the step would be the whole clip, from before it.
    let far = files.jumping("far.ts", "120", &[(15, -5.0)], 45);
    let (clip, edit) = (files.cut(&far, 60.0, (15.5, 17.5)), files.render(60.0, &[(far.as_path(), 15.5, 17.5)]));
    for (what, made) in [("clip", clip), ("edit", edit)] {
        let right = |said: Option<f64>, t: f64| said.is_some_and(|said| (said - 20.5 - t).abs() < 0.1);
        let (seen, heard) = ([1.0, 1.7].map(|t| made.seen(t)), [0.1, 1.0, 1.7].map(|t| made.heard(t)));
        assert!(right(seen[0], 1.0) && right(seen[1], 1.7), "{what}: {seen:?}");
        assert!(right(heard[0], 0.1) && right(heard[1], 1.0) && right(heard[2], 1.7), "{what}: {heard:?}");
    }
}

/// Where a .ts file's sound stops for longer than ffmpeg takes for a pause
/// while its picture goes on, a clip, an edit and a clip of sound alone have
/// both at the time asked, after the hush and over its end (core local.rs,
/// `NO_JUMP`).
#[test]
fn a_long_hush_moves_nothing_after_it() {
    let Some(files) = Files::new("ts-hush") else { return };
    // The last sound before the hush is written after eleven seconds more of
    // picture. At this few bits a second, how much of it there is goes by its
    // time, not by its size, which differs between processors.
    let quiet = ["-b:a", "32k", "-af", "aselect='not(between(t,2.1,13))'"];
    let hush = files.source("hush.ts", "60", "120", "0", &quiet).unwrap();
    let mp4 = files.source("beside.mp4", "60", "120", "0", &[]).unwrap();
    files.cut(&hush, 60.0, (15.0, 17.0)).holds("clip", 0.0, 15.0, 2.0, 0.0, 0.05);
    let edit = files.render(60.0, &[(mp4.as_path(), 3.0, 4.0), (hush.as_path(), 15.0, 17.0)]);
    edit.holds("edit", 1.0, 15.0, 2.0, 0.0, 0.05);
    // From inside the hush to after it.
    let over = [files.cut(&hush, 60.0, (12.0, 19.0)), files.render(60.0, &[(hush.as_path(), 12.0, 19.0)])];
    for (made, what) in over.iter().zip(["clip", "edit"]) {
        assert!(made.heard(0.5).is_none(), "{what}: {:?} in the hush", made.heard(0.5));
        made.holds(&format!("{what} over its end"), 2.0, 14.0, 5.0, 0.0, 0.05);
    }
    let (out, never) = (files.0.join("sound.m4a"), AtomicBool::new(false));
    cut(ffmpeg(), &hush, &out, (15.0, 17.0), true, ClipEncoding::default(), &never, |_| {}).unwrap();
    let heard = Made::read(&out, 60.0).heard(1.0);
    assert!(heard.is_some_and(|heard| (heard - 16.0).abs() < 0.05), "sound alone: {heard:?}");
}

/// The sound a transcription reads is in its place after a hush too, from the
/// file's start, from before the hush, from inside it and over its end, and
/// the waveform is as long as the file (core audio.rs, `Sound`: "with silence
/// where its file has none, so each sample is in its place").
#[test]
fn a_transcription_has_what_comes_after_a_long_hush_in_its_place() {
    let Some(files) = Files::new("ts-hush-transcribed") else { return };
    let quiet = ["-b:a", "32k", "-af", "aselect='not(between(t,2.1,13))'"];
    let hush = files.source("hush.ts", "60", "120", "0", &quiet).unwrap();
    for (from, to) in [(0.0, None), (1.0, None), (5.0, None), (12.5, None), (1.0, Some(17.0)), (5.0, Some(8.0))] {
        let read = Made::transcribed(&hush, from, to);
        let long = read.samples.len() as f64 / RATE as f64;
        assert!((long - to.unwrap_or(20.0) + from).abs() < 0.05, "from {from} to {to:?}: {long} s");
        for t in [0.5, 1.5, 6.5, 13.5, 16.5, 19.5].into_iter().filter(|&t| t >= from && t < to.unwrap_or(20.0)) {
            let heard = read.heard(t - from);
            let silent = (2.1..13.0).contains(&t);
            let right = if silent { heard.is_none() } else { heard.is_some_and(|heard| (heard - t).abs() < 0.05) };
            assert!(right, "from {from} to {to:?}: at {t} s, {heard:?}");
        }
    }
    let levels = vodscribe_core::peaks::read(ffmpeg(), &hush, &AtomicBool::new(false)).unwrap();
    assert!((200..=202).contains(&levels.len()), "{} levels", levels.len());
}

/// A jump in the file's times is taken out of what a transcription reads, as
/// it is of what's played, and only the jump where the sound stops before it
/// or after it too (core local.rs, `jumped`).
#[test]
fn a_transcription_reads_on_over_a_jump() {
    let Some(files) = Files::new("ts-jump-transcribed") else { return };
    let jump = files.jumping("jump.ts", "120", &[(15, 30.0)], 40);
    let after = files.jumping_hushed("after.ts", "120", &[(15, 30.0)], 40, 20..33);
    let before = files.jumping_hushed("before.ts", "120", &[(15, 30.0)], 40, 2..15);
    for (file, from, to, hush) in [
        (&jump, 0.0, None, 0.0..0.0),
        (&jump, 12.0, Some(20.0), 0.0..0.0),
        (&after, 0.0, None, 20.0..33.0),
        (&after, 12.0, Some(36.0), 20.0..33.0),
        (&before, 0.0, None, 2.0..15.0),
        (&before, 5.0, None, 2.0..15.0),
    ] {
        let what = format!("{} from {from} to {to:?}", file.file_name().unwrap().display());
        let read = Made::transcribed(file, from, to);
        let long = read.samples.len() as f64 / RATE as f64;
        assert!((long - to.unwrap_or(40.0) + from).abs() < 0.2, "{what}: {long} s");
        for t in (0..40).map(|t| t as f64 + 0.5).filter(|&t| t >= from && t < to.unwrap_or(40.0)) {
            let heard = read.heard(t - from);
            let right = |heard: f64| (heard - t).abs() < 0.1;
            assert!(
                if hush.contains(&t) { heard.is_none() } else { heard.is_some_and(right) },
                "{what}: at {t} s, {heard:?}"
            );
        }
    }
}
