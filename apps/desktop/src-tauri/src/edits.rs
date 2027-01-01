//! Edits (`vodscribe_core::edits`): the commands the Edit view makes and
//! changes them with, and their rendering, a job of the clips' queue
//! (`clips::Cutter`, one encode at a time), into the edit's own clips folder.
//! Each render is a file of its own (`Paths::clip_make`), and the one before
//! goes, unless that file itself went to another app; the name another app
//! was given it by (the edit's title: `handed_out`) stays as it was.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use serde::Serialize;
use tauri::{Manager, State};
use vodscribe_core::db::{ClipStatus, Db, Vod};
use vodscribe_core::edits::{self, Edit, EditPiece};
use vodscribe_core::footage::Covered;
use vodscribe_core::settings::{ClipEncoding, Settings};
use vodscribe_core::{clips, gone, render, tools};

use crate::AppHandle;
use crate::history::{self, Doc, Moved};
use crate::{AppState, CmdResult, err};

const PROGRESS_EVERY: Duration = Duration::from_millis(250);

#[derive(Serialize, Clone)]
struct Progress {
    id: i64,
    progress: f64,
}

/// How clips and edits are made now (Settings › Encoding): what a rendered
/// edit is current against (`Db::edit`).
pub(crate) fn made_now(app: &AppHandle) -> ClipEncoding {
    Settings::load(&app.state::<AppState>().paths.settings()).clip_encoding()
}

/// News of edit `id`; of a snippet open in the editor, for its clip bar too.
pub(crate) fn emit(app: &AppHandle, db: &Db, id: i64) {
    if let Ok(Some(edit)) = db.edit(id, made_now(app)) {
        let snippet = edit.snippet_of.is_some();
        crate::page::emit(app, "edit", edit);
        if snippet && let Ok(Some(clip)) = db.clip(id) {
            crate::page::emit(app, "clip", clip);
        }
    }
}

/// Snippet `id` changed in the editor (or by undo there): its file is made
/// again, as a clip moved in its clip bar is. Nothing for a listed clip,
/// which renders when asked.
pub(crate) fn remake_snippet(app: &AppHandle, db: &Db, id: i64) {
    if db.is_snippet(id).ok().flatten() != Some(true) {
        return;
    }
    // Its file as it is if what it's made of hasn't changed (a highlight or
    // a cut added, say) and it's made as clips are made now, unless that
    // file's gone.
    if let Ok(Some(edit)) = db.edit(id, made_now(app))
        && edit.current
        && edit.status == ClipStatus::Ready
        && edit.file_path.as_deref().is_some_and(|p| Path::new(p).is_file())
    {
        return;
    }
    let state = app.state::<AppState>();
    // Nor is one being made of what it's of now begun again.
    if state.clips.makes_it_as_it_is(db, id, made_now(app)) {
        return;
    }
    state.clips.stop(id);
    if db.set_edit_render(id, ClipStatus::Waiting, None, None, None).is_ok() {
        emit(app, db, id);
        // Once: changes made one after another remake it once, not once each.
        state.clips.queue_once(db, id);
    }
}

/// Edit `id`'s pieces, each a hole if its footage is gone for good: its VOD
/// is gone (deleted without keeping what clips use, or a file on this
/// computer that isn't where it was: `footage::lost`), and what's kept here
/// doesn't hold all of the piece (what it holds still plays and renders).
pub(crate) fn pieces(app: &AppHandle, db: &Db, id: i64) -> Result<Vec<EditPiece>> {
    let mut pieces = db.edit_pieces(id)?;
    let cover = crate::footage::covering(app, db);
    let mut asked = HashMap::new();
    for p in &mut pieces {
        let lost = *asked.entry(p.vod_id).or_insert_with_key(|&vod| crate::footage::lost(db, vod));
        p.hole = lost && !all_here(&cover, p);
    }
    Ok(pieces)
}

/// Whether all of piece `p`'s footage is here (from however many files), as `cover` says (`footage::covering`).
fn all_here(cover: impl Fn(i64, f64, f64) -> Vec<Covered>, p: &EditPiece) -> bool {
    p.spans().iter().all(|&(a, b)| edits::covers(&cover(p.vod_id, a, b), a, b))
}

/// The stretches (VOD, start, end) of `pieces` whose footage isn't here: of
/// each piece some of whose spans have none, all of it. Not holes': theirs
/// can't be had.
pub(crate) fn missing(app: &AppHandle, db: &Db, pieces: &[EditPiece]) -> Vec<(i64, f64, f64)> {
    let cover = crate::footage::covering(app, db);
    pieces.iter().filter(|p| !p.hole && !all_here(&cover, p)).map(|p| (p.vod_id, p.start, p.end)).collect()
}

/// Whether edit `id` still wants `ask`, a stretch that didn't come: not if
/// its VOD was removed with its video meanwhile, which leaves a hole there.
fn still_missing(app: &AppHandle, id: i64, ask: &(i64, f64, f64)) -> Result<bool> {
    let state = app.state::<AppState>();
    let db = state.db.lock().unwrap();
    Ok(missing(app, &db, &pieces(app, &db, id)?).contains(ask))
}

/// Settles clip `id` of a clip bar where it needn't be made, or can't be;
/// false if it's to be made (or is a listed edit).
///
/// A snippet whose file is of it as it is already (made for a change undone
/// since, say), and made as clips are made now (`Edit::current` says both),
/// isn't made again. Nor is one with a piece whose video is gone (`refusal`):
/// a file of it would be black there, in place of one that may be the last
/// copy of what was. It fails, saying so, and keeps the file it has; if that
/// will do (`its_file_will_do`), it's as good as it can be, and the clip is
/// ready with it. So is one whose video turns out not to be had once it's
/// asked of its site, as it's made (`clips::cut`, `render_edit`).
/// One an undo put back as it was with a file that was replaced since, and
/// kept for that, has that file again first (`clips::have_back`), unless its
/// job's `stop` says to end meanwhile.
pub(crate) fn settled(app: &AppHandle, id: i64, stop: &AtomicBool) -> Result<bool> {
    match crate::clips::have_back(app, id, stop) {
        Ok(true) => {}
        Ok(false) => return Ok(true),
        Err(e) => eprintln!("clip {id}: the file it had: {e:#}"),
    }
    let state = app.state::<AppState>();
    let db = state.db.lock().unwrap();
    let Some(edit) = db.edit(id, made_now(app))?.filter(|e| e.snippet_of.is_some()) else { return Ok(false) };
    let ready = || {
        db.set_edit_render(id, ClipStatus::Ready, None, None, None)?;
        emit(app, &db, id);
        anyhow::Ok(true)
    };
    if has_file(&edit) && edit.current {
        return ready();
    }
    let Some(why) = refusal(app, &db, &db.edit_pieces(id)?, has_file(&edit))? else { return Ok(false) };
    if its_file_will_do(&db, id)? {
        return ready();
    }
    failed(app, &db, id, &anyhow::Error::msg(why))?;
    emit(app, &db, id);
    Ok(true)
}

