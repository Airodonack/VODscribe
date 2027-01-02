//! The app's start and quit: what each start tidies before anything runs on
//! the library, the queues taking up what was left from last time, a library
//! it can't read in full, and what a quit leaves to the next start (lib.rs
//! `open_at_start`, `open_library`, `tidy_at_start`, `start_queues`,
//! `quit`). The start is `TestApp::on`, as `run` starts the app; the quit
//! `TestApp::quit`, as lib.rs `quit` runs it. Each test is named for what it says the app does and
//! cites where that's said.

use std::path::{Path, PathBuf};

use serde_json::json;
use tauri::Manager;
use vodscribe_core::db::{ClipStatus, Db, Status};
use vodscribe_core::testkit::{Gate, PowerCut, Stalled, eventually};

use crate::testkit::{Folder, TestApp};

/// Writes each of `files`, its folder made if need be.
fn write(files: &[&Path]) {
    for file in files {
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, b"left").unwrap();
    }
}

/// The library of an app that ended on `folder`, opened as the next start
/// opens it, before that start.
fn library_of(folder: &Folder) -> Db {
    Db::open_in(&folder.paths()).unwrap()
}

/// Once the app has started, what its commands save waits for a disk that
/// doesn't answer as long as what the transcription saves does, not only as
/// long as the start itself did (lib.rs `open_library`; core db.rs `started`:
/// "from now this connection's writes wait their turn as long as any other's").
#[test]
fn what_is_changed_while_the_disk_doesnt_answer_is_saved_once_it_does() {
    let app = TestApp::new();
    let stalled = Stalled::at(&app.paths());
    let handle = app.handle().clone();
    let adding = std::thread::spawn(move || {
        let state = handle.state::<crate::AppState>();
        state.db.lock().unwrap().add_edit("Best of").map(|_| ())
    });
    stalled.answers_after(std::time::Duration::from_secs(30));
    adding.join().unwrap().unwrap();
    assert_eq!(app.db().edits(Default::default()).unwrap().len(), 1);
}

/// What the user changed just before quitting, still waiting for that disk, is
/// saved too: the quit waits for it, however long the disk takes, rather than
/// end without it (lib.rs `quit`: "However long that takes").
#[test]
fn what_is_changed_just_before_a_quit_is_saved_though_the_disk_doesnt_answer() {
    let app = TestApp::new();
    let handle = app.handle().clone();
    let (locked, changing) = std::sync::mpsc::channel();
    let adding = std::thread::spawn(move || {
        let state = handle.state::<crate::AppState>();
        let db = state.db.lock().unwrap();
        locked.send(()).unwrap();
        eventually("the quit begins", || handle.try_state::<crate::Quitting>().is_some());
        // (For the quit to come to the library.)
        std::thread::sleep(std::time::Duration::from_millis(50));
        db.add_edit("Best of").map(|_| ())
    });
    changing.recv().unwrap();
    // Only now: a write of the app's own would have the library till the disk
    // answers, which it does once the change below has waited for it.
    let stalled = Stalled::at(&app.paths());
    let answering = std::thread::spawn(move || stalled.answers_after(std::time::Duration::from_secs(30)));
    let folder = app.quit();
    answering.join().unwrap();
    adding.join().unwrap().unwrap();
    assert_eq!(library_of(&folder).edits(Default::default()).unwrap().len(), 1);
}

// What a start tidies.

/// A length of 0 an older version kept of a VOD, as a site or ffmpeg may give
/// for one it doesn't know, is none from the next start (lib.rs
/// `tidy_at_start`; core db.rs, `clear_zero_lengths`).
#[test]
fn at_start_a_length_of_0_is_none() {
    let app = TestApp::new();
    let vod = app.add_site_vod("rumble", "r", "Day 3", 600.0);
    let folder = app.quit();
    let library = vodscribe_core::testkit::library::beside(&folder.paths().db());
    library.execute("UPDATE vods SET duration = 0", []).unwrap();
    drop(library);
    let app = TestApp::on(folder);
    assert_eq!(app.db().vod(vod.id).unwrap().unwrap().info.duration, None);
}

/// Edits' preview segments, "from before edits played in the app's own
/// player (up to 2 GB): nothing reads them now", go at the start (lib.rs
/// `tidy_at_start`).
#[test]
fn at_start_edits_preview_segments_from_before_go() {
    let folder = Folder::new();
    let paths = folder.paths();
    let segment = paths.temp_preview().join("3").join("seg-00001.ts");
    write(&[&segment]);
    let _app = TestApp::on(folder);
    assert!(!paths.temp_preview().exists(), "the preview segments were kept");
}

/// What a site's player was fed (`Paths::temp_embed`, kept while its VOD
/// plays in the app's player) goes at the start (lib.rs `tidy_at_start`,
/// `embed::clear`).
#[test]
fn at_start_what_a_sites_player_was_fed_goes() {
    let folder = Folder::new();
    let paths = folder.paths();
    let fed = paths.temp_embed().join("1").join("1-3.mp4");
    write(&[&fed]);
    let _app = TestApp::on(folder);
    assert!(!paths.temp_embed().exists(), "what a site's player was fed was kept");
}

/// "A video downloader updated on Windows while the one before still ran" goes
/// at the start, and the one in its place stays (lib.rs `tidy_at_start`; core
/// deps.rs `tidy`).
#[test]
fn at_start_a_video_downloader_replaced_as_it_ran_goes() {
    let folder = Folder::new();
    let bin = folder.paths().bin();
    let (old, own) = (bin.join("yt-dlp.old"), vodscribe_core::tools::managed_yt_dlp(&bin));
    write(&[&old]);
    let _app = TestApp::on(folder);
    assert!(!old.exists() && own.is_file());
}

/// "Footage sections a quit (or a crash) left downloading or downloaded in
/// the work folder" go at the start (lib.rs `tidy_at_start`,
/// `footage::tidy_work`).
#[test]
fn at_start_footage_a_quit_left_downloading_goes() {
    let app = TestApp::new();
    let vod = app.add_site_vod("twitch", "2901646294", "Day 3", 600.0);
    let folder = app.quit();
    let stem = vodscribe_core::footage::section_stem(vod.id, 60.0, 120.0);
    let work = folder.paths().work();
    let downloading = work.join(format!("footage-{stem}.f251.webm.part"));
    let downloaded = work.join(format!("footage-{stem}.mkv"));
    write(&[&downloading, &downloaded]);
    let _app = TestApp::on(folder);
    assert!(!downloading.exists(), "a section being downloaded was kept");
    assert!(!downloaded.exists(), "a section downloaded into the work folder was kept");
}

/// "And those on their way from there into the folder they're kept in" go
/// too, and nothing else there does (lib.rs `tidy_at_start`; core footage.rs
/// `delete_left_moving`: "nothing looks for them, and one needed is
/// downloaded again").
#[test]
fn at_start_footage_a_quit_left_on_its_way_into_place_goes() {
    let app = TestApp::new();
    let vod = app.add_site_vod("twitch", "2901646294", "Day 3", 600.0);
    let folder = app.quit();
    let kept = folder.paths().vod_home(vod.id).footage();
    let stem = vodscribe_core::footage::section_stem(vod.id, 60.0, 120.0);
    let moving = kept.join(format!("{stem}.part.mkv"));
    let others = [format!("{stem}.mkv"), "holiday.part.mkv".into(), "7-0-060000.part.mkv".into()].map(|n| kept.join(n));
    write(&[&moving, &others[0], &others[1], &others[2]]);
    let _app = TestApp::on(folder);
    assert!(!moving.exists(), "a section on its way into place was kept");
    let gone: Vec<_> = others.iter().filter(|file| !file.exists()).collect();
    assert!(gone.is_empty(), "not the start's to delete: {gone:?}");
}

/// What a clip being made when the app ended had written goes at the start,
/// its chapters too: one made just for a drag is "forgotten by then" and
/// never made again (clips.rs `tidy_at_start`; core clips.rs `delete_left`:
/// "plain files named as theirs until they're whole"). A clip's own file
/// stays, as do a file of another name and one of a clip this library hasn't
/// had, which may be another library's.
#[test]
fn at_start_what_a_clip_being_made_had_written_goes() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let clip = app.make_clip(vod.id, "0:10", "0:20");
    let folder = app.quit();
    let clips = folder.paths().clip_home(clip.id).clips();
    let next = library_of(&folder).next_clip_id().unwrap();
    let id = clip.id;
    let left = [format!(".{id}-2.mp4.part"), format!(".{id}-2.mp4.chapters"), format!(".{id}.m4a.part")]
        .map(|name| clips.join(name));
    let others = [format!(".{next}-1.mp4.part"), ".notes.part".into()].map(|name| clips.join(name));
    write(&[&left[0], &left[1], &left[2], &others[0], &others[1]]);
    let _app = TestApp::on(folder);
    let kept: Vec<_> = left.iter().filter(|file| file.exists()).collect();
    assert!(kept.is_empty(), "left in the clips folder: {kept:?}");
    let own = PathBuf::from(clip.file_path.expect("made"));
    let gone: Vec<_> = others.iter().chain([&own]).filter(|file| !file.is_file()).collect();
    assert!(gone.is_empty(), "not the start's to delete: {gone:?}");
}

