use super::*;

use serde_json::{Value, json};
use vodscribe_core::testkit::{Gate, eventually};

use crate::testkit::{LetGo, Receiver, TestApp, at};

/// ffmpeg held halfway through each clip of VOD `vod` it cuts, at a gate of
/// its own: the test sees which clip is being made, then lets it go, and the
/// next is held in turn.
struct Held<'a> {
    app: &'a TestApp,
    vod: i64,
    gate: Gate,
}

impl<'a> Held<'a> {
    fn new(app: &'a TestApp, vod: i64) -> Self {
        let gate = Gate::new();
        app.ffmpeg.holds_at(0.5, &gate);
        Held { app, vod, gate }
    }

    /// Waits till a clip is held, and gives its id: the one clip of the VOD
    /// being made, as none other is.
    fn now(&self) -> i64 {
        self.gate.reached();
        let cutting: Vec<i64> =
            self.app.clips(self.vod).iter().filter(|c| c.status == ClipStatus::Cutting).map(|c| c.id).collect();
        assert_eq!(cutting.len(), 1, "one clip made at a time, but these are: {cutting:?}");
        cutting[0]
    }

    /// Lets the clip held be made; the next is held at a gate of its own.
    fn let_go(&mut self) {
        let next = Gate::new();
        self.app.ffmpeg.holds_at(0.5, &next);
        std::mem::replace(&mut self.gate, next).open();
    }

    /// The next `n` clips made, in the order they're made, each held, then
    /// let go.
    fn order(&mut self, n: usize) -> Vec<i64> {
        (0..n)
            .map(|_| {
                let id = self.now();
                self.let_go();
                id
            })
            .collect()
    }

    /// Lets everything be made from now, held no more.
    fn done(self) {
        self.app.ffmpeg.works();
        self.gate.open();
    }
}

/// A clip of VOD `vod_id` made only for a drag out of the window (not in its
/// clip bar), as the page asks for one (dragout.ts, `make(false)`).
fn add_drag_clip(app: &TestApp, vod_id: i64, from: &str, to: &str) -> Clip {
    app.run(crate::clips::add_clip(app.handle().clone(), vod_id, at(from), at(to), Some(false))).unwrap()
}

/// Clips of VOD `vod_id`, one for each range, asked for one after another.
fn add_clips<const N: usize>(app: &TestApp, vod_id: i64, ranges: [(&str, &str); N]) -> [i64; N] {
    ranges.map(|(from, to)| app.add_clip(vod_id, from, to).unwrap().id)
}

/// The list of jobs as the page first reads it (`list_jobs`): each job's
/// id, name and whether it's the one being made.
fn jobs(app: &TestApp) -> Vec<(i64, String, bool)> {
    let listed = app.invoke("list_jobs", json!({})).unwrap();
    let job = |j: &Value| (j["id"].as_i64().unwrap(), j["label"].as_str().unwrap().to_string(), j["running"] == true);
    listed.as_array().unwrap().iter().map(job).collect()
}

/// The ids in the list of jobs, in its order.
fn job_ids(app: &TestApp) -> Vec<i64> {
    jobs(app).into_iter().map(|(id, _, _)| id).collect()
}

/// Cancel, on job `id` of `kind` ("clip", "edit") in the list of jobs.
fn cancel(app: &TestApp, kind: &str, id: i64) {
    app.invoke("cancel_job", json!({ "kind": kind, "id": id })).unwrap();
}

/// The status and error of clip `id` the editor was last told of ("edit").
fn told_editor(app: &TestApp, id: i64) -> Option<(Value, Value)> {
    app.heard("edit").into_iter().rfind(|e| e["id"] == id).map(|e| (e["status"].clone(), e["error"].clone()))
}

/// 0:50–0:55 of VOD `vod_id` added to clip `clip`'s end in the editor.
fn add_piece(app: &TestApp, clip: i64, vod_id: i64) {
    let piece = json!({ "editId": clip, "vodId": vod_id, "start": 50.0, "end": 55.0 });
    app.invoke("add_range_to_edit", piece).unwrap();
}

/// A new edit of `start`..`end` seconds of VOD `vod_id`, as the editor makes
/// one; its id.
fn add_edit(app: &TestApp, vod_id: i64, start: f64, end: f64) -> i64 {
    let id = app.invoke("create_edit", json!({})).unwrap()["id"].as_i64().unwrap();
    let piece = json!({ "editId": id, "vodId": vod_id, "start": start, "end": end });
    app.invoke("add_range_to_edit", piece).unwrap();
    id
}

/// Clips asked for one after another are made one at a time, each once the
/// one before is done, in the order they were asked for (app `clips.rs`'s
/// module doc: "the queue that cuts their files, one at a time";
/// tests/e2e/scenarios/jobs.mjs: "three clips of all of a long file asked for
/// at once, one made at a time").
#[test]
fn clips_are_made_one_at_a_time_in_the_order_asked() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let mut held = Held::new(&app, vod.id);
    let asked = add_clips(&app, vod.id, [("0:10", "0:20"), ("0:30", "0:40"), ("0:05", "0:08")]);
    assert_eq!(held.order(3), asked);
    held.done();
    for id in asked {
        assert_eq!(app.made(id).status, ClipStatus::Ready);
    }
}

/// A clip made only to be dragged out of the window is made next, ahead of
/// the clip bar's clips waiting (app `clips.rs` `queue_made`: "made only
/// to be dragged out of the window, first, ahead of those waiting"; 0.7.1:
/// "Clips start as you pick them up.": "first in line").
#[test]
fn a_clip_made_for_a_drag_out_is_made_next_ahead_of_those_waiting() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let mut held = Held::new(&app, vod.id);
    let making = app.add_clip(vod.id, "0:01", "0:02").unwrap().id;
    held.now();
    let [a, b] = add_clips(&app, vod.id, [("0:03", "0:04"), ("0:05", "0:06")]);
    let dragged = add_drag_clip(&app, vod.id, "0:10", "0:20").id;
    assert_eq!(held.order(4), [making, dragged, a, b]);
    held.done();
}

