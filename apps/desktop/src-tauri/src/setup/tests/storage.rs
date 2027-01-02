//! The storage commands, as Settings calls them: the size of the downloads
//! and Repair VODscribe, which deletes them (`cache_size`, `clear_cache`,
//! Settings › Help); the size of the kept videos (`media_size`, Settings ›
//! Storage), and of the copy of the library from before 0.7.5, which is
//! deleted there (`old_library_size`, `delete_old_library`); the data
//! folder, named and opened (`data_dir`, `open_data_dir`, Settings ›
//! Privacy); and what this computer plays (`set_playable`, playable.ts at
//! each start). Which folders are the downloads, and what each size counts,
//! is core lib.rs's `Paths`, specified in core tests/layout.rs.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use vodscribe_core::db::{ClipStatus, Status};
use vodscribe_core::playable::Playable;
use vodscribe_core::testkit::{Addon, Gate, eventually, said};

use crate::testkit::{Folder, TestApp};

/// Bytes the command `cmd` answers (`cache_size`, `media_size`,
/// `old_library_size`).
fn bytes(app: &TestApp, cmd: &str) -> u64 {
    app.invoke(cmd, json!({})).unwrap().as_u64().unwrap()
}

/// Repair VODscribe… answered Repair (`clear_cache`).
fn repair(app: &TestApp) -> Result<Value, Value> {
    app.invoke("clear_cache", json!({}))
}

/// A VOD from a site without its own player, its video kept (Download
/// video, `keep_video`): its id and the file kept.
fn kept_video(app: &TestApp) -> (i64, PathBuf) {
    let vod = app.add_site_vod("peertube", "talk-1", "The talk", 600.0);
    app.invoke("keep_video", json!({ "id": vod.id })).unwrap();
    eventually("its video kept", || app.db().vod(vod.id).unwrap().unwrap().media);
    let named = |f: &PathBuf| f.file_name().unwrap().to_string_lossy().starts_with(&format!("{}.", vod.id));
    let files: Vec<PathBuf> = app.in_homes(|home| home.media()).into_iter().filter(named).collect();
    let [file] = files.try_into().unwrap();
    // Its download ends a moment after, and Repair waits for it.
    eventually("its download over", || !app.state().videos.busy());
    (vod.id, file)
}

fn size(file: &Path) -> u64 {
    std::fs::metadata(file).unwrap().len()
}

/// The size Settings gives for Repair is of what Repair deletes, the
/// speech model among it, and not the kept videos: after a repair it's
/// none, the kept video still there (setup.rs `cache_size`: "Bytes of
/// downloaded files that `clear_cache` would delete"; Settings.svelte names
/// the speech model among them where it's here).
#[test]
fn the_size_repair_gives_is_what_it_deletes() {
    let app = TestApp::new();
    app.worker();
    let model = bytes(&app, "cache_size");
    assert!(model > 0, "the speech model isn't counted");
    let (_, video) = kept_video(&app);
    repair(&app).unwrap();
    assert_eq!(bytes(&app, "cache_size"), 0);
    assert_eq!((bytes(&app, "media_size"), video.is_file()), (size(&video), true), "the kept video");
}

