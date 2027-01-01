//! What tests stand in for the world with, so they do no slow I/O and
//! decide the order things happen in. Built for this crate's tests and, with
//! the `testkit` feature, for the app's (apps/desktop's dev-dependency);
//! never in a release.
//!
//! The library and files are real: SQLite with every migration, in a
//! temporary folder (`Library`, `TempDir`). What's outside the app is faked,
//! each behind one seam in the app's code:
//!
//! - programs (`tools`): ffmpeg (`Ffmpeg`), yt-dlp (`YtDlp`), the
//!   transcription worker (`Worker`) and the graphics card's `nvidia-smi`
//!   (`NvidiaSmi`), run in this process by `vodscribe_core::tools::spawn`,
//!   `output` and `status`; and the PATH the system's are found on
//!   (`tools::path_for`);
//! - the network (`net`): where a name resolves (`net::public_url`), and
//!   the answer to each request, by `net::get` and by the HTTP clients
//!   (`net::agent`); the sites' own APIs answered as they answer (`sites`);
//! - media files (`Media`): what the fake programs write and read, in place
//!   of video;
//! - the GPU add-on's pack (`Addon`): small files a test serves, in place
//!   of the real pack's downloads (`gpu::platform`);
//! - the speech model (`SpeechModel`): small files a test serves, in place
//!   of the real one's (`model::speech_model`).
//!
//! A few specs ask the real ffmpeg, where there is one (`real`).
//!
//! README.md beside this file says how a test uses them.

pub mod addon;
pub mod damage;
pub mod ffmpeg;
pub mod library;
pub mod media;
pub mod net;
pub mod nvidia_smi;
pub mod pipe;
pub mod real;
pub mod sites;
pub mod speech;
pub mod tools;
pub mod worker;
pub mod yt_dlp;

#[cfg(test)]
mod tests;

pub use addon::Addon;
pub use ffmpeg::Ffmpeg;
pub use library::{
    Disk, Library, PowerCut, Released, Stalled, at_version, back_to, damaged, format_of, newer, newer_only, old_column,
    said,
};
pub use media::Media;
pub use net::{Net, Recorded, Reply, Request};
pub use nvidia_smi::NvidiaSmi;
pub use speech::SpeechModel;
pub use tools::Gate;
pub use worker::Worker;
pub use yt_dlp::YtDlp;

use std::path::{Path, PathBuf};

/// A fresh folder for a test, removed when it's dropped, even when the test
/// fails. Use it as the `Path` it derefs to.
pub struct TempDir(PathBuf);

impl TempDir {
    /// `vodscribe-<name>-…` in the system's temporary folder, unique to this
    /// process and call, so tests running at once don't share one.
    pub fn new(name: &str) -> Self {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("vodscribe-{name}-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        TempDir(dir)
    }
}

impl std::ops::Deref for TempDir {
    type Target = Path;
    fn deref(&self) -> &Path {
        &self.0
    }
}

impl AsRef<Path> for TempDir {
    fn as_ref(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A file of the user's, outside any library, that nothing the app writes
/// may change: a library brought from elsewhere can hold links to it.
pub struct Theirs(TempDir);

impl Theirs {
    const HOLDS: &'static [u8] = b"a file of the user's";

    pub fn new() -> Self {
        let dir = TempDir::new("theirs");
        std::fs::write(dir.join("notes.txt"), Self::HOLDS).unwrap();
        Theirs(dir)
    }

    /// Puts a link to it at `at`. False where the system doesn't let this
    /// user make links (Windows, but for an administrator or in developer
    /// mode), for the test to end there.
    #[must_use]
    pub fn linked_at(&self, at: &Path) -> bool {
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(self.0.join("notes.txt"), at).unwrap();
        #[cfg(windows)]
        if let Err(e) = std::os::windows::fs::symlink_file(self.0.join("notes.txt"), at) {
            const ERROR_PRIVILEGE_NOT_HELD: i32 = 1314;
            assert_eq!(e.raw_os_error(), Some(ERROR_PRIVILEGE_NOT_HELD), "{e}");
            real::skipped("this user can't make links");
            return false;
        }
        true
    }

    /// Puts a hard link to it at `at`, which any user can make.
    pub fn hard_linked_at(&self, at: &Path) {
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::hard_link(self.0.join("notes.txt"), at).unwrap();
    }

    /// Fails the test if it was written to.
    #[track_caller]
    pub fn untouched(&self) {
        let now = std::fs::read(self.0.join("notes.txt")).unwrap();
        assert!(now == Self::HOLDS, "a file outside the library was written through a link");
    }
}

impl Default for Theirs {
    fn default() -> Self {
        Self::new()
    }
}

/// How long a test waits for what is to happen before it says it never did
/// (`eventually`, `Gate::reached`, a channel's `recv_timeout`). Only a test
/// that fails waits this long. Every job of the app goes through files, and a
/// disk can stop answering for tens of seconds: with the runner's kept busy
/// by others, a new file of four bytes took 25 to write, and what the tests
/// at that moment waited for came after it.
pub const WAIT: std::time::Duration = std::time::Duration::from_secs(60);

/// Waits for `done` (up to `WAIT`), checking it every few milliseconds;
/// panics with `what` if it never is. For what a test can only see happen
/// (a queue's job ending); never a wait for time to pass.
pub fn eventually(what: &str, mut done: impl FnMut() -> bool) {
    let until = std::time::Instant::now() + WAIT;
    while !done() {
        assert!(std::time::Instant::now() < until, "never happened: {what}");
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
}
