//! Ctrl+C and Ctrl+V (core `clipboard`): what's copied is kept here, in the
//! app, until the next copy or the app quits (a reload of the page keeps
//! it); the system's clipboard gets a line of text for each thing copied,
//! which the page writes. A paste goes ahead only while the system's
//! clipboard still holds that text: something copied since, in any app, is
//! what the user means to paste, not this.
//!
//! A clip copied whose file was made keeps where that file is: pasted, as
//! it was, its copy gets a copy of the file rather than being made again
//! (`Cutter::copy_file`), the same frames at once. Not an edit changed since
//! it was rendered: its video is of what it was (`has_its_file`). But a clip
//! that's to be made again, or couldn't be, takes along the file it has while
//! that may be the last copy of what it was (`clips::only_copy`): pasted, it's
//! made again too, or refused with that file, as the clip copied is
//! (`CopiedFile::of`).
//!
//! Ctrl+X is a cut, meant to be pasted: the clips it takes off their bar
//! are held (`cut_clips`), still in the library with their files but in no
//! clip bar, so every paste of the cut gets their frames. They go as Delete
//! takes a clip once the copy is over: at the next copy or cut
//! (`let_go_once_kept`), or, once the app has quit, at its next start
//! (`clips::tidy_at_start`). One whose file a clip pasted from it hasn't been
//! given yet (its turn in the clips' queue not come, or the copy failed)
//! stays till a copy or a start after that. Undo of the cut puts the held
//! clip itself back on its bar (`unhold`); an undo or redo that takes a clip
//! off while the last copy has its file, or a clip pasted from it still needs
//! that, holds it rather than deleting it (`hold_again`), so a redone cut is
//! held again. A clip whose video isn't on this computer is held the same way
//! for undo and redo, once no cut holds it (`clips::take_off`).
//! A copy whose text the system's clipboard didn't take is none: the one
//! before it is still the last (`Clipboard::next`).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::SystemTime;

use anyhow::{Context, Result};
use serde::Serialize;
use tauri::Manager;
use vodscribe_core::clipboard::{Copied, CopiedKind, Paste};
use vodscribe_core::db::{Clip, ClipStatus, Db};
use vodscribe_core::edits::{self, EditState, ItemState, Put};
use vodscribe_core::settings::ClipEncoding;

use crate::AppHandle;
use crate::history::{self, Doc, Made as _};
use crate::{AppState, CmdResult, err};

/// What Ctrl+C copied last.
#[derive(Default)]
pub(crate) struct Clipboard {
    items: Vec<Held>,
    /// What's being copied: in place of `items` once its text is on the
    /// system's clipboard (`copied_text`). If that can't be written, `items`
    /// stay, as what the system's clipboard still names, with what's cut.
    next: Option<Vec<Held>>,
    /// What the page wrote to the system's clipboard for it.
    text: String,
    /// The clips a cut of this copy took off their bar, kept for its
    /// pastes: held while they're off it.
    cut: Vec<i64>,
    /// Those the cuts of the copies before it took, held on till what was
    /// pasted of them is on the disk (`let_go_once_kept`). Never one that's in
    /// `cut` too: a clip undone and cut again is this copy's.
    before: Vec<i64>,
    /// How many copies came before this one.
    nth: u64,
}

#[derive(Clone)]
struct Held {
    copied: Copied,
    file: Option<CopiedFile>,
}

/// A copied clip's made file, and what it was made of then.
#[derive(Clone, Debug)]
pub(crate) struct CopiedFile {
    pub(crate) path: PathBuf,
    pub(crate) thumb: Option<PathBuf>,
    /// The clip's items when it was copied: the file is of these, unless
    /// `of` says otherwise.
    pub(crate) items: Vec<ItemState>,
    /// What the file is made of, the clip's name aside (`Db::made_of`): its
    /// chapters too.
    made_of: String,
    /// What the file is recorded as made of, where that wasn't what the clip
    /// was when it was copied; empty if that isn't known.
    of: Option<String>,
    /// What the file was made with, if that's known.
    pub(crate) encoding: Option<ClipEncoding>,
    /// The file as it was then: one changed or replaced since isn't copied.
    size: u64,
    modified: Option<SystemTime>,
}