/// Several clips made for one drag out of the window go first, in their
/// order (app `clips.rs` `queue_made`: "first, ahead of those waiting,
/// in their order, since the drag waits for their files"). At the queue
/// itself: at the commands, a drag's clips are put in their order by
/// `drag_clip`, which waits for the kit's drag.
#[test]
fn several_clips_for_one_drag_are_made_in_their_order() {
    let cutter = Cutter::new();
    let (began, order) = mpsc::channel();
    let (go, wait) = mpsc::channel::<()>();
    let wait = Mutex::new(wait);
    cutter
        .jobs
        .run("cutter-test", move |id, _| {
            began.send(id).unwrap();
            if id == 1 {
                wait.lock().unwrap().recv().unwrap();
            }
        })
        .unwrap();
    // The library each keeps its place in (`Db::keep_place`).
    let db = Db::open(std::path::Path::new(":memory:")).unwrap();
    cutter.queue_made(&db, &[1], true);
    assert_eq!(order.recv_timeout(Duration::from_secs(5)), Ok(1));
    // While 1 is being made: two for the clip bar, then two for a drag.
    cutter.queue_made(&db, &[2, 3], true);
    cutter.queue_made(&db, &[8, 9], false);
    go.send(()).unwrap();
    let next: Vec<_> = (0..4).map(|_| order.recv_timeout(Duration::from_secs(5)).unwrap()).collect();
    assert_eq!(next, [8, 9, 2, 3], "the drag's in the order picked, then the rest as they were");
}

/// A drag's clip put first doesn't stop the clip being made: that one is
/// made to its end, and the drag's after it (app `clips.rs` `queue_made`:
/// "the one being made goes on: one encode at a time").
#[test]
fn the_clip_being_made_goes_on_while_a_drag_s_clips_are_put_first() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let mut held = Held::new(&app, vod.id);
    let making = app.add_clip(vod.id, "0:10", "0:20").unwrap().id;
    held.now();
    let waiting = app.add_clip(vod.id, "0:30", "0:40").unwrap().id;
    let dragged = add_drag_clip(&app, vod.id, "0:01", "0:05").id;
    assert_eq!(held.order(3), [making, dragged, waiting]);
    held.done();
    let made = app.made(making);
    assert!((app.clip_media(&made).duration - 10.0).abs() < 0.001, "made whole");
}

/// Waiting clips dragged into another order in the list of jobs are made in
/// that order (app `clips.rs` `Cutter::reorder`; 0.7.1: "Waiting clips and edits
/// can be reordered.": "to have it made sooner or later"; jobs.mjs: "the
/// queue takes that order: it's the one made next").
#[test]
fn waiting_clips_take_the_order_dragged_in_the_list_of_jobs() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let mut held = Held::new(&app, vod.id);
    let making = app.add_clip(vod.id, "0:01", "0:02").unwrap().id;
    held.now();
    let [a, b, c] = add_clips(&app, vod.id, [("0:03", "0:04"), ("0:05", "0:06"), ("0:07", "0:08")]);
    app.invoke("reorder_jobs", json!({ "ids": [c, a, b] })).unwrap();
    assert_eq!(held.order(4), [making, c, a, b]);
    held.done();
}

/// A reorder names the clips waiting as the page last listed them: the one
/// being made stays the one being made, and one put in the queue since (a
/// drag's, put first) keeps its place (apps/desktop/src-tauri/src/jobs.rs
/// `reorder`: "the others (added since the order was read) keep theirs. The
/// one running is begun, and stays").
#[test]
fn a_reorder_leaves_the_one_being_made_and_those_added_since_in_place() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let mut held = Held::new(&app, vod.id);
    let making = app.add_clip(vod.id, "0:01", "0:02").unwrap().id;
    held.now();
    let [a, b, c] = add_clips(&app, vod.id, [("0:03", "0:04"), ("0:05", "0:06"), ("0:07", "0:08")]);
    // The page reads the list; a drag's clip is put first before the order
    // it sends comes in.
    let read: Vec<i64> = jobs(&app).into_iter().filter(|(_, _, running)| !running).map(|(id, _, _)| id).collect();
    assert_eq!(read, [a, b, c]);
    let dragged = add_drag_clip(&app, vod.id, "0:10", "0:20").id;
    app.invoke("reorder_jobs", json!({ "ids": [c, b, a] })).unwrap();
    assert_eq!(held.order(5), [making, dragged, c, b, a]);
    held.done();
}

/// The list of jobs shows the clip being made and those waiting, each by its
/// name (0.7.1: "A list shows what's being made.": "the clips and edits
/// being made … with each one's name"; jobs.mjs: "show there with their
/// names, the first being made, the other two waiting").
#[test]
fn the_list_of_jobs_shows_the_clip_being_made_and_those_waiting_by_name() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    app.says(vod.id, 11.0, "The Eagle has landed");
    app.says(vod.id, 31.0, "One small step");
    let held = Held::new(&app, vod.id);
    let landed = app.add_clip(vod.id, "0:10", "0:20").unwrap().id;
    held.now();
    let [step, quiet] = add_clips(&app, vod.id, [("0:30", "0:40"), ("0:50", "0:55")]);
    assert_eq!(
        jobs(&app),
        [
            (landed, "The Eagle has landed".into(), true),
            (step, "One small step".into(), false),
            (quiet, "Clip at 0:50".into(), false),
        ]
    );
    held.done();
}

