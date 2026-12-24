//! The user's own files in the kept videos' folder, which Settings opens:
//! nothing that deletes a VOD's video takes one of them for it, whatever
//! number is in its name, and no download does (core pipeline.rs
//! `own_media`: "no whole video is taken for the VOD's by its name"). And
//! the app's own there, known by the VOD's row, don't stay for good.

use std::path::PathBuf;

use serde_json::json;
use vodscribe_core::testkit::{Gate, Media, eventually};

use super::*;
use crate::testkit::{Folder, TestApp};

/// What a file of the user's holds, and what's checked it still does.
const THEIRS: &[u8] = b"theirs";

/// Files of the user's in the kept videos' folder, named with VOD `id`'s
/// number: a download of their own (yt-dlp's name for one, its parts too),
/// one numbered by hand, and notes.
fn theirs(app: &TestApp, id: i64) -> Vec<PathBuf> {
    let names = [
        format!("My talk [{id}].mp4"),
        format!("My talk [{id:06}].mp4"),
        format!("My talk [{id}].f137.mp4.part"),
        format!("{id}. Season one.mkv"),
        format!("{id}. Season one.mkv.part"),
        format!("{id}.notes.txt"),
    ];
    let media = app.paths().media();
    std::fs::create_dir_all(&media).unwrap();
    let files = names.map(|name| media.join(name)).to_vec();
    files.iter().for_each(|file| std::fs::write(file, THEIRS).unwrap());
    files
}

/// `theirs`, and beside VOD `id`'s kept `.mp4` a file with its very name but
/// for the extension.
fn beside_a_kept_video(app: &TestApp, id: i64) -> Vec<PathBuf> {
    let mut files = theirs(app, id);
    files.push(app.paths().source_video(id, "webm"));
    std::fs::write(files.last().unwrap(), THEIRS).unwrap();
    files
}

/// Fails if one of `files` isn't as the user left it, `after` what was done.
fn untouched(files: &[PathBuf], after: &str) {
    let changed: Vec<_> = files.iter().filter(|f| std::fs::read(f).ok().as_deref() != Some(THEIRS)).collect();
    assert!(changed.is_empty(), "{after}, deleted or replaced: {changed:?}");
}

/// A VOD from YouTube with its video kept (Keep video): its id and the file.
fn kept(app: &TestApp, platform_id: &str) -> (i64, PathBuf) {
    let vod = app.add_site_vod("youtube", platform_id, "A talk", 60.0).id;
    app.invoke("keep_video", json!({ "id": vod })).unwrap();
    eventually("its video kept", || app.vod(vod).media);
    eventually("its download over", || over(app, vod).is_some());
    let file = app.db().media_path(vod).unwrap().unwrap();
    (vod, file.into())
}

/// What the page heard as VOD `vod`'s video download ended, if it has: its
/// error, null if there was none.
fn over(app: &TestApp, vod: i64) -> Option<Value> {
    let heard = app.heard("video-progress").into_iter();
    heard.rev().find(|e| e["id"] == vod && e["progress"].is_null()).map(|e| e["error"].clone())
}

/// The part files VOD `vod`'s video download has written: named with its
/// number, and no space, as the user's here have.
fn parts(app: &TestApp, vod: i64) -> Vec<PathBuf> {
    let files = vodscribe_core::fetch::part_files(&app.paths().source_video_stem(vod));
    files.into_iter().map(|(path, _)| path).filter(|path| !path.to_string_lossy().contains(". ")).collect()
}

/// The library of an app that ended on `folder`, before its next start.
fn library_of(folder: &Folder) -> Db {
    Db::open_in(&folder.paths()).unwrap()
}

/// Remove, with the VOD's video or not, deletes the video kept for it and
/// nothing of the user's, nor does the start that finishes erasing it, which
/// then forgets the VOD.
#[test]
fn removing_a_vod_leaves_the_users_files() {
    for delete_video in [false, true] {
        let app = TestApp::new();
        let (vod, video) = kept(&app, "noa29qsTc4g");
        let files = beside_a_kept_video(&app, vod);
        app.invoke("delete_vod", json!({ "id": vod, "deleteVideo": delete_video })).unwrap();
        app.erasures_done();
        assert!(!video.exists(), "its video stays (deleteVideo {delete_video})");
        untouched(&files, "removed");
        let app = TestApp::on(app.quit());
        app.erasures_done();
        untouched(&files, "erased at the start");
        assert!(app.db().vod(vod).unwrap().is_none(), "the user's files keep its row");
    }
}

