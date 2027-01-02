//! Commands on the library: adding, ordering and controlling VODs, and reading
//! their transcripts.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::Context;
use serde::Serialize;
use tauri::{Manager, State};
use vodscribe_core::asked::Queue;
use vodscribe_core::db::{ClipStatus, Db, SearchFilter, SearchHit, Status, VideoLeft, Vod, give_way};
use vodscribe_core::edits::LibraryItem;
use vodscribe_core::homes::Folders;
use vodscribe_core::query::QueryInfo;
use vodscribe_core::search::AuthorSuggestion;
use vodscribe_core::sources::Removal;
use vodscribe_core::stretches::{self, Stretch};
use vodscribe_core::{Paths, clips, fetch, given, local, pipeline, thumbs, tools, trash};

use crate::AppHandle;
use crate::clips::{Made, Outgoing};
use crate::library::Library;
use crate::videos::GivenVideos;
use crate::worker::{self, Stop};
use crate::{AppState, CmdResult, emit_vod, err, speech_model, thumbnails};

#[derive(Serialize)]
pub(crate) struct Added {
    vod: Vod,
    created: bool,
}

/// Registers an add under the interface's `ticket` till it ends, for
/// `cancel_add`, which may have come first: set once it's canceled.
fn register(state: &AppState, ticket: Option<u64>) -> (Arc<AtomicBool>, Unregister<'_>) {
    let cancel = match ticket {
        Some(ticket) => state.adding.lock().unwrap().entry(ticket).or_default().clone(),
        None => Default::default(),
    };
    (cancel, Unregister(state, ticket))
}

/// Unregisters an add's ticket when the add ends, however it ends.
struct Unregister<'a>(&'a AppState, Option<u64>);

impl Drop for Unregister<'_> {
    fn drop(&mut self) {
        if let Some(ticket) = self.1 {
            self.0.adding.lock().unwrap().remove(&ticket);
        }
    }
}

/// A look-up's file (`Paths::temp_probe`), deleted as its add ends, unless
/// it was moved to its VOD's place.
struct LookedUp(PathBuf);

impl Drop for LookedUp {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Stops looking up the link, or reading the file, being added under `ticket`
/// (`add_vod`, `add_files`), which then fails as canceled. A cancel that gets
/// here before its add has started is left for the add to find; one after the
/// add is done leaves a flag nothing reads (tickets aren't reused).
#[tauri::command]
pub(crate) async fn cancel_add(state: State<'_, AppState>, ticket: u64) -> CmdResult<()> {
    let mut adding = state.adding.lock().unwrap();
    adding.entry(ticket).or_default().store(true, std::sync::atomic::Ordering::Relaxed);
    Ok(())
}

#[tauri::command]
pub(crate) async fn add_vod(app: AppHandle, url: String, ticket: Option<u64>) -> CmdResult<Added> {
    let url = url.trim().to_string();
    if url.is_empty() {
        return Err("Paste a VOD link first.".into());
    }
    if vodscribe_core::youtube::is_clip_link(&url) {
        return Err(vodscribe_core::youtube::IS_CLIP.into());
    }
    let task_app = app.clone();
    let added = tauri::async_runtime::spawn_blocking(move || -> anyhow::Result<Added> {
        let state = task_app.state::<AppState>();
        let (cancel, _unregister) = register(&state, ticket);
        // Checked, and passed on as the name it resolves as. Resolving a name
        // can take a while, and the add may have been canceled meanwhile.
        let url = vodscribe_core::net::public_url(&url)?;
        if cancel.load(std::sync::atomic::Ordering::Relaxed) {
            return Err(vodscribe_core::Canceled.into());
        }
        let yt_dlp = tools::find_yt_dlp(&state.paths.bin()).ok_or_else(|| anyhow::anyhow!(fetch::NO_YT_DLP))?;
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
        let probe = LookedUp(state.paths.temp_probe(nanos));
        let info = fetch::look_up(&yt_dlp, &url, &probe.0, &cancel);
        // Canceled once looked up, but before it's in the library: not added either.
        if cancel.load(std::sync::atomic::Ordering::Relaxed) {
            return Err(vodscribe_core::Canceled.into());
        }
        let info = info?;

        let (vod, created) = add_to_library(&task_app, &info, None, &cancel)?;
        if created {
            // Hand the resolved info to the worker so a transcription asked
            // for soon doesn't probe again. Only a shortcut: if the file can't
            // be moved (a virus scanner holding it, say), the worker probes
            // again, and the VOD, already saved, must still be shown.
            let _ = std::fs::rename(&probe.0, state.paths.source_info(vod.id));
        }
        Ok(Added { vod, created })
    })
    .await
    .map_err(err)?
    .map_err(err)?;

    // Not transcribed: that's asked for (Transcribe), all of it or a stretch.
    let state = app.state::<AppState>();
    // As its row is shown, read and told with the library held: what it was
    // here while it was looked up may be old by now.
    let _ = emit_vod(&app, &state.db.lock().unwrap(), added.vod.id);
    if added.created {
        state.chat.push(added.vod.id);
        crate::annotations::look_up_added(&app, &added.vod);
        crate::muted::look_up(&app, &added.vod);
        thumbnails::ask(&app, added.vod.id);
    }
    Ok(added)
}

/// One VOD's "Refresh details" under way (`refresh_details`), held in
/// `AppState::refreshing` until it ends, however it ends.
struct Refreshing<'a>(&'a Mutex<HashSet<i64>>, i64);

impl<'a> Refreshing<'a> {
    /// None when VOD `vod_id`'s is under way already.
    fn claim(under_way: &'a Mutex<HashSet<i64>>, vod_id: i64) -> Option<Self> {
        // Lazily: a guard made and dropped here would take the lock held now.
        under_way.lock().unwrap().insert(vod_id).then(|| Self(under_way, vod_id))
    }
}

impl Drop for Refreshing<'_> {
    fn drop(&mut self) {
        self.0.lock().unwrap().remove(&self.1);
    }
}

/// A site's VOD's "Refresh details" (its row's menu): what its site names
/// of its channel now (`pipeline::refresh_details`; only that, for now),
/// then the file host asked again about its VODscription, as when it was
/// added (`annotations::look_up_refreshed`), which the answer doesn't wait
/// for: an offer comes when it's found; and Twitch what it has muted of the
/// VOD (`muted::look_up`), not waited for either. The page asks again for its
/// streamer card itself (streamers.ts `CardCache.fresh`). It runs beside a
/// download or transcription of the VOD without touching either, and a
/// failure changes nothing. None when one for the VOD is under way
/// already: a second press does nothing. Later it may refresh the video's
/// other details from its site too, such as its description.
#[tauri::command]
pub(crate) async fn refresh_details(app: AppHandle, vod_id: i64) -> CmdResult<Option<Vod>> {
    tauri::async_runtime::spawn_blocking(move || -> anyhow::Result<Option<Vod>> {
        let state = app.state::<AppState>();
        let Some(_under_way) = Refreshing::claim(&state.refreshing, vod_id) else { return Ok(None) };
        let yt_dlp = tools::find_yt_dlp(&state.paths.bin()).ok_or_else(|| anyhow::anyhow!(fetch::NO_YT_DLP))?;
        let mut vod =
            pipeline::refresh_details(state.db.shared(), &yt_dlp, &state.paths, vod_id, &AtomicBool::new(false))?;
        state.videos.mark_missing(&state.db.lock().unwrap(), &mut vod);
        pipeline::mark_partial(&state.paths, &mut vod);
        crate::page::emit(&app, "vod", &vod);
        crate::annotations::look_up_refreshed(&app, &vod);
        crate::muted::look_up(&app, &vod);
        Ok(Some(vod))
    })
    .await
    .map_err(err)?
    .map_err(err)
}

#[derive(Serialize)]
pub(crate) struct AddedFiles {
    vods: Vec<Vod>,
    /// One message per file that couldn't be added.
    errors: Vec<String>,
}

/// Adds video or audio files on this computer, dropped on the window or picked
/// with the file dialog. They're played and transcribed in place and never modified.
#[tauri::command]
pub(crate) async fn add_files(app: AppHandle, paths: Vec<String>, ticket: Option<u64>) -> CmdResult<AddedFiles> {
    let task_app = app.clone();
    let (added, errors) = tauri::async_runtime::spawn_blocking(move || {
        let state = task_app.state::<AppState>();
        let (cancel, _unregister) = register(&state, ticket);
        let mut added = Vec::new();
        let mut errors = Vec::new();
        for path in paths {
            match add_file(&task_app, Path::new(&path), &cancel) {
                Ok(vod) => added.push(vod),
                Err(e) => errors.push(format!("{e:#}")),
            }
        }
        (added, errors)
    })
    .await
    .map_err(err)?;

    for (vod, created) in &added {
        announce_file(&app, vod, *created);
    }
    Ok(AddedFiles { vods: added.into_iter().map(|(v, _)| v).collect(), errors })
}

/// Tells the page of file VOD `vod`, just added (`created`) or found.
fn announce_file(app: &AppHandle, vod: &Vod, created: bool) {
    let state = app.state::<AppState>();
    let _ = emit_vod(app, &state.db.lock().unwrap(), vod.id);
    if created {
        // A file has no chat; the queue records that.
        state.chat.push(vod.id);
        thumbnails::ask(app, vod.id);
    }
}

/// Adds the file at `path`, received from another app's drag into the
/// kept videos' folder (`receive`), as a file dropped on the window is;
/// it's erased with its VOD (`erase_source`). Its VOD's id.
#[cfg(any(windows, target_os = "macos", target_os = "linux"))]
pub(crate) fn add_received(app: &AppHandle, path: &Path) -> anyhow::Result<i64> {
    let (vod, created) = add_local(app, path, true, &AtomicBool::new(false))?;
    announce_file(app, &vod, created);
    Ok(vod.id)
}

fn add_file(app: &AppHandle, path: &Path, cancel: &AtomicBool) -> anyhow::Result<(Vod, bool)> {
    add_local(app, path, false, cancel)
}