/// Whether `edit`'s file, one made of it as it is or was, is there.
fn has_file(edit: &Edit) -> bool {
    edit.file_path.as_deref().is_some_and(|p| Path::new(p).is_file())
}

/// Whether clip `id`, which can't be made again, has a file that will do: it's
/// there, and plays what the clip does now (only its name or its chapters
/// changed, or how clips are made: `Db::still_plays`).
pub(crate) fn its_file_will_do(db: &Db, id: i64) -> Result<bool> {
    let file = db.clip(id)?.and_then(|c| c.file_path);
    Ok(file.is_some_and(|p| Path::new(&p).is_file()) && db.still_plays(id)?)
}

/// Why a clip of a clip bar can't be made of `pieces`, its own, if it can't:
/// a video one of them needs is gone, and nothing can fetch it
/// (`video_gone`). An edit renders such a piece black; a clip is refused, in
/// the words of one cut straight from its VOD (`footage::ensure`), and what
/// there is to do: undo what it was to be made again for, if it still has
/// the file from before (`had`), have the video here again, or do without.
/// Clipping the stretch again does nothing for it, and the page, which knows
/// these by their words (ClipStrip.svelte `whyNot`), doesn't say to.
fn refusal(app: &AppHandle, db: &Db, pieces: &[EditPiece], had: bool) -> Result<Option<String>> {
    let Some(gone) = video_gone(app, db, pieces)? else { return Ok(None) };
    let title = &gone.info.title;
    let (why, back) = if db.is_gone(gone.id)? {
        (format!("{}{title}{}", DELETED.0, DELETED.1), "add the VOD again")
    } else {
        (format!("“{title}” {}", crate::footage::NOT_THERE), "put the video back")
    };
    let others = pieces.iter().any(|p| p.vod_id != gone.id);
    Ok(Some(match (had, others) {
        (true, true) => {
            format!("{why} Undo the change to have the clip from before, {back}, or take it out of the clip.")
        }
        (true, false) => format!("{why} Undo the change to have the clip from before, or {back}."),
        (false, true) => format!("{why} To make this clip, {back} or take it out."),
        (false, false) => format!("{why} To make this clip, {back}."),
    }))
}

/// What's said of a VOD deleted with its video, around its title.
const DELETED: (&str, &str) = ("The video of “", "” was deleted.");

/// The VOD of `pieces`, all of a clip bar's clip, whose video is gone
/// (`refusal`), the first if there are several; None if all of it is here or
/// can be fetched. Gone is a VOD deleted without keeping what clips use, and
/// one whose video can only be here (`footage::here_only`) and isn't, on a
/// drive that's away too.
fn video_gone(app: &AppHandle, db: &Db, pieces: &[EditPiece]) -> Result<Option<Vod>> {
    // One cut straight from its VOD needs one file with all of it (`clips::cut`).
    let cut = edits::cut_whole(pieces);
    let cover = crate::footage::covering(app, db);
    let here = |p: &EditPiece| {
        if cut { crate::footage::find(app, db, p.vod_id, p.start, p.end).is_some() } else { all_here(&cover, p) }
    };
    for p in pieces.iter().filter(|p| !here(p)) {
        let Some(vod) = db.vod(p.vod_id)? else { continue };
        if db.is_gone(p.vod_id)? || crate::footage::here_only(&vod) {
            return Ok(Some(vod));
        }
    }
    Ok(None)
}

/// Whether `clip`, of a clip bar, failed as a video it needs was gone
/// (`refusal`), and that's back: put where it was, its drive plugged in, or
/// its VOD added again.
pub(crate) fn video_back(app: &AppHandle, db: &Db, clip: &vodscribe_core::db::Clip) -> bool {
    let said_gone =
        |why: &str| why.contains(crate::footage::NOT_THERE) || (why.starts_with(DELETED.0) && why.contains(DELETED.1));
    clip.status == ClipStatus::Error
        && clip.error.as_deref().is_some_and(said_gone)
        && db.edit_pieces(clip.id).and_then(|pieces| video_gone(app, db, &pieces)).is_ok_and(|gone| gone.is_none())
}

