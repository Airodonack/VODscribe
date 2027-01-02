//! "Delete all VODscribe data" (Settings): everything the app made or
//! downloaded goes, and it starts again as new. The most destructive thing
//! the app does, so what stays is settled first, and where the two pull
//! apart, a file of the user's staying comes before one of the app's going:
//!
//! - A file goes only if the library's rows say it's the app's (its videos
//!   and clips), or the list of the clips' files that new ones replaced does
//!   (`Paths::replaced`: one kept for an undo is in no clip), or if it's
//!   directly in one of the app's folders under a name only the app gives
//!   there (`picture`, `levels`...). Only the GPU add-on's folder and yt-dlp's
//!   cache (`tools::yt_dlp_cache`), whose names are their makers', are taken
//!   whole. Any other file stays: so does a copy of the library this version
//!   doesn't make (`Why::Copy`).
//! - A video added from this computer stays. One inside the app's own
//!   folders has to be moved out first (`blocked`): the next starts' tidying
//!   couldn't tell it from the app's, its library gone.
//! - Symbolic links aren't followed. One in place of a folder of the app's
//!   is refused (`blocked`), as what it leads to can't be deleted.
//! - The folders VODs and edits have of their own (`homes`) are gone through
//!   as they're found on the disk (`Paths::folders`): it's done before the
//!   library, which says whose each is, is opened.
//! - A clip's file another app was given stays, as when its clip is deleted
//!   (`Db::clip_handed_out`): a project may use it. So does any file in the
//!   clips folder the library doesn't say is its own to delete. And so does a
//!   VOD's video another app was given (`given`), and any video in the folders
//!   they're given from.
//! - A library set aside as it wouldn't open can't be asked: its videos,
//!   clips and work files stay.
//! - What's in a newer version's folder (`Paths::newer_folders`), left when
//!   its library was replaced by one from before it, stays: this version
//!   can't tell a file of the user's there from the app's.
//! - 0.7.1's clip folder (`Paths::old_clips`) isn't the app's own.
//!
//! Each is asked again just before its file is deleted (`Guard`). What
//! stays is said before it's confirmed (`list`) and after (`Outcome`).
//!
//! It's done as the app starts, before anything opens the library: no job
//! runs then, and nothing has a file open. What the user confirmed is kept
//! in one file (`Paths::erasing`), with all that the library had to say of
//! what stays, as the library is the first to go (`ask`). The next start does
//! it (`resume`), then a new library is made (`Resumed::finish`), then what
//! the web view keeps is cleared (`Resumed::web_cleared`). Killed at any
//! point, the start after goes on from there:
//!
//! - Asked, the library's file still in its place: nothing has gone. It's
//!   moved to `Paths::db_erasing` in one rename. If it can't be (another
//!   app has it open), it was asked too long ago (`EXPIRES`), or the library
//!   has changed since (a version that doesn't know of this was used
//!   meanwhile), nothing goes at all, then or later (`withdraw`).
//! - The library moved: there's no going back. What's left goes.
//! - A new library already in its place (made by such a version, or by this
//!   one when how far it had come couldn't be written): its files have the
//!   names the old one's had, so nothing more is deleted.
//! - All gone, the new library to be told where its ids start
//!   (`Step::Renewing`), then the web view to be cleared
//!   (`Step::Clearing`): of the old library's files, only those that
//!   couldn't be deleted are tried again, and only while they're the same.
//!   Each start tells the new library again, as a power cut may undo that.
//! - What's left, if anything, is said at each start till the user has seen
//!   it (`Step::Telling`, `Resumed::seen`).

use std::collections::{BTreeMap, HashSet};
use std::fs::Metadata;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::Paths;
use crate::db::{Db, VideoLeft, handed_out};
use crate::given;
use crate::homes::{Folders, Home};
use crate::library::{inside, may_take, named_inside};

/// Which folders and names `Erasure::find` knows, written with what's asked:
/// one asked of a version with others isn't this one's to go on with.
const LAYOUT: u32 = 2;

/// How long after it was asked the library may still change: the app it was
/// asked of quitting.
const QUITTING: Duration = Duration::from_secs(60);

/// How long after it was asked a start still does it. The app restarts at
/// once; one that didn't, or whose folder was put back from a backup, isn't
/// to delete everything days later.
const EXPIRES: Duration = Duration::from_secs(10 * 60);

/// How long a start waits for the app it was asked of to be gone: on macOS
/// that one is there still, and may be writing a file, as this one starts.
#[cfg(unix)]
const CLOSING: Duration = Duration::from_secs(5);

/// How many times a file that can't be deleted (or moved) is tried again, a
/// tenth of a second apart: on Windows one can't be while something has it
/// open, as the app that's just quit may for a moment (in the specs, nothing
/// that lets go of it).
fn tries() -> u32 {
    if !cfg!(windows) || cfg!(test) { 0 } else { 50 }
}

/// What file managers write in any folder they show: no one's file.
const FILE_MANAGERS: [&str; 3] = [".DS_Store", "Thumbs.db", "desktop.ini"];

/// How far it has come.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "lowercase")]
enum Step {
    Asked,
    Deleting,
    Renewing,
    Clearing,
    Telling,
    /// Seen by the user: what couldn't be deleted is still tried at each start.
    Told,
}

/// What was asked, and what the library said of it then (`Paths::erasing`).
#[derive(Serialize, Deserialize, Clone, Debug)]
struct Erasure {
    layout: u32,
    step: Step,
    /// The folders it was asked for: a copy of them elsewhere, with this
    /// file in it, is another library.
    root: String,
    local: String,
    /// When it was asked, in milliseconds since 1970, and of which process.
    at: u64,
    process: u32,
    /// The videos the library has as downloaded, or received from another
    /// app's drop, and their names no other app has.
    videos: HashSet<PathBuf>,
    /// The videos themselves another app was given: they stay. (None in what
    /// a version before this asked, which `read` may still go on with.)
    #[serde(default)]
    given: HashSet<PathBuf>,
    /// The files in the clips folders that go: those the library has as its
    /// clips' and edits', and those new ones replaced (`replaced`), none that
    /// another app was given.
    clips: HashSet<PathBuf>,
    /// The makes under way (`<clip>-<make>`): whole perhaps by the time the
    /// app has quit, but in no clip, and so given to no one.
    makes: HashSet<String>,
    /// The VODs whose video was downloading (`VideoLeft::Downloading`): the
    /// whole files a download has on their way to one of them go
    /// (`pipeline::on_its_way`), those there only by the time the app has
    /// quit too.
    downloading: HashSet<i64>,
    /// The videos added from this computer, which stay wherever they are.
    spared: Vec<PathBuf>,
    /// Where the new library's ids start, as an id is never used again: a
    /// file that stays is named for one.
    next_vod: i64,
    next_clip: i64,
    /// What couldn't be deleted, and what stays.
    left: Vec<Left>,
    stays: Vec<Stays>,
    /// What an earlier time still had to try, or to say, as it was noted:
    /// taken back, this one leaves that in its place (`withdraw`).
    earlier: Option<Box<Erasure>>,
}

/// The part of an `Erasure` that every version's has.
#[derive(Deserialize)]
struct Asked {
    layout: u32,
    root: String,
    local: String,
    #[serde(default)]
    step: serde_json::Value,
}

/// A file that couldn't be deleted, as it was then: one changed or replaced
/// since is another file, and stays.
#[derive(Serialize, Deserialize, Clone, Debug)]
struct Left {
    path: PathBuf,
    size: u64,
    modified: u64,
    /// Why it couldn't be, in the system's words.
    error: String,
    /// The new library's settings and tools are the same file, so it's in
    /// use again: not tried at later starts, only when the user asks.
    in_use: bool,
}

/// Why a file (or a link) in the app's folders stays.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "lowercase")]
pub enum Why {
    /// A clip's or an edit's file, or a VOD's video, that another app may use.
    Given,
    /// 0.7.1's clips, in the Videos folder.
    Old,
    /// Of a library set aside: its videos can't be told from the user's.
    Aside,
    /// Beside the library, and named like one.
    Copy,
    /// A symbolic link.
    Link,
    /// A video added from this computer.
    Added,
    /// A folder that can't be looked in, whatever it holds.
    Unreadable,
    /// Not a file VODscribe is known to have made.
    Other,
}

/// What stays in one folder, for one reason: the file (or link) itself where
/// it's one, the folder where there are more.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
struct Stays {
    path: PathBuf,
    files: usize,
    bytes: u64,
    why: Why,
}

/// What a file is, as the user is told of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    Library,
    Videos,
    Clips,
    Tools,
    Settings,
    Aside,
}

/// A file that goes.
#[derive(Debug)]
struct Goes {
    path: PathBuf,
    part: Part,
    bytes: u64,
    id: FileId,
}

/// A file that stays, and the folder it's counted in.
#[derive(Debug)]
struct Kept {
    path: PathBuf,
    of: PathBuf,
    bytes: u64,
    /// None for a link, or a folder.
    id: Option<FileId>,
    why: Why,
}

