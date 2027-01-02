//! Storyboards (crates/player `storyboard`) of the footage on this computer:
//! a file added, a video kept, a fetched section, a clip's file. Each file
//! has its own, `storyboards/<vod id>-<path's hash>.sb` (the VOD's id first,
//! so all of a VOD's go with it). They're made one at a time on a queue of
//! VODs, each job making those of the VOD's files that aren't made yet;
//! the queue waits while the player plays other footage (another VOD, or
//! an edit not made of this one), so playing stays smooth, but not with
//! what's playing next in it: that's made first (`wait_turn`). A file's
//! library picture is a frame of its storyboard.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use tauri::Manager;
use vodscribe_core::db::Db;
use vodscribe_core::{gone, thumbs, tools};
use vodscribe_player::storyboard::{self, Fingerprint, Storyboard};
use vodscribe_player::timeline::Timeline;

use crate::AppHandle;
use crate::history::Doc;
use crate::jobs::Jobs;
use crate::{AppState, emit_vod, thumbnails};

/// How long a deletion waits for a storyboard's batch to end (`Storyboards::let_go`):
/// a batch of a big file on a slow computer takes a few seconds.
const LET_GO_WITHIN: Duration = Duration::from_secs(20);

pub(crate) struct Storyboards {
    jobs: Jobs<i64>,
    /// Storyboards read, by their file: the timeline asks again at every move.
    boards: Mutex<HashMap<PathBuf, Storyboard>>,
    /// Edits' timelines, by edit, as `storyboard_frame` last made them.
    edits: Mutex<HashMap<i64, Planned>>,
    /// Files read and found to have no storyboard to make (no picture), as they were.
    without: Mutex<HashMap<PathBuf, Fingerprint>>,
    /// The start's `sweep`, for the tests' app to wait for.
    #[cfg(test)]
    sweeping: Mutex<Option<std::thread::JoinHandle<()>>>,
}

impl Storyboards {
    pub(crate) fn new() -> Self {
        Storyboards {
            jobs: Jobs::new(),
            boards: Mutex::default(),
            edits: Mutex::default(),
            without: Mutex::default(),
            #[cfg(test)]
            sweeping: Mutex::default(),
        }
    }

    /// Ends the queue for good (`Jobs::close`), once the start's sweep has.
    #[cfg(test)]
    pub(crate) fn close(&self) {
        self.swept();
        self.jobs.close();
    }

    /// Waits for the start's sweep to end: what it asks for is asked.
    #[cfg(test)]
    pub(crate) fn swept(&self) {
        if let Some(sweep) = self.sweeping.lock().unwrap().take() {
            let _ = sweep.join();
        }
    }

    /// Starts the queue's thread, once the app's state is in place, and
    /// beside it the start's `sweep` of `dirs`, the folders of storyboards
    /// there are, which asks it for what a quit (or a crash) left unmade.
    pub(crate) fn run(&self, app: AppHandle, dirs: Vec<PathBuf>) -> anyhow::Result<()> {
        let sweeping = app.clone();
        self.jobs.run("storyboards", move |id, stop| {
            learn_length(&app, id);
            make(&app, id, stop);
        })?;
        let thread = std::thread::Builder::new().name("storyboards-sweep".into()).spawn(move || {
            crate::library::own_work();
            sweep(&sweeping, &dirs)
        })?;
        #[cfg(test)]
        {
            *self.sweeping.lock().unwrap() = Some(thread);
        }
        #[cfg(not(test))]
        drop(thread);
        Ok(())
    }

    /// Makes VOD `id`'s storyboards, after those asked for already. Asked
    /// for while its job runs, they're gone through again after it: that job
    /// may have listed the VOD's files before the one this is for was there.
    pub(crate) fn push(&self, id: i64) {
        self.jobs.push_once(id, |&j| j == id);
    }

    /// Makes VOD `id`'s storyboards next: it's open. After its job running,
    /// if it is, as `push`.
    pub(crate) fn push_front(&self, id: i64) {
        self.push(id);
        // To the front, unless it has just begun.
        self.jobs.push_front(id, |&j| j == id);
    }

