//! Footage (`vodscribe_core::footage`): where a stretch of a VOD plays from,
//! and a queue that downloads, one at a time, the sections of VODs from sites
//! that edits need, into their VODs' folders (`Home::footage`), telling the
//! page how far each is (`footage-progress`) and when it's in (`footage`).
//! What's in of the one downloading plays already (`footage::Growing`).
//! Sections no edit uses go about an hour after their last use (`tidy`), but
//! never while something is made from them.

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Context, Result, bail};
use serde::Serialize;
use tauri::Manager;
use vodscribe_core::asked::Queue;
use vodscribe_core::db::{Db, Vod};
pub(crate) use vodscribe_core::footage::lost;
use vodscribe_core::footage::{self, Growing, Source};
use vodscribe_core::homes::Home;
use vodscribe_core::looks::{self, Seen};
use vodscribe_core::settings::Settings;
use vodscribe_core::{Paths, clips, fetch, gone, mkv, tools};
use vodscribe_player::timeline::Timeline;

use crate::AppHandle;
use crate::AppState;

/// Sections no edit uses go once unused this long: the sites' terms don't
/// allow keeping their video, so it's kept only as long as a clip or an
/// edit's work needs it (fetched, then cut from at once), and fetched again
/// if needed later.
const UNUSED_FOR: Duration = Duration::from_secs(3600);
/// How often what's fetched is tidied, besides after each fetch.
const TIDY_EVERY: Duration = Duration::from_secs(600);
const PROGRESS_EVERY: Duration = Duration::from_millis(500);
/// How long the queue leaves alone a site that couldn't be reached, twice as
/// long after each try that fails so too, to `LONGEST_AWAY`.
const FIRST_AWAY: Duration = Duration::from_secs(5);
const LONGEST_AWAY: Duration = Duration::from_secs(5 * 60);
/// How long what the site said of a VOD is used for its sections.
const INFO_FOR: Duration = Duration::from_secs(20 * 60);
/// How long a download stopped is waited for (`Footage::let_go`): yt-dlp is
/// ended, not asked, so a moment.
const LET_GO_WITHIN: Duration = Duration::from_secs(5);

/// A stretch to fetch: VOD, start, end.
pub(crate) type Ask = (i64, f64, f64);

/// A site there's no way to (`fetch::is_offline`), no network most often.
/// What's to come from it still waits, with its places, rather than fail for
/// a reason that isn't its own (`Footage::unreached`); the others' goes on.
struct Away {
    /// `VodInfo::platform`.
    site: String,
    /// When it was last tried, and how long it's left alone from then.
    tried: Instant,
    wait: Duration,
}

impl Away {
    /// How long from `now` until it's tried again; none left once it's time.
    fn left(&self, now: Instant) -> Duration {
        self.wait.saturating_sub(now.saturating_duration_since(self.tried))
    }
}

#[derive(Default)]
pub(crate) struct Footage {
    /// Stretches to fetch.
    waiting: Mutex<VecDeque<Ask>>,
    /// The edits each stretch waiting or being fetched was asked for, whose
    /// places (`Db::keep_place`) a failed fetch takes away, once it's the
    /// last of the edit's (`over`).
    askers: Mutex<Vec<(Ask, i64)>>,
    /// The edits with a failed fetch and others still to come (`over`).
    failed: Mutex<Vec<i64>>,
    /// The stretches that couldn't be fetched, each with an edit it was asked
    /// for: not asked for again by that edit (`ask_for`) till it's opened
    /// again, or the user says to try again (`opened`). Its plan is made
    /// again at the news of each fetch, so one that fails would otherwise be
    /// fetched over and over.
    refused: Mutex<Vec<(Ask, i64)>>,
    /// The sites that couldn't be reached when last tried.
    away: Mutex<Vec<Away>>,
    /// Whether the user asked for footage, or to try again, since the queue
    /// took what it's fetching. Set and read under the queue's lock.
    told: AtomicBool,
    /// The site of each VOD asked for: the library isn't asked while the
    /// queue's locked, as what asks has the two the other way round.
    sites: Mutex<HashMap<i64, String>>,
    wake: Condvar,
    /// Held while a section downloads, so the queue and a render don't fetch the same one.
    fetching: Mutex<()>,
    /// Held while what edits use of a video is copied out of it (`keep_used`):
    /// two at once would write the same file.
    keeping: Mutex<()>,
    /// What the queue is fetching, and what stops it (the VOD removed, and
    /// nothing else using the stretch).
    current: Mutex<Option<(Ask, Arc<AtomicBool>)>>,
    /// The section downloading, and how far it's in.
    growing: Mutex<Option<Growing>>,
    /// The VODs whose sections something reads outside the clips' queue
    /// (`using`), once for each: `tidy` leaves theirs.
    using: Mutex<Vec<i64>>,
    /// The VODs whose sites are being asked about them ahead of a download
    /// (`look_ahead`), and what stops each.
    looking: Mutex<Vec<(i64, Arc<AtomicBool>)>>,
    /// The folders there may be sections in: those there were at the start,
    /// and each VOD's that one was fetched into since. `tidy` goes through
    /// these now and then, not through every VOD's.
    dirs: Mutex<BTreeSet<PathBuf>>,
    /// Ended (`close`): its threads stop; the tidying waits on `ended`.
    closed: Mutex<bool>,
    ended: Condvar,
    /// Its threads, for `close` to wait for.
    #[cfg(test)]
    threads: Mutex<Vec<std::thread::JoinHandle<()>>>,
}

/// How far a section's download is: to `usable` (the VOD's time) its footage
/// can be used already; before that's known, `progress` (0..1) is a guess
/// from what's downloaded.
#[derive(Serialize, Clone)]
struct Fetching {
    vod_id: i64,
    from: f64,
    to: f64,
    progress: f64,
    usable: Option<f64>,
}

#[derive(Serialize, Clone)]
struct Fetched {
    vod_id: i64,
    /// Why it couldn't be fetched, if it couldn't.
    error: Option<String>,
}

/// VOD `vod_id`'s footage, to go with it (it's erased), and what the site
/// said of it, kept for its sections.
pub(crate) fn to_erase(app: &AppHandle, vod_id: i64) -> Vec<PathBuf> {
    let paths = &app.state::<AppState>().paths;
    let homes = paths.homes_left(vod_id);
    let mut files: Vec<PathBuf> = homes.iter().flat_map(|home| footage::files(&home.footage(), vod_id)).collect();
    files.push(paths.source_footage_info(vod_id));
    files
}

/// Where VOD `vod_id`'s footage is.
fn dir(app: &AppHandle, vod_id: i64) -> PathBuf {
    app.state::<AppState>().paths.vod_home(vod_id).footage()
}

