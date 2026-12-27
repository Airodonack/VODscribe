//! Clips of a video that's gone: one on this computer deleted or moved, a
//! VOD deleted with its video, a kept stretch without its file, a VOD its
//! site no longer has. Such a clip isn't made again as black and silence:
//! it's refused and keeps the file it had, which may be the last copy of that
//! moment (app `edits.rs` `settled`, for clips cut and rendered alike), and
//! says what there is to do. An edit
//! renders black there (edits/tests/render.rs
//! `an_edit_with_a_piece_whose_file_was_deleted_still_renders`).

use super::*;

use serde_json::{Value, json};
use vodscribe_core::db::Vod;
use vodscribe_core::testkit::eventually;

use crate::testkit::TestApp;

/// What a clip of "Day 3", a video on this computer that's gone, says while
/// it has the file from before.
const DAY_3_GONE: &str = "“Day 3” isn't where it was on this computer. \
                          Undo the change to have the clip from before, or put the video back.";

/// Takes `from`..`to` seconds of clip `id`'s own time out, as the editor
/// does (`remove_stretch`): the clip once it's made again, or refused.
fn without(app: &TestApp, id: i64, from: f64, to: f64) -> Clip {
    app.invoke("remove_stretch", json!({ "id": id, "from": from, "to": to })).unwrap();
    app.made(id)
}

/// Ctrl+Z in the view of `kind` (vod, edit) `id`.
fn undo(app: &TestApp, kind: &str, id: i64) {
    let done = app.invoke("undo", json!({ "view": { "kind": kind, "id": id } })).unwrap();
    assert_ne!(done, Value::Null, "nothing to undo");
}

/// Clip `now` is refused, saying `why`, with `before`'s file still its own
/// (each make writes a new one) and still there.
fn refused(now: &Clip, before: &Clip, why: &str) {
    assert_eq!((now.status, now.error.as_deref()), (ClipStatus::Error, Some(why)));
    assert_eq!(now.file_path, before.file_path, "its good file replaced");
    assert!(Path::new(before.file_path.as_deref().unwrap()).is_file(), "its good file deleted");
}

/// Clip `now` is ready with the very file `before` had.
fn as_before(now: &Clip, before: &Clip) {
    assert_eq!((now.status, now.error.as_deref()), (ClipStatus::Ready, None));
    assert_eq!(now.file_path, before.file_path);
    assert!(Path::new(now.file_path.as_deref().unwrap()).is_file(), "its file is gone");
}

/// Clip `now` is ready with a file made since `before`, of it as it is now.
fn made_again(app: &TestApp, now: &Clip, before: &Clip) {
    assert_eq!((now.status, now.error.as_deref()), (ClipStatus::Ready, None));
    assert_ne!(now.file_path, before.file_path, "not made again");
    let edit = app.db().edit(now.id, crate::edits::made_now(app.handle())).unwrap().unwrap();
    assert!(edit.current, "not made as it is now");
}

/// A clip of 0:10 to 0:20 of "Day 3", made, whose video was deleted from
/// this computer since; and the VOD.
fn clip_of_a_deleted_video(app: &TestApp) -> (Clip, Vod) {
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let clip = app.make_clip(vod.id, "0:10", "0:20");
    std::fs::remove_file(vod.source_path.as_deref().unwrap()).unwrap();
    (clip, vod)
}

/// A clip of 0:10 to 0:20 of "Day 3" and 0:05 to 0:08 of "Day 4" after it,
/// made, the video of "Day 4" deleted from this computer since; and that VOD.
fn clip_of_two_videos_one_deleted(app: &TestApp) -> (Clip, Vod) {
    let here = app.add_video_file("Day 3.mp4", 60.0);
    let gone = app.add_video_file("Day 4.mp4", 60.0);
    let clip = app.make_clip(here.id, "0:10", "0:20");
    app.invoke("add_range_to_edit", json!({ "editId": clip.id, "vodId": gone.id, "start": 5.0, "end": 8.0 })).unwrap();
    let both = app.made(clip.id);
    made_again(app, &both, &clip);
    std::fs::remove_file(gone.source_path.as_deref().unwrap()).unwrap();
    (both, gone)
}