/// A waiting clip canceled from the list of jobs says it was canceled at
/// once, while the one before it is still being made, and leaves the list
/// (app `clips.rs` `cancel_job`: "A clip then shows it was canceled … at
/// once if it was waiting"; 0.7.1: "A canceled clip or edit says so.";
/// jobs.mjs: "the fourth's Cancel takes it out").
#[test]
fn a_waiting_clip_canceled_says_canceled_at_once() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let held = Held::new(&app, vod.id);
    let making = app.add_clip(vod.id, "0:10", "0:20").unwrap().id;
    held.now();
    let waiting = app.add_clip(vod.id, "0:30", "0:40").unwrap().id;
    cancel(&app, "clip", waiting);
    let clip = app.clip(waiting).unwrap();
    assert_eq!((clip.status, clip.error.as_deref()), (ClipStatus::Error, Some(CANCELED)));
    let said = app.heard("clip").into_iter().rfind(|c| c["id"] == waiting);
    assert_eq!(said.map(|c| c["error"].clone()), Some(json!(CANCELED)), "the clip bar told");
    assert_eq!(job_ids(&app), [making]);
    assert_eq!(held.now(), making, "the one before still being made");
    held.done();
}

/// A clip canceled while it's being made says so on the clip bar and has no
/// file (app `clips.rs` `cancel_job`: "once its job has ended if it was
/// running"; CHANGELOG.md, 0.7.1: "A canceled clip or edit says so.").
#[test]
fn a_clip_canceled_while_it_is_made_says_so() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let halfway = Gate::new();
    app.ffmpeg.holds_at(0.5, &halfway);
    let clip = app.add_clip(vod.id, "0:10", "0:20").unwrap();
    halfway.reached();
    cancel(&app, "clip", clip.id);
    halfway.open();
    let clip = app.made(clip.id);
    assert_eq!((clip.status, clip.error.as_deref()), (ClipStatus::Error, Some(CANCELED)));
    assert_eq!(clip.file_path, None);
}

/// A clip canceled while it's made again, then deleted and the delete
/// undone before its stopped cut has ended, is the clip brought back, not
/// the one canceled: it's made, and never shows it was canceled (the cancel
/// was of the clip that went; `cancel_job`: "A clip then shows it was
/// canceled … once its job has ended if it was running"). It comes back
/// under its id, which the cancel names.
#[test]
fn a_clip_canceled_deleted_and_undone_as_its_cut_stops_is_made_and_never_shows_canceled() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let clip = app.make_clip(vod.id, "0:10", "0:20");
    let (halfway, stopped) = (Gate::new(), Gate::new());
    app.ffmpeg.holds_at(0.5, &halfway);
    app.invoke("set_clip_range", json!({ "id": clip.id, "start": at("0:10"), "end": at("0:25") })).unwrap();
    halfway.reached();
    app.holds_cut_ends(&stopped);
    // The stopped cut ends at ffmpeg's next word of its progress: after the
    // undo, or before the delete if one was still unread. Held at its end till
    // the undo either way: ended sooner, the clip deleted did show it.
    cancel(&app, "clip", clip.id);
    app.invoke("delete_clip", json!({ "id": clip.id })).unwrap();
    app.invoke("undo", json!({ "view": { "kind": "vod", "id": vod.id } })).unwrap();
    halfway.open();
    stopped.open();
    let made = app.made(clip.id);
    assert_eq!((made.status, made.error.as_deref()), (ClipStatus::Ready, None));
    let canceled = app.heard("clip").into_iter().filter(|c| c["id"] == clip.id && c["error"] == CANCELED).count();
    assert_eq!(canceled, 0, "the clip brought back shown canceled");
}

/// Stop on a clip open in the editor ends it as Cancel in the list of jobs
/// does, never left as being made with no job to make it: it says it was
/// canceled, cut or rendered, begun or waiting its turn, and clipping that
/// stretch again makes it (EditView.svelte's Stop, shown for any clip being
/// made; app `clips.rs` `settle_canceled`: "a clip (a snippet) failed,
/// "Canceled", so it isn't made again at the next start and Clip again makes
/// it"). The editor open on it is told so too (its store hears "edit" alone,
/// edits.svelte.ts `start`), and stops saying "Rendering…".
#[test]
fn stop_on_a_clip_being_made_says_it_was_canceled_and_it_can_be_made_again() {
    let mut wrong = Vec::new();
    for (how, pieces, waits) in [("cut", 1, false), ("rendered", 2, false), ("waiting", 1, true), ("waiting", 2, true)]
    {
        let app = TestApp::new();
        let vod = app.add_video_file("Day 3.mp4", 60.0);
        let clip = app.make_clip(vod.id, "0:10", "0:20").id;
        let halfway = Gate::new();
        app.ffmpeg.holds_at(0.5, &halfway);
        if waits {
            app.add_clip(vod.id, "0:30", "0:40").unwrap();
            halfway.reached();
        }
        if pieces == 2 {
            add_piece(&app, clip, vod.id);
        } else {
            app.invoke("set_clip_range", json!({ "id": clip, "start": 10.0, "end": 25.0 })).unwrap();
        }
        if !waits {
            halfway.reached();
        }
        app.invoke("stop_render", json!({ "id": clip })).unwrap();
        app.ffmpeg.works();
        halfway.open();
        // All that's queued done, and its end with it.
        app.make_clip(vod.id, "0:45", "0:48");
        let stopped = app.clip(clip).unwrap();
        if (stopped.status, stopped.error.as_deref()) != (ClipStatus::Error, Some(CANCELED)) {
            wrong.push(format!("{how}, pieces {pieces}: {:?}, with jobs {:?}", stopped.status, job_ids(&app)));
            continue;
        }
        let told = told_editor(&app, clip);
        if told != Some((json!("error"), json!(CANCELED))) {
            wrong.push(format!("{how}, pieces {pieces}: the editor last told {told:?}"));
        }
        let range = json!({ "id": clip, "start": stopped.start, "end": stopped.end });
        app.invoke("set_clip_range", range).unwrap();
        assert_eq!(app.made(clip).status, ClipStatus::Ready, "{how}: not made again");
    }
    assert_eq!(wrong, Vec::<String>::new());
}