/// Adds the file at `path`; one in the app's own data only if it's one
/// `received` (into the kept videos' folder), and one received only from
/// where files are received (`Paths::received_incoming`), never a file
/// elsewhere that a link there points to. Not added if `cancel` is set
/// before it's in the library.
fn add_local(app: &AppHandle, path: &Path, received: bool, cancel: &AtomicBool) -> anyhow::Result<(Vod, bool)> {
    let state = app.state::<AppState>();
    let ffmpeg = tools::find_ffmpeg(&state.paths.bin()).ok_or_else(|| anyhow::anyhow!(crate::worker::NO_FFMPEG))?;
    // probe refuses network paths and non-media files before touching them.
    let info = local::probe(&ffmpeg, path, cancel)?;
    let canonical = Path::new(&info.url);
    if received && !local::is_inside(canonical, &state.paths.received_incoming()) {
        anyhow::bail!("{} isn't in the folder files are received into.", vodscribe_core::tools::shown(path));
    }
    let own = local::is_inside(canonical, &state.paths.root) || local::is_inside(canonical, &state.paths.local);
    if own && !received {
        anyhow::bail!("{} is part of VODscribe's own data.", vodscribe_core::tools::shown(path));
    }
    // One transaction, so a file never shows up as an online VOD with a path for a link.
    // One received is always new: its name may be one a VOD received before arrived under.
    let (vod, created) = match received {
        true => {
            // Where it arrived as the library's own paths write it, not as the
            // system resolves them (a folder on the way a link, a short name
            // on Windows): a start that finds it moved and its row not yet
            // changed knows it for a received file by that (`library::settle`).
            let named = canonical.file_name().map(|name| state.paths.received_incoming().join(name));
            let url = named.filter(|p| p.is_file()).map_or(info.url.clone(), |p| p.to_string_lossy().into_owned());
            (state.db.lock().unwrap().add_received(&fetch::VodInfo { url, ..info.clone() })?, true)
        }
        false => add_to_library(app, &info, Some(&info.url), cancel)?,
    };
    let Some(ext) = canonical.extension().and_then(|e| e.to_str()).filter(|_| received) else {
        return Ok((vod, created));
    };
    // The app's own copy goes where the library keeps a received file, named
    // for its VOD, before anything reads it (nothing's asked of it yet).
    let to = state.paths.source_received(vod.id, ext);
    // Moved only once its VOD is on the disk: a power cut that undid the add
    // would leave it to no VOD, there for good (`receive::tidy` leaves it),
    // where one still among those that arrived is added at the next start
    // (`receive::take_up`).
    // Never over another file (one a VOD has, or an older VOD's leftover).
    let moved = vodscribe_core::db::flush(&state.paths)
        .and_then(|()| std::fs::create_dir_all(state.paths.vod_home(vod.id).received()).map_err(Into::into))
        .and_then(|()| crate::receive::rename_new(canonical, &to).map_err(Into::into));
    if let Err(e) = moved {
        // Played where it arrived, moved by `library::settle` at a start that
        // finds nothing there.
        eprintln!("VOD {}: its received file stays where it arrived: {e:#}", vod.id);
        return Ok((vod, created));
    }
    let db = state.db.lock().unwrap();
    // From here it's in the library, whatever fails: no failure to say.
    if let Err(e) = db.set_received(vod.id, &to.to_string_lossy()) {
        // Back where its row says it is, or else found there by `library::settle`.
        eprintln!("VOD {}: its received file goes back where it arrived: {e:#}", vod.id);
        let _ = crate::receive::rename_new(&to, canonical);
    }
    Ok((db.vod(vod.id).ok().flatten().unwrap_or(vod), created))
}

/// Adds a VOD (a file at `source`, if given), in one transaction; one
/// already there is left as it is, but for a sound file's length
/// (`Db::correct_length`). Nothing is transcribed till asked for.
/// One removed is added back as `add_with` says, unless `cancel` is set by the
/// time what was left of it is cleared away, which can take a while.
fn add_to_library(
    app: &AppHandle,
    info: &fetch::VodInfo,
    source: Option<&str>,
    cancel: &AtomicBool,
) -> anyhow::Result<(Vod, bool)> {
    add_with(app, &info.platform, &info.platform_id, |db| {
        if cancel.load(std::sync::atomic::Ordering::Relaxed) {
            return Err(vodscribe_core::Canceled.into());
        }
        let (vod, created) = db.add_vod(info)?;
        if created && let Some(source) = source {
            db.set_source_path(vod.id, source)?;
        }
        // There since before its length was counted.
        if let Some(length) = source.and_then(|source| local::counted_length(Path::new(source))) {
            db.correct_length(vod.id, length)?;
        }
        Ok((db.vod(vod.id)?.unwrap_or(vod), created))
    })
}

/// Adds `platform`'s VOD `platform_id` with `add`, in one transaction (its
/// answer: the VOD, and whether it's new to the library), after clearing
/// away what's left of one removed.
///
/// One removed and not yet erased, or being erased (nothing else uses it),
/// is erased whole first, the sweep's job taken over (`Sweeper::hand_over`):
/// added back, it's added anew. Otherwise the add would take its row from
/// under the sweep, which would stop there and leave its files. One whose
/// work doesn't stop in time (`WORK_STOPPING`) is set aside instead
/// (`Db::set_aside`), its files erased once it has (`Sweeper::left`). One
/// removed with its video while clips use it has its files deleted first,
/// and is listed again, not gone, new to the library as one added anew is
/// (`Db::clear_gone`): its chat, picture and VODscription are got again.
pub(crate) fn add_with(
    app: &AppHandle,
    platform: &str,
    platform_id: &str,
    add: impl FnOnce(&Db) -> anyhow::Result<(Vod, bool)>,
) -> anyhow::Result<(Vod, bool)> {
    let state = app.state::<AppState>();
    let (erasing, gone) = {
        let db = state.db.lock().unwrap();
        match db.find_vod(platform, platform_id)? {
            Some(vod) if !vod.listed && db.uses(vod.id)? <= 0 => (Some(vod.id), None),
            Some(vod) if !vod.listed && db.is_gone(vod.id)? => (None, Some(vod.id)),
            _ => (None, None),
        }
    };
    if let Some(id) = gone {
        // Removed with its video while clips use it, its erasure maybe not
        // done (it stops once it's listed): its files go first, as the
        // erasure would delete them, or its kept video would stay, its
        // record forgotten (`Db::set_gone`). Nothing new starts on it while
        // it's gone and out of the list; added back, it's a VOD to download
        // again (`Db::clear_gone`).
        remove_kept(&state.storyboards, &state.db, &state.paths, id);
        pipeline::remove_work_files(&state.paths.work(), id);
        // Then its chat and transcript, as the erasure erases them: all in
        // one go as it's listed, a busy chat would hold the library for
        // seconds, longer than a transcription's writes wait.
        erase_in_parts(app, |db| {
            let gone = db.vod(id)?.is_some_and(|v| !v.listed) && db.is_gone(id)?;
            if gone { db.delete_some_of(id, ERASE_PART) } else { Ok(0) }
        })?;
    }
    if let Some(id) = erasing {
        state.sweeper.hand_over(id);
        erase_unused(app, Sweep { vod: id, kept: false, anyway: false }, &AtomicBool::new(false))?;
    }
    let db = state.db.lock().unwrap();
    let mut left = None;
    let added = db.atomically(|db| {
        if let Some(id) = erasing
            && db.vod(id)?.is_some()
            && db.uses(id)? <= 0
        {
            db.set_aside(id)?;
            left = Some(id);
        }
        add(db)
    })?;
    if let Some(id) = left {
        state.sweeper.left(&db, id);
    }
    Ok(added)
}

/// Opens a local VOD's file in the system's video player, for formats the
/// built-in player can't play. Takes the VOD's id, not a path.
#[tauri::command]
pub(crate) async fn open_file(app: AppHandle, state: State<'_, AppState>, id: i64) -> CmdResult<()> {
    let source = state.db.look().vod(id).map_err(err)?.and_then(|v| v.source_path);
    let source = source.ok_or("That VOD isn't a file on this computer.")?;
    // Opening a program would run it, so only ever open media files.
    if !local::is_media(Path::new(&source)) {
        return Err("Only video and audio files can be opened.".into());
    }
    crate::system::open(&app, Path::new(&source))
}

/// The file extensions VODscribe accepts, for the file picker. Linux's tells
/// capitals from small letters, and hid a camera's .MP4: there each is a
/// pattern that takes both (`[mM][pP]4`), as GTK and the desktop portals read them.
#[tauri::command]
pub(crate) async fn media_extensions() -> CmdResult<Vec<String>> {
    let either = |c: char| match c.is_ascii_alphabetic() && cfg!(target_os = "linux") {
        true => format!("[{c}{}]", c.to_ascii_uppercase()),
        false => c.to_string(),
    };
    Ok(local::MEDIA_TYPES.iter().map(|(ext, _)| ext.chars().map(either).collect()).collect())
}

/// Shows the file VOD `id` is on this computer as in the system file
/// manager: a local VOD's own file, the video downloaded for a site's, or
/// the part of a download so far, as it is (`pipeline::file_on_disk`).
/// Takes the VOD's id, not a path, so the UI can't point it anywhere else.
#[tauri::command]
pub(crate) async fn show_file(app: AppHandle, state: State<'_, AppState>, id: i64) -> CmdResult<()> {
    let file = pipeline::file_on_disk(&state.db.look(), &state.paths, id).map_err(err)?;
    let file = file.ok_or("That VOD has no file on this computer.")?;
    crate::system::reveal(&app, Path::new(&file))
}

/// Row `item` of the library as the page names it in a header: "vod:3", "edit:5".
fn item_named(named: &str) -> Option<LibraryItem> {
    let (kind, id) = named.trim().split_once(':')?;
    let id = id.parse().ok()?;
    match kind {
        "vod" => Some(LibraryItem::Vod(id)),
        "edit" => Some(LibraryItem::Edit(id)),
        _ => None,
    }
}

/// What a drag can give for a row of the library (`to_give`).
struct ToGive {
    /// What the row is called.
    title: String,
    /// Its file, if it has one to give.
    file: Option<PathBuf>,
    /// The file is the user's own, where they keep it.
    theirs: bool,
}

/// What `drag_entries` can give for row `item` of the library: a VOD's whole
/// video on this computer, the user's own media file or one the app keeps
/// (downloaded, or its copy of a file received), or the video of an edit
/// that's rendered now (not the one before, with a render under way or
/// failed). Not a download so far: none is waited for, and none starts for a
/// drag.
fn to_give(db: &Db, item: LibraryItem) -> anyhow::Result<ToGive> {
    let (title, file, theirs) = match item {
        LibraryItem::Vod(id) => match db.vod(id)? {
            Some(vod) => {
                let file = db.playable_path(id)?.filter(|file| local::is_media(Path::new(file)));
                (vod.info.title, file, vod.source_path.is_some() && !vod.received)
            }
            None => (String::new(), None, false),
        },
        LibraryItem::Edit(id) => {
            let rendered = db.clip(id)?.filter(|edit| edit.status == ClipStatus::Ready);
            (db.clip_title(id)?.unwrap_or_default(), rendered.and_then(|edit| edit.file_path), false)
        }
    };
    Ok(ToGive { title, file: file.map(PathBuf::from), theirs })
}

/// Why no drag began: the rows called `without` have no file to give.
fn none_to_give(without: &[String]) -> String {
    let which = match without {
        [title] if !title.is_empty() => format!("“{title}”"),
        rows => format!("{} of these", rows.len()),
    };
    format!("{which} can't be dragged out. Only downloaded videos, your own files and rendered edits can.")
}

