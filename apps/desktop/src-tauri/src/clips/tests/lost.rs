//! Clips of a video that's gone: one on this computer deleted or moved, a
//! VOD deleted with its video, a kept stretch without its file, a VOD its
//! site no longer has. Such a clip isn't made again as black and silence:
//! it's refused and keeps the file it had, which may be the last copy of that
//! moment (app `edits.rs` `settled`, for clips cut and rendered alike), and
//! says what there is to do. Taken off
//! its clip bar, it's held with that file while undo or redo can bring it
//! back, as is any clip whose video isn't on this computer: a site may not
//! have it any more. An edit
//! renders black there (edits/tests/render.rs
//! `an_edit_with_a_piece_whose_file_was_deleted_still_renders`).

use super::*;

use serde_json::{Value, json};
use vodscribe_core::db::Vod;
use vodscribe_core::testkit::{Gate, eventually};

use crate::testkit::{Folder, TestApp};

/// What a clip of "Day 3", a video on this computer that's gone, says while
/// it has the file from before.
pub(super) const DAY_3_GONE: &str = "“Day 3” isn't where it was on this computer. \
                          Undo the change to have the clip from before, or put the video back.";

/// Takes `from`..`to` seconds of clip `id`'s own time out, as the editor
/// does (`remove_stretch`): the clip once it's made again, or refused.
fn without(app: &TestApp, id: i64, from: f64, to: f64) -> Clip {
    app.invoke("remove_stretch", json!({ "id": id, "from": from, "to": to })).unwrap();
    app.made(id)
}

