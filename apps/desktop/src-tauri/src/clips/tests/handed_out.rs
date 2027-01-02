//! A file handed out to another app stays when its clip goes: where no
//! second name could be made for it (a disk that takes no hard links, such
//! as exFAT, on a drag; a names folder that can't be made, on Show in
//! folder), the clip's own file is what went, and deleting the clip deleted
//! it from under the app whose project used it.
//!
//! Sources, each test citing the one it states:
//! - `Db::hand_out_clip`: "it's someone else's now, so it stays when the clip goes";
//! - `delete_clip`: "and its file unless that was dragged out of the app";
//! - `handed_out`: "The clip's own file if none can be made";
//! - `show_clip`: "from there it's the user's to take".
//!
//! Decided: each make of a clip (or render of an edit) writes a file of its
//! own (`Paths::clip_make`), as one made again at the path another app was
//! given wrote over it.

use super::*;

use serde_json::json;
use vodscribe_core::settings::ClipCodec;

use vodscribe_core::testkit::{Media, PowerCut, Stalled, Theirs};

use crate::testkit::{TestApp, at};

fn file_of(clip: &Clip) -> PathBuf {
    PathBuf::from(clip.file_path.clone().expect("a made clip's file"))
}

/// Clips and edits are made as `codec` from now (Settings › Encoding).
fn codec(app: &TestApp, codec: ClipCodec) {
    let mut settings = vodscribe_core::settings::Settings::load(&app.paths().settings());
    settings.clip_codec = Some(codec);
    settings.normalized().save(&app.paths().settings()).unwrap();
}

/// Clip `clip` moved to `from`..`to`, as a resize does, and made again.
fn resized(app: &TestApp, clip: &Clip, from: &str, to: &str) -> Clip {
    app.invoke("set_clip_range", json!({ "id": clip.id, "start": at(from), "end": at(to) })).unwrap();
    app.made(clip.id)
}

/// The file at `path` as another app sees it: its bytes, and on unix which
/// file it is (its inode), so one written anew in its place shows.
fn as_given(path: &Path) -> (Vec<u8>, Option<u64>) {
    #[cfg(unix)]
    let inode = {
        use std::os::unix::fs::MetadataExt;
        std::fs::metadata(path).ok().map(|m| m.ino())
    };
    #[cfg(not(unix))]
    let inode = None;
    (std::fs::read(path).unwrap_or_default(), inode)
}

/// Edit `edit`'s video, another file than `before`, once the queue is done
/// with its render: the edit is ready before `before` is let go of
/// (`let_go_make`), so a look then would find that still there, whether it's
/// to go or to stay.
fn rendered(app: &TestApp, edit: i64, before: Option<&Path>) -> PathBuf {
    app.made(edit);
    let now = crate::edits::made_now(app.handle());
    let edit = app.db().edit(edit, now).unwrap().expect("the edit");
    assert_eq!((edit.status, edit.error.as_deref()), (ClipStatus::Ready, None));
    let video = PathBuf::from(edit.file_path.expect("its video"));
    assert!(video.is_file() && Some(video.as_path()) != before, "not rendered anew: {}", video.display());
    video
}

/// An edit of `vod`'s first 30 s, rendered, and its video shown where no
/// name can be made (a file where its names' folder goes): that video
/// itself is what went.
fn edit_shown_itself(app: &TestApp, vod: i64) -> (i64, PathBuf) {
    let edit = app.db().add_edit("Best of").unwrap().id;
    app.db().add_piece(edit, vod, (0.0, 30.0), "a", None).unwrap();
    app.invoke("render_edit_now", json!({ "id": edit })).unwrap();
    let video = rendered(app, edit, None);
    std::fs::write(app.paths().clip_names(edit), b"not a folder").unwrap();
    app.invoke("show_edit", json!({ "id": edit })).unwrap();
    assert_eq!(app.desktop().shown().pop().as_ref(), Some(&video), "no name could be made");
    (edit, video)
}

/// On a disk that takes no hard links a drag hands out the clip's own file,
/// not a copy (`linked_out`: a copy on the main thread froze the window).
/// Deleted, the clip leaves that file for the app that took it
/// (`Db::hand_out_clip`; `delete_clip`).
#[test]
fn a_clip_dragged_out_where_the_disk_takes_no_links_keeps_that_file_when_deleted() {
    let app = TestApp::new();
    app.takes_no_hard_links();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let clip = app.make_clip(vod.id, "0:10", "0:20");
    let given = app.dragged_out(&clip);
    assert_eq!(given, file_of(&clip), "a drag here hands out the clip's own file");
    app.invoke("delete_clip", json!({ "id": clip.id })).unwrap();
    assert!(app.clip(clip.id).is_none());
    assert!(given.is_file(), "the file another app took was deleted with its clip");
}

/// As above, then the delete undone: the clip comes back under its own id
/// and is made again as a file of its own, never written over the one the
/// other app took (`Paths::clip_make`: "every make writes a file of its
/// own, so none rewrites the one before, which another app may have been
/// given").
#[test]
fn a_clip_deleted_and_undone_is_made_again_beside_the_file_another_app_took() {
    let app = TestApp::new();
    app.takes_no_hard_links();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let clip = app.make_clip(vod.id, "0:10", "0:20");
    let given = app.dragged_out(&clip);
    let was = as_given(&given);
    app.invoke("delete_clip", json!({ "id": clip.id })).unwrap();
    app.invoke("undo", json!({ "view": { "kind": "vod", "id": vod.id } })).unwrap();
    let back = app.made(clip.id);
    assert_ne!(file_of(&back), given, "made again at the path another app took");
    assert!(as_given(&given) == was, "the file another app took was written over");
}

/// The same drag where the disk takes links hands out a name of its own,
/// which stays; the clip's own file goes with it (`handed_out`).
#[test]
fn a_clip_dragged_out_where_the_disk_takes_links_keeps_only_its_name() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let clip = app.make_clip(vod.id, "0:10", "0:20");
    let given = app.dragged_out(&clip);
    assert!(given.starts_with(app.paths().clip_names(clip.id)), "handed out as {given:?}");
    app.invoke("delete_clip", json!({ "id": clip.id })).unwrap();
    assert!(given.is_file(), "the name another app took");
    assert!(!file_of(&clip).exists(), "the clip's own file stayed");
}

/// Show in folder where no name can be made beside the clip's file (its
/// names' folder can't be made: a file is in its place) shows the clip's own
/// file; from there it's the user's to take, so it stays when the clip goes
/// (`show_clip`).
#[test]
fn a_clip_shown_where_no_name_can_be_made_keeps_that_file_when_deleted() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let clip = app.make_clip(vod.id, "0:10", "0:20");
    std::fs::write(app.paths().clip_names(clip.id), b"not a folder").unwrap();
    app.invoke("show_clip", json!({ "id": clip.id })).unwrap();
    let shown = app.desktop().shown().pop().expect("shown in the file manager");
    assert_eq!(shown, file_of(&clip), "no name could be made");
    app.invoke("delete_clip", json!({ "id": clip.id })).unwrap();
    assert!(shown.is_file(), "the file shown was deleted with its clip");
}

