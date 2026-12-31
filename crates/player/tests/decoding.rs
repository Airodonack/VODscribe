//! What ffmpeg gives the player, from files made here by ffmpeg: video at
//! the NTSC rates (23.976, 29.97 and 59.94 frames a second) frame by frame,
//! the sound at the slowest speeds, and sound with a part missing or cut apart
//! from its picture. Skipped where there's no ffmpeg on PATH, except where
//! VODSCRIBE_TESTS_NEED_ALL is set (CI).

mod common;

use std::path::{Path, PathBuf};

use common::{Heard, TempDir, ffmpeg, or_skip, run};
use vodscribe_core::testkit::damage;
use vodscribe_player::clock::Player;
use vodscribe_player::decode::{self, Audio, Frame, Video};

/// Bars across a picture: up to 65535 frames.
const BARS: u32 = 16;

/// ffmpeg's filter saying each frame's number in sixteen bars across its
/// luma, the highest bit at the left: white (235) for 1, black (16) for 0.
const NUMBER_BARS: &str = "geq=lum='if(mod(floor(N/pow(2\\,15-floor(X*16/W)))\\,2)\\,235\\,16)':cb=128:cr=128";

/// `seconds` of video at `rate` (ffmpeg's way of saying it, 24000/1001),
/// 64 by 8, losslessly encoded, each frame's number in bars.
fn barred(dir: &Path, rate: &str, seconds: u32) -> Option<PathBuf> {
    let path = dir.join(format!("{}.mp4", rate.replace('/', "-")));
    let graph = format!("color=black:s=64x8:r={rate}:d={seconds},format=yuv420p,{NUMBER_BARS}");
    let x264 = ["-c:v", "libx264", "-preset", "ultrafast", "-qp", "0", "-pix_fmt", "yuv420p"];
    let args = [&["-f", "lavfi", "-i", graph.as_str()][..], &x264[..], &[path.to_str().unwrap()][..]].concat();
    run(&args).then_some(path)
}

/// The number the bars of `frame` say, read along its middle row.
fn barred_number(frame: &Frame) -> u32 {
    let (y, _, _) = frame.planes();
    let (w, row) = (frame.width as usize, frame.height as usize / 2 * frame.width as usize);
    (0..BARS as usize).fold(0, |n, i| n << 1 | (y[row + (2 * i + 1) * w / (2 * BARS as usize)] > 128) as u32)
}

/// Video at 23.976, 29.97 or 59.94 frames a second plays at that exact
/// rate: ten minutes of 23.976 decode as each of the file's frames once, in
/// order, stamped at the rate, and a seek and a step far in show the frame
/// there (CHANGELOG.md, 0.4.1 Fixes: "Videos at 23.976, 29.97 or 59.94
/// frames a second showed one frame twice every few minutes, and stepping
/// frame by frame drifted.").
#[test]
fn video_at_the_ntsc_rates_shows_each_frame_once_and_steps_without_drifting() {
    let dir = TempDir::new("ntsc");
    for (rate, exact) in [("30000/1001", 30000.0 / 1001.0), ("60000/1001", 60000.0 / 1001.0)] {
        let Some(file) = or_skip(barred(&dir, rate, 2), rate) else { return };
        let fps = decode::probe(ffmpeg(), &file).unwrap().picture.unwrap().fps;
        assert_eq!(fps, exact, "{rate} read as its exact rate");
    }

    let Some(file) = or_skip(barred(&dir, "24000/1001", 600), "ten minutes at 24000/1001") else { return };
    let picture = decode::probe(ffmpeg(), &file).unwrap().picture.unwrap();
    let fps = 24000.0 / 1001.0;
    assert_eq!(picture.fps, fps, "23.976 read as its exact rate");
    let mut frames = Video::new(ffmpeg(), &file, picture).from(0.0).unwrap();
    let mut n = 0u32;
    while let Some(frame) = frames.recv() {
        assert_eq!(barred_number(&frame), n, "the frame decoded at {:.3} s", frame.pts);
        assert!((frame.pts - n as f64 / fps).abs() < 1e-6, "frame {n} stamped {}", frame.pts);
        n += 1;
    }
    assert_eq!(n, 14386, "every frame of ten minutes, once");

    let heard = Heard::new(Player::open_file(ffmpeg(), &file).unwrap());
    let player = &heard.player;
    assert_eq!(player.fps(), Some(fps));
    let far = 14000.0 / fps;
    player.seek(far);
    heard.until("the frame at 9:44", |p| p.shown().is_some_and(|t| (t - far).abs() < 1e-6));
    assert_eq!(barred_number(&player.frame().unwrap()), 14000, "a seek far in");
    player.step(1);
    let next = 14001.0 / fps;
    heard.until("the next frame", |p| p.shown().is_some_and(|t| (t - next).abs() < 1e-6));
    assert_eq!(barred_number(&player.frame().unwrap()), 14001, "a step from there");
}

