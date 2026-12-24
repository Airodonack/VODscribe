//! Clips 0.7.1 made, in its folder in the Videos folder, as the start
//! settles them (core library.rs `settle`), and the names they're handed
//! out by (clips.rs `handed_out`): what another app was given stays, the
//! library's own goes with the clip, and the file 0.7.1 made stays where it
//! is, linked into the library or read from there.

use std::path::{Path, PathBuf};

use serde_json::json;
use vodscribe_core::db::{Clip, ClipStatus};
use vodscribe_core::testkit::library::beside;
use vodscribe_core::testkit::{Media, back_to};

use super::file_of;
use crate::testkit::{Folder, TestApp, at};

/// The format 0.7.1 kept its library in.
const FORMAT_071: usize = 36;

/// A clip 0.7.1 made: its VOD, the clip, what its file holds and where
/// 0.7.1 put it.
struct Old {
    vod: i64,
    clip: i64,
    media: Media,
    made: PathBuf,
}

/// Where 0.7.1 made a clip on `folder`'s computer, named for its VOD and range.
fn made_by_071(folder: &Folder) -> PathBuf {
    let clips = folder.paths().old_clips.expect("0.7.1's clip folder");
    clips.join("Channel").join("2026-10-15 Day 3 00h00m10.000s-00h00m20.000s.mp4")
}

/// A library as 0.7.1 left it, not yet opened since: a VOD of a minute and
/// a clip of its 0:10 to 0:20, made in 0.7.1's folder.
fn left_by_071() -> (Folder, Old) {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0).id;
    let clip = app.make_clip(vod, "0:10", "0:20");
    let (media, file) = (app.clip_media(&clip), file_of(&clip));
    let folder = app.quit();
    let made = made_by_071(&folder);
    std::fs::create_dir_all(made.parent().unwrap()).unwrap();
    std::fs::rename(&file, &made).unwrap();
    let conn = back_to(&folder.paths().db(), FORMAT_071);
    let sql = "UPDATE renders SET file_path = ?2, status = 'ready' WHERE clip_id = ?1";
    conn.execute(sql, (clip.id, made.to_string_lossy().into_owned())).unwrap();
    drop(conn);
    (folder, Old { vod, clip: clip.id, media, made })
}

/// The app started on `left_by_071`'s library, where the clip's file can't
/// be linked in, as from another disk: a folder is where its link is made.
fn on_another_disk() -> (TestApp, Old) {
    let (folder, old) = left_by_071();
    std::fs::create_dir_all(folder.paths().clip_file(old.clip, "settling")).unwrap();
    let app = TestApp::on(folder);
    assert_eq!(file_of(&app.clip(old.clip).unwrap()), old.made, "not read where 0.7.1 made it");
    (app, old)
}

/// Clip `id` shown in its folder: the file the file manager was given.
fn shown(app: &TestApp, id: i64) -> PathBuf {
    app.invoke("show_clip", json!({ "id": id })).unwrap();
    app.desktop().shown().pop().expect("shown in the file manager")
}

/// Clip `id` moved to 0:30 to 0:35, and made again.
fn made_again(app: &TestApp, id: i64) -> Clip {
    app.invoke("set_clip_range", json!({ "id": id, "start": at("0:30"), "end": at("0:35") })).unwrap();
    let clip = app.made(id);
    assert_eq!(clip.status, ClipStatus::Ready, "{:?}", clip.error);
    clip
}

fn delete(app: &TestApp, id: i64) {
    app.invoke("delete_clip", json!({ "id": id })).unwrap();
    assert!(app.clip(id).is_none(), "clip {id} still there");
}

/// The ids of the pills on VOD `vod`'s clip bar, once the window is back in
/// front and the page has had the clips whose files went forgotten.
fn pills_back_in_the_window(app: &TestApp, vod: i64) -> Vec<i64> {
    app.invoke("forget_gone_clips", json!({ "vodId": vod })).unwrap();
    app.clips(vod).into_iter().filter(|c| c.shown).map(|c| c.id).collect()
}

#[track_caller]
fn holds(file: &Path, media: &Media) {
    assert_eq!(Media::read(file).as_ref(), Some(media), "{}", file.display());
}

