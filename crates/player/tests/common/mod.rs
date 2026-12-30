//! What the player's tests share: ffmpeg found or the test skipped, a
//! video whose every frame says its number, a player whose events are
//! heard, and a folder that waits for the player to let go of it.

#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use vodscribe_core::testkit::{self, Media};
use vodscribe_player::clock::{Event, Player};
use vodscribe_player::decode::Frame;

/// The ffmpeg on PATH, as the tests run it.
pub fn ffmpeg() -> &'static Path {
    Path::new("ffmpeg")
}

/// Runs ffmpeg with `args` (quiet, overwriting); whether it made its output.
pub fn run(args: &[&str]) -> bool {
    Command::new(ffmpeg())
        .args(["-hide_banner", "-v", "error", "-y"])
        .args(args)
        .stdin(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// `made`, or None for a test to return: skipped without ffmpeg, failed
/// where it's needed (VODSCRIBE_TESTS_NEED_ALL, as on CI).
pub fn or_skip<T>(made: Option<T>, what: &str) -> Option<T> {
    if made.is_none() {
        assert!(std::env::var_os("VODSCRIBE_TESTS_NEED_ALL").is_none(), "ffmpeg couldn't make {what}");
        eprintln!("skipped: no ffmpeg (or no encoder) for {what}");
    }
    made
}

/// The frames' rate in `numbered`.
pub const FPS: f64 = 30.0;

/// A 4 s video at 30 fps, 64 by 36, whose frame N is grey 2N (lossless
/// PNG frames), in `dir`; None if ffmpeg couldn't make it.
pub fn numbered(dir: &Path) -> Option<PathBuf> {
    let path = dir.join("numbered.mkv");
    let graph = "color=black:s=64x36:r=30:d=4,format=gbrp,geq=r='2*N':g='2*N':b='2*N'";
    run(&["-f", "lavfi", "-i", graph, "-c:v", "png", path.to_str().unwrap()]).then_some(path)
}

/// The number of the `numbered` frame `frame` is, by its luma at the
/// middle: a grey's luma is the grey.
pub fn number(frame: &Frame) -> u32 {
    let (y, _, _) = frame.planes();
    (y[(frame.height / 2 * frame.width + frame.width / 2) as usize] as u32).div_ceil(2)
}

/// The kit's `TempDir`, for a test that opens a player on a file there. The
/// player's threads stop their ffmpeg only after it's dropped, and Windows
/// deletes no file a program has open: it waits for them, ten seconds at most.
pub struct TempDir(testkit::TempDir);

impl TempDir {
    pub fn new(name: &str) -> TempDir {
        TempDir(testkit::TempDir::new(name))
    }
}

impl std::ops::Deref for TempDir {
    type Target = Path;
    fn deref(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while let Err(e) = std::fs::remove_dir_all(&*self.0) {
            if e.kind() == std::io::ErrorKind::NotFound {
                return;
            }
            if Instant::now() > deadline {
                // A test that failed has said why already.
                assert!(std::thread::panicking(), "{} can't be deleted: {e}", self.0.display());
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

/// A player, and what it tells of (`Player::on_frame`).
pub struct Heard {
    pub player: Player,
    events: Receiver<Event>,
}

impl Heard {
    pub fn new(player: Player) -> Heard {
        let (tx, events) = mpsc::channel();
        player.on_frame(Box::new(move |event| {
            let _ = tx.send(event);
        }));
        Heard { player, events }
    }

    /// Waits for what it tells of until `done` holds (looked at after each
    /// event, and first); panics if it hasn't within ten seconds.
    pub fn until(&self, what: &str, mut done: impl FnMut(&Player) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !done(&self.player) {
            let left = deadline.saturating_duration_since(Instant::now());
            assert!(self.events.recv_timeout(left).is_ok(), "never happened: {what}; {:?}", self.player.diagnosis());
        }
    }

    /// The number of the frame showing once the picture is at `time` in
    /// the timeline (where a seek there lands).
    pub fn number_at(&self, time: f64) -> u32 {
        self.until(&format!("a frame at {time:.4} s"), |p| p.shown().is_some_and(|t| (t - time).abs() < 1e-6));
        number(&self.player.frame().expect("a frame showing"))
    }

    /// Waits for the timeline to end (`Event::Ended`).
    pub fn ended(&self) {
        self.told(Event::Ended);
    }

    /// Waits for a paused seek to be told as having no frame to come (`Event::Settled`).
    pub fn settled(&self) {
        self.told(Event::Settled);
    }

    fn told(&self, event: Event) {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.events.recv_timeout(left) {
                Ok(told) if told == event => return,
                Ok(_) => {}
                Err(_) => panic!("never told: {event:?}; {:?}", self.player.diagnosis()),
            }
        }
    }
}

/// A video of the fake ffmpeg's in `dir`, `seconds` long at 30 fps with sound
/// (silence), 64 by 36, so it takes no time to decode.
pub fn small(dir: &Path, seconds: f64) -> PathBuf {
    let mut media = Media::video(seconds);
    let video = media.video.as_mut().unwrap();
    (video.width, video.height) = (64, 36);
    let file = dir.join("small.mp4");
    media.write(&file);
    file
}