/// The sound at a speed is the file's from the time asked at that speed,
/// the slowest ones under half included: each second of it is `speed`
/// seconds of the file, each chunk stamped with its time in the file
/// (decode.rs `Samples`: "from `pts` (seconds into the file) on";
/// `Audio::from`: "played `speed` times as fast at the same
/// pitch (ffmpeg's atempo): each second of it is `speed` seconds of the
/// file"; clock.rs `Player::set_speed`: "within 0.25 to 4").
#[test]
fn the_sound_at_a_speed_is_the_files_at_that_speed_however_slow() {
    let dir = TempDir::new("tempo");
    let file = dir.join("tone.m4a");
    let made = run(&["-f", "lavfi", "-i", "sine=f=440:d=2", "-c:a", "aac", file.to_str().unwrap()]).then_some(());
    if or_skip(made, "two seconds of sound").is_none() {
        return;
    }
    let (rate, from) = (48_000, 0.5);
    for speed in [0.25, 0.3, 0.5, 1.0, 2.0, 4.0] {
        let mut sound = Audio::new(ffmpeg(), &file).from(from, rate, speed).unwrap();
        let mut pairs = 0usize;
        while let Some(samples) = sound.recv() {
            let file_time = from + pairs as f64 / rate as f64 * speed;
            assert!((samples.pts - file_time).abs() < 1e-9, "at {speed}: samples at {}, not {file_time}", samples.pts);
            pairs += samples.pcm.len() / decode::CHANNELS;
        }
        let seconds = pairs as f64 / rate as f64;
        let want = (2.0 - from) / speed;
        assert!((seconds - want).abs() < want * 0.03, "at {speed}: {seconds:.3} s of sound, not {want:.3}");
    }
}

/// `seconds` of black at 30 fps, and at each whole second a flash and a beep
/// a tenth of a second long, the sound through ffmpeg's filter `sound`; None
/// without ffmpeg.
fn beeping(dir: &Path, name: &str, seconds: u32, sound: &str) -> Option<PathBuf> {
    beeping_before(dir, name, seconds, sound, 0.0)
}

/// The same, its picture starting `late` seconds after its sound.
fn beeping_before(dir: &Path, name: &str, seconds: u32, sound: &str, late: f64) -> Option<PathBuf> {
    let path = dir.join(name);
    let flashes = format!(
        "color=black:s=64x36:r=30:d={seconds},format=yuv420p,geq=lum='if(lt(mod(T,1),0.1),235,16)':cb=128:cr=128"
    );
    let beeps = format!("aevalsrc='if(lt(mod(t,1),0.1),0.5*sin(2*PI*440*t),0)':s=48000:d={seconds}");
    let late = format!("trim=start={late}");
    let args = [
        &["-f", "lavfi", "-i", flashes.as_str(), "-f", "lavfi", "-i", beeps.as_str()][..],
        &["-vf", late.as_str(), "-af", sound][..],
        &["-c:v", "libx264", "-preset", "ultrafast", "-g", "30", "-pix_fmt", "yuv420p"][..],
        &["-c:a", "aac", path.to_str().unwrap()][..],
    ]
    .concat();
    run(&args).then_some(path)
}

/// When the beeps of `file` are heard, by its sound from `from` at `speed`:
/// seconds into the file.
fn beeps(file: &Path, from: f64, speed: f64) -> Vec<f64> {
    let rate = 48_000;
    let mut sound = Audio::new(ffmpeg(), file).from(from, rate, speed).unwrap();
    let (mut heard, mut quiet) = (Vec::new(), 1.0);
    while let Some(samples) = sound.recv() {
        for (n, pair) in samples.pcm.chunks(decode::CHANNELS).enumerate() {
            if pair[0].unsigned_abs() < 2_000 {
                quiet += speed / rate as f64;
                continue;
            }
            if quiet > 0.3 {
                heard.push(samples.pts + n as f64 / rate as f64 * speed);
            }
            quiet = 0.0;
        }
    }
    heard
}

