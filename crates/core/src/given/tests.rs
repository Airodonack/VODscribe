//! The specs of given.rs: what another app has of a VOD's video, and what
//! deleting the video leaves of it.

use super::*;
use crate::db::VideoLeft;
use crate::pipeline::{claim_media, finish_media, remove_media};
use crate::testkit::{Library, Media};

/// A site's VOD, its video kept and named `name` as a drag names it: its id,
/// the video and the name.
fn named(lib: &Library, platform_id: &str, name: &str) -> (i64, PathBuf, PathBuf) {
    let (vod, video) = kept(lib, platform_id);
    let given = lib.paths.given_names(vod).join(name);
    fs::create_dir_all(given.parent().unwrap()).unwrap();
    fs::hard_link(&video, &given).unwrap();
    (vod, video, given)
}

/// A site's VOD with its video kept: its id and the video.
fn kept(lib: &Library, platform_id: &str) -> (i64, PathBuf) {
    let vod = lib.add_site_vod("vimeo", platform_id, "A talk", 60.0).id;
    (vod, keep(lib, vod, b"video"))
}

/// VOD `vod`'s video, holding `bytes`, downloaded and recorded.
fn keep(lib: &Library, vod: i64, bytes: &[u8]) -> PathBuf {
    let video = lib.paths.source_video(vod, "mp4");
    fs::create_dir_all(video.parent().unwrap()).unwrap();
    fs::write(&video, bytes).unwrap();
    lib.db.set_media_path(vod, Some(&video.to_string_lossy())).unwrap();
    video
}

/// VOD `vod`'s video deleted, as Delete video does; whether some of it is left.
fn delete(lib: &Library, vod: i64) -> bool {
    lib.db.set_media_path(vod, None).unwrap();
    remove_media(&lib.db, &lib.paths, vod).unwrap()
}

/// A name no app took goes with the video, and its folder with it; one an
/// app has stays, whole, and so do its others (given.rs `Given::Name`: "its
/// names stay when it's deleted").
#[test]
fn a_name_goes_with_its_video_unless_an_app_has_it() {
    let lib = Library::new();
    let (vod, video, name) = named(&lib, "called off", "A talk.mp4");
    assert!(!delete(&lib, vod));
    assert!(!video.exists() && !name.exists(), "a whole video no one knows of stays");
    assert!(!lib.paths.given_names(vod).exists(), "its folder stays, empty");

    let (vod, video, name) = named(&lib, "taken", "A talk.mp4");
    lib.db.give_video(vod, &name).unwrap();
    assert_eq!(lib.db.video_given(vod).unwrap(), Some(Given::Name));
    assert_eq!(once_given(&lib.db).unwrap(), [vod]);
    assert!(!delete(&lib, vod));
    assert!(!video.exists(), "the app's own file stays");
    assert_eq!(fs::read(&name).unwrap(), b"video");
    assert_eq!(lib.db.video_left(vod).unwrap(), None, "still to delete at each start");
}

/// The app's file itself, given where the disk takes no hard link, is never
/// deleted (given.rs `Given::File`: "which the app then never deletes"): not
/// with its video, not at a start after, nor by a download, which is refused
/// its name, saying whose it is (pipeline.rs `claim_media`: "isn't the VOD's
/// any more, but that app's"). Moved away by the user, the next video is the
/// app's own again.
#[test]
fn a_file_itself_given_is_never_deleted() {
    let lib = Library::new();
    let (db, paths) = (&lib.db, &lib.paths);
    let (vod, video) = kept(&lib, "no links");
    db.give_video(vod, &video).unwrap();
    assert_eq!(db.video_given(vod).unwrap(), Some(Given::File("mp4".into())));
    assert_eq!(once_given(db).unwrap(), [vod]);
    let part = paths.vod_home(vod).media().join(format!("{vod}.f251.webm.part"));
    fs::write(&part, b"x").unwrap();
    assert!(!delete(&lib, vod));
    assert!(!part.exists(), "a download's part stays");
    finish_media(db, paths).unwrap();
    let why = claim_media(db, paths, vod, None).expect_err("a download would write over it").to_string();
    assert!(why.starts_with(&format!("Another app has the file: you dragged {vod}.mp4")), "{why}");
    assert!(!remove_media(db, paths, vod).unwrap());
    assert_eq!(fs::read(&video).unwrap(), b"video", "another app's file was deleted or changed");

    fs::rename(&video, lib.files.join("mine.mp4")).unwrap();
    claim_media(db, paths, vod, None).unwrap();
    assert_eq!(db.video_given(vod).unwrap(), Some(Given::Before));
    let video = keep(&lib, vod, b"again");
    assert!(!delete(&lib, vod));
    assert!(!video.exists(), "the new one stays");
}

