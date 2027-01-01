use super::*;

/// On Windows a file another program has open can't be deleted: it goes
/// once that program lets go (files.rs: "Deleting files the app made ...
/// where Windows won't while something has them open: those go later";
/// `delete_file`: "Deletes `path` now, or once nothing has it open").
#[cfg(windows)]
#[test]
fn a_file_in_use_goes_once_let_go() {
    use std::os::windows::fs::OpenOptionsExt;
    let path = std::env::temp_dir().join(format!("vodscribe-in-use-{}.mp4", std::process::id()));
    std::fs::write(&path, b"video").unwrap();
    // Shared for reading only, as ffmpeg opens what it reads.
    let reader = std::fs::OpenOptions::new().read(true).share_mode(1).open(&path).unwrap();
    delete_file(&path);
    assert!(path.exists(), "still open");
    delete_leftovers();
    assert!(path.exists(), "still open");
    drop(reader);
    delete_leftovers();
    assert!(!path.exists(), "gone once let go");
}

/// A folder of the test's own, with the file `name` in it holding `text`.
fn made(dir: &vodscribe_core::testkit::TempDir, name: &str, text: &str) -> PathBuf {
    let path = dir.join(name);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, text).unwrap();
    path
}

/// A file that can be deleted goes at once, and one already gone is no
/// matter; neither is left to delete later (`delete_file`: "Deletes `path`
/// now, or once nothing has it open").
#[test]
fn a_file_that_can_be_deleted_goes_at_once_and_is_not_left_to_delete() {
    let dir = vodscribe_core::testkit::TempDir::new("files-now");
    let file = made(&dir, "clip.mp4", "clip");
    delete_file(&file);
    assert!(!file.exists(), "kept");
    delete_file(&file);
    #[cfg(unix)]
    assert!(!left_to_delete().contains(&file), "listed to delete later");
}

/// A file left to delete is listed in the store as it's added, and the store
/// goes once the list is empty: what's left at quit is what the next start
/// tries again (`Leftovers`: "kept in `store` ... as the list changes";
/// `Leftovers::save`: "removed once it's empty"). The store is written under
/// a name of its own first, so none is left beside it.
#[cfg(unix)]
#[test]
fn the_list_of_files_left_is_kept_as_it_changes_and_goes_when_empty() {
    let dir = vodscribe_core::testkit::TempDir::new("files-store");
    let paths = vodscribe_core::Paths::new(dir.to_path_buf());
    let store = paths.leftovers();
    let (a, b) = (made(&dir, "clips/a.mp4", "a"), made(&dir, "clips/b.mp4", "b"));
    let mut left = Leftovers::default();
    left.keep_in(&paths);
    assert!(!store.exists(), "a store of nothing");
    left.add(&a);
    left.add(&b);
    let kept = std::fs::read_to_string(&store).unwrap();
    assert!(kept.contains("a.mp4") && kept.contains("b.mp4"), "{kept}");
    assert!(!store.with_extension("json.part").exists(), "the half written one is left");
    left.writing(&a);
    let kept = std::fs::read_to_string(&store).unwrap();
    assert!(!kept.contains("a.mp4") && kept.contains("b.mp4"), "{kept}");
    left.writing(&b);
    assert!(!store.exists(), "kept with nothing in it");
    assert!(left.listed().is_empty());
}

/// What's left to delete is still what the app was deleting once the library
/// has moved: a clip's file and a name it was handed out by go at the next
/// start, wherever the library is by then, and a file made since under the
/// name of one of them stays (`Leftovers::keep_in`: "By its name alone: the
/// library may have moved since").
#[test]
fn what_was_left_to_delete_goes_though_the_library_moved() {
    let dir = vodscribe_core::testkit::TempDir::new("files-moved");
    let was = vodscribe_core::Paths::new(dir.join("was"));
    let names = ["clips/5.mp4", "clips/5/Day 3 clip.mp4", "clips/6.mp4"];
    let mut running = Leftovers::default();
    for name in names {
        made(&dir, &format!("was/{name}"), "a clip deleted");
    }
    running.keep_in(&was);
    for name in names {
        running.add(&was.local.join(name));
    }
    let now = vodscribe_core::Paths::new(dir.join("now"));
    std::fs::rename(dir.join("was"), dir.join("now")).unwrap();
    let since = made(&dir, "now/clips/6.mp4", "a clip made since");
    let mut next = Leftovers::default();
    next.keep_in(&now);
    for name in &names[..2] {
        assert!(!now.local.join(name).exists(), "{name} is still there");
    }
    assert!(since.is_file(), "deleted, though it's another file");
    assert!(!now.leftovers().exists(), "still listed");
}

