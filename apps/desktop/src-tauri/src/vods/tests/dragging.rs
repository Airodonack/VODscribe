//! Rows of the library, or the VOD in the player, dragged out of the window
//! as their files: `drag_entries`; and what of a VOD's video stays with the
//! app it went to once it's deleted.

use std::path::PathBuf;

use serde_json::{Value, json};
use vodscribe_core::db::ClipStatus;
use vodscribe_core::testkit::{Media, eventually, library};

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
/// user keeps it …, an edit's rendered video under its own").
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

/// Called off, an edit's name goes with the edit, as no app took it (edits.rs
/// `handed_out`: "or once another app has it").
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

/// A site's VOD titled `title`, its video downloaded: its id and the video.
fn downloaded(app: &TestApp, title: &str) -> (i64, PathBuf) {
    let vod = app.add_site_vod("peertube", &title.to_lowercase(), title, 60.0).id;
    (vod, download(app, vod, 60.0))
}

/// VOD `vod`'s video, `seconds` long, downloaded and recorded.
fn download(app: &TestApp, vod: i64, seconds: f64) -> PathBuf {
    let video = app.paths().source_video(vod, "mp4");
    std::fs::create_dir_all(video.parent().unwrap()).unwrap();
    Media::video(seconds).write(&video);
    app.db().set_media_path(vod, Some(&video.to_string_lossy())).unwrap();
    video
}

/// VODs `vods` dragged out in one drag and let go `to`, over: the files the
/// app they were let go on was given.
fn dragged_out(app: &TestApp, vods: &[i64], to: LetGo) -> Vec<PathBuf> {
    let rows: Vec<String> = vods.iter().map(|id| format!("vod:{id}")).collect();
    assert_eq!(app.drag_out_rows(&rows), Ok(json!(true)), "the drag didn't begin");
    let drag = app.drags().last();
    drag.let_go(to);
    app.drag_ended();
    drag.given()
}

/// On an app that takes the files themselves, by their paths.
fn on_an_editor() -> LetGo {
    LetGo::On(Receiver::taking_files("Kdenlive"))
}

/// A downloaded VOD goes out as a file named for its title, the video itself
/// under a second name and no copy of it; once an app has it, it stays when
/// the video is deleted, whichever way, with the user not told of it
/// (videos.rs `linked_out`: "by a hard link …, so a video of any length goes
/// at once"; `taken`).
#[test]
fn a_downloaded_vod_goes_out_under_its_title_and_stays_with_the_app_it_went_to() {
    for way in ["delete_video", "delete_all_videos", "delete_vod"] {
        let app = TestApp::new();
        let (vod, video) = downloaded(&app, "Day 1: the start");
        let whole = std::fs::read(&video).unwrap();
        let given = dragged_out(&app, &[vod], on_an_editor()).remove(0);
        assert_eq!(app.drags().last().names(), ["Day 1 the start.mp4"]);
        assert_eq!(given, app.paths().given_names(vod).join("Day 1 the start.mp4"));
        assert!(!app.drags().last().only_copied(), "VLC would refuse it");
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let file = |path: &PathBuf| std::fs::metadata(path).unwrap().ino();
            assert_eq!(file(&given), file(&video), "a copy was written");
        }
        // Again, it goes by the same name.
        assert_eq!(dragged_out(&app, &[vod], on_an_editor()), std::slice::from_ref(&given));
        let args = match way {
            "delete_video" => json!({ "id": vod }),
            "delete_vod" => json!({ "id": vod, "deleteVideo": true }),
            _ => json!({}),
        };
        let answer = app.invoke(way, args).unwrap();
        app.erasures_done();
        assert!(!video.exists(), "{way}: the video stays");
        match way {
            "delete_all_videos" => assert_eq!(answer, all_but(1)),
            _ => assert_eq!(answer, Value::Null),
        }
        let app = TestApp::on(app.quit());
        app.erasures_done();
        assert_eq!(std::fs::read(&given).unwrap(), whole, "{way}: the file another app has went");
    }
}