/// Renders edit `id` into its file, fetching any footage it needs first
/// (a job of the clips' queue: `clips::Cutter`). A clip of a clip bar is
/// looked at first (`settled`).
pub(crate) fn render_edit(app: &AppHandle, id: i64, stop: &AtomicBool) -> Result<()> {
    let state = app.state::<AppState>();
    let ffmpeg = tools::find_ffmpeg(&state.paths.bin()).context(crate::worker::NO_FFMPEG);
    let mut unfetched = false;
    let prepared = (|| {
        // Sound alone if every piece's VOD is, named for the format clips are
        // made in; a hole (its video gone) adds no picture.
        let audio_only = |db: &Db, pieces: &[EditPiece]| {
            pieces.iter().all(|p| p.hole || db.vod(p.vod_id).ok().flatten().is_some_and(|v| v.audio_only))
        };
        let (sound_alone, made_of) = {
            let db = state.db.lock().unwrap();
            db.set_edit_render(id, ClipStatus::Cutting, None, None, None)?;
            emit(app, &db, id);
            let pieces = pieces(app, &db, id)?;
            (audio_only(&db, &pieces), db.made_of(id, &db.clip_title(id)?.unwrap_or_default(), &pieces)?)
        };
        // Before its footage is fetched, and with the library let go: the
        // first ask of an ffmpeg runs it.
        let ffmpeg = ffmpeg?;
        let encoding = crate::clips::encoding_to_make(app, id, &made_of, &ffmpeg, !sound_alone)?;
        // What it lacks is asked again after each download, which can take
        // minutes: an edit changed meanwhile is rendered as it is by then. A
        // stretch is fetched once: one still lacking after that fails the
        // render (`render_pieces`).
        let mut fetched: Vec<crate::footage::Ask> = Vec::new();
        let (db, edit_pieces) = loop {
            let db = state.db.lock().unwrap();
            let pieces = pieces(app, &db, id)?;
            let lacks = missing(app, &db, &pieces).into_iter().find(|ask| !fetched.contains(ask));
            let Some(ask) = lacks else { break (db, pieces) };
            drop(db);
            let (vod_id, start, end) = ask;
            if let Err(e) = crate::footage::ensure(app, vod_id, start, end, stop, &|_| {})
                && (vodscribe_core::is_canceled(&e) || still_missing(app, id, &ask)?)
            {
                unfetched = true;
                return Err(e);
            }
            fetched.push(ask);
        };
        let edit = db.edit(id, made_now(app))?.context("That edit is gone.")?;
        let version = db.revision(id)?;
        // A clip's video may have gone since it was looked at (`settled`),
        // as another piece's was fetched.
        if edit.snippet_of.is_some()
            && let Some(why) = refusal(app, &db, &edit_pieces, has_file(&edit))?
        {
            anyhow::bail!(why);
        }
        // What it's made of, to know later whether a change touched it.
        let made_of = db.made_of(id, &edit.title, &edit_pieces)?;
        state.clips.makes(id, &made_of);
        let chapters = db.file_chapters(id, &edit_pieces)?;
        let pieces = edits::render_pieces(&edit_pieces, crate::footage::covering(app, &db))?;
        let audio_only = audio_only(&db, &edit_pieces);
        // A file of its own for each render (`Db::next_clip_file`), as a
        // clip's (its extension may be the one for sound alone, found only by
        // rendering: render() gives it that).
        let out = db.next_clip_file(id, clips::extension(audio_only, encoding.format()))?;
        crate::files::writing(&out);
        anyhow::Ok((pieces, ffmpeg, out, version, encoding, made_of, chapters))
    })();
    let (pieces, ffmpeg, out, version, encoding, made_of, chapters) = match prepared {
        Ok(ready) => ready,
        Err(e) => {
            let db = state.db.lock().unwrap();
            if vodscribe_core::is_canceled(&e) {
                unasked(app, &db, id)?;
            } else if unfetched && keeps_file(app, &db, id)? {
                eprintln!("clip {id} keeps the file it has: {e:#}");
                db.set_edit_render(id, ClipStatus::Ready, None, None, None)?;
            } else {
                failed(app, &db, id, &e)?;
            }
            emit(app, &db, id);
            return Ok(());
        }
    };
    let mut last = Instant::now();
    let report = |progress: f64| {
        if last.elapsed() >= PROGRESS_EVERY {
            last = Instant::now();
            crate::page::emit(app, "edit-progress", Progress { id, progress });
            crate::job_list::progressed(app, id, progress);
        }
    };
    let result = render::render(&ffmpeg, &pieces, None, &chapters, encoding, &out, stop, report);
    // As made: sound alone is named so (an .m4a or .wav), found only then.
    let out = result.as_ref().map_or(out, |made| made.clone());
    // (A test holds it here, as a cut's end: its render over, not yet recorded.)
    #[cfg(test)]
    crate::testkit::cut_ended(&out);
    let on_disk = result.is_ok() && crate::clips::flush_make(app, id, &out);
    let mut db = state.db.lock().unwrap();
    // The file this render replaces: the one it has now, not the one it had
    // as the render began. Deleted and brought back by undo meanwhile, under
    // its id, it has none yet; the one it had went with the delete, or stayed
    // for the app that took it.
    let before = db.edit(id, ClipEncoding::default())?.and_then(|e| e.file_path);
    let before =
        before.filter(|p| result.is_ok() && crate::clips::own_file(&state.paths, id, p) && Path::new(p) != out);
    let replacing =
        before.as_deref().map(|old| crate::clips::replacing(app, &db, id, old, &out)).transpose()?.flatten();
    let recorded = match &result {
        Ok(_) if db.revision(id)?.is_some() => {
            // Changed, or asked again, meanwhile: its video is kept, but it's
            // still to be made.
            let status = match db.is_snippet(id)? {
                Some(true) => crate::clips::status_once_made(app, &db, id, &made_of)?,
                _ if state.clips.is_waiting(id) => ClipStatus::Cutting,
                _ => ClipStatus::Ready,
            };
            crate::clips::record_made(&db, id, &out, &made_of, Some(encoding), |db, path| {
                db.set_edit_render(id, status, Some(path), None, version).map(|()| true)
            })?
        }
        // Deleted as its render ended: its files are let go of already, the
        // one another app took kept, and this one is nobody's.
        Ok(_) => {
            crate::files::delete_file(&out);
            false
        }
        // Stopped, or deleted: as it was before, if it's still there.
        Err(e) if vodscribe_core::is_canceled(e) => unasked(app, &db, id).map(|()| false)?,
        Err(e) => failed(app, &db, id, e).map(|()| false)?,
    };
    // The video rendered before goes, now the new one is recorded (the names
    // another app took stay, and so does that video itself if it was what
    // went: none is `replacing` then).
    if let Some(replaced) = replacing.filter(|_| recorded) {
        db = crate::clips::let_go_make(app, db, id, replaced, on_disk);
    }
    emit(app, &db, id);
    // The render may have been what held files deleted meanwhile.
    crate::files::delete_leftovers();
    Ok(())
}

/// Edit `id` as it was before its render was asked for, as that was stopped:
/// rendered, if it has a video from before, else not. A snippet is waiting
/// either way: for its remake, if a change to it was what stopped it, or to be
/// shown as canceled once its job has ended (`clips::settle_canceled`). Asked
/// again since, it's left as that shows it: still to be rendered.
pub(crate) fn unasked(app: &AppHandle, db: &Db, id: i64) -> Result<()> {
    if app.state::<AppState>().clips.is_waiting(id) {
        return Ok(());
    }
    let rendered = db.is_snippet(id)? == Some(false)
        && db.edit(id, ClipEncoding::default())?.is_some_and(|e| e.file_path.is_some());
    let status = if rendered { ClipStatus::Ready } else { ClipStatus::Waiting };
    db.set_edit_render(id, status, None, None, None)
}