/// Every folder of footage there is, looked for on the disk.
fn dirs(paths: &vodscribe_core::Paths) -> Vec<PathBuf> {
    paths.folders().of(Home::footage)
}

/// What's said of a video on this computer that can't be found, after its title.
pub(crate) const NOT_THERE: &str = "isn't where it was on this computer.";

/// Whether VOD `vod_id`'s video can't be had as things are, to make a clip of
/// it again: it was deleted (`Db::set_gone`), or it can only be here
/// (`here_only`) and isn't, whether deleted, moved or on a drive that's away.
/// One gone from its site isn't known to be till it's asked for.
pub(crate) fn cant_be_had(db: &Db, vod_id: i64) -> bool {
    if db.is_gone(vod_id).unwrap_or(false) {
        return true;
    }
    let Some(vod) = db.vod(vod_id).ok().flatten() else { return false };
    here_only(&vod) && only_file(db, &vod).is_none_or(|file| looks::at(&file) != Seen::File)
}

/// Whether VOD `vod_id`'s own video is on this computer, all of it: its file,
/// or the one kept of it. Not what else here holds some of it (a clip's file,
/// a section), which may go at any time.
pub(crate) fn on_this_computer(db: &Db, vod_id: i64) -> bool {
    let Some(vod) = db.vod(vod_id).ok().flatten() else { return false };
    !db.is_gone(vod_id).unwrap_or(false) && footage::own_file(db, &vod).ok().flatten().is_some()
}

/// The one file that holds the footage of `vod`, if it can only be here
/// (`here_only`).
fn only_file(db: &Db, vod: &Vod) -> Option<PathBuf> {
    let file = if footage::is_kept(vod) { db.media_path(vod.id).ok().flatten() } else { vod.source_path.clone() };
    file.map(PathBuf::from)
}

/// Whether `vod`'s footage can't be fetched, only found here: a file on this
/// computer, or a kept stretch (`footage::is_kept`).
pub(crate) fn here_only(vod: &Vod) -> bool {
    vod.source_path.is_some() || footage::is_kept(vod)
}

/// Keeps what edits play of VOD `vod_id`'s downloaded video, and what clips
/// still to be made are made from, as footage (`footage::keep`): the video's
/// about to be deleted, and its site may not have the VOD any more. An error
/// if some of it can't be kept, as with the video on a disk that's away: it
/// may be back.
pub(crate) fn keep_used(app: &AppHandle, vod_id: i64) -> Result<()> {
    let state = app.state::<AppState>();
    let _one = state.footage.keeping.lock().unwrap_or_else(|e| e.into_inner());
    let (vod, video, used) = {
        let db = state.db.lock().unwrap();
        let Some(vod) = db.vod(vod_id)? else { return Ok(()) };
        let Some(video) = db.media_path(vod_id)?.map(PathBuf::from) else { return Ok(()) };
        let mut used = db.piece_ranges()?;
        used.extend(db.unmade_ranges()?);
        (vod, video, used)
    };
    let used: Vec<(f64, f64)> =
        used.into_iter().filter(|&(id, _, _)| id == vod_id).map(|(_, start, end)| (start, end)).collect();
    // (A kept stretch is that video: nothing else is looked for.)
    if used.is_empty() || footage::is_kept(&vod) {
        return Ok(());
    }
    match looks::at(&video) {
        Seen::File => {}
        // (A disk mounted on the videos' folder leaves it empty.)
        Seen::Gone if video.parent().is_some_and(gone::has_files) => return Ok(()),
        Seen::Gone | Seen::Away => bail!("Its video isn't there. Its disk may not be connected."),
    }
    let ffmpeg = tools::find_ffmpeg(&state.paths.bin()).context(crate::worker::NO_FFMPEG)?;
    footage::keep(&ffmpeg, &video, &dir(app, vod_id), vod_id, &used, vod.info.duration)
}

/// Tells the page VOD `vod_id`'s footage isn't where it was: the edits that
/// play it look again.
pub(crate) fn moved(app: &AppHandle, vod_id: i64) {
    crate::page::emit(app, "footage", Fetched { vod_id, error: None });
}

/// The footage of `start`..`end` of VOD `vod_id`, if it's here (or in already
/// of the section downloading).
pub(crate) fn find(app: &AppHandle, db: &Db, vod_id: i64, start: f64, end: f64) -> Option<Source> {
    footage::find(db, &dir(app, vod_id), vod_id, start, end).ok().flatten().or_else(|| {
        let state = app.state::<AppState>();
        let source = state.footage.coming(vod_id, start, end)?;
        Some(served(&state, source))
    })
}

/// Keeps VOD `vod_id`'s sections from `tidy` till it's dropped: for what's
/// made from them outside the clips' queue. Taken before its footage is
/// looked for (`find`).
pub(crate) fn using(app: &AppHandle, vod_id: i64) -> Using {
    app.state::<AppState>().footage.using.lock().unwrap().push(vod_id);
    Using { app: app.clone(), vod_id }
}

/// A use of a VOD's sections, till it's dropped (`using`).
pub(crate) struct Using {
    app: AppHandle,
    vod_id: i64,
}

impl Drop for Using {
    fn drop(&mut self) {
        // Dropped as a panic unwinds too: another one here would end the process.
        let Some(state) = self.app.try_state::<AppState>() else { return };
        let mut using = state.footage.using.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(at) = using.iter().position(|&v| v == self.vod_id) {
            using.swap_remove(at);
        }
    }
}

/// Deletes the sections no edit uses (its site may not have the VOD any
/// more) once unused for `UNUSED_FOR`, or all of them if `now`. Not those a
/// clip being made, or waiting to be, is made from (`Db::unmade_ranges`),
/// nor those in use elsewhere (`using`), nor those of a VOD whose video is
/// wanted, which may be about to be kept from one. An error, and none
/// deleted, if the library can't say what's used: an edit's may be the only
/// copy left. A file that's no section isn't touched.
fn tidy(app: &AppHandle, now: bool) -> Result<()> {
    let state = app.state::<AppState>();
    // Found before the library's held, and only those with something in them:
    // there may be thousands. (One whose first section comes in meanwhile has
    // none unused yet.)
    let mut dirs = match now {
        true => dirs(&state.paths),
        false => state.footage.dirs.lock().unwrap().iter().cloned().collect(),
    };
    dirs.retain(|dir| std::fs::read_dir(dir).is_ok_and(|mut files| files.next().is_some()));
    let gone: Vec<PathBuf> = {
        // Held till they're out of use: what's to read a section finds it
        // under the same lock (`find`), so it's either counted here, or
        // looks after and finds the section gone.
        let db = state.db.lock().unwrap();
        let mut used = db.piece_ranges()?;
        used.extend(db.unmade_ranges()?);
        let mut using = state.footage.using.lock().unwrap().clone();
        using.extend(db.wanted_videos()?.into_iter().map(|(id, _)| id));
        let (age, cap) = if now { (Duration::ZERO, 0) } else { (UNUSED_FOR, u64::MAX) };
        let kept = |path: &std::path::Path| {
            footage::section_of(path).is_none_or(|(vod, from, to)| {
                using.contains(&vod) || used.iter().any(|&(v, start, end)| v == vod && from < end && to > start)
            })
        };
        dirs.iter().flat_map(|dir| footage::tidy(dir, age, cap, kept)).collect()
    };
    // Deleted with the library let go: many big files can take a while.
    for path in gone {
        let _ = std::fs::remove_file(path);
    }
    Ok(())
}