/// A clip 0.7.1 made, linked into the library and shown in its folder, goes
/// by a name of its own there, which stays when the clip is deleted, as
/// 0.7.1's file does; the library's link goes (core library.rs, its module
/// doc: "it's linked … and the original stays for whoever uses it, an
/// editor's project"; clips.rs `let_go_files`: "the names it was handed out
/// by kept if another app took them"; CHANGELOG.md, 0.7.2: "Clips now live
/// in the library." "the ones already in Videos/VODscribe stay there").
#[test]
fn a_clip_071_made_deleted_leaves_the_name_it_was_shown_by_and_071s_file() {
    let (folder, old) = left_by_071();
    let app = TestApp::on(folder);
    let own = file_of(&app.clip(old.clip).unwrap());
    assert_eq!(own, app.paths().clip_file(old.clip, "mp4"), "not linked in");
    let name = shown(&app, old.clip);
    assert!(name.starts_with(app.paths().clip_names(old.clip)), "shown as {}", name.display());
    delete(&app, old.clip);
    assert!(!own.exists(), "the library's own file stayed");
    holds(&name, &old.media);
    holds(&old.made, &old.media);
}

/// A clip 0.7.1 made, linked into the library, made again: the file 0.7.1
/// made and the name the clip was shown by stay as they were, though both
/// were one file with the library's (core lib.rs `Paths::clip_make`: "every
/// make writes a file of its own, so none rewrites the one before, which
/// another app may have been given"; core library.rs, its module doc: "the
/// original stays for whoever uses it").
#[test]
fn a_clip_071_made_made_again_leaves_the_name_it_was_shown_by_and_071s_file() {
    let (folder, old) = left_by_071();
    let app = TestApp::on(folder);
    let name = shown(&app, old.clip);
    let again = made_again(&app, old.clip);
    assert_ne!(app.clip_media(&again), old.media, "not made again");
    holds(&name, &old.media);
    holds(&old.made, &old.media);
}

/// A clip shown in its folder, then made again by 0.7.1 (gone back to),
/// which notes its new file as handed out to no one: forward again, the
/// clip is that file, and the name shown before is still the file it was,
/// after the clip is deleted too (core library.rs `place`: "A different file
/// is one 0.7.1 wrote after: what the row records now, so it replaces the
/// one there"; clips.rs `delete_names`: "Only those that are this file", as
/// "a make before this one" may have left names another app took).
#[test]
fn a_name_handed_out_before_071_made_the_clip_again_stays_the_file_it_was() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0).id;
    let clip = app.make_clip(vod, "0:10", "0:20");
    let before = app.clip_media(&clip);
    let name = shown(&app, clip.id);
    assert!(name.starts_with(app.paths().clip_names(clip.id)), "shown as {}", name.display());
    let folder = app.quit();
    // 0.7.1 at work on the library as this version left it.
    let made = made_by_071(&folder);
    std::fs::create_dir_all(made.parent().unwrap()).unwrap();
    let after = Media::video(7.5);
    after.write(&made);
    let conn = beside(&folder.paths().db());
    let sql = "UPDATE renders SET file_path = ?2, handed_out = 0, status = 'ready' WHERE clip_id = ?1";
    conn.execute(sql, (clip.id, made.to_string_lossy().into_owned())).unwrap();
    drop(conn);

    let app = TestApp::on(folder);
    assert_eq!(app.clip_media(&app.clip(clip.id).unwrap()), after, "not the file 0.7.1 made last");
    holds(&name, &before);
    delete(&app, clip.id);
    holds(&name, &before);
    holds(&made, &after);
}

/// A clip 0.7.1 made on another disk is read from there and handed out as
/// any clip is, by a name in the library (a copy, as no link reaches
/// another disk); deleted, it leaves that name and 0.7.1's file (core db.rs
/// `clip_file_of`: "the file in 0.7.1's clip folder … where it couldn't be
/// linked in"; clips.rs `handed_out`: "a copy where it doesn't"; clips.rs
/// `own_file`: "not one read from 0.7.1's clip folder …, which stays there").
#[test]
fn a_clip_read_from_another_disk_is_shown_by_a_name_and_deleted_leaves_its_file() {
    let (app, old) = on_another_disk();
    app.takes_no_hard_links();
    assert_eq!(app.clip_media(&app.clip(old.clip).unwrap()), old.media);
    let name = shown(&app, old.clip);
    assert!(name.starts_with(app.paths().clip_names(old.clip)), "shown as {}", name.display());
    holds(&name, &old.media);
    delete(&app, old.clip);
    holds(&old.made, &old.media);
    holds(&name, &old.media);
}

