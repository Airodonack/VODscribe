//! Chat replays: fetched one VOD at a time in the background, when a VOD is
//! added, and at startup for VODs that don't have theirs yet (or whose fetch
//! failed). Separate from the download and transcription queue: chat doesn't
//! need the audio, and a slow chat shouldn't hold up a transcript.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

use serde::Serialize;
use tauri::{Manager, State};
use vodscribe_core::db::{ChatLine, ChatStatus, ChatWindow, Db, LibraryChat, Vod};
use vodscribe_core::layers::{self, Timeline};
use vodscribe_core::word_emotes::{self, WordEmote};
use vodscribe_core::{chat, emotes, tools};

use crate::AppHandle;
use crate::{AppState, CmdResult, emit_vod, err};

pub(crate) struct ChatQueue {
    tx: Mutex<Sender<i64>>,
    /// The VOD being fetched, and the flag that stops it.
    current: Mutex<Option<(i64, Arc<AtomicBool>)>>,
}

impl ChatQueue {
    /// The queue, and the receiving end for `run`.
    pub(crate) fn new() -> (Self, Receiver<i64>) {
        let (tx, rx) = channel();
        (ChatQueue { tx: Mutex::new(tx), current: Mutex::new(None) }, rx)
    }

    /// Fetches VOD `id`'s chat, unless it has been already.
    pub(crate) fn push(&self, id: i64) {
        let _ = self.tx.lock().unwrap().send(id);
    }

    /// Stops fetching VOD `id`'s chat, if that's under way. For a VOD being
    /// removed, said with the library held: the fetch looks and begins under
    /// it.
    pub(crate) fn stop(&self, id: i64) {
        if let Some((current, flag)) = &*self.current.lock().unwrap()
            && *current == id
        {
            flag.store(true, Ordering::Relaxed);
        }
    }
}

/// Fetches the chat of every VOD that needs it, then of each VOD pushed.
pub(crate) fn run(app: AppHandle, rx: Receiver<i64>) {
    crate::library::own_work();
    let pending = app.state::<AppState>().db.lock().unwrap().chat_pending().unwrap_or_else(|e| {
        eprintln!("chats left to fetch: {e:#}");
        Vec::new()
    });
    for id in pending.into_iter().chain(rx) {
        fetch(&app, id);
    }
}

/// Whether anything shows `vod`'s chat: the library's list has it, or a
/// clip or an edit still uses it, shown with it. One removed while it waited
/// its turn here that nothing uses, or that went with its video, is being
/// erased. `Db::chat_pending` has the same VODs at a start, but for those out
/// of the list whose chat failed.
fn shows_chat(db: &Db, vod: &Vod) -> bool {
    vod.listed || (db.uses(vod.id).unwrap_or(0) > 0 && !db.is_gone(vod.id).unwrap_or(true))
}

