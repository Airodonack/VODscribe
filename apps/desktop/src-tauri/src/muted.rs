//! What Twitch has muted of a VOD (`twitch::muted`): silence in its player
//! and in what's downloaded of it since, so the timeline marks it. Twitch
//! mutes some time after a broadcast, so it's asked when a VOD is added,
//! again as its video or sound is downloaded, on Refresh details, and the first
//! time it plays in Twitch's player each time the app is open (`muted_asked`).

use std::sync::atomic::AtomicBool;

use tauri::Manager;
use vodscribe_core::db::Vod;
use vodscribe_core::twitch;

use crate::{AppHandle, AppState, CmdResult, err};

/// Asks Twitch what it has muted of `vod`, on a thread of its own so
/// nothing waits for it, and tells the page if that's news. Nothing for a
/// VOD that isn't Twitch's, or a clip. A failure to ask is kept quiet: what
/// was known stays.
pub(crate) fn look_up(app: &AppHandle, vod: &Vod) {
    if vod.info.platform != "twitch" || twitch::is_clip(&vod.info.platform_id) {
        return;
    }
    let (handle, id, platform_id) = (app.clone(), vod.id, vod.info.platform_id.clone());
    let thread = std::thread::spawn(move || {
        crate::library::own_work();
        let muted = match twitch::muted(&platform_id, &AtomicBool::new(false)) {
            Ok(muted) => muted,
            Err(e) => {
                if cfg!(debug_assertions) {
                    eprintln!("what Twitch muted of {platform_id}: {e:#}");
                }
                // The next time it plays, it's asked again.
                handle.state::<AppState>().mutes_asked.lock().unwrap().remove(&id);
                return;
            }
        };
        let state = handle.state::<AppState>();
        let db = state.db.lock().unwrap();
        // (Removed meanwhile, there's nothing to change, and nothing to tell.)
        if db.set_muted(id, &muted).unwrap_or(false) {
            let _ = crate::emit_vod(&handle, &db, id);
        }
    });
    // A test's app waits for it before it ends.
    #[cfg(test)]
    crate::testkit::started(app, thread);
    #[cfg(not(test))]
    drop(thread);
}

/// VOD `vod_id` opens in Twitch's player, which has Twitch asked for it
/// anyway: asked what it has muted too, unless it has been since the app
/// started, for a VOD added before Twitch muted it, or before this was asked
/// at all. Not waited for.
#[tauri::command]
pub(crate) async fn muted_asked(app: AppHandle, vod_id: i64) -> CmdResult<()> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        if !state.mutes_asked.lock().unwrap().insert(vod_id) {
            return Ok(());
        }
        let vod = state.reads.lock().unwrap().vod(vod_id).map_err(err)?;
        if let Some(vod) = vod {
            look_up(&app, &vod);
        }
        Ok(())
    })
    .await
    .map_err(err)?
}

#[cfg(test)]
mod tests;
