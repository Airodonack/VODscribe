//! Rows of the library dragged out of the window as their files:
//! `drag_entries`.

use std::path::PathBuf;

use serde_json::json;
use vodscribe_core::db::ClipStatus;
use vodscribe_core::testkit::{Media, eventually};

use crate::testkit::{LetGo, Receiver, TestApp};

/// "Best of", an edit of ten seconds of VOD `vod`, rendered: its id.
fn rendered_edit(app: &TestApp, vod: i64) -> i64 {
    let id = app.edit_of(&[(vod, 10.0, 20.0)]);
    app.invoke("render_edit_now", json!({ "id": id })).unwrap();
    eventually("the edit rendered", || {
        let edits = app.invoke("list_edits", json!({})).unwrap();
        edits.as_array().unwrap().iter().any(|e| e["id"] == id && e["status"] == "ready")
    });
    id
}

/// VODs and edits picked go out in one drag, in their order: a VOD as the
/// user's own file, which stays as it was, an edit under its title
/// (vods.rs, the doc comment of `drag_entries`: "a VOD's own file where the
/// user keeps it …, an edit's rendered video under its title").
#[test]
fn rows_dragged_out_give_the_users_own_files_and_rendered_edits_in_order() {
    let app = TestApp::new();
    let (one, two) = (app.add_video_file("Day 1.mp4", 60.0), app.add_video_file("Day 2.mp4", 60.0));
    let edit = rendered_edit(&app, one.id);
    let own: Vec<PathBuf> = [&two, &one].map(|vod| PathBuf::from(vod.source_path.clone().unwrap())).into();
    let was: Vec<_> = own.iter().map(|file| std::fs::read(file).unwrap()).collect();

    let rows = [format!("vod:{}", two.id), format!("edit:{edit}"), format!("vod:{}", one.id)];
    assert_eq!(app.drag_out_rows(&rows), Ok(json!(true)), "the drag didn't begin");
    let drag = app.drags().last();
    assert_eq!(drag.names(), ["Day 2.mp4", "Best of.mp4", "Day 1.mp4"]);
    drag.let_go(LetGo::On(Receiver::taking_files("Kdenlive")));
    let ended = app.drag_ended();
    assert_eq!((&ended["drag"], &ended["delivered"]), (&json!(1), &json!(true)), "{ended}");
    let given = drag.given();
    assert_eq!([&given[0], &given[2]], [&own[0], &own[1]], "not the user's own files");
    assert!(given[1].starts_with(app.paths().clip_names(edit)), "the edit went as {:?}", given[1]);
    let is: Vec<_> = own.iter().map(|file| std::fs::read(file).unwrap()).collect();
    assert_eq!(is, was, "a file of the user's changed");

    // The other app's now: it stays when the edit goes (edits.rs `taken`).
    app.invoke("delete_edit", json!({ "id": edit })).unwrap();
    assert!(given[1].is_file(), "the video another app took went with its edit");
}

/// One of the user's own files makes the whole drag a copy only, so macOS
/// never offers what Finder takes as a move; edits alone go as one edit does
/// (dragndrop-source, the doc comment of `Item::only_copied`: "a receiver may
/// take a copy and nothing else: one such makes the whole drag so").
#[test]
fn a_users_own_file_is_offered_as_a_copy_only() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 1.mp4", 60.0);
    let edit = rendered_edit(&app, vod.id);
    let only_copied = |rows: &[String]| {
        app.drag_out_rows(rows).unwrap();
        let drag = app.drags().last();
        drag.let_go(LetGo::CalledOff);
        app.drag_ended();
        drag.only_copied()
    };
    let (own, rendered) = (format!("vod:{}", vod.id), format!("edit:{edit}"));
    assert!(only_copied(&[rendered.clone(), own]), "the user's own file could be moved");
    assert!(!only_copied(&[rendered]), "VLC would refuse the edit");
}

/// An edit with a render under way, or failed, isn't dragged out as the
/// video it had before (edits.rs, the doc comment of `linked_out`: "with a
/// render under way or failed, its file is the one before").
#[test]
fn an_edit_not_rendered_now_does_not_go_out_as_its_video_before() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 1.mp4", 60.0);
    let edit = rendered_edit(&app, vod.id);
    for status in [ClipStatus::Cutting, ClipStatus::Error] {
        app.db().set_edit_render(edit, status, None, None, None).unwrap();
        let why = app.drag_out_rows(&[format!("edit:{edit}")]).unwrap_err();
        assert!(why.as_str().unwrap().starts_with("“Best of” can't be dragged out."), "{why}");
    }
    assert_eq!(app.drags().begun(), 0, "a drag began");
}