/// "Files a quit (or a crash) left being received from another app's drop"
/// go at the start: part files, whose drop is gone, the folders an archive
/// manager saved into first, and a file received whole that can't be added
/// (not a video VODscribe can read), as its drop's add would have. A VOD's
/// own received file stays, in its place or still where it arrived, as a
/// crash before the move leaves it (lib.rs `tidy_at_start`; receive.rs `tidy`,
/// `take_up`; core db.rs `add_received`: "till it's moved there it plays
/// where it arrived"). The start's settle moves that one to its place
/// first (`library::settle`). One received whole that can be added is
/// (`a_file_received_whole_and_not_yet_added_is_added_at_the_next_start`).
#[test]
fn at_start_files_a_quit_left_being_received_go() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let paths = app.paths();
    let own = paths.source_received(vod.id, "mp4");
    std::fs::create_dir_all(own.parent().unwrap()).unwrap();
    std::fs::copy(vod.source_path.as_deref().unwrap(), &own).unwrap();
    app.db().set_received(vod.id, &own.to_string_lossy()).unwrap();
    let incoming = paths.received_incoming();
    let arrived = incoming.join("Day 7.mp4");
    crate::receive::make_incoming(&paths).unwrap();
    std::fs::copy(&own, &arrived).unwrap();
    let path = arrived.to_string_lossy().into_owned();
    let info = vodscribe_core::fetch::VodInfo {
        platform: vodscribe_core::local::PLATFORM.into(),
        platform_id: path.clone(),
        url: path,
        title: "Day 7".into(),
        channel: None,
        channel_login: None,
        channel_url: None,
        duration: Some(60.0),
        thumbnail: None,
        published: None,
        started_at: None,
    };
    let arriving = app.db().add_received(&info).unwrap();
    let folder = app.quit();
    let part = incoming.join("Day 4.mp4.part");
    let saved_first = paths.shared().received().join(".dragndrop-4242-1").join("Day 5.mp4");
    let whole = incoming.join("Day 6.mp4");
    write(&[&part, &saved_first, &whole]);
    let app = TestApp::on(folder);
    assert!(!part.exists(), "a file being received was kept");
    assert!(!saved_first.parent().unwrap().exists(), "the folder an archive manager saved into was kept");
    assert!(!whole.exists(), "a file received whole that can't be added was kept");
    assert!(own.is_file(), "VOD {}'s own received file went", vod.id);
    let kept = app.db().vod(arriving.id).unwrap().unwrap().source_path.expect("its file");
    assert!(Path::new(&kept).is_file(), "the file VOD {} arrived with went", arriving.id);
}

/// Someone's own files where received files are kept stay at the start, and
/// no VOD takes them (as when a folder of theirs was put there): any file
/// there (receive.rs `tidy`: "someone may have put it there"), and any in a
/// folder named as the one files are received into that the app didn't make
/// (receive.rs `own_incoming`), or in the one older versions received into
/// (core lib.rs `Paths::received_incoming`: "nothing says the app made it").
#[test]
fn at_start_files_the_app_didnt_put_where_received_files_are_kept_stay() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let folder = app.quit();
    let received = folder.paths().shared().received();
    let incoming = folder.paths().received_incoming();
    let theirs = [
        received.join("wedding.mp4"),
        received.join("notes.txt"),
        received.join("wedding 2.mp4.part"),
        received.join(".dragndrop-mine").join("a.mp4"),
        incoming.join("film.mp4"),
        incoming.join("film 2.mp4.part"),
        incoming.join("notes.txt"),
        received.join("incoming").join("film.mp4"),
        received.join("incoming").join("film 2.mp4.part"),
    ];
    write(&theirs.each_ref().map(PathBuf::as_path));
    for folder in [&incoming, &received.join("incoming")] {
        vodscribe_core::testkit::Media::video(60.0).write(&folder.join("film.mp4"));
    }
    let app = TestApp::on(folder);
    let gone: Vec<_> = theirs.iter().filter(|f| !f.is_file()).collect();
    assert!(gone.is_empty(), "{gone:?} went");
    assert_eq!(app.db().vods().unwrap().iter().map(|v| v.id).collect::<Vec<_>>(), [vod.id], "a VOD took one");
}

/// What an older version left where it received files (a part, or a file the
/// system puts in a folder it shows) doesn't keep this one from knowing
/// what it received itself: after a drop, a file received whole and not yet
/// added is added at the next start, and one still being received goes (core
/// lib.rs `Paths::received_incoming`: that folder "may be there already with
/// anything in it").
#[test]
fn at_start_what_an_older_version_left_being_received_keeps_no_file_from_being_added() {
    let app = TestApp::new();
    let folder = app.quit();
    let before = folder.paths().shared().received().join("incoming");
    write(&[&before.join("Day 1.mp4.part"), &before.join(".DS_Store")]);
    let app = TestApp::on(folder);
    drop(app.drop_files(&[("Day 2.mp4", None)]));
    app.threads_done();
    let folder = app.quit();
    let incoming = folder.paths().received_incoming();
    vodscribe_core::testkit::Media::video(60.0).write(&incoming.join("Day 6.mp4"));
    let part = incoming.join("Day 7.mp4.part");
    write(&[&part]);
    let app = TestApp::on(folder);
    let titles: Vec<String> = app.db().vods().unwrap().into_iter().map(|v| v.info.title).collect();
    assert_eq!(titles, ["Day 6"], "not added");
    assert!(!part.exists(), "a file being received was kept");
}

/// A file of the user's where a received one would go stays, through the
/// starts after too, and the received one plays where it arrived; removed
/// with its video, only that one goes (core library.rs's module doc: it
/// "waits there as long as another file is in its place, which may be
/// someone's own").
#[test]
fn at_start_a_received_file_is_moved_over_no_file_of_the_users() {
    let app = TestApp::new();
    // Whichever id its VOD gets.
    let theirs: Vec<PathBuf> = (1..10).map(|id| app.paths().source_received(id, "mp4")).collect();
    write(&theirs.iter().map(PathBuf::as_path).collect::<Vec<_>>());
    let mut file = app.drop_files(&[("Day 3.mp4", None)]).remove(0);
    file.give(&vodscribe_core::testkit::Media::video(60.0).to_bytes()).unwrap();
    file.whole();
    app.threads_done();
    let app = TestApp::on(app.quit());
    let changed = |theirs: &[PathBuf]| -> Vec<PathBuf> {
        theirs.iter().filter(|f| std::fs::read(f).ok().as_deref() != Some(&b"left"[..])).cloned().collect()
    };
    assert_eq!(changed(&theirs), Vec::<PathBuf>::new(), "written over or gone");
    let vod = app.db().vods().unwrap().remove(0);
    let arrived = PathBuf::from(vod.source_path.expect("its file"));
    assert!(arrived.is_file(), "the file received went");
    assert_eq!(app.invoke("delete_vod", json!({ "id": vod.id, "deleteVideo": true })), Ok(serde_json::Value::Null));
    assert!(!arrived.exists(), "the file received stayed");
    let _app = TestApp::on(app.quit());
    assert_eq!(changed(&theirs), Vec::<PathBuf>::new(), "gone with the VOD, or at the start after");
}

/// A library moved while a received file was still where it arrived has it
/// as its VOD's still, not as a second VOD (core library.rs `waiting_here`;
/// receive.rs `take_up`, which adds what no VOD has).
#[test]
fn at_start_a_file_waiting_where_it_arrived_in_a_moved_library_is_not_added_again() {
    let app = TestApp::new();
    let mut file = app.drop_files(&[("Day 3.mp4", None)]).remove(0);
    file.give(&vodscribe_core::testkit::Media::video(60.0).to_bytes()).unwrap();
    file.whole();
    app.threads_done();
    let vod = app.db().vods().unwrap().remove(0);
    // As it is before it's moved to its place, and the library moved then.
    let arrived = app.paths().received_incoming().join("Day 3.mp4");
    std::fs::rename(vod.source_path.unwrap(), &arrived).unwrap();
    let gone = app.paths().root.join("old home/media/received/arriving/Day 3.mp4");
    app.db().set_source_path(vod.id, &gone.to_string_lossy()).unwrap();
    let app = TestApp::on(app.quit());
    let vods: Vec<_> = app.db().vods().unwrap().into_iter().map(|v| (v.id, v.source_path.map(PathBuf::from))).collect();
    let place = app.paths().source_received(vod.id, "mp4");
    assert_eq!(vods, [(vod.id, Some(place.clone()))], "added again, or its file lost");
    assert!(place.is_file(), "its file went");
}

/// A file received whole under a name that hides it, just before a quit, is
/// added at the next start (receive.rs `take_up`: "0.7.4 received a file under
/// a hidden name too"); a Mac's "._" file isn't.
#[test]
fn at_start_a_file_received_under_a_hidden_name_is_added() {
    let app = TestApp::new();
    drop(app.drop_files(&[("Day 3.mp4", None)]));
    app.threads_done();
    for name in [".Day 4.mp4", "._Day 4.mp4"] {
        let bytes = vodscribe_core::testkit::Media::video(60.0).to_bytes();
        std::fs::write(app.paths().received_incoming().join(name), bytes).unwrap();
    }
    let app = TestApp::on(app.quit());
    let vods = app.db().vods().unwrap();
    assert_eq!(vods.iter().map(|v| v.info.title.as_str()).collect::<Vec<_>>(), [".Day 4"]);
}

/// A link to an empty folder of the user's where files are received isn't
/// noted as the app's, so files put in that folder stay, once it's moved in
/// the link's place too (receive.rs `make_incoming`: "as good as made,
/// unless it's a link to someone else's").
#[cfg(unix)]
#[test]
fn a_link_to_an_empty_folder_where_files_are_received_is_not_taken_for_the_apps() {
    let app = TestApp::new();
    let (received, incoming) = (app.paths().shared().received(), app.paths().received_incoming());
    let videos = app.paths().root.join("their videos");
    std::fs::create_dir_all(&videos).unwrap();
    std::fs::create_dir_all(&received).unwrap();
    std::os::unix::fs::symlink(&videos, &incoming).unwrap();
    drop(app.drop_files(&[("Day 2.mp4", None)]));
    app.threads_done();
    assert_eq!(std::fs::read_dir(&videos).unwrap().count(), 0, "something was left in the user's folder");
    let folder = app.quit();
    std::fs::remove_file(&incoming).unwrap();
    std::fs::rename(&videos, &incoming).unwrap();
    let theirs = incoming.join("film.mp4.part");
    write(&[&theirs]);
    let _app = TestApp::on(folder);
    assert!(theirs.is_file(), "the user's file went");
}