/// The editor open on a clip while it's cut is told how that ends, made,
/// failed or refused before it began, a video's or a sound's, so it stops
/// saying "Rendering…" (its store hears "edit" alone, edits.svelte.ts
/// `start`; edits.rs `emit`: "of a snippet open in the editor, for its clip
/// bar too").
#[test]
fn the_editor_open_on_a_clip_being_cut_is_told_how_that_ends() {
    let mut wrong = Vec::new();
    for how in ["made", "made as sound", "failed", "refused"] {
        let app = TestApp::new();
        let vod = match how {
            "made as sound" => app.add_file("Talk.m4a", &vodscribe_core::testkit::Media::sound(60.0)),
            _ => app.add_video_file("Day 3.mp4", 60.0),
        };
        match how {
            "failed" => app.ffmpeg.fails_at(0.5, "the source broke off"),
            "refused" => app.ffmpeg.lacks("libx264"),
            _ => (),
        }
        let clip = app.add_clip(vod.id, "0:10", "0:20").unwrap().id;
        // One after it, so all the first one's make sends has been sent.
        app.make_clip(vod.id, "0:30", "0:40");
        let ended = app.clip(clip).unwrap();
        let expected = if how.starts_with("made") { ClipStatus::Ready } else { ClipStatus::Error };
        assert_eq!(ended.status, expected, "{how}");
        let told = told_editor(&app, clip);
        if told != Some((json!(ended.status), json!(ended.error))) {
            wrong.push(format!("{how}: {:?}, the editor last told {told:?}", ended.status));
        }
    }
    assert_eq!(wrong, Vec::<String>::new());
}

/// A clip changed in the editor just as its file is made, and canceled before
/// that's recorded, isn't made again: it says it was canceled, however it was
/// made, cut or rendered (app `clips.rs` `cancel_job`: "A clip then shows it
/// was canceled … once its job has ended if it was running"). The end of that
/// make doesn't queue what Cancel took out of the queue.
#[test]
fn a_clip_changed_as_its_file_is_made_then_canceled_is_not_made_again() {
    for how in ["cut", "rendered"] {
        let app = TestApp::new();
        let vod = app.add_video_file("Day 3.mp4", 60.0);
        let ended = Gate::new();
        app.holds_cut_ends(&ended);
        let clip = app.add_clip(vod.id, "0:10", "0:20").unwrap().id;
        // Cut before the piece is added: with it there already, it would be
        // rendered at once, and only once.
        ended.reached();
        add_piece(&app, clip, vod.id);
        if how == "rendered" {
            // The cut's end let go, the render's held in turn.
            let next = Gate::new();
            app.holds_cut_ends(&next);
            ended.open();
            next.reached();
            add_piece(&app, clip, vod.id);
            cancel(&app, "clip", clip);
            next.open();
        } else {
            cancel(&app, "clip", clip);
            ended.open();
        }
        let after = app.made(clip);
        assert_eq!((after.status, after.error.as_deref()), (ClipStatus::Error, Some(CANCELED)), "{how}");
        assert_eq!(job_ids(&app), [0_i64; 0], "{how}");
    }
}

/// A clip changed just as its make fails, cut or refused before it's begun,
/// waits for its remake rather than showing that failure, and a quit doesn't
/// forget that remake (app `clips.rs` `cut`: "asked for again since: it's
/// waiting for that make").
#[test]
fn a_clip_changed_as_its_cut_fails_waits_for_its_remake() {
    for how in ["cut", "refused"] {
        let app = TestApp::new();
        let vod = app.add_video_file("Day 3.mp4", 60.0);
        let failing = Gate::new();
        if how == "cut" {
            app.holds_cut_ends(&failing);
            app.ffmpeg.fails_at(0.5, "the source broke off");
        } else {
            app.ffmpeg.lacks("libx264");
            app.ffmpeg.holds_list(&failing);
            app.ffmpeg.updated();
        }
        let clip = app.add_clip(vod.id, "0:10", "0:20").unwrap().id;
        failing.reached();
        let behind = Gate::new();
        app.ffmpeg.works();
        app.ffmpeg.holds_at(0.5, &behind);
        let sound = app.add_file("Talk.m4a", &vodscribe_core::testkit::Media::sound(60.0));
        let other = app.add_clip(sound.id, "0:30", "0:40").unwrap().id;
        add_piece(&app, clip, vod.id);
        failing.open();
        behind.reached();
        assert_eq!(app.state().clips.listed(), (Some(other), vec![clip]), "{how}");
        assert_eq!(app.clip(clip).unwrap().status, ClipStatus::Waiting, "{how}: shown as failed");
        let next = TestApp::on(app.kill());
        assert_eq!(next.made(clip).status, ClipStatus::Ready, "{how}: forgotten by the quit");
    }
}

/// A canceled clip is made once it's asked for again at its own range, as
/// Clip on its stretch does (app `clips.rs` `settle_canceled`: "so it isn't
/// made again at the next start and Clip again makes it"; 0.7.1: "A canceled
/// clip or edit says so.": "clip that stretch again to make it";
/// clips.svelte.ts `move`: `setClipRange` at its own range).
#[test]
fn a_canceled_clip_moved_to_its_own_range_is_made_again() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let held = Held::new(&app, vod.id);
    let making = app.add_clip(vod.id, "0:10", "0:20").unwrap().id;
    held.now();
    let canceled = app.add_clip(vod.id, "0:30", "0:40").unwrap();
    cancel(&app, "clip", canceled.id);
    held.done();
    app.made(making);
    assert_eq!(app.clip(canceled.id).unwrap().status, ClipStatus::Error, "not made meanwhile");
    let range = json!({ "id": canceled.id, "start": canceled.start, "end": canceled.end });
    app.invoke("set_clip_range", range).unwrap();
    let clip = app.made(canceled.id);
    assert_eq!((clip.status, clip.error.as_deref()), (ClipStatus::Ready, None));
    assert!((app.clip_media(&clip).duration - 10.0).abs() < 0.001);
}