fn fetch(app: &AppHandle, id: i64) {
    let state = app.state::<AppState>();
    let flag = Arc::new(AtomicBool::new(false));
    // One hold of the library for the looks and the fetch being known: a
    // removal comes before them, or finds the fetch to stop.
    let vod = {
        let db = state.db.lock().unwrap();
        let Ok(Some(vod)) = db.vod(id) else { return };
        if matches!(vod.chat, ChatStatus::Done | ChatStatus::None) || !shows_chat(&db, &vod) {
            return;
        }
        *state.chat.current.lock().unwrap() = Some((id, flag.clone()));
        vod
    };
    let yt_dlp = tools::find_yt_dlp(&state.paths.bin());
    let mut shown = -1;
    // Saved a batch at a time, so the view can show chat as it arrives
    // (`chat-saved`) and an interrupted fetch carries on where it got to.
    let mut store = LibraryChat {
        db: state.db.shared(),
        vod_id: id,
        stopped: flag.clone(),
        on_save: Box::new(|| {
            crate::page::emit(app, "chat-saved", id);
        }),
        starts: Vec::new(),
    };
    let mut on_progress = |f: f64| {
        let percent = (f * 100.0) as i32;
        if percent != shown {
            shown = percent;
            crate::page::emit(app, "chat-progress", (id, f));
        }
    };
    // The tests' builds can fetch a chat the tests left, without the network (`e2e::chat`).
    #[cfg(feature = "e2e")]
    let offline = crate::e2e::chat(&state.paths.root, &vod.info, &mut store, &flag, &mut on_progress);
    #[cfg(not(feature = "e2e"))]
    let offline = None;
    let result = match offline {
        Some(result) => result,
        None => {
            chat::fetch(&vod.info, yt_dlp.as_ref(), &state.paths.temp_chat(id), &mut store, &flag, &mut on_progress)
        }
    };
    let started = chat::vod_start(&store.starts);
    drop(store);
    let canceled = result.as_ref().is_err_and(vodscribe_core::is_canceled);
    if let Err(e) = &result
        && !canceled
    {
        eprintln!("chat for VOD {id}: {e:#}");
    }
    // The fetch is the queue's till its end is written, for a stop to find.
    crate::jobs::till_taken(app, &format!("how the chat fetch of VOD {id} ended"), |db| {
        // Another chat may have become the VOD's meanwhile (an import's), or the
        // VOD been removed (added back since, it awaits another fetch), or
        // deleted: then how this fetch ended says nothing of it.
        let ended = !canceled && !flag.load(Ordering::Relaxed) && db.awaits_chat(id).unwrap_or(true);
        if ended {
            // A failure keeps what was saved, and where it got to, for the next try.
            match &result {
                // A chat that says when the VOD started says it best (`db::MIGRATE_V33`).
                Ok(true) => {
                    started.map_or(Ok(()), |secs| db.set_chat_start(id, secs)).and_then(|()| db.finish_chat(id))?
                }
                Ok(false) => db.set_chat_status(id, ChatStatus::None, None)?,
                Err(e) => db.set_chat_status(id, ChatStatus::Failed, Some(&format!("{e:#}")))?,
            }
        }
        // With the library held: a stop comes before this look, or finds no fetch.
        *state.chat.current.lock().unwrap() = None;
        if ended {
            let _ = emit_vod(app, db, id);
        }
        Ok(())
    });
}

// The transcript view asks for the chat it shows, not all of it: a busy VOD's
// is a hundred thousand messages and more. Each reads on the library's
// read-only connection, on a blocking thread (`with_reads`).

/// What the minimap and header need of VOD `vod_id`'s chat.
#[derive(Serialize)]
pub(crate) struct ChatOverview {
    count: u32,
    /// Messages in each of `bins` equal stretches of `duration`.
    histogram: Vec<u32>,
    /// The subs, gifts and tips; not while a fetch is refreshing the rest
    /// (`events: false`), since a busy chat's are a megabyte and more.
    events: Option<Vec<ChatLine>>,
}

#[tauri::command]
pub(crate) async fn chat_overview(
    app: AppHandle,
    vod_id: i64,
    duration: f64,
    bins: usize,
    events: Option<bool>,
) -> CmdResult<ChatOverview> {
    crate::with_reads(app, move |db| {
        Ok(ChatOverview {
            count: db.chat_count(vod_id)?,
            histogram: db.chat_histogram(vod_id, duration, bins.min(10_000))?,
            events: if events.unwrap_or(true) { Some(db.chat_events(vod_id)?) } else { None },
        })
    })
    .await
}

/// For each stretch (from, to: seconds), its first `cap` messages and how many it has.
#[tauri::command]
pub(crate) async fn chat_windows(
    app: AppHandle,
    vod_id: i64,
    ranges: Vec<(f64, f64)>,
    cap: usize,
) -> CmdResult<Vec<ChatWindow>> {
    crate::with_reads(app, move |db| db.chat_windows(vod_id, &ranges, cap)).await
}

/// Edit `id`'s chat as a whole, on its timeline: how many messages play in
/// it, how busy each of `bins` stretches of its `duration` is, and with
/// `events` its subs, gifts and tips.
#[tauri::command]
pub(crate) async fn edit_chat_overview(
    app: AppHandle,
    id: i64,
    duration: f64,
    bins: usize,
    events: Option<bool>,
) -> CmdResult<ChatOverview> {
    crate::with_reads(app, move |db| {
        let (count, histogram) = db.edit_chat_histogram(id, duration, bins.min(10_000))?;
        let events = if events.unwrap_or(true) { Some(db.edit_chat_events(id)?) } else { None };
        Ok(ChatOverview { count, histogram, events })
    })
    .await
}

