//! Moves the library's files from where versions before 0.7.2 recorded them
//! to where `Paths` builds them now, once, as the app starts (`settle`).
//!
//! Before 0.7.2 each row kept the full path of its file: a kept video, a
//! VOD's downloaded audio, a section of it, a file received from another
//! app's drop, a clip's or an edit's file (in the Videos folder, named for
//! its title). A library moved to another folder, restored on another
//! computer or under a renamed home folder lost them all. Now no path to a
//! file of the library's own is stored: each is built from its kind and its
//! row's id, and the row keeps only the extension (`MIGRATE_BUILT_PATHS`).
//!
//! The old columns are the journal, and stay for versions before 0.7.2.
//! Each row is done on its own: its file put where it goes, then its row
//! changed in one statement, which sets the extension and writes the file's
//! new full path into the old column (so 0.7.1, opened on this library,
//! still finds it). A row is done when its old column is the path its
//! extension builds; any other value is a file still to move: one 0.7.1
//! recorded, before the upgrade or after going back to it. A crash between
//! the two steps leaves the file in its new place and the row as it was;
//! the next start finds the file there and finishes the row. The app's
//! writers keep both columns the same way (`Db::set_media_path`…); nothing
//! here reads the old columns but this.
//!
//! Where a file is put:
//! - Inside this library's folder, it's renamed (the same disk).
//! - In 0.7.1's clip folder (VODscribe in the Videos folder,
//!   `Paths::old_clips`), it's linked (a hard link, the same file under a
//!   second name: no space taken, and the original stays for whoever uses
//!   it, an editor's project). Where it can't be (another disk), its row is
//!   left as 0.7.1 wrote it and the clip is read from there
//!   (`db::clip_file_of`): a first start isn't held up copying them all.
//! - Not where the row says, or where `settle` doesn't take files from, it's
//!   looked for in this library's shared folder of its kind by its name (a
//!   library copied or moved: the rows say the old folder). This library's own
//!   copy is taken over the other's, so a copied library holds each file once.
//!   Not one the row has in this library or in 0.7.1's clip folder: gone from
//!   one of these folders, it isn't one of its name in another. Nor one the
//!   row has in the folder of its own: it's there here too, or gone, and one
//!   of its name in the shared folder is someone else's. A received file still
//!   where it arrived is looked for in that folder (`waiting_here`).
//! - Nowhere, the row forgets it, as the app does a file gone missing; a
//!   clip's or an edit's row is left as it was, so the app sees its file
//!   gone, as before 0.7.2 (`forget_gone_clips`). Not known to be gone (its
//!   folder can't be looked in, or is a link to a disk that's away), its row
//!   is left as it was, for a start that can.
//!
//! Whose a file is, its row says, not its name: a name the library gives is
//! that id's alone, so clip 5's `5.mp4` is never taken for an edit titled
//! "5". And nothing is put over a file that isn't known to be the row's (its
//! extension builds that path). A clip's or an edit's goes beside it, as its
//! next make (`Paths::clip_make`): it may be another clip's, not moved yet.
//! Any other, as one still where files received from another app's drop
//! arrive, waits there as long as another file is in its place, which may be
//! someone's own.
//!
//! A VOD or edit with a folder of its own (`homes`) had its files built there
//! from the start, and they stay: only a version from before 0.7.5, opened on
//! this library since, moves its video and clips to the shared folders, where
//! it builds them, and records them there; they come back the same way. Till
//! one can (another program has it open), it's read from there
//! (`db::moved_or_built`), and deleted there (`VideoLeft::Moved`). Where a file
//! is in the row's own folder already, that version took someone's in the
//! shared one for it, by its name, and that one stays.
//!
//! Files are taken only from those folders. A row naming any other (a
//! library from someone else, a network path) is left as it was, its path
//! never looked at: nothing of the user's is brought into the library, and
//! nothing is lost for a version that knows the path.
//!
//! A VOD's file on this computer (`source_path`) outside the library stays
//! where it is, its path kept: the user's own.

use std::path::{Path, PathBuf};

use anyhow::Result;
use rusqlite::{OptionalExtension, params};

use crate::db::{Db, Vod};
use crate::given;

/// What became of a file `settle` moved.
#[derive(Debug, PartialEq, Eq)]
enum Placed {
    /// It's where it goes now.
    There,
    /// It wasn't anywhere.
    Gone,
    /// It stays where the row says: not a folder files are taken from, in
    /// 0.7.1's clip folder on another disk, or not known to be gone.
    Kept,
    /// It stays where it is: the file where it goes isn't known to be its row's.
    Taken,
}