/// One another app was given goes with all its names, or as the file itself,
/// once the user said so (given.rs `Db::take_back_video`: "the app's own
/// again, to delete with all its names"), killed before any of it was deleted
/// too; but not a name of a video the VOD had before.
#[test]
fn a_given_video_taken_back_goes_with_all_its_names() {
    for killed in [false, true] {
        let lib = Library::new();
        let (db, paths) = (&lib.db, &lib.paths);
        let (by_name, _, before) = named(&lib, "named", "A talk.mp4");
        db.give_video(by_name, &before).unwrap();
        delete(&lib, by_name);
        let video = keep(&lib, by_name, b"in better quality");
        let names = ["A talk (2).mp4", "Retitled.mp4"].map(|name| before.with_file_name(name));
        for name in &names {
            fs::hard_link(&video, name).unwrap();
        }
        db.give_video(by_name, &names[0]).unwrap();
        let (itself, file) = kept(&lib, "itself");
        db.give_video(itself, &file).unwrap();
        assert_eq!(once_given(db).unwrap(), [by_name, itself]);
        for vod in [by_name, itself] {
            db.take_back_video(vod).unwrap();
            db.set_media_path(vod, None).unwrap();
            if !killed {
                assert!(!remove_media(db, paths, vod).unwrap());
            }
        }
        if killed {
            finish_media(db, paths).unwrap();
        }
        let left: Vec<_> = [&video, &names[0], &names[1], &file].into_iter().filter(|file| file.exists()).collect();
        assert_eq!(left, Vec::<&PathBuf>::new(), "killed: {killed}");
        assert_eq!(fs::read(&before).unwrap(), b"video", "one no one was asked about went, killed: {killed}");
        assert_eq!(db.video_left(itself).unwrap(), None, "still to delete at each start");
    }
}

/// The user is told only of a video another app may use where it is (given.rs
/// `once_given`): not one that app moved away, or took none of, or one no
/// longer kept, or of a VOD removed.
#[test]
fn only_a_video_an_app_may_still_use_is_told_of() {
    let lib = Library::new();
    let db = &lib.db;
    let [told, moved, deleted, gone] = ["told", "moved", "deleted", "gone"].map(|of| {
        let (vod, _, name) = named(&lib, of, "A talk.mp4");
        db.give_video(vod, &name).unwrap();
        (vod, name)
    });
    named(&lib, "called off", "A talk.mp4");
    fs::rename(&moved.1, lib.files.join("theirs.mp4")).unwrap();
    delete(&lib, deleted.0);
    db.set_gone(gone.0).unwrap();
    assert_eq!(once_given(db).unwrap(), [told.0]);
}

/// Killed at any step of a deletion, the next start finishes it: the names
/// no app took go, the video goes, and what an app took stays (given.rs,
/// module doc: "They go before the video: killed in between, the app deletes
/// the video at its next start").
#[test]
fn a_deletion_killed_partway_is_finished_at_the_next_start() {
    let lib = Library::new();
    let (db, paths) = (&lib.db, &lib.paths);
    // Each killed after a step: its record cleared, its names gone, its video gone.
    for step in 0..3 {
        for taken in [false, true] {
            let (vod, video, name) = named(&lib, &format!("{step} {taken}"), "A talk.mp4");
            if taken {
                db.give_video(vod, &name).unwrap();
            }
            db.set_media_path(vod, None).unwrap();
            if step > 0 {
                assert!(let_go(db, paths, vod, &video).unwrap());
            }
            if step > 1 {
                fs::remove_file(&video).unwrap();
            }
            assert_eq!(db.video_left(vod).unwrap(), Some(VideoLeft::Deleting("mp4".into())));
            finish_media(db, paths).unwrap();
            assert!(!video.exists(), "step {step}, taken {taken}: the video stays");
            assert_eq!(name.exists(), taken, "step {step}, taken {taken}: its name");
            assert_eq!(db.video_left(vod).unwrap(), None);
        }
    }
}