/// A bit taken out of a clip whose video was deleted from this computer: it
/// can't be made again, and its file, the last copy of that moment, stays.
/// Undone, the clip is ready with it.
#[test]
fn a_clip_changed_once_its_video_is_deleted_keeps_its_file() {
    let app = TestApp::new();
    let (clip, _) = clip_of_a_deleted_video(&app);
    refused(&without(&app, clip.id, 3.0, 5.0), &clip, DAY_3_GONE);
    undo(&app, "edit", clip.id);
    as_before(&app.made(clip.id), &clip);
}

/// A clip of two videos of which one was deleted isn't made again with black
/// in its place, and keeps its file; with the lost piece taken out, as it
/// says, it's made again of what's left.
#[test]
fn a_clip_of_two_videos_changed_once_one_is_deleted_keeps_its_file() {
    let app = TestApp::new();
    let (clip, gone) = clip_of_two_videos_one_deleted(&app);
    let why = "“Day 4” isn't where it was on this computer. \
               Undo the change to have the clip from before, put the video back, or take it out of the clip.";
    refused(&without(&app, clip.id, 1.0, 2.0), &clip, why);
    let lost = app.db().edit_pieces(clip.id).unwrap().into_iter().find(|p| p.vod_id == gone.id).unwrap();
    app.invoke("remove_piece", json!({ "id": lost.id })).unwrap();
    made_again(&app, &app.made(clip.id), &clip);
}

/// Named anew in the editor, or given a chapter there, a clip one of whose
/// videos is gone stays ready: its file still plays all it does, though
/// under the name and the chapters from before (core edits.rs
/// `Db::still_plays`).
#[test]
fn a_clip_renamed_or_given_a_chapter_once_a_video_is_deleted_stays_ready() {
    let app = TestApp::new();
    let (clip, _) = clip_of_two_videos_one_deleted(&app);
    app.invoke("rename_edit", json!({ "id": clip.id, "title": "Opening" })).unwrap();
    as_before(&app.made(clip.id), &clip);
    let chapter = json!({ "editId": clip.id, "time": 2.0, "kind": "chapter", "text": "One" });
    app.invoke("add_edit_mark", chapter).unwrap();
    as_before(&app.made(clip.id), &clip);
}

/// A clip resized once its video was deleted, on the clip bar: refused, its
/// file kept, and undone, ready with it (it stayed failed).
#[test]
fn a_clip_resized_once_its_video_is_deleted_is_ready_again_when_undone() {
    let app = TestApp::new();
    let (clip, vod) = clip_of_a_deleted_video(&app);
    app.invoke("set_clip_range", json!({ "id": clip.id, "start": 5.0, "end": 25.0 })).unwrap();
    refused(&app.made(clip.id), &clip, DAY_3_GONE);
    undo(&app, "vod", vod.id);
    as_before(&app.made(clip.id), &clip);
}

/// A new clip of a video that's gone is refused too, and has no clip from
/// before to speak of.
#[test]
fn a_new_clip_of_a_deleted_video_says_to_put_it_back() {
    let app = TestApp::new();
    let (_, vod) = clip_of_a_deleted_video(&app);
    let new = app.make_clip(vod.id, "0:30", "0:40");
    let why = "“Day 3” isn't where it was on this computer. To make this clip, put the video back.";
    assert_eq!((new.status, new.error.as_deref(), new.file_path), (ClipStatus::Error, Some(why), None));
}

