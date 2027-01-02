//! Clips (`vodscribe_core::clips`): the commands the interface makes and
//! changes them with, and the queue that cuts their files, one at a time. A
//! clip is cut from its VOD's footage, as an edit is rendered from it
//! (`footage::find`): the VOD's file where it plays from one here, or else a
//! section of it downloaded into its footage folder and kept there while
//! clips use it, so a clip made a little longer, or put in an edit, needs no
//! new download.
//!
//! Clip files live in the library, each named by its clip's id and which
//! make it is (`Paths::clip_make`): a clip whose range or encoding changes
//! is made again as a new file, and the one before goes unless another app
//! was given it. The name a clip goes by elsewhere (`drag_name`) is given when it
//! is dragged out, copied or shown: a second name for the file, in a folder
//! beside it (`handed_out`, `Paths::clip_names`), which goes with the clip.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use serde::Serialize;
use tauri::{Emitter, Manager, State};
use vodscribe_core::asked::Queue;
use vodscribe_core::db::{Clip, ClipBar, ClipStatus, Db, Mark, MarkDoc, Vod};
use vodscribe_core::edits::{Before, Ends, MarkAt, Side, place_marks, source_at};
use vodscribe_core::footage::Source;
use vodscribe_core::given::{names_in, same_file};
use vodscribe_core::homes::{Folders, Home};
use vodscribe_core::settings::{ClipEncoding, ClipFormat, ClipQuality, Settings};
use vodscribe_core::time::Flicks;
use vodscribe_core::{clips, gone, tools};

use crate::AppHandle;
use crate::drag_source::{Ending, ReleasedEarly};
use crate::files::{delete_file, delete_leftovers, writing};
use crate::history::{self, Doc, Moved};
use crate::jobs::Jobs;
use crate::{AppState, CmdResult, err};

/// How often a cut's progress is sent.
const PROGRESS_EVERY: Duration = Duration::from_millis(250);

/// Clips made one at a time, by id (`jobs`): snippets cut, edits rendered
/// (`edits::render_edit`), one encode at a time between them.
pub(crate) struct Cutter {
    jobs: Jobs<i64>,
    /// VODs being removed: their clips still queued aren't cut (the rows go
    /// last, after the transcript and chat, which can take a while).
    removing: Arc<Mutex<HashSet<i64>>>,
    /// Clips and edits canceled while being made (`cancel_job`): shown as
    /// canceled once their job has ended.
    canceled: Arc<Mutex<HashSet<i64>>>,
    /// Clips pasted from a copy whose file was made: given a copy of that
    /// file when their turn comes, rather than made again (`copy_file`). Each
    /// is here till the app quits: a paste undone and redone has no file again
    /// (`awaits`). Nothing takes the library while it holds this, as `awaits`
    /// takes this with the library held.
    copies: Arc<Mutex<HashMap<i64, crate::clipboard::CopiedFile>>>,
    /// Clips made only for a drag out of the window, let go on another app
    /// and not yet handed over: listed with the jobs (`job_list`), which
    /// leaves out those still in the window's drag, or over. Each with how
    /// many such drags it's in: the same clip can be dragged out again while
    /// the first still hands it over.
    out: Mutex<HashMap<i64, usize>>,
    /// Clips (and edits) a drag out of the window is handing out, each with
    /// how many such drags: the names it gives may yet be taken by the app
    /// it's let go on (`DragOut::taken`), so a remake leaves them (`giving`).
    giving: Arc<Mutex<HashMap<i64, usize>>>,
    /// What each clip a drag out of the window is handing out is made in, if
    /// its making begins before that drag is over (`promise`). Taken after
    /// `making`.
    promised: Mutex<HashMap<i64, ClipEncoding>>,
    /// The clip (or edit) being made, once what it's made in is settled
    /// (`encoding_to_make`, or the file a pasted one is given a copy of),
    /// whatever Settings › Encoding says since. Taken before `copies`.
    making: Arc<Mutex<Option<Making>>>,
    /// Held while a clip's (or an edit's) file is copied for Show in folder
    /// (`shown`).
    showing: Mutex<()>,
    /// Pictures of clips to make again (`picture_again`), a listing's at a
    /// time: each clip's id and its file.
    pictures: Jobs<Vec<(i64, String)>>,
    /// The clips' files whose picture has been tried again since the app
    /// started (`picture_again`): one that failed isn't tried at each listing.
    pictured: Mutex<HashSet<String>>,
}

/// A clip (or edit) being made (`Cutter::making`).
struct Making {
    id: i64,
    format: ClipFormat,
    /// What it's made of (`Db::made_of`), and with; none for a copy.
    of: Option<(String, ClipEncoding)>,
}

impl Cutter {
    pub(crate) fn new() -> Self {
        Self {
            jobs: Jobs::new(),
            removing: Arc::default(),
            canceled: Arc::default(),
            copies: Arc::default(),
            out: Mutex::default(),
            giving: Arc::default(),
            promised: Mutex::default(),
            making: Arc::default(),
            showing: Mutex::default(),
            pictures: Jobs::new(),
            pictured: Mutex::default(),
        }
    }

    /// Clips `ids`, dragged out of the window, were let go on another app
    /// (`out_now`), or that drag, let go there, is over (not).
    pub(crate) fn dragged_out(&self, ids: &[i64], out_now: bool) {
        let mut out = self.out.lock().unwrap();
        for &id in ids {
            if out_now {
                *out.entry(id).or_default() += 1;
            } else if let Some(drags) = out.get_mut(&id) {
                *drags -= 1;
                if *drags == 0 {
                    out.remove(&id);
                }
            }
        }
    }

    /// Whether clip `id`, made only for a drag out, was let go on another app
    /// and is still being handed over (`dragged_out`).
    pub(crate) fn is_out(&self, id: i64) -> bool {
        self.out.lock().unwrap().contains_key(&id)
    }

    /// Clips (or an edit) `ids` are being handed out by a drag out of the
    /// window, until the guard is dropped, as its drag ends.
    pub(crate) fn giving(&self, ids: &[i64]) -> Giving {
        Giving::of(&self.giving, ids)
    }

    /// As `giving`, for clips that may not be made yet, named as `now` has
    /// them made (`format_of`): one whose making begins before the drag is
    /// over is made so, whatever Settings › Encoding says by then. Finder and
    /// Explorer name the file as the drag did, and DaVinci Resolve is given it
    /// or not by that name.
    fn promise(&self, ids: &[i64], now: ClipEncoding) -> Giving {
        // Held, so that a make settles its encoding before this or after it.
        let _making = self.making.lock().unwrap();
        let mut promised = self.promised.lock().unwrap();
        promised.retain(|&id, _| self.is_giving(id));
        for &id in ids {
            promised.entry(id).or_insert(now);
        }
        self.giving(ids)
    }

    /// What clip `id` is to be made in for the drag handing it out, if one is
    /// (`promise`).
    fn promised(&self, id: i64) -> Option<ClipEncoding> {
        let promised = self.promised.lock().unwrap();
        promised.get(&id).copied().filter(|_| self.is_giving(id))
    }

    /// Whether a drag out of the window is handing out clip (or edit) `id`'s
    /// file (`giving`).
    pub(crate) fn is_giving(&self, id: i64) -> bool {
        self.giving.lock().unwrap().contains_key(&id)
    }

    /// The format clip `id`'s file will be in: the one it's being made in; if
    /// it isn't yet, that of the file it's to be given a copy of (`copies`),
    /// while it has none of its own (`lacks_file`); or else the one it's to be
    /// made in for a drag (`promised`), or `now`, Settings › Encoding's, read
    /// before this asks (a make's own read of it holds `making`, so a drag
    /// that read a later choice finds the make's).
    fn format_of(&self, db: &Db, id: i64, now: ClipFormat) -> ClipFormat {
        let making = self.making.lock().unwrap();
        if let Some(making) = making.as_ref().filter(|making| making.id == id) {
            return making.format;
        }
        let copies = self.copies.lock().unwrap();
        let copied = copies.get(&id).filter(|_| lacks_file(db, id)).and_then(copied_format);
        copied.or_else(|| self.promised(id).map(|encoding| encoding.format())).unwrap_or(now)
    }

    /// Whether a drag out of the window is handing out any (`giving`).
    pub(crate) fn is_giving_any(&self) -> bool {
        !self.giving.lock().unwrap().is_empty()
    }

    /// Starts cutting, once the app's state is in place, beginning with the
    /// clips left unfinished when the app last stopped and the edits left
    /// rendering, in the order they were asked (`Db::ordered_as_asked`:
    /// those with no place, the clips then the edits, after). `folders` are
    /// the library's, as this start found them.
    pub(crate) fn run(&self, app: AppHandle, folders: &Folders) -> Result<()> {
        let removing = self.removing.clone();
        let canceled = self.canceled.clone();
        let copies = self.copies.clone();
        let making = self.making.clone();
        let news = app.clone();
        self.jobs.watch(move || crate::job_list::changed(&news));
        let unfinished = {
            let state = app.state::<AppState>();
            let db = state.db.lock().unwrap();
            tidy_at_start(&state.paths, folders, &db)?;
            crate::clipboard::hold_for_pastes(&app, &db);
            // (One off its bar is here for a clip pasted from it, not to be made.)
            let clips = db.unfinished_clips()?.into_iter().filter(|c| c.shown).map(|c| c.id);
            let left: Vec<i64> = clips.chain(db.unfinished_renders()?).collect();
            db.ordered_as_asked(Queue::Render, left, |&id| id)
        };
        tidy_pictures(&folders.of(Home::clip_thumbs), &app.state::<AppState>().db);
        let picturing = app.clone();
        self.pictures.run("clip pictures", move |clips, stop| make_pictures(&picturing, clips, stop))?;
        let settling = app.clone();
        self.jobs.run_ended(
            "clips",
            move |id, stop| {
                crate::job_list::begun(&app, crate::job_list::Queue::Render, id);
                // A pasted clip whose copy had its file, and which has none of
                // its own: a copy of that, if it's still the same. Failed or
                // canceled, or undone and redone, it's given that again, which
                // a cut holds till then (`awaits`).
                let lacks = lacks_file(&app.state::<AppState>().db.lock().unwrap(), id);
                let copy = {
                    let mut making = making.lock().unwrap();
                    let copy = copies.lock().unwrap().get(&id).filter(|_| lacks).cloned();
                    *making = copy.as_ref().and_then(copied_format).map(|format| Making { id, format, of: None });
                    copy
                };
                let copied = copy.is_some_and(|file| {
                    crate::clipboard::copy_file(&app, id, &file, stop).unwrap_or_else(|e| {
                        eprintln!("clip {id}: copying its file: {e:#}");
                        false
                    })
                });
                if !copied {
                    make(&app, id, stop, &removing);
                }
                *making.lock().unwrap() = None;
            },
            // Canceled while it was being made (`cancel_job`): shown so now it
            // has stopped. Taken as the job ends, under the queue's lock, so a
            // cancel as it ends either finds it running and marks it, or doesn't.
            move |id| canceled.lock().unwrap().remove(id),
            move |id, canceled| {
                if canceled {
                    settle_canceled(&settling, id);
                }
            },
        )?;
        // In their places already.
        for id in unfinished {
            self.jobs.push(id);
        }
        Ok(())
    }

    /// Queues clip (or edit) `id` last, its place kept in `db` (`Db::keep_place`)
    /// for a start after a quit; with the library held, as its state was
    /// just written.
    pub(crate) fn queue(&self, db: &Db, id: i64) {
        self.jobs.push(id);
        db.keep_place(Queue::Render, id);
    }

    /// Whether no picture is being made again, or waits to be (`picture_again`).
    #[cfg(test)]
    pub(crate) fn pictures_idle(&self) -> bool {
        self.pictures.snapshot() == (None, Vec::new())
    }

    /// Ends the queues for good (`Jobs::close`).
    #[cfg(test)]
    pub(crate) fn close(&self) {
        self.jobs.close();
        self.pictures.close();
    }

    /// Clip `id`, just pasted, is to be given a copy of `file` when its turn
    /// comes (queue it after), not made: the copy's file, made already.
    pub(crate) fn copy_file(&self, id: i64, file: crate::clipboard::CopiedFile) {
        self.copies.lock().unwrap().insert(id, file);
    }

    /// Whether a clip pasted is still to be given a copy of `file`
    /// (`copy_file`): one that has no file, waiting its turn, being given it,
    /// failed, canceled or redone. One deleted, its paste undone, isn't.
    pub(crate) fn awaits(&self, db: &Db, file: &Path) -> bool {
        self.copies.lock().unwrap().iter().any(|(&id, copy)| copy.path == file && lacks_file(db, id))
    }

    /// Queues clips `ids`, just made: in the clip bar (`shown`), last; made
    /// only to be dragged out of the window, first, ahead of those waiting,
    /// in their order, since the drag waits for their files (the one being
    /// made goes on: one encode at a time).
    pub(crate) fn queue_made(&self, db: &Db, ids: &[i64], shown: bool) {
        if shown {
            for &id in ids {
                self.queue(db, id);
            }
        } else {
            for &id in ids.iter().rev() {
                self.queue_first(db, id);
            }
        }
    }

    /// Queues, of the clips `given` to C or a drag that asked for them, those
    /// `asked` to be made just now, and any other still to be made that no job
    /// has (`queue_made`): one left so as something went wrong, a write the
    /// library refused say, would else wait till the next start.
    fn queue_given(&self, db: &Db, given: &[Clip], asked: Vec<i64>, shown: bool) {
        let mut ids = asked;
        for clip in given {
            if !ids.contains(&clip.id) && self.is_left(clip) {
                ids.push(clip.id);
            }
        }
        self.queue_made(db, &ids, shown);
    }

    /// Whether `clip`, as the library has it now, is still to be made and no
    /// job has it: none waits, and none is making it (one stopped makes nothing).
    fn is_left(&self, clip: &Clip) -> bool {
        unmade(clip.status) && !self.jobs.is_wanted(|&j| j == clip.id)
    }

    /// Queues clip `id` first, or moves it there if it's waiting: first in
    /// `db` too. After its job running, if it is: that one may have made its
    /// file already, before what it's asked for again for.
    pub(crate) fn queue_first(&self, db: &Db, id: i64) {
        self.queue_once(db, id);
        self.jobs.push_front(id, |&j| j == id);
        // Moved or added (not the one running, which it leaves).
        if self.jobs.is_waiting(|&j| j == id) {
            db.keep_place_first(Queue::Render, id);
        }
    }

    /// Queues clip `id` unless it's waiting already; once is enough, and
    /// it keeps its place.
    pub(crate) fn queue_once(&self, db: &Db, id: i64) {
        if self.jobs.push_once(id, |&j| j == id) {
            db.keep_place(Queue::Render, id);
        }
    }

    /// Clip (or edit) `id`, being made, is made of `made_of` (`Db::made_of`),
    /// as it is now its footage is here.
    pub(crate) fn makes(&self, id: i64, made_of: &str) {
        if let Some(Making { of: Some((of, _)), .. }) = self.making.lock().unwrap().as_mut().filter(|m| m.id == id) {
            *of = made_of.into();
        }
    }

    /// Whether clip `id` is being made, or is to be, as it is in `db` now: a
    /// change since its making began is of nothing its file has, and it's made
    /// as clips are made `now`, or as its drag was promised it (`promise`).
    pub(crate) fn makes_it_as_it_is(&self, db: &Db, id: i64, now: ClipEncoding) -> bool {
        let wanted = self.jobs.is_wanted(|&j| j == id);
        let now = self.promised(id).unwrap_or(now);
        let making = self.making.lock().unwrap();
        let of = making.as_ref().filter(|m| wanted && m.id == id).and_then(|m| m.of.as_ref());
        of.is_some_and(|(made_of, encoding)| *encoding == now && db.is_made_of(id, made_of).unwrap_or(false))
    }

    /// Whether clip `id` is waiting its turn.
    pub(crate) fn is_waiting(&self, id: i64) -> bool {
        self.jobs.is_waiting(|&j| j == id)
    }

    /// Takes clip `id` out of the queue, and stops it if it's being made
    /// (both, if it was asked for again meanwhile), as it's deleted: what it
    /// then shows is `cancel_job`'s.
    pub(crate) fn cancel(&self, id: i64) {
        self.jobs.take_waiting(|&j| j == id);
        self.jobs.stop_running(|&j| j == id);
    }

    /// Stops the cut of a clip of VOD `vod_id`, if one's being cut, and cuts
    /// none of its others (its VOD is being deleted: a download from its site
    /// could take a while).
    pub(crate) fn stop_vod(&self, db: &Db, vod_id: i64) {
        self.removing.lock().unwrap().insert(vod_id);
        self.jobs.stop_running(|&id| on_bar_of(db, id, vod_id));
    }

    /// VOD `vod_id`'s removal is over: gone, or still there if it failed. Its
    /// clips are no longer held back, and any left to make (it stayed) are
    /// queued again rather than waiting for the next start.
    pub(crate) fn vod_removed(&self, db: &Db, vod_id: i64) {
        self.removing.lock().unwrap().remove(&vod_id);
        self.queue_left(db, &db.clips(vod_id).unwrap_or_default());
    }

    /// Queues those of `clips` left to make: ones held back, or back on their
    /// bar, which took them out of the queue as they were taken off
    /// (`hold_for_undo`, `clipboard::hold`). Even with a job running: it may
    /// have passed the clip over just now. Not one off its bar still.
    pub(crate) fn queue_left(&self, db: &Db, clips: &[Clip]) {
        let held = db.held_clips().unwrap_or_default();
        for clip in clips {
            if unmade(clip.status) && !held.contains(&clip.id) {
                self.queue_once(db, clip.id);
            }
        }
    }

    /// Stops clip `id`'s cut, if it's the one being cut.
    pub(crate) fn stop(&self, id: i64) {
        self.jobs.stop_running(|&j| j == id);
    }

    /// Cancels clip or edit `id` from the list of jobs, or by Stop where it's
    /// open (`edits::stop_render`): taken out of the queue, or stopped if it's
    /// being made (its ffmpeg ended and its part file deleted:
    /// `tools::encode`). A clip then shows it was canceled, and an edit is as
    /// it was before (`settle_canceled`): at once if it was waiting, or if no
    /// job had it though it showed as being made; once its job has ended if it
    /// was running.
    pub(crate) fn cancel_job(&self, app: &AppHandle, id: i64) {
        self.jobs.take_waiting(|&j| j == id);
        let running = self.jobs.stop_running_and_mark(
            |&j| j == id,
            |&j| {
                self.canceled.lock().unwrap().insert(j);
            },
        );
        if !running {
            settle_canceled(app, id);
        }
    }