impl CopiedFile {
    /// Whether the file at `path` is still the one recorded.
    pub(crate) fn unchanged(&self) -> bool {
        std::fs::metadata(&self.path).is_ok_and(|m| m.len() == self.size && m.modified().ok() == self.modified)
    }
}

/// A thing copied, for the page to say and to write as text: its title,
/// the first of its pieces (a stretch of a VOD, in its seconds) and how
/// many it has.
#[derive(Serialize)]
pub(crate) struct CopiedSaid {
    kind: &'static str,
    title: String,
    first: Option<Stretch>,
    pieces: usize,
    /// How long it plays, in seconds.
    length: f64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Stretch {
    vod_id: i64,
    vod_title: String,
    start: f64,
    end: f64,
}

/// Copies `items` (what's selected or picked) as they are now, in their
/// order: in place of what was copied before once their text is written
/// (`copied_text`). What the page needs to say so and to write that.
#[tauri::command]
pub(crate) async fn copy_items(app: AppHandle, items: Vec<Put>) -> CmdResult<Vec<CopiedSaid>> {
    let thumbs = app.clone();
    let (held, said) = crate::with_reads(app.clone(), move |db| {
        let held = items.iter().map(|item| held(&thumbs, db, item)).collect::<Result<Vec<_>>>()?;
        let said = held.iter().map(|h| said(db, &h.copied)).collect::<Result<Vec<_>>>()?;
        Ok((held, said))
    })
    .await?;
    app.state::<AppState>().clipboard.lock().unwrap().get_or_insert_default().next = Some(held);
    Ok(said)
}

/// The files of the clips copied last, as they were copied: a cut holds
/// only a clip whose file its copy has.
pub(crate) fn copied_files(app: &AppHandle) -> Vec<PathBuf> {
    let state = app.state::<AppState>();
    let clipboard = state.clipboard.lock().unwrap();
    clipboard.iter().flat_map(|c| &c.items).filter_map(|h| Some(h.file.as_ref()?.path.clone())).collect()
}

/// Clips `ids`, taken off their bar by a cut of what was copied last, held
/// for its pastes; one still to be made again isn't, off its bar (`unhold`
/// asks for it again).
pub(crate) fn hold(app: &AppHandle, ids: &[i64]) {
    for &id in ids {
        app.state::<AppState>().clips.cancel(id);
    }
    if let Some(clipboard) = app.state::<AppState>().clipboard.lock().unwrap().as_mut() {
        for &id in ids {
            clipboard.before.retain(|&b| b != id);
            if !clipboard.cut.contains(&id) {
                clipboard.cut.push(id);
            }
        }
    }
}

/// Whether clip `id` is one a cut (Ctrl+X) took, and still held, or holds
/// since an undo or redo took it off its bar (`hold_again`).
pub(crate) fn held_by_cut(app: &AppHandle, id: i64) -> bool {
    let state = app.state::<AppState>();
    let clipboard = state.clipboard.lock().unwrap();
    clipboard.as_ref().is_some_and(|c| c.cut.contains(&id) || c.before.contains(&id))
}

/// Whether `file` is that of a clip off its bar, held by a cut or for an undo
/// (`Db::hold_clip`), so to be deleted.
fn file_of_held(app: &AppHandle, db: &Db, file: &Path) -> bool {
    let mut held = db.held_clips().unwrap_or_default();
    if let Some(clipboard) = app.state::<AppState>().clipboard.lock().unwrap().as_ref() {
        held.extend(clipboard.cut.iter().chain(&clipboard.before));
    }
    held.into_iter().any(|id| {
        let clip = db.clip(id).ok().flatten();
        clip.and_then(|c| c.file_path).is_some_and(|its| Path::new(&its) == file)
    })
}

/// Clip `id` is gone from the library, or back on its bar: not held any more,
/// so a cut lets go of only the clips still in it.
pub(crate) fn forget(app: &AppHandle, id: i64) {
    if let Some(clipboard) = app.state::<AppState>().clipboard.lock().unwrap().as_mut() {
        clipboard.cut.retain(|&c| c != id);
        clipboard.before.retain(|&c| c != id);
    }
}

/// Puts clip `id` back on `doc`'s bar if the cut holds it and it's the clip
/// an undo of the cut wants, on that bar and made of `made`: the clip
/// itself, with its file. False otherwise, for the undo to make the clip
/// anew. The check is only a guard: a cut holds its clips off their bar,
/// unchanged, and an id is one clip's for good (a deleted clip's id is
/// never given to another, `MIGRATE_V42` in core db.rs; an undo that brings
/// a deleted clip back brings back that clip, under its own id). One held for
/// undo and redo (`Db::hold_clip`) may have been changed in the editor after
/// the step that brings it back: it's made what it was (`history::as_it_was`).
/// Named anew there, it has the name it had; and taken off its bar before it
/// was made again, it's queued for that once more.
pub(crate) fn unhold(app: &AppHandle, db: &Db, doc: Doc, id: i64, made: &EditState) -> Result<bool> {
    let Some(clip) = db.clip(id)?.filter(|c| !c.shown) else { return Ok(false) };
    let now = db.edit_state(id)?.context("That clip is gone.")?;
    // Its VOD removed with its video since, it was moved to what was kept.
    let (now, was) = (db.before_kept(&now)?, db.before_kept(made)?);
    let same = now.same(&was);
    let held = db.held_clips()?.contains(&id) || same && held_by_cut(app, id);
    if !held || crate::clips::bar_doc(&clip) != doc {
        return Ok(false);
    }
    db.show_clip(id)?;
    forget(app, id);
    // Its file is its own again, not one listed to stay for this redo, as it
    // is if the clip was to go with its edit and couldn't (`edits::remove`):
    // the next start would delete that one, though it's another app's by then.
    if let Some(file) = &clip.file_path {
        crate::files::writing(Path::new(file));
    }
    if !same {
        history::as_it_was(app, db, id, made)?;
    } else {
        if clip.title != made.title {
            db.rename_clip(id, &made.title)?;
        }
        app.state::<AppState>().clips.queue_left(db, &[clip]);
    }
    crate::clips::emit(app, db, id);
    Ok(true)
}

/// Holds clip `id` again, off its bar, rather than letting a redo of its
/// cut delete it, while what was copied last has its file (`clips::held_by`:
/// the cut's own copy, or a copy of the clip made since), or a clip pasted from
/// it before that hasn't been given it yet (`Cutter::awaits`): false if not,
/// for the redo to delete it.
pub(crate) fn hold_again(app: &AppHandle, db: &Db, id: i64) -> Result<bool> {
    let Some(clip) = db.clip(id)?.filter(|c| c.shown) else { return Ok(false) };
    let state = app.state::<AppState>();
    let awaited = clip.file_path.as_ref().is_some_and(|file| state.clips.awaits(db, Path::new(file)));
    if !awaited && !crate::clips::held_by(&clip, &copied_files(app)) {
        return Ok(false);
    }
    db.hide_clip(id)?;
    hold(app, &[id]);
    crate::clips::emit(app, db, id);
    Ok(true)
}

/// Lets go of what the copies before the `nth` had cut (`Clipboard::before`),
/// once what was pasted of it is on the disk: a power cut that undid the cut
/// and its paste would put a clip back on its bar with its file gone. From a
/// thread of its own, so the copy after doesn't wait for the disk. Each is
/// deleted as Delete takes a clip, unless it was undone, or undone and cut
/// again, by then, or couldn't be made again and the cut can be undone
/// (`clips::take_off`). Those a paste still needs (`still_awaited`), and all of
/// them if the disk fails, are held on, till the next copy or the next start
/// (`clips::tidy_at_start`).
fn let_go_once_kept(app: &AppHandle, nth: u64) {
    let handle = app.clone();
    let thread = std::thread::spawn(move || {
        let app = handle;
        let state = app.state::<AppState>();
        // Asked before the flush too: a paste given its copy while that runs
        // may not be on the disk after it.
        let mut awaited = still_awaited(&app, &state.db.lock().unwrap());
        if let Err(e) = vodscribe_core::db::flush(&state.paths) {
            eprintln!("the clips cut stay for now: {e:#}");
            return;
        }
        let db = state.db.lock().unwrap();
        awaited.extend(still_awaited(&app, &db));
        // A copy made meanwhile lets go of these as well, with its own flush:
        // what was pasted of them since this one began may not be on the disk.
        let ids = match state.clipboard.lock().unwrap().as_mut() {
            Some(clipboard) if clipboard.nth == nth => {
                let before = std::mem::take(&mut clipboard.before);
                let (stay, go) = before.into_iter().partition(|id| awaited.contains(id));
                clipboard.before = stay;
                go
            }
            _ => Vec::new(),
        };
        for id in ids {
            if db.clip(id).ok().flatten().is_some_and(|c| !c.shown)
                && let Err(e) = crate::clips::take_off(&app, &db, id)
            {
                eprintln!("clip {id}, cut and not pasted: {e:#}");
            }
        }
        history::let_go(&app, &db);
    });
    // A test's app waits for it before it ends.
    #[cfg(test)]
    crate::testkit::started(app, thread);
    #[cfg(not(test))]
    drop(thread);
}

/// Those the cuts of the copies before hold (`Clipboard::before`) whose file a
/// clip pasted from them hasn't been given yet (`Cutter::awaits`): it may be
/// the only one there is, its VOD gone from its site.
fn still_awaited(app: &AppHandle, db: &Db) -> Vec<i64> {
    let state = app.state::<AppState>();
    let mut held = state.clipboard.lock().unwrap().as_ref().map(|c| c.before.clone()).unwrap_or_default();
    held.retain(|&id| {
        let file = db.clip(id).ok().flatten().and_then(|c| c.file_path);
        file.is_some_and(|file| state.clips.awaits(db, Path::new(&file)))
    });
    held
}

/// At a start, before the clips' queue runs: the clips pasted from a cut that
/// the app ended before giving them its file (`Db::held_for_pastes`) are to be
/// given it as if just pasted, and the cut's clips held on for them, as those
/// of a copy before the next one. One that can't be read is made from its VOD,
/// and the queue starts all the same.
pub(crate) fn hold_for_pastes(app: &AppHandle, db: &Db) {
    let state = app.state::<AppState>();
    let pastes = db.held_for_pastes().unwrap_or_else(|e| {
        eprintln!("the clips pasted from a cut last time: {e:#}");
        Vec::new()
    });
    for (id, of) in pastes {
        let copy = held(app, db, &Put::Clip { id: of }).inspect_err(|e| eprintln!("clip {of}, cut last time: {e:#}"));
        let Some(file) = copy.ok().and_then(|copy| copy.file) else { continue };
        state.clips.copy_file(id, file);
        let mut clipboard = state.clipboard.lock().unwrap();
        let before = &mut clipboard.get_or_insert_default().before;
        if !before.contains(&of) {
            before.push(of);
        }
    }
}

/// What the page wrote to the system's clipboard for what `copy_items`
/// copied: that's the last copy from now.
#[tauri::command]
pub(crate) fn copied_text(app: AppHandle, text: String) {
    // What the copies before had cut goes, now they're over, but only once
    // what was pasted of it is on the disk: held on meanwhile, so an undo of
    // the cut still puts it back (`unhold`).
    let let_go = {
        let state = app.state::<AppState>();
        let mut last = state.clipboard.lock().unwrap();
        let Some(clipboard) = last.as_mut() else { return };
        let Some(items) = clipboard.next.take() else { return };
        (clipboard.items, clipboard.text) = (items, text);
        clipboard.nth += 1;
        let cut = std::mem::take(&mut clipboard.cut);
        clipboard.before.extend(cut);
        (!clipboard.before.is_empty()).then_some(clipboard.nth)
    };
    if let Some(nth) = let_go {
        let_go_once_kept(&app, nth);
    }
}

/// `item` copied, with its file if it's a clip whose file is made, and of
/// what the clip is now (`has_its_file`); or else has one that may be the last
/// copy of what it was (`clips::only_copy`).
fn held(app: &AppHandle, db: &Db, item: &Put) -> Result<Held> {
    let copied = db.copy_of(item)?;
    let clip = if let Put::Clip { id } = item { db.clip(*id)? } else { None };
    let of = match &clip {
        Some(clip) if has_its_file(db, clip.id)? => Some(None),
        Some(clip) if clip.status != ClipStatus::Ready && crate::clips::only_copy(db, clip)? => {
            Some(Some(db.file_made_of(clip.id)?.unwrap_or_default()))
        }
        _ => None,
    };
    let made_of = match &clip {
        Some(clip) if of.is_some() => db.made_of(clip.id, "", &db.edit_pieces(clip.id)?)?,
        _ => String::new(),
    };
    let file = clip.zip(of).and_then(|(c, of)| {
        let path = PathBuf::from(c.file_path?);
        let meta = std::fs::metadata(&path).ok()?;
        let thumb = Some(crate::clips::thumb_path(app, c.id)).filter(|t| t.is_file());
        Some(CopiedFile {
            path,
            thumb,
            items: copied.state.items.clone(),
            made_of,
            of,
            encoding: c.encoding,
            size: meta.len(),
            modified: meta.modified().ok(),
        })
    });
    Ok(Held { copied, file })
}

/// Whether clip (or edit) `id` is ready with a file of what it is now. A clip
/// of a clip bar that's ready is, or is as good as it can be
/// (`edits::settled`): a change to it has it made again. An edit is rendered
/// only when asked, so one changed since is ready with the video of what it
/// was: a clip pasted from it is made, as the edit was when copied.
fn has_its_file(db: &Db, id: i64) -> Result<bool> {
    Ok(db.clip(id)?.is_some_and(|c| c.status == ClipStatus::Ready)
        && (db.is_snippet(id)? == Some(true) || db.still_plays_with_chapters(id)?))
}

/// What the page is told of `copied` (`CopiedSaid`).
fn said(db: &Db, copied: &Copied) -> Result<CopiedSaid> {
    let pieces: Vec<&ItemState> = copied.state.items.iter().filter(|i| i.vod_id.is_some()).collect();
    let length = db.played_of(&copied.state)?;
    let first = match pieces.first() {
        Some(p) => {
            let vod_id = p.vod_id.expect("a piece");
            let vod = db.vod(vod_id)?;
            let start = p.start.map_or(0.0, |s| s.seconds());
            let end = match p.end {
                Some(end) => end.seconds(),
                None => vod.as_ref().and_then(|v| v.info.duration).unwrap_or(start),
            };
            let vod_title = vod.map(|v| v.info.title).unwrap_or_default();
            Some(Stretch { vod_id, vod_title, start, end })
        }
        None => None,
    };
    let kind = match copied.kind {
        CopiedKind::Clip => "clip",
        CopiedKind::Stretch => "stretch",
    };
    Ok(CopiedSaid { kind, title: copied.state.title.clone(), first, pieces: pieces.len(), length })
}

/// What a paste made, for the page to show it.
#[derive(Serialize)]
pub(crate) struct Pasted {
    /// The clips made on the bar, in order, and then those there were but not on it.
    clips: Vec<Clip>,
    /// The clips already on the bar that stretches pasted are: none made of those.
    found: Vec<Clip>,
    /// On a timeline, the edit as it is now, and the stretch the paste plays.
    view: Option<crate::edits::EditView>,
    span: Option<(f64, f64)>,
    /// Pieces left out, their VOD gone; copies left out, of another VOD.
    dropped: usize,
    refused: usize,
}

/// Pastes what was copied last into `target` (a VOD or an edit, or a clip
/// open in the editor): on its clip bar if `bar` (after its clip `after`,
/// else last), else in its timeline at `at` seconds (where.ts
/// `insertionPoint`: after what's selected, never in its place, else the
/// playhead); as one change undo takes back whole. Nothing (None) if
/// nothing was copied, its text is empty (not written yet), or the
/// system's clipboard now holds something other than the copy's `text`.
#[tauri::command]
pub(crate) async fn paste_items(
    app: AppHandle,
    target: Doc,
    bar: bool,
    at: Option<f64>,
    after: Option<i64>,
    text: String,
) -> CmdResult<Option<Pasted>> {
    let state = app.state::<AppState>();
    let held = match state.clipboard.lock().unwrap().as_ref() {
        // An empty text is no copy: the page hasn't written it yet, and an
        // empty system clipboard isn't this copy.
        Some(clipboard) if !clipboard.text.is_empty() && clipboard.text == text && !clipboard.items.is_empty() => {
            clipboard.items.clone()
        }
        _ => return Ok(None),
    };
    let db = state.db.lock().unwrap();
    let onto = match (target, bar) {
        (Doc::Vod(vod), true) => Paste::Bar { bar: db.vod_clip(vod).map_err(err)?.ok_or("That VOD is gone.")?, after },
        (Doc::Edit(id), true) => Paste::Bar { bar: id, after },
        (Doc::Edit(id), false) => Paste::Timeline { clip: id, at: at.unwrap_or(0.0) },
        (Doc::Vod(_), false) => return Err("A VOD's timeline takes no pieces: paste on its clip bar.".into()),
    };
    let label = match (bar, held.len()) {
        (true, 1) => "Clip pasted",
        (true, _) => "Clips pasted",
        (false, _) => "Pasted",
    };
    let copies: Vec<Copied> = held.iter().map(|h| h.copied.clone()).collect();
    let pasted = history::change(&app, &db, target, label, |db| db.paste(onto, &copies)).map_err(err)?;
    let mut clips = Vec::with_capacity(pasted.clips.len());
    for &(id, of) in &pasted.clips {
        if let Some(file) = &held[of].file {
            state.clips.copy_file(id, file.clone());
        }
        state.clips.queue(&db, id);
        clips.extend(db.clip(id).map_err(err)?);
    }
    for &(id, _) in &pasted.shown {
        clips.extend(db.clip(id).map_err(err)?);
    }
    let view = match onto {
        Paste::Timeline { clip, .. } => Some(crate::edits::view(&app, &db, clip)?),
        Paste::Bar { .. } => None,
    };
    let mut found = Vec::with_capacity(pasted.found.len());
    for &(id, _) in &pasted.found {
        found.extend(db.clip(id).map_err(err)?);
    }
    state.clips.queue_left(&db, &found);
    Ok(Some(Pasted { clips, found, view, span: pasted.span, dropped: pasted.dropped, refused: pasted.refused }))
}

/// Gives clip `id` (just pasted, waiting) a copy of `file` as its own,
/// rather than making it, if it holds what the file was made of and the
/// file is as it was. True if it did, or there's nothing left to do (the
/// clip gone, or made meanwhile, or canceled: its job's `stop`); false to make
/// it the usual way. Given one that isn't of what it holds (`CopiedFile::of`),
/// it's queued to be made again after (`clips::status_once_made`), and keeps
/// this one if it can't be.
pub(crate) fn copy_file(app: &AppHandle, id: i64, file: &CopiedFile, stop: &AtomicBool) -> Result<bool> {
    if !file.unchanged() {
        return Ok(false);
    }
    let state = app.state::<AppState>();
    let (out, whole, clip, made_of, version, goes) = {
        let db = state.db.lock().unwrap();
        let goes = file_of_held(app, &db, &file.path);
        let Some(clip) = db.clip(id)? else { return Ok(true) };
        if clip.status == ClipStatus::Ready {
            return Ok(true);
        }
        let Some(now) = db.edit_state(id)? else { return Ok(true) };
        if now.items != file.items {
            return Ok(false);
        }
        let ext = file.path.extension().and_then(|e| e.to_str()).context("a clip's file has an extension")?;
        let pieces = db.edit_pieces(id)?;
        let whole = edits::cut_whole(&pieces);
        // What it's made of, and its revision, as the copy begins: recorded
        // with the file, so a change in the editor while it's copied leaves
        // it not current, and the remake queued with that change makes it
        // again (`edits::render_edit`). Its chapters changed before its turn
        // came, the file is recorded as of those copied, and it's made again
        // too; one cut whole has none in its file.
        let made_of = match &file.of {
            Some(of) => of.clone(),
            None if whole || db.made_of(id, "", &pieces)? == file.made_of => db.made_of_now(id)?,
            None => file.made_of.clone(),
        };
        (db.next_clip_file(id, ext)?, whole, clip, made_of, db.revision(id)?, goes)
    };
    crate::files::writing(&out);
    // The file of a clip held goes with it, which leaves this copy alone: on
    // the disk before it's recorded.
    // Canceled or deleted meanwhile, it isn't copied to its end: a large one
    // on a slow disk takes a while, and the next waits. Changed meanwhile, it
    // is: the copy is what it has till it's made again.
    let unasked = || {
        stop.load(Ordering::Relaxed)
            && (state.clips.is_canceled(id) || matches!(state.db.lock().unwrap().clip(id), Ok(None)))
    };
    let copied = match vodscribe_core::fresh::copy_unless(&file.path, &out, unasked) {
        Ok(false) => {
            crate::files::delete_file(&out);
            return Ok(true);
        }
        copied => copied.map_err(anyhow::Error::from),
    };
    if let Err(e) = copied.and_then(|_| if goes { vodscribe_core::db::flush_file(&out) } else { Ok(()) }) {
        eprintln!("clip {id}: copying {}: {e:#}", file.path.display());
        crate::files::delete_file(&out);
        return Ok(false);
    }
    // (A test holds it here, as a large clip on a slow disk takes a while.)
    #[cfg(test)]
    crate::testkit::copied(&out);
    let db = state.db.lock().unwrap();
    // A snippet changed in the editor meanwhile keeps the file but waits for
    // its remake, so nothing hands this one out as if it were made
    // (`clips::status_once_made`). A listed edit renders only when asked,
    // so it's left made, and not current, as a render of it would be.
    let status = match db.is_snippet(id)? {
        Some(true) => crate::clips::status_once_made(app, &db, id, &made_of)?,
        _ => ClipStatus::Ready,
    };
    let recorded = if db.clip(id)?.is_none() {
        false
    } else {
        crate::clips::record_made(&db, id, &out, &made_of, file.encoding, |db, path| {
            if whole {
                return db.set_clip_file(id, clip.start, clip.end, status, Some(path), None);
            }
            db.set_edit_render(id, status, Some(path), None, version).map(|()| true)
        })?
    };
    if !recorded {
        // Deleted, or changed, while the file was copied.
        crate::files::delete_file(&out);
        return Ok(db.clip(id)?.is_none());
    }
    if let Some(thumb) = &file.thumb
        && let Err(e) = vodscribe_core::fresh::copy(thumb, &crate::clips::thumb_path(app, id))
    {
        eprintln!("clip {id}: its picture: {e}");
    }
    crate::clips::emit(app, &db, id);
    Ok(true)
}

#[cfg(test)]
mod tests;