/// Show in folder where the clip's names' folder is a link to a folder of
/// the user's (a library from elsewhere may hold one) writes nothing there
/// and shows the clip's own file: names are "beside the clip's own file"
/// (`handed_out`), and a link "would lead out of the clips folder"
/// (`delete_names`).
#[cfg(unix)]
#[test]
fn a_clip_handed_out_writes_nothing_through_a_link() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let clip = app.make_clip(vod.id, "0:10", "0:20");
    let outside = vodscribe_core::testkit::TempDir::new("names-outside");
    std::os::unix::fs::symlink(&*outside, app.paths().clip_names(clip.id)).unwrap();
    app.invoke("show_clip", json!({ "id": clip.id })).unwrap();
    let written: Vec<_> = std::fs::read_dir(&*outside).unwrap().flatten().map(|e| e.file_name()).collect();
    assert!(written.is_empty(), "written outside the library: {written:?}");
    let shown = app.desktop().shown().pop().expect("shown in the file manager");
    assert_eq!(shown, file_of(&clip), "no name could be made");
}

/// Show in folder on a disk that takes no hard links shows a copy under the
/// clip's name ("a copy where it doesn't"), which stays; the clip's own file
/// goes with it (`handed_out`).
#[test]
fn a_clip_shown_where_the_disk_takes_no_links_is_a_copy_that_stays() {
    let app = TestApp::new();
    app.takes_no_hard_links();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let clip = app.make_clip(vod.id, "0:10", "0:20");
    app.invoke("show_clip", json!({ "id": clip.id })).unwrap();
    let shown = app.desktop().shown().pop().expect("shown in the file manager");
    assert!(shown.starts_with(app.paths().clip_names(clip.id)), "shown as {shown:?}");
    assert_eq!(Media::read(&shown), Media::read(&file_of(&clip)), "a copy of the clip");
    app.invoke("delete_clip", json!({ "id": clip.id })).unwrap();
    assert!(shown.is_file(), "the copy shown");
    assert!(!file_of(&clip).exists(), "the clip's own file stayed");
}

/// A copy written for Show in folder is a file of its own: a link where it's
/// written first (a library brought from elsewhere can hold one) is taken
/// away, never written through (core fresh.rs, `copy`: "never through a
/// link there").
#[test]
fn a_link_where_a_clip_s_copy_is_written_is_not_written_through() {
    let app = TestApp::new();
    app.takes_no_hard_links();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let clip = app.make_clip(vod.id, "0:10", "0:20");
    let show = || {
        app.invoke("show_clip", json!({ "id": clip.id })).unwrap();
        app.desktop().shown().pop().expect("shown in the file manager")
    };
    let copy = show();
    std::fs::remove_file(&copy).unwrap();
    let theirs = Theirs::new();
    let part = copy.with_file_name(format!(".{}.part", copy.file_name().unwrap().to_string_lossy()));
    if !theirs.linked_at(&part) {
        return;
    }
    assert_eq!(show(), copy, "shown by the same name again");
    theirs.untouched();
    assert_eq!(Media::read(&copy), Media::read(&file_of(&clip)), "a copy of the clip");
}

/// A stretch dragged straight out of the window is a clip made only for the
/// drag, forgotten at the next start (`tidy_at_start`): its own file,
/// handed out where the disk takes no links, stays.
#[test]
fn a_clip_made_only_for_a_drag_keeps_the_file_it_handed_out_at_the_next_start() {
    let app = TestApp::new();
    app.takes_no_hard_links();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let clip = app.run(crate::clips::add_clip(app.handle().clone(), vod.id, at("0:10"), at("0:20"), Some(false)));
    let clip = app.made(clip.unwrap().id);
    let given = app.dragged_out(&clip);
    let app = TestApp::on(app.quit());
    assert!(app.clip(clip.id).is_none(), "forgotten at the start");
    assert!(given.is_file(), "the file another app took was deleted at the next start");
}

/// Several clips deleted at once leave the file another app was given, as
/// one does (`delete_clips`, `delete_clip`).
#[test]
fn clips_deleted_together_keep_the_file_another_app_was_given() {
    let app = TestApp::new();
    app.takes_no_hard_links();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let a = app.make_clip(vod.id, "0:10", "0:20");
    let b = app.make_clip(vod.id, "0:30", "0:40");
    let given = app.dragged_out(&a);
    app.invoke("delete_clips", json!({ "ids": [a.id, b.id] })).unwrap();
    assert!(app.clips(vod.id).is_empty());
    assert!(given.is_file(), "the file another app took was deleted with its clip");
    assert!(!file_of(&b).exists(), "the clip nobody took kept its file");
}

/// Removing a VOD deletes its clips' files unless another app took them
/// (vods.rs `delete_vod`).
#[test]
fn a_vod_removed_keeps_the_clip_file_another_app_was_given() {
    let app = TestApp::new();
    app.takes_no_hard_links();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let clip = app.make_clip(vod.id, "0:10", "0:20");
    let given = app.dragged_out(&clip);
    app.invoke("delete_vod", json!({ "id": vod.id, "anyway": true })).unwrap();
    assert!(app.clip(clip.id).is_none(), "its clip is still there");
    assert!(given.is_file(), "the file another app took was deleted with its VOD");
}

/// A clip made again in another format (codec changed in Settings, made
/// again as the page asks by its range) deletes its file in the format
/// before (`cut`), but not one another app was given: the old name stays for
/// the editor whose project uses it (`handed_out`). The new one is the
/// app's own, and goes with the clip.
#[test]
fn a_clip_made_again_in_another_format_keeps_the_file_another_app_was_given() {
    let app = TestApp::new();
    app.takes_no_hard_links();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let clip = app.make_clip(vod.id, "0:10", "0:20");
    let given = app.dragged_out(&clip);
    let mut settings = vodscribe_core::settings::Settings::load(&app.paths().settings());
    settings.clip_codec = Some(ClipCodec::Prores);
    settings.normalized().save(&app.paths().settings()).unwrap();
    app.invoke("set_clip_range", json!({ "id": clip.id, "start": clip.start, "end": clip.end })).unwrap();
    let again = app.made(clip.id);
    let new = file_of(&again);
    assert_ne!(new, given, "made again as a MOV");
    assert!(given.is_file(), "the file another app took was deleted as its clip was made again");
    app.invoke("delete_clip", json!({ "id": clip.id })).unwrap();
    assert!(given.is_file(), "the file another app took was deleted with its clip");
    assert!(!new.exists(), "the clip's new file, nobody's but the app's, stayed");
}

/// A file the app couldn't delete is tried again later (files.rs
/// `Leftovers`): one another app was given is never on that list, so it
/// isn't deleted once that app lets go of it either (on Windows, a file in
/// use can't be deleted, and goes once it's let go).
#[cfg(unix)]
#[test]
fn a_file_another_app_was_given_is_never_left_to_delete_later() {
    use std::os::unix::fs::PermissionsExt;
    let app = TestApp::new();
    app.takes_no_hard_links();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let clip = app.make_clip(vod.id, "0:10", "0:20");
    let given = app.dragged_out(&clip);
    // A folder that can't be written to holds its files, as Windows holds one open.
    let clips = app.paths().vod_home(vod.id).clips();
    let mode = |m| std::fs::set_permissions(&clips, std::fs::Permissions::from_mode(m)).unwrap();
    mode(0o555);
    let deleted = app.invoke("delete_clip", json!({ "id": clip.id }));
    mode(0o755);
    deleted.unwrap();
    assert!(!crate::files::left_to_delete().contains(&given), "listed to delete later");
    crate::files::delete_leftovers();
    assert!(given.is_file(), "the file another app took was deleted");
}