/// Whether `id`, whose footage couldn't be downloaded as it was rendered, is
/// ready with the file it has, as `clips::cut` leaves a clip: one of a clip
/// bar, not asked again since, whose file will do. An edit, rendered only when
/// asked, says why it wasn't.
fn keeps_file(app: &AppHandle, db: &Db, id: i64) -> Result<bool> {
    let waits = app.state::<AppState>().clips.is_waiting(id);
    Ok(!waits && db.is_snippet(id)? == Some(true) && its_file_will_do(db, id)?)
}

/// Edit `id`'s render failed with `e`: it says so, unless it's been asked
/// again since (`unasked`).
fn failed(app: &AppHandle, db: &Db, id: i64, e: &anyhow::Error) -> Result<()> {
    if app.state::<AppState>().clips.is_waiting(id) {
        return Ok(());
    }
    db.set_edit_render(id, ClipStatus::Error, None, Some(&format!("{e:#}")), None)
}

/// Edit `id` and its pieces, for the Edit view.
#[derive(Serialize)]
pub(crate) struct EditView {
    edit: Edit,
    pieces: Vec<EditPiece>,
}

pub(crate) fn view(app: &AppHandle, db: &Db, id: i64) -> CmdResult<EditView> {
    let edit = db.edit(id, made_now(app)).map_err(err)?.ok_or("That edit is gone.")?;
    let pieces = pieces(app, db, id).map_err(err)?;
    crate::page::emit(app, "edit", edit.clone());
    Ok(EditView { edit, pieces })
}

/// Runs `change` on the library, recording it in edit `edit_id`'s history as
/// `label` (`history::change`: all of it, or none), then gives the edit as it
/// is now.
fn changing(
    app: &AppHandle,
    edit_id: i64,
    label: &'static str,
    change: impl FnOnce(&Db) -> Result<()>,
) -> CmdResult<EditView> {
    changing_moved(app, edit_id, label, None, change)
}

/// `changing`, for a change that moves something (`history::Moved`).
fn changing_moved(
    app: &AppHandle,
    edit_id: i64,
    label: &'static str,
    moved: Option<Moved>,
    change: impl FnOnce(&Db) -> Result<()>,
) -> CmdResult<EditView> {
    let state = app.state::<AppState>();
    let db = state.db.lock().unwrap();
    history::change_moving(app, &db, Doc::Edit(edit_id), label, moved, change).map_err(err)?;
    view(app, &db, edit_id)
}

/// `changing`, for what takes things out of edit `edit_id`. Where that's a
/// clip of a clip bar and nothing of it is left to play, the clip itself is
/// deleted, as Delete on its bar does (`clips::delete_clip`): one change, in
/// that bar's history. There's no edit to give then (None). One whose file may
/// be the last copy (`clips::only_copy`) is held for an undo as Delete holds
/// it: whole, as it was before this.
fn taking_out(
    app: &AppHandle,
    db: &Db,
    edit_id: i64,
    label: &'static str,
    take: impl FnOnce(&Db) -> Result<()>,
) -> CmdResult<Option<EditView>> {
    let Some(clip) = db.clip(edit_id).map_err(err)?.filter(|c| c.bar.is_some()) else {
        history::change(app, db, Doc::Edit(edit_id), label, take).map_err(err)?;
        return view(app, db, edit_id).map(Some);
    };
    // What's needed of it to delete it, read while it's whole: with no piece
    // left the library doesn't list it (`Db::clip`).
    let (own, bar) = (Doc::Edit(edit_id), crate::clips::bar_doc(&clip));
    let own_before = history::snapshot(db, own).ok().flatten();
    let bar_before = history::snapshot(db, bar).ok().flatten();
    let handed_out = db.clip_handed_out(edit_id).map_err(err)?;
    let only_copy = crate::clips::only_copy(db, &clip).unwrap_or(true);
    let file = crate::clips::file_to_let_go(db, edit_id, clip.file_path).map_err(err)?;
    let mut emptied = false;
    let taken = db.atomically(|db| {
        take(db)?;
        emptied = edits::played(&db.edit_pieces(edit_id)?).next().is_none();
        // Held, it's to have its pieces: an error takes them back.
        anyhow::ensure!(!(emptied && only_copy), "the clip is held whole");
        if emptied {
            db.delete_clip(edit_id)?;
        }
        Ok(())
    });
    if emptied && only_copy {
        crate::clips::delete_all(app, db, &[edit_id], crate::clips::DELETED).map_err(err)?;
        return Ok(None);
    }
    taken.map_err(err)?;
    if !emptied {
        history::record(app, db, own, label, own_before);
        return view(app, db, edit_id).map(Some);
    }
    // Out of the queue, or its making stopped, and its files gone, once it's
    // out of the library (as `clips::delete_clips`).
    app.state::<AppState>().clips.cancel(edit_id);
    history::record(app, db, bar, "Clip deleted", bar_before);
    crate::clips::after_delete(app, edit_id, file, handed_out);
    Ok(None)
}

/// The edit piece `id` is in.
fn edit_of(app: &AppHandle, id: i64) -> CmdResult<i64> {
    let state = app.state::<AppState>();
    let edit = state.db.lock().unwrap().piece_edit(id).map_err(err)?;
    edit.ok_or_else(|| "That piece is gone.".into())
}

/// A title as edits keep it (`clips::written_title`).
fn title(text: &str) -> CmdResult<String> {
    clips::written_title(text).ok_or_else(|| "An edit needs a name.".into())
}

#[tauri::command]
pub(crate) async fn list_edits(app: AppHandle) -> CmdResult<Vec<Edit>> {
    let now = made_now(&app);
    crate::with_reads(app, move |db| db.edits(now)).await
}

/// A new, empty edit, named "Edit 1", "Edit 2" and so on. The page makes one
/// for what it then puts in it: undoing that takes the edit away too
/// (`History::made`).
#[tauri::command]
pub(crate) async fn create_edit(state: State<'_, AppState>) -> CmdResult<Edit> {
    let db = state.db.lock().unwrap();
    let now = Settings::load(&state.paths.settings()).clip_encoding();
    let taken: Vec<String> = db.edits(now).map_err(err)?.into_iter().map(|e| e.title).collect();
    let name = (1..).map(|n| format!("Edit {n}")).find(|n| !taken.contains(n)).expect("a free name");
    let edit = db.add_edit(&name).map_err(err)?;
    state.history.made(edit.id);
    Ok(edit)
}

