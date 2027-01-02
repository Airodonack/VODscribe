//! The specs of "Delete all VODscribe data" as the page asks for it: the
//! listing, the word typed, the restart that does it, and what's said after.
//! Which files go and stay is core erase/tests.rs's.

use serde_json::json;
use tauri::Manager;

use crate::testkit::{Folder, LetGo, TestApp};

/// Everything asked to be deleted, as the page does once the word is typed;
/// the app has ended to start again, on the folder returned.
fn erase(app: TestApp) -> Folder {
    app.invoke("erase_everything", json!({ "word": "delete" })).unwrap();
    let (code, folder) = app.exited();
    assert_eq!(code, tauri::RESTART_EXIT_CODE, "it quit for good");
    folder
}

/// "it starts again as new" (core erase.rs): after the restart the library
/// is empty, the settings are the defaults, the speech model is to be set up
/// again, and the page is told once; the start after deletes nothing.
#[test]
fn everything_deleted_the_app_starts_as_new() {
    let app = TestApp::new();
    app.worker();
    let vod = app.add_video_file("Holiday.mp4", 60.0);
    let own = std::path::PathBuf::from(vod.source_path.unwrap());
    let clip = app.make_clip(vod.id, "0:10", "0:20");
    let file = std::path::PathBuf::from(clip.file_path.unwrap());
    let mut settings = app.invoke("get_settings", json!({})).unwrap();
    let as_new = settings.clone();
    settings["theme"] = json!("dark");
    app.invoke("set_settings", json!({ "settings": settings })).unwrap();
    let listed = app.invoke("erase_listing", json!({})).unwrap();
    assert_eq!((&listed["vods"], &listed["clips"], &listed["given"]), (&json!(1), &json!(1), &json!(0)));

    let app = TestApp::on(erase(app));
    let gone = json!({ "deleted": true, "begun": true, "note": null, "left": [], "stays": [], "web": false });
    assert_eq!(app.invoke("erase_outcome", json!({})).unwrap(), gone);
    assert_eq!(app.invoke("erase_outcome", json!({})).unwrap(), json!(null), "told twice");
    assert_eq!(app.invoke("list_vods", json!({})).unwrap(), json!([]));
    assert_eq!(app.invoke("get_settings", json!({})).unwrap(), as_new);
    assert!(app.invoke("transcription_needs", json!({})).unwrap().is_object(), "the speech model stayed");
    assert!(!file.exists(), "the clip's file stayed");
    assert!(own.is_file(), "the user's own video went");

    let added = app.add_video_file("Birthday.mp4", 60.0);
    let app = TestApp::on(app.quit());
    assert_eq!(app.invoke("erase_outcome", json!({})).unwrap(), json!(null));
    assert!(app.db().vod(added.id).unwrap().is_some(), "the new library went at the next start");
}

/// "nothing else asks for everything to be deleted" (erase.rs `WORD`):
/// without the word typed it's refused, and a restart deletes nothing.
#[test]
fn without_the_word_nothing_goes() {
    let app = TestApp::new();
    let vod = app.add_video_file("Holiday.mp4", 60.0);
    for word in ["", "Delete everything", "delete "] {
        app.invoke("erase_everything", json!({ "word": word })).unwrap_err();
    }
    let app = TestApp::on(app.quit());
    assert_eq!(app.invoke("erase_outcome", json!({})).unwrap(), json!(null));
    assert!(app.db().vod(vod.id).unwrap().is_some());
}

/// "One inside the app's own folders has to be moved out first" (core
/// erase.rs): the start that deletes goes on to tidy those folders for a
/// library that doesn't have it any more. Refused, nothing goes; moved out,
/// it stays, after the starts' own tidying too.
#[test]
fn a_video_added_inside_the_apps_folders_isnt_lost() {
    let app = TestApp::new();
    let vod = app.add_video_file("Holiday.mp4", 60.0);
    let own = std::path::PathBuf::from(vod.source_path.unwrap());
    let media = app.paths().shared().media();
    std::fs::create_dir_all(&media).unwrap();
    let inside = vodscribe_core::testkit::library::add_file(
        &app.db(),
        &media,
        "71.mp4",
        &vodscribe_core::testkit::Media::video(60.0),
    );
    let inside = std::path::PathBuf::from(inside.source_path.unwrap());
    let refused = app.invoke("erase_everything", json!({ "word": "delete" })).unwrap_err();
    assert!(refused.as_str().unwrap().contains(&vodscribe_core::tools::shown(&inside)), "{refused}");
    assert_eq!(app.invoke("list_vods", json!({})).unwrap().as_array().unwrap().len(), 2, "something went");
    assert!(inside.is_file());

    let moved = own.with_file_name("71.mp4");
    std::fs::rename(&inside, &moved).unwrap();
    let app = TestApp::on(erase(app));
    let app = TestApp::on(app.quit());
    assert!(own.is_file() && moved.is_file());
    drop(app);
}