/// Repair keeps the library: its VODs, their transcripts and clips, the
/// kept videos and the settings (setup.rs `clear_cache`: "The library,
/// transcripts and settings are kept"; Settings.svelte, Repair's question:
/// "Your library, transcripts, chats and kept videos stay").
#[test]
fn repair_keeps_the_library_transcripts_settings_and_kept_videos() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    app.says(vod.id, 12.0, "The Eagle has landed");
    let clip = app.make_clip(vod.id, "0:10", "0:20");
    let (site, video) = kept_video(&app);
    let mut settings = app.invoke("get_settings", json!({})).unwrap();
    settings["theme"] = json!("dark");
    app.invoke("set_settings", json!({ "settings": settings })).unwrap();
    let library = |app: &TestApp| {
        let vods = app.invoke("list_vods", json!({})).unwrap();
        let vods: Vec<_> = vods.as_array().unwrap().iter().map(|v| (v["id"].clone(), v["title"].clone())).collect();
        (vods, app.invoke("transcript", json!({ "vodId": vod.id })).unwrap(), app.clips(vod.id))
    };
    let before = library(&app);
    let video_bytes = std::fs::read(&video).unwrap();

    repair(&app).unwrap();
    assert_eq!(library(&app), before);
    assert!(Path::new(clip.file_path.as_deref().unwrap()).is_file(), "the clip's file");
    assert!(app.db().vod(site).unwrap().unwrap().media, "the kept video's");
    assert_eq!(std::fs::read(&video).unwrap(), video_bytes);
    assert_eq!(app.invoke("get_settings", json!({})).unwrap(), settings);
}

/// After a repair, setup has the tools to download again, and the next
/// transcription asks what to download for it (setup.rs `clear_cache`:
/// "setup runs again afterwards, and the next transcription asks what to
/// download for it"; Settings.svelte: "then sets VODscribe up again").
#[test]
fn after_a_repair_the_tools_download_again_and_the_model_when_asked() {
    let app = TestApp::new();
    app.worker();
    let has = |app: &TestApp| {
        let status = app.invoke("setup_status", json!({})).unwrap();
        let asks = app.invoke("transcription_needs", json!({})).unwrap();
        (status["yt_dlp"].clone(), status["ffmpeg"].clone(), json!(asks.is_null()))
    };
    assert_eq!(has(&app), (json!(true), json!(true), json!(true)));
    repair(&app).unwrap();
    assert_eq!(has(&app), (json!(false), json!(false), json!(false)));
}

/// After a repair the page is told of the VODs something was asked of, whose
/// downloads begun it deleted (the audio's; an unfinished video stays), and
/// of no other (setup.rs `clear_cache`: "Only a VOD something was asked of
/// can have changed").
#[test]
fn the_page_is_told_of_the_vods_a_repair_changed() {
    let app = TestApp::new();
    let [_, audio, video] = ["one", "two", "three"].map(|id| app.add_site_vod("youtube", id, id, 60.0).id);
    let (work, media) = (app.paths().work(), app.paths().vod_home(video).media());
    for (vod, folder) in [(audio, &work), (video, &media)] {
        let request = app.db().request(vod, 0.0, None).unwrap().id;
        app.db().set_stretch_status(request, Status::Paused, 0.4, None).unwrap();
        std::fs::create_dir_all(folder).unwrap();
        std::fs::write(folder.join(format!("{vod}.mp4.part")), b"half of it").unwrap();
    }
    let before = app.heard("vod").len();
    repair(&app).unwrap();
    let mut told: Vec<_> =
        app.heard("vod")[before..].iter().map(|v| (v["id"].as_i64(), v["partial"].as_bool())).collect();
    told.sort();
    assert_eq!(told, [(Some(audio), Some(false)), (Some(video), Some(true))]);
}

