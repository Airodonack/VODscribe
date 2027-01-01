//! The library file itself: a broken one set aside, and its log flushed.

use super::*;

/// What kept a library from opening is told apart by what can be done about
/// it (db.rs `whats_wrong`): only for a file that can't be read is a new
/// library the way out, not on a full disk, or while another program uses it.
#[test]
fn what_kept_a_library_from_opening_is_told_apart() {
    use rusqlite::ffi;
    let dir = crate::TempDir::new("whats-wrong");
    let paths = crate::Paths::new(dir.join("data"));
    paths.ensure().unwrap();
    let met = |e: anyhow::Error| whats_wrong(&e.context("open the library"), &paths);
    for (code, wrong) in [
        (ffi::SQLITE_CORRUPT, Wrong::Library),
        (ffi::SQLITE_NOTADB, Wrong::Library),
        // The disk failing, with room on it.
        (ffi::SQLITE_IOERR, Wrong::Library),
        (ffi::SQLITE_FULL, Wrong::Full),
        (ffi::SQLITE_BUSY, Wrong::Busy),
        (ffi::SQLITE_READONLY, Wrong::Other),
        // What it says of one it can't reach; never of a damaged one.
        (ffi::SQLITE_CANTOPEN, Wrong::Other),
    ] {
        assert_eq!(met(rusqlite::Error::SqliteFailure(ffi::Error::new(code), None).into()), wrong, "SQLite's {code}");
    }
    assert_eq!(met(std::io::Error::from(std::io::ErrorKind::StorageFull).into()), Wrong::Full);
    assert_eq!(met(std::io::Error::from(std::io::ErrorKind::PermissionDenied).into()), Wrong::Other);
    assert_eq!(std::fs::read_dir(&paths.root).unwrap().filter(|e| e.as_ref().unwrap().path().is_file()).count(), 0);
}

/// A library that's a link to a drive that's away, the folder it would be in
/// there or not, or that this user may not read, is well: no new one is
/// offered in its place (db.rs `Wrong::Other`: "the library itself being
/// well"), and none is made where the link leads.
#[cfg(unix)]
#[test]
fn a_library_that_cant_be_reached_is_not_said_to_be_damaged() {
    use std::os::unix::fs::PermissionsExt;
    for case in ["its drive away", "its drive away, the folder there", "not readable"] {
        let dir = crate::TempDir::new("unreached");
        let paths = crate::Paths::new(dir.join("data"));
        paths.ensure().unwrap();
        let there = dir.join("drive").join("library.sqlite");
        if case == "not readable" {
            drop(Db::open_in(&paths).unwrap());
            std::fs::set_permissions(paths.db(), std::fs::Permissions::from_mode(0o000)).unwrap();
        } else {
            std::os::unix::fs::symlink(&there, paths.db()).unwrap();
            if case.ends_with("there") {
                std::fs::create_dir(there.parent().unwrap()).unwrap();
            }
        }
        // As a start does (the app's lib.rs `open_at_start`).
        let refused = crate::newer::refused(&paths);
        let e = refused.err().or_else(|| Db::open_in(&paths).err()).unwrap_or_else(|| panic!("{case}: it opened"));
        assert_eq!(whats_wrong(&e, &paths), Wrong::Other, "{case}: {e:#}");
        assert!(!there.exists(), "{case}: a new one was made there");
        let named = format!("leads to {}, which isn't there", crate::tools::shown(&there));
        assert!(case == "not readable" || format!("{e:#}").contains(&named), "{case}: not named: {e:#}");
    }
}

