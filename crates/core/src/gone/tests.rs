//! The specs of a file that isn't where it was (gone.rs): when it's surely
//! gone, and when it may only be away. Each test is named for what it says
//! the app does and cites where that's said.

use std::fs;

use super::*;
use crate::testkit::TempDir;

/// A library's folder, and `name` in a folder outside it: a file the user has
/// on this computer.
fn library_and_file(name: &str) -> (TempDir, Paths, PathBuf) {
    let dir = TempDir::new("gone");
    let paths = Paths::new(dir.join("data"));
    fs::create_dir_all(paths.shared().clips()).unwrap();
    let file = dir.join("Videos").join(name);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, "a video").unwrap();
    (dir, paths, file)
}

/// The disk `folder` is on away, the folder it's mounted on left, empty. That
/// one is another to `Folder`, as on a computer: Windows goes by when a folder
/// was made, and two made within a tick of its clock are as one.
fn unmounted(folder: &Path) {
    let disk = super::folder(folder);
    fs::rename(folder, folder.with_file_name("the disk")).unwrap();
    fs::create_dir(folder).unwrap();
    while super::folder(folder) == disk {
        fs::remove_dir(folder).unwrap();
        fs::create_dir(folder).unwrap();
    }
}

/// gone.rs `is_gone`: "It is if it was seen in this very folder since the app
/// started", the user's own or the library's; seen by an ask before
/// ("one that's there is noted").
#[test]
fn a_file_seen_here_and_deleted_since_is_gone() {
    let (_dir, paths, file) = library_and_file("Day 3.mp4");
    let clip = paths.clip_file(5, "mp4");
    fs::write(&clip, "a clip").unwrap();
    for file in [&file, &clip] {
        assert!(!is_gone(&paths, file), "{file:?} is there");
        fs::remove_file(file).unwrap();
        assert!(is_gone(&paths, file), "{file:?} was deleted");
    }
}

/// gone.rs `Folder`: "a disk mounted on it, or taken from it, makes it
/// another": a file seen there before isn't gone with its disk.
#[test]
fn a_file_seen_on_a_disk_that_is_away_is_not_gone() {
    let (_dir, paths, file) = library_and_file("Day 3.mp4");
    let clip = paths.clip_file(5, "mp4");
    fs::write(&clip, "a clip").unwrap();
    for file in [&file, &clip] {
        note(file);
        unmounted(file.parent().unwrap());
        assert!(!is_gone(&paths, file), "{file:?}'s disk is away");
        fs::remove_dir(file.parent().unwrap()).unwrap();
        assert!(!is_gone(&paths, file), "{file:?}'s disk is away, its folder with it");
    }
}

/// gone.rs `is_gone`, a file not seen since the app started: "only one of the
/// user's own is, and only with another file beside it: an empty folder may
/// be where a disk that's away is mounted"; "Hidden files don't count".
#[test]
fn a_users_file_never_seen_is_gone_only_from_a_folder_with_others() {
    let (_dir, paths, file) = library_and_file("Day 3.mp4");
    fs::remove_file(&file).unwrap();
    assert!(!is_gone(&paths, &file), "its folder is empty");
    fs::write(file.with_file_name(".not-mounted"), "").unwrap();
    assert!(!is_gone(&paths, &file), "its folder holds a hidden file");
    fs::write(file.with_file_name("Day 4.mp4"), "another").unwrap();
    assert!(is_gone(&paths, &file), "another file is there");
}

/// gone.rs `is_gone`: "One of the library's own never seen may not have come
/// with it, whatever is beside it."
#[test]
fn a_file_of_the_librarys_own_never_seen_is_not_gone() {
    let (_dir, paths, _) = library_and_file("Day 3.mp4");
    fs::write(paths.clip_file(6, "mp4"), "a clip made since").unwrap();
    assert!(!is_gone(&paths, &paths.clip_file(5, "mp4")));
}

/// A link is there, whatever became of its file (gone.rs `is_gone`); nor is a
/// file gone whose folder can't be looked in: "it can't be told".
#[cfg(unix)]
#[test]
fn a_link_to_a_file_away_and_a_folder_that_cannot_be_read_are_not_gone() {
    use std::os::unix::fs::PermissionsExt;
    let (dir, paths, file) = library_and_file("Day 3.mp4");
    let link = file.with_file_name("Day 4.mp4");
    std::os::unix::fs::symlink(dir.join("away").join("Day 4.mp4"), &link).unwrap();
    assert!(!is_gone(&paths, &link), "a link to a disk that's away");
    let folder = file.parent().unwrap();
    let mode = |m| fs::set_permissions(folder, fs::Permissions::from_mode(m)).unwrap();
    note(&file);
    mode(0o000);
    let gone = is_gone(&paths, &file);
    mode(0o755);
    assert!(!gone, "a folder that can't be looked in");
}
