//! The files of deleted clips, kept so undo can bring them back, as Settings
//! › Storage has them: how much they take, and deleted there
//! (`held_clips_size`, `delete_held_clips`). That they're kept, and when they
//! go by themselves, is lost.rs's.

use super::lost::*;
use super::*;

use serde_json::{Value, json};
use vodscribe_core::db::Vod;
use vodscribe_core::testkit::Gate;

use crate::testkit::{LetGo, Receiver, TestApp};

/// What Settings says deleted clips take.
fn size(app: &TestApp) -> u64 {
    app.invoke("held_clips_size", json!({})).unwrap().as_u64().unwrap()
}

/// Delete their files…, answered yes.
fn delete_files(app: &TestApp) -> Result<Value, Value> {
    app.invoke("delete_held_clips", json!({}))
}

fn delete(app: &TestApp, id: i64) {
    app.invoke("delete_clip", json!({ "id": id })).unwrap();
}

/// How many bytes `clip`'s file has.
fn bytes(clip: &Clip) -> u64 {
    std::fs::metadata(clip.file_path.as_deref().unwrap()).unwrap().len()
}

/// Nothing is counted, and Delete deletes nothing of `clip`.
fn left_alone(app: &TestApp, clip: &Clip, why: &str) {
    assert_eq!(size(app), 0, "{why}: counted");
    delete_files(app).unwrap();
    assert!(has_file(clip), "{why}: its file deleted");
    assert!(app.clip(clip.id).is_some(), "{why}: gone from the library");
}

/// What a clip whose video isn't on this computer takes is counted once it's
/// deleted, and no more once that's undone; again when it's redone. One whose
/// video is here keeps nothing.
#[test]
fn a_deleted_clips_file_is_counted_while_it_is_kept() {
    let app = TestApp::new();
    let (clip, vod) = clip_of_a_deleted_video(&app);
    let here = app.add_video_file("Day 4.mp4", 60.0);
    let other = app.make_clip(here.id, "0:10", "0:20");
    assert_eq!(size(&app), 0, "on their bars");
    delete(&app, other.id);
    assert_eq!(size(&app), 0, "one that can be made again");
    delete(&app, clip.id);
    assert_eq!(size(&app), bytes(&clip));
    undo(&app, "vod", vod.id);
    assert_eq!(size(&app), 0, "undone");
    redo(&app, &vod);
    assert_eq!(size(&app), bytes(&clip), "redone");
}

/// Deleted from Settings, such a file is gone, its clip with it, and nothing
/// is counted. Undo still brings the clip back, without a file, and it says
/// its video is gone; the delete is redone as any is.
#[test]
fn a_deleted_clip_whose_file_was_deleted_comes_back_saying_its_video_is_gone() {
    let app = TestApp::new();
    let (clip, vod) = clip_of_a_deleted_video(&app);
    delete(&app, clip.id);
    delete_files(&app).unwrap();
    gone_for_good(&app, &clip);
    assert_eq!(size(&app), 0);
    for _ in 0..2 {
        undo(&app, "vod", vod.id);
        assert_eq!(on_bar(&app, &vod), [clip.id]);
        let back = app.made(clip.id);
        assert_eq!((back.status, back.file_path.as_deref()), (ClipStatus::Error, None));
        assert!(back.error.as_deref().is_some_and(|e| e.starts_with("“Day 3” isn't where it was")), "{:?}", back.error);
        redo(&app, &vod);
        assert!(on_bar(&app, &vod).is_empty(), "the delete not redone");
        assert_eq!(size(&app), 0);
    }
    // Nothing left to delete: not an error.
    delete_files(&app).unwrap();
}

/// One of a site's VOD is made again when it's brought back.
#[test]
fn a_deleted_clip_whose_file_was_deleted_is_made_again_from_its_site() {
    let app = TestApp::new();
    let vod = a_talk(&app);
    let clip = app.make_clip(vod.id, "0:10", "0:20");
    delete(&app, clip.id);
    assert_eq!(size(&app), bytes(&clip));
    delete_files(&app).unwrap();
    gone_for_good(&app, &clip);
    undo(&app, "vod", vod.id);
    made_again(&app, &app.made(clip.id), &clip);
}

