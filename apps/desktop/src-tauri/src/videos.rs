//! Downloading a VOD's whole video to this computer, on request. A VOD from
//! YouTube, Twitch or Kick then plays in the app's own player, where marks
//! and clips are exact to the frame, and clips are cut from it at once; one
//! from another site (`pipeline::keeps_video`) plays only that way (or is
//! kept once it's transcribed).
//! Kept like other sites' videos (`Paths::source_video`), at the Storage quality,
//! in a format that plays here; "Delete video" removes it.
//!
//! One download at a time, in a queue of its own, beside transcription's.
//! Transcribing all of a VOD from a site without its own player downloads
//! the same file: whichever of the two would start second waits in its
//! queue till the other is done (`try_turn`), as others go ahead of it.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use tauri::{Manager, State};
use vodscribe_core::asked::Queue;
use vodscribe_core::db::{Db, Vod};
use vodscribe_core::looks::{self, Seen};
use vodscribe_core::playable::{Playable, Streams};
use vodscribe_core::settings::Settings;
use vodscribe_core::stretches::Stretch;
use vodscribe_core::{Paths, fetch, given, local, pipeline, tools};

use crate::AppHandle;
use crate::jobs::Jobs;
use crate::{AppState, CmdResult, err};

const PROGRESS_EVERY: Duration = Duration::from_millis(250);

/// The heights a download can be capped at (as Settings → Storage offers).
pub(crate) const HEIGHTS: [u32; 3] = [480, 720, 1080];

/// VODs' whole videos downloaded one at a time: each VOD's id, and the
/// height its video is capped at. Then the lock on the kept videos' files
/// (`files`), the VODs whose kept video wasn't there as they were opened
/// (`look_for_kept`) or asked to download (`lacks_video`), those whose
/// video a drag is handing out (`giving`), and those whose video one has
/// handed out since the app started (`taken`).
pub(crate) struct Videos(
    Jobs<(i64, u32)>,
    Mutex<()>,
    Mutex<HashSet<i64>>,
    Arc<Mutex<HashMap<i64, usize>>>,
    Mutex<HandedOut>,
);

/// The drags that handed out VODs' videos since the app started: how many,
/// and of each VOD which was its last. So what the user was told before one
/// (`GivenVideos`) isn't taken for an answer about it.
#[derive(Default)]
struct HandedOut {
    drags: u64,
    last: HashMap<i64, u64>,
}

/// Where a VOD's video download is, for the interface: `progress` is None
/// once it's over (done, stopped or failed), and `error` is set if it failed.
/// `streamed`: it comes in as a section of all of it, which plays as far as
/// it's in, the timeline darker past that (`footage::ensure_as` tells how
/// far); else it plays only once it's all in, so the page gives the percent.
#[derive(Serialize, Clone)]
struct VideoProgress {
    id: i64,
    progress: Option<f64>,
    error: Option<String>,
    streamed: bool,
}

impl VideoProgress {
    /// VOD `id`'s download is over: done, stopped, or failed with `error`.
    fn over(id: i64, error: Option<String>) -> Self {
        VideoProgress { id, progress: None, error, streamed: false }
    }
}

impl Videos {
    pub(crate) fn new() -> Self {
        Videos(Jobs::new(), Mutex::default(), Mutex::default(), Arc::default(), Mutex::default())
    }

    /// Ends the queue for good (`Jobs::close`).
    #[cfg(test)]
    pub(crate) fn close(&self) {
        self.0.close();
    }

    /// Has the queue look again for a job that can begin (`Jobs::wake`).
    fn wake(&self) {
        self.0.wake();
    }