/// Ctrl+Z in the view of `kind` (vod, edit) `id`.
pub(super) fn undo(app: &TestApp, kind: &str, id: i64) {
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
pub(super) fn as_before(now: &Clip, before: &Clip) {
    assert_eq!((now.status, now.error.as_deref()), (ClipStatus::Ready, None));
    assert_eq!(now.file_path, before.file_path);
    assert!(Path::new(now.file_path.as_deref().unwrap()).is_file(), "its file is gone");
}

/// Clip `now` is ready with a file made since `before`, of it as it is now.
pub(super) fn made_again(app: &TestApp, now: &Clip, before: &Clip) {
    assert_eq!((now.status, now.error.as_deref()), (ClipStatus::Ready, None));
    assert_ne!(now.file_path, before.file_path, "not made again");
    let edit = app.db().edit(now.id, crate::edits::made_now(app.handle())).unwrap().unwrap();
    assert!(edit.current, "not made as it is now");
}

/// A clip of 0:10 to 0:20 of "Day 3", made, whose video was deleted from
/// this computer since; and the VOD.
pub(super) fn clip_of_a_deleted_video(app: &TestApp) -> (Clip, Vod) {
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let clip = app.make_clip(vod.id, "0:10", "0:20");
    std::fs::remove_file(vod.source_path.as_deref().unwrap()).unwrap();
    (clip, vod)
}

/// A clip of 0:10 to 0:20 of "Day 3" and 0:05 to 0:08 of "Day 4" after it,
/// made, the video of "Day 4" deleted from this computer since; and that VOD.
pub(super) fn clip_of_two_videos_one_deleted(app: &TestApp) -> (Clip, Vod) {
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
    without_the_lost(&app, &clip, &gone);
}

/// Takes the piece of `gone`, a VOD whose video is, out of clip `clip`, as
/// the app says to do: the clip, made again of what's left.
pub(super) fn without_the_lost(app: &TestApp, clip: &Clip, gone: &Vod) -> Clip {
    let lost = app.db().edit_pieces(clip.id).unwrap().into_iter().find(|p| p.vod_id == gone.id).unwrap();
    app.invoke("remove_piece", json!({ "id": lost.id })).unwrap();
    let left = app.made(clip.id);
    made_again(app, &left, clip);
    left
}

/// Has `clip`'s file hold something no other does: what that is.
pub(super) fn marked(clip: &Clip) -> Vec<u8> {
    let held = b"the last copy of Day 4".to_vec();
    std::fs::write(clip.file_path.as_deref().unwrap(), &held).unwrap();
    held
}

/// Clip `now` is ready with a file that holds `held`, the one it had.
pub(super) fn has_back(now: &Clip, held: &[u8]) {
    assert_eq!((now.status, now.error.as_deref()), (ClipStatus::Ready, None));
    let file = std::fs::read(now.file_path.as_deref().unwrap()).expect("its file is gone");
    assert!(file == held, "not the file it had");
}

/// The lost piece taken out, as the app says to do, and that undone: the clip
/// has the file it had, which may be the last copy of that piece, on a disk
/// that takes no hard links too. However often it's redone and undone, and
/// though the clip was deleted and brought back in between (history.rs
/// `asks_for`; clips.rs `have_back`).
#[test]
fn a_lost_piece_taken_out_is_back_in_the_clips_file_when_undone() {
    for hard_links in [true, false] {
        let app = TestApp::new();
        if !hard_links {
            app.takes_no_hard_links();
        }
        let (clip, gone) = clip_of_two_videos_one_deleted(&app);
        let held = marked(&clip);
        let left = without_the_lost(&app, &clip, &gone);
        undo(&app, "edit", clip.id);
        has_back(&app.made(clip.id), &held);
        assert!(!Path::new(left.file_path.as_deref().unwrap()).exists(), "the file without it stayed");
        app.invoke("redo", json!({ "view": { "kind": "edit", "id": clip.id } })).unwrap();
        made_again(&app, &app.made(clip.id), &clip);
        app.invoke("delete_clip", json!({ "id": clip.id })).unwrap();
        undo(&app, "vod", clip.vod_id);
        made_again(&app, &app.made(clip.id), &clip);
        undo(&app, "edit", clip.id);
        has_back(&app.made(clip.id), &held);
    }
}

/// Canceled as it's given the file it had, a copy on a disk that takes no hard
/// links, a clip's job ends there, with nothing of the copy left; that file is
/// still there, for the next undo to give it (clips.rs `have_back`: "False if
/// its job was told to `stop` as it was copied, which ends there").
#[test]
fn a_clip_canceled_as_its_given_back_its_file_stops() {
    use vodscribe_core::testkit::tools::{At, hold_at};
    let app = TestApp::new();
    app.takes_no_hard_links();
    let (clip, gone) = clip_of_two_videos_one_deleted(&app);
    let held = marked(&clip);
    without_the_lost(&app, &clip, &gone);
    let out = app.db().next_clip_file(clip.id, "mp4").unwrap();
    let copying = Gate::new();
    hold_at(At::Copying, &out, &copying);
    undo(&app, "edit", clip.id);
    copying.reached();
    app.invoke("cancel_job", json!({ "kind": "clip", "id": clip.id })).unwrap();
    copying.open();
    eventually("its job ended", || app.state().clips.listed() == (None, Vec::new()));
    assert_eq!(app.clip(clip.id).unwrap().error.as_deref(), Some(CANCELED));
    assert!(!out.exists(), "what was copied is still there");
    app.invoke("redo", json!({ "view": { "kind": "edit", "id": clip.id } })).unwrap();
    undo(&app, "edit", clip.id);
    has_back(&app.made(clip.id), &held);
}

/// There's no undo after a quit: the file kept for one goes at the next
/// start, whatever became of the clip since (clips.rs `let_go_replaced`).
#[test]
fn the_file_kept_with_a_lost_piece_goes_at_the_next_start() {
    for since in ["nothing", "deleted", "deleted and brought back"] {
        let app = TestApp::new();
        let (clip, gone) = clip_of_two_videos_one_deleted(&app);
        without_the_lost(&app, &clip, &gone);
        if since != "nothing" {
            app.invoke("delete_clip", json!({ "id": clip.id })).unwrap();
        }
        if since == "deleted and brought back" {
            undo(&app, "vod", clip.vod_id);
            app.made(clip.id);
        }
        let file = PathBuf::from(clip.file_path.as_deref().unwrap());
        assert!(file.is_file(), "{since}: gone while it can be undone");
        let next = TestApp::on(app.quit());
        assert!(!file.exists(), "{since}: stays for good");
        match next.clip(clip.id) {
            Some(left) => made_again(&next, &left, &clip),
            None => assert_eq!(since, "deleted"),
        }
    }
}

/// The app killed once that was undone, the clip's turn in the queue not come
/// yet: it has the file back at the next start (clips.rs `let_go_replaced`:
/// "it stays (`Stays`) for the clips' queue to give it").
#[test]
fn a_clip_undone_as_the_app_was_killed_has_its_file_back_at_the_next_start() {
    let app = TestApp::new();
    let (clip, gone) = clip_of_two_videos_one_deleted(&app);
    let held = marked(&clip);
    without_the_lost(&app, &clip, &gone);
    let making = Gate::new();
    app.holds_cut_ends(&making);
    app.add_clip(clip.vod_id, "0:30", "0:40").unwrap();
    making.reached();
    undo(&app, "edit", clip.id);
    let folder = Folder::new();
    crate::files::copy_as_killed(&app.paths(), &folder.paths());
    making.open();
    let next = TestApp::on(folder);
    has_back(&next.made(clip.id), &held);
    // Its own now, so the next start leaves it.
    has_back(&TestApp::on(next.quit()).made(clip.id), &held);
}

/// The name another app was given a clip's file by stays, though that file
/// was kept for an undo and goes at the next start: shown in its folder once
/// the lost piece was back, the clip then deleted, or removed with its VOD; or
/// shown before the piece was taken out, the clip deleted and brought back
/// meanwhile (clips.rs `let_go_make`: "any left once it's listed so is one
/// another app may have"; `have_back`).
#[test]
fn a_name_another_app_was_given_stays_though_its_file_was_kept_for_an_undo() {
    for how in ["deleted", "removed with its VOD", "shown before"] {
        let app = TestApp::new();
        let (clip, gone) = clip_of_two_videos_one_deleted(&app);
        let held = marked(&clip);
        let shown = || {
            app.invoke("show_clip", json!({ "id": clip.id })).unwrap();
            app.desktop().shown().pop().expect("nothing shown")
        };
        let before = (how == "shown before").then(shown);
        without_the_lost(&app, &clip, &gone);
        if before.is_some() {
            app.invoke("delete_clip", json!({ "id": clip.id })).unwrap();
            undo(&app, "vod", clip.vod_id);
            app.made(clip.id);
        }
        undo(&app, "edit", clip.id);
        has_back(&app.made(clip.id), &held);
        let name = before.unwrap_or_else(shown);
        assert!(name.starts_with(app.paths().clip_names(clip.id)), "{how}: no name of its own: {name:?}");
        if how == "removed with its VOD" {
            app.invoke("delete_vod", json!({ "id": clip.vod_id })).unwrap();
            app.erasures_done();
        } else {
            app.invoke("delete_clip", json!({ "id": clip.id })).unwrap();
        }
        let next = TestApp::on(app.quit());
        assert!(next.clip(clip.id).is_none() && !has_file(&clip), "{how}: the clip or its file stays");
        assert!(std::fs::read(&name).is_ok_and(|file| file == held), "{how}: the file another app has went");
    }
}

/// A name no app took, its drag called off, goes as the lost piece is taken
/// out, though the file stays for an undo (clips.rs `let_go_make`): nothing of
/// the clip is left once it's deleted.
#[test]
fn a_name_no_app_took_goes_though_its_file_is_kept_for_an_undo() {
    let app = TestApp::new();
    let (clip, gone) = clip_of_two_videos_one_deleted(&app);
    let drag = DragOut::new(app.handle().clone(), vec![(clip.id, "Day 3.mp4".into())]);
    let Made::Ready(name) = drag.file(0) else { panic!("not handed out") };
    drop(drag);
    assert!(name.starts_with(app.paths().clip_names(clip.id)), "no name of its own: {name:?}");
    without_the_lost(&app, &clip, &gone);
    assert!(!name.exists(), "a full-size file no app has");
    assert!(has_file(&clip), "gone while it can be undone");
    app.invoke("delete_clip", json!({ "id": clip.id })).unwrap();
    gone_for_good(&TestApp::on(app.quit()), &clip);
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
    let Made::Ready(given) = drag.file(0) else { panic!("not handed out") };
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
    std::fs::remove_dir_all(app.paths().vod_home(vod.id).footage()).unwrap();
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
/// it uses (Remove anyway): changed, it's refused and keeps its file.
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
    let fetched = vodscribe_core::footage::sections(&app.paths().vod_home(kept).footage(), kept);
    assert!(fetched.is_empty(), "another moment of the VOD fetched for it: {fetched:?}");
    let why = "“A talk” isn't where it was on this computer. \
               Undo the change to have the clip from before, or put the video back.";
    refused(&without(&app, clip.id, 1.0, 2.0), &clip, why);
}

// Taken off its clip bar by a delete, a cut or an undo: held with its file
// while an undo or a redo can bring it back (clips.rs `take_off`).

/// Ctrl+Shift+Z in VOD `vod`'s view.
pub(super) fn redo(app: &TestApp, vod: &Vod) {
    let done = app.invoke("redo", json!({ "view": { "kind": "vod", "id": vod.id } })).unwrap();
    assert_ne!(done, Value::Null, "nothing to redo");
}

/// The clips on VOD `vod`'s clip bar.
pub(super) fn on_bar(app: &TestApp, vod: &Vod) -> Vec<i64> {
    app.clips(vod.id).into_iter().filter(|c| c.shown).map(|c| c.id).collect()
}

/// Copies clip `id`, as Ctrl+C does.
pub(super) fn copy(app: &TestApp, id: i64) {
    app.invoke("copy_items", json!({ "items": [{ "kind": "clip", "id": id }] })).unwrap();
    app.invoke("copied_text", json!({ "text": "copied" })).unwrap();
}

/// Copies clip `id` and takes it off its bar, as Ctrl+X does.
pub(super) fn cut_out(app: &TestApp, id: i64) {
    copy(app, id);
    app.invoke("cut_clips", json!({ "ids": [id] })).unwrap();
}

/// Adds a highlight to VOD `vod` at `time` seconds: its id.
fn highlight(app: &TestApp, vod: &Vod, time: f64) -> i64 {
    let mark = json!({ "vodId": vod.id, "time": time, "kind": "highlight", "text": null });
    app.invoke("add_mark", mark).unwrap()["id"].as_i64().unwrap()
}

/// Whether `clip`'s file is there.
pub(super) fn has_file(clip: &Clip) -> bool {
    Path::new(clip.file_path.as_deref().unwrap()).is_file()
}

/// Clip `clip` is gone for good: from the library, and nothing of it left in
/// the clips folder.
pub(super) fn gone_for_good(app: &TestApp, clip: &Clip) {
    assert!(app.clip(clip.id).is_none(), "still in the library");
    assert!(!has_file(clip), "its file left");
    assert!(!app.paths().clip_names(clip.id).exists(), "its names' folder left");
}

/// Deleted, a clip whose video is gone comes back with its file when that's
/// undone, however often; the page hears it's gone, as of any deleted.
#[test]
fn a_clip_whose_video_is_gone_comes_back_when_its_delete_is_undone() {
    let app = TestApp::new();
    let (clip, vod) = clip_of_a_deleted_video(&app);
    app.invoke("delete_clip", json!({ "id": clip.id })).unwrap();
    assert!(on_bar(&app, &vod).is_empty(), "still on the bar");
    assert!(app.heard("clip-removed").contains(&json!(clip.id)), "the page not told");
    for _ in 0..2 {
        undo(&app, "vod", vod.id);
        assert_eq!(on_bar(&app, &vod), [clip.id]);
        as_before(&app.made(clip.id), &clip);
        redo(&app, &vod);
        assert!(on_bar(&app, &vod).is_empty(), "the delete not redone");
    }
}

/// Several deleted at once come back so too.
#[test]
fn clips_whose_video_is_gone_come_back_when_their_delete_is_undone() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let clips = [app.make_clip(vod.id, "0:10", "0:20"), app.make_clip(vod.id, "0:30", "0:40")];
    std::fs::remove_file(vod.source_path.as_deref().unwrap()).unwrap();
    app.invoke("delete_clips", json!({ "ids": clips.each_ref().map(|c| c.id) })).unwrap();
    assert!(on_bar(&app, &vod).is_empty(), "still on the bar");
    undo(&app, "vod", vod.id);
    assert_eq!(on_bar(&app, &vod), clips.each_ref().map(|c| c.id));
    for clip in &clips {
        as_before(&app.made(clip.id), clip);
    }
}

