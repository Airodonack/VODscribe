//! A section of a VOD (what the app downloads of a YouTube, Twitch or Kick
//! VOD) in the player: a seek in it shows exactly the frame asked for, and
//! its thumbnails say their own times. The section is made by the real
//! ffmpeg as yt-dlp has it make one, from a VOD whose every frame's
//! brightness says its number. Skipped where there's no ffmpeg on PATH,
//! except where VODSCRIBE_TESTS_NEED_ALL is set (CI).

mod common;

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use common::{Heard, ffmpeg, or_skip, run};
use vodscribe_core::footage::{self, MARGIN, Source, section_stem};
use vodscribe_core::testkit::TempDir;
use vodscribe_player::clock::Player;
use vodscribe_player::decode::Frame;
use vodscribe_player::storyboard;
use vodscribe_player::timeline::Timeline;

/// Brightnesses there are: frame 25 looks as frame 0 does.
const LEVELS: u32 = 25;

/// How many frames the VODs have from one keyframe to the next.
const APART: u32 = 30;

/// 12 s of a VOD at `rate` (ffmpeg's way of saying it), a keyframe every
/// `apart` frames, with sound, which starts `sound` seconds in: written to
/// `path`, with `format`'s options.
fn made(path: PathBuf, rate: &str, apart: u32, sound: &str, format: &[&str]) -> Option<PathBuf> {
    let picture =
        format!("color=black:s=64x36:r={rate}:d=12,format=yuv420p,geq=lum='16+8*mod(N\\,{LEVELS})':cb=128:cr=128");
    let inputs = ["-f", "lavfi", "-i", picture.as_str(), "-itsoffset", sound, "-f", "lavfi", "-i", "sine=d=12"];
    let apart = apart.to_string();
    let x264 = ["-c:v", "libx264", "-qp", "0", "-g", &apart, "-sc_threshold", "0", "-bf", "2", "-pix_fmt", "yuv420p"];
    let output = ["-c:a", "aac", path.to_str().unwrap()];
    run(&[&inputs[..], &x264[..], format, &output[..]].concat()).then_some(path)
}

/// A VOD whose picture and sound a site has apart, as YouTube does.
fn vod(dir: &Path, rate: &str) -> Option<PathBuf> {
    made(dir.join("vod.mp4"), rate, APART, "0", &[])
}

/// A VOD that's a stream of pieces with picture and sound together, as
/// Twitch has them. Its keyframes are 181 frames apart: a section of it is
/// read from the next one after its cut, the sound before that left out as
/// well.
fn stream(dir: &Path, rate: &str) -> Option<PathBuf> {
    made(dir.join("vod.m3u8"), rate, 181, "0.1", &["-f", "hls", "-hls_time", "3", "-hls_list_size", "0"])
}

/// The section of `vod` from `from` seconds on, named as the app names one,
/// in a folder named as its own (core footage.rs, `is_footage`), and made
/// with the options yt-dlp gives ffmpeg for it (core fetch.rs,
/// `Wanted::Section`): read from the keyframe before `from`, copied, and
/// what's before `from` dropped. Its first timestamp is that of the first
/// sound or picture left, after its 0.
fn section(dir: &Path, vod: &Path, from: f64) -> Source {
    let name = section_stem(7, from, from + 60.0);
    std::fs::create_dir_all(dir.join("footage")).unwrap();
    let path = dir.join("footage").join(format!("{name}.mkv"));
    let (at, vod, out) = (format!("{from:.3}"), vod.to_str().unwrap(), path.to_str().unwrap());
    assert!(run(&["-ss", &at, "-i", vod, "-c", "copy", "-ss", "0", "-f", "matroska", out]), "a section from {at}");
    Source { path, offset: from, section: Some(name) }
}

/// The number, up to `LEVELS`, of the VOD's frame that `frame` is.
fn number(frame: &Frame) -> u32 {
    let (y, _, _) = frame.planes();
    (y[(frame.height / 2 * frame.width + frame.width / 2) as usize] as u32 + 4 - 16) / 8
}