/// `tidy`, now and then or after a fetch: a failure is only said.
fn tidy_unused(app: &AppHandle) {
    if let Err(e) = tidy(app, false) {
        eprintln!("fetched video not tidied: {e:#}");
    }
}

/// How many bytes the footage kept takes, what's kept of removed VODs too
/// (`stretches_bytes`).
#[tauri::command]
pub(crate) async fn footage_bytes(app: AppHandle) -> u64 {
    let paths = app.state::<AppState>().paths.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let entries = dirs(&paths).into_iter().flat_map(std::fs::read_dir).flatten().flatten();
        let sections: u64 = entries.filter_map(|e| e.metadata().ok()).filter(|m| m.is_file()).map(|m| m.len()).sum();
        sections + stretches_bytes(&app)
    })
    .await
    .unwrap_or(0)
}

/// How many bytes the stretches kept of removed VODs for the edits that use
/// them take (`footage::is_kept`). Their files are among the downloaded
/// videos, but they aren't any to the user, nor deleted with them.
pub(crate) fn stretches_bytes(app: &AppHandle) -> u64 {
    let files: Vec<String> = {
        let state = app.state::<AppState>();
        let db = state.db.look();
        let kept = db.vods().unwrap_or_default().into_iter().filter(footage::is_kept);
        kept.filter_map(|v| db.media_path(v.id).ok().flatten()).collect()
    };
    files.iter().filter_map(|file| std::fs::metadata(file).ok()).map(|m| m.len()).sum()
}

/// Deletes the footage kept, but what edits use and what's being made from;
/// an error if the library can't say what that is, and nothing's deleted.
#[tauri::command]
pub(crate) async fn clear_footage(app: AppHandle) -> crate::CmdResult<()> {
    tauri::async_runtime::spawn_blocking(move || tidy(&app, true)).await.map_err(crate::err)?.map_err(|e| {
        eprintln!("fetched video not deleted: {e:#}");
        "The fetched video wasn't deleted: VODscribe couldn't read what your edits use of it.".into()
    })
}

/// Where the footage of stretches of VODs (VOD, start, end) is here, stretch
/// by stretch (`footage::covering`: a VOD's files are looked for once,
/// however many of an edit's pieces are asked), the section downloading as
/// far as it's in (read through the media server, as `served`).
pub(crate) fn covering<'a>(app: &AppHandle, db: &'a Db) -> impl Fn(i64, f64, f64) -> Vec<footage::Covered> + 'a {
    let (app, of) = (app.clone(), app.clone());
    let growing = app.state::<AppState>().footage.growing.lock().unwrap().clone();
    let downloading = growing.as_ref().map(|g| g.path.clone());
    let cover = footage::covering(db, move |vod_id| dir(&of, vod_id), growing);
    move |vod_id, start, end| {
        let found = cover(vod_id, start, end).unwrap_or_default();
        found
            .into_iter()
            .map(|(a, b, source)| {
                let downloading = downloading.as_ref() == Some(&source.path);
                (a, b, if downloading { served(&app.state::<AppState>(), source) } else { source })
            })
            .collect()
    }
}

/// `source`, of the section downloading, read through the media server
/// rather than from its file, which the download renames when it's done:
/// on Windows that fails while ffmpeg has the file open (media.rs).
fn served(state: &AppState, source: Source) -> Source {
    match &source.section {
        Some(name) => Source { path: crate::media::footage_url(state, name), ..source },
        None => source,
    }
}

/// Whether `source`, which `find` gave for `start`..`end` of VOD `vod_id`, was
/// of the section downloading and has gone since: its download stopped or
/// failed, or its video is kept and it isn't needed. Whatever ffmpeg made of
/// it is to be made again: it can end well then, with nothing in its file.
pub(crate) fn went(app: &AppHandle, vod_id: i64, start: f64, end: f64, source: &Source) -> bool {
    let now = || find(app, &app.state::<AppState>().db.lock().unwrap(), vod_id, start, end);
    tools::served(&source.path) && now().is_none_or(|now| now.section != source.section)
}

/// The file footage section `name` is in now (`footage::section_stem`): the
/// part file while it downloads, then yt-dlp's finished file beside it, then
/// that moved beside its place in its VOD's footage folder, then the one kept there.
pub(crate) fn section_file(app: &AppHandle, name: &str) -> Option<PathBuf> {
    let state = app.state::<AppState>();
    let (vod_id, ..) = footage::section_of(std::path::Path::new(name))?;
    let growing = state
        .footage
        .growing
        .lock()
        .unwrap()
        .as_ref()
        .and_then(|g| (footage::section_stem(g.vod_id, g.from, g.to) == name).then(|| g.path.clone()));
    let prefix = format!("footage-{name}.");
    let finished = || {
        std::fs::read_dir(state.paths.work()).ok()?.flatten().map(|e| e.path()).find(|p| {
            let file = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
            file.starts_with(&prefix)
                && !file.ends_with(".part")
                && !file.ends_with(".json")
                && !file.ends_with(".ytdl")
        })
    };
    growing
        .filter(|p| p.is_file())
        .or_else(finished)
        // Moved beside its place, not yet into it.
        .or_else(|| Some(state.paths.source_footage_part(vod_id, name)).filter(|p| p.is_file()))
        .or_else(|| Some(state.paths.source_footage(vod_id, name)).filter(|p| p.is_file()))
}

/// The frame of VOD `vod_id` at `at` seconds, a JPEG `width` wide (at most
/// 960), from its footage here; empty if there's none of that moment yet.
#[tauri::command]
pub(crate) async fn vod_frame(
    app: AppHandle,
    vod_id: i64,
    at: f64,
    width: u32,
) -> crate::CmdResult<tauri::ipc::Response> {
    let bytes = tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let source = {
            let db = state.db.look();
            find(&app, &db, vod_id, at, at + 0.001)
        };
        let ffmpeg = tools::find_ffmpeg(&state.paths.bin());
        source
            .zip(ffmpeg)
            .and_then(|(s, ffmpeg)| vodscribe_core::local::frame(&ffmpeg, &s.path, at - s.offset, width.min(960)).ok())
            .unwrap_or_default()
    })
    .await
    .map_err(crate::err)?;
    Ok(tauri::ipc::Response::new(bytes))
}