    /// Held while a VOD's video files are deleted, and by a download as it
    /// begins and as it records its file, so neither happens in the middle of
    /// the other: a delete never takes a download's files, nor leaves a
    /// recorded video behind untracked. Taken before the library's lock.
    pub(crate) fn files(&self) -> MutexGuard<'_, ()> {
        self.1.lock().unwrap()
    }

    /// `vod`, just read from `db`, as the page is told it: without its kept
    /// video if that wasn't there when looked for (`look_for_kept`,
    /// `lacks_video`) and still isn't.
    pub(crate) fn mark_missing(&self, db: &Db, vod: &mut Vod) {
        if vod.media && self.2.lock().unwrap().contains(&vod.id) {
            vod.media = is_here(db, vod.id);
        }
    }

    /// VOD `id`'s video is being handed out by a drag out of the window,
    /// until the guard is dropped, as its drag ends.
    fn giving(&self, id: i64) -> crate::clips::Giving {
        crate::clips::Giving::of(&self.3, &[id])
    }

    /// VOD `id`'s video is about to be let go of (`Db::set_media_path`,
    /// `Db::set_gone`), to be deleted: one a drag is handing out now is the
    /// other app's from here, which may yet take it. Under the library's hold
    /// it's let go of under, which a drag names it under too (`linked_out`).
    /// Whether one is.
    pub(crate) fn going(&self, db: &Db, id: i64) -> Result<bool> {
        let out = self.3.lock().unwrap().contains_key(&id);
        if out {
            given::taken_as_it_goes(db, id)?;
        }
        Ok(out)
    }

    /// Whether VOD `id`'s video is one the user was told of in `told`, and no
    /// other app was given it since.
    pub(crate) fn told_of(&self, id: i64, told: &GivenVideos) -> bool {
        let last = self.4.lock().unwrap().last.get(&id).copied().unwrap_or(0);
        told.vods.contains(&id) && last <= told.drags
    }

    /// Starts the queue's thread, once the app's state is in place, with
    /// the downloads the app was making when it last stopped (`left_unfinished`).
    pub(crate) fn run(&self, app: AppHandle) -> Result<()> {
        let unfinished = left_unfinished(&app)?;
        // A download begins with its turn at its VOD's kept video file; one
        // whose turn a transcription has waits in its place, the next going
        // ahead (`Jobs::run_when`), and begins once that's done (`Turn`'s drop).
        let (taker, teller) = (app.clone(), app.clone());
        let newly_passed: Arc<Mutex<Vec<i64>>> = Arc::default();
        let passed = newly_passed.clone();
        let take = move |(id, _): &(i64, u32)| match try_turn(&taker, *id, Writer::Play) {
            Ok(turn) => Some(turn),
            Err(newly) => {
                if newly {
                    passed.lock().unwrap().push(*id);
                }
                None
            }
        };
        // Each passed over is shown downloading, to play once it's in.
        let told = move || {
            #[cfg(test)]
            crate::testkit::video_passed(&teller);
            for id in std::mem::take(&mut *newly_passed.lock().unwrap()) {
                waiting_progress(&teller, id, 0.0);
            }
            #[cfg(test)]
            crate::testkit::video_waits(&teller);
        };
        self.0.run_when("videos", take, told, move |(id, height), turn: Turn, stop| {
            let state = app.state::<AppState>();
            // Its turn is held till what it downloaded is dealt with.
            let result = download(&app, id, height, stop);
            // Over, whatever came of it: Play asked for again from here (the
            // page is told it's over below) is a new download (`record`).
            stop.store(true, Ordering::Relaxed);
            let stopped = result.as_ref().is_err_and(vodscribe_core::is_canceled);
            let error = match result {
                Ok(()) => None,
                Err(_) if stopped => None,
                Err(e) => {
                    eprintln!("VOD {id}: its video: {e:#}");
                    Some(format!("{e:#}"))
                }
            };
            // How it ended is told in the hold of the library that finds
            // whether it's asked for again since it was stopped, as each ask
            // and each stop is: that one is a new download, which this one's
            // end mustn't show as over.
            let done = error.is_none();
            {
                let mut db = state.db.lock().unwrap();
                // Stopped: what was downloaded goes, rather than lie unseen in the kept videos,
                // but never a video kept (its disk may be back: `lacks_video`).
                // Unless the app is quitting: left as after a crash, for the
                // next start to carry on from (`left_unfinished`). The library
                // is let go of as it goes (it can be a big file), its turn kept:
                // transcribing all of it, asked meanwhile, waits. So does another
                // download of it, this one not over yet.
                if stopped && !db.writes_stopped() && (is_here(&db, id) || no_ones(&db, id)) {
                    drop(db);
                    crate::vods::remove_media(&state.db, &state.paths, id);
                    db = state.db.lock().unwrap();
                }
                let again = state.videos.0.is_waiting(|(v, _)| *v == id);
                // No longer one for the next start to carry on, unless it's
                // asked for again. A quit's stopped writes keep it asked.
                if !again {
                    let _ = db.set_video_wanted(id, None);
                }
                // Failed, or left for another, what it left whole is still its (`begin`).
                let _ = pipeline::release_media(&db, &state.paths, id);
                // Left for a transcription, its turn ends in the hold that
                // found so: canceled before that look, or after, the
                // transcription deletes what's no one's (worker.rs `cancel`).
                drop(turn);
                // Done (the VOD now says it has its video), stopped or failed.
                // The VOD first: told the download's over while the VOD doesn't
                // say it has its video yet, the page of one from a site without a
                // player would take it for unplayable, and take down its player.
                if done {
                    let _ = crate::emit_vod(&app, &db, id);
                }
                if !again {
                    crate::page::emit(&app, "video-progress", VideoProgress::over(id, error));
                } else if let Ok(Some(vod)) = db.vod(id) {
                    waits_or_streams(&app, &vod, &state.paths);
                }
            }
            #[cfg(test)]
            crate::testkit::video_ends(&state.paths);
            if done {
                state.storyboards.push(id);
            }
        })?;
        for (id, height) in unfinished {
            self.0.push_new((id, height), |(v, _)| *v == id);
        }
        Ok(())
    }

    /// Whether a video is downloading or waiting to (`Jobs::busy`).
    pub(crate) fn busy(&self) -> bool {
        self.0.busy()
    }

    /// The VODs whose video is downloading or waiting to, the running one first.
    fn listed(&self) -> Vec<i64> {
        self.0.listed().into_iter().map(|(id, _)| id).collect()
    }

    /// Whether VOD `id`'s video is waiting to download, or downloading and not
    /// stopped: its files are that download's, not to be deleted.
    pub(crate) fn wanted(&self, id: i64) -> bool {
        self.0.is_wanted(|(v, _)| *v == id)
    }

    /// Stops every download and empties the queue (deleting what each had).
    pub(crate) fn stop_all(&self, app: &AppHandle) {
        // No longer asked, waiting or under way: a quit before the stopped
        // download ends doesn't bring it back at the next start. Under the
        // library's lock with the queue's take, the stop and what the page is
        // told, as `keep_video` asks: one asked for after finds the download
        // stopped, and is a new one (`Jobs::push_new`).
        let state = app.state::<AppState>();
        let db = state.db.lock().unwrap();
        for (id, _) in self.0.listed() {
            let _ = db.set_video_wanted(id, None);
        }
        let taken = self.0.take_waiting(|_| true);
        for (id, _) in &taken {
            unpass(&state.paths, *id);
        }
        #[cfg(test)]
        crate::testkit::video_stops(&state.paths);
        self.0.stop_running(|_| true);
        for (id, _) in taken {
            crate::page::emit(app, "video-progress", VideoProgress::over(id, None));
        }
    }
}

/// Whether the file of VOD `id`'s kept video is where it was; not on a drive
/// that doesn't answer (`looks::at`).
pub(crate) fn is_here(db: &Db, id: i64) -> bool {
    db.media_path(id).ok().flatten().is_some_and(|file| looks::at(Path::new(&file)) == Seen::File)
}

/// VOD `id` is opened, to play from its file: if that's a kept video that's
/// no longer there (deleted in its folder, on a disk that's away, or left
/// behind as the library was copied), the page is told the VOD without it, so
/// it plays on its site and can be downloaded again. The library isn't: the
/// disk may be back. Not looked for before, for every VOD listed: a disk can
/// take a while to answer. Whether it's so.
pub(crate) fn look_for_kept(app: &AppHandle, id: i64) -> bool {
    let state = app.state::<AppState>();
    let kept = state.db.lock().unwrap().media_path(id).ok().flatten();
    let missing = kept.is_some_and(|file| !Path::new(&file).is_file());
    if missing {
        state.videos.2.lock().unwrap().insert(id);
        let _ = crate::emit_vod(app, &state.db.lock().unwrap(), id);
    }
    missing
}