/// A kind of file a row records: how its rows are read (id, its VOD's id,
/// the old column, the extension), the shared folder versions before 0.7.5
/// have its files in, where each goes, and how a row is written once its
/// file is there.
struct Kind {
    what: &'static str,
    rows: &'static str,
    folder: fn(&crate::Paths) -> PathBuf,
    built: fn(&crate::Paths, i64, i64, &str) -> PathBuf,
    write: &'static str,
}

/// Every kind, in order: a VOD's audio first, as where it's the VOD's own
/// file or kept video it's known without a row (and those move after it).
const KINDS: [Kind; 5] = [
    Kind {
        what: "audio",
        rows: "SELECT id, id, audio_path, audio_ext FROM vods
               WHERE audio_path IS NOT NULL OR audio_ext IS NOT NULL",
        folder: crate::Paths::work,
        built: |p, id, _, ext| p.source_audio(id, ext),
        write: "UPDATE vods SET audio_ext = ?2, audio_path = ?3 WHERE id = ?1",
    },
    Kind {
        what: "kept video",
        rows: "SELECT id, id, media_path, video_ext FROM vods
               WHERE media_path IS NOT NULL OR video_ext IS NOT NULL",
        folder: |p| p.shared().media(),
        built: |p, id, _, ext| p.source_video(id, ext),
        write: "UPDATE vods SET video_ext = ?2, media_path = ?3 WHERE id = ?1",
    },
    Kind {
        what: "received file",
        rows: "SELECT id, id, source_path, received_ext FROM vods
               WHERE source_path IS NOT NULL OR received_ext IS NOT NULL",
        folder: |p| p.shared().received(),
        built: |p, id, _, ext| p.source_received(id, ext),
        write: "UPDATE vods SET received_ext = ?2, source_path = ?3 WHERE id = ?1",
    },
    Kind {
        what: "section",
        rows: "SELECT id, vod_id, audio, audio_ext FROM stretches WHERE audio IS NOT NULL OR audio_ext IS NOT NULL",
        folder: crate::Paths::work,
        built: |p, id, vod_id, ext| p.source_section(vod_id, id, ext),
        write: "UPDATE stretches SET audio_ext = ?2, audio = ?3 WHERE id = ?1",
    },
    Kind {
        what: "file",
        // (Its second column, a VOD's id for the others, is which make the
        // file is: `Paths::clip_make`.)
        rows: "SELECT clip_id, coalesce(make, 0), file_path, file_ext FROM renders
               WHERE file_path IS NOT NULL OR file_ext IS NOT NULL",
        folder: |p| p.shared().clips(),
        built: |p, id, make, ext| p.clip_make(id, make, ext),
        write: "UPDATE renders SET file_ext = ?2, file_path = ?3 WHERE clip_id = ?1",
    },
];

/// A row of a `Kind`: its id, its VOD's id, its old column and its extension.
type Row = (i64, i64, Option<String>, Option<String>);

/// What's to be done with a row of `kind`.
#[derive(Debug, PartialEq, Eq)]
enum Step {
    /// Its file is where its extension builds, and its old column says so.
    Done,
    /// Its old column names a file to move (0.7.1 recorded it).
    Move(String),
    /// 0.7.1 forgot its file (gone back to, it deleted it): so does the row.
    Forget,
    /// None of the library's: a VOD's audio that's its own file or kept
    /// video (known without a row), or a file of the user's own.
    Leave,
}

fn step(files: &crate::Paths, kind: &Kind, (id, vod_id, old, ext): &Row, own: &[Option<String>]) -> Step {
    let built = crate::db::ext_of(ext.clone()).map(|ext| crate::db::shown(&(kind.built)(files, *id, *vod_id, &ext)));
    match (old, built) {
        (Some(old), Some(built)) if *old == built => Step::Done,
        // 0.7.1 forgot the file, or the extension isn't one the app writes.
        (None, Some(_)) => Step::Forget,
        (None, None) => Step::Leave,
        (Some(old), _) if kind.what == "audio" && own.iter().any(|o| o.as_deref() == Some(old.as_str())) => {
            Step::Forget
        }
        // A file of the user's own stays where it is, its path kept.
        (Some(old), _) if kind.what == "received file" && !received(files, *id, Path::new(old)) => Step::Leave,
        (Some(old), _) => Step::Move(old.clone()),
    }
}