#[test]
fn a_broken_library_is_set_aside_not_deleted() {
    let dir = crate::TempDir::new("set-aside");
    let paths = crate::Paths::new(dir.join("data"));
    paths.ensure().unwrap();
    let path = paths.db();
    std::fs::write(&path, b"not a database").unwrap();
    assert!(Db::open(&path).is_err());
    std::fs::write(dir.join("data/library.sqlite-wal"), b"wal").unwrap();
    std::fs::create_dir_all(paths.shared().media()).unwrap();
    std::fs::write(paths.source_video(1, "mp4"), b"video").unwrap();
    let aside = set_aside(&paths).unwrap();
    let name = aside.file_name().unwrap().to_string_lossy().into_owned();
    assert!(name.starts_with("library-broken-"), "{name}");
    // Laid out as a library, so moving its contents back restores it.
    let old = crate::Paths::new(&aside);
    assert_eq!(std::fs::read(old.db()).unwrap(), b"not a database");
    assert!(aside.join("library.sqlite-wal").exists(), "its WAL goes with it");
    assert_eq!(std::fs::read(old.source_video(1, "mp4")).unwrap(), b"video", "its kept video goes with it");
    assert!(!path.exists() && !paths.shared().media().exists());
    // A new library opens in its place; a second one set aside the same day gets -2.
    drop(Db::open(&path).unwrap());
    let again = set_aside(&paths).unwrap();
    assert!(again.to_string_lossy().ends_with(&format!("{name}-2")), "{}", again.display());
    assert_eq!(date_of(0), "1970-01-01");
    assert_eq!(date_of(1790632794), "2026-09-28");
}

/// Whenever the app is killed as it sets a library aside, the library's own
/// file is there for the next start, which then makes no new one among what's
/// left of it (db.rs `set_aside`: "Its file goes last").
#[test]
fn a_librarys_file_is_the_last_of_it_set_aside() {
    let dir = crate::TempDir::new("set-aside-killed");
    let paths = crate::Paths::new(dir.join("data"));
    paths.ensure().unwrap();
    std::fs::write(paths.db(), b"not a database").unwrap();
    std::fs::write(dir.join("data/library.sqlite-wal"), b"wal").unwrap();
    std::fs::create_dir_all(paths.shared().clips()).unwrap();
    std::fs::write(paths.clip_make(1, 1, "mp4"), b"a clip").unwrap();
    let rename = |from: &Path, to: &Path| {
        assert!(paths.db().is_file(), "gone with {} still there", from.display());
        std::fs::rename(from, to)
    };
    let aside = crate::Paths::new(set_aside_with(&paths, &rename, &in_use).unwrap());
    assert!(aside.db().is_file() && aside.clip_make(1, 1, "mp4").is_file() && !paths.db().exists());
}

/// A library whose file was never made (one of its folders a link, so it
/// wasn't opened) is set aside with the folders it has.
#[test]
fn a_library_without_its_file_is_set_aside_with_its_folders() {
    let dir = crate::TempDir::new("set-aside-no-file");
    let paths = crate::Paths::new(dir.join("data"));
    std::fs::create_dir_all(paths.shared().clips()).unwrap();
    std::fs::write(paths.clip_file(1, "mp4"), b"clip").unwrap();
    let aside = crate::Paths::new(set_aside(&paths).unwrap());
    assert_eq!(std::fs::read(aside.clip_file(1, "mp4")).unwrap(), b"clip");
    assert!(!paths.shared().clips().exists());
}

/// A move that fails and then can't all go back says what's left in the
/// set-aside folder, instead of asking to try again.
#[test]
fn a_library_partly_set_aside_says_what_is_left() {
    let dir = crate::TempDir::new("set-aside-stuck");
    let paths = crate::Paths::new(dir.join("data"));
    paths.ensure().unwrap();
    std::fs::write(paths.db(), b"not a database").unwrap();
    std::fs::create_dir_all(paths.shared().media()).unwrap();
    std::fs::write(paths.source_video(1, "mp4"), b"video").unwrap();
    // The thumbnails move, the downloads under way (the last) don't, and
    // the thumbnails can't go back.
    let (work, thumbs) = (paths.work(), paths.shared().thumbs());
    std::fs::create_dir_all(&thumbs).unwrap();
    let rename = |from: &Path, to: &Path| {
        if from == work || to == thumbs {
            return Err(std::io::Error::other("refused"));
        }
        std::fs::rename(from, to)
    };
    let failed = format!("{:#}", set_aside_with(&paths, &rename, &in_use).unwrap_err());
    assert!(failed.contains("couldn't be moved back") && failed.contains("thumbs"), "{failed}");
    assert!(!failed.contains("start a new library again"), "{failed}");
    let aside = dir.join("data").join(format!("library-broken-{}", date_of(now())));
    assert!(aside.join("thumbs").is_dir(), "the thumbnails are in the set-aside folder, as it says");
    assert_eq!(std::fs::read(paths.db()).unwrap(), b"not a database", "the rest is back");
    assert!(paths.source_video(1, "mp4").exists());
}