/// An edit's video is handed out as a clip's is (edits.rs `show_edit`,
/// `clips::handed_out`): shown where no name can be made, it's the edit's own
/// file, which stays when the edit goes (`delete_edit`).
#[test]
fn an_edit_shown_where_no_name_can_be_made_keeps_that_video_when_deleted() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let edit = app.db().add_edit("Best of").unwrap().id;
    app.db().add_piece(edit, vod.id, (0.0, 30.0), "a", None).unwrap();
    app.invoke("render_edit_now", json!({ "id": edit })).unwrap();
    let rendered = || app.db().edit(edit, Default::default()).unwrap().filter(|e| e.status == ClipStatus::Ready);
    vodscribe_core::testkit::eventually("the edit rendered", || rendered().is_some());
    let video = PathBuf::from(rendered().and_then(|e| e.file_path).expect("its video"));
    std::fs::write(app.paths().clip_names(edit), b"not a folder").unwrap();
    app.invoke("show_edit", json!({ "id": edit })).unwrap();
    let shown = app.desktop().shown().pop().expect("shown in the file manager");
    assert_eq!(shown, video, "no name could be made");
    app.invoke("delete_edit", json!({ "id": edit })).unwrap();
    assert!(shown.is_file(), "the video shown was deleted with its edit");
}

/// A clip whose file is still in 0.7.1's clip folder and went itself to
/// another app (its Videos folder and the library on two disks: no hard link
/// can be made) is the app's own again once it's made in the library: the new
/// file goes with the clip, and the old one stays (`record_made`: "and as the
/// app's own, whatever became of the one before"; `own_file`: "not one read
/// from 0.7.1's clip folder, which stays there"). At `record_made`, below the
/// cut: a library as 0.7.1 left it can't be made at the command seam yet.
#[test]
fn a_clip_made_again_from_0_7_1_s_folder_is_the_app_s_own_though_the_old_file_was_given() {
    let root = vodscribe_core::testkit::TempDir::new("old-given");
    let videos = root.join("Videos/VODscribe");
    let paths = vodscribe_core::Paths::new(root.join("lib")).with_old_clips(&videos);
    paths.ensure().unwrap();
    let old = videos.join("A talk.mp4");
    std::fs::create_dir_all(&videos).unwrap();
    std::fs::write(&old, b"0.7.1's").unwrap();
    let db = Db::open_in(&paths).unwrap();
    let vod = vodscribe_core::testkit::library::add_site_vod(&db, "youtube", "x", "t", 60.0).id;
    let id = db.add_clip(vod, 10.0, 20.0, "A talk", true).unwrap().id;
    let sql = format!("UPDATE renders SET status = 'ready', file_path = ?1 WHERE clip_id = {id}");
    vodscribe_core::testkit::library::beside(&paths.db()).execute(&sql, [old.to_string_lossy()]).unwrap();
    let file = || PathBuf::from(db.clip(id).unwrap().unwrap().file_path.expect("its file"));
    assert_eq!(file(), old, "not read from 0.7.1's folder");
    // As a drag notes it where no name could be made.
    hand_out(&db, &paths, id, &old).unwrap();
    let new = db.next_clip_file(id, "mp4").unwrap();
    std::fs::create_dir_all(new.parent().unwrap()).unwrap();
    std::fs::write(&new, b"made again").unwrap();
    let made_of = db.made_of_now(id).unwrap();
    let recorded = record_made(&db, id, &new, &made_of, None, |db, path| {
        db.set_clip_file(id, 10.0, 20.0, ClipStatus::Ready, Some(path), None)
    });
    assert!(recorded.unwrap());
    assert_eq!(file(), new);
    let goes = file_to_let_go(&db, id, Some(new.to_string_lossy().into_owned())).unwrap();
    let_go_files(&paths, id, goes.as_deref(), db.clip_handed_out(id).unwrap());
    assert!(!new.exists(), "the new file is taken for the one given away: it stayed");
    assert!(old.is_file(), "the file another app has went");
}

/// A clip made again in the format it was (resized) is a new file: the one
/// another app was given stays as it was, the same file byte for byte, and
/// the clip plays its new one (`cut`, `Db::next_clip_file`; every make writes
/// a file of its own, as above).
#[test]
fn a_clip_made_again_in_the_same_format_keeps_the_file_another_app_was_given() {
    let app = TestApp::new();
    app.takes_no_hard_links();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let clip = app.make_clip(vod.id, "0:10", "0:20");
    let given = app.dragged_out(&clip);
    let before = as_given(&given);
    let again = resized(&app, &clip, "0:30", "0:35");
    assert_eq!(as_given(&given), before, "the file another app took was written over");
    let new = file_of(&again);
    assert_ne!(new, given, "made again at the path another app has");
    let media = app.clip_media(&again);
    let new_range =
        media.cut_from.as_ref().is_some_and(|c| (c.1 - 30.0).abs() < 0.01) && (media.duration - 5.0).abs() < 0.01;
    assert!(new_range, "the clip plays {media:?}, not 0:30 to 0:35");
    app.invoke("delete_clip", json!({ "id": clip.id })).unwrap();
    assert_eq!(as_given(&given), before, "the file another app took was deleted with its clip");
    assert!(!new.exists(), "the clip's new file, nobody's but the app's, stayed");
}

/// Made again as a MOV and then as an MP4 again, the clip never comes back
/// to the path another app was given: that file stays as it was through both,
/// and after the clip is deleted (the second remake once wrote over it and
/// the delete took it).
#[test]
fn a_clip_made_again_as_a_mov_and_back_keeps_the_file_another_app_was_given() {
    let app = TestApp::new();
    app.takes_no_hard_links();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let clip = app.make_clip(vod.id, "0:10", "0:20");
    let given = app.dragged_out(&clip);
    let before = as_given(&given);
    codec(&app, ClipCodec::Prores);
    let mov = resized(&app, &clip, "0:10", "0:20");
    codec(&app, ClipCodec::H264);
    let mp4 = resized(&app, &mov, "0:10", "0:20");
    assert_ne!(file_of(&mp4), given, "made again at the path another app has");
    assert!(file_of(&mp4).is_file() && !file_of(&mov).exists(), "plays its newest file, the MOV gone");
    assert_eq!(as_given(&given), before, "the file another app took was written over");
    app.invoke("delete_clip", json!({ "id": clip.id })).unwrap();
    assert_eq!(as_given(&given), before, "the file another app took was deleted with its clip");
}