    /// Whether clip or edit `id`, being made, was canceled from the list of
    /// jobs (`cancel_job`), its job not ended yet.
    pub(crate) fn is_canceled(&self, id: i64) -> bool {
        self.canceled.lock().unwrap().contains(&id)
    }

    /// Puts the clips and edits waiting in the order of `ids` (dragged in
    /// the list of jobs), at once and in the order the drags came; the
    /// library is told after (`keep_order`).
    pub(crate) fn reorder(&self, ids: &[i64]) {
        self.jobs.reorder(ids, |&j| j);
    }

    /// Keeps the order of the clips and edits waiting in `db`, as the queue
    /// has it now (`Db::reorder_asked`), for a start after a quit: read
    /// under the library's lock, so of two drags' writes, the last to have
    /// it writes the queue as it is after both.
    pub(crate) fn keep_order(&self, db: &Db) {
        let (_, waiting) = self.jobs.snapshot();
        if let Err(e) = db.reorder_asked(Queue::Render, &waiting) {
            eprintln!("the clips' order, kept for the next start: {e:#}");
        }
    }

    /// Whether a clip or edit is being made, or waits to be (`Jobs::busy`).
    pub(crate) fn busy(&self) -> bool {
        self.jobs.busy()
    }

    /// The clip or edit being made, if one is, and those waiting, in order.
    pub(crate) fn listed(&self) -> (Option<i64>, Vec<i64>) {
        self.jobs.snapshot()
    }
}

/// A drag out of the window handing out clips' (or an edit's) files, as
/// `Cutter::giving` counts them, or VODs' videos, as `Videos::giving` does,
/// till it's dropped.
pub(crate) struct Giving {
    giving: Arc<Mutex<HashMap<i64, usize>>>,
    ids: Vec<i64>,
}

impl Giving {
    /// `ids`, counted in `giving`.
    pub(crate) fn of(giving: &Arc<Mutex<HashMap<i64, usize>>>, ids: &[i64]) -> Self {
        let mut counts = giving.lock().unwrap();
        for &id in ids {
            *counts.entry(id).or_default() += 1;
        }
        Giving { giving: giving.clone(), ids: ids.to_vec() }
    }
}

impl Drop for Giving {
    fn drop(&mut self) {
        let mut giving = self.giving.lock().unwrap_or_else(|e| e.into_inner());
        for id in &self.ids {
            if let Some(drags) = giving.get_mut(id) {
                *drags -= 1;
                if *drags == 0 {
                    giving.remove(id);
                }
            }
        }
    }
}

/// Whether clip `id` is there and has never had a file.
fn lacks_file(db: &Db, id: i64) -> bool {
    db.clip(id).ok().flatten().is_some_and(|c| c.file_path.is_none())
}

/// What the clips' queue does with clip or edit `id`: a snippet of one
/// piece as it came is cut; one changed in the editor (more pieces,
/// groups), or a listed edit, is rendered as an edit is. A snippet that
/// needn't be made, or can't be, is neither (`edits::settled`).
fn make(app: &AppHandle, id: i64, stop: &AtomicBool, removing: &Mutex<HashSet<i64>>) {
    match crate::edits::settled(app, id, stop) {
        Ok(true) => return,
        Ok(false) => {}
        Err(e) => eprintln!("clip {id}: {e:#}"),
    }
    let snippet = is_cut(&app.state::<AppState>().db.lock().unwrap(), id);
    let made = match snippet {
        Ok(Some(true)) => cut(app, id, stop, removing),
        Ok(Some(false)) => crate::edits::render_edit(app, id, stop),
        // Gone meanwhile.
        Ok(None) => return,
        Err(e) => Err(e),
    };
    if let Err(e) = made {
        eprintln!("clip {id}: {e:#}");
        fail(app, id, &e);
    }
}

/// Whether clip or edit `id` is a snippet of one piece as it came, which is
/// cut (`cut`), not rendered; None if it's gone.
fn is_cut(db: &Db, id: i64) -> Result<Option<bool>> {
    db.is_snippet(id).map(|s| s.map(|s| s && db.edit_pieces(id).is_ok_and(|p| vodscribe_core::edits::cut_whole(&p))))
}

/// Whether a clip (or edit) at `status` is still to be made, or being made.
fn unmade(status: ClipStatus) -> bool {
    matches!(status, ClipStatus::Waiting | ClipStatus::Cutting)
}

/// What a clip or edit canceled from the list of jobs shows, unless it was
/// made meanwhile: a clip (a snippet) failed, "Canceled", so it isn't made
/// again at the next start and Clip again makes it; a listed edit as before
/// it was asked for (`edits::unasked`, as Stop render leaves it).
fn settle_canceled(app: &AppHandle, id: i64) {
    let state = app.state::<AppState>();
    let db = state.db.lock().unwrap();
    // Queued again since, it's to be made, not canceled: a clip deleted and
    // brought back by undo under its id meanwhile isn't the one canceled
    // (`history::restore` queues it).
    if state.clips.is_waiting(id) {
        return;
    }
    let Ok(Some(snippet)) = db.is_snippet(id) else { return };
    if snippet {
        if let Ok(Some(clip)) = db.clip(id)
            && unmade(clip.status)
            && db.set_edit_render(id, ClipStatus::Error, None, Some(CANCELED), None).is_ok()
        {
            crate::edits::emit(app, &db, id);
        }
    } else if let Ok(Some(edit)) = db.edit(id, crate::edits::made_now(app))
        && unmade(edit.status)
        && crate::edits::unasked(app, &db, id).is_ok()
    {
        crate::edits::emit(app, &db, id);
    }
}

/// The error a clip canceled from the list of jobs shows.
pub(crate) const CANCELED: &str = "Canceled";

/// Clip `id`'s first frame, shown while it's dragged out.
pub(crate) fn thumb_path(app: &AppHandle, id: i64) -> PathBuf {
    app.state::<AppState>().paths.clip_thumb(id)
}

/// Clip (or edit) `id`'s file `file` as it's handed out (dragged to another
/// app, shown in its folder): under `name`, the name a user knows it by
/// (`drag_name`), beside the clip's own file (`Paths::clip_names`), where
/// `put` puts it (a hard link; or a copy, moved there). Never a symbolic
/// link, which would break when the clip's file is made again. One handed out
/// before under that name is given again while it's still this file; once the
/// clip is made again (a new file) or retitled, the old name stays as it was,
/// for the editor whose project uses it, and the next hand out gets a name of
/// its own.
pub(crate) fn handed_out(
    paths: &vodscribe_core::Paths,
    id: i64,
    file: &Path,
    name: &str,
    put: impl Fn(&Path) -> std::io::Result<()>,
) -> std::io::Result<PathBuf> {
    named_in(&names_folder(paths, id)?, file, name, put)
}

/// `name`, then "name (2)", "name (3)"…
fn numbered(name: &str) -> impl Iterator<Item = String> {
    let (stem, ext) = name.rsplit_once('.').unwrap_or((name, ""));
    std::iter::once(name.to_string()).chain((2..).map(move |n| format!("{stem} ({n}).{ext}")))
}

/// `name`, or the next free after it that none of `used` is: two files of one
/// name in one drag would be one file where they land. (Whatever the case:
/// `a.mp4` is `A.mp4` on Windows and macOS.)
pub(crate) fn unused(name: &str, used: &[String]) -> String {
    let is_used = |name: &String| used.iter().any(|other| other.to_lowercase() == name.to_lowercase());
    numbered(name).find(|name| !is_used(name)).expect("a free name")
}

/// `file` under `name` in `dir`, or under the next name ("name (2)") that
/// isn't another file's, where `put` puts it.
pub(crate) fn named_in(
    dir: &Path,
    file: &Path,
    name: &str,
    put: impl Fn(&Path) -> std::io::Result<()>,
) -> std::io::Result<PathBuf> {
    for candidate in numbered(name) {
        let at = dir.join(candidate);
        if std::fs::symlink_metadata(&at).is_ok() {
            if same_file(&at, file) {
                return Ok(at);
            }
            continue;
        }
        std::fs::create_dir_all(dir)?;
        if let Err(e) = put(&at) {
            // (The folder only if it's empty: made for this name alone.)
            let _ = std::fs::remove_dir(dir);
            return Err(e);
        }
        return Ok(at);
    }
    unreachable!("names never run out")
}

/// The folder of clip `id`'s names, there or not. A link there (a library
/// from elsewhere may hold one) leads out of the clips folder: no name is
/// written through it, as none is deleted (`delete_names`).
fn names_folder(paths: &vodscribe_core::Paths, id: i64) -> std::io::Result<PathBuf> {
    let dir = paths.clip_names(id);
    if std::fs::symlink_metadata(&dir).is_ok_and(|m| !m.is_dir()) {
        return Err(std::io::Error::other(format!("{} isn't a folder", vodscribe_core::tools::shown(&dir))));
    }
    Ok(dir)
}

/// Clip (or edit) `id`'s file `file` for a drag: under `name` (`handed_out`), a
/// hard link, the same file under a second name, which takes no space. Where
/// the disk takes none, the clip's own file, never a copy: the receiver asks
/// on the main thread, and a copy of the whole clip there froze the window
/// till it was written. The caller notes which went (`hand_out`), as the
/// clip's own file is then the other app's, never deleted.
pub(crate) fn linked_out(paths: &vodscribe_core::Paths, id: i64, file: &Path, name: &str) -> PathBuf {
    handed_out(paths, id, file, name, |at| hard_link(file, at)).unwrap_or_else(|e| not_named(id, file, name, &e))
}

/// Clip `id`'s own file `file`, handed out as no `name` could be made for it.
fn not_named(id: i64, file: &Path, name: &str, e: &std::io::Error) -> PathBuf {
    eprintln!("clip {id}: handing out its file as {name}: {e}");
    file.to_path_buf()
}

/// A copy of clip (or edit) `id`'s file `file`, to be given `name`, beside
/// that name till it is (core clips.rs `delete_left` deletes one cut short by
/// a crash): so one that isn't whole is never handed out. Its time is kept,
/// so it's known as this file.
fn copied_beside(paths: &vodscribe_core::Paths, id: i64, file: &Path, name: &str) -> std::io::Result<Part> {
    let dir = names_folder(paths, id)?;
    std::fs::create_dir_all(&dir)?;
    // (Gone again if it fails: a part of it would keep a full disk full.)
    let part = Part(dir.join(format!(".{name}.part")));
    vodscribe_core::fresh::copy(file, &part.0)?;
    #[cfg(test)]
    crate::testkit::copied_to_show(&part.0);
    if let Ok(modified) = std::fs::metadata(file).and_then(|m| m.modified()) {
        std::fs::File::options().write(true).open(&part.0)?.set_modified(modified)?;
    }
    Ok(part)
}

/// A copy being made (`copied_beside`): gone once it's dropped, unless it was
/// given its name, with the folder made for it.
struct Part(PathBuf);

impl Drop for Part {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
        if let Some(dir) = self.0.parent() {
            let _ = std::fs::remove_dir(dir);
        }
    }
}

/// Clip (or edit) `id`'s file under the name it's handed out by, for Show in
/// folder: what `of` says it has now, its file and name, noted by `note` as
/// another app's from then on, in one with its naming: a remake that ended in
/// between let go of the name (`let_go_make`), and a delete left it. Where the
/// disk takes no hard link it's a copy, which can take minutes for a long one:
/// made with the library let go of, and looked at again after. Renamed by
/// then, it goes by its new name; made again, it's copied again; deleted, the
/// copy goes. The clip's own file if no name can be made.
pub(crate) fn shown(
    app: &AppHandle,
    id: i64,
    of: impl Fn(&Db) -> CmdResult<(PathBuf, String)>,
    note: impl Fn(&Db, &Path) -> CmdResult<()>,
) -> CmdResult<PathBuf> {
    let state = app.state::<AppState>();
    let paths = &state.paths;
    let noted = |db: &Db, given: PathBuf| {
        #[cfg(test)]
        crate::testkit::named_to_show(&given);
        note(db, &given).map(|()| given)
    };
    let mut copying = None;
    loop {
        let (file, name) = {
            let db = state.db.lock().unwrap();
            let (file, name) = of(&db)?;
            if let Ok(given) = handed_out(paths, id, &file, &name, |at| hard_link(&file, at)) {
                return noted(&db, given);
            }
            (file, name)
        };
        // One copy at a time: asked for again meanwhile, it's the one made for
        // the first, so it's looked at again once that's done.
        if copying.is_none() {
            copying = Some(state.clips.showing.lock().unwrap_or_else(|e| e.into_inner()));
            continue;
        }
        let copy = copied_beside(paths, id, &file, &name);
        let db = state.db.lock().unwrap();
        let (now, name) = of(&db)?;
        if now != file {
            continue;
        }
        let given = copy.and_then(|part| handed_out(paths, id, &file, &name, |at| std::fs::rename(&part.0, at)));
        return noted(&db, given.unwrap_or_else(|e| not_named(id, &file, &name, &e)));
    }
}

/// A hard link from `from` at `to`; in a test, none where its library's disk
/// takes none (`TestApp::takes_no_hard_links`), as on exFAT.
pub(crate) fn hard_link(from: &Path, to: &Path) -> std::io::Result<()> {
    #[cfg(test)]
    if crate::testkit::refuses_links(to) {
        return Err(std::io::Error::new(std::io::ErrorKind::Unsupported, "this disk takes no hard links"));
    }
    std::fs::hard_link(from, to)
}

/// Notes that clip (or edit) `id`'s file was shown in the file manager as
/// `given` (`handed_out`): under a name of its own, which stays when the clip
/// goes, as any it gets in that folder from now does (`Db::hand_out_shown`);
/// or, where none could be made, the clip's own file itself, which the app
/// then never deletes (`file_to_let_go`). Under the library's hold it was
/// named under: a new file recorded in between would delete the name, or have
/// the note.
pub(crate) fn hand_out(db: &Db, paths: &vodscribe_core::Paths, id: i64, given: &Path) -> Result<()> {
    if given.starts_with(paths.clip_names(id)) { db.hand_out_shown(id) } else { db.hand_out_clip_file(id) }
}

/// Has the note that another app was given a file (`hand_out`) on the disk,
/// from a thread of its own, which nothing waits for: a power cut that undid
/// it would have the app delete that file with its clip, from under the
/// project that uses it, however long after.
pub(crate) fn keep_note(app: &AppHandle) {
    let paths = app.state::<AppState>().paths.clone();
    on_its_own(app, move || flush_note(&paths));
}

/// Notes, by `note`, that a file went to another app, where that can't be
/// refused, the app having it already (`hand_out`). Not taken by the library
/// (its disk full, say), it's noted again till it is, and flushed
/// (`keep_note`): never noted, the file would be deleted with its clip, from
/// under the project that uses it.
pub(crate) fn note_given(app: &AppHandle, db: &Db, note: impl Fn(&Db) -> Result<()> + Send + 'static) {
    if note(db).is_err() {
        note_later(app, note);
    }
}

/// Notes what the library didn't take (`note_given`), once it does.
fn note_later(app: &AppHandle, note: impl Fn(&Db) -> Result<()> + Send + 'static) {
    let handle = app.clone();
    on_its_own(app, move || {
        crate::jobs::till_taken(&handle, "a file given to another app, noted", note);
        flush_note(&handle.state::<AppState>().paths);
    });
}

fn flush_note(paths: &vodscribe_core::Paths) {
    if let Err(e) = vodscribe_core::db::flush(paths) {
        eprintln!("a file given to another app, noted: {e:#}");
    }
}

/// Runs `work` on a thread of its own, which nothing waits for.
fn on_its_own(app: &AppHandle, work: impl FnOnce() + Send + 'static) {
    let thread = std::thread::spawn(work);
    // A test's app waits for it before it ends.
    #[cfg(test)]
    crate::testkit::started(app, thread);
    #[cfg(not(test))]
    let _ = (app, thread);
}

/// Clip (or edit) `id`'s file `file` as its deletion lets go of it
/// (`let_go_files`): none if that file itself went to another app
/// (`hand_out`), so it's neither deleted nor left to delete later
/// (`files::delete_file`), as the other app's project uses it.
pub(crate) fn file_to_let_go(db: &Db, id: i64, file: Option<String>) -> Result<Option<String>> {
    Ok(if db.clip_file_handed_out(id)? { None } else { file })
}

/// Whether `file`, clip (or edit) `id`'s, is the library's own, which goes
/// with it: not one read from 0.7.1's clip folder (`Paths::old_clips`),
/// which stays there. It may be in the shared folder, where a version from
/// before 0.7.5 moved it (`db::moved_or_built`).
pub(crate) fn own_file(paths: &vodscribe_core::Paths, id: i64, file: &str) -> bool {
    [paths.clip_home(id), paths.shared()].iter().any(|home| Path::new(file).starts_with(home.clips()))
}

/// What the clips' files need at start, before any is made: the files the
/// app couldn't delete when it last ran tried again, kept in the library's
/// folder from now (`files::keep_leftovers_in`), and those it was replacing
/// when it was killed, or that stayed for an undo, let go of
/// (`let_go_replaced`); then the clips made only to be dragged out, and those
/// a cut or an undo held when the app last stopped, forgotten, the names they
/// were handed out by kept for whoever took them (`let_go_files`), but for one
/// a paste left waiting still needs (`clipboard::hold_for_pastes`). What old
/// clips' files are of is noted (`Db::know_old_cuts`). What clips being made
/// had written goes from every home there is on the disk (`folders`; core
/// clips.rs `delete_left`). Nothing else among the clips' files is touched: a
/// file no clip here has may be a library's that 0.7.2 set aside, leaving its
/// clips here.
///
/// The app may have ended with what these files go for (a new file recorded,
/// a cut clip pasted) not yet on the disk, so that's flushed first, once for
/// all of them and only if there are any: a power cut that undid it would
/// leave a clip with no file. If the disk fails, they're left for the next
/// start, as the clips are if the library can't say which of them a paste
/// needs.
pub(crate) fn tidy_at_start(paths: &vodscribe_core::Paths, folders: &Folders, db: &Db) -> Result<()> {
    crate::files::keep_leftovers_in(paths);
    // Not through a link, where another copy of VODscribe may be making clips.
    if let Ok(next) = db.next_clip_id() {
        for folder in folders.of(Home::clips).iter().filter(|folder| crate::receive::own_folder(folder)) {
            vodscribe_core::clips::delete_left(folder, next);
        }
    }
    if (crate::files::any_replaced(paths) || db.has_hidden_clips()?)
        && let Err(e) = vodscribe_core::db::flush(paths)
    {
        eprintln!("clips' files to delete stay for now: {e:#}");
        return Ok(());
    }
    // Before the clips are forgotten: the library says which file each has.
    crate::files::settle_replaced(paths, |file, later| let_go_replaced(paths, db, file, later));
    // They're off their bar, so a failure is no reason for the queue not to start.
    if let Err(e) = db.forget_hidden_clips(|id, file, handed_out| let_go_files(paths, id, file, handed_out)) {
        eprintln!("the clips held stay for now: {e:#}");
    }
    if let Err(e) = db.know_old_cuts() {
        eprintln!("what old clips are made of: {e:#}");
    }
    Ok(())
}