/// Plays `source`, a section of a VOD at `rate` frames a second, from `start`
/// seconds of the VOD on, and checks that a seek to each of the VOD's `frames`
/// shows it.
fn shows(source: Source, start: f64, rate: f64, frames: [u32; 4], what: &str) {
    let player = Player::open(ffmpeg(), Timeline::covering(12.0, vec![(start, 11.0, source)])).unwrap();
    let heard = Heard::new(player);
    for n in frames {
        let time = f64::from(n) / rate;
        heard.player.seek(time);
        heard.until(&format!("a frame at {time:.4} s"), |p| p.shown().is_some_and(|t| (t - time).abs() < 1e-6));
        let shown = number(&heard.player.frame().expect("a frame showing"));
        assert_eq!(shown, n % LEVELS, "{what}: frame {n} of the VOD");
    }
}

/// "Where a seek to `time` lands: the start of the frame showing there"
/// (clock.rs, `Player::snap`), in a section as in any other file, wherever
/// it was cut. A section's first timestamp is after its 0, and ffmpeg's seek
/// counts from it unless told otherwise (core local.rs, `seek`): the frame
/// shown was one or two later.
#[test]
fn a_seek_in_a_section_shows_the_frame_asked_for() {
    let dir = TempDir::new("section-seeks");
    for (name, rate) in [("30", 30.0), ("30000/1001", 30000.0 / 1001.0), ("60", 60.0)] {
        let Some(vod) = or_skip(vod(&dir, name), "a VOD") else { return };
        for cut in [1.317, 1.45, 1.683] {
            let first = (4.0 * rate) as u32;
            let frames = [first, first + 7, first + 100, first + 41];
            shows(section(&dir, &vod, cut), 3.0, rate, frames, &format!("{name} fps, cut at {cut}"));
        }
    }
}

/// So does one in a section whose picture and sound both start at the VOD's
/// next keyframe: seconds after its 0 (core local.rs, `seek`: "or seconds,
/// where a stream has both together"), by which the frame shown was late.
#[test]
fn a_seek_in_a_section_that_starts_seconds_late_shows_the_frame_asked_for() {
    let dir = TempDir::new("section-stream");
    for (name, rate) in [("60", 60.0), ("60000/1001", 60000.0 / 1001.0)] {
        let Some(vod) = or_skip(stream(&dir, name), "a VOD in pieces") else { return };
        for cut in [3.317, 4.45] {
            let first = (6.2 * rate) as u32;
            let frames = [first, first + 7, first + 100, first + 41];
            shows(section(&dir, &vod, cut), 6.1, rate, frames, &format!("{name} fps, cut at {cut}"));
        }
    }
}

/// So does one in a section still downloading, played from where the app says
/// it starts (core footage.rs, `section`: "To the millisecond, as its file is
/// cut and named"). It was said to start up to half a millisecond off, and
/// about one seek in nine showed the next frame.
#[test]
fn a_seek_in_a_section_asked_for_from_any_frame_shows_the_frame_asked_for() {
    let dir = TempDir::new("section-growing");
    for (name, rate) in [("30", 30.0), ("60", 60.0)] {
        let Some(vod) = or_skip(vod(&dir, name), "a VOD") else { return };
        let (from, _) = footage::section(101.0 / 30.0 + MARGIN, 11.0, None);
        let first = (4.0 * rate) as u32;
        let frames = [first, first + 7, first + 100, first + 41];
        shows(section(&dir, &vod, from), 4.0, rate, frames, &format!("{name} fps, from {from}"));
    }
}

/// "The keyframe at or before each of `times` ... with its pts"
/// (storyboard.rs, `grab`): a section's keyframes are at the VOD's own, to
/// the millisecond its file keeps, not earlier by as much as its first
/// timestamp is after its 0.
#[test]
fn a_section_s_thumbnails_say_their_own_times() {
    let dir = TempDir::new("section-storyboard");
    let Some(vod) = or_skip(vod(&dir, "30"), "a VOD") else { return };
    let cut = 1.45;
    let source = section(&dir, &vod, cut);
    let made = storyboard::make(ffmpeg(), &source.path, &dir.join("section.sb"), &AtomicBool::new(false), |_| true);
    let board = made.unwrap().expect("a storyboard");
    let apart = f64::from(APART) / 30.0;
    let mut seen = 0;
    for slot in 0..board.layout.slots {
        let Some(pts) = board.slot(slot) else { continue };
        let keyframes = (pts + cut) / apart;
        assert!((keyframes - keyframes.round()).abs() * apart < 0.0011, "slot {slot}: {} s of the VOD", pts + cut);
        seen += 1;
    }
    assert!(seen >= 5, "{seen} thumbnails of ten seconds");
}