/// Undone after the format clips are made in was changed, a clip whose video
/// is gone is ready with its old file: it can't be made in the new one.
/// While it's refused, Show in folder shows that file, under its own format.
#[test]
fn a_clip_whose_video_is_gone_keeps_its_file_in_the_format_before() {
    let app = TestApp::new();
    let (clip, _) = clip_of_a_deleted_video(&app);
    app.invoke("set_settings", json!({ "settings": { "clip_codec": "prores" } })).unwrap();
    refused(&without(&app, clip.id, 3.0, 5.0), &clip, DAY_3_GONE);
    app.invoke("show_clip", json!({ "id": clip.id })).unwrap();
    let shown = app.desktop().shown().pop().expect("nothing shown");
    assert!(shown.is_file() && shown.extension().is_some_and(|e| e == "mp4"), "shown as {shown:?}");
    undo(&app, "edit", clip.id);
    as_before(&app.made(clip.id), &clip);
}

/// Dragged out as it waited to be made in another format, a clip that
/// stayed in the format before is handed out under that one's ending
/// (`hand_out_made`), not the one its name was made with (`drag_name`).
#[test]
fn a_clip_kept_in_the_format_before_is_handed_out_under_its_ending() {
    let app = TestApp::new();
    let (clip, _) = clip_of_a_deleted_video(&app);
    let drag = DragOut::new(app.handle().clone(), vec![(clip.id, "Day 3.mov".into())]);
    let Some(Made::Ready(given)) = drag.files().into_iter().next() else { panic!("not handed out") };
    assert_eq!(given.file_name().and_then(|n| n.to_str()), Some("Day 3.mp4"));
}

/// The video put back where it was, a clip refused for it is made as it is
/// now once its clip bar is next listed (`listed`).
#[test]
fn a_clip_refused_for_its_video_is_made_once_that_is_back() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let clip = app.make_clip(vod.id, "0:10", "0:20");
    let video = PathBuf::from(vod.source_path.unwrap());
    let elsewhere = video.with_extension("moved");
    std::fs::rename(&video, &elsewhere).unwrap();
    refused(&without(&app, clip.id, 3.0, 5.0), &clip, DAY_3_GONE);
    app.invoke("list_clips", json!({ "vodId": vod.id })).unwrap();
    refused(&app.made(clip.id), &clip, DAY_3_GONE);
    std::fs::rename(&elsewhere, &video).unwrap();
    app.invoke("list_clips", json!({ "vodId": vod.id })).unwrap();
    made_again(&app, &app.made(clip.id), &clip);
}

/// Left waiting for its remake by a quit, a clip whose video is gone by the
/// next start is refused there too, its file kept.
#[test]
fn a_clip_left_waiting_by_a_quit_keeps_its_file_when_its_video_is_gone() {
    let app = TestApp::new();
    let (clip, _) = clip_of_a_deleted_video(&app);
    {
        let db = app.db();
        db.remove_edit_stretch(clip.id, 3.0, 5.0).unwrap();
        db.set_edit_render(clip.id, ClipStatus::Waiting, None, None, None).unwrap();
    }
    let next = TestApp::on(app.kill());
    refused(&next.made(clip.id), &clip, DAY_3_GONE);
}

/// `vod`'s site no longer has it, and what was downloaded of it is gone, as
/// it goes an hour after its last use (footage.rs `UNUSED_FOR`).
fn gone_from_its_site(app: &TestApp, vod: &Vod) {
    std::fs::remove_dir_all(app.paths().source_footage()).unwrap();
    app.yt_dlp.refuses(&vod.info.url);
}