/// An edit rendered again as it was is a new video: the one another app was
/// given stays as it was, and the edit plays its new one (render_edit,
/// `Db::next_clip_file`; decided: an edit's renders are as a clip's makes).
#[test]
fn an_edit_rendered_again_in_the_same_format_keeps_the_video_another_app_was_given() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let (edit, given) = edit_shown_itself(&app, vod.id);
    let before = as_given(&given);
    app.invoke("render_edit_now", json!({ "id": edit })).unwrap();
    let new = rendered(&app, edit, Some(&given));
    assert_eq!(as_given(&given), before, "the video another app took was written over");
    app.invoke("delete_edit", json!({ "id": edit })).unwrap();
    assert_eq!(as_given(&given), before, "the video another app took was deleted with its edit");
    assert!(!new.exists(), "the edit's new video, nobody's but the app's, stayed");
}

/// An edit rendered as a MOV and then as an MP4 again never comes back to
/// the path another app was given.
#[test]
fn an_edit_rendered_as_a_mov_and_back_keeps_the_video_another_app_was_given() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let (edit, given) = edit_shown_itself(&app, vod.id);
    let before = as_given(&given);
    codec(&app, ClipCodec::Prores);
    app.invoke("render_edit_now", json!({ "id": edit })).unwrap();
    let mov = rendered(&app, edit, Some(&given));
    codec(&app, ClipCodec::H264);
    app.invoke("render_edit_now", json!({ "id": edit })).unwrap();
    let mp4 = rendered(&app, edit, Some(&mov));
    assert_ne!(mp4, given, "rendered again at the path another app has");
    assert!(!mov.exists(), "the MOV between them stayed");
    assert_eq!(as_given(&given), before, "the video another app took was written over");
    app.invoke("delete_edit", json!({ "id": edit })).unwrap();
    assert_eq!(as_given(&given), before, "the video another app took was deleted with its edit");
}

/// An edit deleted as its render in another format ends: the delete keeps
/// the video another app was given, and the render, finding the edit gone,
/// leaves it too. The render is held at a `Gate` and `delete_edit`'s steps
/// before it stops the render run while it's held.
#[test]
fn an_edit_deleted_as_its_render_ends_keeps_the_video_another_app_was_given() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let (edit, given) = edit_shown_itself(&app, vod.id);
    codec(&app, ClipCodec::Prores);
    let held = vodscribe_core::testkit::Gate::new();
    app.ffmpeg.holds_at(0.5, &held);
    app.invoke("render_edit_now", json!({ "id": edit })).unwrap();
    held.reached();
    // `delete_edit` up to its `state.clips.cancel(id)`.
    let files = |gone: &crate::edits::EditGone| crate::edits::let_go_files(&app.paths(), edit, gone);
    crate::edits::delete_edit_in(&app.db(), edit, &[], |_| false, files, |_| {}).unwrap();
    held.open();
    vodscribe_core::testkit::eventually("the render ended", || app.state().clips.listed().0.is_none());
    assert!(given.is_file(), "the video another app was given was deleted by the render that ended");
}

/// A clip made again while a drag of its own file is under way: once the
/// drop is over, only the file the drag gave is another app's; the clip's
/// new one is the app's, and goes with it (the file the drag gave is noted as
/// it's given, `hand_out_made`, and the remake takes the clip back, `cut`).
#[test]
fn a_clip_made_again_during_its_drag_lets_its_new_file_go_with_it() {
    let app = TestApp::new();
    app.takes_no_hard_links();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let clip = app.make_clip(vod.id, "0:10", "0:20");
    let name = drag_name(&app.db(), vodscribe_core::settings::ClipFormat::Mp4, clip.id);
    let drag = DragOut::new(app.handle().clone(), vec![(clip.id, name)]);
    let Made::Ready(given) = drag.file(0) else { panic!("not handed out") };
    assert_eq!(given, file_of(&clip));
    let again = resized(&app, &clip, "0:30", "0:35");
    drag.taken();
    let new = file_of(&again);
    app.invoke("delete_clip", json!({ "id": clip.id })).unwrap();
    assert!(!new.exists(), "the clip's new file, nobody else's, stayed as if another app had it");
}

/// A clip whose own file went, shown in its folder later (a copy under its
/// name, `hand_out`), still keeps that file: the name handed out after
/// doesn't take back the file before it (`Db::hand_out_shown`: "One whose own
/// file itself went stays so till its next make").
#[test]
fn a_name_handed_out_after_the_clip_s_own_file_keeps_that_file() {
    let app = TestApp::new();
    app.takes_no_hard_links();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let clip = app.make_clip(vod.id, "0:10", "0:20");
    let given = app.dragged_out(&clip);
    app.invoke("show_clip", json!({ "id": clip.id })).unwrap();
    let shown = app.desktop().shown().pop().unwrap();
    assert!(shown.starts_with(app.paths().clip_names(clip.id)), "a copy: {shown:?}");
    app.invoke("delete_clip", json!({ "id": clip.id })).unwrap();
    assert!(given.is_file(), "the file another app took was deleted after a later Show in folder");
}

/// The same for an edit: its video itself went (Show in folder, no name
/// could be made), then shown under its name once one can be: the video
/// stays when the edit goes (`Db::hand_out_shown`: "One whose own file itself
/// went stays so till its next make").
#[test]
fn a_name_handed_out_after_the_edit_s_own_video_keeps_that_video() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let (edit, given) = edit_shown_itself(&app, vod.id);
    std::fs::remove_file(app.paths().clip_names(edit)).unwrap();
    app.invoke("show_edit", json!({ "id": edit })).unwrap();
    let shown = app.desktop().shown().pop().unwrap();
    assert!(shown.starts_with(app.paths().clip_names(edit)), "under its name: {shown:?}");
    app.invoke("delete_edit", json!({ "id": edit })).unwrap();
    assert!(given.is_file(), "the video another app took was deleted after a later Show in folder");
}

