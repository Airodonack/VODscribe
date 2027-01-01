//! A removed VOD's files go through the trash, a folder of the library's
//! own (`Paths::trash`): each is renamed into `trash/<vod id>/` (`take`),
//! which is quick however big it is, so the library is held only for that,
//! then deleted from there (`empty`) with the library let go of.
//!
//! Killed at any step, nothing is left behind for good: a file still in its
//! place is still its VOD's, whose row is there till they have all moved
//! (vods.rs `erase_source`), so the next start erases it again; one in the
//! trash is nobody's, and the next start deletes it (`empty_left`).
//!
//! Where a file can't be renamed there (its folder is on another disk, or
//! the trash can't be made or is a link), it's deleted in its place, as it
//! was before there was a trash. Only files are moved, each one named by the
//! caller, never a folder: what else is in it may be the user's.

use std::path::{Path, PathBuf};

use crate::Paths;
use crate::cache::real_folder;

/// Moves `files`, VOD `vod_id`'s, into the trash, or deletes those that
/// can't be moved; one that isn't there, or is a folder, is passed over.
/// Returns those it could neither move nor delete (open in another app, on
/// Windows): they're where they were, for the caller to try again.
pub fn take(paths: &Paths, vod_id: i64, files: &[PathBuf]) -> Vec<PathBuf> {
    let is_file = |path: &Path| std::fs::symlink_metadata(path).is_ok_and(|m| !m.is_dir());
    let folder = files.iter().any(|file| is_file(file)).then(|| made(paths, vod_id)).flatten();
    // Each under a number of its own: two of a VOD's files may have one
    // name, and an erasure stopped before may have left some there.
    let mut free = 0_i64..;
    let mut left = Vec::new();
    for file in files.iter().filter(|file| is_file(file)) {
        let moved = folder.as_ref().is_some_and(|folder| {
            let mut names = free.by_ref().map(|n| folder.join(n.to_string()));
            let to = names.find(|to| std::fs::symlink_metadata(to).is_err());
            to.is_some_and(|to| std::fs::rename(file, to).is_ok())
        });
        if !moved && std::fs::remove_file(file).is_err() && is_file(file) {
            left.push(file.clone());
        }
    }
    left
}

/// VOD `vod_id`'s folder in the trash, made if it isn't there; None if it
/// can't be, or if it or the trash is a link to a folder elsewhere (a
/// library brought from another computer may hold one).
fn made(paths: &Paths, vod_id: i64) -> Option<PathBuf> {
    let folder = paths.trashed(vod_id);
    for dir in [&paths.trash(), &folder] {
        // One there already is looked at next.
        let _ = std::fs::create_dir(dir);
        if !real_folder(dir) {
            return None;
        }
    }
    Some(folder)
}

/// Deletes what `take` moved of VOD `vod_id`. What can't be deleted yet
/// stays, for the next start (`empty_left`).
pub fn empty(paths: &Paths, vod_id: i64) {
    let trash = paths.trash();
    if real_folder(&trash) {
        delete(&paths.trashed(vod_id));
        // With nothing else in it.
        let _ = std::fs::remove_dir(trash);
    }
}

/// At start: deletes what a quit or a crash left in the trash. Only from
/// folders named as `take` names them, for a VOD's id.
pub fn empty_left(paths: &Paths) {
    let trash = paths.trash();
    if !real_folder(&trash) {
        return;
    }
    for entry in std::fs::read_dir(&trash).into_iter().flatten().flatten() {
        if let Some(vod_id) = numbered(&entry.file_name()) {
            delete(&paths.trashed(vod_id));
        }
    }
    let _ = std::fs::remove_dir(trash);
}

/// The number `name` is, written as `take` writes one.
fn numbered(name: &std::ffi::OsStr) -> Option<i64> {
    let name = name.to_str()?;
    name.parse().ok().filter(|n: &i64| *n >= 0 && n.to_string() == name)
}

/// Deletes the files `take` put in `folder`, and the folder if that leaves
/// it empty: not through a link, nor anything with another name.
fn delete(folder: &Path) {
    if !real_folder(folder) {
        return;
    }
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        if numbered(&entry.file_name()).is_some()
            && let Err(e) = std::fs::remove_file(entry.path())
        {
            eprintln!("{}: not deleted yet: {e}", crate::tools::shown(entry.path()));
        }
    }
    let _ = std::fs::remove_dir(folder);
}

#[cfg(test)]
mod tests;