/// What's in the app's folders: what goes, what stays, and the folders to
/// remove once they're empty, each before the one it's in.
#[derive(Default, Debug)]
struct Found {
    goes: Vec<Goes>,
    stays: Vec<Kept>,
    folders: Vec<PathBuf>,
}

/// What "Delete all VODscribe data" would delete, for the page to list
/// before it's confirmed.
#[derive(Serialize, Debug, Default, PartialEq, Eq)]
pub struct Listing {
    /// What has to be seen to before anything can be deleted, a line each:
    /// `ask` refuses while there's any.
    pub blocked: Vec<String>,
    pub vods: usize,
    pub clips: usize,
    pub edits: usize,
    /// Bytes of the library: its file, the copies kept before upgrades, and
    /// its pictures, waveforms and chat images.
    pub library: u64,
    /// Bytes of the videos downloaded, or received from other apps' drops.
    pub videos: u64,
    /// Bytes of the files made of clips and edits.
    pub made: u64,
    /// Bytes of the speech models, the tools and the GPU add-on.
    pub tools: u64,
    /// The libraries set aside as they wouldn't open (`db::set_aside`), and
    /// the bytes of theirs that go.
    pub aside: usize,
    pub aside_bytes: u64,
    /// Bytes of all that goes.
    pub total: u64,
    /// The videos added from this computer, which stay.
    pub added: usize,
    /// The clips' and edits' files, and the VODs' videos, that stay, as other
    /// apps may use them.
    pub given: usize,
    pub given_bytes: u64,
    /// Whether there are clips in 0.7.1's folder, which stay.
    pub old_clips: bool,
    /// What else stays in the app's folders.
    pub others: Vec<Staying>,
}

/// What stays in one folder, for the page to say (`Stays`).
#[derive(Serialize, Debug, Clone, PartialEq, Eq)]
pub struct Staying {
    pub path: String,
    pub files: usize,
    pub bytes: u64,
    pub why: Why,
}

/// A file that couldn't be deleted, for the page to say (`Left`).
#[derive(Serialize, Debug, Clone, PartialEq, Eq)]
pub struct Undeleted {
    pub path: String,
    pub error: String,
}

/// How a start's deleting ended, for the page to say.
#[derive(Serialize, Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    /// Whether the data is gone, but for what follows.
    pub deleted: bool,
    /// Whether any of it is.
    pub begun: bool,
    /// Why nothing was, or why it stopped.
    pub note: Option<String>,
    /// What couldn't be deleted.
    pub left: Vec<Undeleted>,
    /// What stays.
    pub stays: Vec<Staying>,
    /// Whether what the web view keeps (the sites' players' cookies) isn't
    /// cleared: if it couldn't be, the next start tries again.
    pub web: bool,
}

impl Outcome {
    /// Whether all of the app's data is gone, and that's all there is to say.
    pub fn is_all(&self) -> bool {
        self.deleted && self.note.is_none() && self.left.is_empty() && self.stays.is_empty() && !self.web
    }
}

/// What a start found asked, and did (`resume`): the app keeps it while it
/// runs, for what's still to be done and said.
#[derive(Debug)]
pub struct Resumed {
    /// What was asked. Where it stopped (`note`) it's only for the new
    /// library's ids (`finish`); none if nothing was deleted.
    erasure: Option<Erasure>,
    note: Option<String>,
    begun: bool,
}

impl Erasure {
    /// What the library `db` at `paths` says goes and stays, now.
    fn of(paths: &Paths, db: &Db) -> Result<Self> {
        let (received, spared) = local_videos(paths, db)?;
        let noted = Erasure::read(paths);
        let earlier = noted.and_then(|e| if e.step >= Step::Clearing { Some(Box::new(e)) } else { e.earlier });
        let mut erasure = Erasure {
            layout: LAYOUT,
            step: Step::Asked,
            root: paths.root.to_string_lossy().into_owned(),
            local: paths.local.to_string_lossy().into_owned(),
            at: millis(SystemTime::now()),
            process: std::process::id(),
            videos: received.into_iter().collect(),
            given: HashSet::new(),
            clips: HashSet::new(),
            makes: HashSet::new(),
            downloading: HashSet::new(),
            spared,
            next_vod: next(db, "vod_ids")?,
            next_clip: next(db, "clip_ids")?,
            // An earlier time's, which no library has to say it's its own any more.
            left: earlier.as_ref().map(|e| e.left.clone()).unwrap_or_default(),
            stays: Vec::new(),
            earlier,
        };
        type Video = (i64, Option<String>, Option<String>);
        let mut stmt = db.conn.prepare("SELECT id, video_ext, media_path FROM vods")?;
        let videos: Vec<Video> =
            stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<rusqlite::Result<_>>()?;
        let ids: Vec<i64> = videos.iter().map(|(id, ..)| *id).collect();
        for (id, ext, kept) in videos {
            erasure.videos.extend(ext.map(|ext| paths.source_video(id, &ext)));
            // Where versions before 0.7.5 kept it, if it couldn't be moved since.
            erasure.videos.extend(kept.map(PathBuf::from).filter(|f| may_take(f, &paths.shared().media())));
        }
        // Those the app was deleting, or downloading, as `pipeline::own_media`
        // has them.
        let mut stmt = db.conn.prepare("SELECT id FROM vods WHERE video_left IS NOT NULL")?;
        let left: Vec<i64> = stmt.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
        for id in left {
            match db.video_left(id)? {
                Some(VideoLeft::Deleting(ext)) => erasure.videos.extend([paths.source_video(id, &ext)]),
                Some(VideoLeft::Moved(name)) => erasure.videos.extend([paths.source_video_moved(&name)]),
                Some(VideoLeft::Downloading(placed)) => {
                    erasure.videos.extend(placed.map(|ext| paths.source_video(id, &ext)));
                    erasure.downloading.insert(id);
                }
                None => {}
            }
        }
        // As deleting the video does (`given`): the names no other app took go
        // with it, and what one was given stays, the app's file itself too.
        for id in ids {
            let deleting = match db.video_left(id)? {
                Some(VideoLeft::Deleting(ext)) => Some(paths.source_video(id, &ext)),
                Some(VideoLeft::Moved(name)) => Some(paths.source_video_moved(&name)),
                Some(VideoLeft::Downloading(_)) | None => None,
            };
            for file in given::own_video(db, id)?.into_iter().chain(deleting) {
                let names = given::untaken(db, paths, id, &file)?;
                erasure.videos.extend(names.into_iter().filter(|name| name.to_str().is_some()));
            }
            for file in given::given_away(db, paths, id)? {
                erasure.videos.remove(&file);
                erasure.given.insert(file);
            }
        }

        type Render = (i64, Option<String>, Option<i64>, Option<String>, i64);
        let mut stmt = db.conn.prepare("SELECT clip_id, file_ext, make, file_path, handed_out FROM renders")?;
        let renders: Vec<Render> = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?
            .collect::<rusqlite::Result<_>>()?;
        erasure.clips.extend(replaced(paths));
        for (id, ext, make, old, mark) in renders {
            erasure.makes.insert(format!("{id}-{}", make.unwrap_or(0) + 1));
            let Some(file) = crate::db::clip_file_of(paths, id, ext, make, old).map(PathBuf::from) else { continue };
            // (Its own file, given to another app, perhaps as a new one was
            // about to replace it.)
            if mark == handed_out::OWN_FILE {
                erasure.clips.remove(&file);
                continue;
            }
            if !paths.clips_with(&file).is_some_and(|dir| may_take(&file, &dir)) {
                continue;
            }
            if mark == handed_out::NOBODY {
                // The names no other app took, as deleting the clip deletes
                // them: only those that are this file. An earlier make may
                // have left one that another app did take.
                let is_it = |name: &PathBuf| name.to_str().is_some() && same_file(name, &file);
                for dir in paths.clip_names_left(id).iter().filter(|dir| is_folder(dir)) {
                    erasure.clips.extend(entries(dir).into_iter().filter(is_it));
                }
            }
            erasure.clips.insert(file);
        }
        Ok(erasure)
    }

    /// What's asked at `paths`, or how far it's come; none if nothing is, or
    /// it's of another folder, or another version's (but an older one's that
    /// has deleted all it will: the rest doesn't go by its folders).
    fn read(paths: &Paths) -> Option<Self> {
        let at = paths.erasing();
        let bytes = if is_file(&at) { std::fs::read(at).ok()? } else { return None };
        let erasure: Erasure = serde_json::from_slice(&bytes).ok()?;
        let known = erasure.layout == LAYOUT || (erasure.layout < LAYOUT && erasure.step >= Step::Renewing);
        (known && is_for(paths, &erasure.root, &erasure.local)).then_some(erasure)
    }

    /// Writes it whole or not at all, and to the disk before anything it
    /// says is done.
    fn write(&self, paths: &Paths) -> Result<()> {
        let at = paths.erasing();
        let part = part_of(&at);
        // (One there already may be a link.)
        let mut file = crate::fresh::create_fresh(&part)?;
        file.write_all(&serde_json::to_vec(self)?)?;
        crate::db::sync(&file)?;
        drop(file);
        std::fs::rename(&part, &at)?;
        #[cfg(unix)]
        crate::db::sync(&std::fs::File::open(&paths.local)?)?;
        Ok(())
    }