/// "What downloads of kept videos left of VODs no longer in the library"
/// goes at the start; that of VODs still there stays, "as a paused download
/// carries on from its parts" (lib.rs `tidy_at_start`; core pipeline.rs
/// `tidy_media`).
#[test]
fn at_start_downloads_left_of_vods_no_longer_in_the_library_go() {
    let app = TestApp::new();
    let gone = an_id_once_given(&app);
    let vod = app.add_site_vod("twitch", "2901646294", "Day 3", 600.0);
    let folder = app.quit();
    let media = folder.paths().shared().media();
    let leftovers = [media.join(format!("{gone}.mp4.ytdl")), media.join(format!("{gone}.f399.mp4.part"))];
    let kept = folder.paths().vod_home(vod.id).media().join(format!("{}.f399.mp4.part", vod.id));
    write(&[&leftovers[0], &leftovers[1], &kept]);
    let _app = TestApp::on(folder);
    for file in &leftovers {
        assert!(!file.exists(), "{} was kept", file.display());
    }
    assert!(kept.is_file(), "a paused download's part of VOD {} went", vod.id);
}

/// The id of a VOD added to the library and removed since, its row erased.
fn an_id_once_given(app: &TestApp) -> i64 {
    let id = app.add_site_vod("twitch", "2901646294", "Day 2", 600.0).id;
    app.db().delete_vod(id).unwrap();
    id
}

/// A video of the user's in the kept videos' folder, added to the library from
/// there, stays at the start and still plays, though it's named as a removed
/// VOD's kept video or download was (lib.rs `tidy_at_start`; core pipeline.rs
/// `tidy_media`: "nor a file a VOD was added from").
#[test]
fn at_start_a_video_added_from_the_kept_videos_folder_stays() {
    let app = TestApp::new();
    let gone = an_id_once_given(&app);
    let media = app.paths().shared().media();
    let names =
        ["71.mp4".to_string(), format!("{gone}.mp4"), format!("My talk [{gone}].mp4"), format!("{gone}.mp4.part")];
    let video = vodscribe_core::testkit::Media::video(60.0);
    let added = names.map(|name| vodscribe_core::testkit::library::add_file(&app.db(), &media, &name, &video));
    let app = TestApp::on(app.quit());
    for vod in added {
        let file = vod.source_path.unwrap();
        assert!(Path::new(&file).is_file(), "{file}, added as VOD {}, was deleted", vod.id);
        assert_eq!(app.db().playable_path(vod.id).unwrap(), Some(file));
    }
}

/// A file of the user's only lying in the kept videos' folder stays at the
/// start, whatever number is in its name: one the library never gave a
/// VOD, or one it did (lib.rs `tidy_at_start`; core pipeline.rs
/// `tidy_media`: "A whole video stays").
#[test]
fn at_start_a_file_only_lying_in_the_kept_videos_folder_stays() {
    let app = TestApp::new();
    let gone = an_id_once_given(&app);
    let media = app.paths().shared().media();
    let folder = app.quit();
    let names = [
        "71.mp4".to_string(),
        "71.mp4.part".to_string(),
        "My talk [2901646294].mp4".to_string(),
        format!("{gone}.mp4"),
        format!("{gone}.notes.txt"),
        format!("My talk [{gone}].mp4"),
        format!("My talk [{gone}].mp4.part"),
    ];
    let theirs = names.map(|name| media.join(name));
    write(&theirs.each_ref().map(PathBuf::as_path));
    let _app = TestApp::on(folder);
    let deleted: Vec<_> = theirs.iter().filter(|f| !f.is_file()).collect();
    assert!(deleted.is_empty(), "deleted: {deleted:?}");
}

/// A link of the user's in the kept videos' folder stays at the start, and so
/// does the file it leads to (lib.rs `tidy_at_start`; core pipeline.rs
/// `tidy_media`: "Nor does a link go, which no download leaves").
#[cfg(unix)]
#[test]
fn at_start_a_link_in_the_kept_videos_folder_stays() {
    let outside = vodscribe_core::testkit::TempDir::new("outside");
    let theirs = outside.join("wedding.mp4");
    write(&[&theirs]);
    let app = TestApp::new();
    let gone = an_id_once_given(&app);
    let media = app.paths().shared().media();
    let folder = app.quit();
    std::fs::create_dir_all(&media).unwrap();
    let links = [format!("{gone}.mp4"), format!("{gone}.mp4.part")].map(|name| media.join(name));
    for link in &links {
        std::os::unix::fs::symlink(&theirs, link).unwrap();
    }
    let _app = TestApp::on(folder);
    assert!(theirs.is_file(), "the file linked to was deleted");
    for link in &links {
        assert!(std::fs::symlink_metadata(link).is_ok(), "{} was deleted", link.display());
    }
}

/// Files of the user's in the library's other folders stay at the start,
/// which takes only those named as the app names its own: waveforms (core
/// peaks.rs `tidy`), clips' pictures (clips.rs `tidy_pictures`), footage
/// being downloaded (footage.rs `tidy_work`) and downloaded (core footage.rs
/// `tidy`), and timeline thumbnails (storyboards.rs `vod_of`).
#[test]
fn at_start_files_the_app_didnt_make_stay_in_its_other_folders() {
    let folder = Folder::new();
    let paths = folder.paths();
    let work = paths.work();
    let mut theirs = not_the_apps(&paths.shared());
    theirs.extend([
        work.join("footage-wedding.mp4"),
        work.join("footage-2024-10-15.mp4"),
        work.join("footage-24-12-2024.mp4"),
    ]);
    stay_through_a_start(folder, &theirs);
}

/// Files of the user's in each folder of a home, none named as a file the
/// app makes there for a VOD or clip it has had.
fn not_the_apps(home: &vodscribe_core::homes::Home) -> Vec<PathBuf> {
    vec![
        home.peaks().join("notes.txt"),
        home.clip_thumbs().join("holiday.png"),
        home.clip_thumbs().join("371.png"),
        home.footage().join("wedding.mp4"),
        home.footage().join("2024-10-15.mp4"),
        home.footage().join("24-12-2024.mp4"),
        home.storyboards().join("2024-game.sb"),
    ]
}

/// `theirs`, files of the user's, are written, last used long ago, and are
/// there still once a start on `folder` has tidied all it tidies.
fn stay_through_a_start(folder: Folder, theirs: &[PathBuf]) {
    write(&theirs.iter().map(PathBuf::as_path).collect::<Vec<_>>());
    for file in theirs {
        vodscribe_core::footage::used_at(file, std::time::UNIX_EPOCH);
    }
    let app = TestApp::on(folder);
    app.state().storyboards.swept();
    // The footage's tidying is the first thing its queue does, which a quit waits for.
    let _folder = app.quit();
    let deleted: Vec<_> = theirs.iter().filter(|f| !f.is_file()).collect();
    assert!(deleted.is_empty(), "deleted: {deleted:?}");
}

/// At the start the picture of a clip no longer in the library goes, and
/// those of the clips it has stay (clips.rs `tidy_pictures`: "the pictures of
/// clips no longer in the library `db`").
#[test]
fn at_start_a_deleted_clips_picture_goes_and_the_others_stay() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let [gone, kept] = [("0:10", "0:20"), ("0:30", "0:40")].map(|(from, to)| app.make_clip(vod.id, from, to).id);
    // From the library alone, as when the app ends before its files go.
    app.db().delete_clip(gone).unwrap();
    let folder = app.quit();
    let [gone, kept] = [gone, kept].map(|id| folder.paths().clip_thumb(id));
    write(&[&gone, &kept]);
    let _app = TestApp::on(folder);
    assert_eq!((gone.is_file(), kept.is_file()), (false, true), "the deleted clip's, and the other's");
}

/// Nor does a start take a file of the user's put in a folder a VOD or an
/// edit has of its own, whole videos and parts named with a number a VOD had
/// among them: the VOD's still in the library or gone, the same rules hold as
/// where VODs share one (core homes.rs `Folders`; lib.rs `tidy_at_start`).
#[test]
fn at_start_files_the_app_didnt_make_stay_in_vods_own_folders() {
    let app = TestApp::new();
    let here = app.add_site_vod("twitch", "2901646294", "Day 3", 600.0).id;
    let gone = app.add_site_vod("twitch", "2901646295", "Day 4", 600.0).id;
    let edit = app.edit_of(&[(here, 10.0, 20.0)]);
    let paths = app.paths();
    let homes = [paths.vod_home(here), paths.vod_home(gone), paths.clip_home(edit)];
    assert!(homes.iter().all(|home| *home != paths.shared()), "they share a folder: {homes:?}");
    app.db().delete_vod(gone).unwrap();
    let mut theirs = Vec::new();
    for home in &homes {
        theirs.extend(not_the_apps(home));
        theirs.extend([
            home.media().with_file_name("notes.txt"),
            home.media().join("wedding.mp4"),
            home.media().join(format!("{gone}.mp4")),
            home.media().join(format!("{gone}.notes.txt")),
            home.media().join(format!("My talk [{gone}].mp4.part")),
            home.received().join("wedding.mp4"),
            home.received().join("wedding 2.mp4.part"),
            home.received().join(format!("{gone}.mp4")),
            home.received().join(".dragndrop-mine").join("a.mp4"),
            home.clips().join("wedding.mp4"),
            home.clips().join("71").join("wedding.mp4"),
            home.thumbs().join("holiday.jpg"),
        ]);
    }
    stay_through_a_start(app.quit(), &theirs);
}

