//! A file received from another app's drop (receive.rs) as a VOD of the
//! library (vods.rs): what it plays and is clipped from, and what goes with
//! it when it's removed or the app is killed as it's put in its place. Each
//! drop is the kit's (`TestApp::drop_files`), given whole.
//!
//! Stated elsewhere, not repeated: a file received lands as a VOD of its own,
//! kept under its VOD's id and opened (receive/tests.rs
//! `a_file_received_whole_is_added_as_a_vod_kept_in_the_library_and_opened`);
//! a second under the same name is another VOD (vods/tests/adding.rs
//! `a_second_file_received_under_the_same_name_is_a_new_vod`); one whose app
//! was killed before it was moved, both the row and the file where it
//! arrived, stays its VOD's (tests/start.rs
//! `at_start_files_a_quit_left_being_received_go`).

use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use vodscribe_core::db::Vod;
use vodscribe_core::testkit::{Media, eventually};

use crate::testkit::{LetGo, TestApp, near};

/// A minute of video dropped as `name`, with no path on this computer, and
/// received whole: the VOD the page is told to open.
fn received(app: &TestApp, name: &str) -> Vod {
    let told = app.heard("received").len();
    let mut file = app.drop_files(&[(name, None)]).remove(0);
    file.give(&Media::video(60.0).to_bytes()).unwrap();
    file.whole();
    eventually("the page told of it", || app.heard("received").len() > told);
    let opened = app.heard("received")[told].clone();
    assert_eq!(opened["kind"], "open", "{opened}");
    app.db().vod(opened["vod"].as_i64().unwrap()).unwrap().expect("the VOD it opens")
}

/// Where the library keeps VOD `vod`'s received file.
fn kept(app: &TestApp, vod: &Vod) -> PathBuf {
    app.paths().source_received(vod.id, "mp4")
}

/// Remove on VOD `id`'s row, and its erasure waited for.
fn remove(app: &TestApp, id: i64) {
    assert_eq!(app.invoke("delete_vod", json!({ "id": id })), Ok(Value::Null), "not removed");
    app.erasures_done();
}

/// The titles of the library's VODs.
fn titles(app: &TestApp) -> Vec<String> {
    app.db().vods().unwrap().into_iter().map(|v| v.info.title).collect()
}

/// Edit `id`'s pieces as its view shows them.
fn pieces(app: &TestApp, id: i64) -> Vec<Value> {
    app.invoke("get_edit", json!({ "id": id })).unwrap()["pieces"].as_array().unwrap().clone()
}

/// Whether `media` is a cut of the file at `path`, from second `at` of it.
fn cut_of(media: &Media, path: &Path, at: f64) -> bool {
    media.cut_from.as_ref().is_some_and(|(from, its)| Path::new(from) == path && near(*its, at))
}

/// A received file plays in the app's player, from the library's copy of it
/// (CHANGELOG.md, 0.7.2, "Drop in videos from zips and apps.": it "is copied
/// into VODscribe … and opens once it's in"; vods.rs `add_received`: added "as
/// a file dropped on the window is").
#[test]
fn a_received_file_plays_from_the_librarys_copy() {
    let app = TestApp::new();
    app.with_screen();
    let vod = received(&app, "Day 3.mp4");
    let opened = app.invoke("player_open", json!({ "id": vod.id, "at": 10.0, "play": false })).unwrap();
    assert_eq!(opened["duration"], 60.0);
    assert_eq!(app.screen().frame_shown(), 300, "the frame at 0:10");
}

/// A clip of a received file is its stretch of the library's copy, dragged
/// out under the name the file came with (vods.rs `add_received`: added "as a
/// file dropped on the window is"; clips.rs `drag_name`: "a clip its VOD's
/// date, title and range").
#[test]
fn a_clip_of_a_received_file_is_its_stretch_under_the_name_it_came_with() {
    let app = TestApp::new();
    let vod = received(&app, "Day 3.mp4");
    let clip = app.make_clip(vod.id, "0:10", "0:20");
    let media = app.clip_media(&clip);
    assert!(cut_of(&media, &kept(&app, &vod), 10.0) && near(media.duration, 10.0), "made as {media:?}");
    app.drag_out(&[clip.id]).unwrap();
    let drag = app.drags().last();
    assert_eq!(drag.names(), ["Day 3 00h00m10.000s-00h00m20.000s.mp4"]);
    drag.let_go(LetGo::CalledOff);
    app.drag_ended();
}

/// A received file is erased with its VOD, the only one the app deletes: a
/// file of the user's own, added where it is, stays when its VOD is removed
/// (core db.rs `Vod::received`: "Its file is the app's own copy, received
/// from another app's drop …, deleted with it"; vods.rs `add_files`: files
/// are "played and transcribed in place and never modified").
#[test]
fn a_received_file_is_erased_with_its_vod_and_the_users_own_file_stays() {
    let app = TestApp::new();
    let theirs = app.add_video_file("Day 4.mp4", 60.0);
    let vod = received(&app, "Day 3.mp4");
    let copy = kept(&app, &vod);
    assert!(copy.is_file());
    remove(&app, vod.id);
    remove(&app, theirs.id);
    assert!(!copy.exists(), "the library's copy stayed");
    assert!(Path::new(theirs.source_path.as_deref().unwrap()).is_file(), "the user's own file was deleted");
}