/// A video another app was given as the library refused to note so (its disk
/// full) stays once it's deleted later: it's noted when the library takes that
/// (clips.rs `note_given`: "Not taken by the library (its disk full, say), it's
/// noted again till it is").
#[test]
fn a_video_given_as_the_library_refused_to_note_it_stays_once_deleted_later() {
    for links in [true, false] {
        let app = TestApp::new();
        if !links {
            app.takes_no_hard_links();
        }
        let (vod, _) = downloaded(&app, "Their stream");
        let refusing = library::refuses(&app.paths().db(), "UPDATE OF video_given ON vods");
        let given = dragged_out(&app, &[vod], on_an_editor()).remove(0);
        assert!(refusing.tried(), "not noted at all");
        refusing.takes();
        eventually("it's noted", || app.db().video_given(vod).unwrap().is_some());
        app.invoke("delete_video", json!({ "id": vod })).unwrap();
        assert!(given.is_file(), "the file another app has went (links: {links})");
    }
}

/// What the page is told before it asks whether to delete videos, as it gives
/// it back with the answer.
fn told(app: &TestApp) -> Value {
    app.invoke("given_videos", json!({})).unwrap()
}

/// Delete video on VOD `vod` (`all`: Delete all videos), the user told `told`.
fn delete(app: &TestApp, vod: i64, all: bool, told: &Value) -> Value {
    let (command, args) = if all {
        ("delete_all_videos", json!({ "told": told }))
    } else {
        ("delete_video", json!({ "id": vod, "told": told }))
    };
    app.invoke(command, args).unwrap()
}

/// What Delete all videos answers with `given` videos left for other apps.
fn all_but(given: usize) -> Value {
    json!({ "stopping": 0, "coming": 0, "unkept": 0, "given": given })
}

/// The user told that another app was given it, a video goes with the name it
/// was given by, or as the file itself, and its space is freed; that app's own
/// copy and a VOD's video no app was given aren't told of (vods.rs
/// `delete_video`: "One another app was given goes too if the user was `told`
/// of it"; videos.rs `delete_all_videos`).
#[test]
fn a_given_video_goes_with_its_names_once_the_user_was_told() {
    for (all, links) in [(false, true), (false, false), (true, true), (true, false)] {
        let app = TestApp::new();
        if !links {
            app.takes_no_hard_links();
        }
        let (vod, video) = downloaded(&app, "Their stream");
        let (other, _) = downloaded(&app, "Another");
        assert_eq!(told(&app)["vods"], json!([]));
        let given = dragged_out(&app, &[vod], on_an_editor()).remove(0);
        dragged_out(&app, &[other], LetGo::On(Receiver::taking_copies("Explorer")));
        let told = told(&app);
        assert_eq!(told["vods"], json!([vod]), "all: {all}, links: {links}");
        let answer = delete(&app, vod, all, &told);
        assert_eq!(answer, if all { all_but(0) } else { Value::Null });
        assert!(!given.exists() && !video.exists(), "its space isn't freed (all: {all}, links: {links})");
        assert!(!app.paths().given_names(vod).exists(), "its folder of names stays");
        assert_eq!(app.db().video_left(vod).unwrap(), None, "still to delete at each start");
    }
}

/// A video given out between the question and the answer stays, whether the
/// user was told of none or of a drag before; so does one a drag is handing
/// out as it's deleted (videos.rs `Videos::told_of`: "no other app was given it
/// since"; `Videos::going`).
#[test]
fn a_video_given_since_the_user_was_told_stays() {
    for all in [false, true] {
        for (before, over) in [(false, true), (true, true), (true, false)] {
            let app = TestApp::new();
            let (vod, video) = downloaded(&app, "Their stream");
            if before {
                dragged_out(&app, &[vod], on_an_editor());
            }
            let told = told(&app);
            assert_eq!(told["vods"], if before { json!([vod]) } else { json!([]) });
            app.drag_out_rows(&[format!("vod:{vod}")]).unwrap();
            let drag = app.drags().last();
            let let_go = || {
                drag.let_go(on_an_editor());
                app.drag_ended();
            };
            if over {
                let_go();
            }
            let answer = delete(&app, vod, all, &told);
            if !over {
                let_go();
            }
            let case = format!("all: {all}, told of one before: {before}, the drag over: {over}");
            assert_eq!(answer, if all { all_but(1) } else { Value::Null }, "{case}");
            assert!(!video.exists(), "{case}: the video is still kept");
            assert!(drag.given()[0].is_file(), "{case}: a file the user wasn't asked about went");
        }
    }
}