/// The files (not folders) in `dir`, by name.
fn files_in(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// A make the library didn't record (the clip was resized as its ffmpeg
/// ended, so it's made again) is nobody's: it goes, and doesn't stay in the
/// clips folder once the clip is deleted (`cut`). The window, ffmpeg done
/// and the library not yet taken, is held open by holding the library as
/// ffmpeg ends. `set_clip_range`'s stop lands on that make, whose cut queues
/// the clip again; the remake begins before the command's own queue, so the
/// clip is both being made and waiting, and its delete takes it out of the
/// queue but leaves the remake to end (CI run 43055187212, where this order
/// came by chance).
#[test]
fn a_make_the_library_did_not_record_goes() {
    use vodscribe_core::testkit::{Gate, eventually};
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let clip = app.make_clip(vod.id, "0:10", "0:20");
    let held = Gate::new();
    app.ffmpeg.holds_at(0.5, &held);
    app.invoke("set_clip_range", json!({ "id": clip.id, "start": at("0:30"), "end": at("0:35") })).unwrap();
    held.reached();
    let second = app.paths().clip_make(clip.id, 2, "mp4");
    let next = Gate::new();
    {
        let db = app.db();
        held.open();
        eventually("the make's file written", || second.is_file());
        // `set_clip_range` as ffmpeg ended: the range in the library, and
        // its stop while the cut waits for the library.
        db.set_clip_range(clip.id, at("0:40"), at("0:45")).unwrap();
        app.ffmpeg.holds_at(0.5, &next);
        app.state().clips.stop(clip.id);
    }
    // The cut, queuing the clip again, has ended, and the remake has begun
    // (its file, the next unrecorded make, is the same path) ...
    next.reached();
    // ... before the command's queue.
    app.state().clips.queue_once(&app.db(), clip.id);
    app.invoke("delete_clip", json!({ "id": clip.id })).unwrap();
    next.open();
    eventually("the clips' queue idle", || {
        let (running, waiting) = app.state().clips.listed();
        running.is_none() && waiting.is_empty()
    });
    let left = files_in(&app.paths().vod_home(vod.id).clips());
    assert!(!second.exists(), "a make never recorded, nobody's, stays after its clip is deleted: {left:?}");
}

/// A clip deleted as its make ends, its encode over and the library not yet
/// told, leaves no file: that make is nobody's (`cut`: "Deleted while it was
/// being cut, or moved as ffmpeg ended (it's queued again): this make is
/// nobody's, and none will record it."). The delete's stop comes too late to
/// stop ffmpeg, so it's the cut's end that finds the clip gone.
#[test]
fn a_clip_deleted_as_its_make_ends_leaves_no_file() {
    use vodscribe_core::testkit::{Gate, eventually};
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let ended = Gate::new();
    app.holds_cut_ends(&ended);
    let clip = app.add_clip(vod.id, "0:10", "0:20").unwrap();
    ended.reached();
    let made = app.paths().clip_make(clip.id, 1, "mp4");
    assert!(made.is_file(), "its encode over");
    app.invoke("delete_clip", json!({ "id": clip.id })).unwrap();
    ended.open();
    eventually("the clips' queue idle", || app.state().clips.listed() == (None, Vec::new()));
    let left = files_in(&app.paths().vod_home(vod.id).clips());
    assert!(!made.exists(), "the make of a clip deleted as it ended stays: {left:?}");
}

/// Clip `clip`, whose own file `given` another app took, made again by
/// `remake`, then deleted as that make ends and the delete undone before the
/// make is recorded: the make is recorded for the clip brought back (it's
/// of what that clip is), and the file the other app took stays
/// (`Db::hand_out_clip`: "it's someone else's now, so it stays when the clip
/// goes"). The make let go of the file the clip had as it began, which the
/// clip brought back never had.
fn deleted_as_its_remake_ends_and_undone(app: &TestApp, vod: i64, clip: i64, given: &Path, remake: impl Fn()) {
    use vodscribe_core::testkit::Gate;
    let ended = Gate::new();
    app.holds_cut_ends(&ended);
    remake();
    ended.reached();
    app.invoke("delete_clip", json!({ "id": clip })).unwrap();
    app.invoke("undo", json!({ "view": { "kind": "vod", "id": vod } })).unwrap();
    ended.open();
    app.made(clip);
    assert!(given.is_file(), "the file another app took was deleted");
}

/// As above, for a clip cut (one piece as it came: `clips::cut`).
#[test]
fn a_clip_deleted_as_its_cut_ends_and_undone_keeps_the_file_another_app_took() {
    let app = TestApp::new();
    app.takes_no_hard_links();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let clip = app.make_clip(vod.id, "0:10", "0:20");
    let given = app.dragged_out(&clip);
    deleted_as_its_remake_ends_and_undone(&app, vod.id, clip.id, &given, || {
        app.invoke("set_clip_range", json!({ "id": clip.id, "start": at("0:10"), "end": at("0:25") })).unwrap();
    });
}

/// As above, for a clip rendered (a stretch taken out in the editor:
/// `edits::render_edit`).
#[test]
fn a_clip_deleted_as_its_render_ends_and_undone_keeps_the_file_another_app_took() {
    let app = TestApp::new();
    app.takes_no_hard_links();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let clip = app.make_clip(vod.id, "0:10", "0:20");
    app.invoke("remove_stretch", json!({ "id": clip.id, "from": 2.0, "to": 3.0 })).unwrap();
    let clip = app.made(clip.id);
    let given = app.dragged_out(&clip);
    deleted_as_its_remake_ends_and_undone(&app, vod.id, clip.id, &given, || {
        app.invoke("remove_stretch", json!({ "id": clip.id, "from": 5.0, "to": 6.0 })).unwrap();
    });
}

/// On a disk without hard links a drag hands out the clip's own file as the
/// app it's let go on asks; a remake that ends before the drop is over
/// keeps that file, as it's noted handed out when it's given, not at the
/// drop (`hand_out_made`).
#[test]
fn a_clip_made_again_before_the_drop_keeps_the_own_file_the_drag_gave() {
    let app = TestApp::new();
    app.takes_no_hard_links();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let clip = app.make_clip(vod.id, "0:10", "0:20");
    let name = drag_name(&app.db(), vodscribe_core::settings::ClipFormat::Mp4, clip.id);
    let drag = DragOut::new(app.handle().clone(), vec![(clip.id, name)]);
    let Made::Ready(given) = drag.file(0) else { panic!("not handed out") };
    assert_eq!(given, file_of(&clip), "the own file");
    let before = as_given(&given);
    resized(&app, &clip, "0:30", "0:35");
    assert_eq!(as_given(&given), before, "the file the drag handed out went with a remake before the drop");
    drag.taken();
    app.invoke("delete_clip", json!({ "id": clip.id })).unwrap();
    assert_eq!(as_given(&given), before, "the file the drag handed out was deleted with its clip");
}

/// Noting that waits for no other connection's write: the drag asks on the
/// window's thread. The clip counts as still being made till it can be noted
/// (`hand_out_made`: "it isn't handed out yet either").
#[test]
fn a_clips_own_file_isnt_waited_for_by_a_drag_while_the_library_is_written_to() {
    let app = TestApp::new();
    app.takes_no_hard_links();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let clip = app.make_clip(vod.id, "0:10", "0:20");
    let drag = DragOut::new(app.handle().clone(), vec![(clip.id, "Day 3.mp4".into())]);
    let stalled = Stalled::at(&app.paths());
    assert!(matches!(drag.file(0), Made::Making), "handed out unnoted");
    let waited = stalled.waited_here();
    assert!(waited < Duration::from_secs(1), "the window stood still for {waited:?}");
    drop(stalled);
    // (Asked again, as the drag does: the app's own writes that waited may be first.)
    let mut given = None;
    vodscribe_core::testkit::eventually("the clip handed out", || {
        if let Made::Ready(file) = drag.file(0) {
            given = Some(file);
        }
        given.is_some()
    });
    let given = given.unwrap();
    assert_eq!(given, file_of(&clip));
    assert!(app.db().clip_file_handed_out(clip.id).unwrap(), "not noted");
}

/// The same where the disk takes links: the drag hands out a name, which a
/// remake never touches.
#[test]
fn a_clip_made_again_before_the_drop_keeps_the_name_the_drag_gave() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let clip = app.make_clip(vod.id, "0:10", "0:20");
    let name = drag_name(&app.db(), vodscribe_core::settings::ClipFormat::Mp4, clip.id);
    let drag = DragOut::new(app.handle().clone(), vec![(clip.id, name)]);
    let Made::Ready(given) = drag.file(0) else { panic!("not handed out") };
    assert!(given.starts_with(app.paths().clip_names(clip.id)), "a name: {given:?}");
    resized(&app, &clip, "0:30", "0:35");
    drag.taken();
    assert!(given.is_file(), "the name the drag handed out went with the remake");
}