/// The video downloads a quit (or a crash) stopped, carried on at the
/// start in the order they were asked (`Db::in_asked_order`), each at the
/// height it was asked at (`Db::wanted_videos`): yt-dlp
/// carries on from the part files it left (`download`); a section of all
/// of a VOD from a site without its own player starts again. One that
/// transcribing all of it will download into the same file shares that
/// download, as before the quit (`try_turn`): whichever begins second waits
/// for the first, and whichever begins first carries on the part file of
/// its height, if there is one (`Paths::source_video_part_stem`). The page is
/// told those in place of a missing video without it from the first
/// (`lacks_video`).
fn left_unfinished(app: &AppHandle) -> Result<Vec<(i64, u32)>> {
    let state = app.state::<AppState>();
    let db = state.db.lock().unwrap();
    let wanted = db.wanted_videos()?;
    for vod in wanted.iter().filter_map(|&(id, _)| db.vod(id).ok().flatten()) {
        lacks_video(&state.videos, &db, &vod);
    }
    Ok(db.ordered_as_asked(Queue::Video, wanted, |&(id, _)| id))
}

/// Downloads VOD `id`'s whole video, at most `height` tall, to where it's
/// kept (`Paths::source_video`), resuming any part already there of that
/// height (`Paths::source_video_part_stem`), and records it as the VOD's kept
/// video.
fn download(app: &AppHandle, id: i64, height: u32, stop: &AtomicBool) -> Result<()> {
    let state = app.state::<AppState>();
    let paths = &state.paths;
    let Some(vod) = begin(&state.db, &state.videos, id)? else {
        // Kept meanwhile, by a transcription of all of it that had the file
        // first (`try_turn`): a player waiting for it plays it now.
        refile_kept(app, id);
        return Ok(());
    };
    let bin = paths.bin();
    let yt_dlp = tools::find_yt_dlp(&bin).context(fetch::NO_YT_DLP)?;
    let ffmpeg = tools::find_ffmpeg(&bin).context(crate::worker::NO_FFMPEG)?;
    std::fs::create_dir_all(paths.work())?;
    std::fs::create_dir_all(paths.vod_home(id).media())?;
    // A site without its own player: its video comes as a section of all
    // of it, which plays as it comes in (player.rs `streamed`), then is kept.
    // Where the site's streams can't be read in sections (ffmpeg reads only
    // HTTPS and HLS: fetch.rs), it downloads whole, as for the other sites,
    // and plays once it's in.
    if pipeline::keeps_video(&vod.info.platform)
        && let Some(duration) = vod.info.duration.filter(|d| *d > 0.0)
    {
        let report = Mutex::new(Instant::now());
        let report = |progress: f64| {
            let mut last = report.lock().unwrap();
            if last.elapsed() >= PROGRESS_EVERY {
                *last = Instant::now();
                let streamed = VideoProgress { id, progress: Some(progress), error: None, streamed: true };
                crate::page::emit(app, "video-progress", streamed);
            }
        };
        match stream_then_keep(app, &vod, duration, height, stop, &report) {
            Ok(()) => return Ok(()),
            // (Whole, it would come in the same format again.)
            Err(e) if vodscribe_core::is_canceled(&e) || e.is::<Unplayable>() => return Err(e),
            Err(e) => {
                eprintln!("VOD {id}: its video didn't come as a section, so it downloads whole: {e:#}");
                // It plays only once it's in now: the page says how far, from the start.
                let whole = VideoProgress { id, progress: Some(0.0), error: None, streamed: false };
                crate::page::emit(app, "video-progress", whole);
            }
        }
    }
    download_whole(app, &vod, height, (&yt_dlp, &ffmpeg), stop)
}

/// The error of a video that came in a format that doesn't play here, with
/// what it came in.
#[derive(Debug)]
struct Unplayable(Streams);

impl std::fmt::Display for Unplayable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let named =
            [self.0.video.as_ref().map(|v| format!("{v} video")), self.0.audio.as_ref().map(|a| format!("{a} sound"))];
        let named = named.into_iter().flatten().collect::<Vec<_>>().join(", ");
        write!(f, "This video came in a format that doesn't play here ({named}).")
    }
}

impl std::error::Error for Unplayable {}

/// Downloads all of VOD `vod`'s video with `yt_dlp`, at most `height` tall,
/// resuming any part already there of that height
/// (`Paths::source_video_part_stem`), telling the page how far it is, and
/// records it (`record`); it plays once it's all in. Fails, with nothing
/// kept, where it came in a format that doesn't play here.
fn download_whole(
    app: &AppHandle,
    vod: &Vod,
    height: u32,
    (yt_dlp, ffmpeg): (&tools::YtDlp, &Path),
    stop: &AtomicBool,
) -> Result<()> {
    let state = app.state::<AppState>();
    let paths = &state.paths;
    let id = vod.id;
    let info = paths.source_video_info(id);
    let playable = Playable::load(&paths.playable());
    let selector = playable.selector(height);
    let wanted = fetch::Wanted::Video { selector: &selector, ffmpeg };
    let mut last = Instant::now();
    let mut report = |progress: f64| {
        if last.elapsed() >= PROGRESS_EVERY {
            last = Instant::now();
            let whole = VideoProgress { id, progress: Some(progress), error: None, streamed: false };
            crate::page::emit(app, "video-progress", whole);
        }
    };
    let result = (|| {
        fetch::probe(yt_dlp, &vod.info.url, &info, stop)?;
        let out = paths.source_video_part_stem(id, height);
        fetch::drop_short(ffmpeg, &out, vod.info.duration)?;
        fetch::download_or_reprobe(yt_dlp, &vod.info.url, &info, &out, wanted, stop, &mut report)
    })();
    let _ = std::fs::remove_file(&info);
    let file = result?;
    // Sites only claim their codecs: kept only if what arrived plays here.
    let streams = local::codecs(ffmpeg, &file)?;
    if !playable.plays(&streams) {
        let _ = std::fs::remove_file(&file);
        return Err(Unplayable(streams).into());
    }
    lengthen(&state.db, ffmpeg, id, &file)?;
    record(&state.db, &state.videos, paths, id, &file, stop)?;
    crate::muted::look_up(app, vod);
    // A player waiting for it plays it now.
    refile_kept(app, id);
    Ok(())
}