/// Starts dragging the files of rows of the library out of the window (or one
/// VOD's, from the player), in one drag, into another app: a VOD's own file
/// where the user keeps it, which the app only reads and offers as a copy only
/// (`Outgoing::own`; a few apps move or trash what's dropped on them whatever
/// is offered, which no drag can stop), a video the app keeps for one under the
/// VOD's title (`videos::linked_out`), an edit's rendered video under its own
/// (`edits::linked_out`). All of them or, if one has no file to give
/// (`to_give`), none, saying so. One file that's only copied makes the whole
/// drag so on macOS, where an app that asks to do more (VLC) then refuses all
/// of it.
/// The header "items" names them in their order (`item_named`), by id, not
/// path, so the page can't offer any other file; "drag" and the picture are as
/// `clips::drag_clip`'s. False if it didn't begin, the button up first.
#[tauri::command]
pub(crate) async fn drag_entries(
    app: AppHandle,
    window: crate::WebviewWindow,
    request: tauri::ipc::Request<'_>,
) -> CmdResult<bool> {
    let items: Vec<LibraryItem> = request
        .headers()
        .get("items")
        .and_then(|v| v.to_str().ok()?.split(',').map(item_named).collect())
        .filter(|items: &Vec<LibraryItem>| !items.is_empty())
        .ok_or("Nothing named to drag.")?;
    let number = request.headers().get("drag").and_then(|v| v.to_str().ok()?.parse().ok());
    let image = match request.body() {
        tauri::ipc::InvokeBody::Raw(png) if crate::clips::fits_a_drag(png) => Some(png.clone()),
        _ => None,
    };
    let edits: Vec<i64> = items
        .iter()
        .filter_map(|item| match item {
            LibraryItem::Edit(id) => Some(*id),
            LibraryItem::Vod(_) => None,
        })
        .collect();
    // Noted as being handed out from before they're looked at till the drag
    // is over, as `edits::drag_edit` does: a render ending meanwhile leaves
    // them. (VODs' videos are as they're named: `videos::linked_out`.)
    let mut giving = vec![app.state::<AppState>().clips.giving(&edits)];
    let rows = {
        let state = app.state::<AppState>();
        let db = state.db.look();
        items.iter().map(|&item| to_give(&db, item)).collect::<anyhow::Result<Vec<_>>>().map_err(err)?
    };
    // (Looked for with the library let go: the user's disk may be slow.)
    let mut files = Vec::with_capacity(rows.len());
    let mut without = Vec::new();
    for row in rows {
        match row.file.filter(|file| file.is_file()) {
            Some(file) => files.push((row.title, file, row.theirs)),
            None => without.push(row.title),
        }
    }
    if !without.is_empty() {
        return Err(none_to_give(&without));
    }
    let mut names: Vec<Outgoing> = Vec::with_capacity(files.len());
    let mut paths = Vec::with_capacity(files.len());
    // The app's own files among them, noted once another app has them.
    let (mut kept, mut rendered) = (Vec::new(), Vec::new());
    for (&item, (title, file, theirs)) in items.iter().zip(files) {
        // By no name another file of the drag goes by.
        let used: Vec<String> = names.iter().map(|out| out.name.clone()).collect();
        let (name, path, own) = match item {
            // Itself, never a link to it: an app writing over that as its own copy would
            // write over the user's file.
            LibraryItem::Vod(_) if theirs => {
                (file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), file, true)
            }
            LibraryItem::Vod(id) => {
                let given = crate::videos::linked_out(&app, id, &used).ok_or_else(|| none_to_give(&[title]))?;
                giving.push(given.giving);
                kept.push((id, given.file.clone()));
                // The app's file itself, where no name could be made: a copy only too.
                let itself = !given.file.starts_with(app.state::<AppState>().paths.given_names(id));
                (given.name, given.file, itself)
            }
            LibraryItem::Edit(id) => {
                let given = crate::edits::linked_out(&app, id, &used).ok_or_else(|| none_to_give(&[title]))?;
                rendered.push(id);
                (given.0, given.1, false)
            }
        };
        // (A user's own file, by its name where the app it lands in asks for it.)
        names.push(Outgoing { name: crate::clips::unused(&name, &used), job: None, own });
        paths.push(path);
    }
    let taken = move || {
        crate::edits::dropped_on_another(&app, &rendered);
        crate::videos::taken(&app, &kept);
    };
    // (Asked on the UI thread, once per file: only the one asked about is looked for.)
    let file = move |index: usize| {
        let path: &PathBuf = paths.get(index)?;
        Some(if path.is_file() { Made::Ready(path.clone()) } else { Made::Failed("Its file is gone.".into()) })
    };
    let giving = Mutex::new(giving);
    let dropped = move |out_now: bool| {
        if !out_now {
            giving.lock().unwrap().clear();
        }
    };
    // (Not watched for DaVinci Resolve: no setting changes the format of a VOD's video.)
    let resolve = crate::resolve::Watch::new(false);
    crate::clips::drag_file(window, number, names, file, image, resolve, taken, dropped, || {}).await
}

#[tauri::command]
pub(crate) async fn list_vods(app: AppHandle) -> CmdResult<Vec<Vod>> {
    let handle = app.clone();
    crate::with_reads(app, move |db| {
        let state = handle.state::<AppState>();
        let mut vods = db.listed_vods()?;
        for vod in &mut vods {
            state.videos.mark_missing(db, vod);
        }
        pipeline::mark_partials(&state.paths, &mut vods);
        Ok(vods)
    })
    .await
}

/// The library's list, VODs and edits, in its order.
#[tauri::command]
pub(crate) async fn library_order(app: AppHandle) -> CmdResult<Vec<LibraryItem>> {
    crate::with_reads(app, |db| db.library_order()).await
}

/// Puts the library's list, VODs and edits, in the order of `items`.
#[tauri::command]
pub(crate) async fn reorder_library(state: State<'_, AppState>, items: Vec<LibraryItem>) -> CmdResult<()> {
    state.db.lock().unwrap().reorder_library(&items).map_err(err)
}

/// Rows erased at a time: a few ms each (chat; segments, a third as many), so
/// the library is free in between for everything else.
const ERASE_PART: usize = 1000;

/// Runs `part` until it erases nothing more, taking the library's lock for
/// each part only: a VOD with a busy chat and a long transcript is a hundred
/// thousand rows and more. Then tidies the search indexes, if it erased any
/// (`tidy_indexes`).
fn erase_in_parts(app: &AppHandle, part: impl Fn(&Db) -> anyhow::Result<usize>) -> anyhow::Result<()> {
    let state = app.state::<AppState>();
    let mut erased = false;
    while part(&state.db.lock().unwrap())? > 0 {
        erased = true;
        #[cfg(test)]
        crate::testkit::between_parts(app);
        give_way();
    }
    if erased {
        tidy_indexes(&state.db, || false);
    }
    Ok(())
}

/// What removing VODs `vods` and deleting edits `edits`, together, takes and
/// leaves: the page says it as it asks (`delete_vod`, `edits::delete_edit`).
#[tauri::command]
pub(crate) async fn removal(state: State<'_, AppState>, vods: Vec<i64>, edits: Vec<i64>) -> CmdResult<Removal> {
    state.db.look().removal(&vods, &edits).map_err(err)
}

/// Has the words of rows just erased out of the search indexes
/// (`db::tidy`), unless `stopped`: before their VOD's row goes, with the
/// library free in between, as `erase_source` holds it and the queue of
/// transcriptions. Only tidying: an error is said, and passed over.
fn tidy_indexes(db: &Library, stopped: impl Fn() -> bool) {
    if let Err(e) = vodscribe_core::db::tidy(db.shared(), stopped) {
        eprintln!("the search indexes: {e:#}");
    }
}

/// The stretches of VOD `id` (its seconds) that clips other than its own and
/// its clip bar's play: what they use of it once it's removed.
fn stretches_used(db: &Db, id: i64) -> anyhow::Result<Vec<(f64, f64)>> {
    let pieces = db.pieces_using(id)?;
    // (A piece without an end runs to the VOD's.)
    Ok(pieces.iter().map(|p| (p.start.seconds(), p.end.map_or(f64::INFINITY, |end| end.seconds()))).collect())
}