/// A name it was written from to an app that takes copies goes with the file.
#[test]
fn a_name_no_other_app_took_goes_with_the_file() {
    let app = TestApp::new();
    let (clip, _) = clip_of_a_deleted_video(&app);
    app.drag_out(&[clip.id]).unwrap();
    app.drags().last().let_go(LetGo::On(Receiver::taking_copies("Finder")));
    app.drag_ended();
    assert!(app.paths().clip_names(clip.id).exists(), "no name to delete");
    delete(&app, clip.id);
    assert_eq!(size(&app), bytes(&clip));
    delete_files(&app).unwrap();
    gone_for_good(&app, &clip);
}

/// A clip cut is held for its paste, not for undo: neither counted nor
/// deleted, and pasted after it has the file. Nor is one copied, then
/// deleted, till the next copy: that's a cut by hand.
#[test]
fn a_clip_cut_or_copied_keeps_its_file_for_the_paste() {
    for how in ["cut", "copied and deleted"] {
        let app = TestApp::new();
        let (clip, vod) = clip_of_a_deleted_video(&app);
        let held = marked(&clip);
        if how == "cut" {
            cut_out(&app, clip.id);
        } else {
            copy(&app, clip.id);
            delete(&app, clip.id);
        }
        left_alone(&app, &clip, how);
        has_back(&app.made(paste(&app, &vod)), &held);
    }
}

/// Once something else is copied, a clip cut is kept for undo alone: counted.
#[test]
fn a_clip_cut_is_counted_once_something_else_is_copied() {
    let app = TestApp::new();
    let vod = a_talk(&app);
    let (clip, other) = (app.make_clip(vod.id, "0:10", "0:20"), app.make_clip(vod.id, "0:30", "0:40"));
    cut_out(&app, clip.id);
    assert_eq!(size(&app), 0);
    copy(&app, other.id);
    app.threads_done();
    assert_eq!(size(&app), bytes(&clip));
}

/// A clip pasted from one that's deleted since, and not given its file yet,
/// still gets it, whatever is copied meanwhile.
#[test]
fn a_file_a_paste_still_waits_for_stays() {
    let app = TestApp::new();
    let vod = a_talk(&app);
    let (clip, other) = (app.make_clip(vod.id, "0:10", "0:20"), app.make_clip(vod.id, "0:30", "0:40"));
    let held = marked(&clip);
    let copying = Gate::new();
    app.holds_copies(&copying);
    copy(&app, clip.id);
    delete(&app, clip.id);
    let pasted = paste(&app, &vod);
    copying.reached();
    copy(&app, other.id);
    left_alone(&app, &clip, "a paste waits for it");
    copying.open();
    has_back(&app.made(pasted), &held);
    assert_eq!(size(&app), bytes(&clip), "the paste has its own");
}

/// A file another app was given stays with its clip, by a name of it or, where
/// the disk takes no hard links, itself: deleting it would free nothing, or
/// take it from that app's project.
#[test]
fn a_file_another_app_has_is_left_alone() {
    for hard_links in [true, false] {
        let app = TestApp::new();
        if !hard_links {
            app.takes_no_hard_links();
        }
        let (clip, _) = clip_of_a_deleted_video(&app);
        let given = app.dragged_out(&clip);
        delete(&app, clip.id);
        left_alone(&app, &clip, if hard_links { "by a name" } else { "itself" });
        assert!(given.is_file(), "hard links: {hard_links}: the other app's went");
    }
}

