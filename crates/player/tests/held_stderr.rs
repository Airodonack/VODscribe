//! Playing a file ffmpeg has something to say of, while the app's stderr
//! takes nothing: a file on a disk held up for seconds, a full pipe nobody
//! reads. Each test runs itself again as a program with such a stderr.
//! Skipped where there's no ffmpeg on PATH, except where
//! VODSCRIBE_TESTS_NEED_ALL is set (CI). Not on Windows, where an app with a
//! window has no stderr.

#![cfg(unix)]

mod common;

use std::io::{Read, Write};
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};

use common::{Heard, ffmpeg, or_skip, run};
use vodscribe_core::testkit::TempDir;
use vodscribe_core::tools;
use vodscribe_player::clock::Player;
use vodscribe_player::decode::{self, Audio, Video};

/// Set for a test that was run again (`again`).
const AGAIN: &str = "VODSCRIBE_HELD_STDERR_AGAIN";

/// Runs this file's `test` again, as a program with `stderr`.
fn again(test: &str, stderr: Stdio) -> Child {
    Command::new(std::env::current_exe().unwrap())
        .args(["--exact", test])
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

/// That `test` passes with a stderr that takes nothing: a full socket, read
/// by nobody.
fn passes_with_stderr_held(test: &str) {
    let (held, _unread) = UnixStream::pair().unwrap();
    held.set_nonblocking(true).unwrap();
    for size in [4096, 1] {
        while (&held).write(&[b'.'; 4096][..size]).is_ok() {}
    }
    held.set_nonblocking(false).unwrap();
    let ran = again(test, OwnedFd::from(held).into()).wait_with_output().unwrap();
    assert!(ran.status.success(), "with stderr held:\n{}", String::from_utf8_lossy(&ran.stdout));
}

/// Four seconds of a recorded stream, broken from about the first second to
/// the middle: ffmpeg finds errors in its picture and in its sound there.
fn broken(dir: &Path) -> Option<PathBuf> {
    let path = dir.join("broken.ts");
    let made = run(&[
        &["-f", "lavfi", "-i", "testsrc2=s=160x90:r=30:d=4", "-f", "lavfi", "-i", "sine=f=440:d=4"][..],
        &["-c:v", "libx264", "-preset", "ultrafast", "-g", "120", "-pix_fmt", "yuv420p"][..],
        &["-c:a", "aac", path.to_str().unwrap()][..],
    ]
    .concat());
    or_skip(made.then_some(()), "broken.ts")?;
    let mut bytes = std::fs::read(&path).unwrap();
    // The ends of an eighth of its packets, of 188 bytes each.
    let packets = bytes.len() / 188;
    for packet in bytes.chunks_mut(188).skip(packets / 4).take(packets / 8) {
        packet[60..].fill(0xff);
    }
    std::fs::write(&path, bytes).unwrap();
    Some(path)
}

/// A paused seek shows its frame though ffmpeg finds errors on the way there
/// and the app's stderr takes nothing (decode.rs `say`: "an ffmpeg that wrote
/// there itself waited in its decoder, and the frame a seek asked for with
/// it").
#[test]
fn a_seek_shows_its_frame_while_stderr_takes_nothing() {
    if !is_again() {
        return passes_with_stderr_held("a_seek_shows_its_frame_while_stderr_takes_nothing");
    }
    let dir = TempDir::new("held-seek");
    let Some(file) = broken(&dir) else { return };
    let heard = Heard::new(Player::open_file(ffmpeg(), &file).unwrap());
    for time in [2.0, 3.0] {
        heard.player.seek(time);
        let there = |p: &Player| p.shown().is_some_and(|t| (t - time).abs() < 1e-6);
        heard.until(&format!("the frame at {time} s"), there);
    }
}

/// The sound goes on to its end past the errors ffmpeg finds in it though the
/// app's stderr takes nothing (decode.rs `say`: "Nothing that plays waits for
/// this").
#[test]
fn the_sound_goes_on_while_stderr_takes_nothing() {
    if !is_again() {
        return passes_with_stderr_held("the_sound_goes_on_while_stderr_takes_nothing");
    }
    let dir = TempDir::new("held-sound");
    let Some(file) = broken(&dir) else { return };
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

/// What ffmpeg says of the picture and of the sound is on the app's stderr
/// where that takes it (decode.rs `say`: "Writes `said`, by an ffmpeg, on the
/// app's stderr").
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