/// A download asked for before a deletion was done takes what's left of the
/// video from its place, its names no app took first (pipeline.rs
/// `claim_media`: "Its names first: nothing else tells them from another's"):
/// they'd be no video's then, and stay for good. One an app took stays.
#[test]
fn a_download_takes_a_half_deleted_videos_names_with_it() {
    let lib = Library::new();
    for taken in [false, true] {
        let (vod, video, name) = named(&lib, &format!("taken: {taken}"), "A talk.mp4");
        if taken {
            lib.db.give_video(vod, &name).unwrap();
        }
        lib.db.set_media_path(vod, None).unwrap();
        claim_media(&lib.db, &lib.paths, vod, None).unwrap();
        assert!(!video.exists(), "taken {taken}: the video stays");
        assert_eq!(name.exists(), taken, "its name");
    }
}

/// A file received from another app's drop goes with its VOD as a kept video
/// does (library.rs `delete_received`): its names no app took too, but not one
/// an app has, nor the file itself if that's what it was given; and its row
/// knows of it no more.
#[test]
fn a_received_file_goes_but_what_another_app_was_given() {
    let lib = Library::new();
    let (db, paths) = (&lib.db, &lib.paths);
    for (given, itself) in [(false, false), (true, false), (true, true)] {
        let mut info = db.vod(kept(&lib, &format!("{given} {itself}")).0).unwrap().unwrap().info;
        info.platform = crate::local::PLATFORM.into();
        info.url = paths.received_incoming().join("A talk.mp4").to_string_lossy().into_owned();
        let vod = db.add_received(&info).unwrap().id;
        let file = paths.source_received(vod, "mp4");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, b"video").unwrap();
        db.set_received(vod, &file.to_string_lossy()).unwrap();
        assert_eq!(own_video(db, vod).unwrap(), Some(file.clone()));
        let name = paths.given_names(vod).join("A talk.mp4");
        fs::create_dir_all(name.parent().unwrap()).unwrap();
        fs::hard_link(&file, &name).unwrap();
        if given {
            db.give_video(vod, if itself { &file } else { &name }).unwrap();
        }
        assert!(crate::library::delete_received(db, vod).unwrap());
        assert_eq!(file.exists(), itself, "given {given}, itself {itself}: the file");
        assert_eq!(name.exists(), given, "given {given}, itself {itself}: its name");
        assert_eq!(db.vod(vod).unwrap().unwrap().source_path, None);
    }
}

/// The file itself an app was given stays though its VOD is removed, by a
/// version from before 0.7.5 too: it isn't noted as one to delete at the next
/// start (db.rs `MIGRATE_V54`: "One that removes the VOD has the file itself
/// left all the same").
#[test]
fn a_file_itself_given_stays_though_its_vod_is_removed() {
    let lib = Library::new();
    let (given, theirs) = kept(&lib, "given");
    lib.db.give_video(given, &theirs).unwrap();
    let (own, video) = kept(&lib, "own");
    for vod in [given, own] {
        lib.db.delete_vod(vod).unwrap();
    }
    crate::library::finish_removed(&lib.db).unwrap();
    assert!(theirs.is_file(), "another app's file went");
    assert!(!video.exists(), "a video no one knows of stays");
}