    /// `write`, where failing to is no reason to stop: the next start goes
    /// on from what was written last.
    fn note(&self, paths: &Paths) {
        if let Err(e) = self.write(paths) {
            eprintln!("Deleting everything: noting how far it's come: {e:#}");
        }
    }

    /// Why it isn't to be done after all, if it isn't.
    fn refused(&self, paths: &Paths) -> Option<String> {
        let now = millis(SystemTime::now());
        let (since, ahead) = (now.saturating_sub(self.at), self.at.saturating_sub(now));
        if since > EXPIRES.as_millis() as u64 || ahead > QUITTING.as_millis() as u64 {
            return Some("VODscribe didn't start again soon enough after you asked. You can ask again.".into());
        }
        if !is_file(&paths.db()) {
            return Some("The library's file isn't where it was.".into());
        }
        // Used meanwhile, so what's there now isn't what was confirmed.
        let until = self.at.saturating_add(QUITTING.as_millis() as u64);
        let changed = [paths.db(), beside(&paths.db(), "-wal")]
            .iter()
            .filter_map(|p| std::fs::metadata(p).ok()?.modified().ok())
            .any(|changed| millis(changed) > until);
        changed.then(|| "Your library has changed since you asked. You can ask again.".into())
    }

    /// What's in the app's folders at `paths`: what goes, and what stays.
    fn find(&self, paths: &Paths) -> Found {
        let guard = Guard::new(paths, &self.spared);
        let mut finder = Finder { guard, given: &self.given, seen: HashSet::new(), found: Found::default() };
        let folders = paths.folders();
        finder.library(paths, &folders, None, self.next_vod, self.next_clip);
        for video in &self.videos {
            finder.file(video, Part::Videos);
        }
        // (Only a name that says its height: one that doesn't may be someone's
        // own, put there since the download began.)
        let on_its_way = |n: &str| crate::pipeline::on_its_way(n).is_some_and(|id| self.downloading.contains(&id));
        finder.each(folders.of(Home::media), Part::Videos, &on_its_way);
        finder.named(&paths.work(), Part::Library, &|n| work(n, self.next_vod));
        for clip in &self.clips {
            finder.file(clip, Part::Clips);
        }
        let made = |n: &str| n.split('.').next().is_some_and(|s| self.makes.contains(s));
        finder.each(folders.of(Home::clips), Part::Clips, &made);
        let clips: HashSet<PathBuf> = folders.of(Home::clips).into_iter().collect();
        let names: HashSet<&Path> =
            self.clips.iter().filter_map(|c| c.parent()).filter(|dir| !clips.contains(*dir)).collect();
        finder.found.folders.extend(names.into_iter().map(Path::to_path_buf));
        // The same for the videos' names.
        let given: HashSet<PathBuf> = folders.of(Home::given).into_iter().collect();
        let names: HashSet<&Path> = self.videos.iter().filter_map(|v| v.parent()).collect();
        let names = names.into_iter().filter(|dir| dir.parent().is_some_and(|dir| given.contains(dir)));
        finder.found.folders.extend(names.map(Path::to_path_buf));

        finder.file(&paths.db_erasing(), Part::Library);
        for file in [paths.settings(), paths.choices(), paths.playable(), paths.layers()] {
            finder.file(&file.with_extension("tmp"), Part::Settings);
            finder.file(&file, Part::Settings);
        }
        for before in ["settings-broken-", "layers-broken-", "choices-broken-"] {
            finder.named(&paths.root, Part::Settings, &|n| dated(n, before, ".json"));
        }
        // The clips' files being replaced (desktop files.rs), and what writing
        // its lists leaves.
        let (left, replaced) = (paths.leftovers(), paths.replaced());
        for file in [left.with_extension("json.part"), replaced.with_extension("json.part"), replaced] {
            finder.file(&file, Part::Library);
        }
        let filter = paths.annotations_filter();
        for file in [filter.with_extension("etag"), filter.with_extension("part"), filter] {
            finder.file(&file, Part::Library);
        }
        // (Where versions before 0.7.5 kept them too: one opened on this
        // library since has made them there again.)
        let ([lists, images], files) = paths.before_cache();
        for file in &files {
            finder.file(file, Part::Library);
        }
        for (images, lists) in [(paths.emotes(), paths.cache_word_emotes()), (images, lists)] {
            finder.named(&images, Part::Library, &crate::emotes::is_ours);
            finder.named(&lists, Part::Library, &crate::word_emotes::is_ours);
        }
        finder.tools(paths);
        for left in self.left.iter().filter(|l| l.is_there()) {
            finder.file(&left.path, Part::Library);
        }
        finder.rest(paths, None);
        finder.found.folders.extend(folders.own());
        finder.found.folders.extend(own_folders(paths));

        for name in set_aside(paths) {
            let aside = paths.aside(&name);
            let folders = aside.folders();
            finder.library(&aside, &folders, Some(Part::Aside), i64::MAX, i64::MAX);
            for file in [aside.leftovers(), aside.replaced()] {
                finder.file(&file, Part::Aside);
            }
            finder.rest(&aside, Some(&aside));
            finder.found.folders.extend(folders.own());
            finder.found.folders.extend(own_folders(&aside));
            finder.found.folders.extend([aside.local, aside.root]);
        }
        for file in set_aside_files(paths) {
            for file in ["", "-wal", "-shm"].map(|suffix| beside(&file, suffix)) {
                finder.file(&file, Part::Aside);
            }
        }
        finder.beside_library(paths);
        // The files the app was already deleting (`Paths::leftovers`) are
        // left listed: the new library's start goes on trying them. So are
        // the copies cut short in the user's folders (`Paths::copies_out`),
        // which that start takes away, and the list then.
        finder.found
    }

    /// Tries what couldn't be deleted again, but what the new library uses
    /// too only if `all` says so. The library open now, `db`, may have one
    /// as a video of the user's by now: that one stays. So do all if it's
    /// the old library, put back since: they may be its own again, and
    /// there's nothing more to say of a deleting that was undone.
    fn delete_left(&mut self, paths: &Paths, db: &Db, all: bool) {
        // (The new one's ids start after the old one's.)
        let old = "SELECT EXISTS (SELECT 1 FROM vods WHERE id < ?1) OR EXISTS (SELECT 1 FROM clips WHERE id < ?2)";
        let put_back = db.conn.query_row(old, [self.next_vod, self.next_clip], |r| r.get::<_, bool>(0));
        let Ok(put_back) = put_back else { return };
        if put_back {
            self.left.clear();
            self.stays.clear();
            self.step = Step::Told;
            return;
        }
        self.left.retain(Left::is_there);
        if self.left.is_empty() {
            return;
        }
        let Ok((_, spared)) = local_videos(paths, db) else { return };
        let guard = Guard::new(paths, &spared);
        self.left.retain_mut(|left| {
            if std::fs::symlink_metadata(&left.path).is_ok_and(|m| guard.spared.has(&left.path, &m)) {
                return false;
            }
            if left.in_use && !all {
                return true;
            }
            match guard.delete(&left.path) {
                Ok(()) => false,
                Err(e) => {
                    left.error = e.to_string();
                    true
                }
            }
        });
    }
}

/// What may be deleted, asked as it's listed and again just before each
/// file is deleted: something may have changed meanwhile.
struct Guard {
    /// The app's own folders: nothing outside them goes.
    roots: [PathBuf; 2],
    /// The GPU add-on's folders, where the app itself makes links (its
    /// libraries' other names).
    addon: [PathBuf; 2],
    spared: Spared,
}

impl Guard {
    fn new(paths: &Paths, spared: &[PathBuf]) -> Self {
        Guard {
            roots: [paths.root.clone(), paths.local.clone()],
            addon: addon_folders(paths),
            spared: Spared::of(paths, spared),
        }
    }

    /// Whether what's at `path`, which `meta` is, may go: a file of its own,
    /// in the app's folders by its name and on disk, that isn't a video
    /// added from this computer; or a link the app made.
    fn takes(&self, path: &Path, meta: &Metadata) -> bool {
        if meta.is_file() {
            return self.roots.iter().any(|root| may_take(path, root)) && !self.spared.has(path, meta);
        }
        // (Its folder is asked, not what it leads to, which may be gone.)
        meta.file_type().is_symlink()
            && self.addon.iter().any(|dir| named_inside(path, dir))
            && path.parent().is_some_and(|dir| self.roots.iter().any(|root| inside(dir, root)))
    }

    /// Deletes the file at `path`, if it's there and still may go.
    fn delete(&self, path: &Path) -> std::io::Result<()> {
        let gone = |e: std::io::Error| if e.kind() == std::io::ErrorKind::NotFound { Ok(()) } else { Err(e) };
        let meta = match std::fs::symlink_metadata(path) {
            Ok(meta) => meta,
            Err(e) => return gone(e),
        };
        if !self.takes(path, &meta) {
            return Err(std::io::Error::other("it changed while VODscribe was deleting, so it was left alone"));
        }
        std::fs::remove_file(path).or_else(gone)
    }