/// Lets go of `replaced`, a file a clip's new one was replacing when the app
/// was killed, as `let_go_make` would have: only a file named for that clip
/// (`Paths::is_clip_make`), and only if the library has the new one, as it was
/// made, or one that replaced that (`Replaced::is_by`, `later`). If it was
/// killed before the new one was recorded, this is still the clip's. The new
/// one is flushed first, as it was made perhaps while the disk was failing
/// (`flush_make`); if it still is, this one stays listed (`NotYet`).
/// The names of the one replaced go if none was taken when it was listed
/// (`Replaced::names`); not if the clip's mark is set either: it's the new
/// file's (`Db::hand_out_clip`), but an earlier version run since may have set
/// it, for a name of this one.
///
/// One kept for an undo (`Replaced::undo`) goes whatever the clip has now, and
/// though the clip is gone: a start has no history. But if that undo came, and
/// the clip hasn't its file back yet, it stays (`Stays`) for the clips' queue
/// to give it (`have_back`).
fn let_go_replaced(
    paths: &vodscribe_core::Paths,
    db: &Db,
    replaced: &crate::files::Replaced,
    later: &[crate::files::Replaced],
) -> crate::files::Settled {
    use crate::files::Settled;
    let id = replaced.clip;
    let now = db.edit(id, ClipEncoding::default()).ok().flatten().and_then(|e| e.file_path).map(PathBuf::from);
    let name = |file: &Path| file.file_name().unwrap_or_default().to_ascii_lowercase();
    let old = replaced.path();
    if !vodscribe_core::Paths::is_clip_make(id, old) || now.as_ref().is_some_and(|now| name(now) == name(old)) {
        return Settled::Done;
    }
    if replaced.undo.is_some() {
        // (It stays too if the library can't say.)
        if file_it_had(paths, db, id).map_or(true, |had| had.is_some_and(|(file, _)| file == old)) {
            return Settled::Stays;
        }
    } else if !now.as_ref().is_some_and(|now| replaced.is_by(now, later)) {
        return Settled::Done;
    }
    if let Some(Err(e)) = now.as_deref().filter(|now| now.is_file()).map(vodscribe_core::db::flush_file) {
        eprintln!("clip {id}: the file it had stays for now: {e:#}");
        return Settled::NotYet;
    }
    if replaced.names && db.clip_handed_out(id).is_ok_and(|out| !out) {
        delete_names(paths, id, replaced.path());
    }
    delete_file(replaced.path());
    remove_names_folders(paths, id);
    // Beside it, if the clip is gone and no row says where it had its files.
    let _ = std::fs::remove_dir(old.with_file_name(id.to_string()));
    Settled::Done
}

/// The file kept for an undo (`files::for_undo`) that clip `id`, of a clip
/// bar, is of as it is now, if its own isn't: that undo put it back as it was
/// when it had that file.
fn file_it_had(paths: &vodscribe_core::Paths, db: &Db, id: i64) -> Result<Option<(PathBuf, crate::files::ForUndo)>> {
    let kept = crate::files::for_undo(paths, id);
    if kept.is_empty() || db.is_snippet(id)? != Some(true) {
        return Ok(None);
    }
    let Some(now) = db.edit_state(id)? else { return Ok(None) };
    let there = db.clip(id)?.and_then(|c| c.file_path).is_some_and(|file| Path::new(&file).is_file());
    if there && db.file_made_of(id)?.map_or(Ok(false), |made_of| db.plays(&now, &made_of))? {
        return Ok(None);
    }
    for (file, undo) in kept {
        if db.plays(&now, &undo.made_of)? {
            return Ok(Some((file, undo)));
        }
    }
    Ok(None)
}

/// Gives clip `id`, its turn come, the file it had when it was what it is
/// again, if that was kept for the undo that put it back (`file_it_had`).
/// Under the name of its next make, as a second name of the same file (a copy,
/// where the disk takes no hard links), so no two makes ever share one; the
/// name it's kept by goes at the next start. Recorded as a make of it is, and
/// the file it had meanwhile goes as any that's replaced does (`let_go_make`).
/// False if its job was told to `stop` as it was copied, which ends there, as
/// a pasted clip's does (`clipboard::copy_file`): canceled, deleted or changed
/// by then, it's settled by what told it.
pub(crate) fn have_back(app: &AppHandle, id: i64, stop: &AtomicBool) -> Result<bool> {
    let state = app.state::<AppState>();
    let (kept, undo, out) = {
        let db = state.db.lock().unwrap();
        let Some((kept, undo)) = file_it_had(&state.paths, &db, id)? else { return Ok(true) };
        let ext = kept.extension().and_then(|e| e.to_str()).context("a clip's file has an extension")?;
        let out = db.next_clip_file(id, ext)?;
        (kept, undo, out)
    };
    writing(&out);
    // One the app was killed giving it.
    vodscribe_core::fresh::remove(&out)?;
    let copied = |_| vodscribe_core::fresh::copy_unless(&kept, &out, || stop.load(Ordering::Relaxed));
    let given = match hard_link(&kept, &out).map(|()| true).or_else(copied) {
        Ok(false) => {
            delete_file(&out);
            return Ok(false);
        }
        given => given.map_err(anyhow::Error::from),
    };
    // On the disk before the file it had meanwhile goes.
    if let Err(e) = given.and_then(|_| vodscribe_core::db::flush_file(&out)) {
        delete_file(&out);
        return Err(e);
    }
    let mut db = state.db.lock().unwrap();
    // Changed again meanwhile, or deleted.
    if file_it_had(&state.paths, &db, id)?.is_none_or(|(file, _)| file != kept) {
        delete_file(&out);
        return Ok(true);
    }
    let before = db.clip(id)?.and_then(|c| c.file_path).filter(|file| own_file(&state.paths, id, file));
    let replacing = before.as_deref().map(|old| replacing(app, &db, id, old, &out)).transpose()?.flatten();
    let version = db.revision(id)?;
    // The same file as before, so a name it still has is one another app may
    // have (`let_go_make` deleted the others): never the app's to delete,
    // though the clip was deleted since, and what was known of it with it
    // (`keep_names_alike` notes it). Waiting still: `edits::settled` says what
    // it is with it.
    record_made(&db, id, &out, &undo.made_of, undo.encoding, |db, path| {
        db.set_edit_render(id, ClipStatus::Waiting, Some(path), None, version).map(|()| true)
    })?;
    if let Some(replaced) = replacing {
        db = let_go_make(app, db, id, replaced, true);
    }
    drop(db);
    Ok(true)
}

/// Keeps the files of those of `clips`, an edit's, that are held for an undo or
/// a redo (`Db::hold_clip`), for the redo of what the edit was made for, as an
/// undo is about to take it away with them (`edits::remove`): their ids. Each is
/// listed as a file replaced is that an undo may ask for (`files::ForUndo`), so
/// the clip brought back is given it (`have_back`), and the next start deletes
/// it. Listed before the library forgets the clips, as nothing else would say
/// whose it is; killed in between, the next start deletes the clip, held still,
/// with it. The names it was handed out by go, but for those another app may
/// have, as when one is replaced (`let_go_make`).
///
/// It doesn't ask the history (as `replacing` does), which the undo holds.
pub(crate) fn keep_for_redo(app: &AppHandle, db: &Db, clips: &[Clip]) -> Result<Vec<i64>> {
    let state = app.state::<AppState>();
    let held = db.held_clips()?;
    let mut kept = Vec::new();
    for clip in clips.iter().filter(|c| held.contains(&c.id)) {
        let file = file_to_let_go(db, clip.id, clip.file_path.clone())?;
        let file =
            file.filter(|file| own_file(&state.paths, clip.id, file) && Path::new(file).is_file()).map(PathBuf::from);
        let (Some(file), Some(made_of)) = (file, db.file_made_of(clip.id)?) else { continue };
        let undo = crate::files::ForUndo { made_of, encoding: db.made_as(clip.id)? };
        anyhow::ensure!(
            crate::files::keep_for_undo(clip.id, &file, &undo),
            "a clip's file couldn't be kept for its redo"
        );
        if names_go(app, db, clip.id)? {
            delete_names(&state.paths, clip.id, &file);
        }
        kept.push(clip.id);
    }
    Ok(kept)
}

/// What's left of clip `id`'s files once it's gone: its own file (`file`)
/// deleted; the names it was handed out by kept if another app took them
/// (`handed_out`), as its project may use them, else deleted with it.
pub(crate) fn let_go_files(paths: &vodscribe_core::Paths, id: i64, file: Option<&str>, handed_out: bool) {
    if let Some(file) = file.filter(|f| own_file(paths, id, f)) {
        if !handed_out {
            delete_names(paths, id, Path::new(file));
        }
        delete_file(file);
    }
    remove_names_folders(paths, id);
}

/// Deletes the names clip (or edit) `id` handed out its file `file` by
/// (`names_of`), which no other app took: the caller's to know.
fn delete_names(paths: &vodscribe_core::Paths, id: i64, file: &Path) {
    for name in names_of(paths, id, file) {
        delete_file(name);
    }
}

/// The names in clip (or edit) `id`'s folder of them that are its file `file`
/// (`handed_out`), or look the same (`same_file`). Only those: a library from
/// before 0.7.3 may give its last deleted clip's id once more, and that clip
/// may have left names another app took; and a make before this one may have.
/// None in a folder that's a link (a library from elsewhere may hold one),
/// which would lead out of the clips folder.
fn names_of(paths: &vodscribe_core::Paths, id: i64, file: &Path) -> Vec<PathBuf> {
    paths.clip_names_left(id).iter().flat_map(|dir| names_in(dir, file)).collect()
}

/// `file` is being recorded as clip (or edit) `id`'s (`record_made`). A name
/// there already that looks the same (`same_file`: a disk that keeps times to
/// the second or two, a copy that kept its file's time) is an earlier make's,
/// which another app may have: this make is noted as handed out, so its names,
/// which couldn't be told from that one, are never deleted with it.
fn keep_names_alike(db: &Db, id: i64, file: &Path) -> Result<()> {
    if names_of(db.files(), id, file).is_empty() { Ok(()) } else { db.hand_out_clip(id) }
}

/// Removes the folders clip (or edit) `id` was handed out from, once nothing
/// is left in them.
fn remove_names_folders(paths: &vodscribe_core::Paths, id: i64) {
    for dir in paths.clip_names_left(id) {
        let _ = std::fs::remove_dir(dir);
    }
}

/// Lists `old`, the file clip (or edit) `id` has, as being replaced by `by`,
/// the one just made (whole: ffmpeg is done, and nothing writes to it from
/// here), before that's recorded: the app killed before `old` is deleted
/// (`let_go_make`) deletes it at its next start (`let_go_replaced`), where
/// nothing else would tell it from a file to keep. Held till it's deleted; or
/// it stays, as an undo may ask for it (`history::asks_for`). None for one
/// that itself went to another app, which stays. Whether another app has it,
/// or a name of it, is asked here: the library's mark of that is cleared as
/// the new one is recorded (`Db::hand_out_clip`).
pub(crate) fn replacing(
    app: &AppHandle,
    db: &Db,
    id: i64,
    old: &str,
    by: &Path,
) -> Result<Option<crate::files::Replacing>> {
    if db.clip_file_handed_out(id)? {
        return Ok(None);
    }
    let undo = match db.file_made_of(id)? {
        Some(made_of) if history::asks_for(app, db, id, &made_of)? => {
            Some(crate::files::ForUndo { made_of, encoding: db.made_as(id)? })
        }
        _ => None,
    };
    Ok(Some(crate::files::replacing(id, Path::new(old), by, names_go(app, db, id)?).for_undo(undo)))
}

/// Whether the names clip (or edit) `id`'s file, the make it has now, was
/// handed out by go with it: no other app took one, and no drag is handing
/// them out now.
fn names_go(app: &AppHandle, db: &Db, id: i64) -> Result<bool> {
    Ok(!db.clip_handed_out(id)? && !app.state::<AppState>().clips.is_giving(id))
}

/// Has `out`, the file just made for clip (or edit) `id`, on the disk itself
/// if it replaces one of the app's own, before the library is told of it: that
/// one is deleted then (`let_go_make`), and a power cut within the half minute
/// the system may take to write `out` out left the clip with neither. False if
/// it isn't there: the disk failed, or there's none to replace, which nothing
/// need wait for. It waits for the disk as long as what's left of the file
/// takes to write, so on the clips' queue's own thread, the library let go of.
pub(crate) fn flush_make(app: &AppHandle, id: i64, out: &Path) -> bool {
    let state = app.state::<AppState>();
    let had = state.db.lock().unwrap().edit(id, ClipEncoding::default());
    let had = had.ok().flatten().and_then(|e| e.file_path);
    if !had.is_some_and(|had| own_file(&state.paths, id, &had) && Path::new(&had) != out) {
        return false;
    }
    let flushed = vodscribe_core::db::flush_file(out);
    if let Err(e) = &flushed {
        eprintln!("clip {id}: its new file isn't on the disk yet: {e:#}");
    }
    flushed.is_ok()
}

/// Clip (or edit) `id`'s make `replaced`, its file before the one just
/// recorded (`cut`, `edits::render_edit`), deleted, with the names it was
/// handed out by unless another app may have one: one took a name of that
/// make (`Db::clip_handed_out`), or a drag was handing them out
/// (`Cutter::is_giving`), whose drop may yet take one. Both as they were
/// when it was listed (`replacing`), under the hold of the library the new
/// one was recorded under: the drags name them under it too
/// (`hand_out_made`), and one begun since gives the new file. Names of makes
/// before it aren't this file, and stay. Those deleted were handed out only
/// to an app that took a copy (Finder, Explorer), or to none: deleted with
/// the clip they'd stay for good, as it deletes only its current make's
/// (`let_go_files`).
///
/// Only once the new make is on the disk (`on_disk`, as `flush_make` had it),
/// and then its record (`db::flush`): a power cut that undid that would leave
/// the clip with the file deleted here, and it would go from its bar as one
/// whose file was deleted (`forget_gone_clips`). The library (`db`, its lock)
/// is let go of meanwhile, and given back held. If the disk fails, it stays
/// listed as `replacing` has it, for the next start to delete; so does one an
/// undo may ask for, which the clip can have back till then (`have_back`), but
/// not its names: any left once it's listed so is one another app may have,
/// which that start leaves alone.
pub(crate) fn let_go_make<'a>(
    app: &'a AppHandle,
    db: MutexGuard<'a, Db>,
    id: i64,
    replaced: crate::files::Replacing,
    on_disk: bool,
) -> MutexGuard<'a, Db> {
    let state = app.state::<AppState>().inner();
    if replaced.is_for_undo() {
        if replaced.names() {
            delete_names(&state.paths, id, replaced.path());
            let _ = std::fs::remove_dir(state.paths.clip_names(id));
        }
        replaced.keep_listed();
        return db;
    }
    drop(db);
    let flushed = on_disk.then(|| vodscribe_core::db::flush(&state.paths));
    let db = state.db.lock().unwrap();
    // (A test holds it here, to see what a crash at this moment leaves.)
    #[cfg(test)]
    crate::files::replaced_held(replaced.path());
    if !matches!(flushed, Some(Ok(()))) {
        let why = flushed.and_then(Result::err).map(|e| format!(": {e:#}")).unwrap_or_default();
        eprintln!("clip {id}: the file it had stays for now{why}");
        replaced.keep_listed();
        return db;
    }
    if replaced.names() {
        delete_names(&state.paths, id, replaced.path());
    }
    delete_file(replaced.path());
    remove_names_folders(&state.paths, id);
    db
}

#[derive(Serialize, Clone)]
struct Progress {
    id: i64,
    progress: f64,
}

pub(crate) fn emit(app: &AppHandle, db: &Db, id: i64) {
    if let Ok(Some(clip)) = db.clip(id) {
        crate::page::emit(app, "clip", clip);
    }
}

/// Shows clip (or edit) `id` as failed with `e`, as its job ends, if that left
/// it to be made: before its file was begun (no ffmpeg, say), when it still
/// says it's waiting, or being made if the app ended while it was; or as the
/// library refused what was made. Unless it is waiting, asked for again since.
/// Once the library takes that (`jobs::till_taken`).
fn fail(app: &AppHandle, id: i64, e: &anyhow::Error) {
    let state = app.state::<AppState>();
    crate::jobs::till_taken(app, &format!("that clip {id} failed"), |db| {
        if let Ok(Some(clip)) = db.clip(id)
            && unmade(clip.status)
            && !state.clips.is_waiting(id)
        {
            db.set_edit_render(id, ClipStatus::Error, None, Some(&format!("{e:#}")), None)?;
            crate::edits::emit(app, db, id);
        }
        Ok(())
    });
}

/// The format of `file`, which a pasted clip is to be given a copy of; None
/// if it's no longer the file copied, and the clip is made instead
/// (`clipboard::copy_file`).
fn copied_format(file: &crate::clipboard::CopiedFile) -> Option<ClipFormat> {
    let mov = |ext: &std::ffi::OsStr| ext.eq_ignore_ascii_case("mov") || ext.eq_ignore_ascii_case("wav");
    file.unchanged().then(|| if file.path.extension().is_some_and(mov) { ClipFormat::Mov } else { ClipFormat::Mp4 })
}

/// `encoding`, refused with the app's sentence when `ffmpeg` can't make it
/// with a picture (`video`) or sound alone (`clips::can_make`).
fn makeable(app: &AppHandle, ffmpeg: &Path, encoding: ClipEncoding, video: bool) -> Result<ClipEncoding> {
    clips::can_make(ffmpeg, &app.state::<AppState>().paths.bin(), encoding, video)?;
    Ok(encoding)
}