/// A VOD removed with its video while an edit uses it, then added back by
/// its link: neither takes a file of the user's, and nor does any start
/// while the edit uses it.
#[test]
fn a_vod_added_back_leaves_the_users_files() {
    let app = TestApp::new();
    let (vod, video) = kept(&app, "noa29qsTc4g");
    let url = app.vod(vod).info.url;
    app.edit_of(&[(vod, 10.0, 20.0)]);
    let files = beside_a_kept_video(&app, vod);
    app.invoke("delete_vod", json!({ "id": vod, "deleteVideo": true, "anyway": true })).unwrap();
    app.erasures_done();
    assert!(!video.exists(), "its video stays");
    let app = TestApp::on(app.quit());
    app.erasures_done();
    untouched(&files, "removed, then started again");
    app.invoke("add_vod", json!({ "url": url })).unwrap();
    assert!(app.vod(vod).listed);
    untouched(&files, "added back");
}

/// The app killed as it erased a VOD removed with its video, the video
/// deleted and its row still knowing it (core db.rs `VideoLeft::Deleting`:
/// "not known to be deleted yet"): the next start has the row forget it
/// (vods.rs `unfinished_erasures`), so a file of the user's put at that name
/// later isn't taken for it at another.
#[test]
fn a_file_put_where_a_removed_vods_video_was_stays() {
    let app = TestApp::new();
    let (vod, video) = kept(&app, "noa29qsTc4g");
    app.edit_of(&[(vod, 10.0, 20.0)]);
    app.invoke("delete_vod", json!({ "id": vod, "deleteVideo": true, "anyway": true })).unwrap();
    app.erasures_done();
    let folder = app.quit();
    {
        let db = library_of(&folder);
        for path in [Some(&*video.to_string_lossy()), None] {
            db.set_media_path(vod, path).unwrap();
        }
        assert!(db.video_left(vod).unwrap().is_some() && !video.exists());
    }
    let app = TestApp::on(folder);
    app.erasures_done();
    let folder = app.quit();
    std::fs::write(&video, THEIRS).unwrap();
    let app = TestApp::on(folder);
    app.erasures_done();
    untouched(&[video], "started again");
}

/// Delete video, and Settings' Delete all videos, delete the video kept and
/// nothing of the user's.
#[test]
fn deleting_kept_videos_leaves_the_users_files() {
    for (command, all) in [("delete_video", false), ("delete_all_videos", true)] {
        let app = TestApp::new();
        let (vod, video) = kept(&app, "noa29qsTc4g");
        // One with no video kept, too, which Delete all goes through.
        let other = app.add_site_vod("twitch", "2901646294", "Day 4", 60.0).id;
        let files = [beside_a_kept_video(&app, vod), beside_a_kept_video(&app, other)].concat();
        app.invoke(command, if all { json!({}) } else { json!({ "id": vod }) }).unwrap();
        assert!(!video.exists(), "{command}: the video stays");
        untouched(&files, command);
    }
}

/// A kept video the user renamed is theirs: Delete video leaves it.
#[test]
fn a_kept_video_the_user_renamed_stays() {
    let app = TestApp::new();
    let (vod, video) = kept(&app, "noa29qsTc4g");
    let renamed = video.with_file_name(format!("Best of [{vod}].mp4"));
    std::fs::rename(&video, &renamed).unwrap();
    app.invoke("delete_video", json!({ "id": vod })).unwrap();
    assert!(renamed.is_file(), "deleted by its name");
}

/// A link of the user's named as a VOD's kept video, put where that was,
/// stays as the VOD's video is deleted, and so does what it leads to.
#[cfg(unix)]
#[test]
fn a_link_named_as_the_kept_video_stays() {
    let app = TestApp::new();
    let outside = vodscribe_core::testkit::TempDir::new("outside");
    let (vod, video) = kept(&app, "noa29qsTc4g");
    let moved = outside.join("talk.mp4");
    std::fs::rename(&video, &moved).unwrap();
    std::os::unix::fs::symlink(&moved, &video).unwrap();
    app.invoke("delete_video", json!({ "id": vod })).unwrap();
    assert!(moved.is_file(), "the file linked to was deleted");
    assert!(video.is_symlink(), "the user's link was deleted");
}

/// Stop, on a video downloading and on one waiting to, deletes what was
/// downloaded and nothing of the user's.
#[test]
fn stopping_a_download_leaves_the_users_files() {
    let app = TestApp::new();
    let running = app.add_site_vod("youtube", "noa29qsTc4g", "A talk", 60.0).id;
    let waiting = app.add_site_vod("twitch", "2901646294", "Day 4", 60.0).id;
    let halfway = Gate::new();
    app.yt_dlp.holds_at(0.5, &halfway);
    for vod in [running, waiting] {
        app.invoke("keep_video", json!({ "id": vod })).unwrap();
    }
    halfway.reached();
    let files = [theirs(&app, running), theirs(&app, waiting)].concat();
    assert!(!parts(&app, running).is_empty(), "nothing downloaded yet");
    for vod in [waiting, running] {
        app.invoke("stop_video", json!({ "id": vod })).unwrap();
        eventually("its download over", || over(&app, vod).is_some());
    }
    assert_eq!(parts(&app, running), Vec::<PathBuf>::new(), "what was downloaded stays");
    untouched(&files, "stopped");
}