/// On an edit's clip bar too; and only a clip that couldn't be made again is
/// held: the other's file goes at once, and it's made again when undone.
#[test]
fn of_an_edits_clips_deleted_only_one_whose_video_is_gone_keeps_its_file() {
    let app = TestApp::new();
    let (day_3, day_4) = (app.add_video_file("Day 3.mp4", 60.0), app.add_video_file("Day 4.mp4", 60.0));
    let edit = app.edit_of(&[(day_3.id, 0.0, 10.0), (day_4.id, 0.0, 10.0)]);
    let clip = |from: f64, to: f64| {
        let clip = app.invoke("add_edit_clip", json!({ "editId": edit, "from": from, "to": to })).unwrap();
        app.made(clip["id"].as_i64().unwrap())
    };
    let (here, lost) = (clip(1.0, 5.0), clip(11.0, 15.0));
    std::fs::remove_file(day_4.source_path.as_deref().unwrap()).unwrap();
    let both = json!({ "id": edit, "pieces": [], "stretches": [], "clips": [here.id, lost.id] });
    app.invoke("remove_from_edit", both).unwrap();
    assert!(!has_file(&here), "one that can be made again kept its file");
    undo(&app, "edit", edit);
    made_again(&app, &app.made(here.id), &here);
    as_before(&app.made(lost.id), &lost);
}