/// A link where the list is written first (a library brought from elsewhere
/// can hold one) is taken away, never written through (core fresh.rs,
/// `write`: "in place of what's there").
#[test]
fn a_link_where_the_list_of_files_left_is_written_is_not_written_through() {
    let dir = vodscribe_core::testkit::TempDir::new("files-store-link");
    let paths = vodscribe_core::Paths::new(dir.to_path_buf());
    let theirs = vodscribe_core::testkit::Theirs::new();
    if !theirs.linked_at(&paths.leftovers().with_extension("json.part")) {
        return;
    }
    let mut left = Leftovers::default();
    left.keep_in(&paths);
    left.add(&made(&dir, "clips/a.mp4", "a"));
    theirs.untouched();
    assert!(std::fs::read_to_string(paths.leftovers()).unwrap().contains("a.mp4"));
    assert!(!paths.leftovers().is_symlink());
}

/// A file written anew at its path isn't left to delete (`writing`: "`path`
/// is being written anew: it isn't left to delete"), and one that wasn't
/// listed is no matter.
#[cfg(unix)]
#[test]
fn a_file_written_anew_is_no_longer_left_to_delete() {
    let dir = vodscribe_core::testkit::TempDir::new("files-anew");
    let (stuck, other) = (made(&dir, "clips/5.mp4", "clip"), made(&dir, "clips/6.mp4", "clip"));
    let mut left = Leftovers::default();
    left.add(&stuck);
    left.add(&other);
    left.writing(&dir.join("clips/7.mp4"));
    assert_eq!(left.listed(), [stuck.clone(), other.clone()], "one never listed changed the list");
    left.writing(&stuck);
    assert_eq!(left.listed(), [other], "still listed");
    left.retry();
    assert!(stuck.is_file(), "deleted, though written anew");
}

/// A file listed is deleted only while it's the file listed: "one changed or
/// replaced since is another file, not this one, and stays"; one gone is
/// dropped from the list (`Leftover`'s doc).
#[cfg(unix)]
#[test]
fn a_file_changed_since_it_was_listed_is_another_file_and_stays() {
    let dir = vodscribe_core::testkit::TempDir::new("files-changed");
    let (stuck, changed, gone) =
        (made(&dir, "clips/5.mp4", "clip"), made(&dir, "clips/6.mp4", "clip"), made(&dir, "clips/7.mp4", "clip"));
    let mut left = Leftovers::default();
    for file in [&stuck, &changed, &gone] {
        left.add(file);
    }
    std::fs::write(&changed, "a clip made since").unwrap();
    std::fs::remove_file(&gone).unwrap();
    left.retry();
    assert!(!stuck.exists(), "the file listed was kept");
    assert_eq!(std::fs::read_to_string(&changed).unwrap(), "a clip made since", "another file deleted");
    assert!(left.listed().is_empty(), "still listed: {:?}", left.listed());
}

/// A file listed again is the file as it is then: one changed in between is
/// the one deleted (`Leftover`: "as it was then"; `Leftovers::add`).
#[cfg(unix)]
#[test]
fn a_file_listed_again_is_taken_as_it_is_then() {
    let dir = vodscribe_core::testkit::TempDir::new("files-again");
    let file = made(&dir, "clips/5.mp4", "clip");
    let mut left = Leftovers::default();
    left.add(&file);
    std::fs::write(&file, "a clip made since").unwrap();
    left.add(&file);
    assert_eq!(left.listed(), std::slice::from_ref(&file), "listed twice");
    left.retry();
    assert!(!file.exists(), "kept");
}