#[tauri::command]
pub(crate) async fn get_edit(app: AppHandle, id: i64) -> CmdResult<EditView> {
    let state = app.state::<AppState>();
    let db = state.db.lock().unwrap();
    view(&app, &db, id)
}

/// Edit (any clip) `id`'s captions, on its timeline: its pieces' VODs'
/// captions where they play (`vodscribe_core::edits::clip_cues`). With `all`
/// false (captions are off), one at most: whether it has any.
#[tauri::command]
pub(crate) async fn edit_captions(
    app: AppHandle,
    id: i64,
    all: Option<bool>,
) -> CmdResult<Vec<vodscribe_core::transcript::Cue>> {
    let all = all.unwrap_or(true);
    crate::with_reads(app, move |db| {
        let pieces = db.edit_pieces(id)?;
        let mut cues = vodscribe_core::edits::clip_cues(&pieces, |vod| db.segments_played(vod, &pieces, all))?;
        if !all {
            cues.truncate(1);
        }
        Ok(cues)
    })
    .await
}

/// Edit (any clip) `id`'s transcript, on its timeline: its pieces' VODs'
/// lines where they play, each with only the words said there.
#[tauri::command]
pub(crate) async fn edit_lines(app: AppHandle, id: i64) -> CmdResult<Vec<crate::vods::Line>> {
    crate::with_reads(app, move |db| {
        let pieces = db.edit_pieces(id)?;
        let lines = vodscribe_core::edits::clip_segments(&pieces, |vod| db.segments_played(vod, &pieces, false))?;
        Ok(lines
            .into_iter()
            .map(|s| crate::vods::Line { start: s.start, end: s.end, text: s.text, speaker: None })
            .collect())
    })
    .await
}

/// Takes `from`..`to` (seconds of its timeline) out of edit `id`: the
/// pieces it reaches split at its ends and what's between goes, its cuts
/// there made a real split, as one change. All of a clip of a clip bar taken
/// out deletes it (`taking_out`).
#[tauri::command]
pub(crate) async fn remove_stretch(app: AppHandle, id: i64, from: f64, to: f64) -> CmdResult<Option<EditView>> {
    let state = app.state::<AppState>();
    let db = state.db.lock().unwrap();
    taking_out(&app, &db, id, "Stretch removed", |db| db.remove_edit_stretch(id, from, to))
}

/// Renames edit `id`, or the clip of a clip bar that's open in the editor.
#[tauri::command]
pub(crate) async fn rename_edit(app: AppHandle, id: i64, title: String) -> CmdResult<EditView> {
    let title = self::title(&title)?;
    let clip = app.state::<AppState>().db.lock().unwrap().is_snippet(id).map_err(err)?;
    let label = if clip == Some(true) { "Clip renamed" } else { "Edit renamed" };
    changing(&app, id, label, |db| db.rename_edit(id, &title))
}

/// Deletes edit `id`, and its video if it was rendered; the clips on its
/// clip bar go with it, as a VOD's do, and the transcription started from it
/// ends, its lines so far kept.
#[tauri::command]
pub(crate) async fn delete_edit(app: AppHandle, state: State<'_, AppState>, id: i64) -> CmdResult<()> {
    let gone = {
        let db = state.db.lock().unwrap();
        let files = |gone: &EditGone| let_go_files(&state.paths, id, gone);
        let giving = |clip| state.clips.is_giving(clip);
        let gone = delete_edit_in(&db, id, &[], giving, files, |clip| state.clips.stop(clip)).map_err(err)?;
        state.history.forget(Doc::Edit(id));
        crate::vods::cancel_asked_by(&app, &db, id, |_| true);
        gone
    };
    after_delete(&app, id, gone);
    Ok(())
}

/// Deletes edit `id` as `delete_edit` does, but for its history, which has
/// the way back: undo took out what it was made for (`history::goes`), and
/// holds the history as it calls this. The files of the clips held for that
/// way back stay (`clips::keep_for_redo`); if that can't be listed, so does the
/// edit, empty, with the clips still held. Those clips' pictures stay as well,
/// till the next start (`clips::tidy_pictures`), and the page has heard that
/// they're gone (`clips::take_off`). What it had asked to be transcribed, paused
/// or failed by now, ends as there.
pub(crate) fn remove(app: &AppHandle, db: &Db, id: i64) -> Result<()> {
    let state = app.state::<AppState>();
    let kept = crate::clips::keep_for_redo(app, db, &db.bar_clips(id)?)?;
    let files = |gone: &EditGone| let_go_files(&state.paths, id, gone);
    let giving = |clip| state.clips.is_giving(clip);
    let mut gone = delete_edit_in(db, id, &kept, giving, files, |clip| state.clips.stop(clip))?;
    gone.clips.retain(|(clip, _)| !kept.contains(&clip.id));
    crate::vods::cancel_asked_by(app, db, id, |_| true);
    after_delete(app, id, gone);
    Ok(())
}

/// What's left of edit `id` once it's gone from the library (`gone`), its
/// files with it: its render stopped, the rest of each of its clips deleted,
/// and the page told.
fn after_delete(app: &AppHandle, id: i64, gone: EditGone) {
    let state = app.state::<AppState>();
    // Its render stops (one that ends now finds it gone, and deletes its file).
    state.clips.cancel(id);
    // The rest of each clip, as `clips::remove` does for one.
    for (clip, handed_out) in gone.clips {
        crate::clips::after_delete(app, clip.id, clip.file_path, handed_out);
    }
    crate::page::emit(app, "edit-removed", id);
}

/// What `delete_edit` takes away with an edit: its video's file, whether
/// that was dragged out (handed out to another app, or being so now), and the
/// clips that were on its clip bar, each with whether its file was; no file where that itself
/// went to another app (`clips::file_to_let_go`), or stays for a redo.
pub(crate) struct EditGone {
    pub file: Option<String>,
    pub handed_out: bool,
    pub clips: Vec<(vodscribe_core::db::Clip, bool)>,
}

/// Deletes the files of edit `id`, being deleted, and of the clips on its bar
/// (`clips::let_go_files`).
pub(crate) fn let_go_files(paths: &vodscribe_core::Paths, id: i64, gone: &EditGone) {
    crate::clips::let_go_files(paths, id, gone.file.as_deref(), gone.handed_out);
    for (clip, handed_out) in &gone.clips {
        crate::clips::let_go_files(paths, clip.id, clip.file_path.as_deref(), *handed_out);
    }
}

