//! VODs' whole videos given to other apps, dragged out of the window. One the
//! app keeps (`Paths::source_video`, or its copy of a file received,
//! `Paths::source_received`) goes under a name made of its VOD's title, in a
//! folder of the VOD's own (`Paths::given_names`): a hard link, the same file
//! under a second name, so it takes no space and nothing done to the name
//! takes the app's. Where the disk takes no hard link, the app's file itself
//! goes. A file the user added isn't the app's: it goes as it is, and nothing
//! here is about it.
//!
//! What another app took stays usable once the VOD's video is deleted: the
//! VOD's row says what one has (`Given`), and the video's names go with it
//! only if none has any (`let_go`), or if the user, told that one may still
//! use the file, said it goes all the same (`Db::take_back_video`). They go
//! before the video: killed in between, the app deletes the video at its next
//! start (`pipeline::finish_media`), and finds by it the names still to go.

use std::ffi::OsStr;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use rusqlite::{OptionalExtension, params};

use crate::Paths;
use crate::db::{Db, VideoLeft, ext_of};
use crate::homes::{Folders, Home};

/// What another app has of a VOD's video (db.rs `MIGRATE_V54`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Given {
    /// A name of the video it has now: its names stay when it's deleted.
    Name,
    /// Names of a video it had before, none of the one it has now.
    Before,
    /// The app's file itself, with this extension, which the app then never
    /// deletes; nor any of its names.
    File(String),
}

impl Db {
    /// What another app has of VOD `id`'s video, if it has any of it.
    pub fn video_given(&self, id: i64) -> Result<Option<Given>> {
        let sql = "SELECT video_given FROM vods WHERE id = ?1";
        let given: Option<String> = self.conn.query_row(sql, [id], |r| r.get(0)).optional()?.flatten();
        Ok(match given.as_deref() {
            Some("*") => Some(Given::Name),
            Some("-") => Some(Given::Before),
            _ => ext_of(given).map(Given::File),
        })
    }

    /// Notes that another app has `given` of VOD `id`'s video: a name of it
    /// (`Paths::given_names`), or the app's file itself.
    pub fn give_video(&self, id: i64, given: &Path) -> Result<()> {
        if given.starts_with(self.files().given_names(id)) {
            let sql = "UPDATE vods SET video_given = '*' WHERE id = ?1 AND coalesce(video_given, '-') = '-'";
            self.conn.execute(sql, [id])?;
        } else {
            let ext = given.extension().and_then(|e| e.to_str()).context("a video with no extension")?;
            self.conn.execute("UPDATE vods SET video_given = ?2 WHERE id = ?1", params![id, ext])?;
        }
        Ok(())
    }

    /// The user said VOD `id`'s video goes, though another app was given it:
    /// it's the app's own again, to delete with all its names. Names of a
    /// video it had before, which that app may have too and no one was asked
    /// about, aren't.
    pub fn take_back_video(&self, id: i64) -> Result<()> {
        self.conn.execute("UPDATE vods SET video_given = '-' WHERE id = ?1 AND video_given IS NOT NULL", [id])?;
        Ok(())
    }
}

/// VOD `vod_id`'s whole video, if it's here and the app's own: the one kept,
/// or its copy of a file received from another app. Not a file the user added.
pub fn own_video(db: &Db, vod_id: i64) -> Result<Option<PathBuf>> {
    let theirs = db.vod(vod_id)?.is_none_or(|vod| vod.source_path.is_some() && !vod.received);
    Ok(if theirs { None } else { db.playable_path(vod_id)?.map(PathBuf::from) })
}

/// The files of VOD `vod_id`'s that themselves went to another app
/// (`Given::File`), so are no longer the app's to delete: where its video
/// would be, kept or received, in whichever home (`Paths::homes_left`).
pub fn given_away(db: &Db, paths: &Paths, vod_id: i64) -> Result<Vec<PathBuf>> {
    let Some(Given::File(ext)) = db.video_given(vod_id)? else { return Ok(Vec::new()) };
    let dirs = paths.homes_left(vod_id).into_iter().flat_map(|home| [home.media(), home.received()]);
    Ok(dirs.map(|dir| dir.join(format!("{vod_id}.{ext}"))).collect())
}

/// VOD `vod_id`'s video is about to be let go of while a drag out of the
/// window is handing it out: the app it's let go on may yet take it, so it
/// has it. Under the library's hold it's let go of under.
pub fn taken_as_it_goes(db: &Db, vod_id: i64) -> Result<()> {
    let Some(file) = own_video(db, vod_id)? else { return Ok(()) };
    // By a name, if it has one: the drag named it before it began.
    let name = names_of(db.files(), vod_id, &file).pop();
    db.give_video(vod_id, name.as_deref().unwrap_or(&file))
}