/// A received file 0.7.3 left of a VOD removed there, in the VOD's own
/// folder, goes at the start: no row names it, and it would stay for good,
/// as someone's own does (core library.rs `finish_removed`; lib.rs
/// `tidy_at_start`). (0.7.3's erasure ends with the row deleted, as here.)
#[test]
fn at_start_a_received_file_of_a_vod_an_older_version_removed_goes() {
    let app = TestApp::new();
    let vod = app.add_site_vod("twitch", "2901646294", "Day 3", 600.0).id;
    let received = app.paths().source_received(vod, "mp4");
    write(&[&received]);
    app.db().set_received(vod, &received.to_string_lossy()).unwrap();
    let folder = app.quit();
    library_of(&folder).delete_vod(vod).unwrap();
    let _app = TestApp::on(folder);
    assert!(!received.exists(), "the removed VOD's file was kept");
}

/// A folder of the user's that the waveforms' or the clips' pictures' folder
/// is a link to keeps its files at the start, those named as the app's are too
/// (core peaks.rs `tidy`: "where the folder itself is a link, to one of the
/// user's"; clips.rs `tidy_pictures`).
#[cfg(unix)]
#[test]
fn at_start_files_in_a_folder_linked_to_stay() {
    let app = TestApp::new();
    let vod = app.add_site_vod("twitch", "2901646294", "Day 3", 600.0);
    let clip = app.db().add_clip(vod.id, 10.0, 20.0, "c", true).unwrap().id;
    app.db().delete_clip(clip).unwrap();
    app.db().delete_vod(vod.id).unwrap();
    let folder = app.quit();
    let paths = folder.paths();
    let outside = vodscribe_core::testkit::TempDir::new("outside");
    let folders =
        [(paths.shared().peaks(), format!("{}.peaks", vod.id)), (paths.shared().clip_thumbs(), format!("{clip}.png"))];
    let theirs = folders.map(|(dir, name)| {
        let own = outside.join(dir.file_name().unwrap());
        let _ = std::fs::remove_dir_all(&dir);
        write(&[&own.join(&name)]);
        std::os::unix::fs::symlink(&own, &dir).unwrap();
        own.join(name)
    });
    let _app = TestApp::on(folder);
    let deleted: Vec<_> = theirs.iter().filter(|f| !f.is_file()).collect();
    assert!(deleted.is_empty(), "deleted: {deleted:?}");
}

/// VODs added before the library kept their channel's login and page get
/// them at the start, "from their info where it's still kept": one added
/// before either was kept gets both, and one added after the login was
/// kept but before the page was gets its page (lib.rs `tidy_at_start`; core
/// db.rs `MIGRATE_V40`: "Null for a VOD added before, filled from its info
/// where that is still kept (`pipeline::fill_channels`)").
#[test]
fn at_start_vods_added_before_channels_were_kept_get_them_from_their_info() {
    let app = TestApp::new();
    let neither = app.add_site_vod("youtube", "noa29qsTc4g", "Day 3", 600.0);
    let no_page = app.add_site_vod("twitch", "2901646294", "Day 4", 600.0);
    app.db().fill_channel(no_page.id, Some("quill"), None).unwrap();
    let folder = app.quit();
    let paths = folder.paths();
    let infos = [
        (
            neither.id,
            json!({ "id": "noa29qsTc4g", "extractor_key": "Youtube", "webpage_url": neither.info.url,
            "uploader_id": "@quill", "uploader_url": "https://www.youtube.com/@quill" }),
        ),
        (
            no_page.id,
            json!({ "id": "2901646294", "extractor_key": "TwitchVod", "webpage_url": no_page.info.url,
            "uploader_id": "quill", "uploader_url": "https://www.twitch.tv/quill" }),
        ),
    ];
    for (id, info) in infos {
        write(&[&paths.source_info(id)]);
        std::fs::write(paths.source_info(id), info.to_string()).unwrap();
    }
    let app = TestApp::on(folder);
    let channel = |id: i64| {
        let info = app.db().vod(id).unwrap().unwrap().info;
        (info.channel_login, info.channel_url)
    };
    assert_eq!(channel(neither.id), (Some("@quill".into()), Some("https://www.youtube.com/@quill".into())));
    assert_eq!(channel(no_page.id), (Some("quill".into()), Some("https://www.twitch.tv/quill".into())));
}

/// The loudness over time of VODs no longer in the library goes at the start;
/// a VOD's still there stays (lib.rs `tidy_at_start`, `peaks::tidy`; core
/// peaks.rs `tidy`: "Removes the levels in `dir` of VODs not in `library`").
#[test]
fn at_start_loudness_of_vods_no_longer_in_the_library_goes() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let folder = app.quit();
    let peaks = folder.paths().vod_home(vod.id).peaks();
    let (kept, gone) = (peaks.join(format!("{}.peaks", vod.id)), peaks.join(format!("{}.peaks", vod.id + 1)));
    write(&[&kept, &gone]);
    let _app = TestApp::on(folder);
    assert!(!gone.exists(), "a removed VOD's loudness was kept");
    assert!(kept.is_file(), "VOD {}'s loudness went", vod.id);
}

/// What was downloaded for a VOD whose add a power cut undid goes at the next
/// start: the next VOD added gets that one's number, and would take the files
/// for its own. Those of a VOD still there stay (lib.rs `tidy_at_start`; core
/// pipeline.rs `tidy_downloads`).
#[test]
fn at_start_downloads_of_a_vod_a_power_cut_undid_go() {
    let app = TestApp::new();
    let kept = app.add_site_vod("twitch", "2901646294", "Day 3", 600.0).id;
    let cut = PowerCut::coming(&app.paths());
    let undone = app.add_site_vod("twitch", "2901646295", "Day 4", 600.0).id;
    let paths = app.paths();
    let downloaded = |id: i64| {
        let section = vodscribe_core::footage::section_stem(id, 60.0, 120.0);
        [
            paths.source_info(id),
            paths.source_video_info(id),
            paths.source_audio(id, "m4a"),
            paths.source_audio(id, "webm.part"),
            paths.source_section(id, 1, "mkv"),
            paths.source_footage(id, &section),
        ]
    };
    // Where they were while the VOD was in the library.
    let (keeps, undoes) = (downloaded(kept), downloaded(undone));
    let folder = app.kill();
    for files in [&keeps, &undoes] {
        write(&files.each_ref().map(PathBuf::as_path));
    }
    cut.strikes();
    let next = TestApp::on(folder);
    let left: Vec<_> = undoes.into_iter().filter(|file| file.exists()).collect();
    assert!(left.is_empty(), "left for the next VOD: {left:?}");
    let other = next.add_site_vod("twitch", "2901646296", "Day 5", 600.0).id;
    assert_eq!(other, undone, "not given its number, so nothing was at stake");
    let gone: Vec<_> = keeps.into_iter().filter(|file| !file.is_file()).collect();
    assert!(gone.is_empty(), "VOD {kept}'s went: {gone:?}");
}

/// What a link's look-up wrote goes at the next start, where the app quit
/// before the VOD was in; a file named otherwise stays (lib.rs
/// `tidy_at_start`; core pipeline.rs `tidy_look_ups`: "Only files named as
/// those are").
#[test]
fn at_start_a_look_up_a_quit_left_goes() {
    let app = TestApp::new();
    let paths = app.paths();
    let folder = app.quit();
    let (left, other) = (paths.temp_probe(1_766_592_000_000_000_000), paths.work().join("probe-notes.json"));
    write(&[&left, &other]);
    let _app = TestApp::on(folder);
    assert!(!left.exists(), "a look-up's file stays for good");
    assert!(other.is_file(), "a file that isn't one went");
}

// The queues at a start.

/// The queues begin with what was left unfinished (lib.rs `open_library`:
/// "then the queues, which begin with what was left unfinished"): a clip
/// being made when the app was killed is made (clips.rs `Cutter::run`), and
/// a VOD removed but not yet erased when it ended is erased (vods.rs
/// `Sweeper`: "at start whatever was left (stopped, or the app quit
/// first)"; 0.7.1: "Removed VODs are erased at once ... Quit ... before it's
/// done, and the rest is erased when VODscribe next starts").
#[test]
fn the_queues_begin_with_what_was_left_unfinished() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let removed = app.add_video_file("Day 4.mp4", 60.0);
    app.says(removed.id, 12.0, "The Eagle has landed");
    let halfway = Gate::new();
    app.ffmpeg.holds_at(0.5, &halfway);
    let clip = app.add_clip(vod.id, "0:10", "0:20").unwrap();
    halfway.reached();
    let folder = app.kill();
    // Taken out of the list as `delete_vod` does it; the app ended before
    // its erasure began.
    assert!(library_of(&folder).remove_entry(removed.id).unwrap(), "something still uses VOD {}", removed.id);
    let app = TestApp::on(folder);
    assert_eq!(app.made(clip.id).status, ClipStatus::Ready);
    eventually("the removed VOD erased", || app.db().vod(removed.id).unwrap().is_none());
}

/// A video download a quit stopped carries on at the next start, from the
/// part yt-dlp left, and so does one still waiting its turn (decided for
/// 0.7.4: every job a quit stops carries on at the next start; core db.rs
/// `MIGRATE_V45`: "A quit stops the library's writes first, so it stays,
/// and the next start carries the download on at that height"; videos.rs
/// `download`: "resuming any part already there").
#[test]
fn a_video_download_a_quit_stopped_carries_on_at_the_next_start() {
    let app = TestApp::new();
    let vod = app.add_site_vod("youtube", "noa29qsTc4g", "Day 3", 60.0);
    let next = app.add_site_vod("twitch", "2901646294", "Day 4", 60.0);
    let begun = Gate::new();
    app.yt_dlp.holds(&begun);
    app.invoke("keep_video", json!({ "id": vod.id, "height": 480 })).unwrap();
    begun.reached();
    app.invoke("keep_video", json!({ "id": next.id })).unwrap();
    let folder = app.quit();
    let parts = vodscribe_core::fetch::part_files(&folder.paths().source_video_stem(vod.id));
    assert!(!parts.is_empty(), "the quit left no part of the download");
    let asked = library_of(&folder).wanted_videos().unwrap();
    assert!(asked.contains(&(vod.id, 480)), "the height asked wasn't kept: {asked:?}");
    let app = TestApp::on(folder);
    for id in [vod.id, next.id] {
        eventually("its video kept", || app.db().vod(id).unwrap().unwrap().media);
    }
    let kept = app.db().media_path(vod.id).unwrap().expect("its video");
    assert!(Path::new(&kept).is_file(), "its video isn't where the library says");
    assert!(parts.iter().all(|(part, _)| !part.exists()), "a part left after the download");
    assert_eq!(app.db().wanted_videos().unwrap(), [], "kept, and still asked for");
}