/// A new video starts with nothing given, and its names go with it; those an
/// app took of the one before stay (given.rs `untaken`: "Only those that are
/// this file"). One that looks the same as a name there, where one was taken,
/// can't be told from it and counts as given (db.rs `set_media_path`).
#[test]
fn a_new_video_is_the_apps_own_beside_the_names_of_the_one_before() {
    let lib = Library::new();
    let (vod, _, before) = named(&lib, "again", "A talk.mp4");
    lib.db.give_video(vod, &before).unwrap();
    delete(&lib, vod);
    let video = keep(&lib, vod, b"in better quality");
    assert_eq!(lib.db.video_given(vod).unwrap(), Some(Given::Before));
    assert_eq!(once_given(&lib.db).unwrap(), [] as [i64; 0]);
    let name = lib.paths.given_names(vod).join("A talk (2).mp4");
    fs::hard_link(&video, &name).unwrap();
    delete(&lib, vod);
    assert!(!name.exists(), "a name no app took stays");
    assert_eq!(fs::read(&before).unwrap(), b"video", "the one an app took of the video before went");

    let alike = lib.paths.source_video(vod, "mp4");
    fs::hard_link(&before, &alike).unwrap();
    lib.db.set_media_path(vod, Some(&alike.to_string_lossy())).unwrap();
    assert_eq!(lib.db.video_given(vod).unwrap(), Some(Given::Name));
    delete(&lib, vod);
    assert!(before.is_file(), "taken for a name of the new one");
}

/// Recorded again, as a download that finds the file whole does, or replaced
/// by one that looks the same, a video no app took any of is still no
/// other's: its name goes with it (db.rs `set_media_path`: "No app has a new
/// one").
#[test]
fn a_video_recorded_again_does_not_count_as_given_by_its_own_name() {
    let lib = Library::new();
    let (vod, video, name) = named(&lib, "again", "A talk.mp4");
    lib.db.set_media_path(vod, Some(&video.to_string_lossy())).unwrap();
    assert_eq!(lib.db.video_given(vod).unwrap(), None);
    delete(&lib, vod);
    assert!(!name.exists(), "a name no app took stays");
}

/// With the video deleted by hand in its folder, its names no app took go
/// when it's deleted, killed partway or not: those made of the VOD's title,
/// and nothing else that's there. An app having had any, all stay (given.rs
/// `untaken`: "With `file` gone already …, there's nothing to tell its names by
/// but the title they were made of (`named_for`), and only where no app has
/// one of any video of the VOD's").
#[test]
fn the_names_of_a_video_deleted_by_hand_go_with_it() {
    let lib = Library::new();
    let (db, paths) = (&lib.db, &lib.paths);
    for killed in [false, true] {
        let (vod, video, name) = named(&lib, &format!("by hand, killed: {killed}"), "A talk.mp4");
        fs::hard_link(&video, name.with_file_name("A talk (2).mp4")).unwrap();
        let theirs = ["A talk (two).mp4", "A talk ().mp4", "A talk.mkv", "A talk, notes.mp4"];
        for other in theirs {
            fs::write(name.with_file_name(other), b"theirs").unwrap();
        }
        fs::remove_file(&video).unwrap();
        db.set_media_path(vod, None).unwrap();
        if killed {
            finish_media(db, paths).unwrap();
        } else {
            assert!(!remove_media(db, paths, vod).unwrap());
        }
        let mut left = files_in(&paths.given_names(vod));
        left.sort();
        let mut kept = theirs.map(|other| name.with_file_name(other));
        kept.sort();
        assert_eq!(left, kept, "killed: {killed}");
        assert_eq!(db.video_left(vod).unwrap(), None, "still to delete at each start");
    }

    let (vod, video, name) = named(&lib, "taken", "A talk.mp4");
    db.give_video(vod, &name).unwrap();
    fs::remove_file(&video).unwrap();
    delete(&lib, vod);
    assert!(name.is_file(), "the file another app has went");
    // A new video's untaken name can't be told from it once that's gone too.
    let video = keep(&lib, vod, b"in better quality");
    fs::remove_file(video).unwrap();
    delete(&lib, vod);
    assert!(name.is_file(), "the file another app has went");
}

/// What's left only for other apps is counted, each video once: a name, or
/// the file itself, of a VOD's deleted video or of a VOD removed; not one
/// still kept, nor a file that's no video (given.rs `left_for_others`).
#[test]
fn what_is_left_for_other_apps_is_counted() {
    let lib = Library::new();
    let (db, paths) = (&lib.db, &lib.paths);
    let (by_name, _, name) = named(&lib, "named", "A talk.mp4");
    fs::hard_link(&name, name.with_file_name("Retitled.mp4")).unwrap();
    fs::write(name.with_file_name("desktop.ini"), b"a file manager's").unwrap();
    let (itself, video) = kept(&lib, "itself");
    db.give_video(by_name, &name).unwrap();
    db.give_video(itself, &video).unwrap();
    assert_eq!(left_for_others(db, paths).unwrap(), 0, "both are still kept");
    delete(&lib, by_name);
    assert_eq!(left_for_others(db, paths).unwrap(), 1);
    delete(&lib, itself);
    assert_eq!(left_for_others(db, paths).unwrap(), 2);
    // Its VOD removed, the row gone with it, a name is still there.
    db.delete_vod(by_name).unwrap();
    assert_eq!(left_for_others(db, paths).unwrap(), 2);
    fs::remove_file(video).unwrap();
    assert_eq!(left_for_others(db, paths).unwrap(), 1);
}