/// The paths a VOD's audio may be recorded as that are its own file or kept
/// video (0.7.1 recorded those as its audio): its source and its video, as
/// recorded.
fn own_files(db: &Db, vod_id: i64) -> Result<Vec<Option<String>>> {
    let sql = "SELECT source_path, media_path FROM vods WHERE id = ?1";
    let row: Option<(Option<String>, Option<String>)> =
        db.conn.query_row(sql, [vod_id], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
    Ok(row.map(|(a, b)| vec![a, b]).unwrap_or_default())
}

/// Moves every file still recorded where 0.7.1 put it (`Step::Move`) to
/// where it goes now, and records it there. Each row on its own; a row whose
/// file can't be moved (a disk full) is left to the next start, and said.
pub fn settle(db: &Db) -> Result<()> {
    let files = db.files().clone();
    remove_leftovers(&files);
    let mut failed = 0;
    for kind in &KINDS {
        let rows: Vec<Row> = select(db, kind.rows, |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
        for mut row in rows {
            let (id, vod_id) = (row.0, row.1);
            let done = (|| {
                let none: Option<String> = None;
                // Recorded first, as its place may be taken for good (`Placed::Taken`).
                if kind.what == "received file"
                    && let Some(old) = row.2.as_deref()
                    && let Some(here) = waiting_here(db, id, Path::new(old))?
                {
                    let here = crate::db::shown(&here);
                    db.conn.execute(kind.write, params![id, none, here])?;
                    row.2 = Some(here);
                }
                // The row as it was, read as unknown: not the file its
                // extension builds, which 0.7.1 replaced since.
                let keep = |old: &str| -> Result<()> {
                    if row.3.is_some() {
                        db.conn.execute(kind.write, params![id, none, old])?;
                    }
                    Ok(())
                };
                match step(&files, kind, &row, &own_files(db, vod_id)?) {
                    Step::Done | Step::Leave => {}
                    Step::Forget => {
                        db.conn.execute(kind.write, params![id, none, none])?;
                    }
                    Step::Move(old) => {
                        let own = crate::db::ext_of(row.3.clone());
                        // Its VOD's id, or which make a clip's is (`KINDS`).
                        let mut second = vod_id;
                        let (placed, to) = loop {
                            let built = |ext: &str| (kind.built)(&files, id, second, ext);
                            let (placed, to) = settle_file(&old, kind, &files, own.as_deref(), built)?;
                            if placed != Placed::Taken || kind.what != "file" {
                                break (placed, to);
                            }
                            // Its next make. The row says so first: a crash once
                            // the file is there, the next start finds it.
                            second += 1;
                            db.conn.execute("UPDATE renders SET make = ?2 WHERE clip_id = ?1", params![id, second])?;
                        };
                        match (placed, to) {
                            (Placed::There, to) => {
                                let (ext, path) = to.map(|(ext, to)| (ext, crate::db::shown(&to))).unzip();
                                db.conn.execute(kind.write, params![id, ext, path])?;
                            }
                            // A clip's file read from where 0.7.1 left it, or
                            // seen as gone (`db::clip_file_of`), in a folder
                            // that's there, as the clip bar looks for one.
                            (Placed::Gone | Placed::Kept, _) if kind.what == "file" => {
                                std::fs::create_dir_all(files.clip_home(id).clips())?;
                                keep(&old)?;
                            }
                            (Placed::Gone, _) => {
                                db.conn.execute(kind.write, params![id, none, none])?;
                            }
                            (Placed::Kept | Placed::Taken, _) => keep(&old)?,
                        }
                    }
                }
                anyhow::Ok(())
            })();
            if let Err(e) = done {
                eprintln!("{} {id}'s {}: not moved to where it goes now: {e:#}", kind_owner(kind), kind.what);
                failed += 1;
            }
        }
    }
    anyhow::ensure!(failed == 0, "{failed} not moved, left for the next start");
    Ok(())
}

/// Links a crash cut short (`place`, `<name>.settling`), in the folders
/// files are put in, all but those VODs and edits have of their own: there,
/// `place` takes one away as it comes to the same row again.
fn remove_leftovers(files: &crate::Paths) {
    let shared = files.shared();
    for dir in [shared.media(), shared.received(), shared.clips(), files.work()] {
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.extension().is_some_and(|e| e == "settling") && entry.file_type().is_ok_and(|t| t.is_file()) {
                let _ = std::fs::remove_file(path);
            }
        }
    }
}

fn kind_owner(kind: &Kind) -> &'static str {
    match kind.what {
        "section" => "Section",
        "file" => "Clip",
        _ => "VOD",
    }
}