/// A given name that can't be deleted yet, as on Windows while the other app
/// has it open, goes a moment later, or at the next start (vods.rs
/// `delete_left`). Here it's its folder that doesn't let it go.
#[cfg(unix)]
#[test]
fn a_given_video_that_was_open_goes_a_moment_later_or_at_the_next_start() {
    use std::os::unix::fs::PermissionsExt;
    for quit in [false, true] {
        let app = TestApp::new();
        let (vod, video) = downloaded(&app, "Their stream");
        let given = dragged_out(&app, &[vod], on_an_editor()).remove(0);
        let names = app.paths().given_names(vod);
        let mode = |m| std::fs::set_permissions(&names, std::fs::Permissions::from_mode(m)).unwrap();
        let told = told(&app);
        mode(0o555);
        delete(&app, vod, false, &told);
        let was = given.is_file();
        let app = if quit {
            let folder = app.quit();
            mode(0o755);
            TestApp::on(folder)
        } else {
            mode(0o755);
            app
        };
        assert!(was, "its folder let it go");
        eventually(&format!("deleted, quit meanwhile: {quit}"), || !given.exists() && !video.exists());
        assert!(app.db().media_path(vod).unwrap().is_none());
    }
}

/// A deletion the library refuses (its disk full) leaves the video known as
/// given, for the user to be told of it again (vods.rs `forget_video`: "Both
/// at once").
#[test]
fn a_given_video_whose_deletion_was_refused_is_told_of_again() {
    let app = TestApp::new();
    let (vod, video) = downloaded(&app, "Their stream");
    let given = dragged_out(&app, &[vod], on_an_editor()).remove(0);
    let before = told(&app);
    let refusing = library::refuses(&app.paths().db(), "UPDATE OF video_ext ON vods");
    let why = app.invoke("delete_video", json!({ "id": vod, "told": before })).unwrap_err();
    assert!(why.as_str().unwrap().contains("disk is full"), "{why}");
    refusing.takes();
    assert!(given.is_file() && video.is_file(), "deleted all the same");
    assert_eq!(told(&app), before);
}

/// Removing a VOD keeps what other apps were given, though Delete video was
/// asked about it before (vods.rs `erase_source`: "What another app was given
/// of its video stays").
#[test]
fn a_removed_vods_given_video_stays() {
    let app = TestApp::new();
    let (vod, _) = downloaded(&app, "Their stream");
    let given = dragged_out(&app, &[vod], on_an_editor()).remove(0);
    told(&app);
    app.invoke("delete_vod", json!({ "id": vod, "deleteVideo": true })).unwrap();
    app.erasures_done();
    assert!(given.is_file(), "the file another app has went");
    // Nor does Delete all videos take it: it's told of no more, but counted.
    assert_eq!(told(&app)["vods"], json!([]));
    assert_eq!(delete(&app, vod, true, &told(&app)), all_but(1));
    assert!(given.is_file(), "the file another app has went");
}

/// Called off, or copied by the app it's let go on, a VOD's name goes with
/// its video, and nothing stays (videos.rs `taken`: "a drag called off
/// leaves the names the app's to delete"). Nor where the video was deleted by
/// hand in its folder first (given.rs `untaken`: "With `file` gone already").
#[test]
fn a_downloaded_vod_no_app_took_leaves_nothing_once_its_video_is_deleted() {
    for (to, by_hand) in
        [(LetGo::CalledOff, false), (LetGo::On(Receiver::taking_copies("Explorer")), false), (LetGo::CalledOff, true)]
    {
        let app = TestApp::new();
        let (vod, video) = downloaded(&app, "Their stream");
        dragged_out(&app, &[vod], to);
        if by_hand {
            std::fs::remove_file(&video).unwrap();
        }
        assert_eq!(app.invoke("delete_video", json!({ "id": vod })), Ok(Value::Null));
        assert!(!video.exists() && !app.paths().given_names(vod).exists(), "a whole video stays (by hand: {by_hand})");
        assert_eq!(app.db().video_left(vod).unwrap(), None, "still to delete at each start");
    }
}