/// The VODs whose kept video another app was given and may use where it is:
/// what the user is told before it's deleted. Not one whose given name is gone
/// (moved away by that app, say), nor a link left for a file moved elsewhere:
/// deleting the video leaves those as they are.
pub fn once_given(db: &Db) -> Result<Vec<i64>> {
    let mut stmt = db.conn.prepare("SELECT id FROM vods WHERE video_given <> '-' ORDER BY id")?;
    let given: Vec<i64> = stmt.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
    let mut here = Vec::new();
    for id in given {
        let Some(file) = db.media_path(id)?.map(PathBuf::from) else { continue };
        let is_here = match db.video_given(id)? {
            None | Some(Given::Before) => false,
            Some(Given::Name) => !names_of(db.files(), id, &file).is_empty(),
            Some(Given::File(_)) => fs::symlink_metadata(&file).is_ok_and(|m| m.is_file()),
        };
        if is_here {
            here.push(id);
        }
    }
    Ok(here)
}

/// Deletes the names of `file`, VOD `vod_id`'s video, which is about to be
/// deleted, but none another app has (`untaken`). Whether they're gone: with
/// one still there (on Windows a file that's open can't be deleted) the video
/// isn't to go yet, as nothing else tells its names from another's.
pub fn let_go(db: &Db, paths: &Paths, vod_id: i64, file: &Path) -> Result<bool> {
    let names = untaken(db, paths, vod_id, file)?;
    if names.is_empty() {
        return Ok(true);
    }
    let mut gone = true;
    for name in names {
        let _ = fs::remove_file(&name);
        gone &= fs::symlink_metadata(&name).is_err();
    }
    // (Only if it's empty.)
    let _ = fs::remove_dir(paths.given_names(vod_id));
    Ok(gone)
}

/// The names of `file`, VOD `vod_id`'s video, that go with it: none if
/// another app has one, or the file itself. Only those that are this file:
/// another app may have one of a video the VOD had before. Nor one a VOD was
/// added from: that VOD plays it.
///
/// With `file` gone already (deleted by hand in the videos' folder), there's
/// nothing to tell its names by but the title they were made of
/// (`named_for`), and only where no app has one of any video of the VOD's.
pub(crate) fn untaken(db: &Db, paths: &Paths, vod_id: i64, file: &Path) -> Result<Vec<PathBuf>> {
    let given = db.video_given(vod_id)?;
    if matches!(given, Some(Given::Name | Given::File(_))) {
        return Ok(Vec::new());
    }
    let lost = fs::symlink_metadata(file).is_err_and(|e| e.kind() == ErrorKind::NotFound);
    let names =
        if lost && given.is_none() { named_for(db, paths, vod_id, file)? } else { names_of(paths, vod_id, file) };
    let mut untaken = Vec::new();
    for name in names {
        if !added_from(db, &name)? {
            untaken.push(name);
        }
    }
    Ok(untaken)
}

/// `let_go` of the names of VOD `vod_id`'s kept video if that itself is gone
/// already: nothing else that deletes its files comes across it.
pub fn let_go_lost(db: &Db, paths: &Paths, vod_id: i64) -> Result<bool> {
    let file = match (db.media_path(vod_id)?, db.video_left(vod_id)?) {
        (Some(kept), _) => PathBuf::from(kept),
        (None, Some(VideoLeft::Deleting(ext))) => paths.source_video(vod_id, &ext),
        (None, Some(VideoLeft::Moved(name))) => paths.source_video_moved(&name),
        _ => return Ok(true),
    };
    if fs::symlink_metadata(&file).is_ok() { Ok(true) } else { let_go(db, paths, vod_id, &file) }
}

/// `let_go_lost` for a VOD that may have a video still
/// (`pipeline::left_media`): that one's names stay, though its file isn't
/// there, as it may be back (on a drive that's away).
pub fn let_go_left(db: &Db, paths: &Paths, vod_id: i64) -> Result<bool> {
    if db.media_path(vod_id)?.is_some() { Ok(true) } else { let_go_lost(db, paths, vod_id) }
}

/// The name `file`, the video of a VOD titled `title`, is handed out under.
pub fn name_for(title: &str, file: &Path) -> String {
    let ext = file.extension().unwrap_or_default().to_string_lossy();
    format!("{}.{ext}", crate::clips::safe_name(title))
}

/// The files in VOD `vod_id`'s folder of names that are named as its video
/// `file` is handed out: for its title, or the next free after that
/// ("title (2)").
fn named_for(db: &Db, paths: &Paths, vod_id: i64, file: &Path) -> Result<Vec<PathBuf>> {
    let (dir, Some(vod)) = (paths.given_names(vod_id), db.vod(vod_id)?) else { return Ok(Vec::new()) };
    if !is_folder(&paths.vod_home(vod_id).given()) || !is_folder(&dir) {
        return Ok(Vec::new());
    }
    let name = name_for(&vod.info.title, file);
    let (stem, ext) = name.rsplit_once('.').unwrap_or((name.as_str(), ""));
    let numbered = |other: &str| {
        let number = other.strip_prefix(stem)?.strip_suffix(ext)?.strip_prefix(" (")?.strip_suffix(").")?;
        Some(!number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()))
    };
    let is_name = |path: &PathBuf| {
        let is_file = fs::symlink_metadata(path).is_ok_and(|m| m.is_file());
        let other = path.file_name().and_then(|n| n.to_str()).unwrap_or_default();
        is_file && (other == name || numbered(other) == Some(true))
    };
    Ok(files_in(&dir).into_iter().filter(is_name).collect())
}

