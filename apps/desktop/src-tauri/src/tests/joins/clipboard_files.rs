//! What a copy or a cut keeps of a clip's file while the clip, its VOD or
//! the app goes, or its stretch is dragged, and which clip C then gives
//! (clipboard.rs, clips.rs).
//!
//! Stated elsewhere, cited here and not repeated: a copied clip's file is
//! copied, not made again, and made again if it changed since
//! (clipboard/tests/paste.rs); a cut's file is held till the next copy or
//! cut or the quit, through undo and redo (clips/tests/files.rs, tests/start.rs).

use serde_json::{Value, json};
use vodscribe_core::db::{ClipBar, ClipStatus};
use vodscribe_core::testkit::Gate;

use super::{COPIED, ctrl_c, edit_view, file_of, undo, vod_view};
use crate::testkit::TestApp;

/// Pill `id`, as the page names it for a copy.
fn pill(id: i64) -> Value {
    json!({ "kind": "clip", "id": id })
}

/// Ctrl+X on pill `id` of a clip bar: copied, then taken off the bar
/// (copyPaste.ts `cutOut`).
fn ctrl_x(app: &TestApp, id: i64) {
    ctrl_c(app, pill(id));
    app.invoke("cut_clips", json!({ "ids": [id] })).unwrap();
}

/// Ctrl+V on the clip bar of a VOD or an edit (`kind`, `id`): the one clip it
/// made, not waited for.
fn ctrl_v(app: &TestApp, kind: &str, id: i64) -> i64 {
    let target = json!({ "kind": kind, "id": id });
    let pasted = app.invoke("paste_items", json!({ "target": target, "bar": true, "text": COPIED })).unwrap();
    assert_eq!((&pasted["dropped"], &pasted["refused"]), (&json!(0), &json!(0)), "left out: {pasted}");
    let [clip] = &pasted["clips"].as_array().unwrap()[..] else { panic!("pasted {pasted}") };
    clip["id"].as_i64().unwrap()
}

/// 0:50–0:55 of VOD `vod` being made, held halfway, so what's asked next
/// waits its turn; ffmpeg works as before for what comes after.
fn making_another(app: &TestApp, vod: i64) -> (i64, Gate) {
    let halfway = Gate::new();
    app.ffmpeg.holds_at(0.5, &halfway);
    let clip = app.add_clip(vod, "0:50", "0:55").unwrap();
    halfway.reached();
    app.ffmpeg.works();
    (clip.id, halfway)
}

/// A clip moved or deleted after it was copied is pasted as it was copied,
/// made again as its file went (core clipboard.rs, its module doc: "changing
/// or deleting the original afterwards changes nothing pasted"; clipboard.rs
/// `copy_file`: "false to make it the usual way").
#[test]
fn a_clip_moved_or_deleted_since_it_was_copied_is_pasted_as_it_was() {
    for how in ["moved", "deleted"] {
        let app = TestApp::new();
        let vod = app.add_video_file("Day 3.mp4", 60.0).id;
        let clip = app.make_clip(vod, "0:10", "0:20");
        let media = app.clip_media(&clip);
        ctrl_c(&app, pill(clip.id));
        if how == "moved" {
            app.invoke("set_clip_range", json!({ "id": clip.id, "start": 30.0, "end": 45.0 })).unwrap();
            app.made(clip.id);
        } else {
            app.invoke("delete_clip", json!({ "id": clip.id })).unwrap();
        }
        assert!(!file_of(&clip).exists(), "{how}: the file it was copied with is still there");
        let pasted = app.made(ctrl_v(&app, "vod", vod));
        assert_eq!((pasted.start, pasted.end), (10.0, 20.0), "{how}");
        assert_eq!(app.clip_media(&pasted), media, "{how}");
    }
}

/// A cut clip goes with its VOD, its file too, as the VOD is removed; pasted
/// after on the clip bar of an edit that uses that VOD, it's made again as it
/// was (vods.rs `delete_vod`: "its own clip goes, with its marks and its clip
/// bar (the clips' files too, unless dragged out of the app)" and "What other
/// clips use of it stays, a source only"; core clipboard.rs, its module doc:
/// "changing or deleting the original afterwards changes nothing pasted").
#[test]
fn a_cut_clip_goes_with_its_vod_and_still_pastes_on_an_edit_that_uses_it() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0).id;
    let edit = app.edit_of(&[(vod, 0.0, 30.0)]);
    let clip = app.make_clip(vod, "0:10", "0:20");
    let media = app.clip_media(&clip);
    ctrl_x(&app, clip.id);
    assert_eq!(app.invoke("delete_vod", json!({ "id": vod })), Ok(Value::Null));
    assert!(app.clip(clip.id).is_none(), "held in the library without its VOD");
    assert!(!file_of(&clip).exists(), "its file left");
    let pasted = app.made(ctrl_v(&app, "edit", edit));
    assert_eq!(pasted.bar, Some(ClipBar::Edit { id: edit }));
    assert_eq!(app.clip_media(&pasted), media);
}