/// The rows `sql` selects, as `row` reads them.
fn select<T>(db: &Db, sql: &str, row: impl FnMut(&rusqlite::Row) -> rusqlite::Result<T>) -> Result<Vec<T>> {
    let mut stmt = db.conn.prepare(sql)?;
    Ok(stmt.query_map([], row)?.collect::<rusqlite::Result<_>>()?)
}

/// Puts the file a row of `kind` recorded at `old` where `built` says a
/// file of its extension goes (`place`), and returns what became of it,
/// with that extension and where that is. The one there already is the row's
/// if it's of the extension `own`, the row's.
fn settle_file(
    old: &str,
    kind: &Kind,
    files: &crate::Paths,
    own: Option<&str>,
    built: impl Fn(&str) -> PathBuf,
) -> Result<(Placed, Option<(String, PathBuf)>)> {
    let old = Path::new(old);
    // In lower case, as the app names what it makes: a path recorded in
    // another case (Windows' and macOS's filesystems don't mind) is the same file.
    let ext = crate::db::ext_of(old.extension().and_then(|e| e.to_str()).map(str::to_owned));
    // (The app writes none without one: whoever's it is, it's not to be forgotten.)
    let Some(ext) = ext else { return Ok((Placed::Kept, None)) };
    let to = built(&ext);
    // The row's own is there, in its own folder: one of the same name in the
    // shared one is someone else's.
    let shared = (kind.folder)(files);
    if to != old && to.is_file() && to.file_name().is_some_and(|name| old == shared.join(name)) {
        return Ok((Placed::There, Some((ext, to))));
    }
    // Clips and edits only: 0.7.1 made nothing else there.
    let clips = files.old_clips.as_deref().filter(|_| kind.what == "file");
    let placed = place(old, &shared, &to, own == Some(ext.as_str()), &files.local, clips)?;
    if kind.what == "received file" && matches!(placed, Placed::There) {
        one_name(old, &to, files)?;
    }
    Ok((placed, Some((ext, to))))
}

/// Puts the file recorded at `old` at `to`, as the module says: renamed if
/// it's in `library` (the library's folder), linked if it's in `clips`
/// (0.7.1's clip folder), left there if it can't be; looked for in `folder`
/// by its name if `old` is in neither. Over a file at `to` only if that's the
/// row's (`own`).
fn place(old: &Path, folder: &Path, to: &Path, own: bool, library: &Path, clips: Option<&Path>) -> Result<Placed> {
    // One a crash left as this row's file was linked, whatever is done now.
    let part = to.with_extension("settling");
    let _ = std::fs::remove_file(&part);
    // Not even looked at elsewhere (a network path would be reached).
    let in_library = may_take(old, library);
    let in_clips = !in_library && clips.is_some_and(|dir| may_take(old, dir));
    let from = if in_library || in_clips {
        Some(old.to_path_buf())
    } else {
        // By its name, if that isn't one the library gives another row: where
        // this one has a folder of its own, 0.7.3 may have moved it from there
        // to the shared one (not if it's recorded in its own).
        let in_its_own = to.strip_prefix(library).is_ok_and(|own| old.ends_with(own));
        let here = old.file_name().filter(|_| !in_its_own).map(|name| folder.join(name));
        let others = |p: &Path| named_for_an_id(p) && p.file_name() != to.file_name();
        here.filter(|p| p != to && !others(p) && may_take(p, library))
    };
    let Some(from) = from.filter(|p| p.is_file()) else {
        return Ok(if to.is_file() {
            // Moved before, the row not yet changed (a crash between the two).
            Placed::There
        } else if (in_library || in_clips) && is_gone(old) {
            Placed::Gone
        } else {
            Placed::Kept
        });
    };
    // Linked before, the row not yet changed. A different file is one 0.7.1
    // wrote after: what the row records now, so it replaces the one there, if
    // that was the row's.
    if to.is_file() {
        if same_file(&from, to) {
            return Ok(Placed::There);
        }
        if !own {
            return Ok(Placed::Taken);
        }
    }
    if let Some(dir) = to.parent() {
        std::fs::create_dir_all(dir)?;
    }
    if from != old || in_library {
        std::fs::rename(&from, to)?;
        return Ok(Placed::There);
    }
    // Linked under a name of its own first, then put in place, so a file
    // there already is replaced in one step (and a link a crash left is
    // removed at the next start: `remove_leftovers`).
    if hard_link(&from, &part).is_err() {
        return Ok(Placed::Kept);
    }
    std::fs::rename(&part, to)?;
    Ok(Placed::There)
}