/// Takes VOD `id` out of the library's list: its own clip goes, with its
/// marks and its clip bar (the clips' files too, unless dragged out of the
/// app), and its download stops where it is. Its transcription, started
/// from it, ends, whatever uses it: each request is canceled, its lines so
/// far kept, as Stop does (`cancel_requests`). What other clips use of it
/// stays, a source only, until nothing does, and what they show of it
/// carries on downloading: its footage, and its chat (`chats::shows_chat`).
/// If nothing does now, it's erased at once, a job beside the encodes
/// (`Sweeper`). Refused by the library (a full disk), nothing is removed, and
/// a download of its video begins again.
///
/// A transcription started from an edit that uses it goes on
/// (`transcribe_edit`).
///
/// With `delete_video`, it's erased now: first each stretch other clips use
/// is realized (`realize_all`); if one can't be (offline, a full disk),
/// nothing is removed, a download of its video begins again, and the answer
/// is why, for the page to ask what then (otherwise none). With `anyway`
/// too, it's erased without that: the pieces other clips have of it are
/// holes. All its transcription stops first, whatever it was started from
/// (a moment; what an edit asked of a stretch realized, it has asked of
/// that: core `Db::realize_piece`); still stopping after a while, it's
/// erased once it has, by the sweeper's job. Added back meanwhile, it's left
/// as it is.
#[tauri::command]
pub(crate) async fn delete_vod(
    app: AppHandle,
    state: State<'_, AppState>,
    id: i64,
    delete_video: Option<bool>,
    anyway: Option<bool>,
) -> CmdResult<Option<String>> {
    let (delete_video, anyway) = (delete_video.unwrap_or(false), anyway.unwrap_or(false));
    let downloading = state.db.lock().unwrap().wanted_videos().unwrap_or_default().into_iter().find(|&(v, _)| v == id);
    // Before what's used of it is kept, which waits for the download under way.
    let _ = crate::videos::stop_video(app.clone(), state.clone(), id).await;
    if delete_video && !anyway {
        let handle = app.clone();
        let realized = tauri::async_runtime::spawn_blocking(move || realize_all(&handle, id)).await.map_err(err)?;
        // For what edits asked of the stretches realized, though one failed.
        state.worker.wake();
        if let Err(e) = realized {
            // It may stay: its video downloads as before, from its start.
            if let Some((_, height)) = downloading {
                let _ = crate::videos::keep_video(app.clone(), state.clone(), id, Some(height)).await;
            }
            return Ok(Some(format!("{e:#}")));
        }
    }
    // What other clips still play of it carries on downloading; erased with
    // its video, none of it does. Failing to tell, it all stops: an edit
    // asks for what it lacks again when it's opened.
    let used =
        if delete_video { Vec::new() } else { stretches_used(&state.db.lock().unwrap(), id).unwrap_or_default() };
    let done = state.footage.stop_vod(id, &used);
    {
        let db = state.db.lock().unwrap();
        for edit in done {
            let _ = db.forget_asked(Queue::Footage, edit);
        }
        state.clips.stop_vod(&db, id);
    }
    // Its own clip: what clips on its clip bar asked of other VODs is its own too.
    let own = state.db.lock().unwrap().vod_clip(id).map_err(err)?;
    #[cfg(test)]
    crate::testkit::removes(&app);
    let removed = (|| {
        let db = state.db.lock().unwrap();
        // All of it or none: refused partway (a full disk), the VOD stays as
        // it was, its clips with it.
        let gone = db.atomically(|db| {
            let mut gone = Vec::new();
            for clip in db.clips(id)? {
                gone.extend(crate::clips::delete_in(db, clip.id)?);
            }
            // Those an undo put back as it was being kept, too.
            if delete_video && !anyway {
                db.use_kept(id)?;
            }
            db.remove_entry(id)?;
            // With its video, gone at once, its pieces holes: so it's still
            // erased if the app quits first or its work outlasts the waits for
            // it (the next start's `Sweeper::run`), what its work writes as it
            // ends goes (`worker::forget_if_erased`), and added back meanwhile
            // it's a VOD like any other (`add_to_library`).
            if delete_video {
                state.videos.going(db, id)?;
                db.set_gone(id)?;
            }
            Ok(gone)
        })?;
        crate::clips::let_go(&app, gone);
        state.history.forget(crate::history::Doc::Vod(id));
        // Its chat's fetch ends with it, unless an edit still shows it.
        if delete_video || db.uses(id).unwrap_or(0) <= 0 {
            state.chat.stop(id);
        }
        anyhow::Ok(())
    })();
    state.clips.vod_removed(&state.db.lock().unwrap(), id);
    if let (Err(_), Some((_, height))) = (&removed, downloading) {
        // It stays: its video downloads as before, from its start.
        let _ = crate::videos::keep_video(app.clone(), state.clone(), id, Some(height)).await;
    }
    removed.map_err(err)?;
    #[cfg(test)]
    crate::testkit::removed(&app);
    // One asked for since the stop above: none is from here, the VOD out of
    // the list (`keep_video`), till it's added back.
    if state.videos.wanted(id) {
        crate::videos::stop_unlisted(&app, &state, id);
    }
    // It's out of the library from here: what goes wrong below is only said in
    // the log, and what's left of it is the sweeper's, or the next start's.
    let listed = |db: &Db| match db.vod(id) {
        Ok(vod) => vod.is_some_and(|v| v.listed),
        Err(e) => {
            eprintln!("VOD {id}, removed: {e:#}");
            false
        }
    };
    let (mut erased, mut added_back) = (false, false);
    {
        // Added back since it was taken out, its requests are the VOD's
        // listed now: looked at in the same hold of the library.
        let db = state.db.lock().unwrap();
        if listed(&db) {
            added_back = true;
        } else if let Err(e) = cancel_requests_in(&state, &db, id, |s| delete_video || s.asked_by.is_none()) {
            // It's out of the list all the same: no stage takes a request
            // asked from a VOD out of it (`Db::next_stretch`), and the next
            // start ends them (`end_unlisted_requests`).
            eprintln!("VOD {id}'s requests: {e:#}");
        }
        // Its clip bar went with it, added back or not.
        if let Some(own) = own {
            cancel_asked_by(&app, &db, own, |_| true);
        }
    }
    if delete_video && !added_back {
        // Each step looks first that it's still out of the list: added back
        // meanwhile, it's left as it is.
        let unlisted = move |db: &Db| -> anyhow::Result<bool> { Ok(db.vod(id)?.is_some_and(|v| !v.listed)) };
        // Its transcription stopped first: one still stopping would write its
        // last lines after them and end done over lines erased. Still
        // stopping after a while, it's left to the sweeper's job, below,
        // which waits for it.
        let handle = app.clone();
        let stopped = tauri::async_runtime::spawn_blocking(move || cancel_and_wait_while(&handle, id, unlisted))
            .await
            .unwrap_or_else(|e| Err(err(e)));
        match stopped {
            Ok(false) => added_back = true,
            Ok(true) => {
                // Whether its files are on their way to the trash, erased or not.
                let mut moved = false;
                let erase = async {
                    // Its chat and transcript a part at a time, then the rest.
                    let part = move |db: &Db| if unlisted(db)? { db.delete_some_of(id, ERASE_PART) } else { Ok(0) };
                    let handle = app.clone();
                    tauri::async_runtime::spawn_blocking(move || erase_in_parts(&handle, part))
                        .await
                        .map_err(err)?
                        .map_err(err)?;
                    // Its storyboard's ffmpeg lets go of its video first (`erase_unused`).
                    let handle = app.clone();
                    let let_go = move || handle.state::<AppState>().storyboards.let_go(id);
                    tauri::async_runtime::spawn_blocking(let_go).await.map_err(err)?;
                    let db = state.db.lock().unwrap();
                    state
                        .worker
                        .control_vod(id, Stop::Pause, |running| {
                            added_back = !unlisted(&db)?;
                            if added_back || !running.is_empty() {
                                return Ok(());
                            }
                            moved = true;
                            erase_source(&app, &db, id, false)?;
                            erased = true;
                            Ok(())
                        })
                        .map_err(err)
                };
                if let Err(e) = erase.await {
                    eprintln!("erasing VOD {id}: {e}");
                }
                if moved {
                    // A big file takes a moment: the library is let go of.
                    let paths = state.paths.clone();
                    let _ = tauri::async_runtime::spawn_blocking(move || trash::empty(&paths, id)).await;
                }
            }
            // Still stopping: added back meanwhile, the sweeper's job isn't
            // needed either.
            Err(_) => added_back = !unlisted(&state.db.lock().unwrap()).unwrap_or(true),
        }
    }
    // The look and what the page is told in one hold of the library: added
    // back after it, the page hears of that after.
    let db = state.db.lock().unwrap();
    if added_back || listed(&db) {
        // The page keeps its row, as it is now (`removeVod` ends its
        // "removing" with the answer): told it was removed, it would drop it,
        // and close it if it's open.
        emit_vod(&app, &db, id)?;
        return Ok(None);
    }
    if delete_video && !erased {
        // Whatever uses it: with `anyway`, clips may still.
        state.sweeper.removed_anyway(&db, id);
    } else if !delete_video && db.uses(id).unwrap_or(0) <= 0 {
        // (The sweeper looks for itself.)
        state.sweeper.removed(&db, id);
    }
    crate::page::emit(&app, "vod-removed", id);
    crate::job_list::transcriptions_changed(&app, &db);
    Ok(None)
}

/// At start, before the queue runs: the requests left whose entry is gone
/// (`Db::orphaned_requests`) are ended, their lines so far kept, as Remove
/// now does: those an older version left paused or waiting on VODs out of
/// the list (it paused them as they were removed), and those of an edit it
/// deleted. So are an edit's with nothing left to do (`worker::ended_as_met`),
/// and its paused or failed ones of what it no longer plays, which it shows
/// nowhere (an undo could bring that back till the quit). Only tidying: an
/// error is said, and passed over; no stage takes those of an entry gone
/// meanwhile (`Db::next_stretch`).
pub(crate) fn end_unlisted_requests(app: &AppHandle) {
    let state = app.state::<AppState>();
    let db = state.db.lock().unwrap();
    let requests = match db.orphaned_requests() {
        Ok(requests) => requests,
        Err(e) => return eprintln!("requests of entries gone: {e:#}"),
    };
    for request in requests {
        if let Err(e) = cancel_request(&state, &db, request.id) {
            eprintln!("VOD {}'s request {}: {e:#}", request.vod_id, request.id);
        }
    }
    let requests = db.edits_requests().unwrap_or_else(|e| {
        eprintln!("the requests asked from edits: {e:#}");
        Vec::new()
    });
    for request in requests {
        if let Err(e) = end_if_left(&state, &db, &request) {
            eprintln!("VOD {}'s request {}: {e:#}", request.vod_id, request.id);
        }
    }
}

/// Ends `request`, an edit's, if it's one the start tidies away
/// (`end_unlisted_requests`): met, or stopped and of nothing the edit plays.
fn end_if_left(state: &AppState, db: &Db, request: &Stretch) -> anyhow::Result<()> {
    let Some(entry) = request.asked_by else { return Ok(()) };
    if !worker::ended_as_met(db, &state.paths, request)? && request.is_stopped() && !db.plays_any(entry, request)? {
        cancel_request(state, db, request.id)?;
    }
    Ok(())
}

/// Erases VOD `id`'s files, footage and pictures (its transcript and chat
/// erased already, their words out of the search indexes: `tidy_indexes`);
/// then the VOD itself if nothing uses it and it isn't to be `kept`, or else
/// it's gone (`Db::set_gone`), its pieces holes. What
/// another app was given of its video stays (`given`). So it is while a video,
/// work or received file of it is still here (on Windows one that's open can't
/// be moved or deleted), or a download of its video, stopped as it was removed,
/// is still ending: its row is what says the file is the app's
/// (`pipeline::own_media`), and the next start erases it again
/// (`Sweeper::run`). A received file left where it arrived with no row would
/// be added as a new VOD then (`receive::take_up`).
///
/// The files go to the trash, a rename each, as the library is held here:
/// the caller empties it (`trash::empty`) once it has let the library go,
/// failed or not (the disk full, say): what's in there is nobody's.
fn erase_source(app: &AppHandle, db: &Db, id: i64, kept: bool) -> anyhow::Result<()> {
    let paths = &app.state::<AppState>().paths;
    let mut files = Vec::new();
    for home in paths.homes_left(id) {
        files.extend(thumbs::files(&home.thumbs(), id));
        files.extend(vodscribe_core::peaks::files(&home.peaks(), id));
    }
    files.extend(crate::storyboards::to_erase(app, id));
    files.extend(crate::footage::to_erase(app, id));
    // Last what the next start looks for, to know an erasure that stopped
    // here (`unfinished_erasures`).
    files.extend(pipeline::work_files(paths, id));
    // (Each video after its names, which nothing else tells from another's.)
    let mut names_left = false;
    for file in pipeline::own_media(db, paths, id)? {
        if given::let_go(db, paths, id, &file)? {
            files.push(file);
        } else {
            names_left = true;
        }
    }
    names_left |= !given::let_go_lost(db, paths, id)?;
    let files_left = !trash::take(paths, id, &files).is_empty();
    if !names_left {
        pipeline::release_media(db, paths, id)?;
    }
    let received_left = !vodscribe_core::library::delete_received(db, id)?;
    paths.remove_emptied(id);
    // (Looked for again: work of its may have written more meanwhile.)
    let left = files_left
        || names_left
        || received_left
        || crate::videos::played(paths, id)
        || pipeline::file_owners(&paths.work()).contains(&id)
        || !pipeline::own_media(db, paths, id)?.is_empty();
    if kept || left || db.uses(id)? > 0 {
        db.set_gone(id)?;
        db.clear_segments(id)?;
        db.clear_stretches(id)?;
        // Its words, gone from the indexes, go from the library's log now too,
        // not with the row.
        db.empty_log()?;
        return Ok(());
    }
    db.delete_vod(id)
}