    /// Deletes `files`; those that couldn't be, and why.
    fn delete_all(&self, files: Vec<Goes>) -> Vec<(Goes, std::io::Error)> {
        let delete = |file: Goes| self.delete(&file.path).err().map(|e| (file, e));
        let mut left: Vec<(Goes, std::io::Error)> = files.into_iter().filter_map(delete).collect();
        for _ in 0..tries() {
            if left.is_empty() {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
            left = left.into_iter().filter_map(|(file, _)| delete(file)).collect();
        }
        left
    }
}

/// The videos added from this computer: their paths as they are on disk,
/// and which files they are, as a folder may be there twice (a bind mount)
/// and a path may differ from another only in case.
struct Spared {
    paths: HashSet<PathBuf>,
    ids: HashSet<FileId>,
}

impl Spared {
    fn of(paths: &Paths, videos: &[PathBuf]) -> Self {
        let id = |p: &PathBuf| std::fs::metadata(p).ok().filter(Metadata::is_file).map(|m| file_id(&m));
        let near: Vec<&PathBuf> = videos.iter().filter(|video| may_be_inside(paths, video)).collect();
        Spared { paths: near.iter().map(|p| real(p)).collect(), ids: near.into_iter().filter_map(id).collect() }
    }

    fn has(&self, path: &Path, meta: &Metadata) -> bool {
        self.ids.contains(&file_id(meta)) || (!self.paths.is_empty() && self.paths.contains(&real(path)))
    }
}

/// Whether `video`, added from this computer, may be in the app's folders,
/// and so is looked at. One the library has on another computer
/// (`local::is_remote`) isn't, unless they're on one too: it stays whatever
/// goes here, and looking could sign the user in to someone else's server.
fn may_be_inside(paths: &Paths, video: &Path) -> bool {
    use crate::local::is_remote;
    !is_remote(video) || is_remote(&paths.root) || is_remote(&paths.local)
}

/// Goes through the app's folders for what goes and what stays (`Erasure::find`).
struct Finder<'a> {
    guard: Guard,
    /// `Erasure::given`.
    given: &'a HashSet<PathBuf>,
    /// Each file (or link) that goes.
    seen: HashSet<PathBuf>,
    found: Found,
}

impl Finder<'_> {
    /// The library that `paths` lays out, its homes' folders on the disk
    /// being `folders`, its files counted as `part`, or each as what it is:
    /// its own file, and what's named for its VODs and clips, whose ids are
    /// below `vods` and `clips`. Not what may be a video of the user's by its
    /// name.
    fn library(&mut self, paths: &Paths, folders: &Folders, part: Option<Part>, vods: i64, clips: i64) {
        let library = part.unwrap_or(Part::Library);
        for file in ["", "-wal", "-shm"].map(|suffix| beside(&paths.db(), suffix)) {
            self.file(&file, library);
        }
        self.named(&paths.root, library, &crate::db::is_copy);
        for dir in trashed(paths).iter().filter(|dir| name(dir).is_some_and(|n| is_id(n, vods))) {
            self.named(dir, part.unwrap_or(Part::Videos), &number);
        }
        self.each(folders.of(Home::thumbs), library, &|n| picture(n, vods));
        self.each(folders.of(Home::peaks), library, &|n| levels(n, vods));
        self.each(folders.of(Home::storyboards), library, &|n| storyboard(n, vods));
        self.each(folders.of(Home::clip_thumbs), library, &|n| clip_picture(n, clips));
        let videos = part.unwrap_or(Part::Videos);
        self.each(folders.of(Home::footage), videos, &|n| footage(n, vods));
        self.each(folders.of(Home::media), videos, &|n| unfinished_video(n, vods));
        self.each(folders.of(Home::received), videos, &|n| settling(n, vods));
        // The note last: a start killed partway finds what's left by it.
        let (arriving, note) = (paths.received_incoming(), paths.received_incoming_note());
        let shared = paths.shared();
        if is_file(&note) && !is_link(&shared.media()) && !is_link(&shared.received()) {
            self.named(&arriving, videos, &|n| !note.ends_with(n));
            self.file(&note, videos);
        }
        let made = part.unwrap_or(Part::Clips);
        self.each(folders.of(Home::clips), made, &|n| unfinished_clip(n, clips));
        for clips_dir in folders.of(Home::clips).iter().filter(|dir| is_folder(dir)) {
            for dir in entries(clips_dir).iter().filter(|d| name(d).is_some_and(|n| is_id(n, clips))) {
                // A copy, or a link, being put under a name it's handed out by.
                self.named(dir, made, &|n| n.starts_with('.') && n.ends_with(".part"));
            }
        }
    }

    /// The speech models, the tools and the GPU add-on.
    fn tools(&mut self, paths: &Paths) {
        let models = paths.models();
        for spec in [&crate::model::CPU_MODEL, &crate::model::GPU_MODEL] {
            for dir in [crate::model::staging_dir(&models, spec), crate::model::model_dir(&models, spec)] {
                for file in spec.files.iter().map(|f| dir.join(f.name)) {
                    self.file(&crate::net::part_of(&file), Part::Tools);
                    // Where versions before 0.7.4 downloaded it (`model::install`).
                    self.file(&file.with_extension("part"), Part::Tools);
                    self.file(&file, Part::Tools);
                }
                self.found.folders.push(dir);
            }
        }
        // Left, the new library would take the download as asked for, or as canceled.
        self.file(&crate::model::asked_mark(&models), Part::Tools);
        self.file(&crate::model::turned_down_mark(&models), Part::Tools);
        let bin = paths.bin();
        for program in ["yt-dlp", "ffmpeg", "deno"] {
            self.file(&crate::deps::managed_path(&bin, program), Part::Tools);
            // Being downloaded or unpacked, or replaced as it ran, which build
            // it is, and which isn't to replace it (deps.rs).
            for beside in ["new", "part", "download", "download.part", "old", "json", "turned-down"] {
                self.file(&bin.join(format!("{program}.{beside}")), Part::Tools);
            }
        }
        self.whole(&crate::tools::yt_dlp_cache(&bin));
        for dir in addon_folders(paths) {
            self.whole(&dir);
        }
    }

    /// Every file under `dir`, the GPU add-on's: its files' names are their
    /// makers', and there's nothing of the user's to put there.
    fn whole(&mut self, dir: &Path) {
        if !is_folder(dir) {
            return;
        }
        for path in entries(dir) {
            if is_folder(&path) {
                self.whole(&path);
            } else {
                self.file(&path, Part::Tools);
            }
        }
        self.found.folders.push(dir.to_path_buf());
    }

    /// `named`, in each of `dirs`.
    fn each(&mut self, dirs: Vec<PathBuf>, part: Part, ours: &dyn Fn(&str) -> bool) {
        for dir in dirs {
            self.named(&dir, part, ours);
        }
    }

    /// The files directly in folder `dir` whose name `ours` says the app gave.
    fn named(&mut self, dir: &Path, part: Part, ours: &dyn Fn(&str) -> bool) {
        if !is_folder(dir) {
            return;
        }
        for path in entries(dir) {
            if name(&path).is_some_and(ours) {
                self.file(&path, part);
            }
        }
    }

    /// The file at `path`, if there's one: it goes, if it may (`Guard`).
    fn file(&mut self, path: &Path, part: Part) {
        let Ok(meta) = std::fs::symlink_metadata(path) else { return };
        if self.guard.takes(path, &meta) && self.seen.insert(path.to_path_buf()) {
            self.found.goes.push(Goes { path: path.to_path_buf(), part, bytes: meta.len(), id: file_id(&meta) });
        }
    }

    /// What stays of the library `paths` lays out (`aside`, if it's one set
    /// aside): all that's in its folders and doesn't go. A newer version's
    /// folder may have one for each clip, so it's said as a whole.
    fn rest(&mut self, paths: &Paths, aside: Option<&Paths>) {
        let ([_, old_emotes], _) = paths.before_cache();
        let shared = paths.shared();
        let folders = [
            shared.media(),
            shared.clips(),
            shared.footage(),
            paths.work(),
            shared.thumbs(),
            shared.peaks(),
            shared.storyboards(),
            shared.clip_thumbs(),
            paths.sources(),
            paths.edits(),
            paths.trash(),
            paths.cache(),
            old_emotes,
            paths.models(),
            paths.bin(),
        ];
        for folder in folders.iter().chain(&addon_folders(paths)) {
            self.stays(folder, paths, aside);
        }
        for folder in paths.newer_folders() {
            self.stays(&folder, paths, aside);
            self.found.folders.push(folder);
        }
    }

    /// What stays beside the library that may hold what it did, or be taken
    /// for a file of the app's: any other library file, by its name (one the
    /// user copied, or what a copy cut short leaves), and links. Not what
    /// else is kept there: on Linux the web view has a database of its own
    /// (`hsts-storage.sqlite`).
    fn beside_library(&mut self, paths: &Paths) {
        let mut all = entries(&paths.root);
        if paths.local != paths.root {
            all.extend(entries(&paths.local));
        }
        for path in all {
            let Ok(meta) = std::fs::symlink_metadata(&path) else { continue };
            let link = meta.file_type().is_symlink();
            let named = path.file_name().unwrap_or_default().to_string_lossy().to_ascii_lowercase();
            let library = meta.is_file() && named.contains("library") && named.contains(".sqlite");
            let known = self.seen.contains(&path) || self.found.stays.iter().any(|kept| kept.path == path);
            if known || !(link || library) {
                continue;
            }
            let why = if link { Why::Link } else { Why::Copy };
            let (bytes, id) = if link { (0, None) } else { (meta.len(), Some(file_id(&meta))) };
            self.found.stays.push(Kept { of: path.clone(), path, bytes, id, why });
        }
    }

    /// `path`, in one of the app's folders at `paths`, and all under it.
    fn stays(&mut self, path: &Path, paths: &Paths, aside: Option<&Paths>) {
        let Ok(meta) = std::fs::symlink_metadata(path) else { return };
        if meta.is_dir() {
            if can_read(path) {
                return entries(path).iter().for_each(|p| self.stays(p, paths, aside));
            }
            let path = path.to_path_buf();
            self.found.stays.push(Kept { of: path.clone(), path, bytes: 0, id: None, why: Why::Unreadable });
            return;
        }
        if self.seen.contains(path) || name(path).is_some_and(|n| FILE_MANAGERS.contains(&n)) {
            return;
        }
        // Files other apps may have are told of in one line for all that have a
        // folder of their VOD's, and one for the edits', not one for each.
        let around = [paths.sources(), paths.edits()].into_iter().find(|dir| path.starts_with(dir));
        // (Not in a library set aside, which can't be asked which are.)
        let named = || aside.is_none() && paths.given_with(path).is_some() && crate::local::is_media(path);
        let video = (self.given.contains(path) || named()).then(|| paths.shared().media());
        let given = paths.clips_with(path).filter(|_| is_clips(path)).or(video).map(|dir| around.unwrap_or(dir));
        let newer = paths.newer_folders().into_iter().find(|dir| path.starts_with(dir));
        let (why, of) = if meta.file_type().is_symlink() {
            (Why::Link, path)
        } else if self.guard.spared.has(path, &meta) {
            (Why::Added, path)
        } else if let Some(given) = &given {
            (Why::Given, given.as_path())
        } else if let Some(aside) = aside {
            (Why::Aside, aside.local.as_path())
        } else {
            (Why::Other, newer.as_deref().or(path.parent()).unwrap_or(path))
        };
        let file = meta.is_file();
        self.found.stays.push(Kept {
            path: path.to_path_buf(),
            of: of.to_path_buf(),
            bytes: if file { meta.len() } else { 0 },
            id: file.then(|| file_id(&meta)),
            why,
        });
    }
}