/// What `delete_edit` does in the library: edit `id` deleted with the clips
/// on its clip bar, in one transaction (all of it goes, or none of it does),
/// then `stop` given each clip's id (its file being made is stopped). An
/// error if it isn't an edit.
///
/// The names of one being dragged out now (`giving`, of its id) stay, as a
/// clip's do (`clips::after_delete`): asked here, under the library's lock, as
/// that drag may be over, and its names taken, once the library is let go of.
///
/// `files` deletes their files before that (`let_go_files`), but those of the
/// clips `kept`, listed to stay (`clips::keep_for_redo`), the clips off
/// their bar by then: killed in between, the edit is still there, to delete
/// again, and the next start deletes the clips with what's left of their
/// files (`clips::tidy_at_start`). Files left once the library had none of
/// this would stay for good, as nothing would say whose they are.
pub(crate) fn delete_edit_in(
    db: &Db,
    id: i64,
    kept: &[i64],
    giving: impl Fn(i64) -> bool,
    files: impl Fn(&EditGone),
    stop: impl Fn(i64),
) -> Result<EditGone> {
    let gone = db.atomically(|db| {
        anyhow::ensure!(db.is_edit(id)?, "That isn't an edit.");
        // (Only its file: how clips are made now doesn't come into it.)
        let file = db.edit(id, ClipEncoding::default())?.and_then(|e| e.file_path);
        let file = crate::clips::file_to_let_go(db, id, file)?;
        let handed_out = db.edit_handed_out(id)? || giving(id);
        let mut clips = Vec::new();
        for mut clip in db.bar_clips(id)? {
            let out = db.clip_handed_out(clip.id)? || giving(clip.id);
            let file = clip.file_path.filter(|_| !kept.contains(&clip.id));
            clip.file_path = crate::clips::file_to_let_go(db, clip.id, file)?;
            db.hide_clip(clip.id)?;
            clips.push((clip, out));
        }
        Ok(EditGone { file, handed_out, clips })
    })?;
    files(&gone);
    db.atomically(|db| {
        gone.clips.iter().try_for_each(|(clip, _)| db.delete_clip(clip.id))?;
        db.delete_edit(id)
    })?;
    for (clip, _) in &gone.clips {
        stop(clip.id);
    }
    Ok(gone)
}

/// Puts a copy of clip `clip_id` in edit `edit_id` as a group, at `index`
/// (or last): shown as one, its pieces as the clip has them. It's the
/// edit's own from then on.
#[tauri::command]
pub(crate) async fn add_to_edit(
    app: AppHandle,
    edit_id: i64,
    clip_id: i64,
    index: Option<usize>,
) -> CmdResult<EditView> {
    changing(&app, edit_id, "Piece added", |db| {
        db.revision(edit_id)?.context("That edit is gone.")?;
        db.add_group(edit_id, clip_id, index).map(|_| ())
    })
}

/// Puts `start`..`end` of VOD `vod_id` in edit `edit_id`, at `index` (or
/// last), named `title` (a clip's it was), or for what's said in it as a clip
/// would be.
#[tauri::command]
pub(crate) async fn add_range_to_edit(
    app: AppHandle,
    edit_id: i64,
    vod_id: i64,
    start: f64,
    end: f64,
    title: Option<String>,
    index: Option<usize>,
) -> CmdResult<EditView> {
    let title = title.as_deref().and_then(clips::written_title);
    changing(&app, edit_id, "Piece added", |db| {
        db.revision(edit_id)?.context("That edit is gone.")?;
        db.vod(vod_id)?.context("That VOD is gone.")?;
        let title = match title {
            Some(title) => title,
            None => clips::title(&db.words_between(vod_id, start, end)?, start),
        };
        db.add_piece(edit_id, vod_id, (start, end), &title, index)
    })
}

/// Puts `items` (several things picked) in edit `edit_id`, in their order,
/// as one change undo takes back whole: on its clip bar if `bar`, else on its
/// timeline at `index` of its top level (or last). The clips put on the bar
/// are queued to be made; one that was off it (`Db::put`) only if it isn't
/// made yet, failed, or was made otherwise than clips are made now
/// (`clips::again`).
#[tauri::command]
pub(crate) async fn put_in_edit(
    app: AppHandle,
    edit_id: i64,
    items: Vec<edits::Put>,
    bar: bool,
    index: Option<usize>,
) -> CmdResult<EditView> {
    let onto = if bar { edits::Onto::Bar } else { edits::Onto::Timeline(index) };
    let label = match (bar, items.len()) {
        (true, 1) => "Clip added",
        (true, _) => "Clips added",
        (false, 1) => "Piece added",
        (false, _) => "Pieces added",
    };
    let now = made_now(&app);
    let mut unmade = Vec::new();
    let view = changing(&app, edit_id, label, |db| {
        for id in db.put(edit_id, &items, onto)? {
            let clip = db.clip(id)?.context("That clip is gone.")?;
            if clip.status == ClipStatus::Waiting || crate::clips::again(db, &clip, now)? {
                unmade.push(id);
            }
        }
        Ok(())
    })?;
    let state = app.state::<AppState>();
    let db = state.db.lock().unwrap();
    for id in unmade {
        state.clips.queue_once(&db, id);
    }
    Ok(view)
}

#[tauri::command]
pub(crate) async fn move_piece(app: AppHandle, id: i64, index: usize) -> CmdResult<EditView> {
    let edit = edit_of(&app, id)?;
    changing(&app, edit, "Piece moved", |db| db.move_piece(id, index))
}

/// Trims piece `id` to `start`..`end` of its VOD; `held`, by a key held down
/// since the trim before (`history::Moved`).
#[tauri::command]
pub(crate) async fn trim_piece(
    app: AppHandle,
    id: i64,
    start: f64,
    end: f64,
    held: Option<bool>,
) -> CmdResult<EditView> {
    let edit = edit_of(&app, id)?;
    let moved = Some(Moved { id, held: held.unwrap_or(false) });
    changing_moved(&app, edit, "Piece resized", moved, |db| db.set_piece_range(id, start, end))
}

