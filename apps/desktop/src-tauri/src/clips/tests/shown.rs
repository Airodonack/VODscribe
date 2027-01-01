//! Show in folder where the disk takes no hard links (exFAT, some network
//! drives): the clip's or the edit's file is copied under its name.

use serde_json::json;
use vodscribe_core::testkit::TempDir;

use crate::testkit::TestApp;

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
    let named = paths.clips().join("mine");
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