/// Downloads all of VOD `vod`'s video (`duration` long, as its site says)
/// as a Matroska section through the footage queue (`footage::ensure_as`),
/// which plays as far as it's in while it comes; then copies it, as it is,
/// into an MP4 kept as its video (`clips::remux`; an M4A for sound alone, a
/// podcast, say), which the player waiting on it plays from then on. Fails,
/// with nothing kept, where the site's streams can't be read in sections, or
/// a clip has all of it, so no section comes, or it came in a format that
/// doesn't play here (`Unplayable`). The footage queue downloads one section
/// at a time: an edit's footage waits behind it meanwhile.
fn stream_then_keep(
    app: &AppHandle,
    vod: &Vod,
    duration: f64,
    height: u32,
    stop: &AtomicBool,
    report: &(dyn Fn(f64) + Sync),
) -> Result<()> {
    let state = app.state::<AppState>();
    let paths = &state.paths;
    let ffmpeg = tools::find_ffmpeg(&paths.bin()).context(crate::worker::NO_FFMPEG)?;
    let playable = Playable::load(&paths.playable());
    let selector = playable.selector(height);
    // The section stays till it's kept as the VOD's video.
    let _using = crate::footage::using(app, vod.id);
    let report_section = |p: f64| report(p * 0.95);
    let chosen =
        crate::footage::ensure_as(app, vod.id, (0.0, duration), Some(&selector), false, stop, &report_section)?;
    let section = {
        let db = state.db.lock().unwrap();
        let section = crate::footage::find(app, &db, vod.id, 0.0, duration).context("Its video didn't download.")?;
        if section.section.is_none() {
            // Kept already (it was found as its own file): nothing more to do.
            if db.media_path(vod.id)?.is_some_and(|own| Path::new(&own) == section.path) {
                return Ok(());
            }
            anyhow::bail!("a clip has all of it, which goes with the clip");
        }
        section
    };
    let streams = local::codecs(&ffmpeg, &section.path)?;
    if !playable.plays(&streams) {
        // Downloaded for an edit or a clip, whose formats aren't chosen to
        // play here: whole, it may come in another.
        if !chosen {
            anyhow::bail!("its section is in a format that doesn't play here ({streams:?})");
        }
        // The next tidying deletes it, unless an edit uses it by now, which
        // plays any format.
        vodscribe_core::footage::used_at(&section.path, std::time::UNIX_EPOCH);
        return Err(Unplayable(streams).into());
    }
    // Named for what it holds: sound alone goes by its file type (`Vod::audio_only`).
    let sound = streams.video.is_none();
    let out = paths.source_video_part(vod.id, height, if sound { "m4a" } else { "mp4" });
    let keeping = |p: f64| report(0.95 + p * 0.05);
    vodscribe_core::clips::remux(&ffmpeg, &section.path, &out, duration, sound, stop, keeping)?;
    vodscribe_core::db::flush_file(&out)?;
    lengthen(&state.db, &ffmpeg, vod.id, &out)?;
    record(&state.db, &state.videos, paths, vod.id, &out, stop)?;
    refile_kept(app, vod.id);
    // It's the kept video now, and stays so whatever happens once the library
    // says so on the disk too. Till then the section is all there is to go
    // back to, so it stays if the disk fails: it's tidied as any other.
    match vodscribe_core::db::flush(paths) {
        Ok(()) => crate::footage::drop_section(&section.path),
        Err(e) => eprintln!("VOD {}: the section its video came as stays for now: {e:#}", vod.id),
    }
    Ok(())
}

/// The VOD a download of VOD `id`'s video is for, as it begins: after any
/// delete of its files under way. None if it's gone, or has its video already
/// (so a video recorded is never one a download is still writing). The file
/// it makes is recorded as the VOD's before there is one, and it fails if
/// someone else's has the name (`pipeline::claim_media`).
fn begin(db: &Mutex<Db>, videos: &Videos, id: i64) -> Result<Option<Vod>> {
    let _files = videos.files();
    let db = db.lock().unwrap();
    let Some(vod) = db.vod(id)? else { return Ok(None) };
    if !lacks_video(videos, &db, &vod) {
        return Ok(None);
    }
    pipeline::claim_media(&db, db.files(), id, None)?;
    Ok(Some(vod))
}

/// Whether `vod` has no video here, so it can download: none kept, or one
/// whose file is gone (`look_for_kept`). The library has that one till the new
/// one is in (`record`): the download may be stopped, or fail, and the disk
/// it's on be back.
fn lacks_video(videos: &Videos, db: &Db, vod: &Vod) -> bool {
    let missing = vod.media && !is_here(db, vod.id);
    if missing {
        videos.2.lock().unwrap().insert(vod.id);
    }
    missing || !vod.media
}

/// A player playing VOD `id` as its video downloads plays the video kept,
/// if it is (`player::refile`).
fn refile_kept(app: &AppHandle, id: i64) {
    let state = app.state::<AppState>();
    let kept = {
        let db = state.db.lock().unwrap();
        let vod = db.vod(id).ok().flatten().filter(|v| v.media);
        vod.and_then(|v| Some((db.media_path(id).ok().flatten()?, v.info.duration?)))
    };
    if let Some((path, duration)) = kept {
        crate::player::refile(app, id, Path::new(&path), duration);
    }
}

/// VOD `id` is as long as `file`, all of its video just downloaded, if its
/// site said less (`Db::lengthen`). Before it's recorded, so that the player
/// playing it as it downloaded plays all of it from then on (`refile_kept`).
/// The file is read with the library let go.
fn lengthen(db: &Mutex<Db>, ffmpeg: &Path, id: i64, file: &Path) -> Result<()> {
    let length = local::length(ffmpeg, file);
    db.lock().unwrap().lengthen(id, length)?;
    Ok(())
}

/// Records `file`, just downloaded, as VOD `id`'s kept video, put in its
/// place first (`pipeline::place_video`). What other downloads of it left
/// goes in between (`pipeline::remove_parts`).
fn record(db: &Mutex<Db>, videos: &Videos, paths: &Paths, id: i64, file: &Path, stop: &AtomicBool) -> Result<()> {
    let _files = videos.files();
    let db = db.lock().unwrap();
    if stop.load(Ordering::Relaxed) {
        // Stopped while its format was checked (the run loop deletes it):
        // checked under the lock, so "Delete all" never misses it.
        return Err(vodscribe_core::Canceled.into());
    }
    if db.vod(id)?.is_none() {
        // Removed while downloading: the file is this download's own, though
        // no row says so any more.
        let _ = std::fs::remove_file(file);
        pipeline::remove_media(&db, paths, id)?;
        return Ok(());
    }
    let file = pipeline::place_video(&db, paths, id, file)?;
    pipeline::remove_parts(&db, paths, id, &file)?;
    db.set_media_path(id, Some(&file.to_string_lossy()))?;
    // Recorded, the download is only ending: Play asked for again, once
    // Delete video has forgotten it, is a new download (`Jobs::push_new`
    // takes a running job stopped as ending), not this one, which wouldn't
    // download it again. Under the library's lock, with `keep_video`'s push.
    stop.store(true, Ordering::Relaxed);
    Ok(())
}