/// Clip `clip` dragged out of the window and let go on an app that takes
/// copies written for it (Finder, Explorer), through the kit's drag: the
/// name its copy was written from, which that app never took.
fn copied_out(app: &TestApp, clip: &Clip) -> PathBuf {
    use crate::testkit::{LetGo, Receiver};
    app.drag_out(&[clip.id]).unwrap();
    let drag = app.drags().last();
    drag.let_go(LetGo::On(Receiver::taking_copies("Finder")));
    assert_eq!(app.drag_ended()["delivered"], json!(true), "clip {} not copied out", clip.id);
    let given = drag.given();
    assert_eq!(given.len(), 1, "clip {} not handed out", clip.id);
    given[0].clone()
}

/// Every clip's file left in the library, at any depth of its clips' folders.
fn left_in_clips(app: &TestApp) -> Vec<PathBuf> {
    let mut left = Vec::new();
    let mut dirs = app.paths().folders().of(|home| home.clips());
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            if entry.file_type().is_ok_and(|t| t.is_dir()) {
                dirs.push(entry.path());
            } else {
                left.push(entry.path());
            }
        }
    }
    left
}

/// A clip copied out to an app that takes copies, then made again and
/// deleted, leaves nothing in the library: the name its copy was written
/// from was never another app's, so it goes with the make it held (`cut`;
/// `delete_clip`: "its file unless that was dragged out").
#[test]
fn a_clip_copied_out_then_made_again_and_deleted_leaves_nothing() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let clip = app.make_clip(vod.id, "0:10", "0:20");
    let name = copied_out(&app, &clip);
    assert!(name.starts_with(app.paths().clip_names(clip.id)), "a name: {name:?}");
    resized(&app, &clip, "0:30", "0:35");
    app.invoke("delete_clip", json!({ "id": clip.id })).unwrap();
    let left = left_in_clips(&app);
    assert!(left.is_empty(), "files left in the clips folder after the clip went: {left:?}");
}

/// The same made again by a change in the editor, which renders it
/// (`edits::render_edit`).
#[test]
fn a_clip_copied_out_then_changed_in_the_editor_and_deleted_leaves_nothing() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let clip = app.make_clip(vod.id, "0:10", "0:20");
    copied_out(&app, &clip);
    app.invoke("remove_stretch", json!({ "id": clip.id, "from": 1.0, "to": 10.0 })).unwrap();
    app.made(clip.id);
    app.invoke("delete_clip", json!({ "id": clip.id })).unwrap();
    let left = left_in_clips(&app);
    assert!(left.is_empty(), "files left in the clips folder after the clip went: {left:?}");
}

/// A name another app took stays through a remake and the clip's delete,
/// though the make it held is gone (decided: the make before goes, unless it
/// was handed out; then it stays).
#[test]
fn a_name_another_app_took_stays_when_its_clip_is_made_again_and_deleted() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let clip = app.make_clip(vod.id, "0:10", "0:20");
    let given = app.dragged_out(&clip);
    let before = as_given(&given);
    resized(&app, &clip, "0:30", "0:35");
    assert_eq!(as_given(&given), before, "the name another app took went with the remake");
    app.invoke("delete_clip", json!({ "id": clip.id })).unwrap();
    assert_eq!(as_given(&given), before, "the name another app took went with its clip");
}

/// An edit's video rendered again while a drag of it is under way: the name
/// the drag gave stays, as the app it's let go on may yet take it, and that
/// app gets it (`edits::drag_edit`, `let_go_make`).
#[test]
fn an_edit_rendered_again_during_its_drag_keeps_the_name_the_drag_gave() {
    use crate::testkit::{LetGo, Receiver};
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let edit = app.db().add_edit("Best of").unwrap().id;
    app.db().add_piece(edit, vod.id, (0.0, 30.0), "a", None).unwrap();
    app.invoke("render_edit_now", json!({ "id": edit })).unwrap();
    let video = rendered(&app, edit, None);
    app.invoke("drag_edit", json!({ "id": edit, "drag": 1 })).unwrap();
    let drag = app.drags().last();
    let mut names: Vec<_> =
        left_in_clips(&app).into_iter().filter(|f| f.starts_with(app.paths().clip_names(edit))).collect();
    assert_eq!(names.len(), 1, "handed out as {names:?}");
    let name = names.remove(0);
    let before = as_given(&name);
    app.invoke("render_edit_now", json!({ "id": edit })).unwrap();
    rendered(&app, edit, Some(&video));
    assert_eq!(as_given(&name), before, "the name the drag gave went with the render");
    drag.let_go(LetGo::On(Receiver::taking_files("Kdenlive")));
    app.drag_ended();
    assert_eq!(drag.given(), std::slice::from_ref(&name));
    app.invoke("delete_edit", json!({ "id": edit })).unwrap();
    assert_eq!(as_given(&name), before, "the name another app took went with its edit");
}

/// The same where no name could be made for it: the drag gives the edit's own
/// video, which a render before the drop leaves for the app that takes it. The
/// new one is nobody else's, and goes with the edit: noted at the drop as gone
/// itself, it stayed in the clips folder for good (`edits::drag_edit`).
#[test]
fn an_edit_rendered_again_during_a_drag_of_its_own_video_lets_the_new_one_go_with_it() {
    use crate::testkit::{LetGo, Receiver};
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let edit = app.edit_of(&[(vod.id, 0.0, 30.0)]);
    app.invoke("render_edit_now", json!({ "id": edit })).unwrap();
    let video = rendered(&app, edit, None);
    std::fs::write(app.paths().clip_names(edit), b"not a folder").unwrap();
    app.invoke("drag_edit", json!({ "id": edit, "drag": 1 })).unwrap();
    let drag = app.drags().last();
    let before = as_given(&video);
    app.invoke("render_edit_now", json!({ "id": edit })).unwrap();
    let new = rendered(&app, edit, Some(&video));
    assert_eq!(as_given(&video), before, "the video the drag gave went with the render");
    drag.let_go(LetGo::On(Receiver::taking_files("Kdenlive")));
    app.drag_ended();
    assert_eq!(drag.given(), std::slice::from_ref(&video), "its own video");
    app.invoke("delete_edit", json!({ "id": edit })).unwrap();
    assert_eq!(as_given(&video), before, "the video another app took went with its edit");
    assert!(!new.exists(), "the edit's new video, nobody else's, stayed as if another app had it");
}

/// VOD `vod`'s kept video, dragged out of the library onto an app that takes
/// the files themselves: the file that app was given.
fn kept_dragged_out(app: &TestApp, vod: i64) -> PathBuf {
    use crate::testkit::{LetGo, Receiver};
    app.drag_out_rows(&[format!("vod:{vod}")]).unwrap();
    let drag = app.drags().last();
    drag.let_go(LetGo::On(Receiver::taking_files("Kdenlive")));
    app.drag_ended();
    drag.given().remove(0)
}