/// A kept video that's a link, the user keeping the file on another disk, is
/// handed over as on a disk that takes no hard links: a second name of the
/// link could lead nowhere, and wouldn't be known as one later (videos.rs
/// `linked_out`: "or the file is one …, the app's file itself").
#[cfg(unix)]
#[test]
fn a_kept_video_that_is_a_link_goes_out_as_it_is() {
    let app = TestApp::new();
    let (vod, video) = downloaded(&app, "Their stream");
    let elsewhere = app.paths().root.join("elsewhere.mp4");
    std::fs::rename(&video, &elsewhere).unwrap();
    std::os::unix::fs::symlink(&elsewhere, &video).unwrap();
    assert_eq!(dragged_out(&app, &[vod], on_an_editor()), std::slice::from_ref(&video));
    assert_eq!(app.drags().last().names(), ["Their stream.mp4"]);
    assert!(app.drags().last().only_copied(), "the library's own file could be moved");
    assert!(!app.paths().given_names(vod).exists(), "a second link was made");
    // Nothing of it goes, so there's nothing to tell.
    assert_eq!(told(&app)["vods"], json!([]));
    assert_eq!(delete(&app, vod, false, &told(&app)), Value::Null);
    assert!(video.is_file(), "the file another app has went");
}

/// Where the disk takes no hard links, the app's file itself goes, as a copy
/// only, named for the title where the app it's let go on asks the name, and
/// is the other app's from then: it stays when the video is deleted, and at
/// the starts after (videos.rs `linked_out`: "Where the disk takes none …
/// the app's file itself: never a copy").
#[test]
fn a_downloaded_vod_goes_out_as_its_own_file_where_the_disk_takes_no_links() {
    let app = TestApp::new();
    app.takes_no_hard_links();
    let (vod, video) = downloaded(&app, "Their stream");
    // Called off, it's still the app's.
    dragged_out(&app, &[vod], LetGo::CalledOff);
    assert_eq!(app.db().video_given(vod).unwrap(), None);
    assert_eq!(dragged_out(&app, &[vod], on_an_editor()), std::slice::from_ref(&video));
    let drag = app.drags().last();
    assert_eq!(drag.names(), ["Their stream.mp4"]);
    assert!(drag.only_copied(), "the library's own file could be moved");
    assert!(!app.paths().given_names(vod).exists(), "a copy was written");
    assert_eq!(app.invoke("delete_video", json!({ "id": vod })), Ok(Value::Null));
    assert_eq!(app.db().media_path(vod).unwrap(), None, "it says its video is kept");
    let _app = TestApp::on(app.quit());
    assert!(video.is_file(), "the file another app has went");
}

/// VODs of one title in one drag each go by a name of their own, as a folder
/// they land in has room for one of each (clips.rs `unused`: "two files of one
/// name in one drag would be one file where they land").
#[test]
fn vods_of_one_title_go_out_together_under_names_of_their_own() {
    let app = TestApp::new();
    let (one, _) = downloaded(&app, "Chill stream");
    let two = app.add_site_vod("peertube", "another", "CHILL stream", 60.0).id;
    download(&app, two, 90.0);
    let given = dragged_out(&app, &[one, two], on_an_editor());
    assert_eq!(app.drags().last().names(), ["Chill stream.mp4", "CHILL stream (2).mp4"]);
    let lengths = given.iter().map(|file| Media::read(file).unwrap().duration).collect::<Vec<_>>();
    assert_eq!(lengths, [60.0, 90.0], "one VOD's file twice");
}

/// So do rows of every kind: the user's own file, which stays named as it is,
/// a downloaded VOD and an edit of one title (vods.rs `drag_entries`: "By no
/// name another file of the drag goes by").
#[test]
fn rows_of_every_kind_of_one_title_go_out_under_names_of_their_own() {
    let app = TestApp::new();
    let own = app.add_video_file("Best of.mp4", 60.0);
    let (kept, _) = downloaded(&app, "Best of");
    let edit = rendered_edit(&app, own.id);
    app.drag_out_rows(&[format!("vod:{kept}"), format!("edit:{edit}"), format!("vod:{}", own.id)]).unwrap();
    let drag = app.drags().last();
    assert_eq!(drag.names(), ["Best of.mp4", "Best of (2).mp4", "Best of (3).mp4"]);
    drag.let_go(on_an_editor());
    app.drag_ended();
    let given = drag.given();
    assert_eq!(given[1].file_name().unwrap(), "Best of (2).mp4");
    assert_eq!(given[2], PathBuf::from(own.source_path.unwrap()), "not the user's own file");
}