/// Resizes group `id` (a clip put in an edit) without opening it: its `side`
/// moved to `at` seconds of the VOD of `piece`, the piece with that end
/// (`EditPiece::group`'s `ends`); `held` as `trim_piece`'s.
#[tauri::command]
pub(crate) async fn resize_group(
    app: AppHandle,
    id: i64,
    side: edits::Side,
    piece: i64,
    at: f64,
    held: Option<bool>,
) -> CmdResult<EditView> {
    let edit = edit_of(&app, id)?;
    let moved = Some(Moved { id, held: held.unwrap_or(false) });
    changing_moved(&app, edit, "Piece resized", moved, |db| db.resize_group(id, side, piece, at))
}

/// Splits piece `id` in two at `at` seconds of its VOD. No control does
/// this now (a delete between cuts splits pieces); the e2e tests make
/// pieces with it.
#[tauri::command]
pub(crate) async fn split_piece(app: AppHandle, id: i64, at: f64) -> CmdResult<EditView> {
    let edit = edit_of(&app, id)?;
    changing(&app, edit, "Piece split", |db| {
        if !db.split_piece(id, at)? {
            anyhow::bail!("That's not inside the piece.");
        }
        Ok(())
    })
}

/// Takes piece (or group) `id` out of its edit; the last one of a clip of a
/// clip bar deletes the clip (`taking_out`).
#[tauri::command]
pub(crate) async fn remove_piece(app: AppHandle, id: i64) -> CmdResult<Option<EditView>> {
    let edit = edit_of(&app, id)?;
    let state = app.state::<AppState>();
    let db = state.db.lock().unwrap();
    taking_out(&app, &db, edit, "Piece removed", |db| db.remove_piece(id))
}

/// Takes several things out of edit `id` at once (selected on its timeline
/// and its clip bar), as one change: the stretches `stretches` (seconds of
/// its timeline, as `remove_stretch` takes one) and the pieces `pieces` (as
/// `remove_piece`), `Db::remove_from_edit`, then the clips `clips` of its
/// clip bar (as `delete_clip`). With `cut` (Ctrl+X, copied just before),
/// those clips are held for the cut's pastes as `clips::cut_clips` holds them.
/// All of a clip of a clip bar taken out deletes it (`taking_out`).
#[tauri::command]
pub(crate) async fn remove_from_edit(
    app: AppHandle,
    id: i64,
    pieces: Vec<i64>,
    stretches: Vec<(f64, f64)>,
    clips: Vec<i64>,
    cut: Option<bool>,
) -> CmdResult<Option<EditView>> {
    let cut = cut.unwrap_or(false);
    let label = match (pieces.len() + stretches.len(), clips.len()) {
        (0, 1) if cut => crate::clips::CUT.0,
        (0, _) if cut => crate::clips::CUT.1,
        (0, 1) => "Clip deleted",
        (0, _) => "Clips deleted",
        (1, 0) => "Piece removed",
        (_, 0) => "Pieces removed",
        _ => "Pieces and clips removed",
    };
    let files = if cut { crate::clipboard::copied_files(&app) } else { Vec::new() };
    let (mut gone, mut held, mut kept) = (Vec::new(), Vec::new(), Vec::new());
    let state = app.state::<AppState>();
    let db = state.db.lock().unwrap();
    let given = taking_out(&app, &db, id, label, |db| {
        db.remove_from_edit(id, &stretches, &pieces)?;
        for clip in clips {
            // Only a clip of this edit's own clip bar.
            match db.clip(clip)? {
                Some(c) if c.bar != Some(vodscribe_core::db::ClipBar::Edit { id }) => {}
                Some(c) if crate::clips::held_by(&c, &files) => {
                    db.hide_clip(clip)?;
                    held.push(clip);
                }
                Some(c) if crate::clips::only_copy(db, &c)? => {
                    db.hide_clip(clip)?;
                    kept.push(clip);
                }
                Some(_) => gone.extend(crate::clips::delete_in(db, clip)?),
                None => {}
            }
        }
        anyhow::Ok(())
    })?;
    // Once it's all made, as one part refused takes the others back. Held with
    // the library's lock still taken, as `clips::cut_clips` holds them: an
    // undo or a copy in between would find them hidden and not held.
    crate::clipboard::hold(&app, &held);
    for &clip in &held {
        crate::clips::emit(&app, &db, clip);
    }
    crate::clips::taken_off(&app, &db, gone, &kept);
    Ok(given)
}

/// Renders edit `id` (after any being rendered); shown as rendering from
/// now, so it isn't asked for twice. Asked again while it waits, once is enough.
#[tauri::command]
pub(crate) async fn render_edit_now(app: AppHandle, state: State<'_, AppState>, id: i64) -> CmdResult<()> {
    // Waiting already: nothing to do (it renders the edit as it is when its
    // turn comes). Asked first, as `queue_once` answers only after the status
    // below is written and sent. One running renders the edit as it was, so
    // it's queued again.
    if state.clips.is_waiting(id) {
        return Ok(());
    }
    // Shown as rendering before it's queued: its render could otherwise end
    // first, and be shown as rendering after.
    let db = state.db.lock().unwrap();
    db.set_edit_render(id, ClipStatus::Cutting, None, None, None).map_err(err)?;
    emit(&app, &db, id);
    state.clips.queue_once(&db, id);
    Ok(())
}

/// Stops edit `id`'s render, and the one asked for since, if it was, as
/// Cancel in the list of jobs does (`Cutter::cancel_job`): an edit is as it
/// was before (`unasked`), its video the one it had; a clip open in the
/// editor says it was canceled.
#[tauri::command]
pub(crate) async fn stop_render(app: AppHandle, state: State<'_, AppState>, id: i64) -> CmdResult<()> {
    state.clips.cancel_job(&app, id);
    Ok(())
}

/// Edit `id`'s rendered video, and the name it's handed out by: its title. The
/// caller's to note as handed out: as it's shown, or once another app has it
/// (`dropped_on_another`).
fn handed_out(app: &AppHandle, db: &Db, id: i64) -> CmdResult<(PathBuf, String)> {
    let paths = &app.state::<AppState>().paths;
    let format = Settings::load(&paths.settings()).clip_encoding().format();
    let edit = db.edit(id, made_now(app)).map_err(err)?.ok_or("That edit is gone.")?;
    let path = PathBuf::from(edit.file_path.ok_or("This edit isn't rendered yet.")?);
    if !path.is_file() {
        return Err(match gone::is_gone(paths, &path) {
            true => "The edit's video is gone. Render it again.".into(),
            false => "The edit's video isn't there. Its disk may not be connected.".into(),
        });
    }
    let name = crate::clips::as_file(&crate::clips::drag_name(db, format, id), &path);
    Ok((path, name))
}