/// A file another app was given, by a drag or from Show in folder, stays when
/// its clip, edit or VOD's video is deleted after a power cut that came just
/// after: that it went is on the disk by then (clips.rs `keep_note`).
#[test]
fn a_file_given_to_another_app_stays_with_its_clip_deleted_after_a_power_cut() {
    for how in ["a clip dragged", "a clip shown", "an edit shown", "a VOD dragged"] {
        let app = TestApp::new();
        let vod = app.add_video_file("Day 3.mp4", 60.0);
        let edit = app.edit_of(&[(vod.id, 0.0, 30.0)]);
        app.invoke("render_edit_now", json!({ "id": edit })).unwrap();
        rendered(&app, edit, None);
        let clip = app.make_clip(vod.id, "0:10", "0:20");
        let kept = app.add_site_vod("peertube", "day-4", "Day 4", 60.0).id;
        let video = app.paths().source_video(kept, "mp4");
        std::fs::create_dir_all(video.parent().unwrap()).unwrap();
        Media::video(60.0).write(&video);
        app.db().set_media_path(kept, Some(&video.to_string_lossy())).unwrap();
        let cut = PowerCut::coming(&app.paths());
        let shown = |command: &str, id: i64| {
            app.invoke(command, json!({ "id": id })).unwrap();
            app.desktop().shown().last().cloned().expect("nothing shown")
        };
        let (given, delete, id) = match how {
            "a clip dragged" => (app.dragged_out(&clip), "delete_clip", clip.id),
            "a clip shown" => (shown("show_clip", clip.id), "delete_clip", clip.id),
            "a VOD dragged" => (kept_dragged_out(&app, kept), "delete_video", kept),
            _ => (shown("show_edit", edit), "delete_edit", edit),
        };
        app.threads_done();
        let folder = app.kill();
        cut.strikes();
        let next = TestApp::on(folder);
        next.invoke(delete, json!({ "id": id })).unwrap();
        assert!(given.is_file(), "{how}: the file another app has went");
    }
}

/// A file another app was given as the library refused to note so (its disk
/// full) stays when its clip or edit is deleted later: it's noted once the
/// library takes that (clips.rs `note_given`: "never noted, the file would be
/// deleted with its clip, from under the project that uses it").
#[test]
fn a_file_given_as_the_library_refused_to_note_it_stays_with_its_clip_deleted_later() {
    use vodscribe_core::testkit::{eventually, library};
    for how in ["a clip dragged", "a clip dragged on a disk without hard links", "an edit shown"] {
        let app = TestApp::new();
        let vod = app.add_video_file("Day 3.mp4", 60.0);
        let edit = app.edit_of(&[(vod.id, 0.0, 30.0)]);
        app.invoke("render_edit_now", json!({ "id": edit })).unwrap();
        rendered(&app, edit, None);
        let clip = app.make_clip(vod.id, "0:10", "0:20");
        if how.ends_with("hard links") {
            app.takes_no_hard_links();
        }
        let refusing = library::refuses(&app.paths().db(), "UPDATE OF handed_out ON renders");
        let (given, delete, id) = if how == "an edit shown" {
            app.invoke("show_edit", json!({ "id": edit })).unwrap();
            (app.desktop().shown().pop().expect("nothing shown"), "delete_edit", edit)
        } else {
            (app.dragged_out(&clip), "delete_clip", clip.id)
        };
        assert!(refusing.tried(), "{how}: not noted at all");
        refusing.takes();
        let noted = || app.db().clip_handed_out(id).unwrap();
        eventually("it's noted", noted);
        // (Each note of it: a drag's is noted as given, and as taken.)
        app.threads_done();
        app.invoke(delete, json!({ "id": id })).unwrap();
        assert!(given.is_file(), "{how}: the file another app has went");
    }
}

/// A clip or an edit deleted while a drag is handing it out keeps the name
/// the drag gave: the app it's let go on may yet take it (`after_delete`: "A
/// drag handing it out now keeps its names, as the app it's let go on may yet
/// take them").
#[test]
fn a_clip_or_edit_deleted_during_its_drag_keeps_the_name_the_drag_gave() {
    use crate::testkit::{LetGo, Receiver};
    for (command, args) in [("delete_clip", "id"), ("delete_clips", "ids"), ("delete_edit", "id")] {
        let app = TestApp::new();
        let vod = app.add_video_file("Day 3.mp4", 60.0);
        let given = if command == "delete_edit" {
            let edit = app.edit_of(&[(vod.id, 0.0, 30.0)]);
            app.invoke("render_edit_now", json!({ "id": edit })).unwrap();
            rendered(&app, edit, None);
            app.invoke("drag_edit", json!({ "id": edit, "drag": 1 })).unwrap();
            app.invoke(command, json!({ args: edit })).unwrap();
            let drag = app.drags().last();
            drag.let_go(LetGo::On(Receiver::taking_files("Kdenlive")));
            app.drag_ended();
            drag.given()[0].clone()
        } else {
            let clip = app.make_clip(vod.id, "0:10", "0:20");
            let name = drag_name(&app.db(), vodscribe_core::settings::ClipFormat::Mp4, clip.id);
            let drag = DragOut::new(app.handle().clone(), vec![(clip.id, name)]);
            let Made::Ready(given) = drag.file(0) else { panic!("not handed out") };
            let which = if args == "ids" { json!([clip.id]) } else { json!(clip.id) };
            app.invoke(command, json!({ args: which })).unwrap();
            drag.taken();
            drag.over();
            given
        };
        assert!(given.is_file(), "{command}: the file the drag gave went before it was let go");
    }
}

/// Clip `clip`, a name of an earlier make of it taken by another app
/// (`given`): the name its make now was copied out by goes when it's made
/// again, and once the clip is deleted only `given` is left (`let_go_make`:
/// "Names of makes before it aren't this file, and stay").
fn leaves_only_the_name_taken(app: &TestApp, clip: &Clip, given: &Path) {
    let before = as_given(given);
    let copied = copied_out(app, clip);
    assert_ne!(copied, given, "copied out by the name another app has");
    resized(app, clip, "0:40", "0:50");
    assert!(!copied.exists(), "a name nobody took stayed once its make was gone: {copied:?}");
    assert_eq!(as_given(given), before, "the name another app took went with a later make");
    app.invoke("delete_clip", json!({ "id": clip.id })).unwrap();
    assert_eq!(left_in_clips(app), [given], "not only the name another app took is left");
    assert_eq!(as_given(given), before, "the name another app took changed");
}

/// The mark that another app took a clip's file is of the make it took
/// (`Db::hand_out_clip`: "Of the make it has now alone"): a name a later make
/// was copied out by, which nobody took, goes with that make.
#[test]
fn a_name_copied_out_after_an_earlier_make_was_taken_goes_with_its_own_make() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let clip = app.make_clip(vod.id, "0:10", "0:20");
    let given = app.dragged_out(&clip);
    let again = resized(&app, &clip, "0:30", "0:35");
    leaves_only_the_name_taken(&app, &again, &given);
}