/// Let go of while a drag is handing it out, a video counts as taken: by its
/// name, or where it has none, as the file itself. Not a file the user added,
/// which the app never deletes (given.rs `taken_as_it_goes`, `own_video`).
#[test]
fn a_video_deleted_mid_drag_is_the_other_apps() {
    let lib = Library::new();
    let (by_name, ..) = named(&lib, "named", "A talk.mp4");
    let (itself, _) = kept(&lib, "itself");
    let theirs = lib.add_file("Day 1.mp4", &Media::video(60.0)).id;
    let none = lib.add_site_vod("vimeo", "none", "A talk", 60.0).id;
    let given = [by_name, itself, theirs, none].map(|vod| {
        taken_as_it_goes(&lib.db, vod).unwrap();
        lib.db.video_given(vod).unwrap()
    });
    assert_eq!(given, [Some(Given::Name), Some(Given::File("mp4".into())), None, None]);
}

/// A name a VOD was since added from stays, as that VOD plays it (given.rs
/// `untaken`: "Nor one a VOD was added from").
#[test]
fn a_name_added_to_the_library_stays() {
    let lib = Library::new();
    let (vod, _) = kept(&lib, "a");
    let names = lib.paths.given_names(vod);
    fs::create_dir_all(&names).unwrap();
    // Added from there, then the VOD's video is that file.
    crate::testkit::library::add_file(&lib.db, &names, "A talk.mp4", &Media::video(60.0));
    let added = names.join("A talk.mp4");
    let video = lib.paths.source_video(vod, "mp4");
    fs::remove_file(&video).unwrap();
    fs::hard_link(&added, &video).unwrap();
    delete(&lib, vod);
    assert!(!video.exists());
    assert!(added.is_file(), "the file another VOD plays was deleted");
}

/// Nothing is read or deleted through a link where the names' folders would
/// be (given.rs `names_of`: "none if that folder is a link, or the one it's
/// in").
#[cfg(unix)]
#[test]
fn a_link_for_a_folder_of_names_is_not_followed() {
    for whole in [false, true] {
        let lib = Library::new();
        let (vod, video) = kept(&lib, "a");
        let given = || lib.paths.vod_home(vod).given();
        let outside = lib.files.join("theirs");
        let folder = if whole { outside.join(vod.to_string()) } else { outside.clone() };
        let theirs = folder.join("A talk.mp4");
        fs::create_dir_all(&folder).unwrap();
        fs::hard_link(&video, &theirs).unwrap();
        if !whole {
            fs::create_dir_all(given()).unwrap();
        }
        let link = if whole { given() } else { lib.paths.given_names(vod) };
        std::os::unix::fs::symlink(&outside, link).unwrap();
        delete(&lib, vod);
        assert!(!video.exists());
        assert!(theirs.is_file(), "deleted through a link");
        assert_eq!(counted_twice(&lib.paths, &lib.paths.folders()), 0);
    }
}

/// A video counts once, whatever names it has, and one deleted that another
/// app was given still counts: it takes the space (lib.rs `media_size`).
#[test]
fn a_video_counts_once_whatever_its_names() {
    let lib = Library::new();
    let (vod, _, name) = named(&lib, "a", "A talk.mp4");
    fs::hard_link(&name, name.with_file_name("Retitled.mp4")).unwrap();
    kept(&lib, "b");
    assert_eq!(lib.paths.media_size(), 10);
    lib.db.give_video(vod, &name).unwrap();
    delete(&lib, vod);
    assert_eq!(lib.paths.media_size(), 10, "what stays isn't counted, or twice");
}
