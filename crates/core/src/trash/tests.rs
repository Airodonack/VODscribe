//! The specs of `trash.rs`: a removed VOD's files are moved out of the way
//! in one step each, then deleted; where they can't be moved, deleted in
//! place; and what a crash between two steps leaves goes at the next start.

use super::*;
use crate::TempDir;

fn library(name: &str) -> (TempDir, Paths) {
    let dir = TempDir::new(name);
    let paths = Paths::new(dir.join("data"));
    paths.ensure().unwrap();
    (dir, paths)
}

fn write(path: PathBuf, text: &str) -> PathBuf {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, text).unwrap();
    path
}

/// What the files in `folder` hold.
fn held(folder: &Path) -> Vec<String> {
    let entries = std::fs::read_dir(folder).into_iter().flatten().flatten();
    let mut held: Vec<String> = entries.map(|e| std::fs::read_to_string(e.path()).unwrap()).collect();
    held.sort();
    held
}

/// A VOD's files leave their places for the trash and are whole there till
/// it's emptied (trash.rs's module doc: "each is renamed into
/// `trash/<vod id>/` …, then deleted from there"), two of one name too, and
/// those an erasure stopped before left there stay (`take`: "Each under a
/// number of its own"). Nothing of the trash is left after.
#[test]
fn a_vods_files_are_moved_to_the_trash_then_deleted_from_there() {
    let (_dir, paths) = library("trash");
    let files = [
        write(paths.root.join("media/7.mp4"), "video"),
        write(paths.root.join("media/received/7.mp4"), "received"),
        paths.root.join("media/7.webm"),
    ];
    let other = write(paths.root.join("media/70.mp4"), "another's");
    let before = write(paths.trashed(7).join("0"), "from before");

    assert!(take(&paths, 7, &files).is_empty());
    assert!(files.iter().all(|f| !f.exists()), "still in their places");
    assert_eq!(held(&paths.trashed(7)), ["from before", "received", "video"]);
    assert_eq!(std::fs::read_to_string(before).unwrap(), "from before", "written over");

    empty(&paths, 7);
    assert!(!paths.trash().exists(), "the trash is left");
    assert_eq!(std::fs::read_to_string(other).unwrap(), "another's");
}

/// Emptying one VOD's leaves another's, still being moved there.
#[test]
fn emptying_one_vods_leaves_anothers() {
    let (_dir, paths) = library("trash-two");
    for id in [7, 8] {
        let file = write(paths.root.join(format!("media/{id}.mp4")), "video");
        take(&paths, id, &[file]);
    }
    empty(&paths, 7);
    assert!(!paths.trashed(7).exists());
    assert_eq!(held(&paths.trashed(8)), ["video"]);
}

/// "Only files are moved …, never a folder: what else is in it may be the
/// user's" (trash.rs's module doc): one named as a VOD's file stays, and
/// isn't told as left. Nothing to move makes no trash.
#[test]
fn a_folder_is_never_moved() {
    let (_dir, paths) = library("trash-folder");
    let theirs = write(paths.root.join("media/7.mp4/holiday.jpg"), "theirs");
    assert!(take(&paths, 7, &[paths.root.join("media/7.mp4")]).is_empty());
    assert_eq!(std::fs::read_to_string(theirs).unwrap(), "theirs");
    assert!(!paths.trash().exists());
}

/// Where the trash can't be made, a file is deleted in its place, "as it was
/// before there was a trash" (trash.rs's module doc).
#[test]
fn a_file_that_cannot_go_to_the_trash_is_deleted_in_its_place() {
    let (_dir, paths) = library("trash-refused");
    write(paths.trash(), "a file in its place");
    let file = write(paths.root.join("media/7.mp4"), "video");
    assert!(take(&paths, 7, std::slice::from_ref(&file)).is_empty());
    assert!(!file.exists());
    empty(&paths, 7);
    empty_left(&paths);
    assert_eq!(std::fs::read_to_string(paths.trash()).unwrap(), "a file in its place");
}

/// What a quit or a crash left in the trash goes at the next start, whatever
/// VOD it was of; nothing else there does, by its name (`empty_left`:
/// "Only from folders named as `take` names them, for a VOD's id").
#[test]
fn the_next_start_deletes_what_was_left_in_the_trash() {
    let (_dir, paths) = library("trash-left");
    for name in ["7/0", "7/12", "31/0"] {
        write(paths.trash().join(name), "video");
    }
    empty_left(&paths);
    assert!(!paths.trash().exists());
    // Killed as its folder was made, before anything was moved there.
    std::fs::create_dir_all(paths.trashed(9)).unwrap();
    empty_left(&paths);
    assert!(!paths.trash().exists());

    let theirs = ["notes.txt", "mine/0", "007/0", "-7/0", "8/holiday.jpg", "8/more/0"];
    let theirs = theirs.map(|name| write(paths.trash().join(name), "theirs"));
    let ours = write(paths.trashed(8).join("0"), "video");
    empty_left(&paths);
    assert!(!ours.exists());
    assert!(theirs.iter().all(|file| file.is_file()), "a file the app didn't put there went");
}

/// Nothing is put in or deleted through a link, which a library brought
/// from elsewhere may hold (`made`, `delete`): the files are deleted in
/// their places.
#[cfg(unix)]
#[test]
fn nothing_goes_through_a_link() {
    let (dir, paths) = library("trash-link");
    let elsewhere = dir.join("elsewhere");
    let theirs = write(elsewhere.join("7/0"), "theirs");
    let check = |what: &str| {
        let file = write(paths.root.join("media/7.mp4"), "video");
        assert!(take(&paths, 7, std::slice::from_ref(&file)).is_empty());
        assert!(!file.exists(), "{what}: still in its place");
        empty(&paths, 7);
        empty_left(&paths);
        assert_eq!(held(&elsewhere.join("7")), ["theirs"], "{what}: reached through");
        assert!(theirs.is_file(), "{what}: deleted through");
    };
    std::os::unix::fs::symlink(&elsewhere, paths.trash()).unwrap();
    check("the trash a link");
    std::fs::remove_file(paths.trash()).unwrap();
    std::fs::create_dir(paths.trash()).unwrap();
    std::os::unix::fs::symlink(elsewhere.join("7"), paths.trashed(7)).unwrap();
    check("a VOD's folder in it a link");
}

/// A file that can be neither moved nor deleted is given back, where it was
/// (`take`: "Returns those it could neither move nor delete"), and goes the
/// next time it's tried.
#[cfg(unix)]
#[test]
fn a_file_that_can_be_neither_moved_nor_deleted_is_given_back() {
    use std::os::unix::fs::PermissionsExt;
    let (_dir, paths) = library("trash-stuck");
    let stuck = write(paths.root.join("media/7.mp4"), "video");
    let free = write(paths.root.join("work/7.m4a"), "audio");
    let media = stuck.parent().unwrap();
    let mode = |mode| std::fs::set_permissions(media, std::fs::Permissions::from_mode(mode)).unwrap();
    mode(0o500);
    let left = take(&paths, 7, &[stuck.clone(), free.clone()]);
    mode(0o700);
    assert_eq!(left, std::slice::from_ref(&stuck));
    assert!(stuck.is_file() && !free.exists());
    assert!(take(&paths, 7, &left).is_empty());
    assert!(!stuck.exists());
}