/// The encoding clip (or edit) `id`, being made, is made in (Settings ›
/// Encoding, as it is now, or as it was for a drag handing it out:
/// `Cutter::promise`), noted for a drag out of it meanwhile
/// (`Cutter::format_of`), and for a change to it, with what it's made of,
/// `made_of` (`Cutter::makes_it_as_it_is`); refused when `ffmpeg` can't make
/// it (`makeable`).
pub(crate) fn encoding_to_make(
    app: &AppHandle,
    id: i64,
    made_of: &str,
    ffmpeg: &Path,
    video: bool,
) -> Result<ClipEncoding> {
    let state = app.state::<AppState>();
    let encoding = {
        let mut making = state.clips.making.lock().unwrap();
        let now = || Settings::load(&state.paths.settings()).clip_encoding();
        let encoding = state.clips.promised(id).unwrap_or_else(now);
        *making = Some(Making { id, format: encoding.format(), of: Some((made_of.into(), encoding)) });
        encoding
    };
    makeable(app, ffmpeg, encoding, video)
}

/// The encoding a stretch an edit keeps of a VOD whose video is deleted is
/// made in (`vods::realize`). It replaces the VOD's footage, so it's made as
/// it always was, H.264 at CRF 18, whatever quality clips are made in; only
/// an ffmpeg without that makes it in the codec Settings › Encoding names,
/// at High quality, and refuses if it can't make that either.
pub(crate) fn encoding_to_keep(app: &AppHandle, ffmpeg: &Path, video: bool) -> Result<ClipEncoding> {
    makeable(app, ffmpeg, ClipEncoding::default(), video).or_else(|_| {
        let chosen = Settings::load(&app.state::<AppState>().paths.settings()).clip_encoding();
        makeable(app, ffmpeg, ClipEncoding { quality: ClipQuality::High, ..chosen }, video)
    })
}

/// Whether what's cut of `vod` from `source` is sound alone: by its file's
/// type (`Vod::audio_only`), or as ffmpeg finds no picture in it, since a
/// site's VOD of sound alone comes in a video's container (Matroska while it
/// downloads; an MP4 where it was kept before those were M4As).
pub(crate) fn sound_alone(ffmpeg: &Path, vod: &Vod, source: &Path) -> bool {
    vod.audio_only || vodscribe_core::local::media(ffmpeg, source).is_ok_and(|m| m.audio && m.picture.is_none())
}

/// What clip `id`, a snippet, is once a file of it made of `made_of` (taken
/// as its make began) is recorded: made, unless a change since has moved what
/// it's made of (`Db::is_made_of`), when it's waiting for the remake that
/// change queued. Queued again here too, once, so it never waits for nothing;
/// unless it was canceled as it was made, which says so once this make's job
/// has ended (`settle_canceled`).
pub(crate) fn status_once_made(app: &AppHandle, db: &Db, id: i64, made_of: &str) -> Result<ClipStatus> {
    if db.is_made_of(id, made_of)? {
        return Ok(ClipStatus::Ready);
    }
    let clips = &app.state::<AppState>().clips;
    if !clips.is_canceled(id) {
        clips.queue_once(db, id);
    }
    Ok(ClipStatus::Waiting)
}

/// Records `out`, clip (or edit) `id`'s file just made, by `file` (its status
/// and its path, given to it; whether they were recorded), with what it's made of
/// (`Db::made_of`) and with, and as the app's own, whatever became of the one
/// before (`Db::hand_out_clip`): all of it or none. With part of it, as the
/// app killed in between left it, the next start took the new file for what
/// the one before was: of another edit than it is, or another app's, never
/// deleted. The mark of the one before is cleared with it, so whether that
/// goes is asked before (`replacing`).
pub(crate) fn record_made(
    db: &Db,
    id: i64,
    out: &Path,
    made_of: &str,
    encoding: Option<ClipEncoding>,
    file: impl FnOnce(&Db, &str) -> Result<bool>,
) -> Result<bool> {
    // (A test holds it after each write, to see what a crash there leaves.)
    let wrote = |_writes: usize| {
        #[cfg(test)]
        crate::testkit::recording(out, _writes);
    };
    db.atomically(|db| {
        if !file(db, &out.to_string_lossy())? {
            return Ok(false);
        }
        wrote(1);
        db.set_made_of(id, made_of)?;
        wrote(2);
        db.set_made_as(id, encoding)?;
        wrote(3);
        keep_names_alike(db, id, out)?;
        // Here now: gone later, it was deleted (`forget_gone_clips`).
        gone::note(out);
        Ok(true)
    })
}

/// Makes clip `id`'s file, if it's waiting and its VOD plays from a file here
/// (and isn't on the clip bar of one being removed: `removing`, `on_bar_of`).
fn cut(app: &AppHandle, id: i64, stop: &AtomicBool, removing: &Mutex<HashSet<i64>>) -> Result<()> {
    let state = app.state::<AppState>();
    let (clip, vod, source, made_of) = {
        let db = state.db.lock().unwrap();
        let removing = |vod: i64| removing.lock().unwrap().contains(&vod);
        let removed = |c: &Clip| matches!(c.bar, Some(ClipBar::Vod { id: vod }) if removing(vod));
        let Some(clip) = db.clip(id)?.filter(|c| c.status != ClipStatus::Ready && !removed(c)) else { return Ok(()) };
        let Some(vod) = db.vod(clip.vod_id)? else { return Ok(()) };
        let source = crate::footage::find(app, &db, vod.id, clip.start, clip.end);
        // What it's made of as it's cut, recorded with its file: a change in
        // the editor as the cut ends (a piece added, which leaves the range
        // guarded below as it was) then leaves it not current, and the remake
        // queued with that change makes it again (`edits::render_edit`).
        (clip, vod, source, db.made_of_now(id)?)
    };
    let range = (clip.start, clip.end);
    let ffmpeg = tools::find_ffmpeg(&state.paths.bin()).context(crate::worker::NO_FFMPEG)?;
    // Before its footage is fetched; failed here, it's shown by `fail`.
    let encoding = encoding_to_make(app, id, &made_of, &ffmpeg, !vod.audio_only)?;
    // A file of its own for each make (`Db::next_clip_file`): the one before,
    // which another app may have been given, is never written over.
    let ext = clips::extension(vod.audio_only, encoding.format());
    let named = state.db.lock().unwrap().next_clip_file(id, ext)?;
    {
        let db = state.db.lock().unwrap();
        if !db.set_clip_file(id, range.0, range.1, ClipStatus::Cutting, None, None)? {
            return Ok(());
        }
        emit(app, &db, id);
    }
    let last = Mutex::new(crate::system::now(app));
    let report = |progress: f64| {
        let mut last = last.lock().unwrap();
        if crate::system::now(app).duration_since(*last) >= PROGRESS_EVERY {
            *last = crate::system::now(app);
            crate::page::emit(app, "clip-progress", Progress { id, progress });
            crate::job_list::progressed(app, id, progress);
        }
    };
    let mut unfetched = false;
    let find = || crate::footage::find(app, &state.db.lock().unwrap(), vod.id, range.0, range.1);
    let mut make = |source: Option<Source>| {
        // Its footage downloaded first, if it isn't here: the bulk of the time,
        // so most of the progress.
        let (source, cut_from) = match source {
            Some(source) => (source, 0.0),
            None => {
                crate::footage::ensure_once_in(app, vod.id, range.0, range.1, stop, &|p| report(p * 0.8))
                    .inspect_err(|_| unfetched = true)?;
                (find().context("Its footage didn't download.")?, 0.8)
            }
        };
        let within = (range.0 - source.offset, range.1 - source.offset);
        let report = |p: f64| {
            report(cut_from + p * (1.0 - cut_from));
            // (An e2e test may hold it near its end till it's canceled: e2e_hold_cuts.)
            #[cfg(feature = "e2e")]
            crate::e2e::hold_cut(p, stop);
        };
        // Named for what it holds, known for sure only now.
        let sound = sound_alone(&ffmpeg, &vod, &source.path);
        let out = named.with_extension(clips::extension(sound, encoding.format()));
        writing(&out);
        let made = clips::cut(&ffmpeg, &source.path, &out, within, sound, encoding, stop, report);
        let went = !stop.load(Ordering::Relaxed) && crate::footage::went(app, vod.id, range.0, range.1, &source);
        if went {
            // What's here now may be sound alone where this wasn't, or the
            // other way around, and its file named otherwise.
            let _ = std::fs::remove_file(&out);
            return Ok(None);
        }
        made.map(|()| Some((out, sound)))
    };
    // Cut from a download that went meanwhile, it's cut again: from what's
    // here now, or a section of its own.
    let mut source = source;
    let result = loop {
        match make(source) {
            Ok(Some(made)) => break Ok(made),
            Ok(None) => source = find(),
            Err(e) => break Err(e),
        }
    };
    let (out, sound) = result.as_ref().map_or((named, vod.audio_only), |(out, sound)| (out.clone(), *sound));
    // (A test holds it here, its encode over and the clip not yet recorded.)
    #[cfg(test)]
    crate::testkit::cut_ended(&out);
    let on_disk = result.is_ok() && flush_make(app, id, &out);
    let mut db = state.db.lock().unwrap();
    // The file this make replaces: the one the clip has now, not the one it
    // had as the cut began. Deleted and brought back by undo meanwhile, under
    // its id, it has none yet; the one it had went with the delete, or stayed
    // for the app that took it.
    let before = db.clip(id)?.and_then(|c| c.file_path);
    let old = before.filter(|p| own_file(&state.paths, id, p) && result.is_ok() && Path::new(p) != out);
    let replacing = old.as_deref().map(|old| replacing(app, &db, id, old, &out)).transpose()?.flatten();
    let recorded = match &result {
        // Deleted as ffmpeg ended, too late for its stop: nothing to record,
        // and what it's made of now can't be asked (`status_once_made`).
        Ok(_) if db.clip(id)?.is_none() => false,
        Ok(_) => {
            // Changed in the editor meanwhile (as ffmpeg ended): its file is
            // kept, but it's still waiting for its remake, so nothing hands
            // out this one as if it were made (`made_in`).
            let status = status_once_made(app, &db, id, &made_of)?;
            // With what it's made of, so a change that leaves that as it was
            // (a chapter, which a cut file hasn't) doesn't make it again; and
            // what with, so a change of codec or quality does (dragout.ts).
            record_made(&db, id, &out, &made_of, Some(encoding), |db, path| {
                db.set_clip_file(id, range.0, range.1, status, Some(path), None)
            })?
        }
        // Stopped: moved (it's queued again) or deleted. Or failed, and
        // asked for again since: it's waiting for that make.
        Err(e) if vodscribe_core::is_canceled(e) || state.clips.is_waiting(id) => false,
        // Its footage couldn't be downloaded (its site no longer has the VOD,
        // or there's no network): ready with the file it has, if that will do.
        Err(e) if unfetched && crate::edits::its_file_will_do(&db, id)? => {
            eprintln!("clip {id} keeps the file it has: {e:#}");
            db.set_clip_file(id, range.0, range.1, ClipStatus::Ready, None, None)?
        }
        Err(e) => db.set_clip_file(id, range.0, range.1, ClipStatus::Error, None, Some(&format!("{e:#}")))?,
    };
    if result.is_ok() && !recorded {
        // Deleted while it was being cut, or moved as ffmpeg ended (it's
        // queued again): this make is nobody's, and none will record it.
        delete_file(&out);
    }
    // Its file before goes (the names another app took stay, and so does that
    // file itself if it was what went: none is `replacing` then).
    if let Some(replaced) = replacing.filter(|_| recorded) {
        db = let_go_make(app, db, id, replaced, on_disk);
    }
    if recorded && result.is_ok() && !sound {
        drop(db);
        let made = clips::thumbnail(&ffmpeg, &out, &thumb_path(app, id));
        // Under the library's lock again, which a delete holds through
        // `after_delete`: a clip deleted while its picture was made (one
        // made only for a drag, forgotten by the page once it's handed
        // over) had its picture deleted already, so the one ffmpeg wrote
        // since goes too, and a run that failed on its file gone is no error.
        let db = state.db.lock().unwrap();
        if db.clip(id).ok().flatten().is_none() {
            let _ = std::fs::remove_file(thumb_path(app, id));
        } else if let Err(e) = made {
            eprintln!("clip {id}: its picture: {e:#}");
            // None rather than one of what it was before: its drag shows the
            // app's icon, and its picture is tried again when it's next
            // shown (`picture_again`).
            let _ = std::fs::remove_file(thumb_path(app, id));
        }
        crate::edits::emit(app, &db, id);
    } else if recorded {
        crate::edits::emit(app, &db, id);
    }
    delete_leftovers();
    Ok(())
}

/// Whether clip `id` goes with VOD `vod_id` as it's taken out of the
/// library (`Cutter::stop_vod`).
fn on_bar_of(db: &Db, id: i64, vod_id: i64) -> bool {
    // The clips of its own clip bar only, which go with it: edits keep their
    // pieces of it, and their clip bars' clips too.
    db.clip(id).ok().flatten().is_some_and(|c| c.bar == Some(ClipBar::Vod { id: vod_id }))
}

/// The history a change to `clip` goes in: that of the VOD or edit whose
/// clip bar it's on.
pub(crate) fn bar_doc(clip: &Clip) -> Doc {
    match clip.bar {
        Some(ClipBar::Edit { id }) => Doc::Edit(id),
        Some(ClipBar::Vod { id }) => Doc::Vod(id),
        None => Doc::Vod(clip.vod_id),
    }
}

/// The clips on edit `id`'s clip bar, in their order.
#[tauri::command]
pub(crate) async fn edit_clips(app: AppHandle, id: i64) -> CmdResult<Vec<Clip>> {
    listed(app, move |db| db.bar_clips(id)).await
}

/// Makes `from`..`to` seconds of edit `edit_id`'s timeline a clip, titled
/// with what's said at its start; on the edit's clip bar unless `shown` is
/// false (one only dragged out of the window).
#[tauri::command]
pub(crate) async fn add_edit_clip(
    app: AppHandle,
    edit_id: i64,
    from: f64,
    to: f64,
    shown: Option<bool>,
) -> CmdResult<Clip> {
    let made = make_edit_clips(&app, edit_id, vec![(from, to)], shown.unwrap_or(true))?;
    Ok(made.into_iter().next().expect("a clip for its one range"))
}

/// Makes each of `ranges` (`from`..`to` seconds of edit `edit_id`'s
/// timeline) a clip on the edit's clip bar, in that order, as one change
/// undo takes back whole (several stretches selected, clipped at once).
#[tauri::command]
pub(crate) async fn add_edit_clips(app: AppHandle, edit_id: i64, ranges: Vec<(f64, f64)>) -> CmdResult<Vec<Clip>> {
    make_edit_clips(&app, edit_id, ranges, true)
}

/// What `add_edit_clip` and `add_edit_clips` do: a clip of each range, each
/// titled with what's said at its start, as one change (all of them, or none
/// if one can't be made); then each is queued to be made. A range with a
/// clip already (C pressed twice) gives that one, made again only if it
/// failed, its file isn't there, or it was made otherwise than clips are made
/// now (`again`).
fn make_edit_clips(app: &AppHandle, edit_id: i64, ranges: Vec<(f64, f64)>, shown: bool) -> CmdResult<Vec<Clip>> {
    let state = app.state::<AppState>();
    let now = Settings::load(&state.paths.settings()).clip_encoding();
    let db = state.db.lock().unwrap();
    let doc = stretch_doc(&db, edit_id);
    let (made, queued) = make_edit_clips_in(&db, &state.history, edit_id, ranges, shown, now).map_err(err)?;
    history::changed(app, &db, doc);
    state.clips.queue_given(&db, &made, queued, shown);
    Ok(made)
}

/// The history a clip made of a stretch of edit `edit_id` goes in: the
/// edit's, whose clip bar it's on; of a clip that's on a clip bar, that bar's
/// (core edits.rs `Db::bar_for`).
fn stretch_doc(db: &Db, edit_id: i64) -> Doc {
    let on_a_bar = db.clip(edit_id).ok().flatten().filter(|clip| clip.bar.is_some());
    on_a_bar.map_or(Doc::Edit(edit_id), |clip| bar_doc(&clip))
}

/// What `make_edit_clips` does in the library, recorded in `history`: the
/// clips, and those of them to be made.
fn make_edit_clips_in(
    db: &Db,
    history: &history::History,
    edit_id: i64,
    ranges: Vec<(f64, f64)>,
    shown: bool,
    now: ClipEncoding,
) -> Result<(Vec<Clip>, Vec<i64>)> {
    let label = if ranges.len() == 1 { "Clip added" } else { "Clips added" };
    history.change(db, stretch_doc(db, edit_id), label, |db| {
        let (mut made, mut queued) = (Vec::new(), Vec::new());
        for (from, to) in ranges {
            let title = db.span_title(edit_id, from, to)?;
            let had = db.edit_clip_of(edit_id, from, to)?;
            let mut clip = db.add_edit_clip(edit_id, from, to, &title, shown)?;
            match had {
                None => queued.push(clip.id),
                Some(had) if again(db, &had, now)? => {
                    clip = db.clip(clip.id)?.context("That clip is gone.")?;
                    queued.push(clip.id);
                }
                Some(_) => {}
            }
            made.push(clip);
        }
        Ok((made, queued))
    })
}

/// Whether clip `had`, asked for again (C on its stretch), is made again:
/// if it failed, if its file isn't there, or if it was made otherwise than
/// clips are made now (`now`, `clips::made_as`); it's then waiting to be. One
/// waiting or being made, or made as wanted, is given as it is (and queued if
/// no job has it: `Cutter::queue_given`).
pub(crate) fn again(db: &Db, had: &Clip, now: ClipEncoding) -> Result<bool> {
    let older = |file: &str| !Path::new(file).is_file() || !clips::made_as(Path::new(file), had.encoding, now);
    let again = match had.status {
        ClipStatus::Error => true,
        ClipStatus::Ready => had.file_path.as_deref().is_some_and(older),
        ClipStatus::Waiting | ClipStatus::Cutting => false,
    };
    if again {
        db.set_edit_render(had.id, ClipStatus::Waiting, None, None, None)?;
    }
    Ok(again)
}

/// VOD `vod_id`'s clips, on its clip bar or only dragged out, in their order.
#[tauri::command]
pub(crate) async fn list_clips(app: AppHandle, vod_id: i64) -> CmdResult<Vec<Clip>> {
    listed(app, move |db| db.clips(vod_id)).await
}