/// A clip read from another disk, made again, is made in the library, and
/// that file goes with it; 0.7.1's stays (CHANGELOG.md, 0.7.2: "Clips now
/// live in the library." "the ones already in Videos/VODscribe stay there";
/// clips.rs `own_file`).
#[test]
fn a_clip_read_from_another_disk_is_made_again_in_the_library_and_071s_file_stays() {
    let (app, old) = on_another_disk();
    let again = file_of(&made_again(&app, old.clip));
    assert!(again.starts_with(app.paths().clips()), "made at {}", again.display());
    holds(&old.made, &old.media);
    delete(&app, old.clip);
    assert!(!again.exists(), "the library's own file stayed");
    holds(&old.made, &old.media);
}

/// A clip read from another disk hands a drag 0.7.1's file itself. Made
/// again after, its new file is the app's own, and goes with it (clips.rs
/// `cut`: "so does that file itself if it was what went: the new one is the
/// app's own"; core db.rs `take_back_clip`: "Clip `id`'s file is a new one,
/// the app's own (the one handed out stays where it went)").
#[test]
fn a_clip_dragged_from_another_disk_then_made_again_takes_its_new_file_with_it() {
    let (app, old) = on_another_disk();
    app.takes_no_hard_links();
    let given = app.dragged_out(&app.clip(old.clip).unwrap());
    assert_eq!(given, old.made, "a drag here hands out the clip's own file");
    let again = file_of(&made_again(&app, old.clip));
    assert_ne!(again, given, "made again at the path another app has");
    delete(&app, old.clip);
    holds(&given, &old.media);
    assert!(!again.exists(), "the clip's new file, nobody's but the app's, stayed");
}

/// A clip whose file was deleted from 0.7.1's folder before the upgrade
/// leaves its clip bar, as one deleted since does (core library.rs, its
/// module doc: "a clip's or an edit's row is left as it was, so the app sees
/// its file gone, as before 0.7.2 (`forget_gone_clips`)"). Another file is
/// still there: the folder empty, its drive might be away (core gone.rs).
#[test]
fn a_clip_deleted_from_071s_folder_before_the_upgrade_leaves_its_bar() {
    let (folder, old) = left_by_071();
    std::fs::write(old.made.with_file_name("Another.mp4"), "another").unwrap();
    std::fs::remove_file(&old.made).unwrap();
    let app = TestApp::on(folder);
    assert_eq!(pills_back_in_the_window(&app, old.vod), Vec::<i64>::new());
    assert_eq!(app.heard("clip-removed"), [json!(old.clip)]);
}

/// A clip on a drive that's away as the library is upgraded stays on its
/// bar, and is linked in at the first start with the drive back (clips.rs
/// `forget_gone_clips`: "a drive that's away (unmounted, unplugged) takes
/// none of them"; core library.rs, its module doc: "any other value is a
/// file still to move").
#[test]
fn a_clip_on_a_drive_away_at_the_upgrade_stays_and_is_linked_in_once_its_back() {
    let (folder, old) = left_by_071();
    let videos = folder.paths().old_clips.unwrap().parent().unwrap().to_path_buf();
    let away = videos.with_file_name("Videos away");
    std::fs::rename(&videos, &away).unwrap();
    let app = TestApp::on(folder);
    assert_eq!(pills_back_in_the_window(&app, old.vod), [old.clip]);
    let folder = app.quit();
    std::fs::rename(&away, &videos).unwrap();
    let app = TestApp::on(folder);
    let clip = app.clip(old.clip).unwrap();
    assert_eq!(file_of(&clip), app.paths().clip_file(old.clip, "mp4"), "not linked in");
    assert_eq!(app.clip_media(&clip), old.media);
}