/// Realizes every stretch of VOD `id` that clips other than its own (and its
/// clip bar's) use: each made into a source of its own (`realize`).
fn realize_all(app: &AppHandle, id: i64) -> anyhow::Result<()> {
    let state = app.state::<AppState>();
    let stop = AtomicBool::new(false);
    // Its footage stays till every stretch is made, though no edit uses it (a clip's).
    let _using = crate::footage::using(app, id);
    loop {
        // Each realized piece leaves the list.
        let Some(piece) = state.db.lock().unwrap().pieces_using(id)?.first().map(|p| p.id) else { break };
        // Looked for once there's something to keep: a VOD nothing uses needs none.
        let ffmpeg = tools::find_ffmpeg(&state.paths.bin()).context(worker::NO_FFMPEG)?;
        realize(app, &ffmpeg, id, piece, &stop)?;
    }
    // The VOD's files go next (`delete_vod`): a power cut that undid a piece's
    // move would leave it to files that are gone, and its own to no VOD. None
    // left to realize, too: an earlier try may have moved them and failed here,
    // or been killed.
    vodscribe_core::db::flush(&state.paths)
}

/// Makes the stretch of VOD `vod_id` that piece `piece` is into a source of
/// its own, exactly that stretch, cut from its footage (downloaded first if
/// need be) into the kept videos' folder (in `clips::encoding_to_keep`,
/// refused as a clip is if `ffmpeg` can't make it), and moves the piece to it
/// (`Db::realize_piece`), which the page is told at once: the piece's times
/// are that source's from then on, and the VOD's other stretches can take
/// minutes yet, or fail. Made from the clip at one revision and moved
/// against it: if the clip changed meanwhile, made again.
fn realize(app: &AppHandle, ffmpeg: &Path, vod_id: i64, piece: i64, stop: &AtomicBool) -> anyhow::Result<()> {
    let state = app.state::<AppState>();
    for _ in 0..5 {
        let (row, base, vod) = {
            let db = state.db.lock().unwrap();
            let Some(row) = db.pieces_using(vod_id)?.into_iter().find(|p| p.id == piece) else { return Ok(()) };
            let base = db.revision(row.clip_id)?.context("That clip is gone.")?;
            (row, base, db.vod(vod_id)?.context("That VOD is gone.")?)
        };
        let (start, end) = (row.start.seconds(), row.end.context("A piece without an end.")?.seconds());
        // Before its footage is fetched.
        let encoding = crate::clips::encoding_to_keep(app, ffmpeg, !vod.audio_only)?;
        crate::footage::ensure_once_in(app, vod_id, start, end, stop, &|_| {})?;
        let source = {
            let db = state.db.lock().unwrap();
            crate::footage::find(app, &db, vod_id, start, end).context("Its footage didn't download.")?
        };
        let sound = crate::clips::sound_alone(ffmpeg, &vod, &source.path);
        let (new, out) = {
            let db = state.db.lock().unwrap();
            let new = db.add_realized(vod_id, start, end)?;
            let ext = clips::extension(sound, encoding.format());
            if let Err(e) = pipeline::claim_media(&db, &state.paths, new, Some(ext)) {
                db.delete_vod(new)?;
                return Err(e);
            }
            (new, state.paths.source_video(new, ext))
        };
        let within = (start - source.offset, end - source.offset);
        // On the disk too, before what it was cut from is deleted.
        let made = clips::cut(ffmpeg, &source.path, &out, within, sound, encoding, stop, |_| {})
            .and_then(|()| vodscribe_core::db::flush_file(&out));
        // Cut from a download that went meanwhile: made again.
        let went =
            !stop.load(std::sync::atomic::Ordering::Relaxed) && crate::footage::went(app, vod_id, start, end, &source);
        let db = state.db.lock().unwrap();
        let moved = if went {
            Ok(false)
        } else {
            made.and_then(|()| {
                db.set_media_path(new, Some(&out.to_string_lossy()))?;
                match db.realize_piece(piece, new, base) {
                    Err(e) if e.downcast_ref::<vodscribe_core::edits::Stale>().is_some() => Ok(false),
                    moved => moved,
                }
            })
        };
        if !matches!(moved, Ok(true)) {
            // Not used: made again, or not at all. While its file can't be
            // deleted its row stays, to say whose it is: the next start
            // erases both (`Db::unused_sources`).
            if !pipeline::remove_media(&db, &state.paths, new)? {
                db.delete_vod(new)?;
            }
        }
        if moved? {
            crate::edits::emit(app, &db, row.clip_id);
            return Ok(());
        }
    }
    anyhow::bail!("A clip using it kept changing while it was being kept; try again.")
}

/// A VOD nothing uses any more, to erase (`Sweeper`): one just removed
/// keeps its row as a gone source till the next start (`kept`), so an undo
/// in an edit that puts back a piece of it finds it, a hole; one left from
/// before the app started goes whole. One removed with its video `anyway`
/// is erased though clips use it, their pieces of it holes.
#[derive(Clone, Copy, PartialEq)]
pub(crate) struct Sweep {
    pub(crate) vod: i64,
    kept: bool,
    anyway: bool,
}

/// How long an erasure waits for the VOD's download or transcription to
/// stop (canceled as it was removed) before leaving it to the next start.
const WORK_STOPPING: Duration = Duration::from_secs(10);

/// The sources nothing uses (`Db::unused_sources`) erased one at a time, a
/// queue beside the clips' (the disk's work, not the processor's): their
/// transcript, chat, files, footage and pictures. Each is queued as it's
/// removed, and at start whatever was left (stopped, or the app quit
/// first); quitting doesn't wait for it.
pub(crate) struct Sweeper {
    jobs: crate::jobs::Jobs<Sweep>,
}

impl Sweeper {
    pub(crate) fn new() -> Self {
        Sweeper { jobs: crate::jobs::Jobs::new() }
    }

    /// Ends the queue for good (`Jobs::close`).
    #[cfg(test)]
    pub(crate) fn close(&self) {
        self.jobs.close();
    }

    /// Starts erasing, with what was left from before: the sources nothing
    /// uses, and those removed with their videos whose erasure didn't
    /// finish, in the order they were removed (`Db::ordered_as_asked`).
    /// `folders` are the library's, as this start found them.
    pub(crate) fn run(&self, app: AppHandle, folders: &Folders) -> anyhow::Result<()> {
        let left = app.state::<AppState>().db.lock().unwrap().unused_sources()?;
        // Only tidying from before: a library that can't be read for it
        // isn't a reason not to start.
        let unfinished = unfinished_erasures(&app, folders).unwrap_or_else(|e| {
            eprintln!("erasures left unfinished: {e:#}");
            Vec::new()
        });
        let sweeps = left.into_iter().map(|vod| Sweep { vod, kept: false, anyway: false });
        let sweeps: Vec<Sweep> =
            sweeps.chain(unfinished.into_iter().map(|vod| Sweep { vod, kept: true, anyway: true })).collect();
        let sweeps = {
            let state = app.state::<AppState>();
            let db = state.db.lock().unwrap();
            db.ordered_as_asked(Queue::Erase, sweeps, |s: &Sweep| s.vod)
        };
        let news = app.clone();
        self.jobs.watch(move || crate::job_list::changed(&news));
        self.jobs.run("sweep", move |job, stop| {
            if let Err(e) = erase_unused(&app, job, stop) {
                eprintln!("erasing unused VOD {}: {e:#}", job.vod);
            }
        })?;
        for sweep in sweeps {
            self.jobs.push_new(sweep, |j| j.vod == sweep.vod);
        }
        Ok(())
    }

    /// Queues `sweep` unless its VOD is waiting or being erased already,
    /// its place kept in `db` for a start after a quit (`Db::keep_place`).
    fn queue(&self, db: &Db, sweep: Sweep) {
        if self.jobs.push_new(sweep, |j| j.vod == sweep.vod) {
            db.keep_place(Queue::Erase, sweep.vod);
        }
    }

    /// VOD `id` was removed and nothing uses it: it's erased.
    pub(crate) fn removed(&self, db: &Db, id: i64) {
        self.queue(db, Sweep { vod: id, kept: true, anyway: false });
    }

    /// VOD `id` was removed with its video, its work still stopping
    /// (`delete_vod`): it's erased once that's stopped, whatever uses it.
    pub(crate) fn removed_anyway(&self, db: &Db, id: i64) {
        self.queue(db, Sweep { vod: id, kept: true, anyway: true });
    }

    /// VOD `id` was set aside by its add, its work still stopping
    /// (`add_with`): it's erased, row and all, once that's stopped.
    pub(crate) fn left(&self, db: &Db, id: i64) {
        self.queue(db, Sweep { vod: id, kept: false, anyway: false });
    }

    /// Stops erasing VOD `id`, or takes it out of the queue: what's left of
    /// it is erased at the next start.
    pub(crate) fn cancel(&self, id: i64) {
        self.jobs.take_waiting(|j| j.vod == id);
        self.jobs.stop_running(|j| j.vod == id);
    }

    /// Takes VOD `id` out of the queue, or stops erasing it and waits for
    /// that (a part at a time: a moment), for its add to erase it itself.
    pub(crate) fn hand_over(&self, id: i64) {
        self.jobs.take_waiting(|j| j.vod == id);
        self.jobs.stop_and_wait(|j| j.vod == id, WORK_STOPPING);
    }

    /// Whether VOD `id` waits to be erased, or is being and isn't asked to stop.
    #[cfg(test)]
    pub(crate) fn erases(&self, id: i64) -> bool {
        self.jobs.is_wanted(|j| j.vod == id)
    }

    /// The VOD being erased, if one is, and those waiting, in order.
    pub(crate) fn listed(&self) -> (Option<i64>, Vec<i64>) {
        let (running, waiting) = self.jobs.snapshot();
        (running.map(|j| j.vod), waiting.into_iter().map(|j| j.vod).collect())
    }
}