    /// Stops making VOD `id`'s storyboards, and waits (a while at most) for
    /// the batch under way to end: its ffmpeg lets go of the VOD's files, which
    /// can then be deleted. On Windows a file another process has open can't
    /// be. Not under the library's lock: the job may wait for it.
    pub(crate) fn let_go(&self, id: i64) {
        self.jobs.take_waiting(|&j| j == id);
        if !self.jobs.stop_and_wait(|&j| j == id, LET_GO_WITHIN) {
            eprintln!("VOD {id}: its storyboard still reads its files");
        }
    }

    /// Stops making storyboards, and waits as `let_go` does: the ffmpeg that
    /// makes them is about to be deleted. Those unmade are made as their VOD
    /// is opened, or from the next start.
    pub(crate) fn let_go_all(&self) {
        self.jobs.take_waiting(|_| true);
        if !self.jobs.stop_and_wait(|_| true, LET_GO_WITHIN) {
            eprintln!("A storyboard is still being made");
        }
    }

    /// Stops making VOD `id`'s storyboards, waiting or under way.
    fn stop(&self, id: i64) {
        self.jobs.take_waiting(|&j| j == id);
        self.jobs.stop_running(|&j| j == id);
    }
}

/// Where the storyboard of `source`, a file of VOD `vod_id`'s, is kept.
fn file(app: &AppHandle, vod_id: i64, source: &Path) -> PathBuf {
    app.state::<AppState>().paths.source_storyboard(vod_id, source)
}

/// The VOD a storyboard file is of, by its name, just as
/// `Paths::source_storyboard` makes it; None for any other file, which
/// isn't the app's.
fn vod_of(name: &str) -> Option<i64> {
    let (id, hash) = name.strip_suffix(".sb")?.split_once('-')?;
    let hex = |b: u8| matches!(b, b'0'..=b'9' | b'a'..=b'f');
    if hash.len() != 16 || !hash.bytes().all(hex) {
        return None;
    }
    id.parse().ok()
}

/// The files the library says VOD `vod_id` has, there or not: its own (a
/// file added, or a video kept) and its clips'.
fn recorded(db: &Db, vod_id: i64) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = db.playable_path(vod_id).ok().flatten().map(PathBuf::from).into_iter().collect();
    for clip in db.clips(vod_id).unwrap_or_default() {
        if clip.status == vodscribe_core::db::ClipStatus::Ready
            && let Some(path) = clip.file_path
        {
            files.push(path.into());
        }
    }
    files
}

/// VOD `vod_id`'s files on this computer: those `recorded`, and the
/// sections of it fetched. Noted as seen (`gone::note`). They're looked at
/// without the library held, for which the rest of the start and most
/// commands wait: one may be on a drive that's slow or away.
fn files_of(app: &AppHandle, vod_id: i64) -> Vec<PathBuf> {
    let state = app.state::<AppState>();
    let mut files = recorded(&state.db.lock().unwrap(), vod_id);
    let footage = state.paths.vod_home(vod_id).footage();
    files.extend(vodscribe_core::footage::sections(&footage, vod_id).into_iter().map(|(path, _, _)| path));
    // (A test holds it here, as a drive that's away would.)
    #[cfg(test)]
    crate::testkit::looks_at_files(app);
    files.retain(|f| f.is_file());
    files.iter().for_each(|f| gone::note(f));
    files
}

/// Whether the storyboard of `source` in `file` is made, of the file as it
/// is, by this version.
fn made(file: &Path, source: &Path) -> bool {
    let Ok(fingerprint) = Fingerprint::of(source) else { return true };
    Storyboard::open(file).is_ok_and(|b| b.of(&fingerprint) && b.complete() && !b.older())
}

/// Whether `source` is sound alone by its file type (.mp3, .m4a).
fn sound_by_type(source: &Path) -> bool {
    vodscribe_core::local::media_type(source).is_some_and(|mime| mime.starts_with("audio/"))
}