/// Whether `file` is known not to be there: the nearest folder of it that is
/// there can be looked in, and is no link to one that isn't.
fn is_gone(file: &Path) -> bool {
    for at in file.ancestors() {
        match std::fs::symlink_metadata(at) {
            Ok(_) => return std::fs::metadata(at).is_ok(),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return false,
        }
    }
    false
}

/// Whether `file` is named as the library names its files, for an id
/// (`Paths`: `5.mp4`, or `5-1.mp4`, a clip's make).
fn named_for_an_id(file: &Path) -> bool {
    file.file_stem().and_then(|stem| stem.to_str()).is_some_and(|stem| crate::erase::is_make(stem, i64::MAX))
}

/// Leaves a received file, there both where it arrived (`old`) and in its
/// place `to`, in its place alone: the app was killed giving it its second
/// name before the first was gone (receive.rs `rename_new`), and the start
/// would add the one that arrived again (`take_up`). The one the row records
/// is what stays: the name in its place goes, then it's moved there; killed
/// between, the next start moves it. Nothing if `old` isn't where files
/// arrive (`arrived`: a folder of its own, so the two are never one name
/// spelled two ways).
fn one_name(old: &Path, to: &Path, files: &crate::Paths) -> Result<()> {
    if arrived(old, files) && old.is_file() && to.is_file() {
        std::fs::remove_file(to)?;
        std::fs::rename(old, to)?;
    }
    Ok(())
}

/// A hard link from `from` at `to`; in a test that says so (`tests::NO_LINKS`),
/// none, as across disks.
fn hard_link(from: &Path, to: &Path) -> std::io::Result<()> {
    #[cfg(test)]
    if tests::NO_LINKS.get() {
        return Err(std::io::Error::other("another disk"));
    }
    std::fs::hard_link(from, to)
}

/// Whether `a` and `b` are the same file: the same length and time changed,
/// as a link or a rename keeps them, and a file written since doesn't.
fn same_file(a: &Path, b: &Path) -> bool {
    let stat = |p: &Path| std::fs::metadata(p).ok().map(|m| (m.len(), m.modified().ok()));
    stat(a).is_some_and(|a| Some(a) == stat(b))
}

/// Whether the file at `path` is the app's to take (`settle`) or delete
/// from folder `dir`: inside it by its name as written (`named_inside`),
/// looked at only then, and inside it on disk too, so a link there to a
/// file elsewhere isn't.
pub fn may_take(path: &Path, dir: &Path) -> bool {
    named_inside(path, dir) && inside(path, dir)
}

/// Whether `path`, as written, is inside folder `dir`, without looking at
/// the disk: a full path, no `.` or `..` in it, starting with `dir`'s names
/// (in any case on Windows and macOS). A network path (`\\server\share`,
/// `//server/share`) is in no local folder.
pub(crate) fn named_inside(path: &Path, dir: &Path) -> bool {
    use std::path::Component;
    if !path.is_absolute() || path.components().any(|c| matches!(c, Component::CurDir | Component::ParentDir)) {
        return false;
    }
    let names = |p: &Path| -> Vec<String> { p.components().map(|c| name_of(c.as_os_str())).collect() };
    let (path, dir) = (names(path), names(dir));
    path.len() > dir.len() && path.starts_with(&dir)
}

/// A path's name as the filesystem compares it: without regard to case on
/// Windows and macOS.
pub(crate) fn name_of(name: &std::ffi::OsStr) -> String {
    let name = name.to_string_lossy();
    if cfg!(any(windows, target_os = "macos")) { name.to_lowercase() } else { name.into_owned() }
}