/// A drag of the stretch a cut clip was made of has that clip to give, and
/// leaves it with its file for the cut's pastes when it's over, off a VOD's
/// clip bar and an edit's; undo of the cut puts it back (CHANGELOG.md, 0.7.3:
/// "keeps the clip and its file until you paste it, copy or cut again, or
/// quit"; clips.rs `delete_clip`: "One a cut holds stays").
#[test]
fn a_drag_of_a_cut_clips_stretch_leaves_the_clip_for_its_pastes() {
    for bar in ["vod", "edit"] {
        let app = TestApp::new();
        let vod = app.add_video_file("Day 3.mp4", 60.0).id;
        let edit = app.edit_of(&[(vod, 0.0, 30.0)]);
        // The stretch's clip, on the bar or only for a drag out of the window.
        let clip_of = |shown: bool| {
            let made = if bar == "vod" {
                app.invoke("add_piece_clip", json!({ "vodId": vod, "start": 10.0, "end": 20.0, "shown": shown }))
            } else {
                app.invoke("add_edit_clip", json!({ "editId": edit, "from": 10.0, "to": 20.0, "shown": shown }))
            };
            made.unwrap()["id"].as_i64().unwrap()
        };
        let clip = app.made(clip_of(true));
        ctrl_x(&app, clip.id);
        assert_eq!(clip_of(false), clip.id, "{bar}: another made for the drag");
        // The drag over, the page forgets the clip it used (dragout.ts `forgetHidden`).
        app.invoke("delete_clip", json!({ "id": clip.id })).unwrap();
        assert!(app.clip(clip.id).is_some_and(|c| !c.shown), "{bar}: the clip went with the drag");
        assert!(file_of(&clip).is_file(), "{bar}: its file went with the drag");
        let view = if bar == "vod" { vod_view(vod) } else { edit_view(edit) };
        assert_eq!(undo(&app, view).as_deref(), Some("Clip cut"), "{bar}");
        let back = app.clip(clip.id).filter(|c| c.shown).unwrap_or_else(|| panic!("{bar}: not back on the bar"));
        assert_eq!(file_of(&back), file_of(&clip), "{bar}: made a second time");
    }
}

/// C on the stretch of a clip that was cut and pasted gives the clip pasted,
/// on the bar, not the one the cut still holds: one clip of it stays there
/// (clips.rs `make_clips`: "A range with a clip already (C pressed twice)
/// gives that one"; core edits.rs `Db::vod_clips_at`: "those on it before
/// those off it").
#[test]
fn c_on_a_cut_and_pasted_clips_stretch_gives_the_one_pasted() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0).id;
    let cut = app.make_clip(vod, "0:10", "0:20").id;
    ctrl_x(&app, cut);
    let pasted = ctrl_v(&app, "vod", vod);
    assert_ne!(pasted, cut);
    assert_eq!(app.add_clip(vod, "0:10", "0:20").unwrap().id, pasted, "C gave the clip cut");
    let pills: Vec<_> = app.clips(vod).iter().filter(|c| c.shown).map(|c| c.id).collect();
    assert_eq!(pills, [pasted]);
    app.made(pasted);
}

/// A cut clip pasted while another is being made is held past the next copy,
/// till its paste's turn has come, and comes back as it was; the copy after
/// that lets it go, its file too (clipboard.rs `still_awaited`: "whose file a
/// clip pasted from them hasn't been given yet ...: it may be the only one
/// there is, its VOD gone from its site").
#[test]
fn a_cut_clip_is_held_past_the_next_copy_till_its_pastes_turn() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0).id;
    let clip = app.make_clip(vod, "0:10", "0:20");
    let other = app.make_clip(vod, "0:30", "0:40");
    let media = app.clip_media(&clip);
    let (making, halfway) = making_another(&app, vod);
    ctrl_x(&app, clip.id);
    let id = ctrl_v(&app, "vod", vod);
    assert_eq!(app.state().clips.listed(), (Some(making), vec![id]), "its turn has come");
    ctrl_c(&app, pill(other.id));
    app.threads_done();
    assert!(file_of(&clip).is_file(), "its file went before its paste had a copy");
    halfway.open();
    assert_eq!(app.clip_media(&app.made(id)), media);
    ctrl_c(&app, pill(other.id));
    app.threads_done();
    assert!(app.clip(clip.id).is_none(), "the clip cut is still in the library");
    assert!(!file_of(&clip).exists(), "the clip cut left its file");
}