/// A clip bar's clips, as `list` gives them, for the page to show: those
/// whose picture couldn't be made when they were have it tried again
/// (`picture_again`), and those that failed as their video was gone are made
/// again if it's back (`edits::video_back`).
async fn listed(app: AppHandle, list: impl FnOnce(&Db) -> Result<Vec<Clip>> + Send + 'static) -> CmdResult<Vec<Clip>> {
    let paths = app.state::<AppState>().paths.clone();
    let handle = app.clone();
    let (clips, unpictured, back) = crate::with_reads(app.clone(), move |db| {
        let clips = list(db)?;
        let tried = handle.state::<AppState>().clips.pictured.lock().unwrap().clone();
        let unpictured = clips.iter().filter(|c| lacks_picture(db, &paths, &tried, c)).filter_map(made_file).collect();
        let back: Vec<i64> = clips.iter().filter(|c| crate::edits::video_back(&handle, db, c)).map(|c| c.id).collect();
        Ok((clips, unpictured, back))
    })
    .await?;
    picture_again(&app, unpictured);
    make_back(&app, &back);
    Ok(clips)
}

/// Queues clips `ids` to be made, as the video they failed for is back
/// (`edits::video_back`, asked again with the library held: one made or
/// changed meanwhile is left as it is). Not one deleted and held for an undo
/// (`Db::hold_clip`).
fn make_back(app: &AppHandle, ids: &[i64]) {
    if ids.is_empty() {
        return;
    }
    let state = app.state::<AppState>();
    let db = state.db.lock().unwrap();
    let held = db.held_clips().unwrap_or_default();
    for &id in ids.iter().filter(|id| !held.contains(id)) {
        if db.clip(id).ok().flatten().is_some_and(|c| crate::edits::video_back(app, &db, &c))
            && db.set_edit_render(id, ClipStatus::Waiting, None, None, None).is_ok()
        {
            crate::edits::emit(app, &db, id);
            state.clips.queue_once(&db, id);
        }
    }
}

/// Clip `clip`'s id and file, if it's made.
fn made_file(clip: &Clip) -> Option<(i64, String)> {
    Some((clip.id, clip.file_path.clone().filter(|_| clip.status == ClipStatus::Ready)?))
}

/// Whether clip `clip` is made, and cut (`cut` makes a picture of a cut
/// clip's first frame), with a picture in its file, but has no picture, and
/// its file isn't one of those `tried` again already (`picture_again`).
fn lacks_picture(db: &Db, paths: &vodscribe_core::Paths, tried: &HashSet<String>, clip: &Clip) -> bool {
    let sound_alone = |file: &str| {
        let ext = Path::new(file).extension().map(|e| e.to_string_lossy().to_ascii_lowercase());
        matches!(ext.as_deref(), Some("m4a" | "wav"))
    };
    // The library asked last: of a long clip bar, few lack one.
    made_file(clip).is_some_and(|(_, file)| !sound_alone(&file) && !tried.contains(&file))
        && !paths.clip_thumb(clip.id).exists()
        && is_cut(db, clip.id).is_ok_and(|cut| cut == Some(true))
}

/// Queues the pictures of `clips` (each id and its file), which couldn't
/// be made when they were, to be made again (`make_pictures`): each file
/// once while the app runs, so one that fails for good (a file ffmpeg can't
/// read) isn't tried at each listing; the page lists a VOD's clips every
/// tenth of a second while a drag waits on one (clips.svelte.ts `ready`).
/// A clip made again has a new file, which `cut` gives its own picture.
fn picture_again(app: &AppHandle, clips: Vec<(i64, String)>) {
    let cutter = &app.state::<AppState>().clips;
    let clips: Vec<_> = {
        let mut pictured = cutter.pictured.lock().unwrap();
        clips.into_iter().filter(|(_, file)| pictured.insert(file.clone())).collect()
    };
    if !clips.is_empty() {
        cutter.pictures.push(clips);
    }
}

/// Removes from `dirs` (`Home::clip_thumbs`, every home's) the pictures of
/// clips no longer in the library `db` (deleted with their VOD), and those
/// being made again (`make_pictures`) as the app ended. Any other file there,
/// or a link, isn't the app's and stays: a picture numbered as no clip has
/// been yet too, and all of them where a folder itself is a link, to one of
/// the user's (`3.png` is what a camera or a scan may be named).
fn tidy_pictures(dirs: &[PathBuf], db: &Mutex<Db>) {
    // Listed before the library's held, and deleted after: there may be
    // thousands of folders. (No other clip is ever given the id of one gone.)
    let mut pictures: Vec<(i64, bool, PathBuf)> = Vec::new();
    for dir in dirs.iter().filter(|dir| !dir.is_symlink()) {
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let Some(stem) = name.strip_suffix(".png") else { continue };
            let again = stem.strip_suffix(".again");
            let id = again.unwrap_or(stem);
            let Some(id) = id.parse::<i64>().ok().filter(|n| n.to_string() == id) else { continue };
            if entry.file_type().is_ok_and(|t| t.is_file()) {
                pictures.push((id, again.is_some(), entry.path()));
            }
        }
    }
    {
        let db = db.lock().unwrap();
        // The clips read at once: a library can have thousands.
        let (Ok(next), Ok(clips)) = (db.next_clip_id(), db.clip_ids()) else { return };
        pictures.retain(|(id, again, _)| (1..next).contains(id) && (*again || !clips.contains(id)));
    }
    for (_, _, path) in pictures {
        let _ = std::fs::remove_file(path);
    }
}

/// Makes the pictures of `clips` (each id and its file) again, as
/// `picture_again` queued them, till `stop`: each kept only if its clip's
/// file is still that one (`cut` makes a picture for a new one).
fn make_pictures(app: &AppHandle, clips: Vec<(i64, String)>, stop: &AtomicBool) {
    let state = app.state::<AppState>();
    let Some(ffmpeg) = tools::find_ffmpeg(&state.paths.bin()) else {
        eprintln!("clips' pictures: {}", crate::worker::NO_FFMPEG);
        return;
    };
    for (id, file) in clips {
        if stop.load(std::sync::atomic::Ordering::Relaxed) {
            return;
        }
        let thumb = thumb_path(app, id);
        let part = thumb.with_extension("again.png");
        let made = clips::thumbnail(&ffmpeg, Path::new(&file), &part);
        // Under the library's lock, as `cut` records a new file under it
        // before it makes that one's picture.
        let db = state.db.lock().unwrap();
        let same = db.clip(id).ok().flatten().is_some_and(|c| made_file(&c).is_some_and(|(_, f)| f == file));
        match made {
            Ok(()) if same => {
                if let Err(e) = std::fs::rename(&part, &thumb) {
                    eprintln!("clip {id}: its picture: {e}");
                }
            }
            Ok(()) => {
                let _ = std::fs::remove_file(&part);
            }
            Err(e) => {
                let _ = std::fs::remove_file(&part);
                eprintln!("clip {id}: its picture again: {e:#}");
            }
        }
    }
}

/// Makes a clip of VOD `vod_id` from `start` to `end` seconds, titled
/// with what's said in it; in the clip bar unless `shown` is false (one only
/// dragged out of the window).
#[tauri::command]
pub(crate) async fn add_clip(
    app: AppHandle,
    vod_id: i64,
    start: f64,
    end: f64,
    shown: Option<bool>,
) -> CmdResult<Clip> {
    let made = make_clips(&app, vod_id, vec![(start, end)], shown.unwrap_or(true), Same::Listed)?;
    Ok(made.into_iter().next().expect("a clip for its one range"))
}

/// Makes a clip of a stretch dragged from a VOD (dragout.ts `carry`): a
/// stretch of the VOD shown, or a piece of an edit, `start`..`end` seconds
/// of VOD `vod_id`, in that VOD's clip bar unless `shown` is false. As
/// `add_clip`, but the clip made already that it gives is one that plays
/// just that stretch (`Same::Plays`): a drag from a VOD is its footage, and
/// a clip listed at the stretch may have been changed in the editor. Its own
/// command, not a flag of `add_clip`'s, as C and a drag mean different
/// things by the same stretch.
#[tauri::command]
pub(crate) async fn add_piece_clip(
    app: AppHandle,
    vod_id: i64,
    start: f64,
    end: f64,
    shown: Option<bool>,
) -> CmdResult<Clip> {
    let made = make_clips(&app, vod_id, vec![(start, end)], shown.unwrap_or(true), Same::Plays)?;
    Ok(made.into_iter().next().expect("a clip for its one range"))
}

/// Makes each of `ranges` (`start`..`end` seconds of VOD `vod_id`) a clip in
/// its clip bar, in that order, as one change undo takes back whole (several
/// stretches selected, clipped at once).
#[tauri::command]
pub(crate) async fn add_clips(app: AppHandle, vod_id: i64, ranges: Vec<(f64, f64)>) -> CmdResult<Vec<Clip>> {
    make_clips(&app, vod_id, ranges, true, Same::Listed)
}

/// Makes each of `ranges` of VOD `vod_id` a clip in its clip bar, as
/// `add_clips` does, of stretches dragged from the VOD and dropped on its
/// clip bar (several picked): each gives a clip made already only if it
/// plays just that stretch, as `add_piece_clip`.
#[tauri::command]
pub(crate) async fn add_piece_clips(app: AppHandle, vod_id: i64, ranges: Vec<(f64, f64)>) -> CmdResult<Vec<Clip>> {
    make_clips(&app, vod_id, ranges, true, Same::Plays)
}

/// Which clip made already a stretch asked for again gives (`make_clips`).
#[derive(Clone, Copy)]
enum Same {
    /// The one its clip bar lists at that stretch, as the page finds it:
    /// C (`Db::vod_clip_of`).
    Listed,
    /// One that plays just that stretch: a stretch dragged from a VOD, the
    /// one shown or a piece of an edit (`Db::vod_clip_playing`).
    Plays,
}

/// What `add_clip` and `add_clips` do: a clip of each range (its end kept
/// within the VOD), each titled with what's said in it, as one change (all of
/// them, or none if one can't be made); then each is queued to be made. A
/// range with a clip already (C pressed twice) gives that one, as for an
/// edit (`make_edit_clips`), put in the clip bar if `shown`.
fn make_clips(app: &AppHandle, vod_id: i64, ranges: Vec<(f64, f64)>, shown: bool, same: Same) -> CmdResult<Vec<Clip>> {
    let state = app.state::<AppState>();
    let now = Settings::load(&state.paths.settings()).clip_encoding();
    let db = state.db.lock().unwrap();
    let (made, queued) = make_clips_in(&db, &state.history, vod_id, ranges, shown, now, same).map_err(err)?;
    history::let_go(app, &db);
    state.clips.queue_given(&db, &made, queued, shown);
    Ok(made)
}

/// What `make_clips` does in the library, recorded in `history`: the clips,
/// and those of them to be made.
fn make_clips_in(
    db: &Db,
    history: &history::History,
    vod_id: i64,
    ranges: Vec<(f64, f64)>,
    shown: bool,
    now: ClipEncoding,
    same: Same,
) -> Result<(Vec<Clip>, Vec<i64>)> {
    db.vod(vod_id)?.context("That VOD is gone.")?;
    let label = if ranges.len() == 1 { "Clip added" } else { "Clips added" };
    history.change(db, Doc::Vod(vod_id), label, |db| {
        let (mut made, mut queued) = (Vec::new(), Vec::new());
        for (start, end) in ranges {
            let had = match same {
                Same::Listed => db.vod_clip_of(vod_id, start, end)?,
                Same::Plays => db.vod_clip_playing(vod_id, start, end)?,
            };
            let clip = match had {
                Some(had) => {
                    if shown && !had.shown {
                        db.show_clip(had.id)?;
                    }
                    if again(db, &had, now)? {
                        queued.push(had.id);
                    }
                    db.clip(had.id)?.context("That clip is gone.")?
                }
                None => {
                    let words = db.words_between(vod_id, start, end)?;
                    let clip = db.add_clip(vod_id, start, end, &clips::title(&words, start), shown)?;
                    queued.push(clip.id);
                    clip
                }
            };
            made.push(clip);
        }
        Ok((made, queued))
    })
}

/// Moves clip `id` to `start`..`end`; its file is made again, as a new file
/// (`Db::next_clip_file`). The name it's handed out by follows the new range.
#[tauri::command]
pub(crate) async fn set_clip_range(app: AppHandle, id: i64, start: f64, end: f64) -> CmdResult<Clip> {
    let state = app.state::<AppState>();
    let clip = {
        let db = state.db.lock().unwrap();
        let clip = db.clip(id).map_err(err)?.ok_or("That clip is gone.")?;
        history::change(&app, &db, bar_doc(&clip), "Clip resized", |db| db.set_clip_range(id, start, end))
            .map_err(err)?;
        db.clip(id).map_err(err)?.ok_or("That clip is gone.")?
    };
    // Made once, at its new range: one waiting keeps its place, and isn't
    // listed with the jobs as still waiting once made.
    state.clips.stop(id);
    state.clips.queue_once(&state.db.lock().unwrap(), id);
    Ok(clip)
}

/// Clip `id`'s ends, as dragging its pill's edges moves them (`resize_clip`).
#[tauri::command]
pub(crate) async fn clip_ends(app: AppHandle, id: i64) -> CmdResult<Ends> {
    crate::with_reads(app, move |db| db.clip_ends(id)).await
}

/// Resizes clip `id` by its pill, without opening it: its `side` moved to
/// `at` seconds of the VOD of `piece`, the piece with that end (`clip_ends`),
/// as one change to the clip bar. Its file is made again.
#[tauri::command]
pub(crate) async fn resize_clip(app: AppHandle, id: i64, side: Side, piece: i64, at: f64) -> CmdResult<Clip> {
    let state = app.state::<AppState>();
    let db = state.db.lock().unwrap();
    let doc = bar_doc(&db.clip(id).map_err(err)?.ok_or("That clip is gone.")?);
    history::change(&app, &db, doc, "Clip resized", |db| db.resize_clip(id, side, piece, at)).map_err(err)?;
    crate::edits::remake_snippet(&app, &db, id);
    db.clip(id).map_err(err)?.ok_or_else(|| "That clip is gone.".into())
}

/// Puts clip `id` (one dragged out of the window) in the clip bar.
#[tauri::command]
pub(crate) async fn keep_clip(app: AppHandle, id: i64) -> CmdResult<Clip> {
    let state = app.state::<AppState>();
    let db = state.db.lock().unwrap();
    let doc = bar_doc(&db.clip(id).map_err(err)?.ok_or("That clip is gone.")?);
    history::change(&app, &db, doc, "Clip added", |db| db.show_clip(id)).map_err(err)?;
    // News of it too, in order with the cutter's (the page keeps the newest).
    emit(&app, &db, id);
    db.clip(id).map_err(err)?.ok_or_else(|| "That clip is gone.".into())
}

#[tauri::command]
pub(crate) async fn rename_clip(app: AppHandle, id: i64, title: String) -> CmdResult<Clip> {
    let title = clips::written_title(&title).ok_or("A clip needs a name.")?;
    let state = app.state::<AppState>();
    let db = state.db.lock().unwrap();
    let doc = bar_doc(&db.clip(id).map_err(err)?.ok_or("That clip is gone.")?);
    history::change(&app, &db, doc, "Clip renamed", |db| db.rename_clip(id, &title)).map_err(err)?;
    emit(&app, &db, id);
    db.clip(id).map_err(err)?.ok_or_else(|| "That clip is gone.".into())
}

/// Deletes clip `id`, and its file unless that was dragged out of the app
/// (it's someone else's then), or is kept for an undo, as it may be the last
/// copy (`only_copy`). One only dragged out, not in the clip bar, leaves no
/// step to undo: the bar is as it was. One a cut holds stays.
#[tauri::command]
pub(crate) async fn delete_clip(app: AppHandle, state: State<'_, AppState>, id: i64) -> CmdResult<()> {
    let db = state.db.lock().unwrap();
    let Some(clip) = db.clip(id).map_err(err)? else { return Ok(()) };
    // One a cut holds stays for its pastes: a drag of its stretch used it, and
    // is over (dragout.ts `forgetHidden`). The cut lets go of it once its copy
    // is over (`clipboard::let_go_once_kept`).
    if !clip.shown && crate::clipboard::held_by_cut(&app, id) {
        return Ok(());
    }
    delete_all(&app, &db, &[id], DELETED).map_err(err)
}

/// Deletes clips `ids` (several selected), as one change in each clip bar's
/// history: undone, they all come back. All of them go, or none do.
#[tauri::command]
pub(crate) async fn delete_clips(app: AppHandle, state: State<'_, AppState>, ids: Vec<i64>) -> CmdResult<()> {
    delete_all(&app, &state.db.lock().unwrap(), &ids, DELETED).map_err(err)
}

/// What a delete is called in undo, of one clip or several.
pub(crate) const DELETED: (&str, &str) = ("Clip deleted", "Clips deleted");

/// What `delete_clips` does: clips `ids` deleted in one transaction, each
/// clip bar's change recorded in `history` as `labels` says, for one clip or
/// several; then, once they're gone from the library, what's left of them
/// (`let_go`). Those that perhaps couldn't be made again (`only_copies`) are
/// held instead, for an undo. One that's gone, or one that can't be deleted,
/// leaves all of them as they were, files and all, and records nothing.
pub(crate) fn delete_all(app: &AppHandle, db: &Db, ids: &[i64], labels: (&'static str, &'static str)) -> Result<()> {
    let state = app.state::<AppState>();
    let keep = only_copies(db, ids)?;
    let (gone, held) = take_off_in(db, &state.history, ids, |clip| keep.contains(&clip.id), labels)?;
    taken_off(app, db, gone, &held);
    Ok(())
}

/// Clips just taken off their bars (`take_off_in`), as `take_off` does for
/// one: the files of those `gone` go once they're gone from the library, and
/// those `held` are held for undo and redo.
pub(crate) fn taken_off(app: &AppHandle, db: &Db, gone: Vec<Gone>, held: &[i64]) {
    for &id in held {
        if let Err(e) = hold_for_undo(app, db, id) {
            eprintln!("clip {id}, deleted: held for an undo: {e:#}");
        }
    }
    let_go(app, gone);
    history::let_go(app, db);
}