/// An edit goes by its video's own extension, whatever clips are made in now
/// (clips.rs, the doc comment of `drag_name`: "With its file's extension if
/// it's made").
#[test]
fn an_edit_goes_out_with_its_own_extension_once_the_format_changed() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 1.mp4", 60.0);
    let edit = rendered_edit(&app, vod.id);
    app.invoke("set_settings", json!({ "settings": { "clip_codec": "dnxhr", "clip_quality": "proxy" } })).unwrap();
    app.drag_out_rows(&[format!("edit:{edit}")]).unwrap();
    let drag = app.drags().last();
    assert_eq!(drag.names(), ["Best of.mp4"]);
    drag.let_go(LetGo::CalledOff);
    app.drag_ended();
}

/// On a disk that takes no hard links, an edit goes out as its own file, no
/// copy written, and stays when the edit goes (edits.rs, the doc comment of
/// `linked_out`: "never a copy").
#[test]
fn an_edit_goes_out_as_its_own_file_where_the_disk_takes_no_links() {
    let app = TestApp::new();
    app.takes_no_hard_links();
    let vod = app.add_video_file("Day 1.mp4", 60.0);
    let edit = rendered_edit(&app, vod.id);
    app.drag_out_rows(&[format!("edit:{edit}")]).unwrap();
    let drag = app.drags().last();
    assert_eq!(drag.names(), ["Best of.mp4"]);
    drag.let_go(LetGo::On(Receiver::taking_files("Kdenlive")));
    app.drag_ended();
    assert_eq!(drag.given(), [app.paths().clip_make(edit, 1, "mp4")], "not its own file");
    assert!(!app.paths().clip_names(edit).exists(), "a copy was written");
    app.invoke("delete_edit", json!({ "id": edit })).unwrap();
    assert!(drag.given()[0].is_file(), "the video another app took went with its edit");
}

/// Called off, an edit's name goes with the edit, as no app took it
/// (edits.rs `handed_out`: "Noted as handed out once another app has it").
#[test]
fn rows_dragged_out_and_called_off_leave_nothing_of_a_deleted_edit() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 1.mp4", 60.0);
    let edit = rendered_edit(&app, vod.id);
    app.drag_out_rows(&[format!("edit:{edit}")]).unwrap();
    app.drags().last().let_go(LetGo::CalledOff);
    assert_eq!(app.drag_ended()["delivered"], false);
    app.invoke("delete_edit", json!({ "id": edit })).unwrap();
    let names = std::fs::read_dir(app.paths().clip_names(edit)).map(|d| d.count()).unwrap_or(0);
    assert_eq!(names, 0, "a name no app took stayed");
}

/// One row with no file to give, and none go: a site's VOD, also with its
/// video kept (the app's own, deleted by Delete video), an edit not
/// rendered, a file moved away, one that's no video or sound (vods.rs, the doc comments of `drag_entries`:
/// "All of them or, if one has no file to give …, none, saying so", and
/// `file_to_give`: "the user's own media file", "None for a video the app
/// keeps itself").
#[test]
fn rows_with_no_file_to_give_begin_no_drag() {
    let app = TestApp::new();
    let own = app.add_video_file("Day 1.mp4", 60.0);
    let kept = app.add_site_vod("peertube", "abc", "Their stream", 60.0);
    let file = app.paths().source_video(kept.id, "mp4");
    Media::video(60.0).write(&file);
    app.db().set_media_path(kept.id, Some(&file.to_string_lossy())).unwrap();
    let edit = app.edit_of(&[(own.id, 10.0, 20.0)]);
    let refused = |rows: &[&str]| {
        let rows: Vec<String> = rows.iter().map(|row| row.to_string()).collect();
        app.drag_out_rows(&rows).unwrap_err().as_str().unwrap().to_string()
    };

    let (own_row, kept_row, edit_row) = (format!("vod:{}", own.id), format!("vod:{}", kept.id), format!("edit:{edit}"));
    let why = refused(&[&own_row, &kept_row]);
    assert_eq!(why, "“Their stream” can't be dragged out. Only your own files and rendered edits can.");
    assert!(refused(&[&edit_row]).starts_with("“Best of” can't be dragged out."));
    assert!(refused(&[&own_row, &kept_row, &edit_row]).starts_with("2 of these can't be dragged out."));
    let program = app.add_file("setup.exe", &Media::video(60.0));
    assert!(refused(&[&format!("vod:{}", program.id)]).starts_with("“setup” can't be dragged out."));
    std::fs::remove_file(own.source_path.unwrap()).unwrap();
    assert!(refused(&[&own_row]).starts_with("“Day 1”"));
    assert!(refused(&["vod:x"]).starts_with("Nothing named"));
    assert_eq!(app.drags().begun(), 0, "a drag began");
}