/// An edit canceled from the list of jobs is left not rendered: one being
/// rendered once its render has stopped, one waiting at once (app `clips.rs`
/// `settle_canceled`: "a listed edit as before it was asked for, not rendered
/// (as Stop render leaves it)"; 0.7.1: "A canceled clip or edit says so.": "a
/// canceled edit is left not rendered").
#[test]
fn a_canceled_edit_is_left_not_rendered() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let (rendering, waiting) = (add_edit(&app, vod.id, 10.0, 15.0), add_edit(&app, vod.id, 20.0, 25.0));
    let halfway = Gate::new();
    app.ffmpeg.holds_at(0.5, &halfway);
    app.invoke("render_edit_now", json!({ "id": rendering })).unwrap();
    halfway.reached();
    app.invoke("render_edit_now", json!({ "id": waiting })).unwrap();
    cancel(&app, "edit", waiting);
    cancel(&app, "edit", rendering);
    app.ffmpeg.works();
    halfway.open();
    // Asked for after both: once it's made, the queue is past them.
    app.make_clip(vod.id, "0:50", "0:55");
    let edits = app.invoke("list_edits", json!({})).unwrap();
    let rendered = |id: i64| {
        let edit = edits.as_array().unwrap().iter().find(|e| e["id"] == id).unwrap();
        (edit["status"].clone(), edit["file_path"].clone())
    };
    assert_eq!(rendered(rendering), (json!("waiting"), Value::Null), "the one being rendered");
    assert_eq!(rendered(waiting), (json!("waiting"), Value::Null), "the one waiting");
}

/// Removing a VOD stops the clip of it being made and makes none of its
/// others, which leave no file behind; another VOD's clip waiting is still
/// made (app `clips.rs` `stop_vod`: "Stops the cut of a clip of VOD
/// `vod_id`, if one's being cut, and cuts none of its others"; 0.4.1 Fixes:
/// "Removing a VOD while its clips waited to be made could still download
/// them, leaving their files behind.").
#[test]
fn removing_a_vod_stops_its_clip_being_made_and_makes_none_of_its_others() {
    let app = TestApp::new();
    let removed = app.add_video_file("Day 3.mp4", 60.0);
    let kept = app.add_video_file("Day 4.mp4", 60.0);
    let halfway = Gate::new();
    app.ffmpeg.holds_at(0.5, &halfway);
    app.add_clip(removed.id, "0:10", "0:20").unwrap();
    halfway.reached();
    add_clips(&app, removed.id, [("0:30", "0:40"), ("0:45", "0:50")]);
    let other = app.add_clip(kept.id, "0:01", "0:05").unwrap().id;
    app.invoke("delete_vod", json!({ "id": removed.id })).unwrap();
    app.ffmpeg.works();
    halfway.open();
    let other = app.made(other);
    assert_eq!(other.status, ClipStatus::Ready);
    assert!(app.clips(removed.id).is_empty(), "its clips gone");
    let files: Vec<PathBuf> = std::fs::read_dir(app.paths().clips()).unwrap().map(|e| e.unwrap().path()).collect();
    assert_eq!(files, [PathBuf::from(other.file_path.unwrap())], "only the other VOD's clip has a file");
}

/// A clip on an edit's clip bar, being made as the VOD it's cut from is
/// removed, is still made: it isn't the VOD's own bar's (app `clips.rs`
/// `on_bar_of`: "edits keep their pieces of it, and their clip bars' clips
/// too"; 0.7.0 Fixes: "Clips finish when their VOD is removed.").
#[test]
fn a_clip_of_an_edit_s_bar_is_still_made_when_its_vod_is_removed() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let edit = add_edit(&app, vod.id, 0.0, 30.0);
    let halfway = Gate::new();
    app.ffmpeg.holds_at(0.5, &halfway);
    let clip = app.run(crate::clips::add_edit_clip(app.handle().clone(), edit, 5.0, 15.0, None)).unwrap();
    halfway.reached();
    app.invoke("delete_vod", json!({ "id": vod.id })).unwrap();
    halfway.open();
    let clip = app.made(clip.id);
    assert_eq!((clip.status, clip.error.as_deref()), (ClipStatus::Ready, None));
    assert!((app.clip_media(&clip).duration - 10.0).abs() < 0.001);
}

/// So is one whose turn comes while its VOD is being taken out of the list:
/// the VOD's own clips are passed over then, not those of an edit's bar (app
/// `clips.rs` `cut`: "isn't on the clip bar of one being removed"). It stayed
/// waiting till the next start.
#[test]
fn a_clip_of_an_edit_s_bar_whose_turn_comes_as_its_vod_is_removed_is_made() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let edit = add_edit(&app, vod.id, 0.0, 30.0);
    let (halfway, removes) = (Gate::new(), Gate::new());
    app.ffmpeg.holds_at(0.5, &halfway);
    app.add_clip(vod.id, "0:30", "0:40").unwrap();
    halfway.reached();
    let clip = app.run(crate::clips::add_edit_clip(app.handle().clone(), edit, 5.0, 15.0, None)).unwrap().id;
    app.ffmpeg.works();
    app.holds_removals(&removes);
    let handle = app.handle().clone();
    let removing = std::thread::spawn(move || {
        let state = handle.state::<AppState>();
        tauri::async_runtime::block_on(crate::vods::delete_vod(handle.clone(), state, vod.id, None, None))
    });
    removes.reached();
    // The VOD's own clip stopped, the edit's has its turn.
    halfway.open();
    eventually("its turn over", || app.state().clips.listed() == (None, Vec::new()));
    removes.open();
    assert_eq!(removing.join().unwrap(), Ok(None));
    let clip = app.made(clip);
    assert_eq!((clip.status, clip.error.as_deref()), (ClipStatus::Ready, None));
}