/// A file that still can't be deleted stays listed through each try, and goes
/// once it can be (`Leftovers::retry`: "keeps those that still can't be").
#[cfg(unix)]
#[test]
fn a_file_that_still_cannot_be_deleted_stays_listed_until_it_can() {
    let dir = vodscribe_core::testkit::TempDir::new("files-held");
    let file = made(&dir, "clips/5.mp4", "clip");
    let mut left = Leftovers::default();
    left.add(&file);
    held(&dir.join("clips"), || {
        left.retry();
        left.retry();
        assert!(file.is_file(), "deleted from a folder that can't be written to");
        assert_eq!(left.listed(), std::slice::from_ref(&file), "let go of while still held");
    });
    left.retry();
    assert!(!file.exists(), "kept once it could go");
    assert!(left.listed().is_empty());
}

/// A folder that can't be written to holds its files, as Windows holds one
/// open: `f` runs with `folder` so, and it's let go after.
#[cfg(unix)]
fn held<T>(folder: &Path, f: impl FnOnce() -> T) -> T {
    use std::os::unix::fs::PermissionsExt;
    let mode = |m| std::fs::set_permissions(folder, std::fs::Permissions::from_mode(m)).unwrap();
    mode(0o555);
    let result = f();
    mode(0o755);
    result
}

/// A file that can't be deleted when it's to go is left to delete later, and
/// goes once it can (`delete_file`: "Deletes `path` now, or once nothing has
/// it open"; `delete_leftovers`: "Deletes what couldn't be deleted before, if
/// it can be now").
#[cfg(unix)]
#[test]
fn a_file_that_could_not_be_deleted_goes_once_it_can() {
    let dir = vodscribe_core::testkit::TempDir::new("files-later");
    let file = made(&dir, "clips/5.mp4", "clip");
    held(&dir.join("clips"), || {
        delete_file(&file);
        assert!(file.is_file(), "deleted from a folder that can't be written to");
        assert!(left_to_delete().contains(&file), "not left to delete later");
    });
    delete_leftovers();
    assert!(!file.exists(), "kept once it could go");
    assert!(!left_to_delete().contains(&file), "still listed");
}

/// A file that was left to delete, written anew at its path, isn't deleted
/// when the app tries again (`writing`: "if an earlier file there was left to
/// delete later (and has gone since), the new one isn't").
#[cfg(unix)]
#[test]
fn a_path_about_to_be_written_is_no_longer_left_to_delete() {
    let dir = vodscribe_core::testkit::TempDir::new("files-writing");
    let file = made(&dir, "clips/5.mp4", "clip");
    held(&dir.join("clips"), || {
        delete_file(&file);
        assert!(left_to_delete().contains(&file), "not left to delete later");
        writing(&file);
    });
    assert!(!left_to_delete().contains(&file), "still listed after being written anew");
    delete_leftovers();
    assert!(file.is_file(), "the file written anew was deleted");
}

/// The list of files left to delete stays one a version before 0.7.4 can
/// read while a clip's file is being replaced: it reads the whole of it or
/// none, and would then write over it (`Replaced`: "one entry it can't read
/// loses it the list"). Nor does it name the file being replaced, which such
/// a version would delete whatever the library says.
#[test]
fn an_older_version_can_read_the_files_left_to_delete_while_one_is_replaced() {
    let dir = vodscribe_core::testkit::TempDir::new("files-older");
    let paths = vodscribe_core::Paths::new(dir.to_path_buf());
    let stuck = made(&dir, "clips/4.mp4", "a clip deleted");
    let file = made(&dir, "clips/5-1.mp4", "clip");
    let mut running = Leftovers::default();
    running.keep_in(&paths);
    running.add(&stuck);
    running.replacing(5, &file, &made(&dir, "clips/5-2.mp4", "clip made again"), true);
    // As 0.7.3 reads it.
    let read = serde_json::from_slice::<Vec<Leftover>>(&std::fs::read(paths.leftovers()).unwrap());
    let read: Vec<PathBuf> = read.expect("an older version can't read it").into_iter().map(|l| l.path).collect();
    assert_eq!(read, [stuck]);
}