/// Split (Windows: Roaming and Local), what's stuck is in Local's
/// set-aside folder: the message names it by its whole path, not the
/// Roaming one, and doesn't send it "beside the library" (the database).
#[test]
fn a_library_partly_set_aside_in_two_folders_names_each_path() {
    let dir = crate::TempDir::new("set-aside-split-stuck");
    let paths = crate::Paths::split(dir.join("roaming"), dir.join("local"));
    paths.ensure().unwrap();
    std::fs::write(paths.db(), b"not a database").unwrap();
    let (work, thumbs) = (paths.work(), paths.shared().thumbs());
    std::fs::create_dir_all(&thumbs).unwrap();
    let rename = |from: &Path, to: &Path| {
        if from == work || to == thumbs {
            return Err(std::io::Error::other("refused"));
        }
        std::fs::rename(from, to)
    };
    let failed = format!("{:#}", set_aside_with(&paths, &rename, &in_use).unwrap_err());
    let name = format!("library-broken-{}", date_of(now()));
    let stuck = dir.join("local").join(&name).join("thumbs");
    assert!(stuck.is_dir());
    assert!(failed.contains(&crate::tools::shown(&stuck)), "{failed}");
    let roaming = crate::tools::shown(dir.join("roaming").join(&name));
    assert!(!failed.contains(&format!("{roaming} ")), "names the Roaming folder: {failed}");
    assert!(failed.ends_with("Move them back where they were before trying again."), "{failed}");
}

/// A file another app has open stops the move, and something can't go
/// back: the message names the file as the cause, without the in-use
/// message's own advice to start again.
#[test]
fn a_library_partly_set_aside_by_an_open_file_says_only_which() {
    let dir = crate::TempDir::new("set-aside-open-stuck");
    let paths = crate::Paths::new(dir.join("data"));
    paths.ensure().unwrap();
    std::fs::write(paths.db(), b"not a database").unwrap();
    let (work, thumbs) = (paths.work(), paths.shared().thumbs());
    std::fs::create_dir_all(&thumbs).unwrap();
    let open = work.join("1.mp4");
    let rename = |from: &Path, to: &Path| {
        if from == work || to == thumbs {
            return Err(std::io::Error::other("refused"));
        }
        std::fs::rename(from, to)
    };
    let in_use = |from: &Path| (from == work).then(|| open.clone());
    let failed = format!("{:#}", set_aside_with(&paths, &rename, &in_use).unwrap_err());
    let shown = crate::tools::shown(&open);
    assert!(
        failed.contains(&format!(
            "after this failed: {shown} is open in another app. Move them back where they were before trying again."
        )),
        "{failed}"
    );
    assert!(!failed.contains("..") && !failed.contains("start a new library again"), "{failed}");
    // With everything back, the in-use message is the whole answer.
    std::fs::rename(dir.join("data").join(format!("library-broken-{}", date_of(now()))).join("thumbs"), &thumbs)
        .unwrap();
    let rename = |from: &Path, to: &Path| {
        if from == work {
            return Err(std::io::Error::other("refused"));
        }
        std::fs::rename(from, to)
    };
    let failed = format!("{:#}", set_aside_with(&paths, &rename, &in_use).unwrap_err());
    assert_eq!(failed, format!("{shown} is open in another app. Close that app, then start a new library again."));
}