impl Footage {
    /// Drops what the queue has waiting, stops its download and waits (a
    /// while at most) for it to end: what it's made with is about to be
    /// deleted. None begins while what's returned is held. An edit asks again
    /// for what it lacks once it's opened.
    pub(crate) fn let_go(&self) -> Option<std::sync::MutexGuard<'_, ()>> {
        let end = Instant::now() + LET_GO_WITHIN;
        loop {
            // Each time round: an edit that's open asks again as its download stops.
            // (Each keeps its place: what's stopped here is still wanted.)
            let _ = self.stop(|_| true);
            match self.fetching.try_lock() {
                Ok(held) => return Some(held),
                Err(std::sync::TryLockError::Poisoned(e)) => return Some(e.into_inner()),
                Err(std::sync::TryLockError::WouldBlock) if Instant::now() < end => {
                    std::thread::sleep(Duration::from_millis(20));
                }
                Err(std::sync::TryLockError::WouldBlock) => {
                    eprintln!("A section of footage is still downloading");
                    return None;
                }
            }
        }
    }

    /// Starts fetching what's asked, once the app's state is in place;
    /// first, tidies `dirs`, the folders of footage there are, then asks for
    /// what it was fetching when the app last stopped (`left`: the sections
    /// the start found downloading, `tidy_work`).
    pub(crate) fn run(&self, app: AppHandle, left: Vec<Ask>, dirs: Vec<PathBuf>) -> Result<()> {
        self.dirs.lock().unwrap().extend(dirs.iter().cloned());
        let thread = std::thread::Builder::new().name("footage".into()).spawn(move || {
            crate::library::own_work();
            let state = app.state::<AppState>();
            // What a tidying cut short left; not through a link, where the
            // files would be the user's.
            for dir in dirs.iter().filter(|dir| dir.exists() && crate::receive::own_folder(dir)) {
                footage::delete_left_aside(dir);
            }
            tidy_unused(&app);
            for (edit, stretches) in left_unfinished(&app, &left) {
                state.footage.ask(&state.db.lock().unwrap(), stretches, edit);
            }
            // And now and then, so what's unused goes though nothing more is fetched.
            let every = app.clone();
            let tidying = std::thread::Builder::new().name("footage-tidy".into()).spawn(move || {
                crate::library::own_work();
                let footage = &every.state::<AppState>().footage;
                loop {
                    let closed = footage.closed.lock().unwrap();
                    if *footage.ended.wait_timeout_while(closed, TIDY_EVERY, |closed| !*closed).unwrap().0 {
                        return;
                    }
                    tidy_unused(&every);
                }
            });
            #[cfg(test)]
            if let Ok(tidying) = tidying {
                state.footage.threads.lock().unwrap().push(tidying);
            }
            #[cfg(not(test))]
            drop(tidying);
            loop {
                let stop = Arc::new(AtomicBool::new(false));
                let (vod_id, start, end) = {
                    let mut waiting = state.footage.waiting.lock().unwrap();
                    let next = loop {
                        if *state.footage.closed.lock().unwrap() {
                            return;
                        }
                        waiting = match state.footage.next(&mut waiting, crate::system::now(&app)) {
                            Ok(next) => break next,
                            Err(Some(left)) => state.footage.wake.wait_timeout(waiting, left).unwrap().0,
                            Err(None) => state.footage.wake.wait(waiting).unwrap(),
                        };
                    };
                    // What it's fetching, known before the queue is let go, so
                    // a removal in between can stop it.
                    *state.footage.current.lock().unwrap() = Some((next, stop.clone()));
                    next
                };
                let mut result = ensure(&app, vod_id, start, end, &stop, &|_| {});
                // It may be ffmpeg alone that's kept off the network, which
                // fetches it, or only VODscribe's own ffmpeg that can't be had
                // (`ffmpeg_for_links`). So yt-dlp asks the site: if it's there
                // it's tried once more, as the connection may only have
                // dropped, and one that fails then has failed, as any other.
                let mut there = false;
                if result.as_ref().is_err_and(fetch::is_offline) {
                    match look_up(&app, vod_id, &stop) {
                        Err(e) if vodscribe_core::is_canceled(&e) || fetch::is_offline(&e) => result = Err(e),
                        _ => {
                            there = true;
                            result = ensure(&app, vod_id, start, end, &stop, &|_| {});
                        }
                    }
                }
                *state.footage.current.lock().unwrap() = None;
                // What's done with goes, after each.
                tidy_unused(&app);
                // Stopped (the VOD removed) is no failure.
                let error = result.err().filter(|e| !vodscribe_core::is_canceled(e));
                let offline = !there && error.as_ref().is_some_and(fetch::is_offline);
                if offline {
                    state.footage.unreached((vod_id, start, end), crate::system::now(&app));
                }
                if let Some(e) = &error {
                    eprintln!("footage of {vod_id} at {start}: {e:#}");
                }
                // One that failed isn't asked again at each start, nor at each
                // plan of its edit, for good: it waits for the edit to be
                // opened again (`opened`), as a failed video download waits
                // for "Keep video". A quit's stop isn't a failure. One that waits
                // for the network isn't over. (Under the library's lock, as an
                // edit asks: `ask_for`.)
                if !offline {
                    let db = state.db.lock().unwrap();
                    if !db.writes_stopped() {
                        for edit in state.footage.over((vod_id, start, end), error.is_some()) {
                            let _ = db.forget_asked(Queue::Footage, edit);
                        }
                    }
                }
                crate::page::emit(&app, "footage", Fetched { vod_id, error: error.map(|e| format!("{e:#}")) });
            }
        })?;
        #[cfg(test)]
        self.threads.lock().unwrap().push(thread);
        #[cfg(not(test))]
        drop(thread);
        Ok(())
    }

    /// Ends the queue for good: what's waiting is dropped, the download
    /// under way is stopped, and its threads end; returns once they have.
    /// For the tests' app (`testkit`), which ends with its test.
    #[cfg(test)]
    pub(crate) fn close(&self) {
        // Under the queue's lock, where the thread takes its next and says
        // what it's fetching: it either sees `closed` before it takes one,
        // or what it took is stopped here.
        {
            let mut waiting = self.waiting.lock().unwrap();
            *self.closed.lock().unwrap() = true;
            if let Some((_, stop)) = &*self.current.lock().unwrap() {
                stop.store(true, Ordering::Relaxed);
            }
            for (_, stop) in &*self.looking.lock().unwrap() {
                stop.store(true, Ordering::Relaxed);
            }
            waiting.clear();
            self.wake.notify_all();
        }
        self.ended.notify_all();
        // Till none is left: the main thread adds the tidying's.
        loop {
            let Some(thread) = self.threads.lock().unwrap().pop() else { break };
            let _ = thread.join();
        }
    }

    /// Stops fetching VOD `vod_id`'s footage (it's being removed): what's
    /// waiting, and the download under way. A stretch with some of `used` in
    /// it (seconds of the VOD that other clips still play) carries on; with
    /// none, its site being asked ahead of a download (`look_ahead`) stops too.
    /// The edits with none left to come and one that failed before: their places
    /// go, as when their last is over (`over`).
    pub(crate) fn stop_vod(&self, vod_id: i64, used: &[(f64, f64)]) -> Vec<i64> {
        if used.is_empty() {
            for (_, stop) in self.looking.lock().unwrap().iter().filter(|(id, _)| *id == vod_id) {
                stop.store(true, Ordering::Relaxed);
            }
        }
        let stopped =
            self.stop(|&(v, from, to)| v == vod_id && !used.iter().any(|&(start, end)| start < to && end > from));
        self.done_with(&self.askers.lock().unwrap(), stopped)
    }

    /// Stops fetching the stretches `stops` finds: what's waiting, and the
    /// download under way. Each with the edits it was asked for. All at once:
    /// one asked for again between the two would be fetched for no one, or
    /// its download, just begun, stopped.
    fn stop(&self, stops: impl Fn(&Ask) -> bool) -> Vec<(Ask, i64)> {
        let mut waiting = self.waiting.lock().unwrap();
        let mut askers = self.askers.lock().unwrap();
        waiting.retain(|ask| !stops(ask));
        let (stopped, others) = askers.drain(..).partition(|(ask, _)| stops(ask));
        *askers = others;
        if let Some((ask, stop)) = &*self.current.lock().unwrap()
            && stops(ask)
        {
            stop.store(true, Ordering::Relaxed);
        }
        stopped
    }

    /// Of the edits of `over`, asks that are over, those that wait for none
    /// of `askers` and had one that failed: they're no longer noted as such.
    fn done_with(&self, askers: &[(Ask, i64)], over: Vec<(Ask, i64)>) -> Vec<i64> {
        let mut with_failed = self.failed.lock().unwrap();
        let mut done = Vec::new();
        for (_, edit) in over {
            let more = askers.iter().any(|&(_, e)| e == edit);
            if !more && let Some(at) = with_failed.iter().position(|&e| e == edit) {
                with_failed.swap_remove(at);
                done.push(edit);
            }
        }
        done
    }

    /// The footage of `start`..`end` of VOD `vod_id` in the section
    /// downloading, if that's in already.
    fn coming(&self, vod_id: i64, start: f64, end: f64) -> Option<Source> {
        self.growing.lock().unwrap().as_ref()?.find(vod_id, start, end)
    }

    /// Fetches the footage of each stretch (VOD, start, end) edit `edit`
    /// lacks, after what's asked already; whether any was new: not waiting,
    /// or not asked for this edit.
    fn ask(&self, db: &Db, stretches: Vec<Ask>, edit: i64) -> bool {
        let site = |vod_id| db.vod(vod_id).ok().flatten().map(|vod| vod.info.platform).unwrap_or_default();
        for &(vod_id, ..) in &stretches {
            self.sites.lock().unwrap().entry(vod_id).or_insert_with(|| site(vod_id));
        }
        let mut waiting = self.waiting.lock().unwrap();
        let mut askers = self.askers.lock().unwrap();
        let mut new = false;
        for ask in stretches {
            if !askers.contains(&(ask, edit)) {
                askers.push((ask, edit));
                // Asked by the user, just now: its site is tried at once.
                self.told.store(true, Ordering::Relaxed);
                let sites = self.sites.lock().unwrap();
                self.away.lock().unwrap().retain(|away| sites.get(&ask.0) != Some(&away.site));
                new = true;
            }
            if !waiting.contains(&ask) {
                waiting.push_back(ask);
                new = true;
            }
        }
        self.wake.notify_one();
        new
    }

    /// Takes the next of `waiting` to fetch at `now`: the first whose site
    /// isn't left alone. With none, how long till one's site is tried again,
    /// if any waits.
    fn next(&self, waiting: &mut VecDeque<Ask>, now: Instant) -> Result<Ask, Option<Duration>> {
        let (sites, away) = (self.sites.lock().unwrap(), self.away.lock().unwrap());
        let left = |ask: &Ask| {
            let away = away.iter().find(|away| sites.get(&ask.0) == Some(&away.site));
            away.map_or(Duration::ZERO, |away| away.left(now))
        };
        let next = waiting.iter().position(|ask| left(ask).is_zero()).and_then(|at| waiting.remove(at));
        if next.is_some() {
            self.told.store(false, Ordering::Relaxed);
        }
        next.ok_or_else(|| waiting.iter().map(left).min())
    }

    /// There was no way to stretch `ask`'s site at `now`: it waits again,
    /// after the others, so that each of that site's has its turn. Not if
    /// it's no longer asked for (its VOD removed). The user's word given
    /// during the try (`told`) counts after it: the site isn't left alone.
    fn unreached(&self, ask: Ask, now: Instant) {
        let mut waiting = self.waiting.lock().unwrap();
        let asked = self.askers.lock().unwrap().iter().any(|(a, _)| *a == ask);
        if asked && !waiting.contains(&ask) {
            waiting.push_back(ask);
        }
        if self.told.load(Ordering::Relaxed) {
            return;
        }
        let site = self.sites.lock().unwrap().get(&ask.0).cloned().unwrap_or_default();
        let mut away = self.away.lock().unwrap();
        match away.iter_mut().find(|away| away.site == site) {
            Some(away) => (away.tried, away.wait) = (now, (away.wait * 2).min(LONGEST_AWAY)),
            None => away.push(Away { site, tried: now, wait: FIRST_AWAY }),
        }
    }

    /// Something came from `site`, for the queue or for a clip or a render:
    /// what waits for it is tried now.
    fn reached(&self, site: &str) {
        // Under the queue's lock, or its thread, about to wait, wouldn't hear.
        let _waiting = self.waiting.lock().unwrap();
        self.away.lock().unwrap().retain(|away| away.site != site);
        self.wake.notify_one();
    }

    /// The fetch of stretch `ask` is over, and `failed` or not: the edits
    /// whose places go. An edit has one place for all it lacks, so it keeps
    /// it while another of its stretches waits, and loses it with the last
    /// if any of them failed. None if `ask` waits again (asked meanwhile);
    /// if it failed, it's no longer waited for by those who did.
    fn over(&self, ask: Ask, failed: bool) -> Vec<i64> {
        let mut waiting = self.waiting.lock().unwrap();
        let mut askers = self.askers.lock().unwrap();
        if failed {
            waiting.retain(|a| *a != ask);
        } else if waiting.contains(&ask) {
            return Vec::new();
        }
        let (theirs, others): (Vec<_>, Vec<_>) = askers.drain(..).partition(|(a, _)| *a == ask);
        *askers = others;
        if failed {
            self.refused.lock().unwrap().extend(&theirs);
            let mut with_failed = self.failed.lock().unwrap();
            for &(_, edit) in &theirs {
                if !with_failed.contains(&edit) {
                    with_failed.push(edit);
                }
            }
        }
        self.done_with(&askers, theirs)
    }

    /// Fetches the footage of each of `stretches` that edit `edit` lacks,
    /// after what's asked already: the edit's place kept in `db` for a start
    /// after a quit (`Db::keep_place`), unless it asked for all of it already.
    /// Not what couldn't be fetched since it was opened (`refused`).
    pub(crate) fn ask_for(&self, db: &Db, edit: i64, mut stretches: Vec<Ask>) {
        {
            let refused = self.refused.lock().unwrap();
            stretches.retain(|&ask| !refused.contains(&(ask, edit)));
        }
        if self.ask(db, stretches, edit) {
            db.keep_place(Queue::Footage, edit);
        }
    }

    /// Edit `edit` is being opened, or tried again while it's open
    /// (`player::retry_footage`): what of its footage couldn't be fetched
    /// before can be asked for again, and what waits for the network is
    /// tried at once.
    pub(crate) fn opened(&self, edit: i64) {
        self.refused.lock().unwrap().retain(|&(_, e)| e != edit);
        // (Under the queue's lock, as in `reached`.)
        let _waiting = self.waiting.lock().unwrap();
        self.told.store(true, Ordering::Relaxed);
        self.away.lock().unwrap().clear();
        self.wake.notify_one();
    }
}