/// Its video deleted while a drag is handing it out, a VOD's file stays for
/// the app it's let go on (videos.rs `Videos::going`: "one a drag is handing
/// out now is the other app's from here, which may yet take it").
#[test]
fn a_vods_video_deleted_mid_drag_is_still_handed_over() {
    for links in [true, false] {
        let app = TestApp::new();
        if !links {
            app.takes_no_hard_links();
        }
        let (vod, _) = downloaded(&app, "Their stream");
        app.drag_out_rows(&[format!("vod:{vod}")]).unwrap();
        assert_eq!(app.invoke("delete_video", json!({ "id": vod })), Ok(Value::Null));
        let drag = app.drags().last();
        drag.let_go(on_an_editor());
        assert_eq!(app.drag_ended()["delivered"], true);
        assert!(drag.given()[0].is_file(), "it was given a file that's gone (links: {links})");
    }
}

/// A file received from another app is the app's copy, so it goes out as a
/// downloaded video does: under its title, and it stays with the app that
/// took it once its VOD is removed, where the disk takes no hard links too
/// (vods.rs `erase_source`: "What another app was given of its video stays";
/// library.rs `delete_received`); its VOD's row goes all the same.
#[test]
fn a_file_received_goes_out_under_its_title_and_stays_once_its_vod_is_removed() {
    for links in [true, false] {
        let app = TestApp::new();
        if !links {
            app.takes_no_hard_links();
        }
        let mut file = app.drop_files(&[("Day 3.mp4", None)]).remove(0);
        file.give(&Media::video(60.0).to_bytes()).unwrap();
        file.whole();
        eventually("the file added", || !app.db().vods().unwrap().is_empty());
        app.threads_done();
        let vod = app.db().vods().unwrap().remove(0);
        let kept = PathBuf::from(vod.source_path.unwrap());
        let given = dragged_out(&app, &[vod.id], on_an_editor()).remove(0);
        assert_eq!(app.drags().last().names(), ["Day 3.mp4"]);
        assert_eq!(given == kept, !links);
        app.invoke("delete_vod", json!({ "id": vod.id })).unwrap();
        app.erasures_done();
        // Nor does the start after clear it, as what no VOD has.
        let app = TestApp::on(app.quit());
        app.erasures_done();
        assert_eq!(Media::read(&given).map(|m| m.duration), Some(60.0), "the file another app has went");
        assert_eq!(kept.exists(), !links, "the app's own copy");
        assert!(app.db().vod(vod.id).unwrap().is_none(), "erased again at each start (links: {links})");
    }
}

/// One row with no file to give, and none go: a site's VOD not downloaded, or
/// only partly, an edit not rendered, a file moved away, one that's no video
/// or sound; and nothing starts downloading (vods.rs, the doc comments of
/// `drag_entries`: "All of them or, if one has no file to give …, none, saying
/// so", and `to_give`: "Not a download so far: none is waited for, and none
/// starts for a drag").
#[test]
fn rows_with_no_file_to_give_begin_no_drag() {
    let app = TestApp::new();
    let own = app.add_video_file("Day 1.mp4", 60.0);
    let away = app.add_site_vod("peertube", "abc", "Their stream", 60.0);
    let media = app.paths().vod_home(away.id).media();
    std::fs::create_dir_all(&media).unwrap();
    std::fs::write(media.join(format!("{}.mp4.part", away.id)), b"half").unwrap();
    let edit = app.edit_of(&[(own.id, 10.0, 20.0)]);
    let refused = |rows: &[&str]| {
        let rows: Vec<String> = rows.iter().map(|row| row.to_string()).collect();
        app.drag_out_rows(&rows).unwrap_err().as_str().unwrap().to_string()
    };

    let (own_row, away_row, edit_row) = (format!("vod:{}", own.id), format!("vod:{}", away.id), format!("edit:{edit}"));
    let why = refused(&[&own_row, &away_row]);
    let only = "Only downloaded videos, your own files and rendered edits can.";
    assert_eq!(why, format!("“Their stream” can't be dragged out. {only}"));
    assert!(refused(&[&edit_row]).starts_with("“Best of” can't be dragged out."));
    assert!(refused(&[&own_row, &away_row, &edit_row]).starts_with("2 of these can't be dragged out."));
    let program = app.add_file("setup.exe", &Media::video(60.0));
    assert!(refused(&[&format!("vod:{}", program.id)]).starts_with("“setup” can't be dragged out."));
    std::fs::remove_file(own.source_path.unwrap()).unwrap();
    assert!(refused(&[&own_row]).starts_with("“Day 1”"));
    assert!(refused(&["vod:x"]).starts_with("Nothing named"));
    assert_eq!(app.invoke("video_downloads", json!({})), Ok(json!([])), "a download began");
    assert_eq!(app.drags().begun(), 0, "a drag began");
}