/// The app's own folders at `paths`, each before the one it's in. (Not the
/// GPU add-on's, `addon_folders`, nor those of VODs and edits, `Folders::own`.)
fn own_folders(paths: &Paths) -> Vec<PathBuf> {
    let ([old_lists, old_emotes], _) = paths.before_cache();
    let shared = paths.shared();
    let mut folders = trashed(paths);
    folders.extend([
        paths.received_incoming(),
        paths.received_incoming_before(),
        shared.received(),
        shared.given(),
        shared.media(),
        shared.clips(),
        shared.footage(),
        paths.work(),
        shared.thumbs(),
        shared.peaks(),
        shared.storyboards(),
        shared.clip_thumbs(),
        paths.cache_word_emotes(),
        paths.emotes(),
        paths.cache(),
        old_lists,
        old_emotes,
        paths.trash(),
        paths.models(),
        paths.bin(),
    ]);
    folders
}

/// The folders, or links to one, that removed VODs' files are deleted from
/// (`Paths::trashed`).
fn trashed(paths: &Paths) -> Vec<PathBuf> {
    let trash = paths.trash();
    let dirs = if is_folder(&trash) { entries(&trash) } else { Vec::new() };
    dirs.into_iter().filter(|dir| !is_file(dir) && name(dir).is_some_and(number)).collect()
}

/// Where the GPU add-on is put together, and where it is.
fn addon_folders(paths: &Paths) -> [PathBuf; 2] {
    let addon = paths.gpu_pack();
    [crate::gpu::staging_dir(&addon), addon]
}

/// What stays (`Kept`), a line for each folder and reason.
fn gathered(kept: &[Kept]) -> Vec<Stays> {
    let mut lines: BTreeMap<(Why, &Path), Vec<&Kept>> = BTreeMap::new();
    for file in kept {
        lines.entry((file.why, file.of.as_path())).or_default().push(file);
    }
    let mut gathered = Vec::new();
    for ((why, of), files) in lines {
        let path = if files.len() == 1 { files[0].path.as_path() } else { of };
        // (A name that isn't text can't be written down: its folder is said.)
        let path = path.ancestors().find(|p| p.to_str().is_some()).unwrap_or(path);
        let bytes = files.iter().map(|f| f.bytes).sum();
        gathered.push(Stays { path: path.to_path_buf(), files: files.len(), bytes, why });
    }
    gathered
}

impl Stays {
    fn shown(&self) -> Staying {
        Staying { path: crate::tools::shown(&self.path), files: self.files, bytes: self.bytes, why: self.why }
    }

    /// Whether it's there still: the start's own tidying, or the user, may
    /// have seen to it.
    fn is_there(&self) -> bool {
        std::fs::symlink_metadata(&self.path).is_ok_and(|m| !m.is_dir() || !is_empty(&self.path))
    }
}

/// Whether no file is under folder `dir`, at any depth, but file managers'
/// own. Not known of one that can't be looked in, so it isn't.
fn is_empty(dir: &Path) -> bool {
    can_read(dir)
        && entries(dir).iter().all(|path| {
            let theirs = name(path).is_some_and(|n| FILE_MANAGERS.contains(&n));
            if is_folder(path) { is_empty(path) } else { theirs }
        })
}

impl Left {
    /// `path`, whose deleting failed with `error`; none if it's gone since,
    /// or its name isn't text and can't be written down (none of the app's is).
    fn of(path: &Path, in_use: bool, error: &std::io::Error) -> Option<Self> {
        path.to_str()?;
        let (size, modified) = stat(path)?;
        Some(Left { path: path.to_path_buf(), size, modified, error: error.to_string(), in_use })
    }

    /// Whether it's there, as it was.
    fn is_there(&self) -> bool {
        stat(&self.path) == Some((self.size, self.modified))
    }
}

/// The size of the file (or link) itself at `path`, and when it changed.
fn stat(path: &Path) -> Option<(u64, u64)> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    Some((meta.len(), meta.modified().map_or(0, millis)))
}

/// The files on this computer the library `db` at `paths` has as VODs: the
/// app's own copies of those received from other apps' drops
/// (`library::received_file`), and the user's, which were added where they are.
fn local_videos(paths: &Paths, db: &Db) -> Result<(Vec<PathBuf>, Vec<PathBuf>)> {
    let mut stmt = db.conn.prepare("SELECT id FROM vods WHERE source_path IS NOT NULL")?;
    let ids: Vec<i64> = stmt.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
    let (mut received, mut added) = (Vec::new(), Vec::new());
    for id in ids {
        let Some(vod) = db.vod(id)? else { continue };
        let Some(path) = vod.source_path.as_ref().map(PathBuf::from) else { continue };
        if crate::library::received_file(paths, &vod).is_none() {
            added.push(path);
            continue;
        }
        // Where it arrived, as the library writes that folder: its row may
        // have it as the system does, past a link on the way there.
        let folders = [paths.received_incoming(), paths.received_incoming_before()];
        let arrived = folders.iter().find(|dir| path.parent().is_some_and(|parent| real(parent) == real(dir)));
        received.push(arrived.zip(path.file_name()).map_or_else(|| path.clone(), |(dir, name)| dir.join(name)));
    }
    Ok((received, added))
}

/// What has to be seen to before everything can be deleted, a line each.
fn blocked(paths: &Paths, db: &Db, erasure: &Erasure) -> Result<Vec<String>> {
    let mut why = Vec::new();
    let format: i64 = db.conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if format > crate::db::MIGRATIONS.len() as i64 {
        why.push(
            "A newer version of VODscribe has used this library, and may keep files this one doesn't know of. \
             Update VODscribe first."
                .into(),
        );
    }
    let own = own_folders(paths).into_iter().chain(addon_folders(paths)).filter(|dir| is_link(dir));
    for link in own.chain(paths.folders().links().iter().cloned()) {
        why.push(format!(
            "{} is a link to another folder, and VODscribe doesn't delete through links. Delete the link in your \
             file manager first; the files in the folder it leads to are then yours to keep or delete.",
            crate::tools::shown(&link)
        ));
    }
    for video in erasure.spared.iter().filter(|video| may_be_inside(paths, video) && video.is_file()) {
        if inside(video, &paths.root) || inside(video, &paths.local) {
            why.push(format!(
                "{} is a video you added, and it's in VODscribe's own folder. Move it to another folder first.",
                crate::tools::shown(video)
            ));
        }
    }
    Ok(why)
}