/// One undo too many, past "Clip added", takes the clip off its bar: a redo
/// brings it back with its file, for as long as there's one. A change after
/// the undo takes the redo away, yet may give it back (a mark canceled as
/// it's added, `cancel_mark`); once another follows it can't, and the clip
/// goes for good.
#[test]
fn a_clip_whose_video_is_gone_undone_too_far_is_kept_while_it_can_be_redone() {
    let app = TestApp::new();
    let (clip, vod) = clip_of_a_deleted_video(&app);
    undo(&app, "vod", vod.id);
    assert!(on_bar(&app, &vod).is_empty(), "still on the bar");
    redo(&app, &vod);
    as_before(&app.made(clip.id), &clip);
    undo(&app, "vod", vod.id);
    let mark = highlight(&app, &vod, 5.0);
    app.invoke("cancel_mark", json!({ "id": mark })).unwrap();
    redo(&app, &vod);
    as_before(&app.made(clip.id), &clip);
    undo(&app, "vod", vod.id);
    highlight(&app, &vod, 5.0);
    assert!(has_file(&clip), "gone while canceling the mark would give the redo back");
    highlight(&app, &vod, 6.0);
    gone_for_good(&app, &clip);
}

/// Ctrl+X on a clip refused for its video: the undo has it back, refused,
/// with the file it had, and one more has it as it was, ready.
#[test]
fn a_refused_clip_cut_off_its_bar_comes_back_with_its_file() {
    let app = TestApp::new();
    let (clip, vod) = clip_of_a_deleted_video(&app);
    app.invoke("set_clip_range", json!({ "id": clip.id, "start": 5.0, "end": 25.0 })).unwrap();
    refused(&app.made(clip.id), &clip, DAY_3_GONE);
    cut_out(&app, clip.id);
    assert!(on_bar(&app, &vod).is_empty(), "still on the bar");
    undo(&app, "vod", vod.id);
    refused(&app.made(clip.id), &clip, DAY_3_GONE);
    undo(&app, "vod", vod.id);
    as_before(&app.made(clip.id), &clip);
}