/// The same for an edit: a name its later video was dragged out by, the drag
/// called off, goes when it's rendered again (`edits::render_edit`).
#[test]
fn an_edit_s_name_no_app_took_goes_though_an_earlier_video_s_was_taken() {
    use crate::testkit::{LetGo, Receiver};
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let edit = app.edit_of(&[(vod.id, 0.0, 30.0)]);
    let dragged = |to: LetGo| {
        app.invoke("drag_edit", json!({ "id": edit, "drag": 1 })).unwrap();
        app.drags().last().let_go(to);
        app.drag_ended();
    };
    let names = || files_in(&app.paths().clip_names(edit));
    let render = |before: Option<&Path>| {
        app.invoke("render_edit_now", json!({ "id": edit })).unwrap();
        rendered(&app, edit, before)
    };
    let first = render(None);
    dragged(LetGo::On(Receiver::taking_files("Kdenlive")));
    let taken = names();
    assert_eq!(taken.len(), 1, "given as {taken:?}");
    let given = app.paths().clip_names(edit).join(&taken[0]);
    let before = as_given(&given);
    let second = render(Some(&first));
    dragged(LetGo::CalledOff);
    assert_eq!(names().len(), 2, "no name of its own for the second video");
    let third = render(Some(&second));
    vodscribe_core::testkit::eventually("the render over", || app.state().clips.listed().0.is_none());
    assert_eq!(names(), taken, "a name nobody took stayed once its video was gone");
    app.invoke("delete_edit", json!({ "id": edit })).unwrap();
    assert!(!third.exists(), "the edit's own video stayed");
    assert_eq!(left_in_clips(&app), std::slice::from_ref(&given));
    assert_eq!(as_given(&given), before, "the name another app took changed");
}

/// Once a clip was shown in its folder, every name it gets there from then on
/// stays, through a remake and its delete (core db.rs `handed_out::SHOWN`: "The
/// user can take any from there and the app never hears of it, those a later
/// make gets in that folder too"). A later make copied out to a file manager,
/// which doesn't mark it, is where such a name comes from.
#[test]
fn a_later_make_s_name_in_a_folder_that_was_shown_stays() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let clip = app.make_clip(vod.id, "0:10", "0:20");
    app.invoke("show_clip", json!({ "id": clip.id })).unwrap();
    let shown = app.desktop().shown().pop().expect("shown in the file manager");
    // Made anew as it was, once it has been another: its name is taken
    // there, so it gets one beside it.
    resized(&app, &clip, "0:30", "0:40");
    let again = resized(&app, &clip, "0:10", "0:20");
    let later = copied_out(&app, &again);
    assert!(later != shown && later.parent() == shown.parent(), "{later:?} isn't beside {shown:?}");
    // The user drags `later` from that window into an editor: nothing says so.
    let before = (as_given(&shown), as_given(&later));
    resized(&app, &again, "0:40", "0:50");
    assert_eq!((as_given(&shown), as_given(&later)), before, "a name in the folder shown went with a remake");
    app.invoke("delete_clip", json!({ "id": clip.id })).unwrap();
    assert_eq!((as_given(&shown), as_given(&later)), before, "a name in the folder shown went with the clip");
}

/// The same for an edit: its folder shown, a later video's name made by a drag
/// called off stays (`edits::show_edit`).
#[test]
fn a_later_video_s_name_in_a_folder_that_was_shown_stays() {
    use crate::testkit::LetGo;
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let edit = app.edit_of(&[(vod.id, 0.0, 30.0)]);
    let render = |before: Option<&Path>| {
        app.invoke("render_edit_now", json!({ "id": edit })).unwrap();
        rendered(&app, edit, before)
    };
    let first = render(None);
    app.invoke("show_edit", json!({ "id": edit })).unwrap();
    let second = render(Some(&first));
    app.invoke("drag_edit", json!({ "id": edit, "drag": 1 })).unwrap();
    app.drags().last().let_go(LetGo::CalledOff);
    app.drag_ended();
    let folder = app.paths().clip_names(edit);
    let names = files_in(&folder);
    assert_eq!(names.len(), 2, "the second video has no name of its own: {names:?}");
    render(Some(&second));
    assert_eq!(files_in(&folder), names, "a name in the folder shown went with a render");
    app.invoke("delete_edit", json!({ "id": edit })).unwrap();
    assert_eq!(files_in(&folder), names, "a name in the folder shown went with the edit");
}

/// A clip 0.7.3 marked keeps every name it ever gets, through its remakes and
/// its delete: 0.7.3 wrote the same mark for a drag and for Show in folder, and
/// the user can take any name from a folder that was shown (core db.rs
/// `handed_out::SHOWN`: "which it was isn't known, so theirs stays too").
#[test]
fn a_clip_marked_by_073_keeps_the_names_of_its_later_makes() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let clip = app.make_clip(vod.id, "0:10", "0:20");
    let first = copied_out(&app, &clip);
    let folder = app.quit();
    // Shown in its folder by 0.7.3, as it notes that.
    let shown = "UPDATE renders SET handed_out = max(handed_out, 1) WHERE clip_id = ?1";
    vodscribe_core::testkit::library::beside(&folder.paths().db()).execute(shown, [clip.id]).unwrap();
    let app = TestApp::on(folder);
    let clip = resized(&app, &app.clip(clip.id).unwrap(), "0:20", "0:25");
    let second = copied_out(&app, &clip);
    let clip = resized(&app, &clip, "0:30", "0:35");
    let third = copied_out(&app, &clip);
    app.invoke("delete_clip", json!({ "id": clip.id })).unwrap();
    for name in [first, second, third] {
        assert!(name.is_file(), "a name the user may have taken went: {name:?}");
    }
}

/// A later make that looks the same as a name another app took (the same
/// length and time, as on a disk that keeps times to the second) doesn't take
/// that name with it, made again or deleted (`keep_names_alike`).
#[test]
fn a_name_another_app_took_stays_when_a_later_make_looks_the_same() {
    use vodscribe_core::testkit::Gate;
    for deleted in [true, false] {
        let app = TestApp::new();
        let vod = app.add_video_file("Day 3.mp4", 60.0);
        let clip = app.make_clip(vod.id, "0:10", "0:20");
        let given = app.dragged_out(&clip);
        let before = as_given(&given);
        let ended = Gate::new();
        app.holds_cut_ends(&ended);
        app.invoke("set_clip_range", json!({ "id": clip.id, "start": at("0:30"), "end": at("0:40") })).unwrap();
        ended.reached();
        // Its second make, over and not yet recorded, is given the first's looks.
        let second = app.paths().clip_make(clip.id, 2, "mp4");
        std::fs::write(&second, &before.0).unwrap();
        let time = std::fs::metadata(&given).unwrap().modified().unwrap();
        std::fs::File::options().write(true).open(&second).unwrap().set_modified(time).unwrap();
        ended.open();
        let again = app.made(clip.id);
        assert_eq!(file_of(&again), second);
        if deleted {
            app.invoke("delete_clip", json!({ "id": clip.id })).unwrap();
        } else {
            resized(&app, &again, "0:40", "0:50");
        }
        assert!(!second.exists(), "deleted {deleted}: the later make stayed");
        assert_eq!(as_given(&given), before, "deleted {deleted}: the name another app took went with a later make");
    }
}