/// One in place of a video that's missing does too, and till it's in the page
/// is told the VOD without its video (videos.rs `left_unfinished`: "The page
/// is told those in place of a missing video without it from the first").
#[test]
fn a_missing_video_downloading_again_carries_on_at_the_next_start() {
    let app = TestApp::new();
    let vod = app.add_site_vod("youtube", "noa29qsTc4g", "Day 3", 60.0);
    app.invoke("keep_video", json!({ "id": vod.id })).unwrap();
    eventually("its video kept", || {
        app.heard("video-progress").iter().any(|p| p["id"] == vod.id && p["progress"].is_null())
    });
    let file = app.paths().source_video(vod.id, "mp4");
    std::fs::remove_file(&file).unwrap();
    let begun = Gate::new();
    app.yt_dlp.holds(&begun);
    app.invoke("keep_video", json!({ "id": vod.id, "height": 480 })).unwrap();
    begun.reached();
    let folder = app.quit();
    assert_eq!(library_of(&folder).wanted_videos().unwrap(), [(vod.id, 480)], "the quit forgot the ask");
    let app = TestApp::on(folder);
    let listed = app.invoke("list_vods", json!({})).unwrap()[0]["media"].clone();
    assert!(listed == json!(false) || file.is_file(), "said to be kept, and it's missing");
    eventually("its video downloaded again", || file.is_file());
}

/// Whether the start's video queue took VOD `id`: waiting, under way, or
/// over (the page heard it). The queue takes up what was left as it starts
/// (`Videos::run`), before `TestApp::on` returns, so asking once tells.
fn video_queue_took(app: &TestApp, id: i64) -> bool {
    app.state().videos.wanted(id) || app.heard("video-progress").iter().any(|e| e["id"] == id)
}

/// A video download that failed isn't started again at the next start: it
/// ends as it says, and only "Keep video" asks again (core db.rs
/// `MIGRATE_V45`: "cleared when it's done, stopped or failed"). yt-dlp
/// leaves its part, as it does.
#[test]
fn a_video_download_that_failed_is_not_started_again_at_the_next_start() {
    let app = TestApp::new();
    let vod = app.add_site_vod("youtube", "noa29qsTc4g", "Day 3", 60.0);
    app.yt_dlp.refuses(&vod.info.url);
    app.invoke("keep_video", json!({ "id": vod.id })).unwrap();
    eventually("its failure told", || {
        app.heard("video-progress").iter().any(|e| e["id"] == vod.id && e["error"].is_string())
    });
    let app = TestApp::on(app.quit());
    assert!(!video_queue_took(&app, vod.id), "a download that failed was started again, unasked");
}

/// A video asked to download beside a transcription of all of its VOD, from
/// a site without its own player, is carried on at the next start as well as
/// that transcription, and comes down once: whichever begins second uses the
/// first's file (videos.rs `left_unfinished`: "shares that download, as
/// before the quit"). Here the worker's start is held, as on a busy start, so
/// the video's download begins first, as a section; what the transcription
/// left unfinished isn't left beside the video kept, whether both asked for
/// one height or two (`record`: "What other downloads of it left goes in between").
#[test]
fn a_video_asked_beside_a_whole_transcription_comes_down_once_at_the_next_start() {
    comes_down_once_beside_a_whole_transcription(720);
    comes_down_once_beside_a_whole_transcription(1080);
}

/// The above, the video asked at `height`, the transcription's at 1080.
fn comes_down_once_beside_a_whole_transcription(height: u32) {
    let app = TestApp::new();
    let vod = app.add_site_vod("rumble", "r", "Day 3", 60.0);
    let folder = app.quit();
    let whole = {
        let db = library_of(&folder);
        db.set_video_wanted(vod.id, Some(height)).unwrap();
        let whole = db.request(vod.id, 0.0, None).unwrap().id;
        db.set_stretch_status(whole, Status::Downloading, 0.1, None).unwrap();
        whole
    };
    let paths = folder.paths();
    // Its part file, a fragment and yt-dlp's notes on it.
    let media = paths.vod_home(vod.id).media();
    let left =
        ["1080p.mp4.part", "1080p.mp4.part-Frag3", "1080p.mp4.ytdl"].map(|end| media.join(format!("{}.{end}", vod.id)));
    write(&[&left[0], &left[1], &left[2]]);
    let worker = Gate::new();
    folder.holds_worker_start(&worker);
    let app = TestApp::on(folder);
    assert!(video_queue_took(&app, vod.id), "the asked video download wasn't carried on");
    eventually("its video kept", || app.db().vod(vod.id).unwrap().unwrap().media);
    let kept = app.db().media_path(vod.id).unwrap().expect("its video");
    eventually("what the transcription left gone", || left.iter().all(|file| !file.exists()));
    let written = || std::fs::metadata(&kept).unwrap().modified().unwrap();
    let first = written();
    worker.open();
    eventually("the transcription's sound taken", || app.db().stretch(whole).unwrap().unwrap().status == Status::Ready);
    assert_eq!(app.db().audio_path(vod.id).unwrap(), Some(kept.clone()), "its sound from the video kept");
    assert_eq!(written(), first, "it came down again");
}

/// A video asked to download beside a whole transcription that failed (its
/// request stays, in error) is carried on at the next start: that
/// transcription downloads nothing (videos.rs `asked_all`: "one paused or
/// failed, once it's resumed or retried").
#[test]
fn a_video_asked_beside_a_failed_whole_transcription_is_carried_on_at_the_next_start() {
    let app = TestApp::new();
    let vod = app.add_site_vod("rumble", "r", "Day 3", 60.0);
    let folder = app.quit();
    {
        let db = library_of(&folder);
        let whole = db.request(vod.id, 0.0, None).unwrap().id;
        let refused = Some("The site refused the download.");
        db.set_stretch_status(whole, vodscribe_core::db::Status::Error, 0.0, refused).unwrap();
    }
    let app = TestApp::on(folder);
    let begun = Gate::new();
    app.yt_dlp.holds(&begun);
    app.invoke("keep_video", json!({ "id": vod.id, "height": 480 })).unwrap();
    begun.reached();
    let folder = app.quit();
    assert_eq!(library_of(&folder).wanted_videos().unwrap(), [(vod.id, 480)], "the quit kept the ask");
    let app = TestApp::on(folder);
    assert!(video_queue_took(&app, vod.id), "the asked video download wasn't carried on");
}

/// A video download stopped by removing its VOD isn't asked any more, though
/// the app quits before the stopped download ends: the VOD, added again
/// (kept for an edit's piece, its row listed again), doesn't download its
/// video unasked at the next start (videos.rs `stop`: "No longer asked,
/// waiting or under way").
#[test]
fn a_video_download_stopped_by_removing_its_vod_is_not_asked_after_a_quit() {
    let app = TestApp::new();
    let vod = app.add_site_vod("youtube", "noa29qsTc4g", "Day 3", 60.0);
    let edit = app.db().add_edit("Best of").unwrap().id;
    app.db().add_piece(edit, vod.id, (10.0, 20.0), "The landing", None).unwrap();
    let begun = Gate::new();
    app.yt_dlp.holds(&begun);
    app.invoke("keep_video", json!({ "id": vod.id })).unwrap();
    begun.reached();
    app.invoke("delete_vod", json!({ "id": vod.id })).unwrap();
    let app = TestApp::on(app.quit());
    assert!(!video_queue_took(&app, vod.id), "removed, and carried on");
    // Added again, as adding its link again does (`add_to_library`).
    let info = app.db().vod(vod.id).unwrap().unwrap().info;
    let (again, _) = app.db().add_vod(&info).unwrap();
    assert_eq!(again.id, vod.id, "listed again under its own row");
    let app = TestApp::on(app.quit());
    assert!(!video_queue_took(&app, vod.id), "a download stopped by removing its VOD was started again, unasked");
}

/// A video download stopped by Delete all videos isn't asked any more, though
/// the app quits before the stopped download ends: the next start doesn't
/// download it again (videos.rs `stop_all`: "No longer asked, waiting or
/// under way").
#[test]
fn a_video_download_stopped_by_delete_all_videos_is_not_asked_after_a_quit() {
    let app = TestApp::new();
    let vod = app.add_site_vod("youtube", "noa29qsTc4g", "Day 3", 60.0);
    let begun = Gate::new();
    app.yt_dlp.holds(&begun);
    app.invoke("keep_video", json!({ "id": vod.id })).unwrap();
    begun.reached();
    app.invoke("delete_all_videos", json!({})).unwrap();
    let folder = app.quit();
    assert_eq!(library_of(&folder).wanted_videos().unwrap(), Vec::<(i64, u32)>::new(), "the quit kept the ask");
    let app = TestApp::on(folder);
    assert!(!video_queue_took(&app, vod.id), "a download stopped by Delete all videos was carried on, unasked");
}