/// How long VOD `id`, a file, is, if its row doesn't say: one added by a
/// version that couldn't tell where a recording without a length ends
/// (`local::media`). Without it, it goes in no edit whole, and its picture and
/// its storyboard aren't made.
fn learn_length(app: &AppHandle, id: i64) {
    let state = app.state::<AppState>();
    let vod = state.db.lock().unwrap().vod(id).ok().flatten();
    let Some(file) = vod.filter(|v| v.info.duration.is_none()).and_then(|v| v.source_path) else { return };
    let Some(ffmpeg) = tools::find_ffmpeg(&state.paths.bin()) else { return };
    let Ok(media) = vodscribe_core::local::media(&ffmpeg, Path::new(&file)) else { return };
    let Some(length) = media.duration else { return };
    let db = state.db.lock().unwrap();
    if db.set_length(id, length, media.picture.is_some()).unwrap_or(false) {
        let _ = emit_vod(app, &db, id);
    }
}

/// The job: VOD `id`'s files' storyboards made, its own file's picture (a
/// file added) taken from its storyboard.
fn make(app: &AppHandle, id: i64, stop: &AtomicBool) {
    let state = app.state::<AppState>();
    let Some(ffmpeg) = tools::find_ffmpeg(&state.paths.bin()) else { return };
    let Some(vod) = state.db.lock().unwrap().vod(id).ok().flatten() else { return };
    for source in files_of(app, id) {
        let own = vod.source_path.as_deref().is_some_and(|p| Path::new(p) == source);
        let mut pictured = false;
        let file = file(app, id, &source);
        // Begun before: no batch more of it before its turn.
        if Storyboard::open(&file).is_ok_and(|b| b.made() > 0 && !b.complete()) && !wait_turn(app, id, stop) {
            return;
        }
        let as_it_is = Fingerprint::of(&source).ok();
        // Sound alone has none to make: read once to know it, it isn't read
        // again at each move of the pointer over its timeline, nor, if its
        // type says so, at each start.
        let known =
            state.storyboards.without.lock().unwrap().get(&source).is_some_and(|f| Some(f) == as_it_is.as_ref());
        if known || sound_by_type(&source) && has_picture(app, id) {
            continue;
        }
        let made = storyboard::make(&ffmpeg, &source, &file, stop, |board| {
            if own && !pictured {
                pictured = picture(app, id, board);
            }
            wait_turn(app, id, stop)
        });
        match made {
            // Made before: its picture is taken again only if it's missing,
            // or of the file as it was.
            Ok(Some(board)) if own && !pictured && !has_picture_of(app, id, &board) => {
                picture(app, id, &board);
            }
            // No picture to make one of (a sound file): no picture.
            Ok(None) => {
                if own && !has_picture(app, id) {
                    thumbnails::set(app, id, "");
                }
                if let Some(as_it_was) = as_it_is {
                    state.storyboards.without.lock().unwrap().insert(source, as_it_was);
                }
            }
            Ok(Some(_)) => {}
            Err(e) if vodscribe_core::is_canceled(&e) => return,
            Err(e) => eprintln!("VOD {id}: storyboard of {}: {e:#}", tools::shown(&source)),
        }
    }
}