/// So is a name another app has of the file of a clip that went with its new
/// edit.
#[test]
fn a_name_another_app_has_of_a_clip_gone_with_its_edit_is_left_alone() {
    let app = TestApp::new();
    let (edit, clip) = new_edit_of_a_deleted_video(&app);
    app.invoke("show_clip", json!({ "id": clip.id })).unwrap();
    undo(&app, "edit", edit);
    assert!(app.clip(clip.id).is_none(), "its edit stayed");
    assert_eq!(size(&app), 0);
    delete_files(&app).unwrap();
    assert!(has_file(&clip));
    assert!(app.desktop().shown().pop().unwrap().is_file());
}

/// Nor is one a drag is handing out as it's deleted.
#[test]
fn a_file_being_dragged_is_left_alone_till_the_drag_ends() {
    let app = TestApp::new();
    let (clip, _) = clip_of_a_deleted_video(&app);
    let giving = app.state().clips.giving(&[clip.id]);
    delete(&app, clip.id);
    left_alone(&app, &clip, "dragged");
    drop(giving);
    assert_eq!(size(&app), bytes(&clip));
}

/// A clip on its bar keeps the make an undo may ask for, which is no deleted
/// clip's. Once the clip is deleted, that goes as well: undone, the clip is as
/// it can be made, and the undo before that says what's missing.
#[test]
fn a_make_kept_for_a_clips_undo_goes_only_once_the_clip_is_deleted() {
    let app = TestApp::new();
    let (clip, gone) = clip_of_two_videos_one_deleted(&app);
    let now = without_the_lost(&app, &clip, &gone);
    assert_eq!(size(&app), 0, "on its bar: counted");
    delete_files(&app).unwrap();
    assert!(has_file(&clip), "the make its undo asks for deleted");
    delete(&app, clip.id);
    assert_eq!(size(&app), bytes(&clip) + if has_file(&now) { bytes(&now) } else { 0 });
    delete_files(&app).unwrap();
    assert!(!has_file(&clip) && !has_file(&now), "a file left");
    assert_eq!(size(&app), 0);
    undo(&app, "vod", clip.vod_id);
    made_again(&app, &app.made(clip.id), &now);
    undo(&app, "edit", clip.id);
    let back = app.made(clip.id);
    assert_eq!(back.status, ClipStatus::Error);
    assert!(back.error.as_deref().is_some_and(|e| e.contains("“Day 4”")), "{:?}", back.error);
}

/// A new edit made for a clip of 0:20 to 0:30 of "Day 3", made on its bar, that
/// video deleted from this computer since; and the clip.
fn new_edit_of_a_deleted_video(app: &TestApp) -> (i64, Clip) {
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let edit = app.invoke("create_edit", json!({})).unwrap()["id"].as_i64().unwrap();
    let items = json!([{ "kind": "range", "vodId": vod.id, "start": 20.0, "end": 30.0 }]);
    app.invoke("put_in_edit", json!({ "editId": edit, "items": items, "bar": true })).unwrap();
    let clip = app.db().bar_clips(edit).unwrap()[0].id;
    let clip = app.made(clip);
    std::fs::remove_file(vod.source_path.as_deref().unwrap()).unwrap();
    (edit, clip)
}

/// The file of a clip that went with its new edit as that was undone is kept
/// for the redo, counted once however often it was, and deleted too: the redo
/// brings the edit and its clip back, the clip without a file.
#[test]
fn the_file_of_a_clip_gone_with_its_edit_is_counted_once_and_deleted() {
    let app = TestApp::new();
    let (edit, clip) = new_edit_of_a_deleted_video(&app);
    let id = clip.id;
    let takes = bytes(&clip);
    let redo = || app.invoke("redo", json!({ "view": { "kind": "edit", "id": edit } })).unwrap();
    for _ in 0..2 {
        undo(&app, "edit", edit);
        assert!(app.clip(id).is_none(), "its edit stayed");
        assert_eq!(size(&app), takes);
        redo();
        assert_eq!(app.made(id).status, ClipStatus::Ready);
        assert_eq!(size(&app), 0, "on its bar");
    }
    undo(&app, "edit", edit);
    delete_files(&app).unwrap();
    assert_eq!(size(&app), 0);
    assert!(app.in_homes(vodscribe_core::homes::Home::clips).is_empty(), "a file left");
    redo();
    let back = app.made(id);
    assert_eq!((back.shown, back.status, back.file_path), (true, ClipStatus::Error, None));
}