/// A repair that can't delete one of the folders (here the speech models')
/// says which, and what it did delete isn't taken to be there: a stretch
/// whose audio was waiting to be transcribed is downloaded again (setup.rs
/// `clear_cache`: "Past them some are gone, also when one can't be").
#[cfg(unix)]
#[test]
fn a_repair_that_cant_delete_a_folder_forgets_what_it_did_delete() {
    use std::os::unix::fs::PermissionsExt;
    let app = TestApp::new();
    let vod = app.add_site_vod("youtube", "one", "one", 60.0).id;
    let request = app.db().request(vod, 0.0, None).unwrap().id;
    app.db().set_stretch_status(request, Status::Paused, 0.4, None).unwrap();
    std::fs::create_dir_all(app.paths().work()).unwrap();
    let sound = app.paths().source_audio(vod, "m4a");
    std::fs::write(&sound, b"its sound").unwrap();
    app.db().set_audio_path(vod, sound.to_str()).unwrap();
    std::fs::create_dir_all(app.paths().models()).unwrap();
    std::fs::write(app.paths().models().join("model"), b"model").unwrap();
    let mode = |mode| std::fs::set_permissions(app.paths().models(), std::fs::Permissions::from_mode(mode)).unwrap();
    mode(0o555);
    let before = app.heard("vod").len();
    let said = repair(&app);
    mode(0o755);
    let models = vodscribe_core::tools::shown(app.paths().models());
    assert!(said.unwrap_err().as_str().unwrap().contains(&models), "the folder isn't named");
    assert_eq!(app.db().audio_path(vod).unwrap(), None, "its deleted sound is taken to be there");
    assert!(app.heard("vod").len() > before, "the page isn't told");
}

/// A transcription under way is paused by a repair, its lines so far kept
/// (setup.rs `clear_cache`: "pausing transcriptions, … first";
/// Settings.svelte, Repair's question: "Transcriptions in progress are
/// paused"). The worker is held after its first minute.
#[test]
fn repair_pauses_a_transcription_under_way_keeping_its_lines() {
    let app = TestApp::new();
    app.worker().hears([said(10.0, "The Eagle has landed."), said(300.0, "Said later.")].concat());
    let vod = app.add_video_file("Ten minutes.mp4", 600.0);
    let held = Gate::new();
    app.worker().holds(&held);
    let asked = app.invoke("transcribe_stretch", json!({ "vodId": vod.id, "start": 0.0, "end": null })).unwrap();
    let request = asked["id"].as_i64().unwrap();
    held.reached();
    eventually("its first minute written", || app.db().requests(vod.id).unwrap().iter().any(|s| s.reached.is_some()));

    repair(&app).unwrap();
    assert_eq!(app.db().stretch(request).unwrap().unwrap().status, Status::Paused);
    let lines: Vec<_> = app.db().lines(vod.id).unwrap().into_iter().map(|l| (l.start, l.text)).collect();
    assert_eq!(lines, [(10.0, "The Eagle has landed.".to_string())]);
    held.open();
}

/// Repair doesn't begin while a clip is being made, nor with one waiting
/// (setup.rs `clear_cache`: "refused while clips, edits or videos are on
/// their way"): both are made, with the tools still there, and it can be
/// asked again.
#[test]
fn repair_waits_for_clips_to_be_made() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let held = Gate::new();
    app.ffmpeg.holds_at(0.5, &held);
    let clips = [("0:10", "0:20"), ("0:30", "0:40")].map(|(from, to)| app.add_clip(vod.id, from, to).unwrap().id);
    held.reached();
    let refused = repair(&app);
    app.ffmpeg.works();
    held.open();
    assert_eq!(clips.map(|id| app.made(id).status), [ClipStatus::Ready; 2], "Repair answered {refused:?}");
    assert_eq!(refused, Err(json!("Wait for the clips, edits and video downloads to finish first, or stop them.")));
    repair(&app).unwrap();
}

/// Repair closes what's open in the player first, paused or not (setup.rs
/// `clear_cache`: "closing the player"): its ffmpeg runs as long as it's
/// open, and on Windows a program that runs can't be deleted.
#[test]
fn repair_closes_the_player_whose_ffmpeg_it_deletes() {
    let app = TestApp::new();
    app.with_screen();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    app.invoke("player_open", json!({ "id": vod.id, "at": 10.0, "play": false })).unwrap();
    let open = || serde_json::to_value(app.state().player.seen()).unwrap()["open"].clone();
    assert_eq!(open(), json!(true));
    repair(&app).unwrap();
    assert_eq!(open(), json!(false), "its ffmpeg was deleted under it");
}