/// Has yt-dlp look VOD `vod_id` up afresh, for its next section.
fn look_up(app: &AppHandle, vod_id: i64, stop: &AtomicBool) -> Result<()> {
    let state = app.state::<AppState>();
    let vod = state.db.lock().unwrap().vod(vod_id)?.context("That VOD is gone.")?;
    let yt_dlp = tools::find_yt_dlp(&state.paths.bin()).context(fetch::NO_YT_DLP)?;
    fetch::probe(&yt_dlp, &vod.info.url, &state.paths.source_footage_info(vod_id), stop)?;
    Ok(())
}

/// Whether what the site said of a VOD, kept at `info`, still serves for
/// its sections: a file there, not a link, which is never the app's.
fn is_fresh(info: &std::path::Path) -> bool {
    let young = |at: SystemTime| at.elapsed().is_ok_and(|age| age < INFO_FOR);
    std::fs::symlink_metadata(info).is_ok_and(|m| m.is_file() && m.modified().is_ok_and(young))
}

/// Whether what VOD `id`'s site said of it still serves for its sections: as
/// kept for them, or else as said when it was added or its sound was
/// downloaded (`Paths::source_info`), which is kept for them too from then,
/// as old as it is.
fn known(paths: &Paths, id: i64) -> bool {
    let (info, added) = (paths.source_footage_info(id), paths.source_info(id));
    let keep = || -> std::io::Result<()> {
        let said = std::fs::metadata(&added)?.modified()?;
        let part = beside(paths);
        vodscribe_core::fresh::copy(&added, &part)?;
        std::fs::File::options().write(true).open(&part)?.set_modified(said)?;
        std::fs::rename(&part, &info)
    };
    is_fresh(&info) || (is_fresh(&added) && keep().is_ok())
}

