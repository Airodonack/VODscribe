//! The specs of a library marked for a newer version (newer.rs): which this
//! version isn't to open, and which it opens as it is. Each test is named for
//! what it says the app does and cites where that's said.

use super::*;
use crate::db::Db;
use crate::testkit::{TempDir, newer, newer_only};

/// This version's own format, which a library it makes is at.
const OURS: i32 = MIGRATIONS.len() as i32;

/// A library in a folder of its own, as this version makes it, and closed.
fn library(name: &str) -> (TempDir, Paths) {
    let dir = TempDir::new(name);
    let paths = Paths::new(dir.join("data"));
    paths.ensure().unwrap();
    drop(Db::open_in(&paths).unwrap());
    (dir, paths)
}

/// Marks the library at `db` with `oldest`.
fn mark(db: &Path, oldest: i32) {
    Connection::open(db).unwrap().execute_batch(&format!("PRAGMA application_id = {oldest};")).unwrap();
}

/// "A library this version isn't to open" is one there, marked for a version
/// that knows more (newer.rs `refused`): not one that isn't there yet, nor
/// one of this version's own.
#[test]
fn only_a_library_marked_for_a_newer_version_is_refused() {
    let dir = TempDir::new("newer-none");
    assert_eq!(refused(&Paths::new(dir.join("data"))).unwrap(), None, "no library yet");
    let (_dir, paths) = library("newer-only");
    assert_eq!(refused(&paths).unwrap(), None, "this version's");
    newer_only(&paths.db(), "CREATE TABLE someday (what TEXT);");
    assert_eq!(refused(&paths).unwrap(), Some(Refused { copy: None }));
}

/// `Db::open` opens a library a newer version changed "as it is" (newer.rs)
/// when it has no mark, or one this version meets.
#[test]
fn a_newer_library_with_its_mark_absent_or_met_is_opened() {
    let (_dir, paths) = library("newer-met");
    newer(&paths.db(), "CREATE TABLE someday (what TEXT);");
    for oldest in [0, 1, OURS] {
        mark(&paths.db(), oldest);
        assert_eq!(refused(&paths).unwrap(), None, "marked {oldest}");
        drop(Db::open_in(&paths).unwrap());
    }
}

/// "One that asks for more than the library's own format counts for nothing,
/// and a version that knows the format never looks at it" (newer.rs, "The
/// mark"): neither does a negative one.
#[test]
fn a_damaged_mark_shuts_no_one_out() {
    let (_dir, paths) = library("newer-damaged-mark");
    for oldest in [i32::MIN, -1, OURS + 1, i32::MAX] {
        mark(&paths.db(), oldest);
        assert_eq!(refused(&paths).unwrap(), None, "a version that knows it, marked {oldest}");
    }
    newer(&paths.db(), "");
    for oldest in [i32::MIN, -1, OURS + 2, i32::MAX] {
        mark(&paths.db(), oldest);
        assert_eq!(refused(&paths).unwrap(), None, "an older one, marked {oldest}");
    }
}

/// "Nothing of it is changed" (newer.rs `refused`), though the mark is still
/// in the WAL a quit leaves beside the library.
#[test]
fn a_mark_still_in_the_wal_is_read_and_nothing_changes() {
    let (_dir, paths) = library("newer-wal");
    let theirs = Connection::open(paths.db()).unwrap();
    theirs.execute_batch("PRAGMA wal_autocheckpoint = 0;").unwrap();
    theirs
        .execute_batch(&format!("BEGIN; PRAGMA application_id = {0}; PRAGMA user_version = {0}; COMMIT;", OURS + 1))
        .unwrap();
    let files = [paths.db(), paths.db().with_file_name("library.sqlite-wal")];
    let before = files.each_ref().map(|file| std::fs::read(file).unwrap());
    assert!(!before[1].is_empty(), "nothing in the WAL");
    assert!(refused(&paths).unwrap().is_some());
    assert_eq!(files.each_ref().map(|file| std::fs::read(file).unwrap()), before);
}

/// "An error when it's there and can't be read: it isn't to be opened then,
/// as it may be marked" (newer.rs `refused`).
#[test]
fn a_library_that_cannot_be_read_is_not_taken_for_one_to_open() {
    let (_dir, paths) = library("newer-unread");
    std::fs::write(paths.db(), b"not a library").unwrap();
    let error = format!("{:#}", refused(&paths).unwrap_err());
    assert!(error.contains("open the library") && error.contains("library.sqlite"), "{error}");
}

/// The copy named is "from before a newer version upgraded it" (newer.rs
/// `Refused`): the newest of those this version can open, not a later one.
#[test]
fn the_copy_named_is_the_newest_from_before_the_upgrade() {
    let (_dir, paths) = library("newer-copy");
    let name = |format: i32| format!("library-v{format}.sqlite");
    for format in [OURS - 1, OURS, OURS + 1] {
        std::fs::copy(paths.db(), paths.root.join(name(format))).unwrap();
    }
    newer_only(&paths.db(), "");
    assert_eq!(refused(&paths).unwrap(), Some(Refused { copy: Some(name(OURS)) }));
    std::fs::remove_file(paths.root.join(name(OURS))).unwrap();
    assert_eq!(refused(&paths).unwrap(), Some(Refused { copy: Some(name(OURS - 1)) }));
}

/// The marks migration `sql` sets, as they're written there.
fn marks(sql: &str) -> Vec<String> {
    let sql = sql.to_lowercase();
    let set = sql.split("application_id").skip(1);
    set.map(|rest| rest.split(';').next().unwrap().replace('=', "").trim().to_string()).collect()
}

/// A migration that marks the library does so "with its own number" (db.rs
/// `MIGRATIONS`): a lower one lets in versions that would spoil it, and a
/// higher one counts for nothing (newer.rs, "The mark").
#[test]
fn a_migration_marks_the_library_with_its_own_number() {
    let example = format!("ALTER TABLE a ADD b;\nPRAGMA application_id = {};", OURS + 1);
    assert_eq!(marks(&example), [(OURS + 1).to_string()], "a mark isn't seen");
    for (sql, number) in MIGRATIONS.iter().zip(1..) {
        for mark in marks(sql) {
            assert_eq!(mark, format!("{number}"), "migration {number}'s mark");
        }
    }
}