/// Queues the download of VOD `id`'s whole video, at most `height` tall, or
/// as Settings → Storage says.
#[tauri::command]
pub(crate) async fn keep_video(
    app: AppHandle,
    state: State<'_, AppState>,
    id: i64,
    height: Option<u32>,
) -> CmdResult<()> {
    let height = match height {
        Some(h) if HEIGHTS.contains(&h) => h,
        Some(_) => return Err("That isn't one of the video qualities.".into()),
        None => Settings::load(&state.paths.settings()).video_height(),
    };
    {
        // One hold of the library for the look and the ask: a VOD taken out
        // of the list is refused, or its removal finds the download to stop
        // (`vods::delete_vod`).
        let db = state.db.lock().unwrap();
        let vod = db.vod(id).map_err(err)?.filter(|v| v.listed).ok_or("That VOD is gone.")?;
        if vod.source_path.is_some() || !lacks_video(&state.videos, &db, &vod) {
            return Ok(());
        }
        if state.videos.wanted(id) {
            return Ok(());
        }
        // Recorded, for a start after a quit to carry it on at this height, and
        // first: refused, the page is told so and nothing downloads.
        db.atomically(|db| {
            db.set_video_wanted(id, Some(height))?;
            db.keep_place(Queue::Video, id);
            Ok(())
        })
        .map_err(err)?;
        state.videos.0.push_new((id, height), |(v, _)| *v == id);
        // Told with the library held, which each stop takes, and the download
        // as it begins: how either ends is told after this.
        #[cfg(test)]
        crate::testkit::video_asked(&app);
        waits_or_streams(&app, &vod, &state.paths);
    }
    Ok(())
}

/// The page is told VOD `vod`'s video was asked for, none of it in yet.
fn waits_or_streams(app: &AppHandle, vod: &Vod, paths: &Paths) {
    let id = vod.id;
    // As `download` begins: a site without its own player streams it, if it
    // says how long it is. Unless transcribing all of it has the file: then
    // it waits for that (`try_turn`), and plays once it's in. A transcription
    // taking the file after this look has it shown so as it's passed over.
    let streamed = pipeline::keeps_video(&vod.info.platform)
        && vod.info.duration.is_some_and(|d| d > 0.0)
        && !transcribing(paths, id);
    crate::page::emit(app, "video-progress", VideoProgress { id, progress: Some(0.0), error: None, streamed });
}

/// Whether a request to transcribe all of VOD `vod` downloads its video into
/// the kept videos' folder (a site without its own player), now or once its
/// turn comes; one paused or failed, once it's resumed or retried. Not once
/// the VOD has its sound (its video came in a format that doesn't play here):
/// it's transcribed from that. Without its video kept, a part file there may
/// be the request's to carry on.
fn asked_all(db: &Db, vod: &Vod) -> Result<bool> {
    Ok(pipeline::keeps_video(&vod.info.platform)
        && !db.audio_path(vod.id)?.is_some_and(|sound| Path::new(&sound).is_file())
        && db.requests(vod.id)?.iter().any(Stretch::is_whole))
}

/// Whether VOD `id`'s files in the kept videos' folder are no one's, Play's
/// download of it stopped: no video is kept there, and no transcription may
/// carry them on (`asked_all`).
fn no_ones(db: &Db, id: i64) -> bool {
    !is_here(db, id) && !db.vod(id).ok().flatten().is_some_and(|vod| asked_all(db, &vod).unwrap_or(true))
}

/// A request for all of VOD `id` no longer downloads its video: it ended, or
/// has its sound (worker.rs `cancel`, `download`). What's downloaded of it
/// goes, where downloading it is part of transcribing (a site without its
/// own player), unless another carries it on (`no_ones`), or Play, which is
/// asked or downloading it (`played`). Play stopped meanwhile is no longer
/// asked first, then looks for the request (`stop`), so one of the two finds
/// the other over.
pub(crate) fn let_go_parts(db: &Db, paths: &Paths, id: i64) -> Result<()> {
    let transcribed = db.vod(id)?.is_some_and(|vod| pipeline::keeps_video(&vod.info.platform));
    let asked = db.wanted_videos()?.iter().any(|&(vod, _)| vod == id);
    if transcribed && !asked && !played(paths, id) && no_ones(db, id) {
        pipeline::remove_left(db, paths, id)?;
    }
    Ok(())
}

/// Who writes each VOD's kept video file (`Paths::source_video_stem`) now,
/// by the library it's in (`Paths::local`): Play's download (or Keep
/// video's), or transcribing all of a VOD from a site without its own
/// player, which downloads the same file (`pipeline::audio_for`), or a
/// delete of it (`turn_to_delete`); and which of them were passed over for
/// it, waiting. One for the process, since the tests open many libraries at
/// once.
///
/// The locks around a video are taken in this order: `Videos::files`, the
/// library's, the worker's queue's, the videos' queue's, then this one. It's
/// waited for with each of the others held, so it's held for a look or a
/// change only: no other lock is taken under it, and no file deleted. The
/// page is sent word under it (`waiting_progress`), which waits for nothing.
static TURNS: Mutex<Turns> = Mutex::new(Turns { writing: Vec::new(), passed: Vec::new() });

/// `TURNS`: each a library's folder, a VOD, and what writes its file or waits to.
struct Turns {
    writing: Vec<(PathBuf, i64, Writer)>,
    passed: Vec<(PathBuf, i64, Writer)>,
}

fn turns() -> MutexGuard<'static, Turns> {
    TURNS.lock().unwrap_or_else(|e| e.into_inner())
}

/// What writes a VOD's kept video file (`TURNS`).
#[derive(Clone, Copy, PartialEq, Debug)]
enum Writer {
    Play,
    Transcription,
    /// Deletes it: a transcription waits for that. Play's download waits as
    /// it begins (`Videos::files`).
    Delete,
}

/// A VOD's turn to write its kept video file, till it's dropped; its queues
/// then look again for what waited for it.
pub(crate) struct Turn {
    app: AppHandle,
    library: PathBuf,
    id: i64,
    who: Writer,
}