/// Where what a site said is written before it's put in its place, so a
/// download never reads half of it.
fn beside(paths: &Paths) -> PathBuf {
    let nanos = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default().as_nanos();
    paths.temp_probe(nanos)
}

/// Asks VOD `id`'s site about it (yt-dlp takes seconds) once Play is
/// pressed, while the note on whose videos to download is still being read,
/// so its video begins to come in as soon as that's answered: `ensure_as`
/// finds the answer, or waits for the one under way. For a VOD from a site
/// without its own player, whose video isn't here or coming; nothing for any
/// other, or when what its site said is known already (`known`). A failure
/// is kept quiet, as the download asks again and says why.
#[tauri::command]
pub(crate) async fn look_ahead(app: AppHandle, id: i64) {
    let _ = tauri::async_runtime::spawn_blocking(move || {
        if let Err(e) = look(&app, id)
            && cfg!(debug_assertions)
            && !vodscribe_core::is_canceled(&e)
        {
            eprintln!("VOD {id}: its site asked ahead: {e:#}");
        }
    })
    .await;
}

/// `look_ahead`'s place (`Footage::looking`), left when it ends, however it
/// ends.
struct Looking<'a>(&'a Footage, Arc<AtomicBool>);

impl<'a> Looking<'a> {
    /// None when VOD `id`'s site is being asked already. Another's goes on
    /// beside it: a download may be waiting for that.
    fn claim(footage: &'a Footage, id: i64) -> Option<Self> {
        let mut looking = footage.looking.lock().unwrap();
        if looking.iter().any(|(other, _)| *other == id) {
            return None;
        }
        let stop = Arc::new(AtomicBool::new(false));
        looking.push((id, stop.clone()));
        Some(Looking(footage, stop))
    }
}

impl Drop for Looking<'_> {
    fn drop(&mut self) {
        self.0.looking.lock().unwrap().retain(|(_, stop)| !Arc::ptr_eq(stop, &self.1));
    }
}

fn look(app: &AppHandle, id: i64) -> Result<()> {
    let state = app.state::<AppState>();
    let paths = &state.paths;
    let vod = {
        let db = state.db.lock().unwrap();
        let Some(vod) = db.vod(id)?.filter(|v| {
            v.listed && !v.media && v.source_path.is_none() && vodscribe_core::pipeline::keeps_video(&v.info.platform)
        }) else {
            return Ok(());
        };
        if state.videos.wanted(id) || known(paths, id) {
            return Ok(());
        }
        vod
    };
    let Some(looking) = Looking::claim(&state.footage, id) else { return Ok(()) };
    let yt_dlp = tools::find_yt_dlp(&paths.bin()).context(fetch::NO_YT_DLP)?;
    std::fs::create_dir_all(paths.work())?;
    let part = beside(paths);
    let asked = fetch::probe(&yt_dlp, &vod.info.url, &part, &looking.1).and_then(|_| {
        // Into place only while the VOD's still there: its removal deletes it.
        let db = state.db.lock().unwrap();
        if db.vod(id)?.is_some_and(|v| v.listed) {
            std::fs::rename(&part, paths.source_footage_info(id))?;
        }
        Ok(())
    });
    let _ = std::fs::remove_file(&part);
    asked
}