/// What "Delete all VODscribe data" would delete of the library `db` at
/// `paths`, and what would stay.
pub fn list(paths: &Paths, db: &Db) -> Result<Listing> {
    let erasure = Erasure::of(paths, db)?;
    let found = erasure.find(paths);
    let count = |sql: &str| db.conn.query_row(sql, [], |r| r.get::<_, i64>(0)).map(|n| n as usize);
    let mut listing = Listing {
        blocked: blocked(paths, db, &erasure)?,
        vods: db.listed_vods()?.len(),
        clips: count("SELECT count(*) FROM clips WHERE bar_of IS NOT NULL AND shown = 1")?,
        edits: count("SELECT count(*) FROM clips WHERE position IS NOT NULL AND whole_of IS NULL")?,
        aside: set_aside(paths).len() + set_aside_files(paths).len(),
        added: erasure.spared.len(),
        old_clips: paths.old_clips.as_deref().is_some_and(|dir| !entries(dir).is_empty()),
        ..Listing::default()
    };
    // A clip's file, or a VOD's video, has another name where it was handed
    // out, a hard link: it's counted once, and as staying if any of its names
    // stays.
    let mut counted: HashSet<FileId> = HashSet::new();
    for file in found.stays.iter().filter(|f| f.why == Why::Given) {
        listing.given += 1;
        listing.given_bytes += if file.id.is_some_and(|id| counted.insert(id)) { file.bytes } else { 0 };
    }
    let others = gathered(&found.stays);
    listing.others = others.iter().filter(|s| s.why != Why::Given).map(Stays::shown).collect();
    for file in &found.goes {
        let named = matches!(file.part, Part::Clips | Part::Videos);
        let bytes = if !named || counted.insert(file.id) { file.bytes } else { 0 };
        listing.total += bytes;
        match file.part {
            Part::Library => listing.library += bytes,
            Part::Videos => listing.videos += bytes,
            Part::Clips => listing.made += bytes,
            Part::Tools => listing.tools += bytes,
            Part::Settings => {}
            Part::Aside => listing.aside_bytes += bytes,
        }
    }
    Ok(listing)
}

/// Asks for everything to be deleted at the next start (`resume`), as the
/// user has confirmed: the app stops the library's writes and restarts. An
/// error means it isn't asked, and nothing goes.
pub fn ask(paths: &Paths, db: &Db) -> Result<()> {
    anyhow::ensure!(
        may_take(&paths.db(), &paths.root) && !is_link(&paths.db()),
        "The library's file is a link to another folder, so VODscribe can't delete it."
    );
    let erasure = Erasure::of(paths, db)?;
    let blocked = blocked(paths, db, &erasure)?;
    anyhow::ensure!(blocked.is_empty(), "{}", blocked.join("\n"));
    // What says an earlier request was taken back would take back this one.
    if is_there(&withdrawn(paths)) {
        withdraw(paths)?;
        anyhow::ensure!(
            !is_there(&withdrawn(paths)),
            "Another app has VODscribe's files open. Close it, then try again."
        );
    }
    // One an earlier time couldn't delete: there, it would say the library
    // had been moved already.
    let moved = paths.db_erasing();
    if let Err(e) = std::fs::remove_file(&moved)
        && e.kind() != std::io::ErrorKind::NotFound
    {
        return Err(e).with_context(|| format!("delete {}", crate::tools::shown(&moved)));
    }
    let Err(e) = erasure.write(paths) else { return Ok(()) };
    let _ = std::fs::remove_file(part_of(&paths.erasing()));
    // (What an earlier time noted may be there still, and stays.)
    if Erasure::read(paths).is_none_or(|noted| noted.step == Step::Asked) {
        withdraw(paths)?;
    }
    let full = e.downcast_ref::<std::io::Error>().is_some_and(|e| e.kind() == std::io::ErrorKind::StorageFull);
    anyhow::ensure!(!full, "The disk is full, and starting takes a little room. Free some first, then try again.");
    Err(e.context("note what to delete"))
}

/// Takes back what `ask` asked: the next start deletes nothing but what an
/// earlier time couldn't, noted again as it was (`Erasure::earlier`). Where
/// the request can't be deleted (on Windows, while another app has it open),
/// a file beside it says so (`withdrawn`). An error, for the user to read,
/// means neither could be done, and a start may still do what was asked.
pub fn withdraw(paths: &Paths) -> Result<()> {
    let (at, note) = (paths.erasing(), withdrawn(paths));
    let _ = std::fs::remove_file(part_of(&at));
    let earlier = Erasure::read(paths).filter(|e| e.step == Step::Asked).and_then(|e| e.earlier);
    if earlier.is_some_and(|earlier| earlier.write(paths).is_ok()) {
        let _ = std::fs::remove_file(note);
        return Ok(());
    }
    let gone = tried(|| match std::fs::remove_file(&at) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        gone => gone,
    });
    let Err(e) = gone else {
        let _ = std::fs::remove_file(note);
        flush_folders(&HashSet::from([paths.local.clone()]));
        return Ok(());
    };
    let noted =
        std::fs::OpenOptions::new().write(true).create_new(true).open(&note).and_then(|file| crate::db::sync(&file));
    anyhow::ensure!(
        noted.is_ok() || is_there(&note),
        "{} couldn't be deleted ({e}), so VODscribe may still delete your data when it next starts. Delete that file \
         yourself first.",
        crate::tools::shown(&at)
    );
    Ok(())
}

/// The empty file that says what's asked beside it was taken back (`withdraw`).
fn withdrawn(paths: &Paths) -> PathBuf {
    paths.erasing().with_extension("withdrawn")
}

/// Where `erasing` (`Paths::erasing`) is written till it's whole.
fn part_of(erasing: &Path) -> PathBuf {
    erasing.with_extension("json.part")
}

/// Whether what was asked for the folders `root` and `local` is for `paths`.
fn is_for(paths: &Paths, root: &str, local: &str) -> bool {
    root == paths.root.to_string_lossy() && local == paths.local.to_string_lossy()
}

/// At start, before anything else reads the app's folders: does what was
/// asked (`ask`), or goes on with it if the app was killed on the way, as
/// the module says. None if nothing was.
pub fn resume(paths: &Paths) -> Option<Resumed> {
    let at = paths.erasing();
    let _ = std::fs::remove_file(part_of(&at));
    if is_there(&withdrawn(paths)) {
        // Taken back: what's left of it goes now, if it can.
        let _ = withdraw(paths);
        return None;
    }
    if !is_file(&at) {
        return None;
    }
    let Some(mut erasure) = Erasure::read(paths) else {
        let asked = std::fs::read(&at).ok().and_then(|bytes| serde_json::from_slice::<Asked>(&bytes).ok());
        let kept = withdraw(paths);
        // Not one at all, or of another folder this is a copy of: nothing to say.
        let asked = asked.filter(|a| a.layout != LAYOUT && is_for(paths, &a.root, &a.local))?;
        return Some(if asked.step == "asked" {
            Resumed::refused(
                "Another version of VODscribe was asked to do it, and this one can't go on with that. You can ask again.",
                kept,
            )
        } else {
            Resumed::stopped(
                "Another version of VODscribe began deleting your data, and this one can't go on with it. What's left \
                 is in VODscribe's folder.",
            )
        });
    };
    if erasure.step >= Step::Renewing {
        return Some(Resumed { erasure: Some(erasure), note: None, begun: true });
    }
    let (db, moved) = (paths.db(), paths.db_erasing());
    if erasure.step == Step::Asked && !is_there(&moved) {
        wait_for_end(erasure.process);
    }
    // (Looked at again: another start may have begun it meanwhile.)
    if erasure.step == Step::Asked && !is_there(&moved) {
        let refused = erasure.refused(paths).or_else(|| {
            let e = tried(|| std::fs::rename(&db, &moved)).err()?;
            let db = crate::tools::shown(&db);
            Some(format!("{db} couldn't be moved ({e}). Close any other app that has it open, then try again."))
        });
        if let Some(why) = refused {
            return Some(Resumed::refused(&why, withdraw(paths)));
        }
    } else if is_there(&db) {
        // Made since, by a version that doesn't know of this, or by this one:
        // what's in the folders now may be its own. (Written before the old
        // library goes: that it was moved is what says it isn't still asked.)
        erasure.step = Step::Deleting;
        if erasure.write(paths).is_ok() {
            let _ = std::fs::remove_file(&moved);
        }
        return Some(Resumed {
            erasure: Some(erasure),
            ..Resumed::stopped(
                "Deleting your data stopped partway, and a new library was started before it could go on. What's left \
                 of the old one is in VODscribe's folder.",
            )
        });
    }
    // From here there's no going back: if this isn't written, the library's
    // file having moved says the same.
    erasure.step = Step::Deleting;
    erasure.note(paths);
    let found = erasure.find(paths);
    let folders: HashSet<PathBuf> = found.goes.iter().filter_map(|f| f.path.parent()).map(Path::to_path_buf).collect();
    let left = Guard::new(paths, &erasure.spared).delete_all(found.goes);
    flush_folders(&folders);
    for folder in found.folders.iter().filter(|f| is_folder(f)) {
        // Only if it's empty.
        let _ = std::fs::remove_dir(folder);
    }
    flush_folders(&HashSet::from([paths.root.clone(), paths.local.clone()]));
    let in_use = |part| matches!(part, Part::Tools | Part::Settings);
    // (The library's log, and what its readers share, are the new one's too.)
    let logs = ["-wal", "-shm"].map(|suffix| beside(&paths.db(), suffix));
    let left = left.iter().filter(|(f, _)| !logs.contains(&f.path));
    erasure.left = left.filter_map(|(f, e)| Left::of(&f.path, in_use(f.part), e)).collect();
    erasure.stays = gathered(&found.stays);
    if let Some(old) = paths.old_clips.as_deref().filter(|dir| is_folder(dir) && !is_empty(dir)) {
        erasure.stays.push(Stays { path: old.to_path_buf(), files: entries(old).len(), bytes: 0, why: Why::Old });
    }
    // Of the user's files, only what's to be said is kept from here.
    erasure.videos.clear();
    erasure.given.clear();
    erasure.clips.clear();
    erasure.makes.clear();
    erasure.downloading.clear();
    erasure.spared.clear();
    erasure.earlier = None;
    erasure.step = Step::Renewing;
    erasure.note(paths);
    Some(Resumed { erasure: Some(erasure), note: None, begun: true })
}