/// A removed VOD's video download isn't carried on at the next start: the
/// start erases it (core db.rs `wanted_videos`: "only those in its list,
/// and not gone"; vods.rs `Sweeper`).
#[test]
fn a_removed_vods_video_download_is_not_carried_on_at_the_next_start() {
    let app = TestApp::new();
    let vod = app.add_site_vod("youtube", "noa29qsTc4g", "Day 3", 60.0);
    let folder = app.quit();
    {
        let db = library_of(&folder);
        db.set_video_wanted(vod.id, Some(720)).unwrap();
        assert!(db.remove_entry(vod.id).unwrap(), "still used");
    }
    let paths = folder.paths();
    let media = paths.vod_home(vod.id).media();
    std::fs::create_dir_all(&media).unwrap();
    std::fs::write(media.join(format!("{}.mp4.part", vod.id)), b"half").unwrap();
    let app = TestApp::on(folder);
    assert!(!video_queue_took(&app, vod.id), "the download of a removed VOD was carried on");
    eventually("the removed VOD erased", || app.db().vod(vod.id).unwrap().is_none());
}

/// A gone VOD's video isn't downloaded at the next start, though it was
/// asked for: its files went (core db.rs `wanted_videos`: "only those in
/// its list, and not gone"). Remove and Delete video clear the ask; this is
/// a library where it was left, on a VOD listed and gone, as 0.7.3 left one
/// it added back, which the start makes not gone, the ask from before
/// dropped (core sources.rs `back_from_gone`: "An ask for its whole video is
/// from before it went gone").
#[test]
fn a_gone_vods_video_is_not_downloaded_at_the_next_start() {
    let app = TestApp::new();
    let vod = app.add_site_vod("youtube", "noa29qsTc4g", "Day 3", 60.0);
    app.edit_of(&[(vod.id, 10.0, 20.0)]);
    let folder = app.quit();
    {
        let db = library_of(&folder);
        db.set_video_wanted(vod.id, Some(720)).unwrap();
        db.set_gone(vod.id).unwrap();
    }
    let app = TestApp::on(folder);
    assert!(!video_queue_took(&app, vod.id), "the video of a gone VOD was downloaded");
}

/// A clip being made when the app ended is made once at the next start, as
/// one of the clips left unmade (core db.rs `unfinished_clips`: "Clips
/// whose file is still to be made (or was being made when the app
/// stopped)"), not again as an edit left rendering (core edits.rs
/// `unfinished_renders`: "Edits left rendering"). Held as it's made again,
/// it's the only one asked for.
#[test]
fn a_clip_being_made_when_the_app_ended_is_made_once_at_the_next_start() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let halfway = Gate::new();
    app.ffmpeg.holds_at(0.5, &halfway);
    let clip = app.add_clip(vod.id, "0:10", "0:20").unwrap();
    halfway.reached();
    let again = Gate::new();
    let app = TestApp::on_with(app.kill(), |fakes| fakes.ffmpeg.holds_at(0.5, &again));
    again.reached();
    let (running, waiting) = app.state().clips.listed();
    assert_eq!((running, waiting), (Some(clip.id), Vec::new()), "asked for twice");
    again.open();
    assert_eq!(app.made(clip.id).status, ClipStatus::Ready);
}

/// An edit a quit stopped rendering is rendered at the next start (decided
/// for 0.7.4; core edits.rs `unfinished_renders`: "Edits left rendering ...
/// rendered again at the start").
#[test]
fn an_edit_a_quit_stopped_rendering_is_rendered_at_the_next_start() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let other = app.add_video_file("Day 4.mp4", 60.0);
    let edit = app.db().add_edit("Best of").unwrap().id;
    app.db().add_piece(edit, vod.id, (10.0, 20.0), "The landing", None).unwrap();
    app.db().add_piece(edit, other.id, (5.0, 8.0), "The crowd", None).unwrap();
    let ended = Gate::new();
    app.holds_cut_ends(&ended);
    app.invoke("render_edit_now", json!({ "id": edit })).unwrap();
    ended.reached();
    let app = TestApp::on(app.quit());
    let encoding = crate::edits::made_now(app.handle());
    eventually("the edit rendered", || {
        app.db().edit(edit, encoding).unwrap().is_some_and(|e| e.status == ClipStatus::Ready)
    });
}

/// The footage an edit's piece needs, a quit stopped downloading, is
/// downloaded at the next start. A section can't be carried on (ffmpeg
/// writes it): it's downloaded again, its files a quit left gone first
/// (decided for 0.7.4; lib.rs, the comment at `footage::tidy_work` in
/// `tidy_at_start`).
#[test]
fn footage_a_quit_stopped_downloading_is_downloaded_at_the_next_start() {
    let app = TestApp::new();
    let vod = app.add_site_vod("twitch", "2901646294", "Day 3", 600.0);
    let edit = app.db().add_edit("Best of").unwrap().id;
    app.db().add_piece(edit, vod.id, (60.0, 90.0), "The landing", None).unwrap();
    let begun = Gate::new();
    app.yt_dlp.holds(&begun);
    app.with_screen();
    let _ = app.invoke("player_open_edit", json!({ "id": edit, "at": 0.0, "play": false }));
    begun.reached();
    let folder = app.quit();
    let work = folder.paths().work();
    let left: Vec<PathBuf> = std::fs::read_dir(&work)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.file_name().unwrap().to_string_lossy().ends_with(".part"))
        .collect();
    assert!(!left.is_empty(), "the quit left no part of the section");
    let app = TestApp::on(folder);
    eventually("the piece's footage here", || {
        let db = app.db();
        crate::footage::find(app.handle(), &db, vod.id, 60.0, 90.0).is_some()
    });
    assert!(left.iter().all(|p| !p.exists()), "a part the quit left is still there");
}

/// A file received whole from another app's drop, which a quit stopped
/// before it was added, is added at the next start, as its drop would have
/// (decided for 0.7.4; receive.rs's module doc: each is "renamed once
/// whole and added as a file (`vods::add_received`), which
/// moves it to `received/<its VOD's id>`"). One still being received can't
/// be: what was dropping it is gone, so its part goes
/// (`at_start_files_a_quit_left_being_received_go`).
#[test]
fn a_file_received_whole_and_not_yet_added_is_added_at_the_next_start() {
    let app = TestApp::new();
    let folder = app.quit();
    crate::receive::make_incoming(&folder.paths()).unwrap();
    let arrived = folder.paths().received_incoming().join("Day 6.mp4");
    let mut media = vodscribe_core::testkit::Media::video(60.0);
    let video = media.video.as_mut().unwrap();
    (video.width, video.height) = (64, 36);
    media.write(&arrived);
    let app = TestApp::on(folder);
    let vods = app.db().vods().unwrap();
    let added = vods.iter().find(|v| v.info.title == "Day 6").expect("not added");
    let file = added.source_path.clone().expect("its file");
    assert_eq!(Path::new(&file), app.paths().source_received(added.id, "mp4"));
    assert!(Path::new(&file).is_file(), "its file isn't where the library says");
    assert!(!arrived.exists(), "left where it arrived");
    // Added as a drop adds it, its picture from its storyboard.
    eventually("its picture", || app.db().vod(added.id).unwrap().unwrap().thumb.is_some());
}

/// A small video at `at`, its folder made if need be.
#[cfg(unix)]
fn video(at: &Path) {
    std::fs::create_dir_all(at.parent().unwrap()).unwrap();
    let mut media = vodscribe_core::testkit::Media::video(60.0);
    let picture = media.video.as_mut().unwrap();
    (picture.width, picture.height) = (64, 36);
    media.write(at);
}

/// The files the VODs of `app`'s library play.
#[cfg(unix)]
fn vods_files(app: &TestApp) -> Vec<String> {
    app.db().vods().unwrap().into_iter().filter_map(|v| v.source_path).collect()
}

/// A link in the folder files are received into, to a video of the user's
/// elsewhere (a library folder restored, shared or moved), is not a file
/// received there: the start leaves the user's file where it is, and no VOD
/// takes it, so removing that VOD can't delete the user's only copy
/// (receive.rs's module doc: each is "written into the kept videos' folder,
/// under `received/arriving`", and "a file received whole but not yet added
/// is added (`take_up`)"; vods.rs `add_local`: one received only "from
/// where files are received").
#[cfg(unix)]
#[test]
fn a_link_where_files_are_received_leaves_the_users_file_alone() {
    let outside = vodscribe_core::testkit::TempDir::new("outside");
    let theirs = outside.join("Videos").join("wedding.mp4");
    video(&theirs);
    let app = TestApp::new();
    let folder = app.quit();
    let incoming = folder.paths().received_incoming();
    crate::receive::make_incoming(&folder.paths()).unwrap();
    let link = incoming.join("Day 6.mp4");
    std::os::unix::fs::symlink(&theirs, &link).unwrap();
    let app = TestApp::on(folder);
    assert!(theirs.is_file(), "the user's file was moved into the library; its VODs play {:?}", vods_files(&app));
    assert_eq!(vods_files(&app), Vec::<String>::new(), "a VOD took the user's file");
    // Nor does a received file's add (a live drop's too) take one through a link.
    assert!(crate::vods::add_received(app.handle(), &link).is_err(), "added through a link");
    assert!(theirs.is_file(), "the add moved the user's file");
}

/// The folder files are received into a link to a folder of the user's: the
/// start takes none of that folder's videos and deletes none of its files
/// (receive.rs `tidy`, which removes "what a crash or a quit left being
/// received", and `take_up`; `own_folder`: "a link is left alone").
#[cfg(unix)]
#[test]
fn a_linked_folder_where_files_are_received_leaves_the_users_files_alone() {
    let outside = vodscribe_core::testkit::TempDir::new("outside");
    let videos = outside.join("Videos");
    let theirs = users_files(&videos);
    let app = TestApp::new();
    let folder = app.quit();
    let at = folder.paths().received_incoming();
    std::fs::create_dir_all(at.parent().unwrap()).unwrap();
    let _ = std::fs::remove_dir_all(&at);
    std::os::unix::fs::symlink(&videos, &at).unwrap();
    let app = TestApp::on(folder);
    let gone = gone_from(&videos, &theirs);
    assert!(gone.is_empty(), "the user's {gone:?} went; VODs play {:?}", vods_files(&app));
    assert_eq!(vods_files(&app), Vec::<String>::new(), "a VOD took the user's file");
}