/// Ctrl+X's taking off of clips `ids` (copied just before, `copy_items`),
/// as one change in each clip bar's history, as `delete_clips` does: a clip
/// whose file the copy has is held for the cut's pastes (`clipboard::hold`),
/// off its bar with its file; any other is taken off as Delete does
/// (`take_off`).
#[tauri::command]
pub(crate) async fn cut_clips(app: AppHandle, state: State<'_, AppState>, ids: Vec<i64>) -> CmdResult<()> {
    let files = crate::clipboard::copied_files(&app);
    let db = state.db.lock().unwrap();
    let keep = only_copies(&db, &ids).map_err(err)?;
    let holds = |clip: &Clip| held_by(clip, &files) || keep.contains(&clip.id);
    let (gone, held) = take_off_in(&db, &state.history, &ids, holds, CUT).map_err(err)?;
    let in_copy = |id: &i64| db.clip(*id).ok().flatten().is_some_and(|clip| held_by(&clip, &files));
    let (cut, held): (Vec<i64>, Vec<i64>) = held.into_iter().partition(in_copy);
    crate::clipboard::hold(&app, &cut);
    for id in cut {
        emit(&app, &db, id);
    }
    taken_off(&app, &db, gone, &held);
    Ok(())
}

/// What a cut is called in undo, of one clip or several.
pub(crate) const CUT: (&str, &str) = ("Clip cut", "Clips cut");

/// Whether a cut holds `clip`: its file is one of `files` (those the cut's
/// copy has).
pub(crate) fn held_by(clip: &Clip, files: &[PathBuf]) -> bool {
    clip.file_path.as_ref().is_some_and(|f| files.iter().any(|c| c == Path::new(f)))
}

/// A clip deleted from the library, for `let_go`: with whether its file was
/// dragged out of the app (its names not the app's to delete then), and with
/// no file where that itself went to another app (`file_to_let_go`).
pub(crate) type Gone = (Clip, bool);

/// What `delete_all` does in the library, but the clips `hold` says are held
/// instead (a cut's, or an undo's): off their bar, kept with their files, and
/// out of the queue as they're held, not here. Those deleted, and the ids of
/// those held.
fn take_off_in(
    db: &Db,
    history: &history::History,
    ids: &[i64],
    hold: impl Fn(&Clip) -> bool,
    labels: (&'static str, &'static str),
) -> Result<(Vec<Gone>, Vec<i64>)> {
    let mut gone = Vec::new();
    for &id in ids {
        let mut clip = db.clip(id)?.context("That clip is gone.")?;
        let handed_out = db.clip_handed_out(id)?;
        if !hold(&clip) {
            clip.file_path = file_to_let_go(db, id, clip.file_path)?;
        }
        gone.push((clip, handed_out));
    }
    // Each clip bar as it was before any of them went.
    let mut docs: Vec<(Doc, Option<history::Snapshot>)> = Vec::new();
    for (clip, _) in &gone {
        let doc = bar_doc(clip);
        if !docs.iter().any(|(d, _)| *d == doc) {
            docs.push((doc, history::snapshot(db, doc).ok().flatten()));
        }
    }
    let (held, gone): (Vec<_>, Vec<_>) = gone.into_iter().partition(|(clip, _)| hold(clip));
    db.atomically(|db| {
        gone.iter().try_for_each(|(clip, _)| db.delete_clip(clip.id))?;
        held.iter().try_for_each(|(clip, _)| db.hide_clip(clip.id))
    })?;
    for (doc, before) in docs {
        let of_doc = |list: &[Gone]| list.iter().filter(|(c, _)| bar_doc(c) == doc).count();
        let label = if of_doc(&gone) + of_doc(&held) == 1 { labels.0 } else { labels.1 };
        history.record(db, doc, label, before);
    }
    Ok((gone, held.into_iter().map(|(clip, _)| clip.id).collect()))
}

/// Takes off a clip bar (VOD `vod_id`'s, or edit `edit_id`'s) the clips
/// whose file was deleted outside the app (in a file manager), as one change
/// undo can take back. Only when that's sure (`gone::is_gone`): a drive
/// that's away (unmounted, unplugged) takes none of them, nor does a library
/// that came without its clips' files.
#[tauri::command]
pub(crate) async fn forget_gone_clips(
    app: AppHandle,
    state: State<'_, AppState>,
    vod_id: Option<i64>,
    edit_id: Option<i64>,
) -> CmdResult<()> {
    let doc = match (vod_id, edit_id) {
        (Some(vod), None) => Doc::Vod(vod),
        (None, Some(edit)) => Doc::Edit(edit),
        _ => return Err("Say whose clip bar: a VOD's or an edit's.".into()),
    };
    let finished = |clip: &Clip| clip.shown && clip.status == ClipStatus::Ready;
    let files: Vec<(i64, String)> = {
        let db = state.db.lock().unwrap();
        let clips = match doc {
            Doc::Vod(vod) => db.clips(vod),
            Doc::Edit(edit) => db.bar_clips(edit),
        }
        .map_err(err)?;
        clips.into_iter().filter(finished).filter_map(|c| Some((c.id, c.file_path?))).collect()
    };
    // Looked at without the library held: a sleeping disk or a network folder
    // can take a while to answer.
    let paths = state.paths.clone();
    let gone = tauri::async_runtime::spawn_blocking(move || {
        files.into_iter().filter(|(_, path)| gone::is_gone(&paths, Path::new(path))).collect::<Vec<_>>()
    })
    .await
    .map_err(err)?;
    // (A test holds it here, looked at and not yet taken.)
    #[cfg(test)]
    crate::testkit::gone_looked(&state.paths.local);
    let db = state.db.lock().unwrap();
    // A change of its own in the bar's history: undone, the clips come back
    // (made again), apart from what was done before or after.
    // Only those as they were when looked at (not made again meanwhile).
    let mut taken = Vec::new();
    for (id, path) in gone {
        if db.clip(id).map_err(err)?.is_some_and(|c| finished(&c) && c.file_path.as_deref() == Some(&*path)) {
            taken.push(id);
        }
    }
    delete_all(&app, &db, &taken, ("Clip's file deleted", "Clips' files deleted")).map_err(err)?;
    if !taken.is_empty() {
        state.history.keep_redo(doc);
    }
    Ok(())
}

/// Takes clip `id` off its bar as a change undo can take back: deleted
/// (`remove`), since an undo makes it again; but one that perhaps couldn't be
/// (`only_copy`) is held, off its bar with its file as a cut holds its clips,
/// for as long as an undo or a redo may ask for it (`history::let_go`). The
/// page is told it's gone either way.
pub(crate) fn take_off(app: &AppHandle, db: &Db, id: i64) -> Result<()> {
    let Some(clip) = db.clip(id)? else { return Ok(()) };
    if !only_copy(db, &clip)? {
        return remove(app, db, id);
    }
    hold_for_undo(app, db, id)
}

/// Clip `id`, off its bar with its file, held for undo and redo
/// (`Db::hold_clip`); gone, for the page, until one brings it back, and not
/// made again meanwhile, nor its video fetched for it (`clipboard::unhold`
/// asks for it again).
fn hold_for_undo(app: &AppHandle, db: &Db, id: i64) -> Result<()> {
    db.hold_clip(id)?;
    app.state::<AppState>().clips.cancel(id);
    crate::page::emit(app, "clip-removed", id);
    Ok(())
}

/// Whether `clip`'s file may be the last copy of what it plays, or was made
/// to: a video of it isn't on this computer (`footage::on_this_computer`),
/// whether it's gone, or on a site, which may not have it any more. Asked of
/// the videos themselves, not of what else here holds some of them
/// (`footage::find`): that's this very clip's file, or a section that goes.
pub(crate) fn only_copy(db: &Db, clip: &Clip) -> Result<bool> {
    if !clip.file_path.as_deref().is_some_and(|file| Path::new(file).is_file()) {
        return Ok(false);
    }
    let Some(now) = db.edit_state(clip.id)? else { return Ok(false) };
    let of = |state: &vodscribe_core::edits::EditState| state.items.iter().filter_map(|i| i.vod_id).collect::<Vec<_>>();
    let (mut vods, before) = (of(&now), of(&db.before_kept(&now)?));
    // One taken out since the file was made, which an undo may put back.
    let had = db.file_made_of(clip.id)?.map(|made| vodscribe_core::edits::footage_in(&made)).unwrap_or_default();
    vods.extend(had.into_iter().filter(|vod| !before.contains(vod)));
    Ok(vods.into_iter().any(|vod| !crate::footage::on_this_computer(db, vod)))
}

/// Those of clips `ids` whose files may be the last copies (`only_copy`).
fn only_copies(db: &Db, ids: &[i64]) -> Result<Vec<i64>> {
    let mut keep = Vec::new();
    for &id in ids {
        if db.clip(id)?.is_some_and(|clip| only_copy(db, &clip).unwrap_or(true)) {
            keep.push(id);
        }
    }
    Ok(keep)
}

/// A file kept only so that an undo or a redo can bring a deleted clip back
/// with it (`held_files`).
#[derive(PartialEq)]
struct HeldFile {
    clip: i64,
    path: PathBuf,
    /// Whether it's the file of a clip that's held itself (`Db::hold_clip`),
    /// which goes with it; else one only listed to stay (`files::ForUndo`).
    own: bool,
}

/// The files of deleted clips kept for undo and redo alone, which Settings
/// sizes and deletes: those of the clips held for that (`hold_for_undo`; what a
/// cut holds, `clipboard::hold`, isn't), and those listed to stay of clips that
/// are on no bar (`keep_for_redo`, or a make before a deleted clip's last,
/// `replacing`). Not one wanted for anything else: one the last copy has, or
/// a clip pasted from it is to be given; one another app may have, or a drag
/// is handing out, by a name or itself.
fn held_files(app: &AppHandle, db: &Db) -> Result<Vec<HeldFile>> {
    let state = app.state::<AppState>();
    let paths = &state.paths;
    let held = db.held_clips()?;
    let mut files = Vec::new();
    for &id in &held {
        let file = db.clip(id)?.and_then(|clip| clip.file_path).filter(|file| own_file(paths, id, file));
        if let Some(file) = file.map(PathBuf::from).filter(|file| file.is_file())
            && !db.clip_handed_out(id)?
        {
            files.push(HeldFile { clip: id, path: file, own: true });
        }
    }
    for (id, path) in crate::files::all_for_undo(paths) {
        // (Its own file may be listed too: one whose edit couldn't go with it.)
        let deleted = db
            .clip(id)?
            .is_none_or(|clip| held.contains(&id) && clip.file_path.is_none_or(|file| Path::new(&file) != path));
        // A name of one listed so is one another app may have (`let_go_make`).
        if deleted && names_of(paths, id, &path).is_empty() {
            files.push(HeldFile { clip: id, path, own: false });
        }
    }
    let copied = crate::clipboard::copied_files(app);
    files.retain(|file| {
        !copied.contains(&file.path) && !state.clips.awaits(db, &file.path) && !state.clips.is_giving(file.clip)
    });
    Ok(files)
}

/// Bytes the files of deleted clips take that are kept for undo and redo alone
/// (`held_files`). One kept under two names (`have_back`) counts once.
#[tauri::command]
pub(crate) async fn held_clips_size(app: AppHandle) -> CmdResult<u64> {
    tauri::async_runtime::spawn_blocking(move || {
        let files = held_files(&app, &app.state::<AppState>().db.lock().unwrap()).map_err(err)?;
        let again = |i: usize, file: &HeldFile| {
            files[..i].iter().any(|f| f.clip == file.clip && vodscribe_core::given::same_file(&f.path, &file.path))
        };
        let counted = files.iter().enumerate().filter(|&(i, file)| !again(i, file));
        Ok(counted.filter_map(|(_, file)| std::fs::metadata(&file.path).ok()).map(|m| m.len()).sum())
    })
    .await
    .map_err(err)?
}

/// Deletes those files now: an undo or a redo that brings such a clip back has
/// it made again, as of any other deleted, or refused if its video is gone. One
/// that can't be deleted (open in another program, on Windows) stays, with its
/// clip held still, and the error says so once the rest are gone.
#[tauri::command]
pub(crate) async fn delete_held_clips(app: AppHandle) -> CmdResult<()> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let unread = |e: anyhow::Error| {
            eprintln!("deleted clips' files not deleted: {e:#}");
            "Nothing was deleted: VODscribe couldn't read or write your library.".to_string()
        };
        // As at a start (`tidy_at_start`): a power cut that undid what became
        // of them (a paste given a copy, say) would find them gone.
        vodscribe_core::db::flush(&state.paths).map_err(unread)?;
        let db = state.db.lock().unwrap();
        let mut left = 0;
        for file in held_files(&app, &db).map_err(unread)? {
            if let Err(e) = delete_held(&app, &db, &file) {
                eprintln!("clip {}, deleted: its file stays for now: {e:#}", file.clip);
                left += 1;
            }
        }
        match left {
            0 => Ok(()),
            1 => Err(
                "One file couldn't be deleted. Another program may have it open. It goes when VODscribe next starts."
                    .into(),
            ),
            n => Err(format!(
                "{n} files couldn't be deleted. Another program may have them open. They go when VODscribe next starts."
            )),
        }
    })
    .await
    .map_err(err)?
}

/// Deletes `file`, and with it the clip whose own it is: both or neither, so
/// no undo puts a clip back whose file is gone.
fn delete_held(app: &AppHandle, db: &Db, file: &HeldFile) -> Result<()> {
    let gone = db.atomically(|db| {
        let gone = if file.own { delete_in(db, file.clip)? } else { None };
        delete_names(db.files(), file.clip, &file.path);
        std::fs::remove_file(&file.path)?;
        Ok(gone)
    })?;
    let_go(app, gone);
    Ok(())
}

/// Deletes clip `id` (taking it out of the queue, or stopping its cut), and its file unless that was
/// dragged out of the app, and tells the page (`clip-removed`). As a change of its own: in one
/// with more to it, which may yet be taken back whole, `delete_in`, then `let_go` once that's made.
pub(crate) fn remove(app: &AppHandle, db: &Db, id: i64) -> Result<()> {
    let Some(clip) = db.clip(id)? else { return Ok(()) };
    // One off its bar already loses its files first: killed in between, the
    // next start does the rest (`tidy_at_start`), which would find nothing
    // that says whose a file left without its clip is. (One that couldn't be
    // deleted then is off its bar still, and goes at that start.)
    if !clip.shown {
        let state = app.state::<AppState>();
        state.clips.cancel(id);
        let handed_out = db.clip_handed_out(id)? || state.clips.is_giving(id);
        let_go_files(&state.paths, id, file_to_let_go(db, id, clip.file_path)?.as_deref(), handed_out);
    }
    let gone = delete_in(db, id)?;
    let_go(app, gone);
    Ok(())
}

/// Deletes clip `id` from the library: what's left of it, for `let_go`; none if it's gone already.
pub(crate) fn delete_in(db: &Db, id: i64) -> Result<Option<Gone>> {
    let Some(mut clip) = db.clip(id)? else { return Ok(None) };
    let handed_out = db.clip_handed_out(id)?;
    clip.file_path = file_to_let_go(db, id, clip.file_path)?;
    db.delete_clip(id)?;
    Ok(Some((clip, handed_out)))
}

/// Lets go of clips `gone` from the library, which is still held, so one whose
/// turn has just come finds itself gone: each out of the queue, or its encode
/// stopped (its part file deleted), its files deleted and the page told
/// (`after_delete`). Only once their delete is made for good: one the library
/// took back would leave them there with no file, or to be made by no job.
pub(crate) fn let_go(app: &AppHandle, gone: impl IntoIterator<Item = Gone>) {
    for (clip, handed_out) in gone {
        app.state::<AppState>().clips.cancel(clip.id);
        after_delete(app, clip.id, clip.file_path, handed_out);
    }
}

/// What's left of clip `id` once it's gone from the library: its files
/// (`let_go_files`) and its thumbnail deleted, and the page told. A drag
/// handing it out now keeps its names, as the app it's let go on may yet take
/// them (`Cutter::is_giving`; asked under the library's hold it was deleted
/// under, which that drag's end waits for: `DragOut::taken`).
pub(crate) fn after_delete(app: &AppHandle, id: i64, file: Option<String>, handed_out: bool) {
    crate::clipboard::forget(app, id);
    let state = app.state::<AppState>();
    let_go_files(&state.paths, id, file.as_deref(), handed_out || state.clips.is_giving(id));
    let _ = std::fs::remove_file(thumb_path(app, id));
    crate::page::emit(app, "clip-removed", id);
}

/// Shows clip `id`'s file in the system file manager, under the name it's
/// handed out by (`shown`): from there it's the user's to take.
#[tauri::command]
pub(crate) async fn show_clip(app: AppHandle, id: i64) -> CmdResult<()> {
    let of = move |app: &AppHandle, db: &Db| {
        let paths = &app.state::<AppState>().paths;
        let clip = db.clip(id).map_err(err)?.ok_or("That clip is gone.")?;
        let path = PathBuf::from(clip.file_path.ok_or("That clip's file isn't made yet.")?);
        if !path.is_file() {
            return Err(match gone::is_gone(paths, &path) {
                true => "That clip's file is gone.".into(),
                false => "That clip's file isn't there. Its disk may not be connected.".into(),
            });
        }
        let format = Settings::load(&paths.settings()).clip_encoding().format();
        let name = as_file(&shown_name(db, format, id), &path);
        Ok((path, name))
    };
    show(app, id, of, move |app, db, given| hand_out(db, &app.state::<AppState>().paths, id, given).map_err(err)).await
}

/// Shows clip (or edit) `id`'s file in the system file manager (`shown`),
/// off the threads the commands run on, as it may be copied.
pub(crate) async fn show(
    app: AppHandle,
    id: i64,
    of: impl Fn(&AppHandle, &Db) -> CmdResult<(PathBuf, String)> + Send + 'static,
    note: impl Fn(&AppHandle, &Db, &Path) -> CmdResult<()> + Send + 'static,
) -> CmdResult<()> {
    let named = app.clone();
    let path = tauri::async_runtime::spawn_blocking(move || {
        shown(&named, id, |db| of(&named, db), |db, given| note(&named, db, given))
    });
    let path = path.await.map_err(err)??;
    keep_note(&app);
    crate::system::reveal(&app, &path)
}

/// VOD `vod_id`'s marks on its timeline, in time order.
#[tauri::command]
pub(crate) async fn list_marks(app: AppHandle, vod_id: i64) -> CmdResult<Vec<Mark>> {
    crate::with_reads(app, move |db| db.marks(vod_id)).await
}