/// A library whose folders can't all be moved is left as it was.
#[cfg(unix)]
#[test]
fn a_library_that_cannot_be_set_aside_stays_whole() {
    use std::os::unix::fs::PermissionsExt;
    let dir = crate::TempDir::new("set-aside-fails");
    let paths = crate::Paths::split(dir.join("roaming"), dir.join("local"));
    paths.ensure().unwrap();
    std::fs::write(paths.db(), b"not a database").unwrap();
    std::fs::create_dir_all(paths.shared().media()).unwrap();
    std::fs::write(paths.source_video(1, "mp4"), b"video").unwrap();
    std::fs::create_dir_all(paths.shared().thumbs()).unwrap();
    // Moving a folder elsewhere writes its "..": refused without write permission.
    let mode = |p: &Path, m| std::fs::set_permissions(p, std::fs::Permissions::from_mode(m)).unwrap();
    mode(&paths.shared().media(), 0o500);
    let failed = set_aside(&paths);
    mode(&paths.shared().media(), 0o700);
    assert!(failed.is_err(), "{failed:?}");
    assert_eq!(std::fs::read(paths.db()).unwrap(), b"not a database", "its file is back");
    assert!(paths.source_video(1, "mp4").exists() && paths.shared().thumbs().is_dir());
    let left = |d: &Path| {
        std::fs::read_dir(d).unwrap().flatten().any(|e| e.file_name().to_string_lossy().starts_with("library-broken-"))
    };
    assert!(!left(&dir.join("roaming")) && !left(&dir.join("local")), "a folder left");
}

/// The library's log is flushed while the library is open and written to, on
/// every system, and one with no log has nothing to flush (db.rs `flush_log`:
/// "with no log there's nothing to flush").
#[test]
fn a_librarys_log_is_flushed_while_it_is_open_and_none_is_no_error() {
    let dir = crate::TempDir::new("flush");
    let path = dir.join("library.sqlite");
    let db = Db::open(&path).unwrap();
    db.add_vod(&crate::edits::tests::info("x")).unwrap();
    let log = dir.join("library.sqlite-wal");
    assert!(log.is_file(), "no log to flush");
    flush_log(&path).unwrap();
    db.add_vod(&crate::edits::tests::info("y")).unwrap();
    assert_eq!(db.vods().unwrap().len(), 2);
    drop(db);
    assert!(!log.exists(), "a log left by a library closed");
    flush_log(&path).unwrap();
}

/// A file just made is flushed on every system, left as it was, and one that
/// isn't there is an error, so nothing is deleted for it (db.rs `flush_file`).
#[test]
fn a_file_just_made_is_flushed_as_it_is_and_none_is_an_error() {
    let dir = crate::TempDir::new("flush-file");
    let path = dir.join("1-2.mp4");
    assert!(sync_file(&path).is_err(), "a file that isn't there flushed");
    std::fs::write(&path, b"a clip").unwrap();
    sync_file(&path).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), b"a clip");
}

/// On Windows a clip another app has open stops the move: nothing moves,
/// and the error names the file, for the recovery screen to show.
#[cfg(windows)]
#[test]
fn a_library_with_a_clip_open_elsewhere_stays_whole_and_says_which() {
    use std::os::windows::fs::OpenOptionsExt;
    let dir = crate::TempDir::new("set-aside-open");
    let paths = crate::Paths::split(dir.join("roaming"), dir.join("local"));
    paths.ensure().unwrap();
    std::fs::write(paths.db(), b"not a database").unwrap();
    std::fs::create_dir_all(paths.shared().media()).unwrap();
    std::fs::write(paths.source_video(1, "mp4"), b"video").unwrap();
    let clip = paths.clip_file(1, "mp4");
    std::fs::create_dir_all(paths.shared().clips()).unwrap();
    std::fs::write(&clip, b"clip").unwrap();
    // Shared for reading only, as a player or an editor opens it.
    let open = std::fs::OpenOptions::new().read(true).share_mode(1).open(&clip).unwrap();
    let failed = set_aside(&paths).unwrap_err().to_string();
    drop(open);
    assert!(failed.contains("1.mp4") && failed.contains("open in another app"), "{failed}");
    assert_eq!(std::fs::read(paths.db()).unwrap(), b"not a database", "its file is back");
    assert!(paths.source_video(1, "mp4").exists() && clip.exists());
}
