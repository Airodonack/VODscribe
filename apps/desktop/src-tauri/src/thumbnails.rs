//! Local copies of VOD thumbnails: fetched when a VOD is added (or at startup,
//! for VODs that don't have one yet) and handed to the UI over IPC.

use tauri::{Manager, State};
use vodscribe_core::{net, thumbs};

use crate::AppHandle;
use crate::{AppState, CmdResult, emit_vod, err};

/// A thumbnail's bytes, by the file name in `Vod::thumb`, and nothing else.
#[tauri::command]
pub(crate) async fn thumbnail(state: State<'_, AppState>, name: String) -> CmdResult<tauri::ipc::Response> {
    if thumbs::mime(&name).is_none() {
        return Err("Not a thumbnail.".into());
    }
    let bytes = std::fs::read(state.paths.source_thumb(&name)).map_err(err)?;
    Ok(tauri::ipc::Response::new(bytes))
}

/// How long a site's image that it refuses (a server error, a limit) is tried
/// again, at each launch, before it's given up on. One that couldn't be reached
/// says nothing of the picture, and is tried again however old its VOD is.
const RETRY_FOR_SECONDS: i64 = 7 * 24 * 3600;

/// Saves a local copy of VOD `id`'s thumbnail: the platform's image, or for
/// a local file a frame of its storyboard, which is asked for here
/// (storyboards.rs). A VOD with no usable image gets an empty `thumb` so it
/// isn't tried again; failures are retried next launch, the site's own for a
/// week after it was added (`RETRY_FOR_SECONDS`).
pub(crate) fn cache_thumbnail(app: &AppHandle, id: i64) {
    let state = app.state::<AppState>();
    let Ok(Some(vod)) = state.db.lock().unwrap().vod(id) else { return };
    if vod.source_path.is_some() {
        state.storyboards.push(id);
        return;
    }
    let thumb = match vod.info.thumbnail.filter(|u| !u.is_empty()) {
        None => String::new(),
        Some(url) => match thumbs::fetch(&url, &state.paths.vod_home(id).thumbs(), id) {
            Ok(thumb) => thumb.unwrap_or_default(),
            Err(e) if net::refused_with(&e).is_some() && now() - vod.added_at > RETRY_FOR_SECONDS => String::new(),
            Err(_) => return,
        },
    };
    set(app, id, &thumb);
}

/// Makes `name`, a file in its thumbnails' folder (or "", none), VOD `id`'s
/// picture, and tells the page; whether it did. The one it had goes only
/// then, so a crash or a full disk leaves it one; not recorded, or the VOD
/// erased meanwhile, it's the new one that goes.
pub(crate) fn set(app: &AppHandle, id: i64, name: &str) -> bool {
    let state = app.state::<AppState>();
    let delete = |name: &str| {
        if thumbs::mime(name).is_some() {
            let _ = std::fs::remove_file(state.paths.source_thumb(name));
        }
    };
    let db = state.db.lock().unwrap();
    let had = db.vod(id).ok().flatten().and_then(|v| v.thumb).filter(|had| had != name);
    // Erased while an edit uses it, its row stays (`Db::set_gone`).
    let gone = db.is_gone(id).unwrap_or(false);
    let recorded = !gone
        && db.set_thumb(id, name).unwrap_or_else(|e| {
            eprintln!("VOD {id}: its picture: {e:#}");
            false
        });
    if !recorded {
        delete(name);
        return false;
    }
    if let Some(had) = had {
        delete(&had);
    }
    let _ = emit_vod(app, &db, id);
    true
}

/// `cache_thumbnail` on a thread of its own, for a VOD just added.
pub(crate) fn ask(app: &AppHandle, id: i64) {
    let handle = app.clone();
    let thread = std::thread::spawn(move || {
        crate::library::own_work();
        cache_thumbnail(&handle, id)
    });
    // A test's app waits for it before it ends.
    #[cfg(test)]
    crate::testkit::started(app, thread);
    #[cfg(not(test))]
    drop(thread);
}

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

/// Fills in local thumbnails for VODs that don't have one yet, such as those
/// added before thumbnails were stored locally. Not one removed whose row is
/// still here (`Db::set_gone`): its picture was deleted, and its site isn't
/// asked about it again. One whose picture is there, unnamed, has it again
/// (`kept`).
pub(crate) fn cache_missing_thumbnails(app: AppHandle) {
    let state = app.state::<AppState>();
    let vods = {
        let db = state.db.lock().unwrap();
        let Ok(mut vods) = db.vods() else { return };
        vods.retain(|vod| !db.is_gone(vod.id).unwrap_or(false));
        vods
    };
    for vod in vods {
        let name = vod.thumb.as_deref();
        if name.is_some_and(|name| !name.is_empty() && state.paths.source_thumb(name).is_file()) {
            continue;
        }
        if let Some(kept) = kept(&state.paths, vod.id) {
            let db = state.db.lock().unwrap();
            // (Not `set`, which deletes a picture it can't record.)
            if let Err(e) = db.set_thumb(vod.id, &kept) {
                eprintln!("VOD {}: its picture: {e:#}", vod.id);
            }
            let _ = emit_vod(&app, &db, vod.id);
        } else if name != Some("") {
            cache_thumbnail(&app, vod.id);
        }
    }
}

/// The newest picture in VOD `id`'s own folder, by its name; none for a VOD
/// whose folder is the shared one. Its row may name none, or another:
/// 0.7.3, opened on this library, looks for it in the shared folder, so
/// fetches one again there, or records that the VOD has none where the site
/// no longer gives it, and then this one is the only one left.
fn kept(paths: &vodscribe_core::Paths, id: i64) -> Option<String> {
    let home = paths.vod_home(id);
    if home == paths.shared() {
        return None;
    }
    let newest = thumbs::files(&home.thumbs(), id).into_iter().max()?;
    Some(newest.file_name()?.to_str()?.to_owned())
}

#[cfg(test)]
mod tests;
