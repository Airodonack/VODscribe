//! The player shows exactly the frame asked for in a file with open GOPs,
//! where the frames just before a keyframe can be decoded only from the
//! keyframe before it, and ffmpeg's own seek to one starts from the keyframe
//! after it (core mp4.rs's module doc). The files' every frame's brightness
//! says its number. Skipped where there's no ffmpeg on PATH or it lacks the
//! encoder, except where VODSCRIBE_TESTS_NEED_ALL is set (CI).

mod common;

use std::path::{Path, PathBuf};

use common::{Heard, ffmpeg, or_skip, run};
use vodscribe_core::testkit::TempDir;
use vodscribe_player::clock::Player;

/// Brightnesses there are: frame 25 looks as frame 0 does.
const LEVELS: u32 = 25;

/// The files' frames a second.
const RATE: f64 = 30.0;

/// A keyframe every 60 frames, with the four before it decoded after it.
const OPEN: &str = "open-gop=1:keyint=60:min-keyint=60:scenecut=0:b-adapt=0:bframes=4:log-level=error";

/// The encoders that make open GOPs, and what they take `OPEN` by.
const ENCODERS: [(&str, &str); 2] = [("libx265", "-x265-params"), ("libx264", "-x264-params")];

/// When the frames of a file come: what part of a second they're counted in,
/// and at which of those frame `N` is, as ffmpeg's setpts takes it.
type Times = (u32, &'static str);

/// Every frame as long as any other, `RATE` a second.
const EVEN: Times = (30, "N");

/// 240 numbered frames by `encoder`, with sound, in `dir`.
fn open_gops(dir: &Path, (encoder, takes): (&str, &str), (parts, times): Times) -> Option<PathBuf> {
    let path = dir.join(format!("{encoder}.mp4"));
    let picture = format!(
        "color=black:s=64x64:r={parts}:d={},format=yuv420p,geq=lum='16+8*mod(N\\,{LEVELS})':cb=128:cr=128,setpts='{times}'",
        240 / parts
    );
    let inputs = ["-f", "lavfi", "-i", picture.as_str(), "-f", "lavfi", "-i", "sine=d=8"];
    let video = ["-c:v", encoder, takes, OPEN, "-pix_fmt", "yuv420p", "-fps_mode", "passthrough"];
    let output = ["-c:a", "aac", path.to_str().unwrap()];
    or_skip(run(&[&inputs[..], &video[..], &output[..]].concat()).then_some(path), &format!("open GOPs by {encoder}"))
}

/// The number, up to `LEVELS`, of the frame showing once the picture is at
/// frame `n`'s time.
fn showing(heard: &Heard, n: u32) -> u32 {
    showing_at(heard, f64::from(n) / RATE)
}

/// The same at `time`.
fn showing_at(heard: &Heard, time: f64) -> u32 {
    heard.until(&format!("a frame at {time:.4} s"), |p| p.shown().is_some_and(|t| (t - time).abs() < 1e-6));
    let frame = heard.player.frame().expect("a frame showing");
    let (y, _, _) = frame.planes();
    (y[(frame.height / 2 * frame.width + frame.width / 2) as usize] as u32 + 4 - 16) / 8
}

/// "Where a seek to `time` lands: the start of the frame showing there"
/// (clock.rs, `Player::snap`), just before a keyframe too (120 and 180 are).
/// Those from 117 or 116 to 119 showed the keyframe.
#[test]
fn a_seek_to_just_before_a_keyframe_shows_the_frame_there() {
    let dir = TempDir::new("open-gop-seek");
    for encoder in ENCODERS {
        let Some(file) = open_gops(&dir, encoder, EVEN) else { return };
        let heard = Heard::new(Player::open_file(ffmpeg(), &file).unwrap());
        for n in [118, 178, 116, 119, 120, 117, 179, 121, 1] {
            heard.player.seek(f64::from(n) / RATE);
            assert_eq!(showing(&heard, n), n % LEVELS, "{}: a seek to frame {n}", encoder.0);
        }
    }
}

/// "Moves `frames` frames (back, if negative), pausing" (clock.rs,
/// `Player::step`): over a keyframe, on and back, each frame in its turn. The
/// picture stood still on the keyframe for the steps before it.
#[test]
fn steps_over_a_keyframe_show_each_frame() {
    let dir = TempDir::new("open-gop-step");
    for encoder in ENCODERS {
        let Some(file) = open_gops(&dir, encoder, EVEN) else { return };
        let heard = Heard::new(Player::open_file(ffmpeg(), &file).unwrap());
        heard.player.seek(114.0 / RATE);
        assert_eq!(showing(&heard, 114), 114 % LEVELS);
        for (step, frames) in [(1, (115..=122).collect::<Vec<u32>>()), (-1, (114..122).rev().collect())] {
            for n in frames {
                heard.player.step(step);
                assert_eq!(showing(&heard, n), n % LEVELS, "{}: a step of {step} to frame {n}", encoder.0);
            }
        }
    }
}

/// "where frames come faster than that for a while, half of one has whole
/// frames in it that had ended by `from`" (decode.rs, `Video::from`). In each
/// two seconds here, 20 frames come at 60 a second and 5 at 3 a second: at the
/// average of 13, half a frame is more than two of the fast ones, and seeks
/// among those showed one too early. Each seek is to before the last, so that
/// it's ffmpeg's and not one of the frames already read.
#[test]
fn a_seek_among_fast_frames_shows_none_that_had_ended() {
    let dir = TempDir::new("open-gop-bursts");
    let bursts = "floor(N/25)*120+min(mod(N\\,25)\\,20)+20*max(mod(N\\,25)-20\\,0)";
    for encoder in ENCODERS {
        let Some(file) = open_gops(&dir, encoder, (60, bursts)) else { return };
        let heard = Heard::new(Player::open_file(ffmpeg(), &file).unwrap());
        for burst in (0..8).rev() {
            for within in [0.3, 0.2, 0.15] {
                let start = f64::from(burst) * 2.0;
                let time = heard.player.snap(start + within);
                heard.player.seek(time);
                let frame = showing_at(&heard, time);
                let end = start + f64::from(frame + 1) / 60.0;
                assert!(end > time, "{}: at {time:.4} s, frame {frame}, which ended at {end:.4} s", encoder.0);
            }
        }
    }
}