/// Repair waits for setup's download to finish, deleting nothing meanwhile
/// (setup.rs `clear_cache`: "so setup, a yt-dlp update or the GPU add-on
/// can't start downloading into folders that are being deleted"). The
/// download is held at ffmpeg, which nothing answers. (Those behind the library it stops: the
/// speech model's, speech_model/tests.rs
/// `repair_stops_the_download_and_leaves_nothing_of_it`, and Deno's, deno.rs
/// `repair_stops_denos_download_and_leaves_nothing_of_it`.)
#[test]
fn repair_waits_for_setups_download_to_finish() {
    let _turn = super::turn();
    let app = TestApp::new();
    let held = Gate::new();
    std::fs::remove_file(app.ffmpeg.path()).unwrap();
    app.net.holds(vodscribe_core::deps::ffmpeg().unwrap().url, &held);
    app.invoke("run_setup", json!({})).unwrap();
    held.reached();
    assert_eq!(repair(&app), Err(json!(super::PARTS_BUSY)));
    assert!(app.yt_dlp.path().is_file(), "the tools deleted");
    assert!(app.state().setup.running(), "setup's download let go");
    held.open();
    eventually("setup ended", || !app.state().setup.running());
    repair(&app).unwrap();
}

/// Repair waits for the GPU add-on's download to finish too (setup.rs
/// `clear_cache`, as above). The download is held at its pack, the kit's
/// (`Addon`), then refused.
#[test]
fn repair_waits_for_the_gpu_add_ons_download_to_finish() {
    let app = TestApp::new();
    let addon = Addon::at(&app.paths().gpu_pack());
    let first = &addon.files()[0].0;
    let held = Gate::new();
    app.net.answers(first, 404).holds(first, &held);
    app.invoke("install_gpu_pack", json!({})).unwrap();
    held.reached();
    assert_eq!(repair(&app), Err(json!(super::PARTS_BUSY)));
    assert!(app.ffmpeg.path().is_file(), "the tools deleted");
    assert!(app.state().gpu.running() && !app.state().setup.running(), "the add-on's download let go");
    held.open();
    eventually("the add-on's download ended", || !app.state().gpu.running());
    repair(&app).unwrap();
}

/// Settings › Storage gives the space the kept videos take: none at first,
/// then what the kept one holds (setup.rs `media_size`: "Bytes of the
/// downloaded videos"; CHANGELOG.md, 0.3.0: "Settings →
/// Storage chooses 480p to 1080p and shows the space they take"). What the
/// size counts is core tests/layout.rs's
/// (`the_kept_videos_are_counted_apart_from_the_cache`).
#[test]
fn the_kept_videos_size_is_the_space_they_take() {
    let app = TestApp::new();
    assert_eq!(bytes(&app, "media_size"), 0);
    let (_, video) = kept_video(&app);
    assert_eq!(bytes(&app, "media_size"), size(&video));
}

/// Settings › Privacy names the folder the library and settings are in
/// (setup.rs `data_dir`: "Where the library and settings live, for the
/// privacy section in Settings").
#[test]
fn the_folder_named_is_where_the_library_and_settings_are() {
    let app = TestApp::new();
    let named = app.invoke("data_dir", json!({})).unwrap();
    let folder = PathBuf::from(named.as_str().unwrap());
    let paths = app.paths();
    assert_eq!((paths.db().parent(), paths.settings().parent()), (Some(folder.as_path()), Some(folder.as_path())));
    assert!(paths.db().is_file(), "no library there");
}

/// Open folder opens the data folder, and nothing else whatever the page
/// sends (setup.rs `open_data_dir`: "Opens the data folder in the system
/// file manager. It takes no path, so the UI can't use it to open anything
/// else").
#[test]
fn open_folder_opens_the_data_folder_and_nothing_else() {
    let app = TestApp::new();
    let elsewhere = app.paths().root.with_file_name("elsewhere");
    app.invoke("open_data_dir", json!({})).unwrap();
    app.invoke("open_data_dir", json!({ "path": elsewhere })).unwrap();
    assert_eq!(app.desktop().opened(), [app.paths().root.clone(), app.paths().root.clone()]);
}

