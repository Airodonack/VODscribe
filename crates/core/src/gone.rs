//! Whether a file that isn't where it was is gone: deleted or moved outside
//! the app. The user's work is let go of for one (a clip leaves its clip bar,
//! an edit renders black in its place), so a file is gone only when that's
//! sure. Not there while its folder is isn't enough: a disk that's away can
//! leave the folder it's mounted on, empty, and a library can be here without
//! its big folders (copied or restored without them, or roaming with a
//! Windows profile, which they don't).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use crate::Paths;

/// Which folder one is, besides its path: a disk mounted on it, or taken
/// from it, makes it another.
#[cfg(unix)]
type Folder = (u64, u64);
#[cfg(not(unix))]
type Folder = std::time::SystemTime;

/// The files seen since the app started, each with the folder it was in.
static SEEN: Mutex<BTreeMap<PathBuf, Folder>> = Mutex::new(BTreeMap::new());

#[cfg(unix)]
fn folder(dir: &Path) -> Option<Folder> {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata(dir).ok().filter(|m| m.is_dir()).map(|m| (m.dev(), m.ino()))
}

#[cfg(not(unix))]
fn folder(dir: &Path) -> Option<Folder> {
    std::fs::metadata(dir).ok().filter(|m| m.is_dir())?.created().ok()
}

/// Notes `file` as seen, if it's there: gone from the same folder later, it
/// was deleted or moved (`is_gone`).
pub fn note(file: &Path) {
    if std::fs::symlink_metadata(file).is_ok()
        && let Some(dir) = file.parent()
        && let Some(folder) = folder(dir)
    {
        SEEN.lock().unwrap().insert(file.to_path_buf(), folder);
    }
}

/// Whether `file`, which a row of the library laid out by `paths` names, is
/// surely gone; one that's there is noted (`note`). It is if it was seen in
/// this very folder since the app started. Otherwise only one of the user's
/// own is, and only with another file beside it: an empty folder may be where
/// a disk that's away is mounted. One of the library's own never seen may
/// not have come with it, whatever is beside it. Hidden files don't count,
/// as systems leave them, and some mark such a folder with one.
pub fn is_gone(paths: &Paths, file: &Path) -> bool {
    match std::fs::symlink_metadata(file) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        // It can't be told.
        Err(_) => return false,
        // (A link is there, whatever became of its file.)
        Ok(_) => {
            note(file);
            return false;
        }
    }
    let Some(dir) = file.parent() else { return false };
    let Some(now) = folder(dir) else { return false };
    let seen = SEEN.lock().unwrap().get(file).is_some_and(|then| *then == now);
    seen || !crate::library::named_inside(file, &paths.local) && has_files(dir)
}

/// Whether folder `dir` can be read and holds anything not hidden.
pub fn has_files(dir: &Path) -> bool {
    let hidden = |e: &std::fs::DirEntry| e.file_name().to_string_lossy().starts_with('.');
    std::fs::read_dir(dir).is_ok_and(|entries| entries.flatten().any(|e| !hidden(&e)))
}

/// Forgets the files seen in `dir`, as an app started on it again hasn't
/// seen them (`note`). By its real path too, which a file added is kept by:
/// the system's temporary folder can be named by a link (macOS) or a short
/// name (Windows).
#[cfg(any(test, feature = "testkit"))]
pub fn forget(dir: &Path) {
    let real = dunce::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    SEEN.lock().unwrap().retain(|file, _| !file.starts_with(dir) && !file.starts_with(&real));
}

#[cfg(test)]
mod tests;