/// A clip being made as the app ended, which can't be begun at the next start
/// (the ffmpeg there can't make it), says why, and C makes it once it can be
/// (app `clips.rs` `fail`: "or being made if the app ended while it was"). It
/// showed as being made at every start, with nothing making it.
#[test]
fn a_clip_being_made_as_the_app_ended_says_why_it_cannot_be_made_again() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0).id;
    let halfway = Gate::new();
    app.ffmpeg.holds_at(0.5, &halfway);
    let clip = app.add_clip(vod, "0:10", "0:20").unwrap().id;
    halfway.reached();
    let next = TestApp::on_with(app.kill(), |fakes| fakes.ffmpeg.lacks("libx264"));
    let left = next.made(clip);
    let says = "VODscribe's ffmpeg can't make MP4 H.264. Pick another format in Settings › Encoding.";
    assert_eq!((left.status, left.error.as_deref()), (ClipStatus::Error, Some(says)));
    next.ffmpeg.works();
    next.ffmpeg.updated();
    let again = next.make_clip(vod, "0:10", "0:20");
    assert_eq!((again.id, again.status), (clip, ClipStatus::Ready));
}

/// Asked for in another format while the job that made it in the one before is
/// ending (its picture still being made), a clip's stretch dragged is made so,
/// by a turn after that job's (app `clips.rs` `Cutter::queue_first`: "After its
/// job running, if it is"). It waited, and the drag with it, till a restart.
#[test]
fn a_clip_dragged_in_another_format_as_its_making_ends_is_made_in_it() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let picture = Gate::new();
    app.ffmpeg.holds_stills(&picture);
    let clip = app.add_clip(vod.id, "0:10", "0:20").unwrap().id;
    picture.reached();
    assert_eq!(app.clip(clip).unwrap().status, ClipStatus::Ready, "its file recorded before its picture is made");
    app.ffmpeg.works();
    app.invoke("set_settings", json!({ "settings": { "clip_codec": "prores", "clip_format": "mov" } })).unwrap();
    assert_eq!(add_drag_clip(&app, vod.id, "0:10", "0:20").id, clip);
    picture.open();
    let made = app.made(clip);
    assert_eq!((made.status, made.error.as_deref()), (ClipStatus::Ready, None));
    assert!(made.file_path.as_deref().is_some_and(|f| f.ends_with(".mov")), "left as {:?}", made.file_path);
}

/// Clip (or edit) `id` left at `status` with no job that has it, as something
/// that went wrong could leave it.
fn left_at(app: &TestApp, id: i64, status: ClipStatus) {
    app.db().set_edit_render(id, status, None, None, None).unwrap();
}

/// However a clip came to wait, or to show as being made, with no job that has
/// it, asking for it has it made: C on its stretch, on a VOD's bar or an
/// edit's (app `clips.rs` `Cutter::queue_given`), or a drag of its pill out of
/// the window (`drag_clip`: "One no job has too, which it would wait for in
/// vain"). Nothing did before the next start.
#[test]
fn a_clip_no_job_has_is_made_once_it_is_asked_for() {
    for status in [ClipStatus::Waiting, ClipStatus::Cutting] {
        let app = TestApp::new();
        let vod = app.add_video_file("Day 3.mp4", 60.0);
        let clip = app.make_clip(vod.id, "0:10", "0:20").id;
        left_at(&app, clip, status);
        app.add_clip(vod.id, "0:10", "0:20").unwrap();
        assert_eq!(app.made(clip).status, ClipStatus::Ready, "C, {status:?}");

        let edit = add_edit(&app, vod.id, 0.0, 30.0);
        let on_bar = || app.run(crate::clips::add_edit_clip(app.handle().clone(), edit, 5.0, 15.0, None)).unwrap().id;
        let of_edit = on_bar();
        app.made(of_edit);
        left_at(&app, of_edit, status);
        assert_eq!(on_bar(), of_edit);
        assert_eq!(app.made(of_edit).status, ClipStatus::Ready, "C on an edit's bar, {status:?}");

        left_at(&app, clip, status);
        app.drag_out(&[clip]).unwrap();
        app.drags().last().let_go(LetGo::On(Receiver::taking_copies("Finder")));
        assert_eq!(app.drag_ended()["delivered"], true, "a drag, {status:?}");
    }
}

/// Stop on a clip or an edit that shows as being made with no job that has it
/// ends that: a clip says it was canceled, and an edit is as it was before
/// (app `clips.rs` `Cutter::cancel_job`: "at once if it was waiting, or if no
/// job had it though it showed as being made"). It did nothing, and an edit
/// offers no Render meanwhile (EditView.svelte).
#[test]
fn stop_ends_what_shows_as_being_made_with_no_job_that_has_it() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let clip = app.make_clip(vod.id, "0:10", "0:20").id;
    let edit = add_edit(&app, vod.id, 0.0, 30.0);
    app.invoke("render_edit_now", json!({ "id": edit })).unwrap();
    assert_eq!(app.made(edit).status, ClipStatus::Ready);
    for id in [clip, edit] {
        left_at(&app, id, ClipStatus::Cutting);
        app.invoke("stop_render", json!({ "id": id })).unwrap();
    }
    let now = |id| app.clip(id).map(|c| (c.status, c.error)).unwrap();
    assert_eq!(now(clip), (ClipStatus::Error, Some(CANCELED.into())));
    assert_eq!(now(edit), (ClipStatus::Ready, None));
}

