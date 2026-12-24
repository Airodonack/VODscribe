//! A library this version isn't to open. `Db::open` opens one a newer
//! version changed as it is, which does no harm while that version's changes
//! only add. Once they're such that an older version would lose or spoil
//! something just by working in it, the library is marked, and the app
//! starts on a screen that says so (the desktop's recovery.rs) instead.
//!
//! The mark. A library can name the oldest version that may open it, as the
//! format that version knows: SQLite's `application_id`, a number in the
//! file's header beside the format's (`user_version`), 0 until a migration
//! sets it. It's read with the format, before anything is written; every copy
//! of the file has it; and versions from before it was read ignore it. A
//! damaged mark can't shut anyone out for good: one that asks for more than
//! the library's own format counts for nothing, and a version that knows the
//! format never looks at it, so the newest version always opens the library.

use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result};
use rusqlite::{Connection, OpenFlags};
use serde::Serialize;

use crate::Paths;
use crate::db::MIGRATIONS;

/// A library this version isn't to open (`refused`).
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct Refused {
    /// The copy of it from before a newer version upgraded it, by its name
    /// beside the library, if one this version can open is there.
    pub copy: Option<String>,
}

/// What the header of a library's file says of it.
struct Header {
    /// How many migrations it has had (`PRAGMA user_version`).
    format: i32,
    /// The mark: the format a version must know to open it, 0 if it has none.
    oldest: i32,
}

impl Header {
    /// Whether this version isn't to open the library: the mark asks for
    /// more than it knows, and for no more than the library's own format,
    /// which any mark a migration sets is at most.
    fn refuses(&self) -> bool {
        !known(self.oldest.max(0)) && self.oldest <= self.format
    }
}

/// Whether this version knows a library of `format`.
fn known(format: i32) -> bool {
    usize::try_from(format).is_ok_and(|format| format <= MIGRATIONS.len())
}

/// Whether the library `paths` lays out is marked for a newer version than
/// this one; nothing of it is changed. An error when it's there and can't be
/// read: it isn't to be opened then, as it may be marked.
pub fn refused(paths: &Paths) -> Result<Option<Refused>> {
    let db = paths.db();
    if matches!(db.try_exists(), Ok(false)) || !look(&db)?.refuses() {
        return Ok(None);
    }
    // The newest that this version can open, as the copy itself says, and of
    // two the one that stays.
    let entries = db.parent().and_then(|dir| std::fs::read_dir(dir).ok()).into_iter().flatten().flatten();
    let copies = entries.filter(|e| e.path().is_file()).filter_map(|e| {
        let name = e.file_name().into_string().ok()?;
        let named = crate::db::copy_named(&name).filter(|(format, _)| *format > 0)?;
        look(&e.path()).is_ok_and(|header| !header.refuses()).then_some((named, name))
    });
    Ok(Some(Refused { copy: copies.max().map(|(_, name)| name) }))
}

/// What the library at `db`, or a copy of it, says of itself. Read on a
/// connection that can only read; one left partway through a write by a crash
/// may need that taken back before it can be read, which takes one that can
/// write.
fn look(db: &Path) -> Result<Header> {
    read(db, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .or_else(|_| read(db, OpenFlags::SQLITE_OPEN_READ_WRITE))
        .with_context(|| format!("open the library at {}", crate::tools::shown(db)))
}

fn read(db: &Path, flags: OpenFlags) -> rusqlite::Result<Header> {
    let conn = Connection::open_with_flags(db, flags)?;
    conn.busy_timeout(Duration::from_secs(5))?;
    let format = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    let oldest = conn.query_row("PRAGMA application_id", [], |r| r.get(0))?;
    Ok(Header { format, oldest })
}

#[cfg(test)]
mod tests;