impl Drop for Turn {
    fn drop(&mut self) {
        {
            // One, its own: two deletes may each have a turn at the file.
            let mut turns = turns();
            let own = |(l, v, w): &(PathBuf, i64, Writer)| *l == self.library && *v == self.id && *w == self.who;
            if let Some(at) = turns.writing.iter().position(own) {
                turns.writing.swap_remove(at);
            }
        }
        if let Some(state) = self.app.try_state::<AppState>() {
            state.videos.wake();
            state.worker.wake();
        }
    }
}

/// Takes VOD `id`'s turn to write its kept video file, as `who`, if the
/// other isn't writing it. Decided for 0.7.4: whichever download of the
/// file starts second waits for the first and uses its file. One that
/// can't is passed over, waiting in its queue as others go ahead, and
/// begins once the other's turn is done (`Turn`'s drop wakes both queues):
/// `Err`, saying whether it's newly passed over. A transcription waits so
/// for a delete of the file too (`turn_to_delete`).
fn try_turn(app: &AppHandle, id: i64, who: Writer) -> std::result::Result<Turn, bool> {
    let library = app.state::<AppState>().paths.local.clone();
    let mut turns = turns();
    let here = |(l, v, w): &(PathBuf, i64, Writer)| *l == library && *v == id && *w == who;
    let in_the_way = |w: Writer| !(who == Writer::Play && w == Writer::Delete);
    if turns.writing.iter().any(|(l, v, w)| *l == library && *v == id && in_the_way(*w)) {
        let newly = !turns.passed.iter().any(here);
        if newly {
            turns.passed.push((library.clone(), id, who));
        }
        return Err(newly);
    }
    turns.passed.retain(|t| !here(t));
    turns.writing.push((library.clone(), id, who));
    Ok(Turn { app: app.clone(), library, id, who })
}

/// A delete's turn at VOD `id`'s kept video file, from before it looks
/// whether the VOD is transcribed till its files are gone: transcribing all
/// of it, asked meanwhile, waits in its queue (`try_turn`), rather than have
/// what it downloads there deleted under it. A transcription's download
/// under way isn't waited for: the look finds it.
pub(crate) fn turn_to_delete(app: &AppHandle, id: i64) -> Turn {
    let library = app.state::<AppState>().paths.local.clone();
    turns().writing.push((library.clone(), id, Writer::Delete));
    Turn { app: app.clone(), library, id, who: Writer::Delete }
}

/// Transcribing all of VOD `id`, from a site without its own player,
/// downloads its video into the kept video's file (`pipeline::audio_for`):
/// its turn at that file (`try_turn`), or None while Play's download writes
/// it. Done, the transcription takes its sound from the video kept. The turn
/// is held till the transcription's download is dealt with (worker.rs
/// `cancel` among it).
pub(crate) fn turn_to_transcribe(app: &AppHandle, id: i64) -> Option<Turn> {
    try_turn(app, id, Writer::Transcription).ok()
}

/// Whether `who` writes VOD `id`'s kept video file, in the library at `paths`.
fn writes(paths: &Paths, id: i64, who: Writer) -> bool {
    turns().writing.iter().any(|(l, v, w)| *l == paths.local && *v == id && *w == who)
}

/// Whether Play's download (or Keep video's) is writing VOD `id`'s kept
/// video file, in the library at `paths`: the files there are its own.
pub(crate) fn played(paths: &Paths, id: i64) -> bool {
    writes(paths, id, Writer::Play)
}

/// Whether transcribing all of VOD `id` is writing its kept video file, in
/// the library at `paths`: the files there are its own.
fn transcribing(paths: &Paths, id: i64) -> bool {
    writes(paths, id, Writer::Transcription)
}

/// Whether Play of VOD `id` waits for transcribing all of it to download
/// its video (`try_turn`), in the library at `paths`.
#[cfg(test)]
pub(crate) fn play_waits(paths: &Paths, id: i64) -> bool {
    turns().passed.iter().any(|(l, v, w)| *l == paths.local && *v == id && *w == Writer::Play)
}

/// Forgets the turns of the library at `paths` (`TURNS`), its queues
/// closed: an app started on its folder again starts with none, as a new
/// process does.
#[cfg(test)]
pub(crate) fn forget_turns(paths: &Paths) {
    let mut turns = turns();
    turns.writing.retain(|(l, _, _)| *l != paths.local);
    turns.passed.retain(|(l, _, _)| *l != paths.local);
}

/// Play of VOD `id` no longer waits: taken out of the queue. The page is
/// told it's over after this, and nothing of its waiting since
/// (`waiting_progress`).
fn unpass(paths: &Paths, id: i64) {
    turns().passed.retain(|(l, v, w)| !(*l == paths.local && *v == id && *w == Writer::Play));
}

/// Play of VOD `id`, waiting for transcribing all of it to download its
/// video, is shown that download's `progress`, to play once it's in;
/// whether it waits: stopped meanwhile (`unpass`), it's told nothing, or the
/// page would show it downloading again. The turns are held as it's told, so
/// a stop comes before the look, or tells the page it's over after this.
pub(crate) fn waiting_progress(app: &AppHandle, id: i64, progress: f64) -> bool {
    let library = app.state::<AppState>().paths.local.clone();
    let turns = turns();
    let waits = turns.passed.iter().any(|(l, v, w)| *l == library && *v == id && *w == Writer::Play);
    if waits {
        let waiting = VideoProgress { id, progress: Some(progress), error: None, streamed: false };
        crate::page::emit(app, "video-progress", waiting);
    }
    waits
}

/// Stops VOD `id`'s video download, discarding what's downloaded so far, or
/// takes it out of the queue.
#[tauri::command]
pub(crate) async fn stop_video(app: AppHandle, state: State<'_, AppState>, id: i64) -> CmdResult<()> {
    stop(&app, &state, id, |_| true);
    Ok(())
}

/// Stops the video download of VOD `id`, just taken out of the list, unless
/// it's back in it: what was asked for since is the listed VOD's.
pub(crate) fn stop_unlisted(app: &AppHandle, state: &AppState, id: i64) {
    stop(app, state, id, |db| !db.vod(id).ok().flatten().is_some_and(|v| v.listed));
}