/// Waits while the player plays something else (not VOD `id`, nor an edit of
/// it); whether its job is to go on. Not once it's stopped, nor once the
/// next one waiting is what's playing, which would wait behind this one till
/// it stops playing: that goes first, and this is asked for again.
fn wait_turn(app: &AppHandle, id: i64, stop: &AtomicBool) -> bool {
    let state = app.state::<AppState>();
    let playing_other = |vod| state.player.playing_other(&state.db, vod);
    while !stop.load(Ordering::Relaxed) && playing_other(id) {
        let (_, waiting) = state.storyboards.jobs.snapshot();
        if waiting.first().is_some_and(|&next| !playing_other(next)) && !stop.load(Ordering::Relaxed) {
            state.storyboards.push(id);
            return false;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    !stop.load(Ordering::Relaxed)
}

/// Whether VOD `id` has its picture (or is known to have none).
fn has_picture(app: &AppHandle, id: i64) -> bool {
    let state = app.state::<AppState>();
    let thumb = state.db.lock().unwrap().vod(id).ok().flatten().and_then(|v| v.thumb);
    thumb.is_some_and(|name| name.is_empty() || state.paths.source_thumb(&name).is_file())
}

/// Whether VOD `id`'s picture is `board`'s (or there's none to take of it).
/// The one of its file as it was stays while the new one can't be saved.
fn has_picture_of(app: &AppHandle, id: i64, board: &Storyboard) -> bool {
    let state = app.state::<AppState>();
    let thumb = state.db.lock().unwrap().vod(id).ok().flatten().and_then(|v| v.thumb);
    thumb.is_some_and(|name| {
        name.is_empty()
            || std::fs::read(state.paths.source_thumb(&name))
                .is_ok_and(|had| picture_frame(board).is_none_or(|jpeg| jpeg == had))
    })
}

/// `board`'s frame for the library's picture, an eighth of the way in, once
/// it's made.
fn picture_frame(board: &Storyboard) -> Option<Vec<u8>> {
    board.frame(board.slot(board.layout.picture_slot())?).ok()
}

/// Makes `board`'s `picture_frame` VOD `id`'s picture; whether it did.
fn picture(app: &AppHandle, id: i64, board: &Storyboard) -> bool {
    let Some(jpeg) = picture_frame(board) else { return false };
    match thumbs::save(&app.state::<AppState>().paths.vod_home(id).thumbs(), id, "jpg", &jpeg) {
        Ok(name) => thumbnails::set(app, id, &name),
        Err(e) => {
            eprintln!("VOD {id}: its picture: {e:#}");
            false
        }
    }
}

/// `doc` is open: its footage's storyboards are made next (an edit's in the
/// order of its pieces).
pub(crate) fn opened(app: &AppHandle, doc: Option<Doc>) {
    let (doc, id) = match doc {
        None => return,
        Some(Doc::Vod(id)) => return app.state::<AppState>().storyboards.push_front(id),
        Some(doc @ Doc::Edit(id)) => (doc, id),
    };
    // On a thread of its own, as this is the window's: a write has the library
    // for as long as the disk takes, and a long read the other connection.
    let on = app.clone();
    let thread = std::thread::spawn(move || {
        let state = on.state::<AppState>();
        let pieces = state.reads.lock().unwrap().edit_pieces(id).unwrap_or_default();
        let mut vods: Vec<i64> = Vec::new();
        for p in pieces {
            if !vods.contains(&p.vod_id) {
                vods.push(p.vod_id);
            }
        }
        // (Not if another is open by then: that one's go first.)
        crate::history::while_open(&on, doc, || {
            for id in vods.into_iter().rev() {
                state.storyboards.push_front(id);
            }
        });
    });
    // A test's app waits for it before it ends.
    #[cfg(test)]
    crate::testkit::started(app, thread);
    #[cfg(not(test))]
    drop(thread);
}

/// VOD `id`'s storyboards, to go with it (it's erased), once what's making
/// them is told to stop.
pub(crate) fn to_erase(app: &AppHandle, id: i64) -> Vec<PathBuf> {
    let state = app.state::<AppState>();
    state.storyboards.stop(id);
    let homes = state.paths.homes_left(id);
    let entries = homes.iter().flat_map(|home| std::fs::read_dir(home.storyboards())).flatten().flatten();
    entries.filter(|e| vod_of(&e.file_name().to_string_lossy()) == Some(id)).map(|e| e.path()).collect()
}

/// Deletes VOD `id`'s storyboards of files no longer here (its kept video
/// deleted), stopping what's making them; what's still here of it is made
/// on.
pub(crate) fn forget_gone(app: &AppHandle, id: i64) {
    let state = app.state::<AppState>();
    state.storyboards.stop(id);
    let gone = |b: Storyboard| !Path::new(&b.fingerprint.path).is_file();
    delete(&state.paths.vod_home(id).storyboards(), |vod, file| {
        vod == id && Storyboard::open(file).ok().is_none_or(gone)
    });
    // Again, though the one stopped may not have let go yet.
    state.storyboards.jobs.push_once(id, |&j| j == id);
}

/// Deletes the storyboards in `dir` that `which` picks, by their VOD and
/// their file, which it opens only if it must: a long video's is megabytes,
/// and a removal has the library held.
fn delete(dir: &Path, which: impl Fn(i64, &Path) -> bool) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(vod) = vod_of(&name) else { continue };
        if which(vod, &entry.path()) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// At startup: deletes from `dirs` the storyboards of VODs and files no longer
/// here (a section tidied away, a clip's file deleted; not those on a drive
/// that's away: `gone::is_gone`), and asks for those missing, of files changed since, or
/// unfinished, those of files whose picture is still of the file as it was,
/// and those of an older version (looked at once, and made again if their
/// pictures were left on their side or given the wrong times).
pub(crate) fn sweep(app: &AppHandle, dirs: &[PathBuf]) {
    let state = app.state::<AppState>();
    let Ok(vods) = state.db.lock().unwrap().vods() else { return };
    let library: Vec<i64> = vods.iter().map(|v| v.id).collect();
    // (A test holds it here, the library read and its files not yet gone through.)
    #[cfg(test)]
    crate::testkit::sweep_read(app);
    let named: HashSet<PathBuf> = library.iter().flat_map(|&id| recorded(&state.db.lock().unwrap(), id)).collect();
    let deleted = |vod: i64, file: &Path| {
        let gone = |b: Storyboard| {
            let path = Path::new(&b.fingerprint.path);
            // One the library doesn't name any more (a section, the file a
            // clip had before) is needed by nothing if it isn't there.
            if named.contains(path) {
                gone::is_gone(&state.paths, path)
            } else {
                !path.exists() && path.parent().is_some_and(Path::is_dir)
            }
        };
        // A VOD not in the library as it was at the start may have been
        // added since: asked again now. Ids are never used again, so one
        // not there now is gone for good.
        let erased = || !library.contains(&vod) && matches!(state.db.lock().unwrap().vod(vod), Ok(None));
        Storyboard::open(file).ok().is_none_or(gone) || erased()
    };
    for dir in dirs {
        delete(dir, deleted);
    }
    for vod in vods {
        let id = vod.id;
        let files = files_of(app, id);
        let own = vod.source_path.map(PathBuf::from);
        // A new picture that couldn't be saved, or a crash before the
        // library named it.
        let old_picture = |board: &Path| Storyboard::open(board).is_ok_and(|board| !has_picture_of(app, id, &board));
        let unmade = |f: &PathBuf| {
            let board = file(app, id, f);
            !made(&board, f) || own.as_ref() == Some(f) && old_picture(&board)
        };
        if files.iter().any(unmade) {
            state.storyboards.push(id);
        }
    }
}

/// At startup, before the storyboards' queue runs: deletes the leftovers
/// of a header being written (`.sb-new`) that a quit or a crash left.
/// Later, the queue may be writing one.
pub(crate) fn tidy(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        if entry.file_name().to_string_lossy().ends_with(".sb-new") {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// An edit's timeline, and its pieces' VODs, at a revision of it.
struct Planned {
    revision: Option<i64>,
    made: Instant,
    timeline: Timeline,
    vods: HashMap<i64, i64>,
}

/// How long an edit's timeline is used for its thumbnails, the edit
/// unchanged: footage comes in and goes meanwhile.
const PLANNED_FOR: Duration = Duration::from_secs(2);
/// Storyboards kept read at most.
const BOARDS_KEPT: usize = 32;

/// Where a moment of a VOD or edit is in its footage: VOD `vod_id`'s file
/// `path`, `file_time` seconds in. A time in the file plus `offset` is
/// the VOD's or edit's.
#[derive(Debug, PartialEq)]
struct Found {
    vod_id: i64,
    path: PathBuf,
    file_time: f64,
    offset: f64,
}

/// Where timeline time `time` of an edit (`timeline`, its pieces' VODs
/// `vods`) is in its footage, if that's a file here (not footage
/// downloading, read through the media server).
fn locate(timeline: &Timeline, vods: &HashMap<i64, i64>, time: f64) -> Option<Found> {
    let stretch = timeline.at(time)?;
    let source = stretch.source.as_ref().filter(|s| !tools::served(&s.path))?;
    Some(Found {
        vod_id: *vods.get(&stretch.piece_id?)?,
        path: source.path.clone(),
        file_time: stretch.file_time(time),
        offset: stretch.at - stretch.from,
    })
}

/// Where `time` of `doc` is in its footage here, if it is.
fn find(app: &AppHandle, doc: Doc, time: f64) -> Option<Found> {
    let state = app.state::<AppState>();
    match doc {
        Doc::Vod(id) => {
            let source = crate::footage::find(app, &state.db.look(), id, time, time + 0.001)?;
            (!tools::served(&source.path)).then_some(Found {
                vod_id: id,
                file_time: time - source.offset,
                offset: source.offset,
                path: source.path,
            })
        }
        Doc::Edit(id) => {
            let mut edits = state.storyboards.edits.lock().unwrap();
            let db = state.db.look();
            let revision = db.revision(id).ok().flatten();
            let fresh = edits.get(&id).is_some_and(|p| p.revision == revision && p.made.elapsed() < PLANNED_FOR);
            if !fresh {
                let pieces = db.edit_pieces(id).ok()?;
                let timeline = Timeline::of(&pieces, crate::footage::covering(app, &db));
                let vods = pieces.iter().map(|p| (p.id, p.vod_id)).collect();
                edits.insert(id, Planned { revision, made: Instant::now(), timeline, vods });
            }
            let planned = edits.get(&id)?;
            locate(&planned.timeline, &planned.vods, time)
        }
    }
}

/// The storyboard frame to show for `time` of `doc`: the keyframe at or
/// before it in its footage, however far back (`Storyboard::shown_at`; for
/// an edit, that can be just before its piece starts), or while the
/// storyboard is still being made, the nearest one within its interval or
/// `within` seconds (the timeline's few pixels). Where it shows in `doc`,
/// and its JPEG. A storyboard missing or unfinished is asked for first.
fn frame_at(app: &AppHandle, doc: Doc, time: f64, within: f64) -> Option<(f64, Vec<u8>)> {
    let state = app.state::<AppState>();
    let found = find(app, doc, time)?;
    let file = file(app, found.vod_id, &found.path);
    let fingerprint = Fingerprint::of(&found.path).ok()?;
    let mut boards = state.storyboards.boards.lock().unwrap();
    if boards.len() > BOARDS_KEPT && !boards.contains_key(&file) {
        boards.clear();
    }
    let board = match boards.entry(file.clone()) {
        std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
        std::collections::hash_map::Entry::Vacant(e) => match Storyboard::open(&file) {
            Ok(board) => e.insert(board),
            Err(_) => {
                state.storyboards.push_front(found.vod_id);
                return None;
            }
        },
    };
    if board.older()
        && let Ok(now) = Storyboard::open(&file)
    {
        // Its file may have been made again since it was read.
        *board = now;
    }
    if !board.complete() {
        let _ = board.refresh();
    }
    if !board.of(&fingerprint) {
        // Of the file as it was: made again.
        boards.remove(&file);
        state.storyboards.push_front(found.vod_id);
        return None;
    }
    if !board.complete() {
        state.storyboards.push_front(found.vod_id);
    }
    let pts = board.shown_at(found.file_time, within)?;
    Some((pts + found.offset, board.frame(pts).ok()?))
}

/// The storyboard frame to show for `time` of `doc` (a VOD or an edit, in
/// its own time): the keyframe at or before it, or while its storyboard is
/// made, the nearest within `within` seconds or the storyboard's interval.
/// The time it shows at (8 bytes, a little-endian f64), then its JPEG.
/// Empty if there's none: no footage here, its storyboard not made yet, or
/// nothing near yet.
#[tauri::command]
pub(crate) async fn storyboard_frame(
    app: AppHandle,
    doc: Doc,
    time: f64,
    within: f64,
) -> crate::CmdResult<tauri::ipc::Response> {
    let found = tauri::async_runtime::spawn_blocking(move || frame_at(&app, doc, time, within.max(0.0)))
        .await
        .map_err(crate::err)?;
    let bytes = found.map_or_else(Vec::new, |(at, jpeg)| {
        let mut out = at.to_le_bytes().to_vec();
        out.extend(jpeg);
        out
    });
    Ok(tauri::ipc::Response::new(bytes))
}

#[cfg(test)]
mod tests;