/// Edit `id`'s own marks on its timeline, in time order: each where its
/// moment plays (`vodscribe_core::edits::place_marks`).
#[tauri::command]
pub(crate) async fn edit_marks(app: AppHandle, id: i64) -> CmdResult<Vec<Mark>> {
    crate::with_reads(app, move |db| Ok(place_marks(&db.edit_pieces(id)?, &db.clip_marks(id)?))).await
}

/// A mark `add_edit_mark` answers.
#[derive(Serialize)]
pub(crate) struct AddedMark {
    #[serde(flatten)]
    mark: Mark,
    /// Whether it was there already, so nothing was added.
    there: bool,
}

/// The chapters and highlights of its VODs removed from edit `id`, those
/// that would show on its timeline (`Db::removed_marks`).
#[tauri::command]
pub(crate) async fn removed_marks(app: AppHandle, id: i64) -> CmdResult<Vec<Mark>> {
    crate::with_reads(app, move |db| db.removed_marks(id)).await
}

/// Puts back in edit `id` what `removed_marks` lists, as one step.
#[tauri::command]
pub(crate) async fn put_back_marks(app: AppHandle, state: State<'_, AppState>, id: i64) -> CmdResult<()> {
    let db = state.db.lock().unwrap();
    history::change(&app, &db, Doc::Edit(id), "Marks put back", |db| db.put_back_removed(id)).map_err(err)?;
    // A rendered one's video would have its chapters otherwise: its row says so.
    tell_edit(&app, &db, Doc::Edit(id));
    Ok(())
}

/// Puts a mark (a cut, chapter or highlight) in edit `edit_id` at `time`
/// seconds of its timeline: on the moment of the VOD playing there. Its
/// `start` is where it shows (`place_marks`): `time`, or, in an edit that
/// plays that moment more than once, where it first does. With one of its
/// kind less than `within` seconds from there already (the page says half a
/// frame), that one is answered and nothing is added: each press where the
/// moment plays again would put one more on top of it. At `time` itself the
/// page has looked.
#[tauri::command]
pub(crate) async fn add_edit_mark(
    app: AppHandle,
    state: State<'_, AppState>,
    edit_id: i64,
    time: f64,
    kind: String,
    text: Option<String>,
    within: Option<f64>,
) -> CmdResult<AddedMark> {
    if !MARK_KINDS.contains(&kind.as_str()) {
        return Err("That isn't a kind of mark.".into());
    }
    let db = state.db.lock().unwrap();
    let pieces = db.edit_pieces(edit_id).map_err(err)?;
    let (vod_id, at) = source_at(&pieces, time).ok_or("A mark has to be within the edit.")?;
    let text = mark_text(text);
    let new = MarkAt {
        vod_id,
        kind: kind.clone(),
        at: Flicks::from_seconds(at),
        text: text.clone(),
        detail: Default::default(),
    };
    let start = place_marks(&pieces, &[(0, new)]).first().map_or(time, |m| m.start);
    let within = within.unwrap_or(0.0);
    if (start - time).abs() >= within {
        let near = |m: &Mark| m.kind == kind && (m.start - start).abs() < within;
        if let Some(mark) = place_marks(&pieces, &db.clip_marks(edit_id).map_err(err)?).into_iter().find(near) {
            return Ok(AddedMark { mark, there: true });
        }
    }
    let add = |db: &Db| db.add_clip_mark(edit_id, vod_id, &kind, at, text.as_deref());
    let id = history::change(&app, &db, Doc::Edit(edit_id), added(&kind), add).map_err(err)?;
    tell_edit(&app, &db, Doc::Edit(edit_id));
    Ok(AddedMark { mark: Mark { id, vod_id, kind, start, text, detail: Default::default() }, there: false })
}

/// The history a mark's changes go in: its VOD's, or its edit's.
fn mark_history(db: &Db, id: i64) -> CmdResult<Option<Doc>> {
    Ok(db.mark_doc(id).map_err(err)?.map(|d| match d {
        MarkDoc::Vod(vod) => Doc::Vod(vod),
        MarkDoc::Edit(edit) => Doc::Edit(edit),
    }))
}

/// News of `doc`, a mark in it changed, if it's an edit: a rendered one's
/// video would have its chapters otherwise, which its row then says
/// (`Edit::current`).
fn tell_edit(app: &AppHandle, db: &Db, doc: Doc) {
    if let Doc::Edit(id) = doc {
        crate::edits::emit(app, db, id);
    }
}

/// How undo names adding a mark of `kind`.
fn added(kind: &str) -> &'static str {
    match kind {
        "chapter" => "Chapter added",
        "highlight" => "Highlight added",
        _ => "Cut added",
    }
}

/// What a mark can be (`db::Mark`).
const MARK_KINDS: [&str; 3] = ["cut", "chapter", "highlight"];

/// A mark's title or note (`clips::written_title`).
fn mark_text(text: Option<String>) -> Option<String> {
    text.as_deref().and_then(clips::written_title)
}

/// Puts a mark on VOD `vod_id`'s timeline at `time` seconds: a cut (between
/// two frames) unless `kind` says a chapter or a highlight, with its `text`.
/// A time outside the VOD is refused (`clips::check_mark`).
#[tauri::command]
pub(crate) async fn add_mark(
    app: AppHandle,
    state: State<'_, AppState>,
    vod_id: i64,
    time: f64,
    kind: Option<String>,
    text: Option<String>,
) -> CmdResult<Mark> {
    let kind = kind.unwrap_or_else(|| "cut".into());
    if !MARK_KINDS.contains(&kind.as_str()) {
        return Err("That isn't a kind of mark.".into());
    }
    let db = state.db.lock().unwrap();
    db.vod(vod_id).map_err(err)?.ok_or("That VOD is gone.")?;
    let add = |db: &Db| db.add_mark(vod_id, &kind, time, mark_text(text).as_deref());
    history::change(&app, &db, Doc::Vod(vod_id), added(&kind), add).map_err(err)
}

/// Sets mark `id`'s title (a chapter's) or note (a highlight's).
#[tauri::command]
pub(crate) async fn set_mark_text(app: AppHandle, id: i64, text: Option<String>) -> CmdResult<()> {
    marking(&app, id, "Text changed", None, |db, _| db.set_mark_text(id, mark_text(text).as_deref()))
}

/// Runs `change` on mark `id` (false if it's gone), recording it in its
/// VOD's or edit's history as `label` (`history::change_moving`).
fn marking(
    app: &AppHandle,
    id: i64,
    label: &'static str,
    moved: Option<Moved>,
    change: impl FnOnce(&Db, Doc) -> anyhow::Result<bool>,
) -> CmdResult<()> {
    let state = app.state::<AppState>();
    let db = state.db.lock().unwrap();
    let Some(doc) = mark_history(&db, id)? else { return Err("That mark is gone.".into()) };
    let work = |db: &Db| match change(db, doc)? {
        true => Ok(()),
        false => anyhow::bail!("That mark is gone."),
    };
    history::change_moving(app, &db, doc, label, moved, work).map_err(err)?;
    tell_edit(app, &db, doc);
    Ok(())
}

/// Moves mark `id` to `time` seconds of its VOD (`clips::check_mark`), or of
/// its edit's timeline; `held`, by a key held down since the move before
/// (`history::Moved`).
#[tauri::command]
pub(crate) async fn move_mark(app: AppHandle, id: i64, time: f64, held: Option<bool>) -> CmdResult<()> {
    let moved = Some(Moved { id, held: held.unwrap_or(false) });
    // In an edit, `time` is of its timeline: the mark goes to the moment playing there.
    marking(&app, id, "Mark moved", moved, |db, doc| match doc {
        Doc::Vod(_) => db.move_mark(id, time),
        Doc::Edit(edit) => match source_at(&db.edit_pieces(edit)?, time) {
            Some((vod, at)) => db.move_mark_to(id, vod, at),
            None => anyhow::bail!("A mark has to be within the edit."),
        },
    })
}

#[tauri::command]
pub(crate) async fn delete_mark(app: AppHandle, state: State<'_, AppState>, id: i64) -> CmdResult<()> {
    if state.db.lock().unwrap().mark_doc(id).map_err(err)?.is_none() {
        return Ok(());
    }
    marking(&app, id, "Mark removed", None, |db, doc| match doc {
        Doc::Vod(_) => db.delete_mark(id).map(|()| true),
        Doc::Edit(_) => db.remove_edit_mark(id),
    })
}

/// Takes away mark `id`, just added and cancelled (Escape in its title box),
/// as if it had never been made: its adding leaves undo's history too. With
/// anything changed since, it's an ordinary removal.
#[tauri::command]
pub(crate) async fn cancel_mark(app: AppHandle, state: State<'_, AppState>, id: i64) -> CmdResult<()> {
    let db = state.db.lock().unwrap();
    let Some(doc) = mark_history(&db, id)? else { return Ok(()) };
    let before = history::snapshot(&db, doc).ok().flatten();
    db.cancel_mark(id).map_err(err)?;
    if state.history.unrecord(&db, doc) {
        history::changed(&app, &db, doc);
    } else {
        history::record(&app, &db, doc, "Mark removed", before);
    }
    tell_edit(&app, &db, doc);
    Ok(())
}

/// Shown while a clip with no picture (sound alone) is dragged.
const DRAG_ICON: &[u8] = include_bytes!("../icons/64x64.png");

/// Whether a clip whose file isn't made yet can be dragged out of the window:
/// the system's drag begins at once and the file goes to where it's dropped
/// once it's made (a file manager waits for it; an app that takes only files
/// already made gets none, and the page says so: `DragEnded`). Linux, macOS
/// and Windows; there VODSCRIBE_DRAG_WAITS=1 goes back to waiting for the
/// files at the window's edge before the drag begins (dragout.ts). That
/// switch is a developer's fallback, not a setting: no changelog, support
/// page or dialog names it.
pub(crate) fn drags_before_made(app: &AppHandle) -> bool {
    cfg!(any(target_os = "linux", target_os = "macos", windows))
        && crate::system::var(app, "VODSCRIBE_DRAG_WAITS").as_deref() != Some("1")
}

/// Whether the page may drag clips out before their files are made
/// (`drags_before_made`); else it waits for them first.
#[tauri::command]
pub(crate) fn drag_before_made(app: AppHandle) -> bool {
    drags_before_made(&app)
}

/// Where a file being dragged out is: made, at its path; still being made;
/// or not going to be (its clip failed or is gone), and why.
pub(crate) enum Made {
    Ready(PathBuf),
    Making,
    Failed(String),
}

/// How long the main thread waits for the library: a moment.
const BRIEFLY: Duration = Duration::from_millis(50);

/// The library, unless it's busy for longer than `patience` (asked on the
/// main thread, which never waits on it for long).
fn briefly(db: &Mutex<Db>, patience: Duration) -> Option<MutexGuard<'_, Db>> {
    let end = Instant::now() + patience;
    loop {
        match db.try_lock() {
            Ok(db) => return Some(db),
            Err(std::sync::TryLockError::Poisoned(e)) => return Some(e.into_inner()),
            Err(std::sync::TryLockError::WouldBlock) if Instant::now() < end => {
                std::thread::sleep(Duration::from_millis(2))
            }
            Err(std::sync::TryLockError::WouldBlock) => return None,
        }
    }
}

/// Clip `id`'s file as a drag hands it out, under `name` (`linked_out`), if
/// it's made; None while the library is busy (for longer than `patience`:
/// `briefly`). With that file's own extension: `name` was given before it was made, and the format
/// may have been switched before its making began. Named under the library's
/// lock: a delete lets go of the clip's names under it too (`remove`), so it
/// comes wholly before or after. Between them, a name linked after the
/// delete had looked for them stayed, a full-size file that no clip named
/// and nothing removed. Where no name can be made, the clip's own file is
/// handed out and noted so at once (`Db::hand_out_clip_file`), not when the
/// drop is over: a remake ending in between would delete it from under the
/// app that has it. While another connection is writing, that can't be noted,
/// and it isn't handed out yet either. If the drop never comes, it's kept all
/// the same.
fn hand_out_made(app: &AppHandle, id: i64, name: &str, patience: Duration) -> Option<Made> {
    let state = app.state::<AppState>();
    let db = briefly(&state.db, patience)?;
    hand_out_held(app, &db, id, name, patience)
}

/// `hand_out_made`, the library already held, and waiting `wait` for another
/// connection's write; an edit's rendered video too (`edits::linked_out`).
pub(crate) fn hand_out_held(app: &AppHandle, db: &Db, id: i64, name: &str, wait: Duration) -> Option<Made> {
    let paths = &app.state::<AppState>().paths;
    Some(match made_in(db, id) {
        Made::Ready(file) => {
            let given = linked_out(paths, id, &file, &as_file(name, &file));
            if !given.starts_with(paths.clip_names(id)) {
                let note = move |db: &Db| db.hand_out_clip_file(id);
                match db.within(wait, note) {
                    Err(e) if vodscribe_core::db::is_busy(&e) => return None,
                    Err(_) => note_later(app, note),
                    Ok(()) => {}
                }
            }
            Made::Ready(given)
        }
        other => other,
    })
}

/// Where clip `id`'s file is, as `db` has it.
fn made_in(db: &Db, id: i64) -> Made {
    match db.clip(id) {
        Ok(Some(clip)) => match clip.status {
            ClipStatus::Ready => match clip.file_path.map(PathBuf::from).filter(|p| p.is_file()) {
                Some(path) => Made::Ready(path),
                None => Made::Failed("Its file is gone.".into()),
            },
            ClipStatus::Waiting | ClipStatus::Cutting => Made::Making,
            ClipStatus::Error => Made::Failed(clip.error.unwrap_or_else(|| "unknown error".into())),
        },
        Ok(None) => Made::Failed("That clip is gone.".into()),
        Err(e) => Made::Failed(format!("{e:#}")),
    }
}

/// Starts dragging clip `id`'s file out of the window, into another app (a
/// video editor, a file manager), or several clips' files in one drag (the
/// header names them, `3,5,8`, in their order). Takes the clips' ids, not
/// paths, so the interface can't offer any other file. Called while the
/// mouse button is still down; the drag then belongs to the system. A clip
/// whose file is still being made can go (`drags_before_made`): it's made
/// next, and handed over once it's there. False if the drag didn't begin,
/// the button up before it could.
#[tauri::command]
pub(crate) async fn drag_clip(
    app: AppHandle,
    window: crate::WebviewWindow,
    request: tauri::ipc::Request<'_>,
) -> CmdResult<bool> {
    // The clips in a header, the picture as the request's bytes (a PNG is
    // tens of KB: a JSON array of its numbers took a moment to send).
    let ids: Vec<i64> = request
        .headers()
        .get("clip")
        .and_then(|v| v.to_str().ok()?.split(',').map(|id| id.trim().parse().ok()).collect())
        .filter(|ids: &Vec<i64>| !ids.is_empty())
        .ok_or("No clip named.")?;
    let number = request.headers().get("drag").and_then(|v| v.to_str().ok()?.parse().ok());
    let image = match request.body() {
        tauri::ipc::InvokeBody::Raw(bytes) if !bytes.is_empty() => Some(bytes.clone()),
        _ => None,
    };
    // (Off the main thread: waits for the library, as long as a cut holds it.)
    // One that failed (its download blocked, say) still goes where the drag
    // can wait for its files: why is said only if it's let go on another app
    // (`start_drag`), and nothing lands there.
    for &id in &ids {
        match made_in(&app.state::<AppState>().db.lock().unwrap(), id) {
            Made::Ready(_) => {}
            Made::Making | Made::Failed(_) if drags_before_made(&app) => {}
            Made::Making => return Err("That clip's file isn't made yet.".into()),
            Made::Failed(why) => return Err(format!("Couldn't make the clip: {why}")),
        }
    }
    // Those still to make go next, in their order: the drag waits for them.
    // One no job has too, which it would wait for in vain.
    let state = app.state::<AppState>();
    {
        let db = state.db.lock().unwrap();
        for &id in ids.iter().rev() {
            let left = || db.clip(id).ok().flatten().is_some_and(|c| state.clips.is_left(&c));
            if state.clips.is_waiting(id) || left() {
                state.clips.queue_first(&db, id);
            }
        }
    }
    // The picture the interface drew (the frame over its waveform), if it's a
    // PNG of reasonable size; else the first clip's first frame.
    let drawn = image.filter(|png| fits_a_drag(png));
    let image = drawn.or_else(|| std::fs::read(thumb_path(&app, ids[0])).ok().filter(|png| fits_a_drag(png)));
    let (names, resolve, promised) = {
        let state = app.state::<AppState>();
        let settings = Settings::load(&state.paths.settings());
        let format = settings.clip_encoding().format();
        let db = state.db.lock().unwrap();
        // Before they're named, so that each is made as its name says.
        let promised = state.clips.promise(&ids, settings.clip_encoding());
        let name = |id| drag_name(&db, state.clips.format_of(&db, id, format), id);
        let names: Vec<_> = ids.iter().map(|&id| Outgoing { name: name(id), job: Some(id), own: false }).collect();
        let named: Vec<_> = names.iter().map(|o| o.name.as_str()).collect();
        let resolve = crate::resolve::Watch::new(crate::resolve::applies(&settings, &named));
        (names, resolve, promised)
    };
    let listed: Vec<(i64, String)> = names.iter().zip(&ids).map(|(o, &id)| (id, o.name.clone())).collect();
    let handing = Arc::new(DragOut::new(app.clone(), listed));
    // (Noted by the drag itself from here on.)
    drop(promised);
    let file = {
        let handing = handing.clone();
        move |index| Some(handing.file(index))
    };
    let ending = handing.clone();
    let taken = move || handing.taken();
    let out = ids.clone();
    let cutter = app.clone();
    // Let go on another app: their making is listed with the jobs (Cancel
    // there refuses them), until the drag is over.
    // Counted once each way, and over only if it was let go there.
    let (asked, telling) = (out.clone(), cutter.clone());
    let let_go = AtomicBool::new(false);
    let dropped = move |out_now: bool| {
        // Its end (after `taken`), however it ended.
        if !out_now {
            ending.over();
        }
        if let_go.swap(out_now, std::sync::atomic::Ordering::SeqCst) == out_now {
            return;
        }
        cutter.state::<AppState>().clips.dragged_out(&out, out_now);
        crate::job_list::changed(&cutter);
    };
    // The app they were let go on waits for some still being made: the page
    // says so ("drag-making"), once, as that app may show nothing till they
    // come.
    let told = AtomicBool::new(false);
    let waited = move || {
        // (Each file waited for says so, all at once.)
        if told.load(std::sync::atomic::Ordering::SeqCst) {
            return;
        }
        // (The library busy: taken as still being made, as the drag does.)
        let making = match briefly(&telling.state::<AppState>().db, BRIEFLY) {
            Some(db) => asked.iter().filter(|&&id| matches!(made_in(&db, id), Made::Making)).count(),
            None => asked.len(),
        };
        if making > 0 && !told.swap(true, std::sync::atomic::Ordering::SeqCst) {
            crate::page::emit(&telling, "drag-making", DragMaking { drag: number, making });
        }
    };
    drag_file(window, number, names, file, image, resolve, taken, dropped, waited).await
}