/// The VODs removed with their videos while clips used them (out of the
/// list, gone: `delete_vod`) whose erasure didn't finish, the app quitting
/// first or their work not stopping in time: some of their rows or files
/// are left (a received file, as long as its row names it). Among those
/// clips still use (`Db::gone_sources_used`); the rest are `unused_sources`.
/// Their files are looked for in `folders`.
fn unfinished_erasures(app: &AppHandle, folders: &Folders) -> anyhow::Result<Vec<i64>> {
    let state = app.state::<AppState>();
    // Listed once for all, before the library is held: a disk may be slow.
    let owners = pipeline::file_owners(&state.paths.work());
    let parts = pipeline::media_owners(folders);
    let db = state.db.lock().unwrap();
    let mut unfinished = Vec::new();
    for id in db.gone_sources_used()? {
        // A video it still knows of (`Db::video_left`) counts, though its file
        // is gone: the app ended between the two, and a file put there since
        // would be taken for it.
        let received = db.vod(id)?.is_some_and(|v| vodscribe_core::library::received_file(&state.paths, &v).is_some());
        // (Asked only of one that may have some: it lists its folder.)
        let media = parts.contains(&id) || db.media_path(id)?.is_some();
        if received
            || owners.contains(&id)
            || db.video_left(id)?.is_some()
            || (media && !pipeline::own_media(&db, &state.paths, id)?.is_empty())
            || db.erase_left(id)? > 0
            || !db.stretches(id)?.is_empty()
        {
            unfinished.push(id);
        }
    }
    Ok(unfinished)
}