/// A received file whose VOD is removed while an edit uses it stays, the
/// edit's piece no hole, through a start too, and goes once nothing uses it
/// (vods.rs `delete_vod`: "What other clips use of it stays, a source only,
/// until nothing does"; receive.rs `tidy`: at the start only "a file in
/// `received` that no VOD has" goes).
#[test]
fn a_received_file_an_edit_uses_stays_until_nothing_uses_it() {
    let app = TestApp::new();
    let vod = received(&app, "Day 3.mp4");
    let copy = kept(&app, &vod);
    let edit = app.edit_of(&[(vod.id, 10.0, 20.0)]);
    remove(&app, vod.id);
    assert!(copy.is_file(), "erased while the edit uses it");
    let app = TestApp::on(app.quit());
    app.erasures_done();
    assert!(copy.is_file(), "taken for a leftover at the start");
    assert_eq!(pieces(&app, edit)[0]["hole"], false);
    app.invoke("delete_edit", json!({ "id": edit })).unwrap();
    let app = TestApp::on(app.quit());
    app.erasures_done();
    assert!(!copy.exists(), "kept once nothing used it");
    assert!(app.db().vod(vod.id).unwrap().is_none(), "its VOD is still there");
}

/// A received file removed with its video leaves only the stretch an edit
/// uses, cut from the library's copy, which goes (vods.rs `delete_vod`: "With
/// `delete_video`, it's erased now: first each stretch other clips use is
/// realized"; CHANGELOG.md, 0.5.0: "Removed with its video, only the
/// stretches the edits use are kept, as videos of their own, and the rest is
/// erased at once").
#[test]
fn a_received_file_removed_with_its_video_leaves_only_the_stretch_an_edit_uses() {
    let app = TestApp::new();
    let vod = received(&app, "Day 3.mp4");
    let copy = kept(&app, &vod);
    let edit = app.edit_of(&[(vod.id, 40.0, 50.0)]);
    assert_eq!(app.invoke("delete_vod", json!({ "id": vod.id, "deleteVideo": true })), Ok(Value::Null));
    assert!(!copy.exists(), "the library's copy stayed");
    let piece = pieces(&app, edit).remove(0);
    assert_eq!(piece["hole"], false);
    let file = app.db().playable_path(piece["vod_id"].as_i64().unwrap()).unwrap().expect("the stretch's video");
    let media = Media::read(Path::new(&file)).expect("the stretch's video");
    assert!(cut_of(&media, &copy, 40.0) && near(media.duration, 10.0), "kept as {media:?}");
}

/// A received file that couldn't be moved to its place, another file being
/// there, plays where it arrived, and removed with its video it's erased all
/// the same, not in the library again at the next start (vods.rs
/// `add_received`: "it's erased with its VOD (`erase_source`)"; `add_local`:
/// "Never over another file (one a VOD has, or an older VOD's leftover)").
#[test]
#[ignore = "disagreement: a received file still where it arrived isn't erased with its video, and the next start adds it again"]
fn a_received_file_left_where_it_arrived_is_erased_with_its_video() {
    let app = TestApp::new();
    let before = received(&app, "Day 3.mp4");
    // Files in the way of the next VOD's, whichever id it gets.
    for id in before.id + 1..before.id + 10 {
        std::fs::write(app.paths().source_received(id, "mp4"), b"another's").unwrap();
    }
    let vod = received(&app, "Day 4.mp4");
    let arrived = app.paths().received_incoming().join("Day 4.mp4");
    assert!(arrived.is_file(), "moved over another file");
    assert_eq!(app.invoke("delete_vod", json!({ "id": vod.id, "deleteVideo": true })), Ok(Value::Null));
    let left = arrived.exists();
    let app = TestApp::on(app.quit());
    assert_eq!(
        (left, titles(&app)),
        (false, vec!["Day 3".to_string()]),
        "whether its file was left, and the VODs since"
    );
}

/// The app started again on `app`'s library, killed while VOD `vod`'s
/// received file was put in its place: the file there, the library still
/// naming where it arrived, as `Db::add_received` left it. Where it arrived
/// it's still under its first name too, if `both` (receive.rs `rename_new`:
/// "A second name, then the first one gone").
fn killed_putting_in_place(app: TestApp, vod: &Vod, name: &str, both: bool) -> TestApp {
    app.threads_done();
    let arrived = app.paths().received_incoming().join(name);
    if both {
        std::fs::hard_link(kept(&app, vod), &arrived).unwrap();
    }
    app.db().set_source_path(vod.id, &arrived.to_string_lossy()).unwrap();
    TestApp::on(app.kill())
}

/// A received file the app was killed putting in its place, moved and the
/// library not yet told, is still its VOD's at the next start, not taken for
/// a leftover (core library.rs `place`: "Moved before, the row not yet changed
/// (a crash between the two)"; receive.rs `tidy`: only "a file in `received`
/// that no VOD has" goes, "after `library::settle`").
#[test]
fn a_received_file_moved_as_the_app_was_killed_is_still_its_vods() {
    let app = TestApp::new();
    let vod = received(&app, "Day 3.mp4");
    let app = killed_putting_in_place(app, &vod, "Day 3.mp4", false);
    let after = app.db().vod(vod.id).unwrap().expect("its VOD");
    assert!(after.received, "no longer the app's own copy, deleted with its VOD");
    assert_eq!(after.source_path.as_deref().map(Path::new), Some(&*kept(&app, &vod)));
    assert!(kept(&app, &vod).is_file(), "its file went");
}

/// A received file the app was killed putting in its place, under both its
/// names, was added already: the next start doesn't add it again (receive.rs
/// `take_up`: "adds each file received whole that a quit (or a crash) stopped
/// before it was added").
#[test]
#[ignore = "disagreement: killed between a received file's new name and its old one's removal, it's added twice"]
fn a_received_file_linked_as_the_app_was_killed_is_not_added_again() {
    let app = TestApp::new();
    let vod = received(&app, "Day 3.mp4");
    let app = killed_putting_in_place(app, &vod, "Day 3.mp4", true);
    assert_eq!(titles(&app), ["Day 3"], "added again");
}
