//! The real ffmpeg and ffprobe on PATH, for the specs that hold what the app
//! asks of them, or a fake, against them. A computer without them skips
//! those specs. CI has them and sets VODSCRIBE_TESTS_NEED_ALL, under which a
//! skip is a failure: cargo counts a skipped spec as passed.

use std::path::PathBuf;

/// ffmpeg, or None for the spec to end there, skipped.
#[track_caller]
pub fn ffmpeg() -> Option<PathBuf> {
    program("ffmpeg")
}

/// ffprobe, as `ffmpeg`.
#[track_caller]
pub fn ffprobe() -> Option<PathBuf> {
    program("ffprobe")
}

#[track_caller]
fn program(name: &str) -> Option<PathBuf> {
    let found = which::which(name).ok();
    if found.is_none() {
        skipped(&format!("no {name} on PATH"));
    }
    found
}

/// Says why a spec, or a part of one, checks nothing here; fails it where
/// VODSCRIBE_TESTS_NEED_ALL is set.
#[track_caller]
pub fn skipped(why: &str) {
    assert!(std::env::var_os("VODSCRIBE_TESTS_NEED_ALL").is_none(), "{why}, and VODSCRIBE_TESTS_NEED_ALL is set");
    eprintln!("skipped: {why}");
}