/// A cut clip pasted whose turn hasn't come as VODscribe quits is made at the
/// next start from the cut one's file, and that one goes at the start after,
/// its file too, not the one pasted (clipboard.rs `hold_for_pastes`: "the
/// clips pasted from a cut that the app ended before giving them its file
/// ... are to be given it as if just pasted"; clips.rs `Cutter::queue`: "its
/// place kept in `db` (`Db::keep_place`) for a start after a quit").
#[test]
fn a_cut_clips_paste_waiting_as_the_app_quits_is_made_at_the_next_start() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0).id;
    let clip = app.make_clip(vod, "0:10", "0:20");
    let media = app.clip_media(&clip);
    let (making, _halfway) = making_another(&app, vod);
    ctrl_x(&app, clip.id);
    let id = ctrl_v(&app, "vod", vod);
    assert_eq!(app.state().clips.listed(), (Some(making), vec![id]), "its turn has come");
    let app = TestApp::on(app.quit());
    let pasted = app.made(id);
    assert_eq!((pasted.status, pasted.error.as_deref()), (ClipStatus::Ready, None));
    assert_eq!(app.clip_media(&pasted), media);
    let app = TestApp::on(app.quit());
    assert!(app.clip(clip.id).is_none(), "the clip cut is still in the library");
    assert!(!file_of(&clip).exists(), "the clip cut left its file");
    assert_eq!(app.clip_media(&app.made(id)), media);
}

/// A cut clip not pasted when VODscribe was killed goes at the next start,
/// its file too, and the clips on the bar stay (clipboard.rs, its module doc:
/// "or as the app quits (and at the next start, for one it didn't quit
/// cleanly: `Db::forget_hidden_clips`)").
#[test]
fn a_cut_clip_held_when_the_app_was_killed_goes_at_the_next_start() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0).id;
    let clip = app.make_clip(vod, "0:10", "0:20");
    let other = app.make_clip(vod, "0:30", "0:40");
    ctrl_x(&app, clip.id);
    let folder = app.kill();
    assert!(file_of(&clip).is_file(), "killed, nothing let it go");
    let app = TestApp::on(folder);
    assert!(app.clip(clip.id).is_none(), "still in the library");
    assert!(!file_of(&clip).exists(), "its file left");
    assert_eq!(app.clips(vod).iter().map(|c| c.id).collect::<Vec<_>>(), [other.id]);
    assert!(file_of(&other).is_file(), "a clip on the bar lost its file");
}

/// A cut clip another app was given goes at the next copy, or as VODscribe
/// quits, but the file that app was given stays, whether the disk takes hard
/// links or not (clipboard.rs `let_go`: "deleted as Delete takes a clip";
/// clips.rs `delete_clip`: "and its file unless that was dragged out of the
/// app").
#[test]
fn a_cut_clip_let_go_keeps_the_file_another_app_was_given() {
    for links in [true, false] {
        for quits in [false, true] {
            let case = format!("hard links: {links}, by a quit: {quits}");
            let app = TestApp::new();
            if !links {
                app.takes_no_hard_links();
            }
            let vod = app.add_video_file("Day 3.mp4", 60.0).id;
            let clip = app.make_clip(vod, "0:10", "0:20");
            let other = app.make_clip(vod, "0:30", "0:40");
            let given = app.dragged_out(&clip);
            let was = std::fs::read(&given).unwrap();
            ctrl_x(&app, clip.id);
            let app = if quits {
                TestApp::on(app.quit())
            } else {
                ctrl_c(&app, pill(other.id));
                app.threads_done();
                app
            };
            assert!(app.clip(clip.id).is_none(), "{case}: still in the library");
            assert_eq!(std::fs::read(&given).ok(), Some(was), "{case}: the file another app was given went");
        }
    }
}