/// A cut lets go of its clips at the next copy; one whose video is gone is
/// held on while the cut can be undone.
#[test]
fn a_clip_cut_whose_video_is_gone_comes_back_after_the_next_copy() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let (clip, other) = (app.make_clip(vod.id, "0:10", "0:20"), app.make_clip(vod.id, "0:30", "0:40"));
    std::fs::remove_file(vod.source_path.as_deref().unwrap()).unwrap();
    cut_out(&app, clip.id);
    copy(&app, other.id);
    assert!(has_file(&clip), "its file deleted at the next copy");
    undo(&app, "vod", vod.id);
    assert_eq!(on_bar(&app, &vod), [clip.id, other.id]);
    as_before(&app.made(clip.id), &clip);
}

/// Undo keeps the last 200 changes (history.rs `KEEP`): once the delete is no
/// longer one of them, the clip goes for good.
#[test]
fn a_clip_whose_video_is_gone_goes_once_its_delete_cant_be_undone() {
    let app = TestApp::new();
    let (clip, vod) = clip_of_a_deleted_video(&app);
    app.invoke("delete_clip", json!({ "id": clip.id })).unwrap();
    let mark = highlight(&app, &vod, 5.0);
    for i in 1..200 {
        assert!(has_file(&clip), "gone with {i} changes after its delete");
        app.invoke("move_mark", json!({ "id": mark, "time": 5.0 + f64::from(i % 2 + 1) })).unwrap();
    }
    gone_for_good(&app, &clip);
}