/// Where a file has no sound, at its start (a recording whose sound starts
/// after its picture) or partway (a part of a download missing), silence is
/// played, so the rest is heard when it belongs, from the start and from a
/// seek alike (decode.rs `Audio::from`: "Where the file has none (it starts
/// late, a part is missing), silence").
#[test]
fn sound_that_starts_late_or_has_a_part_missing_is_heard_in_its_place() {
    let dir = TempDir::new("late-sound");
    for name in ["late.mp4", "late.mkv", "late.ts", "gap.mp4", "gap.mkv", "gap.ts"] {
        // The first beep is missing, or the fourth.
        let late = name.starts_with("late");
        let (sound, missing) = if late { ("atrim=start=0.5", 0) } else { ("aselect='lt(t,2.9)+gte(t,3.9)'", 3) };
        let Some(file) = or_skip(beeping(&dir, name, 8, sound), name) else { return };
        for (from, speed) in [(0.0, 1.0), (0.2, 1.0), (3.5, 1.0), (0.0, 2.0)] {
            let wanted: Vec<f64> = (0..8).filter(|&n| n != missing).map(f64::from).filter(|&t| t >= from).collect();
            let heard = beeps(&file, from, speed);
            let right = heard.len() == wanted.len() && heard.iter().zip(&wanted).all(|(h, w)| (h - w).abs() < 0.09);
            assert!(right, "{name} from {from} at {speed}: beeps at {heard:.2?}, not {wanted:?}");
        }
    }
}

/// After a stretch without sound longer than ffmpeg takes for a pause in an
/// MPEG-TS file's times, the sound is heard when it belongs, from the start,
/// from a seek before it, into it and near its end (core local.rs `jumped`:
/// "While that goes on, it's a hush").
#[test]
fn an_mpeg_ts_file_s_sound_after_a_long_hush_is_heard_in_its_place() {
    let dir = TempDir::new("long-hush");
    let gone = "aselect='lt(t,2.5)+gte(t,13.5)'";
    let Some(file) = or_skip(beeping(&dir, "hush.ts", 20, gone), "hush.ts") else { return };
    for (from, speed) in [(0.0, 1.0), (1.5, 1.0), (5.0, 1.0), (12.7, 1.0), (0.0, 2.0)] {
        let wanted: Vec<f64> = [0, 1, 2].into_iter().chain(14..20).map(f64::from).filter(|&t| t >= from).collect();
        let heard = beeps(&file, from, speed);
        let right = heard.len() == wanted.len() && heard.iter().zip(&wanted).all(|(h, w)| (h - w).abs() < 0.09);
        assert!(right, "from {from} at {speed}: beeps at {heard:.2?}, not {wanted:?}");
    }
}

/// Where a file's picture starts seconds after its sound, as in a copy cut
/// out of a video, the sound before it is heard, from the file's start and
/// from a seek (core audio.rs `from_the_start`: "from before its first keyframe
/// it goes to that, and the sound till then is lost").
#[test]
fn sound_before_a_picture_that_starts_late_is_heard() {
    let dir = TempDir::new("late-picture");
    for name in ["late.mp4", "late.mkv", "late.ts"] {
        let Some(file) = or_skip(beeping_before(&dir, name, 12, "anull", 3.5), name) else { return };
        for (from, speed) in [(0.0, 1.0), (0.5, 1.0), (1.5, 2.0), (3.6, 1.0), (10.5, 1.0)] {
            let wanted: Vec<f64> = (0..12).map(f64::from).filter(|&t| t >= from).collect();
            let heard = beeps(&file, from, speed);
            let right = heard.len() == wanted.len() && heard.iter().zip(&wanted).all(|(h, w)| (h - w).abs() < 0.09);
            assert!(right, "{name} from {from} at {speed}: beeps at {heard:.2?}, not {wanted:?}");
        }
    }
}

/// When `file` flashes, by its picture from `from`: seconds into the file.
fn flashes(file: &Path, from: f64) -> Vec<f64> {
    let picture = decode::probe(ffmpeg(), file).unwrap().picture.unwrap();
    let mut frames = Video::new(ffmpeg(), file, picture).from(from).unwrap();
    let (mut seen, mut lit) = (Vec::new(), false);
    while let Some(frame) = frames.recv() {
        let bright = frame.yuv[0] > 128;
        if bright && !lit {
            seen.push(frame.pts);
        }
        lit = bright;
    }
    seen
}