/// Clips' files as a drag out of the window hands them out (`drag_clip`).
/// Each is asked after on its own, on the main thread, and a look at the drag
/// asks after every one. The library is waited for once in a look: found
/// busy, it's only tried for the others.
pub(crate) struct DragOut {
    app: AppHandle,
    /// Each clip's id, and the name it goes by.
    clips: Vec<(i64, String)>,
    /// Noted as being handed out (`Cutter::giving`) till the drag is over.
    giving: Mutex<Option<Giving>>,
    /// When the library was last found busy.
    busy: Mutex<Option<Instant>>,
}

/// How long the library, found busy, is only tried for (`DragOut`): about as
/// long as the system waits before it looks at a drag again.
const STILL_BUSY: Duration = Duration::from_millis(100);

impl DragOut {
    pub(crate) fn new(app: AppHandle, clips: Vec<(i64, String)>) -> Self {
        let ids: Vec<i64> = clips.iter().map(|(id, _)| *id).collect();
        let giving = Mutex::new(Some(app.state::<AppState>().clips.giving(&ids)));
        DragOut { app, clips, giving, busy: Mutex::default() }
    }

    /// The drag is over, taken or not: the names it gave are another app's
    /// if `taken` noted so, else the app's again to delete with the make they
    /// hold (`let_go_make`).
    pub(crate) fn over(&self) {
        self.giving.lock().unwrap().take();
    }

    /// Where the file of the `index`th clip is, as the receiver asks: under
    /// the name it goes by (`linked_out`), for an app that takes the file
    /// itself (Linux's addresses, Windows' CF_HDROP, macOS's file address);
    /// one that copies it names its copy so anyway. Still being made while
    /// the library is busy. A clip's own file, where no name could be made,
    /// is noted as handed out as it's given (`hand_out_made`).
    pub(crate) fn file(&self, index: usize) -> Made {
        let Some((id, name)) = self.clips.get(index) else { return Made::Failed("That clip is gone.".into()) };
        let mut busy = self.busy.lock().unwrap();
        let patience = if busy.is_some_and(|at| at.elapsed() < STILL_BUSY) { Duration::ZERO } else { BRIEFLY };
        let made = hand_out_made(&self.app, *id, name, patience);
        if made.is_none() && !patience.is_zero() {
            *busy = Some(Instant::now());
        }
        made.unwrap_or(Made::Making)
    }

    /// Another app has them (not when the drag begins: called off, or dropped
    /// on nothing, the names are still the app's to delete): noted
    /// (`Db::hand_out_clip`).
    pub(crate) fn taken(&self) {
        let state = self.app.state::<AppState>();
        let db = state.db.lock().unwrap();
        for &(id, _) in &self.clips {
            note_given(&self.app, &db, move |db| db.hand_out_clip(id));
        }
    }
}

/// How the system's drag of files out of the window ended, as the page hears
/// it ("drag-ended"): whether they went to another app; if they never came
/// because one couldn't be made, why (not for one canceled); and whether they
/// didn't because the app they were let go on takes only files already made
/// (`finished_only`, `receiver` its name where the system says it), so the
/// page says so and keeps them in the clip bar to drag again once they are.
#[derive(Serialize, Clone, Default, Debug, PartialEq)]
pub(crate) struct DragEnded {
    /// The page's number for the drag (`drag_clip`'s "drag" header), so it
    /// knows its end from another's still pending; none for an edit's.
    pub(crate) drag: Option<u64>,
    pub(crate) delivered: bool,
    pub(crate) failed: Option<String>,
    pub(crate) finished_only: bool,
    pub(crate) receiver: Option<String>,
    /// Let go on DaVinci Resolve, or perhaps (`resolve`): the page asks
    /// whether to make clips as MOV.
    pub(crate) resolve: Option<crate::resolve::ResolveDrop>,
}

/// A drag of clips' files out of the window let go on another app before
/// they were all made, as the page hears it ("drag-making"): the page's
/// number for the drag, and how many are still being made.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub(crate) struct DragMaking {
    pub(crate) drag: Option<u64>,
    pub(crate) making: usize,
}

/// A file in a drag out of the window: the name it goes by where it's
/// dropped, known before it's made (macOS names a file promised then), and
/// the job making it, whose progress is shown there meanwhile.
pub(crate) struct Outgoing {
    pub(crate) name: String,
    pub(crate) job: Option<i64>,
    /// The user's own file, where they keep it, or the library's itself of a
    /// VOD's video, where no second name of it could be made: offered as a
    /// copy only (`dragndrop_source::Item::only_copied`).
    pub(crate) own: bool,
}

/// The name clip `id`'s file goes by where it's handed out: an edit's (or a
/// snippet changed in the editor) its title, a clip the name its user gave
/// it, else its VOD's date, title and range (`clips::file_name`). With its
/// file's extension if it's made, else the one it will have, made in
/// `format`.
pub(crate) fn drag_name(db: &Db, format: vodscribe_core::settings::ClipFormat, id: i64) -> String {
    let named = || -> Result<Option<String>> {
        let Some(clip) = db.clip(id)? else { return Ok(None) };
        let own = clip.file_path.as_deref().filter(|_| clip.status == ClipStatus::Ready);
        let made = own.and_then(|p| Path::new(p).extension()).map(|e| e.to_string_lossy().into_owned());
        // (A listed edit of one piece is an edit all the same.)
        if is_cut(db, id)? != Some(true) {
            let pieces = db.edit_pieces(id)?;
            let audio_only = pieces.iter().all(|p| db.vod(p.vod_id).ok().flatten().is_some_and(|v| v.audio_only));
            let title = db.clip_title(id)?.unwrap_or_default();
            let ext = made.unwrap_or_else(|| clips::extension(audio_only, format).into());
            return Ok(Some(format!("{}.{ext}", clips::safe_name(&title))));
        }
        let Some(vod) = db.vod(clip.vod_id)? else { return Ok(None) };
        let words = db.words_between(clip.vod_id, clip.start, clip.end)?;
        let name = if clips::is_made_up(&clip.title, &words, clip.start) {
            let day = db.stream_day(&vod.info)?;
            clips::file_name(day.as_deref(), &vod.info.title, (clip.start, clip.end), vod.audio_only, format)
        } else {
            format!("{}.{}", clips::safe_name(&clip.title), clips::extension(vod.audio_only, format))
        };
        Ok(Some(match made {
            Some(ext) => format!("{}.{ext}", name.rsplit_once('.').map_or(&*name, |(stem, _)| stem)),
            None => name,
        }))
    };
    named().ok().flatten().unwrap_or_else(|| format!("Clip.{}", clips::extension(false, format)))
}

/// The name clip `id`'s file is shown by: `drag_name`, but the file from
/// before a change goes by what it holds (`Db::made_before`). By the clip's
/// new range it would be taken for what it isn't, and have that name when the
/// clip is made again.
fn shown_name(db: &Db, format: vodscribe_core::settings::ClipFormat, id: i64) -> String {
    let before = || -> Result<Option<String>> {
        Ok(match db.made_before(id)? {
            Some(Before::Title(title)) if !title.is_empty() => {
                Some(format!("{}.{}", clips::safe_name(&title), clips::extension(false, format)))
            }
            Some(Before::Range(vod_id, start, end)) => match db.vod(vod_id)? {
                Some(Vod { info, audio_only, .. }) => {
                    let day = db.stream_day(&info)?;
                    Some(clips::file_name(day.as_deref(), &info.title, (start, end), audio_only, format))
                }
                None => None,
            },
            _ => None,
        })
    };
    before().ok().flatten().unwrap_or_else(|| drag_name(db, format, id))
}

/// `name` (`drag_name`), ending as `file` itself does: a clip whose video is
/// gone keeps the file it had, whatever clips are made as since
/// (`edits::settled`).
pub(crate) fn as_file(name: &str, file: &Path) -> String {
    match (name.rsplit_once('.'), file.extension()) {
        (Some((stem, _)), Some(ext)) => format!("{stem}.{}", ext.to_string_lossy()),
        _ => name.to_string(),
    }
}

/// Whether `png` can be a drag's picture: a PNG of reasonable size, as it is
/// and decoded (one of 100 KB can be 30,000 pixels a side, gigabytes once the
/// system has it). The page's is 160 wide. Its size is in its first chunk.
pub(crate) fn fits_a_drag(png: &[u8]) -> bool {
    let side = |at: usize| png.get(at..at + 4).and_then(|b| Some(u32::from_be_bytes(b.try_into().ok()?)));
    png.len() < (2 << 20)
        && png.starts_with(b"\x89PNG\r\n\x1a\n")
        && png.get(12..16).is_some_and(|chunk| chunk == b"IHDR")
        && [16, 20].into_iter().all(|at| side(at).is_some_and(|side| side <= DRAG_SIDE))
}

/// The most pixels a drag's picture has a side (`fits_a_drag`).
const DRAG_SIDE: u32 = 1024;

/// Starts the system's drag of files, `file` saying where the `index`th is
/// (the app made it, or is making it, or it's the user's own; `names` says
/// what each goes by where it's dropped), showing `image` (a PNG) or the
/// app's icon. When it's over (once the files went where they were dropped,
/// or couldn't), `taken` runs if another app took them, then the page hears "drag-ended"
/// (`DragEnded`, with the page's `number` for the drag), so what it does next
/// (deleting a clip made only for the drag) knows; and "drag-let-go", with
/// that number, as it's let go on another app. `resolve` watches it for
/// DaVinci Resolve (resolve.rs). `dropped(true)` once it's
/// let go on another app, `dropped(false)` once it's over; `waited()` once
/// that app waits for a file still being made (it may be called again). False
/// if none began, the button up before it could (`ReleasedEarly`).
#[allow(clippy::too_many_arguments)]
pub(crate) async fn drag_file(
    window: crate::WebviewWindow,
    number: Option<u64>,
    names: Vec<Outgoing>,
    file: impl Fn(usize) -> Option<Made> + Send + Sync + 'static,
    image: Option<Vec<u8>>,
    resolve: crate::resolve::Watch,
    taken: impl Fn() + Send + Sync + 'static,
    dropped: impl Fn(bool) + Send + Sync + 'static,
    waited: impl Fn() + Send + Sync + 'static,
) -> CmdResult<bool> {
    let image = image.unwrap_or_else(|| DRAG_ICON.to_vec());
    let (tx, rx) = mpsc::channel();
    let on_main = window.clone();
    window
        .run_on_main_thread(move || {
            let started = start_drag(&on_main, number, names, file, image, resolve, taken, dropped, waited);
            let _ = tx.send(began(started));
        })
        .map_err(err)?;
    tauri::async_runtime::spawn_blocking(move || rx.recv()).await.map_err(err)?.map_err(err)?
}

/// Whether a drag out of the window began (`start_drag`'s result, as the
/// page hears it): refused because the button came up first, it didn't, which
/// is no error to show; refused otherwise, why.
fn began(started: Result<()>) -> CmdResult<bool> {
    match started {
        Ok(()) => Ok(true),
        Err(e) if e.is::<ReleasedEarly>() => Ok(false),
        Err(e) => Err(format!("{e:#}")),
    }
}

/// What the end of a drag out of the window comes to (`DragEnded`), from what
/// was seen of it: where it ended (`ending`), whether the files were given to
/// the app it was let go on as addresses (`given`), why one couldn't be made
/// (`failure`), whether they were all made as it ended (`made`), and the
/// receiving app's name (`receiver`). Why one failed is said once it's left
/// the window, not called off; why nothing landed, only if let go on another
/// app before they were made.
fn drag_outcome(
    ending: Ending,
    given: bool,
    failure: Option<String>,
    made: bool,
    receiver: Option<String>,
) -> DragEnded {
    let failing = failure.is_some();
    let failed = failure.filter(|why| why != CANCELED);
    match ending {
        Ending::CalledOff | Ending::Back => DragEnded::default(),
        Ending::Nowhere => DragEnded { failed, ..Default::default() },
        Ending::Elsewhere if given => DragEnded { delivered: true, ..Default::default() },
        Ending::Elsewhere if failing => DragEnded { failed, ..Default::default() },
        // It took nothing, though they were all there: its own business.
        Ending::Elsewhere if made => DragEnded::default(),
        Ending::Elsewhere => DragEnded { finished_only: true, receiver, ..Default::default() },
    }
}

/// The system's drag (`drag_source`) of files, each where `file` says,
/// made or being made, each offered as the system's receivers take a file
/// not made yet (`dragndrop_source`): a file manager waits for it, an app that
/// takes files already made gets them if they are. Once it's over, `taken`
/// runs if another app was given the app's own files (not copies written for
/// it), then the page hears "drag-ended" (`drag_outcome`); let go on an app
/// that took nothing because they weren't made yet, that it takes finished
/// files only, and its name where the system says. On Linux, `resolve`
/// refuses them to DaVinci Resolve as it asks, and the page hears that it
/// did (resolve.rs).
#[allow(clippy::too_many_arguments)]
fn start_drag(
    window: &crate::WebviewWindow,
    number: Option<u64>,
    names: Vec<Outgoing>,
    file: impl Fn(usize) -> Option<Made> + Send + Sync + 'static,
    image: Vec<u8>,
    resolve: crate::resolve::Watch,
    taken: impl Fn() + Send + Sync + 'static,
    dropped: impl Fn(bool) + Send + Sync + 'static,
    waited: impl Fn() + Send + Sync + 'static,
) -> Result<()> {
    use crate::drag_source::{self, Event, Failure};

    let file: Arc<dyn Fn(usize) -> Option<Made> + Send + Sync> = Arc::new(file);
    let waited: Arc<dyn Fn() + Send + Sync> = Arc::new(waited);
    let items = names
        .into_iter()
        .enumerate()
        .map(|(index, Outgoing { name, job, own })| {
            let (app, file, waited) = (window.app_handle().clone(), file.clone(), waited.clone());
            Box::new(DragFile { app, index, name, job, own, file, waited }) as Box<dyn drag_source::Item>
        })
        .collect();
    let told = window.app_handle().clone();
    let resolve = Arc::new(resolve);
    let watched = resolve.clone();
    let on = move |event| match event {
        // Let go on another app: listed with the jobs from now, until it's
        // over, which may be minutes on, as its files are made or that app
        // copies them. The page takes other drops from here.
        Event::LetGo => {
            dropped(true);
            crate::page::emit(&told, "drag-let-go", number);
        }
        // (Off the main thread: the library's lock.)
        Event::Ended(ended) => {
            let failure = ended.failure.map(|failure| match failure {
                Failure::Cancelled => CANCELED.to_string(),
                Failure::Failed(why) => why,
            });
            // Refused to Resolve: nothing else to say of it.
            let outcome = match watched.heard(ended.ending, ended.delivered) {
                Some(heard @ crate::resolve::ResolveDrop::Refused) => {
                    DragEnded { resolve: Some(heard), ..Default::default() }
                }
                heard => DragEnded {
                    resolve: heard,
                    ..drag_outcome(ended.ending, ended.delivered, failure, ended.made, ended.receiver)
                },
            };
            let outcome = DragEnded { drag: number, ..outcome };
            drag_source::trace(&format!("ended: {outcome:?}"));
            // Taken, then the page told, so a drag of its own coming back in
            // isn't taken for one to add. Copies written where it was dropped
            // are the other app's own: the app's files aren't handed out.
            if outcome.delivered && !ended.copied {
                taken();
                keep_note(&told);
            }
            dropped(false);
            // Through Tauri's own queue, not `page::emit`: brought back and
            // let go on the window, the web view's drop is in that queue
            // already, and the page must hear it first, while it still knows
            // where the drag would go. On Linux `page::emit` would overtake
            // it, and the drop would land nowhere. The drag is over, so
            // nothing holds that queue now.
            #[cfg(test)]
            crate::page::sent(&told, "drag-ended", &outcome);
            let _ = told.emit("drag-ended", outcome);
        }
    };
    #[cfg(target_os = "linux")]
    return drag_source::start(window, items, &image, resolve, on);
    #[cfg(not(target_os = "linux"))]
    {
        drop(resolve);
        drag_source::start(window, items, &image, on)
    }
}

/// A clip's (or an edit's, or a VOD's own) file in a drag out of the window,
/// the `index`th, where `file` says, as the drag asks after it.
struct DragFile {
    app: AppHandle,
    index: usize,
    name: String,
    /// The job making it, whose progress macOS shows where it's dropped.
    job: Option<i64>,
    own: bool,
    file: Arc<dyn Fn(usize) -> Option<Made> + Send + Sync>,
    /// Told when the receiver waits for the file still being made.
    waited: Arc<dyn Fn() + Send + Sync>,
}

impl crate::drag_source::Item for DragFile {
    fn name(&self) -> String {
        self.name.clone()
    }

    fn state(&self) -> crate::drag_source::State {
        use crate::drag_source::State;
        match (self.file)(self.index) {
            Some(Made::Ready(path)) => State::Ready(path),
            Some(Made::Making) => State::Making(self.job.and_then(|id| crate::job_list::progress_of(&self.app, id))),
            Some(Made::Failed(why)) => State::Failed(why),
            None => State::Failed("That clip is gone.".into()),
        }
    }

    fn file_type(&self) -> String {
        let ext = Path::new(&self.name).extension().and_then(|e| e.to_str()).unwrap_or_default();
        match ext.to_ascii_lowercase().as_str() {
            "mp4" => "public.mpeg-4",
            "m4a" => "public.mpeg-4-audio",
            "mov" => "com.apple.quicktime-movie",
            "wav" => "com.microsoft.waveform-audio",
            _ => "public.data",
        }
        .into()
    }

    fn only_copied(&self) -> bool {
        self.own
    }

    // (The receiver's cancel stops nothing here: the page forgets a clip
    // made only for the drag once it hears it went nowhere.)

    fn waited_for(&self) {
        (self.waited)();
    }
}

#[cfg(test)]
mod tests;