/// A clip or an edit whose file is made but can't be recorded (the disk full,
/// say) says so, cut or rendered, and can be asked for again (app `clips.rs`
/// `fail`: "or as the library refused what was made"). It showed as being
/// made, with nothing making it.
#[test]
fn a_clip_whose_file_the_library_refuses_says_so_and_can_be_made_again() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let two = app.make_clip(vod.id, "0:30", "0:40").id;
    add_piece(&app, two, vod.id);
    app.made(two);
    let edit = add_edit(&app, vod.id, 0.0, 30.0);
    let beside = vodscribe_core::testkit::library::beside(&app.paths().db());
    let refuses = "CREATE TRIGGER refused BEFORE UPDATE ON renders WHEN new.status = 'ready'
                   BEGIN SELECT RAISE(ABORT, 'the disk is full'); END";
    beside.execute_batch(refuses).unwrap();
    let cut = app.add_clip(vod.id, "0:10", "0:20").unwrap().id;
    app.invoke("set_clip_range", json!({ "id": two, "start": 30.0, "end": 35.0 })).unwrap();
    app.invoke("render_edit_now", json!({ "id": edit })).unwrap();
    for (what, id) in [("cut", cut), ("rendered", two), ("an edit", edit)] {
        let failed = app.made(id);
        assert_eq!(failed.status, ClipStatus::Error, "{what}");
        assert!(failed.error.as_deref().is_some_and(|e| e.contains("the disk is full")), "{what}: {:?}", failed.error);
    }
    beside.execute_batch("DROP TRIGGER refused").unwrap();
    assert_eq!(app.make_clip(vod.id, "0:10", "0:20").status, ClipStatus::Ready);
    app.invoke("render_edit_now", json!({ "id": edit })).unwrap();
    assert_eq!(app.made(edit).status, ClipStatus::Ready);
}

/// A clip moved while it waits is made once, at its new range, and then
/// leaves the list of jobs, which shows what's being made and what waits
/// (0.7.1: "A list shows what's being made.": "the clips and edits being
/// made"; jobs.mjs: "show there with their names, the first being made,
/// the other two waiting"). `set_clip_range` (app `clips.rs`) once queued it
/// again with `queue`, not `queue_once`.
#[test]
fn a_clip_moved_while_it_waits_leaves_the_list_of_jobs_once_it_is_made() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let mut held = Held::new(&app, vod.id);
    let making = app.add_clip(vod.id, "0:01", "0:02").unwrap().id;
    held.now();
    let [moved, after] = add_clips(&app, vod.id, [("0:10", "0:20"), ("0:30", "0:40")]);
    app.invoke("set_clip_range", json!({ "id": moved, "start": 10, "end": 15 })).unwrap();
    assert_eq!(held.order(2), [making, moved]);
    assert_eq!(held.now(), after);
    assert_eq!(job_ids(&app), [after], "the clip moved is made, and listed no more");
    held.done();
    let made = app.made(moved);
    assert!((app.clip_media(&made).duration - 5.0).abs() < 0.001, "made at its new range");
}

/// A clip made only for a drag out of the window shows in the list of jobs
/// only once it's let go on another app, till that drag is over
/// (apps/desktop/src-tauri/src/job_list.rs `describe`: "a clip made
/// only for a drag out of the window that's still in the window's drag …
/// is seen only once it's been let go there"; 0.7.1: "Dropped clips show in
/// the jobs list."). It's held while it's made.
#[test]
fn a_clip_only_dragged_out_is_listed_only_once_let_go_on_another_app() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let halfway = Gate::new();
    app.ffmpeg.holds_at(0.5, &halfway);
    let dragged = add_drag_clip(&app, vod.id, "0:01", "0:02").id;
    halfway.reached();
    let pill = app.add_clip(vod.id, "0:03", "0:04").unwrap().id;
    app.drag_out(&[dragged]).unwrap();
    assert_eq!(job_ids(&app), [pill], "listed while in the window's drag");
    // Let go on an app that takes only files already made: that drag is over at once.
    app.drags().last().let_go(LetGo::On(Receiver::finished_only("Photos")));
    app.drag_ended();
    assert_eq!(job_ids(&app), [pill], "listed once the drag was over");
    // Let go on one that waits for it.
    app.drag_out(&[dragged]).unwrap();
    app.drags().last().let_go(LetGo::On(Receiver::taking_copies("Finder")));
    eventually("listed once let go there", || job_ids(&app) == [dragged, pill]);
    halfway.open();
    assert_eq!(app.drag_ended()["delivered"], true);
}

/// The same clip dragged out again while the first drag still hands it over
/// (let go on a file manager that copies it as it's made) stays listed till
/// the last of them is over (app `clips.rs` `Cutter::out`: "the same clip
/// can be dragged out again while the first still hands it over"). It's
/// held while it's made.
#[test]
fn a_drag_clip_stays_listed_till_its_last_drag_out_is_over() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let halfway = Gate::new();
    app.ffmpeg.holds_at(0.5, &halfway);
    let dragged = add_drag_clip(&app, vod.id, "0:01", "0:02").id;
    halfway.reached();
    app.drag_out(&[dragged]).unwrap();
    app.drags().last().let_go(LetGo::On(Receiver::taking_copies("Finder")));
    eventually("listed once let go there", || job_ids(&app) == [dragged]);
    // Dragged out again, and let go on an app that takes only files already made: over at once.
    app.drag_out(&[dragged]).unwrap();
    app.drags().last().let_go(LetGo::On(Receiver::finished_only("Photos")));
    assert_eq!(app.drag_ended()["delivered"], false);
    assert_eq!(job_ids(&app), [dragged], "left out as the second drag ended, the first still handing it over");
    halfway.open();
    assert_eq!(app.drag_ended()["delivered"], true);
    assert_eq!(job_ids(&app), Vec::<i64>::new(), "made, and both drags over");
}