/// A stream cut into partway, whose sound and picture start apart in the
/// MPEG-TS file, plays with the two together, from its start, from before
/// the picture's first frame and from further in (core local.rs
/// `SOUND_BESIDE`: "Asked for one alone, it would say that it starts at 0
/// though it starts seconds after the other, and the two would play out of
/// step").
#[test]
fn an_mpeg_ts_file_cut_partway_plays_its_picture_and_sound_together() {
    let dir = TempDir::new("cut-apart");
    let Some(whole) = or_skip(beeping(&dir, "whole.ts", 12, "anull"), "whole.ts") else { return };
    let whole = std::fs::read(whole).unwrap();
    for (name, sound, picture) in [("picture-late.ts", 2.5, 4.2), ("sound-late.ts", 4.2, 2.5)] {
        let file = dir.join(name);
        let gone = |of: u16, time: f64| time < if of == damage::SOUND { sound } else { picture };
        std::fs::write(&file, damage::ts_without(&whole, gone)).unwrap();
        for from in [0.0, 0.2, 6.0] {
            let (heard, seen) = (beeps(&file, from, 1.0), flashes(&file, from));
            // The last few: from there on there's both.
            let (heard, seen) = (&heard[heard.len().saturating_sub(5)..], &seen[seen.len().saturating_sub(5)..]);
            let near = heard.iter().zip(seen).all(|(h, s)| (h - s).abs() < 0.05);
            let together = heard.len() >= 3 && heard.len() == seen.len() && near;
            assert!(together, "{name} from {from}: beeps at {heard:.2?}, flashes at {seen:.2?}");
        }
    }
}

/// An MPEG-TS file plays its sound though ffmpeg can't tell what its picture
/// is, as none of it is there, or what its sound is, which starts far in: all
/// of it, in its place where there's a picture to go by (core local.rs
/// `can_copy`: "It finds neither where the stream begins far into the file,
/// and would refuse to start on the other too").
#[test]
fn an_mpeg_ts_file_without_its_picture_or_much_of_its_sound_is_heard() {
    let dir = TempDir::new("cut-short");
    let Some(whole) = or_skip(beeping(&dir, "whole.ts", 20, "anull"), "whole.ts") else { return };
    let whole = std::fs::read(whole).unwrap();
    let file = dir.join("no-picture.ts");
    std::fs::write(&file, damage::ts_without(&whole, |of, _| of == damage::PICTURE)).unwrap();
    let heard = beeps(&file, 0.0, 1.0);
    let right = heard.len() == 20 && heard.iter().zip(0..).all(|(h, n)| (h - n as f64).abs() < 0.09);
    assert!(right, "without a picture: beeps at {heard:.2?}");
    let file = dir.join("late-sound.ts");
    std::fs::write(&file, damage::ts_without(&whole, |of, time| of == damage::SOUND && time < 9.7)).unwrap();
    let heard = beeps(&file, 0.0, 1.0);
    let right = heard.len() == 10 && heard.iter().zip(10..).all(|(h, n)| (h - n as f64).abs() < 0.09);
    assert!(right, "with sound from 10 s on: beeps at {heard:.2?}");
    // Later than ffmpeg takes for a pause ("Sound that starts more than `JUMP`
    // after the last picture seen is taken for a jump in the file's times").
    let file = dir.join("later-sound.ts");
    std::fs::write(&file, damage::ts_without(&whole, |of, time| of == damage::SOUND && time < 12.7)).unwrap();
    for from in [0.0, 1.5, 8.0] {
        let heard = beeps(&file, from, 1.0);
        let right = heard.len() == 7 && heard.iter().zip(13..).all(|(h, n)| (h - n as f64).abs() < 0.09);
        assert!(right, "with sound from 13 s on, from {from}: beeps at {heard:.2?}");
    }
}

/// Sound that changes from stereo to mono partway, as an advert's in a
/// recorded stream does, plays on: no silence goes between the two, though
/// ffmpeg makes its filters anew there.
#[test]
fn sound_that_changes_format_partway_plays_on() {
    let dir = TempDir::new("sound-changes");
    let part = |name: &str, channels: &str| {
        let path = dir.join(name);
        let tone = ["-f", "lavfi", "-i", "sine=f=440:r=48000:d=4", "-ac", channels, "-c:a", "aac"];
        run(&[&tone[..], &[path.to_str().unwrap()][..]].concat()).then(|| std::fs::read(&path).unwrap())
    };
    let Some(stereo) = or_skip(part("stereo.aac", "2"), "stereo sound") else { return };
    let mono = part("mono.aac", "1").unwrap();
    let file = dir.join("both.aac");
    std::fs::write(&file, [stereo, mono].concat()).unwrap();
    let mut sound = Audio::new(ffmpeg(), &file).from(0.0, 48_000, 1.0).unwrap();
    let pairs: usize = std::iter::from_fn(|| sound.recv()).map(|s| s.pcm.len() / decode::CHANNELS).sum();
    let seconds = pairs as f64 / 48_000.0;
    assert!((seconds - 8.0).abs() < 0.2, "{seconds:.2} s of sound, not 8");
}