/// For each stretch of edit `id`'s timeline (from, to: seconds), its first
/// `cap` messages and how many it has.
#[tauri::command]
pub(crate) async fn edit_chat_windows(
    app: AppHandle,
    id: i64,
    ranges: Vec<(f64, f64)>,
    cap: usize,
) -> CmdResult<Vec<ChatWindow>> {
    crate::with_reads(app, move |db| db.edit_chat_windows(id, &ranges, cap)).await
}

/// The emotes in VOD `vod_id`'s chat, as (name, image URL).
#[tauri::command]
pub(crate) async fn chat_emotes(app: AppHandle, vod_id: i64) -> CmdResult<Vec<(String, String)>> {
    crate::with_reads(app, move |db| db.chat_emotes(vod_id)).await
}

/// The emotes VOD `vod_id`'s chat writes as words (see `word_emotes`), from
/// `providers` (ids, in priority order): the ones turned on in settings, which
/// the view sends rather than this reading them, since a change it has just
/// made may not be saved yet. None when that's empty.
#[tauri::command]
pub(crate) async fn chat_word_emotes(app: AppHandle, vod_id: i64, providers: Vec<String>) -> CmdResult<Vec<WordEmote>> {
    if providers.is_empty() {
        return Ok(Vec::new());
    }
    let Some(vod) = crate::with_reads(app.clone(), move |db| db.vod(vod_id)).await? else { return Ok(Vec::new()) };
    let dir = app.state::<AppState>().paths.cache_word_emotes();
    tauri::async_runtime::spawn_blocking(move || {
        let ids: Vec<&str> = providers.iter().map(String::as_str).collect();
        word_emotes::for_vod(&vod.info, &dir, &ids)
    })
    .await
    .map_err(err)?
    .map_err(err)
}

/// Fetches VOD `id`'s chat again, after a failure.
#[tauri::command]
pub(crate) async fn retry_chat(app: AppHandle, state: State<'_, AppState>, id: i64) -> CmdResult<()> {
    let db = state.db.lock().unwrap();
    db.set_chat_status(id, ChatStatus::Pending, None).map_err(err)?;
    state.chat.push(id);
    emit_vod(&app, &db, id)
}

/// An emote's image, by its URL on the emote provider's CDN (see `emotes`).
#[tauri::command]
pub(crate) async fn emote(state: State<'_, AppState>, url: String) -> CmdResult<tauri::ipc::Response> {
    let dir = state.paths.emotes();
    let (bytes, _) =
        tauri::async_runtime::spawn_blocking(move || emotes::get(&url, &dir)).await.map_err(err)?.map_err(err)?;
    Ok(tauri::ipc::Response::new(bytes))
}

/// The timeline's layers and event toggles (see `layers`), or the starting ones.
/// An error if they can't be read just now: the page then saves nothing over
/// them, and asks again (layers.svelte.ts `load`).
#[tauri::command]
pub(crate) async fn get_timeline(state: State<'_, AppState>) -> CmdResult<Timeline> {
    layers::load(&state.paths.layers()).map_err(err)
}

/// The name of the layers' file set aside since this was last asked, as it
/// couldn't be read (`layers::load`), for the page to say so once.
#[tauri::command]
pub(crate) async fn layers_set_aside(state: State<'_, AppState>) -> CmdResult<Option<String>> {
    let aside = layers::taken_aside(&state.paths.layers());
    Ok(aside.and_then(|aside| aside.file_name().map(|n| n.to_string_lossy().into_owned())))
}

#[tauri::command]
pub(crate) async fn set_timeline(state: State<'_, AppState>, timeline: Timeline) -> CmdResult<()> {
    layers::save(&state.paths.layers(), &timeline).map_err(err)
}

/// For each list of terms, the ids and times of VOD `vod_id`'s chat messages that contain any of them.
#[tauri::command]
pub(crate) async fn chat_matches(
    app: AppHandle,
    vod_id: i64,
    terms: Vec<Vec<String>>,
) -> CmdResult<Vec<Vec<(i64, f64)>>> {
    crate::with_reads(app, move |db| terms.iter().map(|t| db.chat_matches(vod_id, t)).collect()).await
}

#[cfg(test)]
mod tests;