/// With a clip held for its undo, another undo that fails part-way (the
/// library's disk fills) ends, and the held one still comes back (history.rs
/// `step`: "Let go of first": what's held is let go of by what the steps name).
#[test]
fn an_undo_that_fails_part_way_ends_with_a_clip_held_for_another() {
    use vodscribe_core::testkit::library::refuses;
    let app = TestApp::new();
    let (lost, vod) = clip_of_a_deleted_video(&app);
    app.invoke("delete_clip", json!({ "id": lost.id })).unwrap();
    let other = app.add_video_file("Day 4.mp4", 60.0).id;
    let clips = [app.make_clip(other, "0:10", "0:20").id, app.make_clip(other, "0:30", "0:40").id];
    app.invoke("delete_clips", json!({ "ids": clips })).unwrap();

    let second = refuses(&app.paths().db(), &format!("INSERT ON clips WHEN NEW.id = {}", clips[1]));
    let view = json!({ "view": { "kind": "vod", "id": other } });
    app.invoke("undo", view.clone()).unwrap_err();
    assert_eq!(clips.map(|id| app.clip(id).is_some()), [true, false], "put back part-way");
    second.takes();
    app.invoke("undo", view).unwrap();
    undo(&app, "vod", vod.id);
    assert_eq!(on_bar(&app, &vod), [lost.id]);
    assert!(has_file(&app.clip(lost.id).unwrap()));
}

/// Undo's history ends with the app: a clip held for it goes at the next
/// start, its file with it, whether the app quit or was killed; also one
/// killed as it was let go of, its file deleted and not yet the clip
/// (clips.rs `remove`, core db.rs `forget_hidden_clips`).
#[test]
fn a_clip_held_for_an_undo_goes_at_the_next_start() {
    for end in ["quit", "killed", "killed as it was let go of"] {
        let app = TestApp::new();
        let (clip, _) = clip_of_a_deleted_video(&app);
        app.invoke("delete_clip", json!({ "id": clip.id })).unwrap();
        assert!(app.clip(clip.id).is_some() && has_file(&clip), "{end}: not held");
        if end == "killed as it was let go of" {
            std::fs::remove_file(clip.file_path.as_deref().unwrap()).unwrap();
        }
        let next = TestApp::on(if end == "quit" { app.quit() } else { app.kill() });
        gone_for_good(&next, &clip);
    }
}

/// Ctrl+V on VOD `vod`'s clip bar: the clip it made, not waited for.
pub(super) fn paste(app: &TestApp, vod: &Vod) -> i64 {
    let onto = json!({ "target": { "kind": "vod", "id": vod.id }, "bar": true, "text": "copied" });
    let pasted = app.invoke("paste_items", onto).unwrap();
    pasted["clips"][0]["id"].as_i64().unwrap_or_else(|| panic!("pasted {pasted}"))
}

/// Clip `now`, pasted from one refused for "Day 3", is refused too, with a
/// file that holds `held`, the one that clip had.
fn refused_with(now: &Clip, held: &[u8]) {
    assert_eq!((now.status, now.error.as_deref()), (ClipStatus::Error, Some(DAY_3_GONE)));
    let file = now.file_path.as_deref().expect("pasted without the file");
    assert!(std::fs::read(file).expect("its file is gone") == held, "not the file it had");
}

/// A clip of "Day 3" resized once that's gone, so refused; its VOD, and what
/// its file holds.
fn a_refused_clip(app: &TestApp) -> (Clip, Vod, Vec<u8>) {
    let (clip, vod) = clip_of_a_deleted_video(app);
    let held = marked(&clip);
    app.invoke("set_clip_range", json!({ "id": clip.id, "start": 5.0, "end": 25.0 })).unwrap();
    refused(&app.made(clip.id), &clip, DAY_3_GONE);
    (clip, vod, held)
}

/// A clip refused for its video cut, or copied and deleted, and pasted: the
/// paste has the file, perhaps the last copy, though the clip it's from goes
/// at the next start (clipboard.rs `CopiedFile::of`).
#[test]
fn a_refused_clip_pasted_has_its_file_after_the_next_start() {
    for how in ["cut", "deleted"] {
        let app = TestApp::new();
        let (clip, vod, held) = a_refused_clip(&app);
        if how == "cut" {
            cut_out(&app, clip.id);
        } else {
            copy(&app, clip.id);
            app.invoke("delete_clip", json!({ "id": clip.id })).unwrap();
        }
        let pasted = paste(&app, &vod);
        assert_eq!(on_bar(&app, &vod), [pasted], "{how}");
        refused_with(&app.made(pasted), &held);
        let next = TestApp::on(app.quit());
        gone_for_good(&next, &clip);
        refused_with(&next.made(pasted), &held);
    }
}