/// Asked for again once clips are made in another format, a clip whose VOD
/// its site no longer has is ready with the file it has, which plays what it
/// is, cut or rendered: by C on its stretch (`add_clip`), and by a drag of
/// its pill, which has it made again at its own range (dragout.ts `remade`).
/// It failed, and couldn't be dragged any more.
#[test]
fn a_clip_of_a_vod_gone_from_its_site_keeps_its_file_in_the_format_before() {
    let mut wrong = Vec::new();
    for (how, pieces) in [("C", 1), ("a drag", 1), ("C", 2), ("a drag", 2)] {
        let app = TestApp::new();
        let vod = app.add_site_vod("youtube", "noa29qsTc4g", "A talk", 600.0);
        let mut clip = app.make_clip(vod.id, "0:10", "0:20");
        if pieces == 2 {
            let more = json!({ "editId": clip.id, "vodId": vod.id, "start": 50.0, "end": 55.0 });
            app.invoke("add_range_to_edit", more).unwrap();
            clip = app.made(clip.id);
        }
        assert_eq!((clip.status, clip.error.as_deref()), (ClipStatus::Ready, None));
        gone_from_its_site(&app, &vod);
        app.invoke("set_settings", json!({ "settings": { "clip_codec": "prores" } })).unwrap();
        if how == "C" {
            assert_eq!(app.add_clip(vod.id, "0:10", "0:20").unwrap().id, clip.id);
        } else {
            app.invoke("set_clip_range", json!({ "id": clip.id, "start": clip.start, "end": clip.end })).unwrap();
        }
        let now = app.made(clip.id);
        if (now.status, &now.file_path) != (ClipStatus::Ready, &clip.file_path) {
            wrong.push(format!("{how}, pieces {pieces}: {:?}, {:?}", now.status, now.error));
            continue;
        }
        as_before(&now, &clip);
    }
    assert_eq!(wrong, Vec::<String>::new());
}

/// The same of a clip on an edit's clip bar, clipped again there
/// (`add_edit_clip`).
#[test]
fn an_edit_s_clip_of_a_vod_gone_from_its_site_keeps_its_file_in_the_format_before() {
    let app = TestApp::new();
    let vod = app.add_site_vod("youtube", "noa29qsTc4g", "A talk", 600.0);
    let edit = app.edit_of(&[(vod.id, 40.0, 50.0), (vod.id, 80.0, 90.0)]);
    let clip_again = || {
        let clip = app.invoke("add_edit_clip", json!({ "editId": edit, "from": 5.0, "to": 15.0 })).unwrap();
        app.made(clip["id"].as_i64().unwrap())
    };
    let clip = clip_again();
    assert_eq!((clip.status, clip.error.as_deref()), (ClipStatus::Ready, None));
    gone_from_its_site(&app, &vod);
    app.invoke("set_settings", json!({ "settings": { "clip_codec": "prores" } })).unwrap();
    as_before(&clip_again(), &clip);
}

/// Changed since, such a clip says why it can't be made, and keeps the file
/// of what it was: that no longer plays what it is.
#[test]
fn a_clip_resized_once_its_site_no_longer_has_its_vod_fails_and_keeps_its_file() {
    let app = TestApp::new();
    let vod = app.add_site_vod("youtube", "noa29qsTc4g", "A talk", 600.0);
    let clip = app.make_clip(vod.id, "0:10", "0:20");
    gone_from_its_site(&app, &vod);
    app.invoke("set_clip_range", json!({ "id": clip.id, "start": 5.0, "end": 25.0 })).unwrap();
    let now = app.made(clip.id);
    let why = now.error.clone().expect("nothing said");
    refused(&now, &clip, &why);
}

/// Shown in its folder, that file goes by the stretch it holds, not by the
/// one it couldn't be made for (clips.rs `shown_name`: "the file from before a
/// change goes by what it holds").
#[test]
fn a_file_from_before_a_change_is_shown_by_the_stretch_it_holds() {
    let app = TestApp::new();
    let vod = app.add_site_vod("youtube", "noa29qsTc4g", "A talk", 600.0);
    let clip = app.make_clip(vod.id, "0:10", "0:20");
    gone_from_its_site(&app, &vod);
    let shown = || {
        app.invoke("show_clip", json!({ "id": clip.id })).unwrap();
        let shown = app.desktop().shown().pop().expect("nothing shown");
        shown.file_name().unwrap().to_string_lossy().into_owned()
    };
    app.invoke("set_clip_range", json!({ "id": clip.id, "start": 5.0, "end": 25.0 })).unwrap();
    assert_eq!(app.made(clip.id).status, ClipStatus::Error);
    let name = shown();
    assert!(name.ends_with("00h00m10.000s-00h00m20.000s.mp4"), "0:10 to 0:20 shown as {name}");
    // In two pieces, it would be rendered, and go by its title.
    app.invoke("set_clip_range", json!({ "id": clip.id, "start": 10.0, "end": 20.0 })).unwrap();
    app.made(clip.id);
    assert_eq!(without(&app, clip.id, 4.0, 6.0).status, ClipStatus::Error);
    assert_eq!(shown(), name);
}