/// Whether `path` is inside folder `dir`, as the filesystem compares names:
/// both as they are on disk (links followed), then without regard to case
/// on Windows and macOS, whose filesystems don't regard it. By whole names,
/// so `/data/lib2/x` isn't in `/data/lib`. A path that isn't there (a file
/// gone) is its nearest folder that is, as on disk, then the rest of its
/// names: else a library reached through a link (macOS's /var, a Windows
/// short name) would hold none of its missing files.
pub(crate) fn inside(path: &Path, dir: &Path) -> bool {
    let real = |p: &Path| {
        let there = p.ancestors().find_map(|a| Some((dunce::canonicalize(a).ok()?, p.strip_prefix(a).ok()?)));
        there.map_or_else(|| p.to_path_buf(), |(real, rest)| real.join(rest))
    };
    let names = |p: &Path| -> Vec<String> { p.components().map(|c| name_of(c.as_os_str())).collect() };
    let (path, dir) = (names(&real(path)), names(&real(dir)));
    path.len() > dir.len() && path.starts_with(&dir)
}

/// VOD `vod`'s file if it's the app's own copy of one received from another
/// app's drop: in its place (`Vod::received`), or still where it arrived
/// (`arrived`), where it's left when its place is taken. There, only as the
/// VOD a drop added (`Db::add_received`'s "received:<id>", which no file the
/// user added is known by).
pub fn received_file(files: &crate::Paths, vod: &Vod) -> Option<PathBuf> {
    let file = PathBuf::from(vod.source_path.as_deref()?);
    let dropped =
        || vod.info.platform == crate::local::PLATFORM && vod.info.platform_id == format!("received:{}", vod.id);
    (vod.received || (dropped() && arrived(&file, files))).then_some(file)
}

/// Whether `file` is where a file received from another app's drop arrives:
/// right in the folder for them (`Paths::received_incoming`, or the one till
/// 0.7.3), by its name (looked at first, as `may_take` does) and on disk, and
/// no link; nor is that folder one, to a folder of the user's. Told by its
/// folder, never by the file's own path on disk: a file with a second name
/// (receive.rs `rename_new`) may be given back under either.
fn arrived(file: &Path, files: &crate::Paths) -> bool {
    let kind = |p: &Path| std::fs::symlink_metadata(p).map(|m| m.file_type());
    [files.received_incoming(), files.received_incoming_before()].iter().any(|incoming| {
        let Ok(real) = dunce::canonicalize(incoming) else { return false };
        (named_inside(file, incoming) || named_inside(file, &real))
            && kind(incoming).is_ok_and(|k| k.is_dir())
            && kind(file).map_or(true, |k| k.is_file())
            && file.parent().is_some_and(|folder| dunce::canonicalize(folder).is_ok_and(|folder| folder == real))
    })
}

/// Moves VOD `id`'s file to the trash (`trash::take`) if it's a received one
/// (`received_file`); false if it's still there (on Windows, something has it
/// open), its row then still naming it, for the next start to try again.
/// Moved, the row forgets it (`Db::forget_received`): the row can outlast it,
/// and the name it arrived under is given to the next file dropped with that
/// name.
///
/// One left where it arrived may be in its place too, its first name not
/// having gone after its second was made (receive.rs `rename_new`). The
/// other goes first, so the one the row names is there as long as either
/// is; another file in its place, not this one, stays.
///
/// What another app was given of it stays (`given`): the names it was given
/// under, which else go before the file, as a kept video's do; or, if it was
/// given the file itself, that, no longer the VOD's.
pub fn delete_received(db: &Db, id: i64) -> Result<bool> {
    let Some(vod) = db.vod(id)? else { return Ok(true) };
    let Some(file) = received_file(db.files(), &vod) else { return Ok(true) };
    if given::given_away(db, db.files(), id)?.contains(&file) {
        db.forget_received(id)?;
        return Ok(true);
    }
    if !given::let_go(db, db.files(), id, &file)? {
        return Ok(false);
    }
    let ext = crate::db::ext_of(file.extension().and_then(|e| e.to_str()).map(str::to_owned));
    let place = ext.map(|ext| db.files().source_received(id, &ext));
    let deleted = |file: &PathBuf| crate::trash::take(db.files(), id, std::slice::from_ref(file)).is_empty();
    let other = place.filter(|place| *place != file && same_file(&file, place));
    let gone = other.is_none_or(|other| deleted(&other)) && deleted(&file);
    if gone {
        db.forget_received(id)?;
    }
    Ok(gone)
}