/// The app killed before the paste had been given the file: it has it at the
/// next start, the clip it's from held till then (core db.rs
/// `held_for_pastes`).
#[test]
fn a_refused_clip_pasted_as_the_app_was_killed_has_its_file_at_the_next_start() {
    let app = TestApp::new();
    let (clip, vod, held) = a_refused_clip(&app);
    let copying = Gate::new();
    app.holds_copies(&copying);
    cut_out(&app, clip.id);
    let pasted = paste(&app, &vod);
    copying.reached();
    let folder = Folder::new();
    crate::files::copy_as_killed(&app.paths(), &folder.paths());
    copying.open();
    let next = TestApp::on(folder);
    refused_with(&next.made(pasted), &held);
}

/// "A talk", ten minutes on YouTube.
pub(super) fn a_talk(app: &TestApp) -> Vod {
    app.add_site_vod("youtube", "noa29qsTc4g", "A talk", 600.0)
}

/// A clip of a site's VOD deleted, or cut and another copied since, comes
/// back with its file when that's undone, though the site no longer has the
/// VOD: it isn't fetched again. Not undone, it goes at the next start.
#[test]
fn a_clip_of_a_sites_vod_comes_back_with_its_file_though_the_site_lost_it() {
    for how in ["deleted", "cut"] {
        let app = TestApp::new();
        let vod = a_talk(&app);
        let (clip, other) = (app.make_clip(vod.id, "0:10", "0:20"), app.make_clip(vod.id, "0:30", "0:40"));
        app.yt_dlp.refuses(&vod.info.url);
        let take_off = || {
            if how == "deleted" {
                app.invoke("delete_clip", json!({ "id": clip.id })).unwrap();
            } else {
                cut_out(&app, clip.id);
                copy(&app, other.id);
                app.threads_done();
            }
            assert_eq!(on_bar(&app, &vod), [other.id], "{how}: still on the bar");
        };
        take_off();
        undo(&app, "vod", vod.id);
        assert_eq!(on_bar(&app, &vod), [clip.id, other.id], "{how}");
        as_before(&app.made(clip.id), &clip);
        take_off();
        let next = TestApp::on(app.quit());
        gone_for_good(&next, &clip);
    }
}

/// Deleted or cut while it's made again (it was resized), a clip of a site's
/// VOD is made no further while it's off its bar; back on it, by an undo, or
/// by C on the stretch of one cut, it is (`Cutter::queue_left`).
#[test]
fn a_clip_taken_off_as_its_made_again_is_made_once_its_back() {
    for back in ["undone", "clipped again"] {
        let app = TestApp::new();
        let vod = a_talk(&app);
        let clip = app.make_clip(vod.id, "0:10", "0:20");
        let halfway = Gate::new();
        app.ffmpeg.holds_at(0.5, &halfway);
        app.invoke("set_clip_range", json!({ "id": clip.id, "start": 10.0, "end": 30.0 })).unwrap();
        halfway.reached();
        app.ffmpeg.works();
        if back == "undone" {
            app.invoke("delete_clip", json!({ "id": clip.id })).unwrap();
        } else {
            cut_out(&app, clip.id);
        }
        halfway.open();
        eventually("its making stopped", || app.state().clips.listed() == (None, Vec::new()));
        assert!(has_file(&clip), "{back}: the file it had is gone");
        if back == "undone" {
            undo(&app, "vod", vod.id);
        } else {
            app.add_clip(vod.id, "0:10", "0:30").unwrap();
        }
        assert_eq!(on_bar(&app, &vod), [clip.id], "{back}");
        made_again(&app, &app.made(clip.id), &clip);
    }
}

/// C on the stretch of a clip deleted since makes a new one, with the chapter
/// added there meanwhile. The one deleted comes back with its file once all
/// that is undone (core db.rs `hold_clip`: "it isn't given for its stretch").
#[test]
fn a_stretch_whose_clip_was_deleted_is_clipped_anew() {
    let app = TestApp::new();
    let vod = a_talk(&app);
    let clip = app.make_clip(vod.id, "0:10", "0:20");
    app.invoke("delete_clip", json!({ "id": clip.id })).unwrap();
    app.invoke("add_mark", json!({ "vodId": vod.id, "time": 15.0, "kind": "chapter", "text": "Start" })).unwrap();
    let new = app.make_clip(vod.id, "0:10", "0:20");
    assert_ne!(new.id, clip.id, "the clip deleted is back");
    assert_eq!(on_bar(&app, &vod), [new.id]);
    assert_eq!(app.db().clip_marks(new.id).unwrap().len(), 1, "without the chapter added since");
    for _ in 0..3 {
        undo(&app, "vod", vod.id);
    }
    assert_eq!(on_bar(&app, &vod), [clip.id]);
    as_before(&app.made(clip.id), &clip);
}