/// Stopping a transcription of all of a VOD from a site without its own
/// player, as it downloads the video, deletes what was downloaded and
/// nothing of the user's.
#[test]
fn canceling_a_transcription_that_downloads_the_video_leaves_the_users_files() {
    let app = transcribing();
    let vod = app.add_site_vod("rumble", "v5abcd", "Day 3", 600.0).id;
    let halfway = Gate::new();
    app.yt_dlp.holds_at(0.5, &halfway);
    app.asked(vod, 0.0, None);
    halfway.reached();
    let files = theirs(&app, vod);
    app.on("cancel_vod", vod);
    app.settled(vod);
    eventually("its part deleted", || parts(&app, vod).is_empty());
    untouched(&files, "canceled");
}

/// A file of the user's with the very name a VOD's video would download to
/// isn't taken for that video, nor replaced by it: Keep video says it's in
/// the way (core pipeline.rs `claim_media`), and works once it's moved.
#[test]
fn a_file_with_the_name_a_download_would_have_is_not_taken_for_it() {
    for platform in ["youtube", "rumble"] {
        let app = TestApp::new();
        let vod = app.add_site_vod(platform, "noa29qsTc4g", "A talk", 60.0).id;
        let file = app.paths().source_video(vod, "mp4");
        Media::video(30.0).write(&file);
        let was = std::fs::read(&file).unwrap();
        app.invoke("keep_video", json!({ "id": vod })).unwrap();
        eventually("its download over", || over(&app, vod).is_some());
        assert_eq!(std::fs::read(&file).ok(), Some(was), "{platform}: the user's file deleted or replaced");
        assert!(!app.vod(vod).media, "{platform}: the user's file taken for its video");
        let error = over(&app, vod).unwrap();
        assert!(error.as_str().is_some_and(|e| e.contains(&format!("{vod}.mp4"))), "{platform}: {error}");
        std::fs::rename(&file, file.with_file_name("Mine.mp4")).unwrap();
        app.invoke("keep_video", json!({ "id": vod })).unwrap();
        eventually("its video kept", || app.vod(vod).media);
    }
}

/// A video downloaded whole when the app was killed, before it was recorded
/// as kept: the next start finds it for the download still asked for, and
/// deletes it when none is (core pipeline.rs `finish_media`).
#[test]
fn a_video_downloaded_but_not_recorded_is_found_again_or_deleted() {
    for asked in [true, false] {
        let app = TestApp::new();
        let vod = app.add_site_vod("youtube", "noa29qsTc4g", "A talk", 60.0).id;
        let begun = Gate::new();
        app.yt_dlp.holds(&begun);
        app.invoke("keep_video", json!({ "id": vod })).unwrap();
        begun.reached();
        let folder = app.quit();
        let file = folder.paths().source_video(vod, "mp4");
        Media::video(60.0).write(&file);
        if !asked {
            library_of(&folder).set_video_wanted(vod, None).unwrap();
        }
        let app = TestApp::on(folder);
        if asked {
            eventually("its video kept", || app.vod(vod).media);
            assert_eq!(app.db().media_path(vod).unwrap().map(PathBuf::from), Some(file.clone()));
        }
        assert_eq!(file.is_file(), asked, "asked for still: {asked}");
    }
}

/// A kept video that can't be deleted (on Windows, something has it open) is
/// deleted at the next start, though its VOD no longer says it has it (core
/// pipeline.rs `finish_media`). A folder it can't write to holds the file
/// here, as Windows holds one open.
#[cfg(unix)]
#[test]
fn a_kept_video_that_couldnt_be_deleted_is_at_the_next_start() {
    use std::os::unix::fs::PermissionsExt;
    let app = TestApp::new();
    let (vod, video) = kept(&app, "noa29qsTc4g");
    let files = beside_a_kept_video(&app, vod);
    let mode = |dir: &std::path::Path, m| std::fs::set_permissions(dir, std::fs::Permissions::from_mode(m)).unwrap();
    let media = app.paths().media();
    mode(&media, 0o555);
    let deleted = app.invoke("delete_video", json!({ "id": vod }));
    // Let go before anything can fail: the test's folder is deleted with it.
    mode(&media, 0o755);
    deleted.unwrap();
    assert!(video.is_file(), "deleted after all");
    assert!(!app.vod(vod).media);
    let _app = TestApp::on(app.quit());
    assert!(!video.exists(), "it stays for good");
    untouched(&files, "started again");
}