/// Whether a VOD was added from `file`.
fn added_from(db: &Db, file: &Path) -> Result<bool> {
    let sources = db.source_paths()?;
    // Only one named as it is is looked at: another may be on a drive that's slow or away.
    let mut named = sources.iter().map(Path::new).filter(|source| source.file_name() == file.file_name());
    let at = fs::canonicalize(file).ok();
    Ok(named.any(|source| at.is_some() && fs::canonicalize(source).ok() == at))
}

/// The names of `file`, VOD `vod_id`'s video, in its folder of them; none
/// if that folder is a link, or the one it's in.
pub(crate) fn names_of(paths: &Paths, vod_id: i64, file: &Path) -> Vec<PathBuf> {
    if !is_folder(&paths.vod_home(vod_id).given()) {
        return Vec::new();
    }
    names_in(&paths.given_names(vod_id), file)
}

/// What's in folder `dir` that is `file`, or looks the same (`same_file`);
/// nothing in one that's a link: it would lead out of the library.
pub fn names_in(dir: &Path, file: &Path) -> Vec<PathBuf> {
    if !is_folder(dir) {
        return Vec::new();
    }
    files_in(dir).into_iter().filter(|name| same_file(name, file)).collect()
}

/// All that's in folder `dir`.
fn files_in(dir: &Path) -> Vec<PathBuf> {
    fs::read_dir(dir).into_iter().flatten().flatten().map(|entry| entry.path()).collect()
}

/// Whether `dir` is a folder itself, not a link to one (a library restored
/// or shared may hold one, or a junction on Windows).
pub fn is_folder(dir: &Path) -> bool {
    fs::symlink_metadata(dir).is_ok_and(|m| m.is_dir())
}

/// Whether `a` and `b` are the same file, or copies of it as it is: the
/// same length and time changed (a hard link shares both). Both must be
/// files themselves, not symbolic links, which are never followed: a
/// library from elsewhere may hold one to a file outside it.
pub fn same_file(a: &Path, b: &Path) -> bool {
    let stat = |p: &Path| fs::symlink_metadata(p).ok().filter(|m| m.is_file()).map(|m| (m.len(), m.modified().ok()));
    stat(a).is_some_and(|a| Some(a) == stat(b))
}

/// How many videos are among the kept ones only because another app
/// has them: their VOD's video was deleted, or the VOD removed.
pub fn left_for_others(db: &Db, paths: &Paths) -> Result<usize> {
    let mut stmt = db.conn.prepare("SELECT id, gone FROM vods WHERE video_given NOT IN ('*', '-')")?;
    let given: Vec<(i64, bool)> =
        stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
    let mut left = names_beside(paths, &paths.folders()).apart;
    for (id, gone) in given {
        let has = if gone { None } else { own_video(db, id)? };
        left += given_away(db, paths, id)?.iter().filter(|f| f.is_file() && Some(*f) != has.as_ref()).count();
    }
    Ok(left)
}

/// The bytes of the names in `folders`, the library's, that are a file here
/// anyway (`Names::twice`).
pub(crate) fn counted_twice(paths: &Paths, folders: &Folders) -> u64 {
    names_beside(paths, folders).twice
}

/// The names there are in every home, beside the videos kept.
#[derive(Default)]
struct Names {
    /// The bytes of those that are a file here anyway: another name of a
    /// video that's still kept, or a second one of a video that's gone. They
    /// take no space, though each has the whole file's length.
    twice: u64,
    /// How many videos are only there: no longer kept.
    apart: usize,
}

fn names_beside(paths: &Paths, folders: &Folders) -> Names {
    let mut names = Names::default();
    // The kept and received files named for a VOD, as its folder of names is.
    let kept = |id: &OsStr| -> Vec<PathBuf> {
        let homes = id.to_str().and_then(|id| id.parse().ok()).map(|id| paths.homes_left(id)).unwrap_or_default();
        let files = homes.iter().flat_map(|home| [home.media(), home.received()]).flat_map(|dir| files_in(&dir));
        files.filter(|file| file.file_stem() == Some(id)).collect()
    };
    for dir in folders.of(Home::given).iter().filter(|dir| is_folder(dir)).flat_map(|dir| files_in(dir)) {
        let mut here = dir.file_name().map(kept).unwrap_or_default();
        for name in videos_in(&dir) {
            if here.iter().any(|file| same_file(file, &name)) {
                names.twice += fs::symlink_metadata(&name).map_or(0, |m| m.len());
            } else {
                names.apart += 1;
                here.push(name);
            }
        }
    }
    names
}

/// The videos in folder `dir` of names; none in one that's a link. (A file
/// manager may have put a file of its own there.)
fn videos_in(dir: &Path) -> Vec<PathBuf> {
    let is_video =
        |path: &PathBuf| crate::local::is_media(path) && fs::symlink_metadata(path).is_ok_and(|m| m.is_file());
    if is_folder(dir) { files_in(dir).into_iter().filter(is_video).collect() } else { Vec::new() }
}

#[cfg(test)]
mod tests;