/// Files of the user's in their folder `videos`, each one a tidy might take
/// for the app's own: returns them, as named in it.
#[cfg(unix)]
fn users_files(videos: &Path) -> Vec<PathBuf> {
    let films = ["a.mp4", "Talk [2901646294].mp4", "arriving/b.mp4"].map(PathBuf::from);
    let others = ["notes.txt", "c.mp4.part", ".dragndrop-1a2b/d.mp4", "arriving/e.mp4.part", "arriving/notes.txt"]
        .map(PathBuf::from);
    for film in &films {
        video(&videos.join(film));
    }
    for other in &others {
        write(&[&videos.join(other)]);
    }
    films.into_iter().chain(others).collect()
}

/// Those of `files` (`users_files`) that aren't in `folder`.
#[cfg(unix)]
fn gone_from(folder: &Path, files: &[PathBuf]) -> Vec<PathBuf> {
    files.iter().filter(|f| !folder.join(f).is_file()).cloned().collect()
}

/// A library whose folder for videos, received files or clips, all VODs'
/// folder, a VOD's or one of its own is a link to another folder isn't
/// opened: the app starts on the recovery screen, which names the link and
/// where it leads, and neither the library nor that folder is changed
/// (recovery.rs's module doc: "isn't opened: the app would write and delete
/// files in the folder it leads to"). Then each thing the screen says to do
/// (LibraryProblem.svelte) opens it and loses no file, the link deleted as a
/// file manager does, itself and not what it leads to:
/// - the link deleted and that folder moved into its place: the clips and
///   videos in it are the library's again, and even the user's own files,
///   left in it against what the screen says, stay;
/// - only the link deleted: that folder isn't touched.
#[cfg(unix)]
#[test]
fn a_library_with_a_linked_folder_opens_once_the_link_is_dealt_with_and_loses_no_file() {
    use tauri::Manager;
    type Of = fn(&vodscribe_core::Paths, i64) -> PathBuf;
    let folders: [(&str, Of); 6] = [
        ("media", |p, _| p.shared().media()),
        ("received", |p, _| p.shared().received()),
        ("clips", |p, _| p.shared().clips()),
        ("sources", |p, _| p.sources()),
        ("a VOD's folder", |p, vod| p.vod_home(vod).clips().parent().unwrap().into()),
        ("a VOD's clips", |p, vod| p.vod_home(vod).clips()),
    ];
    for (name, of) in folders {
        for moved in [true, false] {
            let case = format!("{name}, the folder {}", if moved { "moved back" } else { "left" });
            let outside = vodscribe_core::testkit::TempDir::new("outside");
            let videos = outside.join("Videos");
            let app = TestApp::new();
            let vod = app.add_video_file("Day 3.mp4", 60.0);
            let clip = app.make_clip(vod.id, "0:10", "0:20");
            let folder = app.quit();
            // The library's own folder, as it is, moved out and linked back.
            let at = of(&folder.paths(), vod.id);
            std::fs::create_dir_all(&at).unwrap();
            std::fs::rename(&at, &videos).unwrap();
            std::os::unix::fs::symlink(&videos, &at).unwrap();
            let theirs = users_files(&videos);
            let before = std::fs::read(folder.paths().db()).unwrap();

            let app = TestApp::on(folder);
            let problem = app.invoke("library_problem", json!({})).unwrap();
            assert_eq!(problem["wrong"], "linked", "{case}: {problem}");
            let error = problem["error"].as_str().unwrap();
            for path in [&at, &videos] {
                assert!(error.contains(&vodscribe_core::tools::shown(path)), "{case}: {error}");
            }
            assert!(app.handle().try_state::<crate::AppState>().is_none(), "{case}: the rest started");
            app.invoke("show_library", json!({})).unwrap();
            assert_eq!(app.desktop().opened(), [app.paths().local], "{case}: the library's folder shown");
            let folder = app.quit();
            assert_eq!(std::fs::read(folder.paths().db()).unwrap(), before, "{case}: the library changed");
            assert_eq!(gone_from(&videos, &theirs), Vec::<PathBuf>::new(), "{case}: went while refused");

            std::fs::remove_file(&at).unwrap();
            if moved {
                std::fs::rename(&videos, &at).unwrap();
            }
            let app = TestApp::on(folder);
            let kept = if moved { &at } else { &videos };
            assert_eq!(gone_from(kept, &theirs), Vec::<PathBuf>::new(), "{case}: went once it opened");
            let vods: Vec<i64> = app.db().vods().unwrap().iter().map(|v| v.id).collect();
            assert_eq!(vods, [vod.id], "{case}: a VOD took the user's file");
            if moved {
                let clip = app.clip(clip.id).expect("the clip");
                assert_eq!(clip.status, ClipStatus::Ready, "{case}");
                assert!(Path::new(&clip.file_path.unwrap()).is_file(), "{case}: the clip's file");
            }
        }
    }
}

/// A library whose whole folder is a link, moved to another disk, opens
/// (core lib.rs `Paths::linked_folders`: "the library's own folder may be
/// reached through a link").
#[cfg(unix)]
#[test]
fn a_library_moved_and_linked_whole_opens() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let clip = app.make_clip(vod.id, "0:10", "0:20");
    let folder = app.quit();
    let disk = vodscribe_core::testkit::TempDir::new("disk");
    let root = folder.paths().root;
    std::fs::rename(&root, disk.join("data")).unwrap();
    std::os::unix::fs::symlink(disk.join("data"), &root).unwrap();
    let app = TestApp::on(folder);
    let clip = app.clip(clip.id).expect("the clip");
    assert_eq!(clip.status, ClipStatus::Ready);
    assert!(Path::new(&clip.file_path.unwrap()).is_file(), "its file");
}

/// Starting a new library over one with a linked folder moves the link
/// aside with it, not the folder it leads to, whose files stay
/// (recovery.rs `set_library_aside`); the new library opens.
#[cfg(unix)]
#[test]
fn a_new_library_over_one_with_a_linked_folder_leaves_the_users_files() {
    let outside = vodscribe_core::testkit::TempDir::new("outside");
    let videos = outside.join("Videos");
    let theirs = users_files(&videos);
    let app = TestApp::new();
    let folder = app.quit();
    let clips = folder.paths().shared().clips();
    let _ = std::fs::remove_dir_all(&clips);
    std::os::unix::fs::symlink(&videos, &clips).unwrap();
    let app = TestApp::on(folder);
    let aside = app.invoke("set_library_aside", json!({})).unwrap();
    let aside = app.paths().aside(aside.as_str().unwrap());
    assert_eq!(std::fs::read_link(aside.shared().clips()).unwrap(), videos, "the link went with its library");
    let app = TestApp::on(app.quit());
    assert_eq!(app.db().vods().unwrap().len(), 0);
    assert_eq!(gone_from(&videos, &theirs), Vec::<PathBuf>::new(), "a file of the user's went");
}

/// A storyboard a quit stopped partway is made on at the next start, from
/// what it had (decided for 0.7.4; storyboards.rs `sweep`: "asks for those
/// missing, of files changed since, or unfinished"; crates/player
/// storyboard.rs `make`: "Makes (or carries on making)").
#[test]
fn a_storyboard_a_quit_stopped_partway_is_made_at_the_next_start() {
    use std::sync::atomic::AtomicBool;
    use vodscribe_player::storyboard::{self, Storyboard};

    let app = TestApp::new();
    let mut source = vodscribe_core::testkit::Media::video(60.0);
    let video = source.video.as_mut().unwrap();
    (video.width, video.height) = (64, 36);
    let vod = app.add_file("Day 3.mp4", &source);
    let file = PathBuf::from(vod.source_path.clone().unwrap());
    let board = app.paths().source_storyboard(vod.id, &file);
    std::fs::create_dir_all(board.parent().unwrap()).unwrap();
    // Its first batch made, then stopped, as a quit stops it.
    let stopped = storyboard::make(app.ffmpeg.path(), &file, &board, &AtomicBool::new(false), |_| false);
    assert!(stopped.is_err(), "made whole before the quit");
    let had = Storyboard::open(&board).unwrap().made();
    assert!(had > 0, "nothing of it made before the quit");
    let _app = TestApp::on(app.quit());
    eventually("its storyboard made", || Storyboard::open(&board).is_ok_and(|b| b.complete()));
    assert!(Storyboard::open(&board).unwrap().made() > had);
}

// A library this version can't read in full.

/// The library of an app that quit on `folder`, as a newer version left it
/// after changing it by `sql` (`library::newer`).
fn changed_by_a_newer_version(folder: &Folder, sql: &str) {
    vodscribe_core::testkit::newer(&folder.paths().db(), sql);
}

/// What the page is told couldn't start with the app (`not_started`).
fn not_started(app: &TestApp) -> serde_json::Value {
    app.invoke("not_started", json!({})).unwrap()
}

/// A library this version can open but not read is no reason not to start:
/// "Only tidying from here, so a library that can't be read isn't a reason
/// not to start" (lib.rs `tidy_at_start`). One a newer version changed so
/// that its VODs can't be read starts, its tidying done (what a site's
/// player was fed goes) and its queues running.
#[test]
fn a_library_that_cannot_be_read_is_no_reason_not_to_start() {
    let app = TestApp::new();
    app.add_video_file("Day 3.mp4", 60.0);
    let folder = app.quit();
    changed_by_a_newer_version(&folder, "ALTER TABLE vods DROP COLUMN channel_url;");
    let fed = folder.paths().temp_embed().join("1").join("1-3.mp4");
    write(&[&fed]);
    let app = TestApp::on(folder);
    assert!(app.db().vods().is_err(), "its VODs can be read");
    assert!(!fed.exists(), "the start's tidying stopped");
    assert_eq!(not_started(&app), json!([]));
}