/// Has what was deleted from `folders` gone on the disk itself, where the
/// system can (a folder can't be flushed on Windows): it's said to be gone
/// next, and a power cut mustn't bring it back unsaid.
fn flush_folders(folders: &HashSet<PathBuf>) {
    #[cfg(unix)]
    for folder in folders {
        let _ = std::fs::File::open(folder).and_then(|folder| crate::db::sync(&folder));
    }
    #[cfg(not(unix))]
    let _ = folders;
}

/// Waits for process `id`, the app it was asked of, to be gone: `CLOSING` at
/// most, as another program may have its number by then. Not on Windows:
/// what that one has open can't be deleted there, and `tries` waits for that.
fn wait_for_end(id: u32) {
    #[cfg(unix)]
    for _ in 0..CLOSING.as_millis() / 50 {
        // SAFETY: signal 0 isn't sent, only whether one could be is asked.
        let running = id != std::process::id() && unsafe { libc::kill(id as libc::pid_t, 0) } == 0;
        if !running {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    #[cfg(not(unix))]
    let _ = id;
}

impl Resumed {
    /// It stopped partway, for what `note` says.
    fn stopped(note: &str) -> Self {
        Resumed { erasure: None, note: Some(note.into()), begun: true }
    }

    /// Nothing was deleted, for what `why` says, and it was taken back, or
    /// couldn't be (`withdraw`), which is said too.
    fn refused(why: &str, withdrawn: Result<()>) -> Self {
        let note = withdrawn.map_or_else(|e| format!("{why} {e}"), |()| why.into());
        Resumed { erasure: None, note: Some(note), begun: false }
    }

    /// Once the new library is open (`db`): its ids start after the old
    /// one's. At a later start, what couldn't be deleted is tried again.
    pub fn finish(&mut self, paths: &Paths, db: &Db) -> Result<()> {
        let Some(erasure) = &mut self.erasure else { return Ok(()) };
        // At every start till all is over, as it changes nothing done again.
        db.conn.execute("UPDATE vod_ids SET next = max(next, ?1)", [erasure.next_vod])?;
        db.conn.execute("UPDATE clip_ids SET next = max(next, ?1)", [erasure.next_clip])?;
        if self.note.is_none() && erasure.step != Step::Renewing {
            erasure.delete_left(paths, db, false);
            self.settle(paths);
            return Ok(());
        }
        // On the disk before anything says it's done, or a power cut could
        // undo it unsaid, and a new clip be written over an old one's file
        // another app was given.
        crate::db::flush(paths)?;
        if self.note.is_some() {
            // It stopped partway: this was all it was still for.
            self.erasure = None;
            return withdraw(paths);
        }
        erasure.step = Step::Clearing;
        erasure.write(paths)
    }

    /// Whether what the web view keeps is still to be cleared: once the
    /// window is there, `web_cleared` is told how that went.
    pub fn clears_web(&self) -> bool {
        self.erasure.as_ref().is_some_and(|e| e.step == Step::Clearing)
    }

    /// The web view was asked to clear what it keeps, or couldn't be: then
    /// it's asked again at the next start.
    pub fn web_cleared(&mut self, paths: &Paths, cleared: bool) {
        if let Some(erasure) = self.erasure.as_mut().filter(|e| cleared && e.step == Step::Clearing) {
            erasure.step = Step::Telling;
            self.settle(paths);
        }
    }

    /// What there is to say of it, as things are now; none once it's been
    /// seen (`seen`).
    pub fn outcome(&self) -> Option<Outcome> {
        let mut outcome = Outcome {
            deleted: false,
            begun: self.begun,
            note: self.note.clone(),
            left: Vec::new(),
            stays: Vec::new(),
            web: false,
        };
        if outcome.note.is_some() {
            return Some(outcome);
        }
        let erasure = self.erasure.as_ref()?;
        (outcome.deleted, outcome.web) = (true, erasure.step <= Step::Clearing);
        if erasure.step == Step::Told {
            return None;
        }
        let left = erasure.left.iter().filter(|l| l.is_there());
        outcome.left = left.map(|l| Undeleted { path: crate::tools::shown(&l.path), error: l.error.clone() }).collect();
        outcome.stays = erasure.stays.iter().filter(|s| s.is_there()).map(Stays::shown).collect();
        Some(outcome)
    }

    /// The user has seen what there was to say: it isn't said again. What
    /// couldn't be deleted is still tried at each start.
    pub fn seen(&mut self, paths: &Paths) {
        self.note = None;
        let Some(erasure) = &mut self.erasure else { return };
        // (Not while the web view is still to be cleared: how that goes is to
        // be said yet, and all of it isn't gone if any of this stays.)
        if erasure.step >= Step::Telling {
            erasure.stays.clear();
            erasure.step = Step::Told;
        }
        self.settle(paths);
    }

    /// What couldn't be deleted is tried again, as the user asks, the
    /// library open now being `db`.
    pub fn try_again(&mut self, paths: &Paths, db: &Db) {
        if let Some(erasure) = &mut self.erasure {
            erasure.delete_left(paths, db, true);
            self.settle(paths);
        }
    }

    /// The folder to open for what `outcome` says is at `shown`: itself, or
    /// the one it's in. None for any other path.
    pub fn folder_of(&self, shown: &str) -> Option<PathBuf> {
        let erasure = self.erasure.as_ref()?;
        let mut paths = erasure.left.iter().map(|l| &l.path).chain(erasure.stays.iter().map(|s| &s.path));
        let path = paths.find(|p| crate::tools::shown(p) == shown)?;
        if is_folder(path) { Some(path.clone()) } else { path.parent().map(Path::to_path_buf) }
    }

    /// Notes how far it's come, or that there's nothing left of it: what
    /// stayed and is gone since isn't said again.
    fn settle(&mut self, paths: &Paths) {
        let Some(erasure) = &mut self.erasure else { return };
        erasure.stays.retain(Stays::is_there);
        if erasure.step >= Step::Telling && erasure.left.is_empty() && erasure.stays.is_empty() {
            if let Err(e) = withdraw(paths) {
                eprintln!("Deleting everything: it's done, but {e:#}");
            }
        } else {
            erasure.note(paths);
        }
    }
}

/// Runs `f` till it succeeds, `tries` times more at most; how the last went.
fn tried(mut f: impl FnMut() -> std::io::Result<()>) -> std::io::Result<()> {
    let mut done = f();
    for _ in 0..tries() {
        if done.is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
        done = f();
    }
    done
}

/// The next id counter `table` gives (`vod_ids`, `clip_ids`).
fn next(db: &Db, table: &str) -> Result<i64> {
    Ok(db.conn.query_row(&format!("SELECT next FROM {table}"), [], |r| r.get(0))?)
}

/// The libraries set aside (`db::set_aside`) in either of the app's folders,
/// by name.
fn set_aside(paths: &Paths) -> Vec<String> {
    let mut names: Vec<String> = [&paths.root, &paths.local]
        .into_iter()
        .flat_map(|dir| entries(dir))
        .filter(|path| is_folder(path))
        .filter_map(|path| name(&path).map(str::to_owned))
        .filter(|n| dated(n, "library-broken-", ""))
        .collect();
    names.sort();
    names.dedup();
    names
}

/// The libraries versions before 0.7.3 set aside: their file alone, beside
/// the library's.
fn set_aside_files(paths: &Paths) -> Vec<PathBuf> {
    let aside = |file: &PathBuf| name(file).is_some_and(|n| dated(n, "library-broken-", ".sqlite"));
    entries(&paths.root).into_iter().filter(|file| is_file(file) && aside(file)).collect()
}

// The names the app gives in its folders. `next` is the id the library
// would give next: a name with that one, or one after it, isn't the app's.

/// Whether `s` is an id as the app writes one ("7", not "07").
pub(crate) fn is_id(s: &str, next: i64) -> bool {
    s.parse::<i64>().is_ok_and(|id| (1..next).contains(&id) && id.to_string() == s)
}

fn number(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

fn hex(s: &str, long: usize) -> bool {
    s.len() == long && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// An image's extension, or that of one being written.
fn image(ext: &str) -> bool {
    ext == "part" || crate::thumbs::IMAGE_EXTS.contains(&ext)
}

/// A VOD's picture (`Paths::source_thumb`; thumbs.rs names them).
fn picture(name: &str, next: i64) -> bool {
    let Some((stem, ext)) = name.rsplit_once('.') else { return false };
    let named = stem.split_once('-').map_or_else(|| is_id(stem, next), |(id, at)| is_id(id, next) && number(at));
    named && image(ext)
}

/// A VOD's levels, or the note of what they're of, whole or being written
/// (peaks.rs `path`, `note_path`, `put`).
fn levels(name: &str, next: i64) -> bool {
    let Some((id, rest)) = name.split_once(".peaks") else { return false };
    is_id(id, next) && (rest.is_empty() || rest == ".of" || (rest.starts_with('.') && rest.ends_with(".tmp")))
}

/// A storyboard, or its header being written (`Paths::source_storyboard`).
fn storyboard(name: &str, next: i64) -> bool {
    let stem = name.strip_suffix(".sb").or_else(|| name.strip_suffix(".sb-new"));
    stem.and_then(|s| s.split_once('-')).is_some_and(|(id, of)| is_id(id, next) && hex(of, 16))
}

/// A clip's first frame, or one being made again (`Paths::clip_thumb`).
fn clip_picture(name: &str, next: i64) -> bool {
    let Some(stem) = name.strip_suffix(".png") else { return false };
    is_id(stem.strip_suffix(".again").unwrap_or(stem), next)
}

/// A section's name, whatever comes after it (`footage::is_section`).
fn section(name: &str, next: i64) -> bool {
    let name = Path::new(name);
    crate::footage::section_of(name).is_some_and(|(id, _, _)| (1..next).contains(&id))
        && crate::footage::is_section(name)
}

/// A stretch of footage, one being moved into place, or one out of use on
/// its way to be deleted (`Paths::source_footage`; footage.rs `kept_section`,
/// `tidy`).
fn footage(name: &str, next: i64) -> bool {
    let stem = [".part.mkv", ".part.gone", ".mkv"].iter().find_map(|end| name.strip_suffix(end));
    stem.is_some_and(|stem| !stem.contains('.') && section(stem, next))
}

/// A file being moved to its place, in its folder (library.rs `settle`).
fn settling(name: &str, next: i64) -> bool {
    name.strip_suffix(".settling").is_some_and(|stem| is_id(stem, next))
}

/// What a video's download leaves till it's whole, one being copied to its
/// place (`pipeline::unfinished`), or one being moved there. A whole file
/// isn't known by its name.
fn unfinished_video(name: &str, next: i64) -> bool {
    settling(name, next) || crate::pipeline::unfinished(name).is_some_and(|id| (1..next).contains(&id))
}

/// What's in the work folder, named for a VOD: its audio (`<id>.…`), what
/// its site said of it, its chat and its footage on the way (`Paths::work`).
fn work(name: &str, next: i64) -> bool {
    let Some((stem, rest)) = name.split_once('.') else { return false };
    let named = ["", "video-", "chat-"].iter().any(|of| stem.strip_prefix(of).is_some_and(|id| is_id(id, next)));
    let footage = stem.strip_prefix("footage-").is_some_and(|of| is_id(of, next) || section(of, next));
    let probe = stem.strip_prefix("probe-").is_some_and(number) && rest == "json";
    named || footage || probe
}

/// A clip's file still being written (`being_made`), or a link being put in
/// place (`<clip>.settling`).
fn unfinished_clip(name: &str, next: i64) -> bool {
    being_made(name, next) || settling(name, next)
}

/// What an encode or a copy writes a clip's file to until it's whole
/// (`.<name>.part`), or the chapters an encode reads (`.<name>.chapters`).
pub(crate) fn being_made(name: &str, next: i64) -> bool {
    let of = name.strip_suffix(".part").or_else(|| name.strip_suffix(".chapters"));
    let stem = of.and_then(|n| n.strip_prefix('.')).and_then(|n| n.split('.').next());
    stem.is_some_and(|stem| is_make(stem, next))
}

/// Whether `stem` is a clip's file's: `<clip>`, or `<clip>-<make>`
/// (`Paths::clip_make`).
pub(crate) fn is_make(stem: &str, next: i64) -> bool {
    stem.split_once('-').map_or_else(|| is_id(stem, next), |(clip, make)| is_id(clip, next) && number(make))
}

/// An entry of the list of the clips' files that new ones replaced, or that
/// stay though their clip is gone, for a redo (desktop files.rs `Replaced`), as
/// much of it as is asked here.
#[derive(Deserialize)]
struct Replaced {
    clip: i64,
    replaced: Listed,
}

/// A file as it was when it was listed.
#[derive(Deserialize)]
struct Listed {
    path: PathBuf,
    size: u64,
    modified: Option<SystemTime>,
}

/// The files in that list (`Paths::replaced`): each still as it was listed, in
/// a folder of clips' files, and named as a file of its clip is. Each is read
/// on its own: one this version can't read (a newer one's) is left out alone.
/// None if the list can't be read.
fn replaced(paths: &Paths) -> Vec<PathBuf> {
    let list = paths.replaced();
    let bytes = if is_file(&list) { std::fs::read(&list).unwrap_or_default() } else { Vec::new() };
    let listed: Vec<serde_json::Value> = serde_json::from_slice(&bytes).unwrap_or_default();
    let its = |Replaced { clip, replaced }: Replaced| {
        let file = paths.clip_moved(clip, &replaced.path);
        let now = std::fs::symlink_metadata(&file).ok().filter(Metadata::is_file)?;
        let same = (now.len(), now.modified().ok()) == (replaced.size, replaced.modified);
        let ours = paths.clips_with(&file).is_some_and(|dir| may_take(&file, &dir));
        (same && Paths::is_clip_make(clip, &file) && ours).then_some(file)
    };
    listed.into_iter().filter_map(|entry| serde_json::from_value(entry).ok()).filter_map(its).collect()
}

/// Whether `path`, in a clips folder, is named as a clip's file or is in the
/// folder of a clip's names (`Paths::clip_names`).
fn is_clips(path: &Path) -> bool {
    let makes = |n: &str| n.split('.').next().is_some_and(|stem| is_make(stem, i64::MAX));
    name(path).is_some_and(makes) || path.parent().and_then(name).is_some_and(|dir| is_id(dir, i64::MAX))
}

/// Whether `name` is one `db::broken_name` gives: `<before><date><after>`,
/// or with `-2`, `-3`… after the date.
fn dated(name: &str, before: &str, after: &str) -> bool {
    let Some(rest) = name.strip_prefix(before).and_then(|n| n.strip_suffix(after)) else { return false };
    let parts: Vec<&str> = rest.split('-').collect();
    let digits = |s: &str, long: usize| s.len() == long && number(s);
    match parts.as_slice() {
        [y, m, d] => digits(y, 4) && digits(m, 2) && digits(d, 2),
        [y, m, d, n] => digits(y, 4) && digits(m, 2) && digits(d, 2) && number(n),
        _ => false,
    }
}

fn name(path: &Path) -> Option<&str> {
    path.file_name()?.to_str()
}

/// `path` with `suffix` after its name (`-wal`).
fn beside(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    name.into()
}

/// Whether folder `dir` can be looked in: `entries` gives nothing for one
/// that can't.
fn can_read(dir: &Path) -> bool {
    std::fs::read_dir(dir).is_ok()
}

fn entries(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).collect()
}

/// Whether `path` is a folder itself, not a link to one.
fn is_folder(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.is_dir())
}

fn is_file(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.is_file())
}

/// Whether anything is at `path`: a file, a folder, or a link to nothing.
fn is_there(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok()
}

fn is_link(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink())
}

/// `path` as it is on disk (its links followed, its names as they're
/// spelled there), or as given if it isn't there.
fn real(path: &Path) -> PathBuf {
    dunce::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// Which file it is, whatever it's called: its disk and its number there.
/// On Windows, whose standard library gives neither, when it was made and
/// changed and its size: two files it can't tell apart are taken for one,
/// and stay.
type FileId = (u64, u64, u64);

#[cfg(unix)]
fn file_id(meta: &Metadata) -> FileId {
    use std::os::unix::fs::MetadataExt;
    (meta.dev(), meta.ino(), 0)
}

#[cfg(windows)]
fn file_id(meta: &Metadata) -> FileId {
    use std::os::windows::fs::MetadataExt;
    (meta.creation_time(), meta.last_write_time(), meta.file_size())
}

/// Whether `a` and `b` are one file under two names, or a copy of it as it
/// is: the same length and time changed. Neither a link.
fn same_file(a: &Path, b: &Path) -> bool {
    let stat =
        |p: &Path| std::fs::symlink_metadata(p).ok().filter(|m| m.is_file()).map(|m| (m.len(), m.modified().ok()));
    stat(a).is_some_and(|a| Some(a) == stat(b))
}

fn millis(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

#[cfg(test)]
mod tests;
