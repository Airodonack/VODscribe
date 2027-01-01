//! What Twitch has muted of a VOD (`twitch::muted`): silence in its player
//! and in what's downloaded of it since, so the timeline marks it. Twitch
//! mutes some time after a broadcast, so it's asked when a VOD is added,
//! again as its video or sound is downloaded, and on Refresh details.

use std::sync::atomic::AtomicBool;

use tauri::Manager;
use vodscribe_core::db::Vod;
use vodscribe_core::twitch;

use crate::{AppHandle, AppState};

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
        let muted = match twitch::muted(&platform_id, &AtomicBool::new(false)) {
            Ok(muted) => muted,
            Err(e) => {
                if cfg!(debug_assertions) {
                    eprintln!("what Twitch muted of {platform_id}: {e:#}");
                }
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

#[cfg(test)]
mod tests;
