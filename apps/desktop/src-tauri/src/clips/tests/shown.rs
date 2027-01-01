//! Show in folder where the disk takes no hard links (exFAT, some network
//! drives): the clip's or the edit's file is copied under its name, which can
//! take minutes, the library let go of meanwhile (clips.rs `shown`). What
//! changes in between is found then, and a copy that comes to nothing leaves
//! nothing. The name is the other app's from the moment it's there, for a
//! clip and an edit alike.

use super::*;

use serde_json::json;
use vodscribe_core::testkit::{Gate, Media, TempDir, eventually};

use crate::testkit::{TestApp, at};

/// An app whose disk takes no hard links, with a clip made and an edit
/// rendered in it: each with the command that shows it.
fn on_exfat() -> (TestApp, [(&'static str, i64); 2]) {
    let app = TestApp::new();
    app.takes_no_hard_links();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let clip = app.make_clip(vod.id, "0:10", "0:20");
    let edit = app.edit_of(&[(vod.id, 0.0, 30.0)]);
    app.invoke("render_edit_now", json!({ "id": edit })).unwrap();
    app.made(edit);
    (app, [("show_clip", clip.id), ("show_edit", edit)])
}

/// Clip or edit `id`'s own file.
fn own(app: &TestApp, id: i64) -> PathBuf {
    let edit = app.db().edit(id, Default::default()).unwrap().unwrap();
    PathBuf::from(edit.file_path.expect("made"))
}

/// What's in the folder of clip or edit `id`'s names; empty if there's none.
fn names(app: &TestApp, id: i64) -> Vec<PathBuf> {
    let entries = std::fs::read_dir(app.paths().clip_names(id)).into_iter().flatten().flatten();
    entries.map(|e| e.path()).collect()
}

/// Calls `command` on `id` on a thread of its own.
fn showing(app: &TestApp, command: &'static str, id: i64) -> std::thread::JoinHandle<CmdResult<()>> {
    let app = app.handle().clone();
    std::thread::spawn(move || {
        tauri::async_runtime::block_on(async {
            match command {
                "show_clip" => show_clip(app, id).await,
                _ => crate::edits::show_edit(app, id).await,
            }
        })
    })
}

/// Calls `command` on `id`, has `meanwhile` happen once its copy is written and
/// before it has its name, and gives what it answered.
fn shown_while(app: &TestApp, command: &'static str, id: i64, meanwhile: impl FnOnce()) -> CmdResult<()> {
    let written = Gate::new();
    app.holds_copies_to_show(&written);
    let show = showing(app, command, id);
    written.reached();
    // Free within a moment: the jobs' threads have it now and then.
    let free = (0..200).any(|_| {
        std::thread::sleep(Duration::from_millis(5));
        app.state().db.try_lock().is_ok()
    });
    if free {
        meanwhile();
    }
    written.open();
    let answer = show.join().unwrap();
    assert!(free, "{command}: nothing else could use the library while its file was copied");
    answer
}

/// The library is let go of while a clip's file, or an edit's, is copied to
/// be shown: it's renamed meanwhile, and shown by the name it has by then.
#[test]
fn the_library_is_free_while_a_file_is_copied_to_be_shown() {
    let (app, both) = on_exfat();
    for (command, id) in both {
        let rename = if command == "show_clip" { "rename_clip" } else { "rename_edit" };
        shown_while(&app, command, id, || {
            app.invoke(rename, json!({ "id": id, "title": "Best bit" })).unwrap();
        })
        .unwrap();
        let shown = app.desktop().shown().pop().expect("shown");
        assert_eq!(shown, app.paths().clip_names(id).join("Best bit.mp4"), "{command}");
        assert_eq!(names(&app, id), std::slice::from_ref(&shown), "{command}: and nothing else");
        assert_eq!(Media::read(&shown), Media::read(&own(&app, id)), "{command}: a copy of it");
    }
}

/// One deleted while its file is copied isn't shown, and its copy goes.
#[test]
fn a_clip_deleted_as_its_file_is_copied_leaves_nothing() {
    let (app, both) = on_exfat();
    for ((command, id), (delete, gone)) in
        both.into_iter().zip([("delete_clip", "That clip is gone."), ("delete_edit", "That edit is gone.")])
    {
        let answer = shown_while(&app, command, id, || {
            app.invoke(delete, json!({ "id": id })).unwrap();
        });
        assert_eq!(answer, Err(gone.to_string()));
        assert!(!app.paths().clip_names(id).exists(), "{command}: left {:?}", names(&app, id));
    }
    assert_eq!(app.desktop().shown(), [] as [PathBuf; 0]);
}

/// A clip made again while its file is copied is shown as it is now: the copy
/// of the file it had goes, and the new one is copied.
#[test]
fn a_clip_made_again_as_its_file_is_copied_is_shown_as_it_is_now() {
    let (app, [(command, id), _]) = on_exfat();
    let before = own(&app, id);
    shown_while(&app, command, id, || {
        app.invoke("set_clip_range", json!({ "id": id, "start": at("0:30"), "end": at("0:35") })).unwrap();
        app.made(id);
    })
    .unwrap();
    let shown = app.desktop().shown().pop().expect("shown");
    assert_eq!(names(&app, id), std::slice::from_ref(&shown));
    assert_eq!(Media::read(&shown), Media::read(&own(&app, id)), "the clip as it was before");
    eventually("the file before gone", || !before.exists());
}

/// Show in folder pressed again while the file is copied shows the one copy.
#[test]
fn a_clip_shown_twice_at_once_is_copied_once() {
    let (app, [(command, id), _]) = on_exfat();
    let mut again = None;
    shown_while(&app, command, id, || again = Some(showing(&app, command, id))).unwrap();
    again.unwrap().join().unwrap().unwrap();
    let shown = app.desktop().shown();
    assert_eq!((shown.len(), &shown[0]), (2, &shown[1]));
    assert_eq!(names(&app, id), shown[..1]);
}

/// A copy that fails (the disk full; here, its time can't be set) leaves no
/// part of it behind, which would keep the disk full: the clip's own file is
/// shown, and stays when the clip goes.
#[cfg(unix)]
#[test]
fn a_copy_that_fails_leaves_no_part_of_it() {
    use std::os::unix::fs::PermissionsExt;
    let (app, both) = on_exfat();
    for (command, id) in both {
        shown_while(&app, command, id, || {
            let part = names(&app, id).pop().expect("the copy being written");
            std::fs::set_permissions(part, std::fs::Permissions::from_mode(0o444)).unwrap();
        })
        .unwrap();
        let shown = app.desktop().shown().pop().expect("shown");
        assert_eq!(shown, own(&app, id), "{command}");
        assert!(!app.paths().clip_names(id).exists(), "{command}: left {:?}", names(&app, id));
        let delete = if command == "show_clip" { "delete_clip" } else { "delete_edit" };
        app.invoke(delete, json!({ "id": id })).unwrap();
        assert!(shown.is_file(), "{command}: the file shown was deleted");
    }
}

/// What a copy to be shown had written when the app was killed goes at the
/// next start (core clips.rs `delete_left`: "and a copy of one's for a name"),
/// and its folder with it if nothing else is there. All else in those folders
/// stays: a name another app took, anything of the user's, what a link leads
/// to, and what's in a folder no clip's names are in.
#[test]
fn a_copy_cut_short_by_a_crash_goes_at_the_next_start() {
    let (app, [(command, id), (_, other)]) = on_exfat();
    app.invoke(command, json!({ "id": id })).unwrap();
    let shown = app.desktop().shown().pop().expect("shown");
    let outside = TempDir::new("shown-outside");
    let theirs = outside.join("theirs.mp4");
    std::fs::write(&theirs, b"theirs").unwrap();
    let paths = app.paths();
    let write = |id: i64, name: &str| {
        let at = paths.clip_names(id).join(name);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(&at, b"some").unwrap();
        at
    };
    let parts = [
        write(id, ".Day 3.mp4.part"),
        write(id, ".Best of (2).mov.part"),
        write(other, ".a.b.m4a.part"),
        write(other, ".Sound.wav.part"),
    ];
    let mut stay = vec![
        shown,
        write(id, "Day 3.mp4.part"),
        write(id, ".notes.part"),
        write(id, ".Day 3.mp4"),
        write(id, "project.kdenlive"),
        write(9000, ".Day 3.mp4.part"),
    ];
    let named = paths.clip_home(id).clips().join("mine");
    std::fs::create_dir(&named).unwrap();
    std::fs::write(named.join(".Day 3.mp4.part"), b"mine").unwrap();
    stay.push(named.join(".Day 3.mp4.part"));
    #[cfg(unix)]
    {
        let link = paths.clip_names(id).join(".Linked.mp4.part");
        std::os::unix::fs::symlink(&theirs, &link).unwrap();
        stay.push(link);
        // A names' folder that is itself a link, as a library from elsewhere may have.
        std::fs::write(outside.join(".Day 4.mp4.part"), b"theirs").unwrap();
        std::os::unix::fs::symlink(&*outside, paths.clip_names(1_000_000)).unwrap();
        std::os::unix::fs::symlink(&*outside, paths.clip_names(0)).unwrap();
        stay.push(outside.join(".Day 4.mp4.part"));
    }
    stay.push(theirs);
    let app = TestApp::on(app.quit());
    for part in &parts {
        assert!(!part.exists(), "{} is still there", part.display());
    }
    assert!(!app.paths().clip_names(other).exists(), "its folder, empty, stayed");
    for kept in &stay {
        assert!(kept.symlink_metadata().is_ok(), "{} was deleted", kept.display());
    }
}

/// An edit's video shown in its folder keeps the name it was given though a
/// render of it ends just then: named and noted in one, so the render finds
/// it another app's (`let_go_make`). A clip's likewise.
#[test]
fn a_name_shown_as_a_remake_ends_stays() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let clip = app.make_clip(vod.id, "0:10", "0:20").id;
    let edit = app.edit_of(&[(vod.id, 0.0, 30.0)]);
    app.invoke("render_edit_now", json!({ "id": edit })).unwrap();
    app.made(edit);
    for (command, id) in [("show_clip", clip), ("show_edit", edit)] {
        let before = own(&app, id);
        let (ends, named) = (Gate::new(), Gate::new());
        app.holds_cut_ends(&ends);
        if command == "show_clip" {
            app.invoke("set_clip_range", json!({ "id": id, "start": at("0:30"), "end": at("0:35") })).unwrap();
        } else {
            app.invoke("render_edit_now", json!({ "id": id })).unwrap();
        }
        ends.reached();
        app.holds_named(&named);
        let show = showing(&app, command, id);
        named.reached();
        ends.open();
        // As far as the remake can go: to its end, unless the library is held.
        for _ in 0..100 {
            if !before.exists() {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        named.open();
        show.join().unwrap().unwrap();
        let shown = app.desktop().shown().pop().expect("shown");
        eventually("the remake recorded", || own(&app, id) != before && !before.exists());
        app.made(id);
        assert!(shown.is_file(), "{command}: the file shown, {}, is gone", shown.display());
    }
}

/// An edit's video dragged out goes as it is where the disk takes no hard
/// links, as a clip's does, not as a copy the drag would wait for
/// (`linked_out`), under the edit's title where the app it's let go on is
/// given a name; and it's noted as gone itself.
#[test]
fn an_edit_dragged_out_where_the_disk_takes_no_links_isnt_copied() {
    use crate::testkit::{LetGo, Receiver};
    let (app, [_, (_, edit)]) = on_exfat();
    app.invoke("rename_edit", json!({ "id": edit, "title": "Best of" })).unwrap();
    app.invoke("drag_edit", json!({ "id": edit, "drag": 1 })).unwrap();
    let drag = app.drags().last();
    assert!(app.db().clip_file_handed_out(edit).unwrap(), "not noted");
    drag.let_go(LetGo::On(Receiver::taking_files("Kdenlive")));
    app.drag_ended();
    assert_eq!((drag.given(), drag.names()), (vec![own(&app, edit)], vec!["Best of.mp4".to_string()]));
    assert!(!app.paths().clip_names(edit).exists(), "copied as {:?}", names(&app, edit));
    let given = own(&app, edit);
    app.invoke("delete_edit", json!({ "id": edit })).unwrap();
    assert!(given.is_file(), "the video another app took was deleted with its edit");
}