/// Makes sure the footage of `start`..`end` of VOD `vod_id` is here,
/// downloading a section (`footage::section`) of it if not, telling
/// `progress` how far the download is (0 to 1).
pub(crate) fn ensure(
    app: &AppHandle,
    vod_id: i64,
    start: f64,
    end: f64,
    stop: &AtomicBool,
    progress: &(dyn Fn(f64) + Sync),
) -> Result<()> {
    ensure_as(app, vod_id, (start, end), None, false, stop, progress).map(|_| ())
}

/// `ensure`, but behind another download it waits only till its footage is
/// in of that one (`find`), which can be all of a VOD's video, for hours. For
/// what reads one stretch: in a file still being written, ffmpeg reads from
/// the start to get to each.
pub(crate) fn ensure_once_in(
    app: &AppHandle,
    vod_id: i64,
    start: f64,
    end: f64,
    stop: &AtomicBool,
    progress: &(dyn Fn(f64) + Sync),
) -> Result<()> {
    ensure_as(app, vod_id, (start, end), None, true, stop, progress).map(|_| ())
}

/// The footage of all of VOD `vod_id` (`duration` long, as its site says)
/// as it plays here: what's in of a section of all of it downloading (and
/// of any other footage), the rest waiting for it. For a VOD from a site
/// without its own player while its video downloads (videos.rs): it plays
/// as far as it's in.
pub(crate) fn whole_timeline(app: &AppHandle, db: &Db, vod_id: i64, duration: f64) -> Timeline {
    Timeline::covering(duration, covering(app, db)(vod_id, 0.0, duration))
}