/// "Any other file stays" (core erase.rs), after the starts' own tidying
/// too; it's said at each start till it's been seen, and its folder opens,
/// no other.
#[test]
fn a_file_never_added_stays_and_is_said_till_seen() {
    let app = TestApp::new();
    app.add_video_file("Holiday.mp4", 60.0);
    let mine = app.paths().shared().media().join("Trip").join("01.mp4");
    std::fs::create_dir_all(mine.parent().unwrap()).unwrap();
    std::fs::write(&mine, "the user's").unwrap();
    let listed = app.invoke("erase_listing", json!({})).unwrap();
    let named = vodscribe_core::tools::shown(&mine);
    assert_eq!(listed["others"][0]["path"], json!(named));

    let app = TestApp::on(erase(app));
    let app = TestApp::on(app.quit());
    let outcome = app.invoke("erase_outcome", json!({})).unwrap();
    assert_eq!((&outcome["deleted"], &outcome["stays"][0]["path"]), (&json!(true), &json!(named)));
    app.invoke("open_erased", json!({ "path": named })).unwrap();
    app.invoke("open_erased", json!({ "path": "/" })).unwrap_err();
    assert_eq!(app.desktop().opened(), [mine.parent().unwrap()]);
    app.invoke("erase_seen", json!({})).unwrap();

    let app = TestApp::on(app.quit());
    assert_eq!(app.invoke("erase_outcome", json!({})).unwrap(), json!(null));
    assert!(mine.is_file(), "it went at a start");
}

/// While a clip is dragged to another app, which may be given its file any
/// moment (`clips::Cutter::giving`), it's refused.
#[test]
fn while_a_clip_is_dragged_out_its_refused() {
    let app = TestApp::new();
    let vod = app.add_video_file("Holiday.mp4", 60.0);
    let clip = app.make_clip(vod.id, "0:10", "0:20");
    app.drag_out(&[clip.id]).unwrap();
    app.invoke("erase_everything", json!({ "word": "delete" })).unwrap_err();
    app.drags().last().let_go(LetGo::Nowhere);
    app.drag_ended();
    let app = TestApp::on(app.quit());
    assert!(app.db().vod(vod.id).unwrap().is_some());
}

/// The file a clip had before a piece whose video is gone was taken out of it,
/// kept for an undo (files.rs `ForUndo`), is in no clip, and goes too: core
/// erase.rs reads the list of those as this app writes it (`Replaced`).
#[test]
fn a_clips_file_kept_for_an_undo_goes() {
    let app = TestApp::new();
    let (here, gone) = (app.add_video_file("Holiday.mp4", 60.0), app.add_video_file("Birthday.mp4", 60.0));
    let clip = app.make_clip(here.id, "0:10", "0:20").id;
    app.invoke("add_range_to_edit", json!({ "editId": clip, "vodId": gone.id, "start": 5.0, "end": 8.0 })).unwrap();
    let file = std::path::PathBuf::from(app.made(clip).file_path.unwrap());
    std::fs::remove_file(gone.source_path.unwrap()).unwrap();
    let lost = app.db().edit_pieces(clip).unwrap()[1].id;
    app.invoke("remove_piece", json!({ "id": lost })).unwrap();
    app.made(clip);
    assert!(file.is_file(), "not kept");
    let app = TestApp::on(erase(app));
    assert!(!file.exists(), "left for good, in no clip");
    drop(app);
}

/// Listing what would go changes nothing: a restart deletes nothing.
#[test]
fn listing_what_would_go_deletes_nothing() {
    let app = TestApp::new();
    let vod = app.add_video_file("Holiday.mp4", 60.0);
    app.invoke("erase_listing", json!({})).unwrap();
    let app = TestApp::on(app.quit());
    assert!(app.db().vod(vod.id).unwrap().is_some());
}

/// A clip dragged to another app stays where that app was given it, after
/// the start's own tidying too.
#[test]
fn a_clip_another_app_has_stays() {
    let app = TestApp::new();
    let vod = app.add_video_file("Holiday.mp4", 60.0);
    let clip = app.make_clip(vod.id, "0:10", "0:20");
    let given = app.dragged_out(&clip);
    let app = TestApp::on(erase(app));
    assert!(given.is_file(), "the file another app was given went");
    let app = TestApp::on(app.quit());
    assert!(given.is_file(), "it went at the start after");
    drop(app);
}

/// While what couldn't be deleted is tried again, which waits for the library
/// as long as a write has it, the page's asking how it went, or saying it was
/// seen, doesn't stop the window (erase.rs `erase_outcome`: "Off the window's
/// thread").
#[test]
fn the_window_goes_on_while_a_delete_is_tried_again() {
    let app = TestApp::new();
    for asks in ["erase_outcome", "erase_seen"] {
        let trying = app.handle().state::<super::Erased>();
        let trying = trying.0.lock().unwrap();
        assert!(app.leaves_the_window_free(asks, || drop(trying)), "{asks} stops the window");
    }
}