/// A library a newer version changed, so that this one can't read what its
/// clips left unmade, starts without making clips, and the page is told
/// (decided for 0.7.4: a library the start can open but not read doesn't
/// stop VODscribe starting). What else the start does goes on: a VOD
/// removed and left to erase is erased.
#[test]
fn a_library_whose_clips_cannot_be_read_starts_saying_so() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    app.add_clip(vod.id, "0:10", "0:20").unwrap();
    let removed = app.add_video_file("Day 4.mp4", 60.0);
    app.holds_erasures(&Gate::new());
    app.invoke("delete_vod", json!({ "id": removed.id })).unwrap();
    let folder = app.kill();
    changed_by_a_newer_version(&folder, "ALTER TABLE renders DROP COLUMN encoding;");
    let app = TestApp::on(folder);
    assert_eq!(not_started(&app), json!(["making clips and edits"]));
    app.erasures_done();
    assert!(app.db().vod(removed.id).unwrap().is_none(), "the removed VOD wasn't erased");
}

/// A library a newer version changed, so that this one can't say which clips
/// cut a paste still needs, makes clips all the same, and forgets none of
/// those cut (clips.rs `tidy_at_start`: "as the clips are if the library can't
/// say which of them a paste needs"; clipboard.rs `hold_for_pastes`: "and the
/// queue starts all the same").
#[test]
fn a_library_whose_cut_clips_cannot_be_read_still_makes_clips() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let cut = app.make_clip(vod.id, "0:10", "0:20");
    app.invoke("copy_items", json!({ "items": [{ "kind": "clip", "id": cut.id }] })).unwrap();
    app.invoke("copied_text", json!({ "text": "copied" })).unwrap();
    app.invoke("cut_clips", json!({ "ids": [cut.id] })).unwrap();
    let halfway = Gate::new();
    app.ffmpeg.holds_at(0.5, &halfway);
    let waiting = app.add_clip(vod.id, "0:30", "0:40").unwrap();
    halfway.reached();
    let folder = app.kill();
    changed_by_a_newer_version(&folder, "ALTER TABLE marks RENAME COLUMN note TO said;");
    let app = TestApp::on(folder);
    assert!(app.db().held_for_pastes().is_err(), "what a paste needs can be read");
    assert_eq!(not_started(&app), json!([]));
    assert_eq!(app.made(waiting.id).status, ClipStatus::Ready);
    let kept = app.clip(cut.id).and_then(|c| c.file_path).is_some_and(|file| Path::new(&file).is_file());
    assert!(kept, "the clip cut went");
}

/// A library a newer version changed, so that this one can't read what's
/// left to erase, starts without erasing, and the page is told (decided
/// for 0.7.4). Clips are made.
#[test]
fn a_library_whose_removed_vods_cannot_be_read_starts_saying_so() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let folder = app.quit();
    changed_by_a_newer_version(&folder, "ALTER TABLE vods RENAME COLUMN pieces TO uses;");
    let app = TestApp::on(folder);
    assert_eq!(not_started(&app), json!(["erasing removed VODs"]));
    let clip = app.add_clip(vod.id, "0:10", "0:20").unwrap();
    assert_eq!(app.made(clip.id).status, ClipStatus::Ready);
}

/// A library a newer version changed, so that this one can't read which video
/// downloads a quit stopped, starts without them, and the page is told
/// (lib.rs `start_queues`: "One that can't start, as when it can't read what
/// was left ... is no reason for the others or the app not to: it's logged,
/// and listed for the page to say"). Clips are made.
#[test]
fn a_library_whose_video_downloads_cannot_be_read_starts_saying_so() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let folder = app.quit();
    changed_by_a_newer_version(&folder, "ALTER TABLE vods RENAME COLUMN video_height TO kept_height;");
    let app = TestApp::on(folder);
    assert!(app.db().wanted_videos().is_err(), "what was left can be read");
    assert_eq!(not_started(&app), json!(["downloading videos"]));
    let clip = app.add_clip(vod.id, "0:10", "0:20").unwrap();
    assert_eq!(app.made(clip.id).status, ClipStatus::Ready);
}

// Quitting.

/// The jobs a quit stops record no failure, and carry on at the next start:
/// "The library's writes stop first, so the jobs whose processes stop don't
/// record that as a failure: they carry on at the next start as after any
/// quit" (lib.rs `quit`). A clip's cut is stopped halfway: its ffmpeg
/// ends with the app.
#[test]
fn jobs_stopped_by_a_quit_record_no_failure_and_carry_on_at_the_next_start() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let halfway = Gate::new();
    app.ffmpeg.holds_at(0.5, &halfway);
    let clip = app.add_clip(vod.id, "0:10", "0:20").unwrap();
    halfway.reached();
    let folder = app.quit();
    let left = library_of(&folder).clip(clip.id).unwrap().expect("the clip kept");
    assert!(
        matches!(left.status, ClipStatus::Waiting | ClipStatus::Cutting) && left.error.is_none(),
        "the quit recorded {:?} ({:?})",
        left.status,
        left.error
    );
    let app = TestApp::on(folder);
    let made = app.made(clip.id);
    assert_eq!((made.status, made.error), (ClipStatus::Ready, None));
}

/// A clip cut and not pasted goes at the start after the app quit, its file
/// with it: the quit leaves it, as quitting doesn't wait for the disk (lib.rs
/// `quit`; clips.rs `tidy_at_start`; 0.7.3: "Cut clips wait for a paste.
/// Ctrl+X ... keeps the clip and its file until you paste it, copy or cut
/// again, or quit").
#[test]
fn a_cut_not_pasted_goes_at_the_start_after_the_quit() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let clip = app.make_clip(vod.id, "0:10", "0:20");
    // Ctrl+X, as the page does it (copyPaste.ts `cutOut`).
    app.invoke("copy_items", json!({ "items": [{ "kind": "clip", "id": clip.id }] })).unwrap();
    app.invoke("copied_text", json!({ "text": "copied" })).unwrap();
    app.invoke("cut_clips", json!({ "ids": [clip.id] })).unwrap();
    let file = PathBuf::from(app.clip(clip.id).expect("held by the cut").file_path.expect("its file"));
    let folder = app.quit();
    assert!(file.is_file(), "deleted as it quit");
    let next = TestApp::on(folder);
    assert!(next.clip(clip.id).is_none(), "the cut clip is still in the library");
    assert!(!file.exists(), "the cut clip's file was kept");
}

/// Opened again while it runs, the app goes on. "If this one is quitting ...
/// its window has gone, so it starts again once it has, or nothing would
/// open" (lib.rs `opened_again`).
#[test]
fn opened_again_as_it_quits_the_app_starts_again() {
    let app = TestApp::new();
    crate::opened_again(app.handle());
    assert!(!app.db().writes_stopped(), "it quit, opened again as it ran");
    crate::quit(app.handle());
    crate::opened_again(app.handle());
    let (code, _folder) = app.exited();
    assert_eq!(code, tauri::RESTART_EXIT_CODE, "it quit for good");
}

/// A file the app couldn't delete as it ran is tried again as it quits
/// (lib.rs `quit`, `files::delete_leftovers`; 0.4.1 Fixes: "On Windows, a clip
/// deleted while an edit was rendering from it kept its file"). A folder it
/// can't write to holds the file here, as Windows holds one open; it's let
/// go before the quit. The next start's try is the kit's own spec
/// (testkit/tests.rs, `a_file_left_undeleted_goes_at_the_next_start`).
#[cfg(unix)]
#[test]
fn files_left_to_delete_are_tried_again_as_the_app_quits() {
    use std::os::unix::fs::PermissionsExt;
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let clip = app.make_clip(vod.id, "0:10", "0:20");
    let file = PathBuf::from(clip.file_path.clone().unwrap());
    let clips = app.paths().vod_home(vod.id).clips();
    let mode = |m| std::fs::set_permissions(&clips, std::fs::Permissions::from_mode(m)).unwrap();
    mode(0o555);
    app.invoke("delete_clip", json!({ "id": clip.id })).unwrap();
    assert!(file.is_file(), "deleted as it ran after all");
    mode(0o755);
    let _folder = app.quit();
    assert!(!file.exists(), "left after the quit");
}

/// On a Mac the socket a second copy finds the first by is one for the whole
/// computer, and "whoever listens there is taken for this account's copy"
/// (lib.rs `one_copy`): one another account made isn't asked, or its program
/// could end each start of the app.
#[cfg(unix)]
#[test]
fn what_another_account_put_at_the_macs_socket_is_never_taken_for_this_ones() {
    use std::os::unix::fs::{MetadataExt, symlink};
    use vodscribe_core::fresh::another_accounts;
    let dir = vodscribe_core::testkit::TempDir::new("one-copy");
    let (own, link) = (dir.join("own.sock"), dir.join("link.sock"));
    std::fs::write(&own, b"").unwrap();
    symlink("/", &link).unwrap();
    assert!(!another_accounts(&dir.join("none.sock")), "nobody's");
    assert!(!another_accounts(&own) && !another_accounts(&link), "this account's");
    // "/" is root's. (Root itself, as in a container, has it for its own.)
    if std::fs::metadata("/").unwrap().uid() != std::fs::metadata(&own).unwrap().uid() {
        assert!(another_accounts(Path::new("/")), "another account's");
    }
    // Named as the plugin names it, from the app's identifier.
    let config: serde_json::Value = serde_json::from_str(include_str!("../../tauri.conf.json")).unwrap();
    let identifier = config["identifier"].as_str().unwrap().replace(['.', '-'], "_");
    assert_eq!(crate::MAC_SOCKET, format!("/tmp/{identifier}_si.sock"));
}
