//! Playing, painting and a clip's picture, with something to say of each,
//! while the app's stderr takes nothing: a file on a disk held up for seconds,
//! a full pipe nobody reads. Each test runs itself again as a program with
//! such a stderr. Skipped where there's no ffmpeg on PATH, or no software GPU
//! for the paint, except where VODSCRIBE_TESTS_NEED_ALL is set (CI). Not on
//! Windows, where an app with a window has no stderr.

#![cfg(unix)]

mod common;

use std::io::{Read, Write};
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};

use common::{Heard, ffmpeg, or_skip, run};
use vodscribe_core::testkit::TempDir;
use vodscribe_core::{clips, tools};
use vodscribe_player::clock::Player;
use vodscribe_player::compose::{Compositor, Gpu};
use vodscribe_player::decode::{self, Audio, Video};
use vodscribe_player::{Overlay, Rect};

/// Set for a test that was run again (`again`).
const AGAIN: &str = "VODSCRIBE_HELD_STDERR_AGAIN";

/// Runs this file's `test` again, as a program with `stderr`. Not captured, or
/// what the player itself writes there would never get to it.
fn again(test: &str, stderr: Stdio) -> Child {
    Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "--nocapture", test])
        .env(AGAIN, "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(stderr)
        .spawn()
        .unwrap()
}

/// Whether this is a test run again, which is to do what it checks.
fn is_again() -> bool {
    std::env::var_os(AGAIN).is_some()
}

/// That `test` passes as a program whose stderr, a socket nobody reads, it
/// fills itself (`hold_stderr`).
fn passes_with_stderr_held(test: &str) {
    let (stderr, _unread) = UnixStream::pair().unwrap();
    let ran = again(test, OwnedFd::from(stderr).into()).wait_with_output().unwrap();
    assert!(ran.status.success(), "with stderr held:\n{}", String::from_utf8_lossy(&ran.stdout));
}

/// Fills this program's stderr: from here on it takes nothing, so a test that
/// fails says why on stdout.
fn hold_stderr() {
    std::panic::set_hook(Box::new(|failed| println!("{failed}")));
    let stderr = UnixStream::from(std::io::stderr().as_fd().try_clone_to_owned().unwrap());
    stderr.set_nonblocking(true).unwrap();
    for size in [4096, 1] {
        while (&stderr).write(&[b'.'; 4096][..size]).is_ok() {}
    }
    stderr.set_nonblocking(false).unwrap();
}

/// What `work` gives, done on a thread of its own; panics if it isn't done
/// within ten seconds.
fn in_time<T: Send + 'static>(what: &str, work: impl FnOnce() -> T + Send + 'static) -> T {
    let (tx, done) = mpsc::channel();
    std::thread::spawn(move || tx.send(work()));
    done.recv_timeout(Duration::from_secs(10)).unwrap_or_else(|_| panic!("never happened: {what}"))
}

/// Four seconds of a recorded stream, a keyframe every `gop` frames.
fn recorded(dir: &Path, gop: &str) -> Option<Vec<u8>> {
    let path = dir.join("recorded.ts");
    let made = run(&[
        &["-f", "lavfi", "-i", "testsrc2=s=160x90:r=30:d=4", "-f", "lavfi", "-i", "sine=f=440:d=4"][..],
        &["-c:v", "libx264", "-preset", "ultrafast", "-g", gop, "-pix_fmt", "yuv420p"][..],
        &["-c:a", "aac", path.to_str().unwrap()][..],
    ]
    .concat());
    or_skip(made.then(|| std::fs::read(&path).unwrap()), "recorded.ts")
}

/// The bytes in a packet of an MPEG-TS file.
const PACKET: usize = 188;

/// A recorded stream broken from about the first second to the middle: ffmpeg
/// finds errors in its picture and in its sound there.
fn broken(dir: &Path) -> Option<PathBuf> {
    let mut bytes = recorded(dir, "120")?;
    // The ends of an eighth of its packets.
    let packets = bytes.len() / PACKET;
    for packet in bytes.chunks_mut(PACKET).skip(packets / 4).take(packets / 8) {
        packet[60..].fill(0xff);
    }
    let path = dir.join("broken.ts");
    std::fs::write(&path, bytes).unwrap();
    Some(path)
}

/// A paused seek shows its frame though ffmpeg finds errors on the way there
/// and the app's stderr takes nothing (say.rs: "whoever wrote there itself
/// waited as long: an ffmpeg in its decoder, and the frame a seek asked for
/// with it").
#[test]
fn a_seek_shows_its_frame_while_stderr_takes_nothing() {
    if !is_again() {
        return passes_with_stderr_held("a_seek_shows_its_frame_while_stderr_takes_nothing");
    }
    let dir = TempDir::new("held-seek");
    let Some(file) = broken(&dir) else { return };
    hold_stderr();
    let heard = Heard::new(Player::open_file(ffmpeg(), &file).unwrap());
    for time in [2.0, 3.0] {
        heard.player.seek(time);
        let there = |p: &Player| p.shown().is_some_and(|t| (t - time).abs() < 1e-6);
        heard.until(&format!("the frame at {time} s"), there);
    }
}