/// An edit of 0:40 to 0:50 of "A talk", a clip of its first 8 seconds on its
/// clip bar, made; and the VOD.
fn an_edits_clip(app: &TestApp) -> (i64, Clip, Vod) {
    let vod = a_talk(app);
    let edit = app.edit_of(&[(vod.id, 40.0, 50.0)]);
    let clip = app.invoke("add_edit_clip", json!({ "editId": edit, "from": 0.0, "to": 8.0 })).unwrap();
    (edit, app.made(clip["id"].as_i64().unwrap()), vod)
}

/// So on an edit's clip bar: C on the stretch of a clip deleted since, or that
/// stretch dropped there, makes a new one, on the bar.
#[test]
fn an_edits_stretch_whose_clip_was_deleted_is_clipped_anew() {
    for how in ["C", "dropped"] {
        let app = TestApp::new();
        let (edit, clip, _) = an_edits_clip(&app);
        app.invoke("delete_clip", json!({ "id": clip.id })).unwrap();
        if how == "C" {
            app.invoke("add_edit_clip", json!({ "editId": edit, "from": 0.0, "to": 8.0 })).unwrap();
        } else {
            let span = json!({ "kind": "span", "clip": edit, "from": 0.0, "to": 8.0 });
            app.invoke("put_in_edit", json!({ "editId": edit, "items": [span], "bar": true })).unwrap();
        }
        let on_bar = || -> Vec<i64> {
            app.db().bar_clips(edit).unwrap().into_iter().filter(|c| c.shown).map(|c| c.id).collect()
        };
        let [new] = on_bar()[..] else { panic!("{how}: on the bar: {:?}", on_bar()) };
        assert_ne!(new, clip.id, "{how}: the clip deleted is back");
        undo(&app, "edit", edit);
        undo(&app, "edit", edit);
        assert_eq!(on_bar(), [clip.id], "{how}");
        as_before(&app.made(clip.id), &clip);
    }
}

/// A VOD removed with its video keeps what the edits use of it, and nothing
/// for a clip deleted, though that's held for an undo: which brings it back
/// with its file (core db.rs `hold_clip`: "nothing is kept for it of a VOD
/// removed").
#[test]
fn nothing_is_kept_of_a_vod_for_a_deleted_clip() {
    let app = TestApp::new();
    let (edit, clip, vod) = an_edits_clip(&app);
    let piece = app.db().edit_pieces(edit).unwrap()[0].id;
    app.invoke("trim_piece", json!({ "id": piece, "start": 42.0, "end": 44.0 })).unwrap();
    app.invoke("delete_clip", json!({ "id": clip.id })).unwrap();
    let answer = app.invoke("delete_vod", json!({ "id": vod.id, "deleteVideo": true })).unwrap();
    assert_eq!(answer, Value::Null, "the delete refused");
    app.erasures_done();
    let kept = app.db().vods().unwrap().into_iter().filter(|v| v.info.platform == "realized");
    assert_eq!(kept.map(|v| v.info.duration).collect::<Vec<_>>(), [Some(2.0)], "kept, by length");
    undo(&app, "edit", edit);
    let back = app.made(clip.id);
    assert!(back.shown, "not on its bar");
    as_before(&back, &clip);
}

/// All of a clip whose video is gone taken out in the editor deletes the clip
/// (edits.rs `taking_out`: "as Delete on its bar does"); undone, it's back
/// with the file it had, which may be the last copy of that moment, as
/// Delete's undo has it.
#[test]
fn a_clip_emptied_in_the_editor_once_its_video_is_gone_is_back_with_its_file() {
    for how in ["a piece", "a stretch"] {
        let app = TestApp::new();
        let (clip, vod) = clip_of_a_deleted_video(&app);
        let held = marked(&clip);
        if how == "a piece" {
            let piece = app.db().edit_pieces(clip.id).unwrap()[0].id;
            app.invoke("remove_piece", json!({ "id": piece })).unwrap();
        } else {
            app.invoke("remove_stretch", json!({ "id": clip.id, "from": 0.0, "to": 10.0 })).unwrap();
        }
        assert!(app.db().clips(vod.id).unwrap().iter().all(|c| !c.shown), "{how}: still on its bar");
        undo(&app, "vod", vod.id);
        has_back(&app.made(clip.id), &held);
    }
}