/// Such an edit that stays, the list of files to keep not written (a folder in
/// the way), still has its clip held: its file is counted and deleted once.
#[test]
fn the_file_of_a_clip_whose_edit_couldnt_go_is_counted_and_deleted_once() {
    let app = TestApp::new();
    let (edit, clip) = new_edit_of_a_deleted_video(&app);
    std::fs::create_dir_all(app.paths().replaced().with_extension("json.part").join("in the way")).unwrap();
    undo(&app, "edit", edit);
    assert!(app.clip(clip.id).is_some(), "its edit went");
    assert_eq!(size(&app), bytes(&clip));
    delete_files(&app).unwrap();
    gone_for_good(&app, &clip);
}

/// While the disk fails nothing is deleted, and it's said: a power cut could
/// put a clip back on its bar without its file, or take the paste that has a
/// copy of it.
#[test]
fn nothing_is_deleted_while_the_disk_fails() {
    use vodscribe_core::testkit::library::{Disk, disk_is};
    let app = TestApp::new();
    let (clip, _) = clip_of_a_deleted_video(&app);
    delete(&app, clip.id);
    disk_is(&app.paths(), Some(Disk::Failing));
    let said = delete_files(&app).unwrap_err();
    assert_eq!(said, json!("Nothing was deleted: VODscribe couldn't read or write your library."));
    assert!(has_file(&clip));
    disk_is(&app.paths(), None);
    delete_files(&app).unwrap();
    gone_for_good(&app, &clip);
}

/// Has the file at `path` refuse to be deleted till what this gives is
/// dropped: open in another program, or, where that's no matter, in a folder
/// that can't be written to.
#[cfg(windows)]
fn in_use(path: &Path) -> impl Drop + use<> {
    use std::os::windows::fs::OpenOptionsExt;
    struct Open(#[allow(dead_code)] std::fs::File);
    impl Drop for Open {
        fn drop(&mut self) {}
    }
    Open(std::fs::OpenOptions::new().read(true).share_mode(1).open(path).unwrap())
}

#[cfg(unix)]
fn in_use(path: &Path) -> impl Drop + use<> {
    use std::os::unix::fs::PermissionsExt;
    struct Locked(PathBuf);
    impl Drop for Locked {
        fn drop(&mut self) {
            std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
    }
    let folder = path.parent().unwrap().to_path_buf();
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o555)).unwrap();
    Locked(folder)
}

/// A file that can't be deleted is said, and the others go. Its clip is held
/// still: counted, back with its file when undone, and else gone at the next
/// start.
#[test]
fn a_file_that_cant_be_deleted_is_said_and_goes_at_the_next_start() {
    let app = TestApp::new();
    let (stays, vod) = clip_of_a_deleted_video(&app);
    let talk: Vod = a_talk(&app);
    let goes = app.make_clip(talk.id, "0:10", "0:20");
    delete(&app, stays.id);
    delete(&app, goes.id);
    let open = in_use(Path::new(stays.file_path.as_deref().unwrap()));
    let said = delete_files(&app).unwrap_err();
    let why = "One file couldn't be deleted. Another program may have it open. It goes when VODscribe next starts.";
    assert_eq!(said, json!(why));
    gone_for_good(&app, &goes);
    assert_eq!(size(&app), bytes(&stays));
    drop(open);
    undo(&app, "vod", vod.id);
    as_before(&app.made(stays.id), &stays);
    redo(&app, &vod);
    let open = in_use(Path::new(stays.file_path.as_deref().unwrap()));
    delete_files(&app).unwrap_err();
    drop(open);
    gone_for_good(&TestApp::on(app.quit()), &stays);
}