/// `stop_video`'s work, if it's `still` to be done, looked at in the hold of
/// the library it's done in.
fn stop(app: &AppHandle, state: &AppState, id: i64, still: impl FnOnce(&Db) -> bool) {
    let AppState { db, videos, paths, .. } = state;
    let queued = |(v, _): &(i64, u32)| *v == id;
    let _files = videos.files();
    let left = {
        let db = db.lock().unwrap();
        if !still(&db) {
            return;
        }
        // No longer asked, waiting or under way: a quit before the stopped
        // download ends doesn't bring it back at the next start. Under the
        // library's lock with the queue's take, the stop and what the page
        // is told, as `keep_video` asks: one asked for after finds the
        // download stopped, and is a new one (`Jobs::push_new`).
        let _ = db.set_video_wanted(id, None);
        let taken = !videos.0.take_waiting(queued).is_empty();
        if taken {
            unpass(paths, id);
        }
        #[cfg(test)]
        crate::testkit::video_stops(paths);
        // Running, it deletes what it had itself, and says when it's over;
        // but one taken out of the queue, asked for again since another of
        // it was stopped, is over now, whatever that other has yet to say.
        let running = videos.0.stop_running(queued);
        if taken || !running {
            crate::page::emit(app, "video-progress", VideoProgress::over(id, None));
        }
        // Waiting, it has nothing of its own yet, but the VOD's files may be
        // a video forgotten while it was queued (Delete all leaves those of
        // a VOD queued again meanwhile) or a download's parts a quit left:
        // without a video kept, they'd stay untracked.
        // Not while all of it is asked to be transcribed, though: they're
        // that download's, under way or to carry on. Asked for since, that
        // waits till they're gone.
        (taken && no_ones(&db, id)).then(|| turn_to_delete(app, id))
    };
    // Deleted with the library let go: it can be a big file.
    if let Some(_turn) = left {
        crate::vods::remove_media(db, paths, id);
    }
}

/// The VODs whose video is downloading or waiting to (the interface asks at start).
#[tauri::command]
pub(crate) async fn video_downloads(state: State<'_, AppState>) -> CmdResult<Vec<i64>> {
    Ok(state.videos.listed())
}

/// Keeps what edits use of each of `videos` (`footage::keep_used`); returns
/// those it was kept of.
async fn keep_used(app: &AppHandle, videos: Vec<i64>) -> CmdResult<Vec<i64>> {
    let app = app.clone();
    let kept = move |id: &i64| {
        let kept = crate::footage::keep_used(&app, *id);
        kept.inspect_err(|e| eprintln!("VOD {id}: what edits use of its video: {e:#}")).is_ok()
    };
    tauri::async_runtime::spawn_blocking(move || videos.into_iter().filter(kept).collect()).await.map_err(err)
}

/// The VODs whose kept video another app was given once (`given::once_given`),
/// as the user is told when asked whether to delete it. The page gives it back
/// with the answer: the files of those go too, and of no other, nor of one
/// given out again since (`Videos::told_of`).
#[derive(Serialize, Deserialize, Default, Debug, Clone, PartialEq)]
pub(crate) struct GivenVideos {
    vods: Vec<i64>,
    /// How many drags had handed out videos by then (`HandedOut`).
    drags: u64,
}

/// What to tell the user, as it is now, before Delete video or Delete all
/// videos.
#[tauri::command]
pub(crate) async fn given_videos(state: State<'_, AppState>) -> CmdResult<GivenVideos> {
    // (A drag over is noted under the library's hold: `taken`.)
    let db = state.db.lock().unwrap();
    let drags = state.videos.4.lock().unwrap().drags;
    Ok(GivenVideos { vods: given::once_given(&db).map_err(err)?, drags })
}

/// How many VODs have their video after Delete all videos, or will, for
/// Settings to say.
#[derive(Serialize)]
#[cfg_attr(test, derive(Debug, PartialEq))]
pub(crate) struct Left {
    /// Kept, as their transcription is still stopping.
    stopping: usize,
    /// Being transcribed, or waiting to be, which downloads their video (`asked_all`).
    coming: usize,
    /// Kept, as what edits use of them couldn't be (`footage::keep_used`).
    unkept: usize,
    /// Those another app was given, of VODs that no longer have them: removed,
    /// or given it once the user had been asked (`given::left_for_others`).
    given: usize,
}

/// Deletes every downloaded video, keeping the transcripts: those of Kick,
/// Twitch and YouTube then play from their sites, the others once downloaded
/// again. Downloads under way stop, and so does transcribing from a
/// video, keeping the lines so far, as the row's Delete video does
/// (`vods::cancel_and_wait`). A transcription that downloads its video goes
/// on, with that video. What edits use of each is kept first
/// (`footage::keep_used`); a video it can't be kept from stays. What's kept of
/// a removed VOD for the edits that use it stays too (`footage::is_kept`): no
/// site has it. The files of those another app was given go if the user was
/// `told` of it (`GivenVideos`). Returns how many are left, those that stay
/// for another app too.
#[tauri::command]
pub(crate) async fn delete_all_videos(
    app: AppHandle,
    state: State<'_, AppState>,
    told: Option<GivenVideos>,
) -> CmdResult<Left> {
    let told = told.unwrap_or_default();
    state.videos.stop_all(&app);
    let videos: Vec<i64> = {
        let vods = state.db.lock().unwrap().vods().map_err(err)?;
        vods.into_iter().filter(|v| v.media).map(|v| v.id).collect()
    };
    let deletable = keep_used(&app, videos).await?;
    let transcribing: Vec<i64> = {
        let vods = state.db.lock().unwrap().vods().map_err(err)?;
        vods.into_iter().filter(|v| deletable.contains(&v.id) && crate::vods::busy(v.status)).map(|v| v.id).collect()
    };
    for id in transcribing {
        let handle = app.clone();
        // Still stopping, it's kept, below.
        let _ = tauri::async_runtime::spawn_blocking(move || crate::vods::cancel_and_wait(&handle, id)).await;
    }
    // Again, for what was put in an edit meanwhile.
    let deletable = keep_used(&app, deletable).await?;
    let mut left = Left { stopping: 0, coming: 0, unkept: 0, given: 0 };
    let mut gone = Vec::new();
    // What ended it partway (the library refused a change). The files of those
    // forgotten by then are deleted all the same: nothing says they're there.
    let mut failed = Ok(());
    {
        let db = state.db.lock().unwrap();
        for vod in db.vods().map_err(err)?.into_iter().filter(|v| !vodscribe_core::footage::is_kept(v)) {
            if vod.media && !deletable.contains(&vod.id) {
                left.unkept += 1;
                continue;
            }
            if crate::vods::busy(vod.status) {
                if vod.media {
                    left.stopping += 1;
                } else if asked_all(&db, &vod).unwrap_or(false) {
                    left.coming += 1;
                }
                continue;
            }
            if vod.media
                && let Err(e) = crate::vods::forget_video(&db, &state.videos, vod.id, &told)
            {
                failed = Err(err(e));
                break;
            }
            // Its turn taken with the library held, so transcribing all of
            // it, asked since, waits till its files are gone; on a site whose
            // VODs' transcriptions download them.
            let turn = pipeline::keeps_video(&vod.info.platform).then(|| turn_to_delete(&app, vod.id));
            gone.push((vod.id, turn));
            if vod.media {
                failed = crate::emit_vod(&app, &db, vod.id);
                if failed.is_err() {
                    break;
                }
            }
        }
    }
    // Deleted with the library let go: many big files can take a while.
    // Meanwhile a "Keep video" may have queued one of them again (it no
    // longer has its video): that download's parts stay. Those of VODs without
    // a kept video go too (a download paused by quitting leaves its parts).
    // No download begins meanwhile (`Videos::files`).
    let _files = state.videos.files();
    for (id, _turn) in gone {
        if !state.videos.wanted(id) {
            crate::vods::remove_kept(&state.storyboards, &state.db, &state.paths, id);
        }
        crate::storyboards::forget_gone(&app, id);
        crate::vods::delete_left(&app, id);
        if deletable.contains(&id) {
            crate::footage::moved(&app, id);
        }
    }
    failed?;
    left.given = given::left_for_others(&state.db.lock().unwrap(), &state.paths).map_err(err)?;
    Ok(left)
}