/// Edit `id`'s video as a drag of several rows hands it out
/// (`vods::drag_entries`), and the name it goes by; None unless it's rendered
/// now: with a render under way or failed, its file is the one before. As a
/// clip's (`clips::hand_out_held`), so never a copy: on a disk that takes no hard
/// links, copying each whole held the library meanwhile. Under no name in
/// `used` (`clips::unused`).
pub(crate) fn linked_out(app: &AppHandle, id: i64, used: &[String]) -> Option<(String, PathBuf)> {
    let state = app.state::<AppState>();
    let format = Settings::load(&state.paths.settings()).clip_encoding().format();
    let db = state.db.lock().unwrap();
    let file = PathBuf::from(db.clip(id).ok()??.file_path?);
    let name = crate::clips::as_file(&crate::clips::drag_name(&db, format, id), &file);
    let name = crate::clips::unused(&name, used);
    match crate::clips::hand_out_held(app, &db, id, &name, Duration::from_secs(5))? {
        crate::clips::Made::Ready(given) => Some((name, given)),
        _ => None,
    }
}

/// A drag of edits `ids`' videos went to another app. (Its own file, where no
/// name could be made, is noted as the drag begins. A render since has given
/// the edit another, which no app has: it's not noted as gone itself.)
pub(crate) fn dropped_on_another(app: &AppHandle, ids: &[i64]) {
    let state = app.state::<AppState>();
    let db = state.db.lock().unwrap();
    for &id in ids {
        crate::clips::note_given(app, &db, move |db| db.hand_out_edit(id));
    }
}

/// Shows edit `id`'s video in the system file manager, under its title
/// (`clips::shown`): from there it's the user's to take.
#[tauri::command]
pub(crate) async fn show_edit(app: AppHandle, id: i64) -> CmdResult<()> {
    let of = move |app: &AppHandle, db: &Db| handed_out(app, db, id);
    // Named and noted under one hold: a render recorded in between would
    // delete the name before it's shown (`clips::hand_out`).
    let note = move |app: &AppHandle, db: &Db, given: &Path| {
        let (paths, given) = (app.state::<AppState>().paths.clone(), given.to_path_buf());
        crate::clips::note_given(app, db, move |db| crate::clips::hand_out(db, &paths, id, &given));
        Ok(())
    };
    crate::clips::show(app, id, of, note).await
}

/// Starts dragging edit `id`'s video out of the window, as for a clip
/// (`clips::drag_clip`), `drag` the page's number for it, which comes back
/// with its end; an MP4 is watched for DaVinci Resolve as a clip's is
/// (resolve.rs). False if it didn't begin, the button up first.
#[tauri::command]
pub(crate) async fn drag_edit(
    app: AppHandle,
    window: crate::WebviewWindow,
    id: i64,
    drag: Option<u64>,
) -> CmdResult<bool> {
    // Being handed out from before its name is made till the drag is over: a
    // render ending meanwhile leaves the name, which the drop may yet take
    // (`clips::let_go_make`).
    let giving = std::sync::Mutex::new(Some(app.state::<AppState>().clips.giving(&[id])));
    // Named under the library's lock, as a clip's is (`clips::hand_out_made`):
    // a delete in between left a name made after it had looked for them, a
    // full-size file nothing removed.
    let (path, name) = {
        let state = app.state::<AppState>();
        let db = state.db.lock().unwrap();
        let (file, name) = handed_out(&app, &db, id)?;
        let path = crate::clips::linked_out(&state.paths, id, &file, &name);
        // Its own video, where no name could be made, is noted as handed out
        // now, as a clip's is: a render ending before the drop would otherwise
        // delete it from under the app that has it.
        if path == file {
            crate::clips::note_given(&app, &db, move |db| db.hand_out_clip_file(id));
            (path, name)
        } else {
            let name = path.file_name().map_or(name, |n| n.to_string_lossy().into_owned());
            (path, name)
        }
    };
    let settings = Settings::load(&app.state::<AppState>().paths.settings());
    let resolve = crate::resolve::Watch::new(crate::resolve::applies(&settings, &[name.as_str()]));
    let taken = move || dropped_on_another(&app, &[id]);
    let names = vec![crate::clips::Outgoing { name, job: None, own: false }];
    let file = move |_| Some(crate::clips::Made::Ready(path.clone()));
    let dropped = move |out_now: bool| {
        if !out_now {
            giving.lock().unwrap().take();
        }
    };
    crate::clips::drag_file(window, drag, names, file, None, resolve, taken, dropped, || {}).await
}

/// Edit `id`'s picture: its first piece's first frame (a JPEG), or failing
/// that (its footage isn't here yet) its VOD's thumbnail; empty if neither.
#[tauri::command]
pub(crate) async fn edit_thumb(app: AppHandle, id: i64) -> CmdResult<tauri::ipc::Response> {
    let bytes = tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let (source, thumb) = {
            let db = state.db.lock().unwrap();
            let pieces = pieces(&app, &db, id).ok().unwrap_or_default();
            let Some((p, (a, b))) = pieces.iter().find_map(|p| Some((p, *p.spans().first()?))) else {
                return Vec::new();
            };
            // Only its start needs to be here (a section may hold no more).
            let source = crate::footage::find(&app, &db, p.vod_id, a, b.min(a + 1.0)).map(|s| (s.path, a - s.offset));
            (source, db.vod(p.vod_id).ok().flatten().and_then(|v| v.thumb).filter(|t| !t.is_empty()))
        };
        let frame = source
            .zip(tools::find_ffmpeg(&state.paths.bin()))
            .and_then(|((path, at), ffmpeg)| vodscribe_core::local::frame(&ffmpeg, &path, at, 320).ok());
        frame.or_else(|| std::fs::read(state.paths.source_thumb(&thumb?)).ok()).unwrap_or_default()
    })
    .await
    .map_err(err)?;
    Ok(tauri::ipc::Response::new(bytes))
}

#[cfg(test)]
mod tests;