/// Erases the VOD `job` names, while it's out of the list, unless something
/// uses it (again) and it's not to go `anyway`: gone first (so adding it
/// back adds it anew: `Db::add_vod`), then its chat and
/// transcript a part at a time, the library free in between, and their words
/// in the search indexes the same way, then its files once its work has
/// stopped. Stopped (`stop`), it's left as it is, for the next start.
fn erase_unused(app: &AppHandle, job: Sweep, stop: &AtomicBool) -> anyhow::Result<()> {
    let state = app.state::<AppState>();
    let id = job.vod;
    // Added back meanwhile, it's left as it is (`Db::add_vod`).
    let unused = |db: &Db| -> anyhow::Result<bool> {
        Ok(db.vod(id)?.is_some_and(|v| !v.listed) && (job.anyway || db.uses(id)? <= 0))
    };
    let stopped = || stop.load(std::sync::atomic::Ordering::Relaxed);
    crate::job_list::begun(app, crate::job_list::Queue::Erase, id);
    let total = {
        let db = state.db.lock().unwrap();
        if !unused(&db)? {
            return Ok(());
        }
        state.videos.going(&db, id)?;
        db.set_gone(id)?;
        // Its chat may be on its way still, for the edit that used it last.
        state.chat.stop(id);
        db.erase_left(id)?
    };
    let mut done = 0;
    loop {
        let db = state.db.lock().unwrap();
        if !unused(&db)? {
            return Ok(());
        }
        let n = db.delete_some_of(id, ERASE_PART)?;
        #[cfg(test)]
        if n > 0 {
            crate::testkit::in_a_part(app);
        }
        drop(db);
        if n == 0 {
            break;
        }
        done += n;
        // The files are the rest.
        let progress = 0.95 * (done as f64 / total.max(1) as f64).min(1.0);
        crate::job_list::progressed_on(app, crate::job_list::Queue::Erase, id, progress);
        #[cfg(test)]
        crate::testkit::between_parts(app);
        if stopped() {
            return Ok(());
        }
        give_way();
    }
    // While its row is there, by which the next start takes this up if it's
    // stopped; not one that goes `anyway`, whose row says nothing of it once
    // these are erased (`unfinished_erasures`), so that isn't.
    let stops = || !job.anyway && stopped();
    tidy_indexes(&state.db, stops);
    if stops() {
        return Ok(());
    }
    // Its storyboard's ffmpeg lets go of its files first (on Windows a file
    // open elsewhere can't be deleted): it may have been at work on it as
    // it was removed.
    state.storyboards.let_go(id);
    let began = crate::system::now(app);
    loop {
        let db = state.db.lock().unwrap();
        // Added back meanwhile, work begun on it since isn't paused.
        if !unused(&db)? {
            return Ok(());
        }
        let mut erased = false;
        let done = state.worker.control_vod(id, Stop::Pause, |running| {
            // Used again meanwhile (an undo): kept.
            if !running.is_empty() || !unused(&db)? {
                return Ok(());
            }
            erased = true;
            erase_source(app, &db, id, job.kept)
        });
        drop(db);
        if erased {
            trash::empty(&state.paths, id);
        }
        done?;
        if erased {
            return Ok(());
        }
        if !unused(&state.db.lock().unwrap())? {
            return Ok(());
        }
        #[cfg(test)]
        crate::testkit::work_waits(app);
        let waited = crate::system::now(app).duration_since(began);
        if stopped() || waited > WORK_STOPPING {
            // Its work still stopping: the next start erases it
            // (`unused_sources`, or `unfinished_erasures` for one that goes
            // `anyway`; what its work writes as it ends goes meanwhile:
            // `worker::forget_if_erased`).
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// Deletes the video kept for VOD `id`, keeping its transcript. It then
/// plays in its site's player where the app shows one, and elsewhere is
/// downloaded again when played (`pipeline::keeps_video`). Its transcription,
/// running or waiting, is canceled first, as Stop does (`cancel_vod`): its
/// audio may be the video. What edits use of it is kept first
/// (`footage::keep_used`); if it can't be (a full disk), nothing is deleted
/// and the answer is why, for the page to ask what then. With `anyway`, it's
/// deleted without that. One another app was given goes too if the user was
/// `told` of it (`GivenVideos`); else its file stays for that app.
#[tauri::command]
pub(crate) async fn delete_video(
    app: AppHandle,
    state: State<'_, AppState>,
    id: i64,
    anyway: Option<bool>,
    told: Option<GivenVideos>,
) -> CmdResult<Option<String>> {
    let (anyway, told) = (anyway.unwrap_or(false), told.unwrap_or_default());
    let handle = app.clone();
    let kept = tauri::async_runtime::spawn_blocking(move || -> CmdResult<anyhow::Result<()>> {
        let keep = || if anyway { Ok(()) } else { crate::footage::keep_used(&handle, id) };
        if let Err(e) = keep() {
            return Ok(Err(e));
        }
        cancel_and_wait(&handle, id)?;
        // With what an edit was given meanwhile.
        Ok(keep())
    })
    .await
    .map_err(err)??;
    if let Err(e) = kept {
        return Ok(Some(format!("{e:#}")));
    }
    {
        // Transcribing all of it, asked from here, waits till its files are gone.
        let _turn = crate::videos::turn_to_delete(&app, id);
        let remove = |paths: &Paths, id| remove_kept(&state.storyboards, &state.db, paths, id);
        delete_kept_video(&state.db, &state.videos, &state.paths, id, &told, remove)?;
    }
    crate::storyboards::forget_gone(&app, id);
    crate::footage::moved(&app, id);
    emit_vod(&app, &state.db.lock().unwrap(), id)?;
    delete_left(&app, id);
    Ok(None)
}

/// Deletes VOD `id`'s kept video and what's left of downloading it
/// (`remove_media`), once its storyboard's ffmpeg has let go of them: a file
/// another process has open can't be deleted on Windows, and would stay till
/// the next start. Called with the record forgotten already (no job starts on
/// the file again) and the library let go of.
pub(crate) fn remove_kept(storyboards: &crate::storyboards::Storyboards, db: &Library, paths: &Paths, id: i64) {
    storyboards.let_go(id);
    remove_media(db, paths, id);
}

/// `pipeline::remove_left`, the library let go of while the files are
/// deleted (a big video can take a moment). What can't be deleted now is at
/// the next start (`pipeline::finish_media`).
pub(crate) fn remove_media(db: &Library, paths: &Paths, id: i64) {
    #[cfg(test)]
    crate::testkit::deletes_video(paths);
    let removed = (|| -> anyhow::Result<()> {
        let (own, left, names_gone) = {
            let db = db.lock().unwrap();
            let mut own = Vec::new();
            for file in pipeline::left_media(&db, paths, id)? {
                // Its names first (`given`), which takes no time however big it is.
                if given::let_go(&db, paths, id, &file)? {
                    own.push(file);
                }
            }
            (own, db.video_left(id)?, given::let_go_left(&db, paths, id)?)
        };
        for file in own {
            let _ = std::fs::remove_file(file);
        }
        let db = db.lock().unwrap();
        // Unless a download began meanwhile, which has recorded its own; or a
        // name of a video deleted by hand can't go yet (`given::let_go_lost`).
        if names_gone && db.video_left(id)? == left {
            pipeline::release_media(&db, paths, id)?;
        }
        Ok(())
    })();
    if let Err(e) = removed {
        eprintln!("VOD {id}: deleting its video: {e:#}");
    }
}

/// How often a deleted video that's still here is tried again, and how long
/// after each (`delete_left`): ten seconds in all.
const TRIES: u32 = 40;
const TRY_AFTER: Duration = Duration::from_millis(250);

/// Deletes VOD `id`'s deleted video if it's still here, once it can be: on
/// Windows one open in the player can't, and the page closes that as it's
/// told the video is gone, so this is called after that. Tried for a while,
/// beside what called it; what's still here then goes at the next start
/// (`pipeline::finish_media`).
pub(crate) fn delete_left(app: &AppHandle, id: i64) {
    // (Downloading again, its files are that download's. Quitting, it's left
    // for the next start.)
    fn is_left(state: &AppState, id: i64) -> bool {
        let db = state.db.lock().unwrap();
        !db.writes_stopped() && matches!(db.video_left(id), Ok(Some(VideoLeft::Deleting(_))))
    }
    if !is_left(&app.state::<AppState>(), id) {
        return;
    }
    let handle = app.clone();
    let thread = std::thread::spawn(move || {
        crate::library::own_work();
        let state = handle.state::<AppState>();
        for _ in 0..TRIES {
            std::thread::sleep(TRY_AFTER);
            let _turn = crate::videos::turn_to_delete(&handle, id);
            let _files = state.videos.files();
            if !is_left(&state, id) {
                return;
            }
            remove_media(&state.db, &state.paths, id);
        }
    });
    // A test's app waits for it before it ends.
    #[cfg(test)]
    crate::testkit::started(app, thread);
    #[cfg(not(test))]
    drop(thread);
}

/// `delete_video`'s work: `remove` deletes the files (`remove_kept`).
pub(crate) fn delete_kept_video(
    db: &Library,
    videos: &crate::videos::Videos,
    paths: &Paths,
    id: i64,
    told: &GivenVideos,
    remove: impl FnOnce(&Paths, i64),
) -> CmdResult<()> {
    // Through to the files' deletion: a download recorded meanwhile, or one
    // a "Keep video" begins meanwhile, waits for it (`Videos::files`).
    let _files = videos.files();
    let had = {
        let db = db.lock().unwrap();
        let vod = db.vod(id).map_err(err)?.ok_or("That VOD is gone.")?;
        if busy(vod.status) {
            return Err("Its video is still in use: wait until it's transcribed.".into());
        }
        forget_video(&db, videos, id, told).map_err(err)?;
        vod.media
    };
    // Forgotten first, so nothing starts on it; deleted with the library let
    // go (a big video can take a moment). Only with a video kept (`had`):
    // Delete video is offered only then, and a paused download's parts are
    // Delete all's to clear. A download that recorded it has written all it
    // will; a "Keep video" queued meanwhile begins after.
    if had {
        remove(paths, id);
    }
    Ok(())
}

/// Whether a VOD is being transcribed, or waiting to be: its kept video may be in use.
pub(crate) fn busy(status: Status) -> bool {
    matches!(status, Status::Downloading | Status::Transcribing | Status::Ready | Status::Queued)
}

/// Forgets VOD `id`'s kept video (its audio, when that's the video, is
/// known from it and so goes with it); the caller deletes the files
/// (`pipeline::remove_media`), once it has let the library go. One another
/// app was given is among them if the user was `told` of it
/// (`Videos::told_of`), but one a drag is handing out now is that app's from
/// here (`Videos::going`). Both at once: a video still kept mustn't read as
/// one no app was given, or the next question wouldn't say it was.
pub(crate) fn forget_video(db: &Db, videos: &crate::videos::Videos, id: i64, told: &GivenVideos) -> anyhow::Result<()> {
    db.atomically(|db| {
        if !videos.going(db, id)? && videos.told_of(id, told) {
            db.take_back_video(id)?;
        }
        db.set_media_path(id, None)
    })
}

/// Puts VOD `id`'s requests in one of `which` (paused, failed) back in their
/// queues, at whichever stage each needs next, at the back of the line, as
/// anything asked for now (decided for 0.7.4: Resume and Retry go to the
/// back, as a clip's Retry does). With no request at all and some of it
/// not transcribed, asks for each part that isn't.
pub(crate) fn requeue(db: &Db, id: i64, which: &[Status]) -> anyhow::Result<()> {
    let requests = db.requests(id)?;
    if requests.is_empty() {
        let Some(vod) = db.vod(id)? else { return Ok(()) };
        for (start, end) in stretches::gaps(&db.stretches(id)?, vod.info.duration) {
            db.request(id, start, end)?;
        }
        return Ok(());
    }
    for stretch in requests.into_iter().filter(|s| which.contains(&s.status)) {
        requeue_request(db, &stretch)?;
    }
    Ok(())
}

/// The VOD's requests the graphics card didn't take (`Stretch::refused`) go
/// on with the processor, whose model downloads if it isn't here. These
/// alone: what Settings has stays, so the next begins on the card again.
#[tauri::command]
pub(crate) async fn use_processor(app: AppHandle, state: State<'_, AppState>, id: i64) -> CmdResult<()> {
    let db = state.db.lock().unwrap();
    let refused: Vec<Stretch> = db.requests(id).map_err(err)?.into_iter().filter(|s| s.refused().is_some()).collect();
    if refused.is_empty() {
        return Ok(());
    }
    // Before they wait for it.
    speech_model::download_asked(&app);
    for request in refused.iter().filter(|s| s.status == Status::Paused) {
        requeue_as(&db, request, request.refused()).map_err(err)?;
    }
    emit_vod(&app, &db, id)?;
    state.worker.asked();
    Ok(())
}

/// Puts request `stretch`, paused or failed, back in the queue of the stage
/// it needs next (`requeue`): the transcriber's if its audio is here, so it
/// goes on with no site to ask. The graphics card, if it's chosen, is tried
/// again.
fn requeue_request(db: &Db, stretch: &Stretch) -> anyhow::Result<()> {
    requeue_as(db, stretch, None)
}

/// `requeue_request`, for the processor to do if the card `refused` it. Its
/// audio gone, it's downloaded first, and the card is asked again.
fn requeue_as(db: &Db, stretch: &Stretch, refused: Option<&str>) -> anyhow::Result<()> {
    // The VOD's whole audio serves any request of it.
    let whole = db.audio_path(stretch.vod_id)?.is_some_and(|p| Path::new(&p).is_file());
    let downloaded = whole || stretch.audio.as_ref().is_some_and(|p| Path::new(p).is_file());
    let progress = if stretch.status == Status::Paused { stretch.progress } else { 0.0 };
    let status = if downloaded { Status::Ready } else { Status::Queued };
    db.requeue_request(stretch.id, status, progress, refused.filter(|_| downloaded))
}

#[tauri::command]
pub(crate) async fn retry_vod(app: AppHandle, state: State<'_, AppState>, id: i64) -> CmdResult<()> {
    let db = state.db.lock().unwrap();
    speech_model::ask(&app)?;
    requeue(&db, id, &[Status::Paused, Status::Error]).map_err(err)?;
    emit_vod(&app, &db, id)?;
    state.worker.asked();
    Ok(())
}

/// Transcribes a finished VOD again, e.g. with a better model: a request for
/// all of it, whose lines replace the old ones as they come (a failed
/// request it replaces goes; an edit's failed one of another part stays).
/// With `outdated`, only the parts transcribed by a model this version no
/// longer uses, each a request.
#[tauri::command]
pub(crate) async fn retranscribe_vod(
    app: AppHandle,
    state: State<'_, AppState>,
    id: i64,
    outdated: Option<bool>,
) -> CmdResult<()> {
    let db = state.db.lock().unwrap();
    match db.vod(id).map_err(err)? {
        Some(vod) if matches!(vod.status, Status::Done | Status::Error | Status::None) => {}
        _ => return Err("Only finished VODs can be transcribed again.".into()),
    }
    speech_model::ask(&app)?;
    db.atomically(|db| {
        let again = if outdated == Some(true) { db.outdated_ranges(id)? } else { vec![(0.0, None)] };
        let replaces = |s: &Stretch| {
            again.iter().any(|&(a, b)| a <= s.start && b.is_none_or(|b| s.end.is_some_and(|end| end <= b)))
        };
        for failed in db.requests(id)?.into_iter().filter(|s| s.status == Status::Error) {
            if failed.asked_by.is_none() || replaces(&failed) {
                db.delete_stretch(failed.id)?;
            }
        }
        db.set_note(id, None)?;
        for (start, end) in again {
            db.request(id, start, end)?;
        }
        anyhow::Ok(())
    })
    .map_err(err)?;
    emit_vod(&app, &db, id)?;
    state.worker.asked();
    Ok(())
}

/// Stops a VOD's requests, keeping their partial downloads and transcripts.
#[tauri::command]
pub(crate) async fn pause_vod(app: AppHandle, state: State<'_, AppState>, id: i64) -> CmdResult<()> {
    // The library's lock before the queue's (`Worker::control`).
    pause_requests(&app, &state.db.lock().unwrap(), id)
}

/// `pause_vod`'s work, the library's lock taken already (`db`). A running
/// job is paused by its stage once its process has stopped.
pub(crate) fn pause_requests(app: &AppHandle, db: &Db, id: i64) -> CmdResult<()> {
    app.state::<AppState>()
        .worker
        .control_vod(id, Stop::Pause, |running| {
            for stretch in db.requests(id)? {
                if !running.contains(&stretch.id) && matches!(stretch.status, Status::Queued | Status::Ready) {
                    db.set_stretch_status(stretch.id, Status::Paused, stretch.progress, stretch.refused())?;
                }
            }
            Ok(())
        })
        .map_err(err)?;
    emit_vod(app, db, id)
}

#[tauri::command]
pub(crate) async fn resume_vod(app: AppHandle, state: State<'_, AppState>, id: i64) -> CmdResult<()> {
    let db = state.db.lock().unwrap();
    if db.requests(id).map_err(err)?.iter().any(|s| s.status == Status::Paused) {
        speech_model::ask(&app)?;
        requeue(&db, id, &[Status::Paused]).map_err(err)?;
        emit_vod(&app, &db, id)?;
        state.worker.asked();
    }
    Ok(())
}

/// Ends a VOD's requests, keeping the lines they wrote (`worker::cancel`);
/// Retry then asks for the rest. All of them, as its row shows them, an
/// edit's too; so do Pause, Resume and Retry.
#[tauri::command]
pub(crate) async fn cancel_vod(app: AppHandle, state: State<'_, AppState>, id: i64) -> CmdResult<()> {
    cancel_requests(&state, id, |_| true).map_err(err)?;
    emit_vod(&app, &state.db.lock().unwrap(), id)
}

/// `cancel_vod`'s work, on the requests `which` picks: the running ones are
/// told to stop (their stage ends them), the rest ended now. One it doesn't
/// pick goes on, running or not. Returns whether one picked was running.
fn cancel_requests(state: &AppState, id: i64, which: impl Fn(&Stretch) -> bool) -> anyhow::Result<bool> {
    // The library's lock before the queue's (`Worker::control`).
    cancel_requests_in(state, &state.db.lock().unwrap(), id, which)
}

/// `cancel_requests`, the library's lock taken already (`db`).
fn cancel_requests_in(state: &AppState, db: &Db, id: i64, which: impl Fn(&Stretch) -> bool) -> anyhow::Result<bool> {
    let spared: Vec<i64> = db.requests(id)?.into_iter().filter(|s| !which(s)).map(|s| s.id).collect();
    state.worker.control_vod_but(id, Stop::Cancel, &spared, |running| {
        for stretch in db.requests(id)?.into_iter().filter(|s| !running.contains(&s.id) && which(s)) {
            worker::cancel(db, &state.paths, stretch.id)?;
        }
        Ok(())
    })
}

/// Ends request `id` alone, keeping the lines it wrote, as `cancel_requests` does.
fn cancel_request(state: &AppState, db: &Db, id: i64) -> anyhow::Result<bool> {
    // The library's lock (`db`) before the queue's (`Worker::control`).
    state.worker.control(id, Stop::Cancel, || worker::cancel(db, &state.paths, id))
}

/// Ends the requests asked from listed clip `entry` (an edit, as it's
/// deleted or its job canceled; a VOD's own clip), of whichever VODs, that
/// `which` picks, keeping the lines they wrote. One that can't be is said, and passed over: once
/// the entry is gone no stage takes it, and the next start ends it
/// (`end_unlisted_requests`).
pub(crate) fn cancel_asked_by(app: &AppHandle, db: &Db, entry: i64, which: impl Fn(&Stretch) -> bool) {
    let state = app.state::<AppState>();
    let requests = db.requests_asked_by(entry).unwrap_or_else(|e| {
        eprintln!("the requests asked from clip {entry}: {e:#}");
        Vec::new()
    });
    for request in requests.into_iter().filter(which) {
        let ended = cancel_request(&state, db, request.id).map_err(err);
        if let Err(e) = ended.and_then(|_| emit_vod(app, db, request.vod_id)) {
            eprintln!("request {} asked from clip {entry}: {e}", request.id);
        }
    }
}

/// Cancels VOD `id`'s transcription, running or waiting (a paused or failed
/// request stays as it is), and waits till none of it is running, so
/// nothing reads its files once this returns.
pub(crate) fn cancel_and_wait(app: &AppHandle, id: i64) -> CmdResult<()> {
    cancel_and_wait_while(app, id, |_| Ok(true)).map(|_| ())
}

/// `cancel_and_wait` for as long as `wanted` holds, asked under the
/// library's lock before each look: whether it still did once nothing was
/// running. Once it doesn't, what's running is left as it is.
fn cancel_and_wait_while(app: &AppHandle, id: i64, wanted: impl Fn(&Db) -> anyhow::Result<bool>) -> CmdResult<bool> {
    let state = app.state::<AppState>();
    let began = crate::system::now(app);
    loop {
        {
            let db = state.db.lock().unwrap();
            if !wanted(&db).map_err(err)? {
                return Ok(false);
            }
            if !cancel_requests_in(&state, &db, id, |s| busy(s.status)).map_err(err)? {
                return Ok(true);
            }
        }
        #[cfg(test)]
        crate::testkit::work_waits(app);
        if crate::system::now(app).duration_since(began) > WORK_STOPPING {
            return Err("Its transcription is still stopping. Try again in a moment.".into());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Ends request `id` alone (the transcript's Stop), keeping the lines it
/// wrote, as `cancel_vod` does for all of a VOD's.
#[tauri::command]
pub(crate) async fn cancel_stretch(app: AppHandle, state: State<'_, AppState>, id: i64) -> CmdResult<()> {
    // The library's lock before the queue's (`Worker::control`).
    let db = state.db.lock().unwrap();
    let Some(vod_id) = db.stretch(id).map_err(err)?.map(|s| s.vod_id) else { return Ok(()) };
    cancel_request(&state, &db, id).map_err(err)?;
    emit_vod(&app, &db, vod_id)
}

/// Asks for `start`..`end` seconds of VOD `vod_id` (`end` None: to its end)
/// to be transcribed, after the requests already made. Its lines replace
/// those there as they come.
#[tauri::command]
pub(crate) async fn transcribe_stretch(
    app: AppHandle,
    state: State<'_, AppState>,
    vod_id: i64,
    start: f64,
    end: Option<f64>,
) -> CmdResult<Stretch> {
    let db = state.db.lock().unwrap();
    let vod = db.vod(vod_id).map_err(err)?.filter(|v| v.listed).ok_or("That VOD is gone.")?;
    check_stretch(vod.info.duration, start, end)?;
    speech_model::ask(&app)?;
    let stretch = db.request(vod_id, start, end).map_err(err)?;
    emit_vod(&app, &db, vod_id)?;
    state.worker.asked();
    Ok(stretch)
}

/// Asks, from edit `id` (or a clip open in the editor), for what it plays to
/// be transcribed where it isn't yet nor asked for, by whoever
/// (`Db::request_for_clip`): all of it, or with `vod_id`, `start` and `end`
/// (the VOD's seconds), what it plays of that stretch. Only what the pieces
/// play is asked for, not the VOD around it. Its own requests there that
/// were paused or failed go on again. The requests are the edit's: they end
/// when it's deleted, and go on when their VOD is taken out of the list.
#[tauri::command]
pub(crate) async fn transcribe_edit(
    app: AppHandle,
    state: State<'_, AppState>,
    id: i64,
    vod_id: Option<i64>,
    start: Option<f64>,
    end: Option<f64>,
) -> CmdResult<()> {
    let within = match (vod_id, start, end) {
        (Some(vod), Some(start), Some(end)) => {
            check_stretch(None, start, Some(end))?;
            Some((vod, start, end))
        }
        _ => None,
    };
    let db = state.db.lock().unwrap();
    let pieces = crate::edits::pieces(&app, &db, id).map_err(err)?;
    let plays =
        pieces.iter().filter(|p| !p.hole).flat_map(|p| p.spans().into_iter().map(move |(a, b)| (p.vod_id, a, b)));
    let ranges: Vec<(i64, f64, f64)> = match within {
        Some((vod, start, end)) => {
            plays.filter(|p| p.0 == vod).map(|(vod, a, b)| (vod, a.max(start), b.min(end))).collect()
        }
        None => plays.collect(),
    };
    speech_model::ask(&app)?;
    let asked = db.request_for_clip(id, &ranges).map_err(err)?;
    for request in &asked.stopped {
        requeue_request(&db, request).map_err(err)?;
    }
    let vods: HashSet<i64> = asked.made.iter().chain(&asked.stopped).map(|s| s.vod_id).collect();
    for vod in vods {
        emit_vod(&app, &db, vod)?;
    }
    state.worker.asked();
    Ok(())
}

/// What of one of an edit's VODs is transcribed and asked for (`edit_stretches`).
#[derive(Serialize)]
pub(crate) struct EditStretches {
    vod_id: i64,
    /// In time order.
    stretches: Vec<Stretch>,
    /// The ids of the requests among them asked from this edit (or, for a
    /// clip open in the editor, from the entry whose clip bar it's on): the
    /// edit's to stop.
    mine: Vec<i64>,
}

/// The stretches of the VODs edit `id` (or a clip open in the editor) plays,
/// transcribed and asked for, whoever asked; none of a VOD that's gone,
/// which can't be transcribed.
#[tauri::command]
pub(crate) async fn edit_stretches(app: AppHandle, id: i64) -> CmdResult<Vec<EditStretches>> {
    crate::with_reads(app, move |db| {
        let mut out: Vec<EditStretches> = Vec::new();
        for piece in db.edit_pieces(id)? {
            let vod_id = piece.vod_id;
            if out.iter().any(|v| v.vod_id == vod_id) || db.is_gone(vod_id)? {
                continue;
            }
            let asker = db.asker(id, vod_id)?;
            let stretches = db.stretches(vod_id)?;
            let mine = stretches.iter().filter(|s| s.status != Status::Done && s.asked_by == asker);
            let mine = mine.map(|s| s.id).collect();
            out.push(EditStretches { vod_id, stretches, mine });
        }
        Ok(out)
    })
    .await
}

/// Why `start`..`end` (None: to the end) of a VOD `duration` long can't be
/// transcribed, if it can't.
fn check_stretch(duration: Option<f64>, start: f64, end: Option<f64>) -> Result<(), &'static str> {
    if !start.is_finite() || start < 0.0 || end.is_some_and(|end| !end.is_finite() || end <= start) {
        return Err("That stretch is empty.");
    }
    // A length of 0 (as a site or ffmpeg may give one it doesn't know) isn't one.
    if duration.is_some_and(|d| d > 0.0 && start >= d) {
        return Err("That stretch is past the end of the VOD.");
    }
    Ok(())
}

/// VOD `vod_id`'s stretches, transcribed and asked for, in time order.
#[tauri::command]
pub(crate) async fn transcript_stretches(app: AppHandle, vod_id: i64) -> CmdResult<Vec<Stretch>> {
    crate::with_reads(app, move |db| db.stretches(vod_id)).await
}

#[derive(Serialize)]
pub(crate) struct SearchResponse {
    hits: Vec<SearchHit>,
    truncated: bool,
    more: bool,
    stopped: bool,
    /// What the typed text set: its grouping, filters, or what's wrong with it.
    query: QueryInfo,
}

/// What a search typed into the box answers when a newer one typed has
/// come: the page asks again if it was its newest (two sent close together
/// can arrive the other way round).
const OVERTAKEN: &str = "overtaken by a newer search";

/// Searches the library, on search's own connection (`Searcher`): `typed`
/// (the search box's, one per pause in the typing) gives way to the next
/// one typed, which the page wants instead. `exact`: only the matches as
/// typed, for the page to show while it asks for the rest (`more`).
#[tauri::command]
pub(crate) async fn search(
    app: AppHandle,
    query: String,
    filter: SearchFilter,
    typed: Option<bool>,
    exact: Option<bool>,
) -> CmdResult<SearchResponse> {
    let found = tauri::async_runtime::spawn_blocking(move || {
        app.state::<AppState>().searches.run(typed == Some(true), |db| match exact {
            Some(true) => db.search_exact(&query, &filter, 500),
            _ => db.search(&query, &filter, 500),
        })
    })
    .await
    .map_err(err)?
    .map_err(err)?;
    let r = found.ok_or(OVERTAKEN)?;
    Ok(SearchResponse { hits: r.hits, truncated: r.truncated, more: r.more, stopped: r.stopped, query: r.query })
}

/// Names `from:` could mean, for the box to suggest as they're typed.
#[tauri::command]
pub(crate) async fn author_suggestions(
    app: AppHandle,
    prefix: String,
    vod_id: Option<i64>,
) -> CmdResult<Vec<AuthorSuggestion>> {
    crate::with_reads(app, move |db| db.author_suggestions(&prefix, vod_id)).await
}

#[derive(Serialize)]
pub(crate) struct Line {
    pub(crate) start: f64,
    pub(crate) end: f64,
    pub(crate) text: String,
    /// Who says it, when an import named them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) speaker: Option<String>,
}

/// VOD `vod_id`'s lines: all of them, or with `from`, those starting from it
/// to before `to` (None: on to the end), the range of a stretch being
/// transcribed, whose lines replace those there.
#[tauri::command]
pub(crate) async fn transcript(
    app: AppHandle,
    vod_id: i64,
    from: Option<f64>,
    to: Option<f64>,
) -> CmdResult<Vec<Line>> {
    let lines = crate::with_reads(app, move |db| match from {
        Some(from) => db.lines_between(vod_id, from, to),
        None => db.lines(vod_id),
    })
    .await?;
    Ok(lines.into_iter().map(|l| Line { start: l.start, end: l.end, text: l.text, speaker: l.speaker }).collect())
}

/// VOD `vod_id`'s captions, for the player of a file played here. With `all`
/// false (captions are off), its first line's alone: whether it has any.
#[tauri::command]
pub(crate) async fn captions(
    app: AppHandle,
    vod_id: i64,
    all: Option<bool>,
) -> CmdResult<Vec<vodscribe_core::transcript::Cue>> {
    let most = (all == Some(false)).then_some(1);
    crate::with_reads(app, move |db| Ok(vodscribe_core::transcript::cues(&db.first_segments(vod_id, most)?))).await
}

/// A URL that plays Twitch clip `slug`'s video (see `vodscribe_core::twitch`).
#[tauri::command]
pub(crate) async fn twitch_clip_video(slug: String) -> CmdResult<String> {
    if !vodscribe_core::twitch::is_clip(&slug) {
        return Err("not a Twitch clip".into());
    }
    tauri::async_runtime::spawn_blocking(move || vodscribe_core::twitch::clip_video(&slug))
        .await
        .map_err(err)?
        .map_err(err)
}

/// Playable quality levels for a Kick VOD or clip; Kick has no embeddable VOD player.
#[tauri::command]
pub(crate) async fn kick_stream(url: String) -> CmdResult<Vec<vodscribe_core::kick::Variant>> {
    tauri::async_runtime::spawn_blocking(move || vodscribe_core::kick::variants(&url)).await.map_err(err)?.map_err(err)
}

#[cfg(test)]
mod tests;