/// A file listed as being replaced is read back at the next start as it was,
/// and not deleted before the library is asked; its list goes once it's
/// empty (`Replaced`: "One still listed at start is where the app was killed
/// in between"; `write_list`: "removed once it's empty").
#[test]
fn a_file_being_replaced_is_read_back_as_it_was() {
    let dir = vodscribe_core::testkit::TempDir::new("files-replaced");
    let paths = vodscribe_core::Paths::new(dir.to_path_buf());
    let file = made(&dir, "clips/5-1.mp4", "clip");
    let mut running = Leftovers::default();
    running.keep_in(&paths);
    running.replacing(5, &file, &made(&dir, "clips/5-2.mp4", "clip made again"), true);
    let mut next = Leftovers::default();
    next.keep_in(&paths);
    assert!(file.is_file(), "deleted before the library was asked");
    assert_eq!((next.replaced.len(), &next.replaced), (1, &running.replaced));
    next.no_longer_replacing(&file);
    assert!(!paths.replaced().exists(), "still listed");
}

/// A list of files left to delete that has one being replaced among them, as
/// builds before those had a file of their own wrote it, is read whole, and
/// written as two from then on, though the app was killed between the two
/// (`Kept`; `Leftovers::save`: "in its own before it leaves that one").
#[test]
fn a_list_with_both_kinds_is_read_whole_and_written_as_two() {
    let dir = vodscribe_core::testkit::TempDir::new("files-both");
    let paths = vodscribe_core::Paths::new(dir.to_path_buf());
    let (since, file) = (made(&dir, "clips/4.mp4", "a clip made since"), made(&dir, "clips/5-1.mp4", "clip"));
    let by = Leftover::of(&made(&dir, "clips/5-2.mp4", "clip made again"));
    let replaced = Replaced { clip: 5, names: true, file: Leftover::of(&file).unwrap(), by, undo: None };
    let left = Leftover { path: since, size: 4, modified: None };
    let both = serde_json::json!([left, replaced]);
    std::fs::write(paths.leftovers(), serde_json::to_vec(&both).unwrap()).unwrap();
    // Killed once its own file was written, the other not yet.
    std::fs::write(paths.replaced(), serde_json::to_vec(&[&replaced]).unwrap()).unwrap();
    let mut next = Leftovers::default();
    next.keep_in(&paths);
    assert_eq!(next.replaced, [replaced]);
    // The one left to delete is another file since: tried, and off its list.
    assert!(!paths.leftovers().exists(), "still in the list an older version reads");
    assert!(paths.replaced().is_file(), "the one being replaced is no longer listed");
    assert!(file.is_file(), "deleted before the library was asked");
}

/// An entry of the list this version can't read (a newer one's, after going
/// back to this) loses it that one alone: the file another names goes, and
/// what the one that can't be read names stays, whatever it is (files.rs
/// `read_list`: "each read on its own").
#[test]
fn an_entry_that_cannot_be_read_loses_the_list_that_one_alone() {
    let dir = vodscribe_core::testkit::TempDir::new("files-newer");
    let paths = vodscribe_core::Paths::new(dir.to_path_buf());
    let (left, other) = (made(&dir, "clips/4.mp4", "a clip deleted"), made(&dir, "clips/6.mp4", "a clip"));
    let replaced = made(&dir, "clips/5-1.mp4", "clip");
    let by = Leftover::of(&made(&dir, "clips/5-2.mp4", "clip made again"));
    let replaced = Replaced { clip: 5, names: true, file: Leftover::of(&replaced).unwrap(), by, undo: None };
    let newer = serde_json::json!({ "gone": other });
    let list = serde_json::json!([newer, Leftover::of(&left).unwrap()]);
    std::fs::write(paths.leftovers(), serde_json::to_vec(&list).unwrap()).unwrap();
    std::fs::write(paths.replaced(), serde_json::to_vec(&serde_json::json!([newer, replaced])).unwrap()).unwrap();
    let mut next = Leftovers::default();
    next.keep_in(&paths);
    assert!(!left.exists(), "a file left to delete is no longer listed");
    assert!(other.is_file(), "a file no entry this version reads names was deleted");
    assert_eq!(next.replaced, [replaced]);
}