/// `ensure`, the section's formats chosen by `selector` (yt-dlp's format
/// selection; None: the Storage height's, `clips::selector`), or in already
/// of another downloading if `once_in` (`ensure_once_in`). Whether it was
/// downloaded by this, and so has formats of `selector`: not where it was
/// here, or came with another download meanwhile.
pub(crate) fn ensure_as(
    app: &AppHandle,
    vod_id: i64,
    (start, end): (f64, f64),
    selector: Option<&str>,
    once_in: bool,
    stop: &AtomicBool,
    progress: &(dyn Fn(f64) + Sync),
) -> Result<bool> {
    let state = app.state::<AppState>();
    // On the disk already, it waits for no download: another VOD's can take hours.
    if footage::find(&state.db.lock().unwrap(), &dir(app, vod_id), vod_id, start, end)?.is_some() {
        return Ok(false);
    }
    // After its site has answered, if it's being asked about already
    // (`look_ahead`): waited for here, as others download meanwhile. Then
    // behind another download (the queue's, for an edit playing). Stoppable.
    let asked = || state.footage.looking.lock().unwrap().iter().any(|(id, _)| *id == vod_id);
    let _one = loop {
        if !asked() {
            match state.footage.fetching.try_lock() {
                Ok(one) => break one,
                Err(std::sync::TryLockError::Poisoned(e)) => break e.into_inner(),
                Err(std::sync::TryLockError::WouldBlock) => {}
            }
            if once_in && state.footage.coming(vod_id, start, end).is_some() {
                return Ok(false);
            }
        }
        if stop.load(Ordering::Relaxed) {
            return Err(vodscribe_core::Canceled.into());
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    let vod = {
        let db = state.db.lock().unwrap();
        if find(app, &db, vod_id, start, end).is_some() {
            return Ok(false);
        }
        db.vod(vod_id)?.context("That VOD is gone.")?
    };
    if here_only(&vod) {
        bail!("“{}” {NOT_THERE}", vod.info.title);
    }
    let paths = &state.paths;
    let yt_dlp = tools::find_yt_dlp(&paths.bin()).context(fetch::NO_YT_DLP)?;
    let ffmpeg = tools::find_ffmpeg(&paths.bin()).context(crate::worker::NO_FFMPEG)?;
    let ffmpeg = tools::ffmpeg_for_links(&paths.bin(), &ffmpeg, stop, &crate::setup::ffmpeg_coming(app))?;
    let (from, to) = footage::section(start, end, vod.info.duration);
    let name = footage::section_stem(vod_id, from, to);
    let work = paths.work();
    std::fs::create_dir_all(&work)?;
    let prefix = format!("footage-{name}");
    // What the site says of the VOD, asked once for a while rather than for
    // each section (an edit can need many): kept beside, outside this
    // section's files. A download it no longer serves asks again
    // (`download_or_reprobe`), and so does a link there, which is never the
    // app's (`is_fresh`).
    let info = paths.source_footage_info(vod_id);
    let fresh = known(paths, vod_id);
    let selector =
        selector.map_or_else(|| clips::selector(Settings::load(&paths.settings()).video_height()), str::to_string);
    let wanted = fetch::Wanted::Section {
        selector: &selector,
        ffmpeg: &ffmpeg,
        start: from,
        end: to,
        // All that's left of the VOD, as `section` ended it.
        to_end: vod.info.duration.is_some_and(|d| end + footage::MARGIN >= d),
        matroska: true,
        sound_only: false,
    };
    // The download's guess of how far it is, as f64 bits; and when it ends.
    let guess = AtomicU64::new(0);
    let done = AtomicBool::new(false);
    let result = std::thread::scope(|s| {
        // What's whole of the file so far, read as it comes in: for the page, and to play.
        s.spawn(|| {
            let mut last: Option<(Option<f64>, f64)> = None;
            let mut reading = mkv::Reading::default();
            loop {
                // Once yt-dlp has renamed the part file it's whole: what was
                // usable stays so (the player finds the file by section_file).
                let usable = part_file(&work, &prefix)
                    .and_then(|path| {
                        let whole = from + reading.written(&path)?;
                        let growing = Growing { vod_id, from, to, path, whole };
                        let usable = growing.usable();
                        *state.footage.growing.lock().unwrap() = Some(growing);
                        Some(usable)
                    })
                    .or(last.and_then(|(usable, _)| usable));
                let progress = f64::from_bits(guess.load(Ordering::Relaxed));
                if last != Some((usable, progress)) {
                    // More to play, for a VOD played as its video comes in.
                    if last.is_none_or(|(before, _)| before != usable) {
                        crate::player::footage_grew(app, vod_id);
                    }
                    last = Some((usable, progress));
                    crate::page::emit(app, "footage-progress", Fetching { vod_id, from, to, progress, usable });
                }
                let wait = Instant::now();
                while wait.elapsed() < PROGRESS_EVERY {
                    if done.load(Ordering::Relaxed) {
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
            }
        });
        let result = (|| {
            if !fresh {
                fetch::probe(&yt_dlp, &vod.info.url, &info, stop)?;
                crate::muted::look_up(app, &vod);
            }
            let report = |p: f64| {
                guess.store(p.to_bits(), Ordering::Relaxed);
                progress(p);
            };
            let file = fetch::download_or_reprobe(
                &yt_dlp,
                &vod.info.url,
                &info,
                &paths.source_footage_download(&name),
                wanted,
                stop,
                report,
            )?;
            let kept = dir(app, vod_id);
            std::fs::create_dir_all(&kept)?;
            state.footage.dirs.lock().unwrap().insert(kept);
            let out = paths.source_footage(vod_id, &name);
            // Beside its place first (copied, if it can't be moved: a long
            // while), then into place, only while the VOD's still there
            // (removing it deletes its footage, a part file too).
            let part = paths.source_footage_part(vod_id, &name);
            if std::fs::rename(&file, &part).is_err() {
                vodscribe_core::fresh::copy(&file, &part)?;
                // The copy too, as the download was (`fetch::download_or_reprobe`).
                vodscribe_core::db::flush_file(&part)?;
            }
            let db = state.db.lock().unwrap();
            if db.vod(vod_id)?.is_none() || db.is_gone(vod_id)? {
                let _ = std::fs::remove_file(&part);
                anyhow::bail!("That VOD is gone.");
            }
            std::fs::rename(&part, &out)?;
            // Used now, for tidying.
            footage::touch(&out);
            anyhow::Ok(true)
        })();
        done.store(true, Ordering::Relaxed);
        result
    });
    *state.footage.growing.lock().unwrap() = None;
    if result.is_ok() {
        state.footage.reached(&vod.info.platform);
    }
    // Now played from where it went (or no further).
    crate::player::footage_grew(app, vod_id);
    // The page's last word on it: all of it plays now, or none of it does
    // (failed or stopped, its files go). A VOD's video streamed this way
    // (videos.rs) is copied into its kept file before the download's over.
    let usable = result.is_ok().then_some(to);
    let progress = if result.is_ok() { 1.0 } else { 0.0 };
    crate::page::emit(app, "footage-progress", Fetching { vod_id, from, to, progress, usable });
    // Failed (not stopped), the next asks the site afresh.
    if result.as_ref().is_err_and(|e| !vodscribe_core::is_canceled(e)) {
        let _ = std::fs::remove_file(&info);
        let _ = std::fs::remove_file(paths.source_info(vod_id));
    }
    // Whatever was downloaded goes, done or not; unless the app is
    // quitting, which stopped it: left as after a crash, for the next start
    // (`tidy_work`). Asked under the library's lock, which a quit holds
    // till the app ends.
    if !state.db.lock().unwrap().writes_stopped() {
        vodscribe_core::pipeline::remove_work_prefix(&work, &prefix);
    }
    result
}

/// What the queue was fetching or had waiting when the app last stopped:
/// the footage each listed edit it was asked for lacks still, by edit, in
/// the order the edits asked (`Db::ordered_as_asked`), as opening the edit asks for it
/// (`player::edit_timeline`); and, after, the footage lacking of each edit
/// with a piece in a section that was downloading (`left`), which a
/// version before the asked order left. Clips, renders, transcriptions and
/// videos fetch their own as their queues take them up again. What can't be
/// read (in a library a newer version changed, say) is only logged: the queue
/// still fetches what an edit asks for as it's opened.
fn left_unfinished(app: &AppHandle, left: &[Ask]) -> Vec<(i64, Vec<Ask>)> {
    let state = app.state::<AppState>();
    let db = state.db.lock().unwrap();
    let unread = |e: &anyhow::Error| eprintln!("the footage left to fetch: {e:#}");
    let Ok(edits) = db.edits(crate::edits::made_now(app)).inspect_err(unread) else { return Vec::new() };
    let asked = db.asked(Queue::Footage).inspect_err(unread).unwrap_or_default();
    let mut lacking: Vec<(i64, Vec<Ask>)> = Vec::new();
    for edit in edits {
        if !asked.contains(&edit.id) && left.is_empty() {
            continue;
        }
        let Ok(pieces) = crate::edits::pieces(app, &db, edit.id).inspect_err(unread) else { continue };
        let in_left = |p: &vodscribe_core::edits::EditPiece| {
            left.iter().any(|&(vod, from, to)| vod == p.vod_id && p.start < to && p.end > from)
        };
        if asked.contains(&edit.id) || pieces.iter().any(in_left) {
            let missing = crate::edits::missing(app, &db, &pieces);
            if !missing.is_empty() {
                lacking.push((edit.id, missing));
            }
        }
    }
    db.ordered_as_asked(Queue::Footage, lacking, |(edit, _)| *edit)
}

/// Deletes section `path`, no longer needed (its VOD's video is kept now).
/// Something may still read it (on Windows, a file open can't be deleted):
/// the player, for a moment after `player::refile` and in its preview's
/// decoder, or a storyboard's batch. Then it's dated as unused for long, so
/// the next tidying (within `TIDY_EVERY`) deletes it.
pub(crate) fn drop_section(path: &std::path::Path) {
    if std::fs::remove_file(path).is_ok() || !path.is_file() {
        return;
    }
    footage::used_at(path, std::time::UNIX_EPOCH);
}

/// Removes footage sections' files from `work`: a section downloads there,
/// and moves to its VOD's footage folder once done, so at startup any there are
/// left by a quit or a crash mid-download. They're of no use to the next
/// download, which ffmpeg writes afresh. Any other file there, whatever
/// its name begins with, stays. Returns the sections they were of, which
/// the footage queue downloads again (`Footage::run`).
pub(crate) fn tidy_work(work: &std::path::Path) -> Vec<Ask> {
    let mut sections = Vec::new();
    let Ok(entries) = std::fs::read_dir(work) else { return sections };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(file) = name.strip_prefix("footage-") else { continue };
        if !entry.file_type().is_ok_and(|t| t.is_file()) {
            continue;
        }
        let section = std::path::Path::new(file);
        let section = footage::section_of(section).filter(|_| footage::is_section(section));
        // What the site said of a VOD (`Paths::source_footage_info`) is no section.
        let info = file.strip_suffix(".info.json").is_some_and(|id| id.parse::<i64>().is_ok());
        if section.is_none() && !info {
            continue;
        }
        if let Some(section) = section
            && !sections.contains(&section)
        {
            sections.push(section);
        }
        let _ = std::fs::remove_file(entry.path());
    }
    sections
}

/// The file a section downloads into (yt-dlp's part file, under `prefix` in `work`), once it's begun.
fn part_file(work: &std::path::Path, prefix: &str) -> Option<PathBuf> {
    std::fs::read_dir(work).ok()?.flatten().map(|e| e.path()).find(|p| {
        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
        name.strip_prefix(prefix).is_some_and(|rest| rest.starts_with('.')) && name.ends_with(".part")
    })
}

#[cfg(test)]
mod tests;
