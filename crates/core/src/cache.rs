//! What can be fetched again is in one folder, `Paths::cache`. Until 0.7.5
//! it was in several, some beside the library itself: emote images and
//! their lists in `emotes/`, the filter of published annotations beside
//! them, what the webview plays beside the settings. None of it is moved:
//! it's fetched again where it goes now, and the old copies are deleted
//! (`remove_old`).

use std::path::Path;

use crate::Paths;

/// Deletes the copies of what's in `Paths::cache` now that versions before
/// 0.7.5 left where they kept them. Only files by the very names the app
/// gave them, in folders that aren't links; a folder goes only if that
/// leaves it empty, so a file the user put there stays, and so does its
/// folder. One that can't be deleted now is tried again at the next start,
/// as a version from before opened on this library makes them again.
pub fn remove_old(paths: &Paths) {
    let ([lists, images], files) = paths.before_cache();
    if real_folder(&images) {
        if real_folder(&lists) {
            remove_named(&lists, crate::word_emotes::is_ours);
            let _ = std::fs::remove_dir(&lists);
        }
        remove_named(&images, crate::emotes::is_ours);
        let _ = std::fs::remove_dir(&images);
    }
    for file in files {
        let _ = std::fs::remove_file(file);
    }
}

/// Deletes the files in `dir` whose names are `ours`.
fn remove_named(dir: &Path, ours: impl Fn(&str) -> bool) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        if entry.file_name().to_str().is_some_and(&ours) && entry.file_type().is_ok_and(|t| t.is_file()) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// Whether there's a folder at `path` itself, not a link to one elsewhere.
pub(crate) fn real_folder(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.is_dir())
}

#[cfg(test)]
mod tests;