/// Where the clips and videos are in a folder of their own, as on Windows,
/// Settings › Privacy names and opens that one too (setup.rs `files_dir`:
/// "Where the clips and videos are, when that isn't the library's folder").
#[test]
fn the_clips_and_videos_folder_is_named_where_its_another() {
    let app = TestApp::new();
    assert_eq!(app.invoke("files_dir", json!({})).unwrap(), Value::Null, "all in one folder");
    let app = TestApp::on(Folder::in_two());
    let named = app.invoke("files_dir", json!({})).unwrap();
    let (folder, paths) = (PathBuf::from(named.as_str().unwrap()), app.paths());
    let homes = [paths.shared().clips(), paths.shared().media(), paths.sources(), paths.edits()];
    assert!(homes.iter().all(|dir| dir.starts_with(&folder)), "{named}");
    assert!(!paths.db().starts_with(&folder), "{named}");
    app.invoke("open_files_dir", json!({})).unwrap();
    assert_eq!(app.desktop().opened(), [folder]);
}

/// What this computer plays, as the page says at each start, is kept for
/// the downloads, which may run with no window open: the last said, also
/// after a restart (setup.rs `set_playable`: "Saves what this computer's
/// webview plays (playable.ts asks it at each start)"; core playable.rs:
/// "the answer is saved here, so downloads, which may run with no window
/// open, pick a format that plays"). How a download picks from it is core
/// playable.rs's (`Playable::selector`).
#[test]
fn what_this_computer_plays_is_kept_for_the_downloads() {
    let app = TestApp::new();
    let said = |app: &TestApp, playable: Value| {
        app.invoke("set_playable", json!({ "playable": playable })).unwrap();
        serde_json::from_value::<Playable>(playable).unwrap()
    };
    let kept = |app: &TestApp| Playable::load(&app.paths().playable());
    assert_eq!(kept(&app), Playable::default(), "before the page has said");
    let first = said(&app, json!({ "video": [["av1", "opus"], ["h264", "aac"]], "audio": ["opus"] }));
    assert_eq!(kept(&app), first);
    let app = TestApp::on(app.quit());
    assert_eq!(kept(&app), first, "after a restart");
    let next = said(&app, json!({ "video": [["vp9", "opus"]], "audio": ["vorbis"] }));
    assert_eq!(kept(&app), next);
}

/// Settings says what the copy of the library from before 0.7.5 takes, and
/// deletes it: the only way back to an older version, nothing else does
/// (setup.rs `old_library_size`, `delete_old_library`). A copy from an
/// upgrade since stays, as the library does.
#[test]
fn the_library_from_before_0_8_0_is_sized_and_deleted_from_settings() {
    let app = TestApp::new();
    assert_eq!(bytes(&app, "old_library_size"), 0, "a library that had no version before");
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let folder = app.quit();
    let db = folder.paths().db();
    // As an older version left it: upgraded as the app starts.
    drop(vodscribe_core::testkit::back_to(&db, 47));
    let app = TestApp::on(folder);
    let before = db.with_file_name("library-kept-v47.sqlite");
    let since = db.with_file_name("library-v999.sqlite");
    std::fs::write(&since, b"copy").unwrap();
    assert_eq!(bytes(&app, "old_library_size"), size(&before));
    app.invoke("delete_old_library", json!({})).unwrap();
    assert!(!before.exists(), "the copy stayed");
    assert!(since.is_file(), "a copy from an upgrade since went");
    assert_eq!(bytes(&app, "old_library_size"), 0);
    assert!(app.db().vod(vod.id).unwrap().is_some(), "the library went");
    // Nothing left to delete: not an error.
    app.invoke("delete_old_library", json!({})).unwrap();
}