/// The sound goes on to its end past the errors ffmpeg finds in it though the
/// app's stderr takes nothing (say.rs `say`: "Nothing waits for it to be
/// written").
#[test]
fn the_sound_goes_on_while_stderr_takes_nothing() {
    if !is_again() {
        return passes_with_stderr_held("the_sound_goes_on_while_stderr_takes_nothing");
    }
    let dir = TempDir::new("held-sound");
    let Some(file) = broken(&dir) else { return };
    hold_stderr();
    let (tx, chunks) = mpsc::channel();
    std::thread::spawn(move || {
        let mut sound = Audio::new(ffmpeg(), &file).from(0.0, 48_000, 1.0).unwrap();
        while let Some(samples) = sound.recv() {
            let _ = tx.send(samples.pts);
        }
    });
    let mut last = 0.0;
    loop {
        match chunks.recv_timeout(Duration::from_secs(10)) {
            Ok(pts) => last = pts,
            Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => panic!("no sound after {last:.2} s"),
        }
    }
    assert!(last > 3.0, "the sound ended at {last:.2} s");
}

/// A paint with something to say is done though the app's stderr takes nothing
/// (say.rs: "or a paint, and the window with that"): here, that what goes over
/// the picture is too large to draw.
#[test]
fn a_paint_is_done_while_stderr_takes_nothing() {
    if !is_again() {
        return passes_with_stderr_held("a_paint_is_done_while_stderr_takes_nothing");
    }
    let mut compositor = match Compositor::new(Gpu::Software) {
        Ok(compositor) => compositor,
        Err(e) if std::env::var_os("VODSCRIBE_TESTS_NEED_ALL").is_none() => return eprintln!("skipped: {e:#}"),
        Err(e) => panic!("{e:#}"),
    };
    // Not before: a driver can have something to say as it starts.
    hold_stderr();
    let drawn = in_time("the paint", move || {
        let wide = 1 << 20;
        let rect = Rect { x: 0.0, y: 0.0, width: 64.0, height: 1.0 };
        let overlay = Overlay::new(rect, (wide, 1), vec![0; 4 * wide as usize]);
        compositor.render((64, 36), None, Some((&overlay, 1.0))).map(|image| image.rgba.len())
    });
    assert_eq!(drawn.unwrap(), 64 * 36 * 4);
}

/// The picture a clip is dragged with is made though ffmpeg finds errors
/// before it and the app's stderr takes nothing (core clips.rs `thumbnail`:
/// "What ffmpeg says is read, not left to the app's stderr").
#[test]
fn a_dragged_clips_picture_is_made_while_stderr_takes_nothing() {
    if !is_again() {
        return passes_with_stderr_held("a_dragged_clips_picture_is_made_while_stderr_takes_nothing");
    }
    let dir = TempDir::new("held-clip");
    // Without its first quarter it begins between two keyframes.
    let Some(bytes) = recorded(&dir, "30") else { return };
    let (clip, picture) = (dir.join("clip.ts"), dir.join("clip.png"));
    std::fs::write(&clip, &bytes[bytes.len() / PACKET / 4 * PACKET..]).unwrap();
    hold_stderr();
    let made = picture.clone();
    in_time("its picture", move || clips::thumbnail(ffmpeg(), &clip, &made)).unwrap();
    assert!(std::fs::read(&picture).unwrap().starts_with(b"\x89PNG"));
}

/// What ffmpeg says of the picture and of the sound is on the app's stderr
/// where that takes it (say.rs `say`: "Writes `said` on the app's
/// stderr").
#[test]
fn what_ffmpeg_says_is_on_stderr() {
    if is_again() {
        let dir = TempDir::new("said");
        if let Some(file) = broken(&dir) {
            let picture = decode::probe(ffmpeg(), &file).unwrap().picture.unwrap();
            let mut frames = Video::new(ffmpeg(), &file, picture).from(0.0).unwrap();
            while frames.recv().is_some() {}
            let mut sound = Audio::new(ffmpeg(), &file).from(0.0, 48_000, 1.0).unwrap();
            while sound.recv().is_some() {}
        }
        // It ends once what it said has been read.
        let _ = std::io::stdin().read(&mut [0]);
        return;
    }
    if broken(&TempDir::new("said")).is_none() {
        return;
    }
    let mut ran = again("what_ffmpeg_says_is_on_stderr", Stdio::piped());
    let (tx, lines) = mpsc::channel();
    tools::send_lines(ran.stderr.take().unwrap(), tx);
    let (mut said, deadline) = (String::new(), Instant::now() + Duration::from_secs(20));
    while !(said.contains("[h264 @") && said.contains("[aac @")) {
        match lines.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(line) => said += &format!("{line}\n"),
            Err(_) => break,
        }
    }
    drop(ran.stdin.take());
    let ran = ran.wait_with_output().unwrap();
    assert!(ran.status.success(), "{}", String::from_utf8_lossy(&ran.stdout));
    assert!(said.contains("[h264 @") && said.contains("[aac @"), "of its picture and its sound it said:\n{said}");
}