/// A clip of 0:00 to 0:08 of an edit of "A talk", a site's VOD, on the
/// edit's clip bar, made, and that VOD then removed with its video
/// (`delete_vod`), `anyway` or not.
fn clip_of_a_removed_vod(app: &TestApp, anyway: bool) -> Clip {
    let vod = app.add_site_vod("youtube", "noa29qsTc4g", "A talk", 600.0);
    let edit = app.edit_of(&[(vod.id, 40.0, 50.0)]);
    let clip = app.invoke("add_edit_clip", json!({ "editId": edit, "from": 0.0, "to": 8.0 })).unwrap();
    let clip = app.made(clip["id"].as_i64().unwrap());
    assert_eq!((clip.status, clip.error.as_deref()), (ClipStatus::Ready, None));
    let answer = app.invoke("delete_vod", json!({ "id": vod.id, "deleteVideo": true, "anyway": anyway })).unwrap();
    assert_eq!(answer, Value::Null, "the delete refused");
    app.erasures_done();
    clip
}

/// A clip on an edit's clip bar whose VOD was deleted without keeping what
/// it uses (Delete anyway): changed, it's refused and keeps its file.
#[test]
fn a_clip_of_a_vod_deleted_anyway_keeps_its_file() {
    let app = TestApp::new();
    let clip = clip_of_a_removed_vod(&app, true);
    let why = "The video of “A talk” was deleted. \
               Undo the change to have the clip from before, or add the VOD again.";
    refused(&without(&app, clip.id, 1.0, 2.0), &clip, why);
    undo(&app, "edit", clip.id);
    as_before(&app.made(clip.id), &clip);
}

/// Waits till the footage queue is done with all that's asked of it so far:
/// it takes what's asked in turn, so another VOD's, asked now, is after it.
fn fetches_done(app: &TestApp) {
    let other = app.add_site_vod("vimeo", "x", "Another", 60.0);
    app.invoke("player_plan", json!({ "id": app.edit_of(&[(other.id, 10.0, 20.0)]) })).unwrap();
    eventually("the other VOD's footage fetched", || app.heard("footage").iter().any(|f| f["vod_id"] == other.id));
}

/// A clip of a kept stretch (its VOD removed with its video) whose own file
/// is gone from the library is refused too, opened in the editor or not:
/// the player fetched the stretch from its link, which is the whole VOD's,
/// and the clip was then cut from the VOD's first seconds over its good file
/// (core footage.rs `is_kept`).
#[test]
fn a_clip_of_a_kept_stretch_without_its_file_keeps_its_own() {
    let app = TestApp::new();
    let clip = clip_of_a_removed_vod(&app, false);
    let kept = app.db().edit_pieces(clip.id).unwrap()[0].vod_id;
    let video = app.db().media_path(kept).unwrap().expect("its stretch kept");
    std::fs::remove_file(video).unwrap();
    app.invoke("player_plan", json!({ "id": clip.id })).unwrap();
    fetches_done(&app);
    let fetched = vodscribe_core::footage::sections(&app.paths().source_footage(), kept);
    assert!(fetched.is_empty(), "another moment of the VOD fetched for it: {fetched:?}");
    let why = "“A talk” isn't where it was on this computer. \
               Undo the change to have the clip from before, or put the video back.";
    refused(&without(&app, clip.id, 1.0, 2.0), &clip, why);
}