/// A VOD's whole video as a drag out of the window hands it out (`linked_out`).
pub(crate) struct LinkedOut {
    /// The name it goes by.
    pub(crate) name: String,
    pub(crate) file: PathBuf,
    /// Noted as being handed out (`Videos::giving`) till the drag is over.
    pub(crate) giving: crate::clips::Giving,
}

/// VOD `id`'s whole video as a drag out of the window hands it out
/// (`vods::drag_entries`), by its title, with its file's own extension. None
/// unless the app keeps it (`given::own_video`) and its file is there. Under
/// that name in a folder of the VOD's own, by a hard link
/// (`clips::named_in`), so a video of any length goes at once and takes no
/// more space, and an app that moves what it's given takes the name alone.
/// Where the disk takes none, that folder is a link, or the file is one (moved
/// to another disk by the user, a link left for it), the app's file itself:
/// never a copy, which for hours of video would fill the disk and hold the
/// library meanwhile. Under no name in `used` (`clips::unused`). Named, and
/// noted as being handed out, under one hold of the library, as a clip's is
/// (`clips::hand_out_made`): a delete before it leaves nothing to hand out,
/// one after it knows (`Videos::going`).
pub(crate) fn linked_out(app: &AppHandle, id: i64, used: &[String]) -> Option<LinkedOut> {
    let state = app.state::<AppState>();
    let (db, paths) = (state.db.lock().unwrap(), &state.paths);
    // (Removed meanwhile, it's about to be erased.)
    let vod = db.vod(id).ok()?.filter(|_| !db.is_gone(id).unwrap_or(true))?;
    let file = given::own_video(&db, id).ok()?.filter(|file| file.is_file())?;
    let name = crate::clips::unused(&given::name_for(&vod.info.title, &file), used);
    let (all, own) = (paths.vod_home(id).given(), paths.given_names(id));
    let is_link = |path: &Path| path.is_symlink();
    let linked = std::fs::create_dir_all(&all).and_then(|()| {
        // A link, in a library from elsewhere, would lead out of it; and one
        // to a link is no name of the file, nor known as one later.
        if is_link(&all) || is_link(&own) || is_link(&file) {
            return Err(std::io::Error::other("it, or its folder of names, is a link"));
        }
        crate::clips::named_in(&own, &file, &name, |at| crate::clips::hard_link(&file, at))
    });
    let giving = state.videos.giving(id);
    match linked {
        Ok(at) => Some(LinkedOut { name: at.file_name()?.to_string_lossy().into_owned(), file: at, giving }),
        Err(e) => {
            eprintln!("VOD {id}: handing out its video as {name}: {e}");
            Some(LinkedOut { name, file, giving })
        }
    }
}

/// VODs' videos went to another app, each as the file `linked_out` gave, so
/// that stays when the video is deleted (`given::let_go`), unless the user is
/// told of it first (`GivenVideos`). Not noted before: a drag called off leaves
/// the names the app's to delete.
pub(crate) fn taken(app: &AppHandle, given: &[(i64, PathBuf)]) {
    let state = app.state::<AppState>();
    let db = state.db.lock().unwrap();
    {
        let mut out = state.videos.4.lock().unwrap();
        out.drags += 1;
        let drag = out.drags;
        out.last.extend(given.iter().map(|&(id, _)| (id, drag)));
    }
    for (id, file) in given.iter().cloned() {
        crate::clips::note_given(app, &db, move |db| db.give_video(id, &file));
    }
}

/// Opens the folder the downloaded videos are in, in the system file manager:
/// the one VODs' own folders are in (`Paths::sources`), once there is one, or
/// the one VODs added before 0.7.5 share. Where both have videos it's the
/// library's own, which they're in, and only then: its database is there too.
/// It takes no path, so the interface can't open anything else with it.
#[tauri::command]
pub(crate) async fn open_videos_dir(app: AppHandle, state: State<'_, AppState>) -> CmdResult<()> {
    let (own, shared) = (state.paths.sources(), state.paths.shared().media());
    let is_file = |entry: std::fs::DirEntry| entry.file_type().is_ok_and(|t| t.is_file());
    let there = |dir: &Path| std::fs::read_dir(dir).into_iter().flatten().flatten();
    // (Or what stays there of one deleted, for another app: `given`.)
    let from_before = there(&shared).any(is_file)
        || there(&state.paths.shared().given()).any(|names| there(&names.path()).count() > 0);
    let dir = match (own.is_dir(), from_before) {
        (true, true) => state.paths.local.clone(),
        (true, false) => own,
        (false, _) => shared,
    };
    std::fs::create_dir_all(&dir).map_err(err)?;
    crate::system::open(&app, &dir)
}

#[cfg(test)]
mod tests;