/// The part files in the clips' folder (`.<name>.part`, core clips.rs `cut`).
fn part_files(app: &TestApp) -> Vec<PathBuf> {
    let entries = std::fs::read_dir(app.paths().clips()).unwrap().map(|e| e.unwrap().path());
    entries.filter(|p| p.to_string_lossy().ends_with(".part")).collect()
}

/// A clip canceled while it's made leaves no part file (app `clips.rs`
/// `cancel_job`: "stopped if it's being made (its ffmpeg ended and its part
/// file deleted: `tools::encode`)"; jobs.mjs: "Cancel on the one being made
/// ends it: its part file goes").
#[test]
fn a_clip_canceled_while_it_is_made_leaves_no_part_file() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let halfway = Gate::new();
    app.ffmpeg.holds_at(0.5, &halfway);
    let clip = app.add_clip(vod.id, "0:10", "0:20").unwrap();
    halfway.reached();
    assert_eq!(part_files(&app).len(), 1, "no part file while it's made");
    cancel(&app, "clip", clip.id);
    halfway.open();
    assert_eq!(app.made(clip.id).error.as_deref(), Some(CANCELED));
    assert_eq!(part_files(&app), Vec::<PathBuf>::new());
}

/// A clip whose file is made just as it's canceled stays made: the cancel
/// finds it running and marks it, and as its job ends the mark finds it made
/// (app `clips.rs` `settle_canceled`: "What a clip or edit canceled from the
/// list of jobs shows, unless it was made meanwhile"; the comment in app
/// `clips.rs` `Cutter::run`: "a cancel as it ends either finds it running and
/// marks it, or doesn't").
#[test]
fn a_clip_made_just_as_it_is_canceled_stays_made() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let ended = Gate::new();
    app.holds_cut_ends(&ended);
    let clip = app.add_clip(vod.id, "0:10", "0:20").unwrap();
    ended.reached();
    cancel(&app, "clip", clip.id);
    ended.open();
    app.made(clip.id);
    // Asked for after it: once it's made, the queue is past the first's end.
    app.make_clip(vod.id, "0:30", "0:35");
    let clip = app.clip(clip.id).unwrap();
    assert_eq!((clip.status, clip.error.as_deref()), (ClipStatus::Ready, None));
    assert!((app.clip_media(&clip).duration - 10.0).abs() < 0.001);
    let said = app.heard("clip").into_iter().rfind(|c| c["id"] == clip.id);
    assert_eq!(said.map(|c| c["status"].clone()), Some(json!("ready")), "the clip bar told");
}

/// How far clip `id` was, each time the page was told (`clip-progress`).
fn progress_of(app: &TestApp, id: i64) -> Vec<f64> {
    let heard = app.heard("clip-progress").into_iter().filter(|p| p["id"] == id);
    heard.map(|p| p["progress"].as_f64().unwrap()).collect()
}

/// Whether `seen` is `wanted`, each to a millionth.
fn about(seen: &[f64], wanted: &[f64]) -> bool {
    seen.len() == wanted.len() && seen.iter().zip(wanted).all(|(s, w)| (s - w).abs() < 1e-6)
}

/// A clip's progress is sent at most every quarter second: none before a
/// quarter second has gone by since its cut began, and once one has, the
/// next only a quarter second after that (app `clips.rs` `PROGRESS_EVERY`:
/// "How often a cut's progress is sent."; 0.7.1: "A list shows what's being
/// made.": "how far the current one is"). ffmpeg says how far it is at each
/// quarter of the clip, and once more at its end; the clock moves only
/// while ffmpeg is held before the first.
#[test]
fn a_clip_s_progress_is_sent_at_most_every_quarter_second() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let made_while = |from: &str, to: &str, ms: u64| {
        let first = Gate::new();
        app.ffmpeg.holds_at(0.25, &first);
        let clip = app.add_clip(vod.id, from, to).unwrap();
        first.reached();
        app.clock().advance(Duration::from_millis(ms));
        first.open();
        app.made(clip.id);
        progress_of(&app, clip.id)
    };
    assert_eq!(made_while("0:10", "0:20", 0), [0.0; 0], "sent with no time gone by");
    assert_eq!(made_while("0:20", "0:30", 249), [0.0; 0], "sent before a quarter second");
    let quarter = made_while("0:30", "0:40", 250);
    assert!(about(&quarter, &[0.25]), "a quarter second on, the first only: {quarter:?}");
}

/// A site's clip's download is most of its progress: the download goes from
/// 0 to 0.8, the cut after it from there to the end (the comment in app
/// `clips.rs` `cut`: "Its footage downloaded first, if it isn't here: the
/// bulk of the time, so most of the progress"). The fake site says it's a
/// quarter through, then done; ffmpeg a quarter through, and so on; the
/// clock moves a quarter second before each says its first.
#[test]
fn a_site_clip_s_download_is_most_of_its_progress() {
    let app = TestApp::new();
    let vod = app.add_site_vod("youtube", "noa29qsTc4g", "The test video", 600.0);
    let (download, cut) = (Gate::new(), Gate::new());
    app.yt_dlp.holds(&download);
    app.ffmpeg.holds_at(0.25, &cut);
    let quarter_second = Duration::from_millis(250);
    let clip = app.add_clip(vod.id, "1:00", "1:10").unwrap();
    download.reached();
    app.clock().advance(quarter_second);
    download.open();
    cut.reached();
    let downloading = progress_of(&app, clip.id);
    assert!(about(&downloading, &[0.25 * 0.8]), "a quarter of the download: {downloading:?}");
    app.clock().advance(quarter_second);
    cut.open();
    app.made(clip.id);
    let all = progress_of(&app, clip.id);
    assert!(about(&all, &[0.25 * 0.8, 0.8 + 0.25 * 0.2]), "then a quarter of the cut: {all:?}");
}