/// VOD `id`'s received file, still where it arrived when the library was
/// moved here from the folder its row names (`old`, not there any more):
/// the file of that name where files arrive in this library. Only a VOD a
/// drop added, and only a file no newer than it: one dropped since may have
/// been given the same name, and isn't this VOD's.
fn waiting_here(db: &Db, id: i64, old: &Path) -> Result<Option<PathBuf>> {
    let files = db.files();
    let folder = old.parent();
    let received = folder.and_then(Path::parent);
    let named = |p: Option<&Path>, name: &str| p.and_then(|p| p.file_name()).is_some_and(|n| n == name);
    if !named(received, "received") || !named(received.and_then(Path::parent), "media") {
        return Ok(None);
    }
    let arrivals = [files.received_incoming(), files.received_incoming_before()];
    let same = arrivals.into_iter().find(|dir| folder.and_then(Path::file_name) == dir.file_name());
    let Some(here) = same.zip(old.file_name()).map(|(dir, name)| dir.join(name)) else { return Ok(None) };
    if crate::local::is_remote(old) || !here.is_file() || !arrived(&here, files) || old.is_file() {
        return Ok(None);
    }
    let sql = "SELECT added_at FROM vods WHERE id = ?1 AND platform = ?2 AND platform_id = ?3";
    let dropped = format!("received:{id}");
    let added: Option<i64> =
        db.conn.query_row(sql, params![id, crate::local::PLATFORM, dropped], |r| r.get(0)).optional()?;
    let written = std::fs::metadata(&here)?.modified()?.duration_since(std::time::UNIX_EPOCH);
    let written = written.map_or(0, |d| d.as_secs() as i64);
    // (FAT keeps a file's time to two seconds.)
    Ok(added.is_some_and(|added| written <= added + 2).then_some(here))
}

/// At start: deletes what's left in their own folders of the VODs removed
/// since the last (`Db::removed_vods`): the picture, kept video and received
/// file of each, by the names they have there. A version from before 0.7.5
/// leaves the picture and the received file, as it looks for them in the
/// shared folders, and a power cut may bring back any; no row names them, and
/// a whole video or received file no row names is otherwise taken for
/// someone's own, and stays.
///
/// Never a file a VOD was added from, nor through a link; nor one that itself
/// went to another app, which the row's removal didn't note (`MIGRATE_V54`),
/// nor a name one was handed out by, as nothing says any more whether another
/// app has it (`given`). A VOD some of whose files can't be deleted yet (on
/// Windows, something has one open), or whose folder is reached through a
/// link, is left to the next start.
pub fn finish_removed(db: &Db) -> Result<()> {
    let files = db.files();
    for removed in db.removed_vods()? {
        let id = removed.id;
        // (An id is never given again; these are deleted for good.)
        if db.vod(id)?.is_none() {
            let Some(home) = files.own_home(&removed.folder) else { continue };
            files.set_vod_home(id, Some(removed.folder));
            let mut left = crate::thumbs::files(&home.thumbs(), id);
            left.extend(removed.video_ext.map(|ext| files.source_video(id, &ext)));
            left.extend(removed.received_ext.map(|ext| files.source_received(id, &ext)));
            left.retain(|file| std::fs::symlink_metadata(file).is_ok_and(|m| m.is_file()));
            let theirs = crate::pipeline::sources_among(db, left.iter().map(PathBuf::as_path))?;
            left.retain(|file| !theirs.contains(file));
            if !crate::trash::take(files, id, &left).is_empty() {
                continue;
            }
            files.remove_emptied(id);
        }
        db.forget_removed(id)?;
    }
    Ok(())
}

/// Whether the file VOD `vod_id`'s row recorded at `old` is one received from
/// another app's drop: in this library's folders for them (the VOD's own, or
/// the shared one, where it arrived), or (the library moved) in a folder of
/// that name, its file now in one of this library's. One on another computer
/// isn't looked for there: it's only the row's to name.
fn received(files: &crate::Paths, vod_id: i64, old: &Path) -> bool {
    let folders = [files.vod_home(vod_id).received(), files.shared().received()];
    if folders.iter().any(|folder| may_take(old, folder)) {
        return true;
    }
    let named = |p: Option<&Path>, name: &str| p.and_then(|p| p.file_name()).is_some_and(|n| n == name);
    let parent = old.parent();
    named(parent, "received")
        && named(parent.and_then(|p| p.parent()), "media")
        && !crate::local::is_remote(old)
        && !old.is_file()
        && old.file_name().is_some_and(|name| folders.iter().any(|folder| folder.join(name).is_file()))
}

#[cfg(test)]
mod tests;
