//! The kept videos' specs (videos.rs): a VOD's whole video downloaded on
//! request ("Keep video", Play on a site without its own player), one at a
//! time, stopped, listed for the page, deleted all at once from Settings ›
//! Storage, and their folder opened. Downloads run on the kit's fake yt-dlp,
//! held at a `Gate` where a test needs one under way.
//!
//! Stated elsewhere, cited here and not repeated:
//! - A download a quit stopped carries on at the next start, at the height
//!   asked, and with a whole transcription beside it the video comes down
//!   once; one that failed, and one stopped by removing its VOD or by Delete
//!   all videos, don't (CHANGELOG.md, 0.7.4: "Unfinished work resumes after a
//!   restart."):
//!   tests/start.rs `a_video_download_a_quit_stopped_carries_on_at_the_next_start`,
//!   `a_video_download_that_failed_is_not_started_again_at_the_next_start`,
//!   `a_video_asked_beside_a_whole_transcription_comes_down_once_at_the_next_start`,
//!   `a_video_asked_beside_a_failed_whole_transcription_is_carried_on_at_the_next_start`,
//!   `a_video_download_stopped_by_removing_its_vod_is_not_asked_after_a_quit`,
//!   `a_video_download_stopped_by_delete_all_videos_is_not_asked_after_a_quit`,
//!   `a_removed_vods_video_download_is_not_carried_on_at_the_next_start`.
//! - Delete all videos cancels the transcriptions reading them, keeping
//!   their lines, and takes the library before the queue (CHANGELOG.md,
//!   0.7.4: "Delete video works during a transcription."):
//!   vods/tests/removing.rs
//!   `delete_all_videos_cancels_the_transcriptions_reading_them_keeping_their_lines`,
//!   `delete_all_videos_takes_the_library_before_the_queue`.
//! - A VOD playing as its video downloads, or opened as it's kept, plays the
//!   video kept (CHANGELOG.md, 0.7.0 Fixes: "Playback survives the download
//!   finishing."): player/tests.rs
//!   `a_vod_playing_as_it_downloads_plays_the_kept_video_from_where_it_is`,
//!   `a_vod_opened_as_its_video_is_kept_plays_the_video_kept`.
//! - A video kept on request stays when its transcription is canceled:
//!   vods/tests/transcribing.rs `a_cancel_keeps_a_video_downloaded_on_request`.
//! - A refresh of a VOD's details runs beside its video downloading:
//!   vods/tests/adding.rs
//!   `refresh_details_runs_beside_a_download_or_transcription_without_touching_either`.

use super::*;

use std::sync::Arc;
use std::sync::mpsc;

use serde_json::{Value, json};
use vodscribe_core::db::{ClipStatus, Status};
use vodscribe_core::fetch::VodInfo;
use vodscribe_core::testkit::{Gate, Media, PowerCut, WAIT, eventually, library, library::said, yt_dlp};

use crate::testkit::{TestApp, checked_then, near};

/// A minute of YouTube VOD, "A talk"; the fake site serves it.
fn a_youtube_vod(app: &TestApp) -> Vod {
    app.add_site_vod("youtube", "noa29qsTc4g", "A talk", 60.0)
}

/// A minute of VOD from a site without its own player (`pipeline::keeps_video`).
fn a_rumble_vod(app: &TestApp, id: &str) -> Vod {
    app.add_site_vod("rumble", id, "A talk", 60.0)
}

/// "Keep video" on VOD `id`'s row, at the Storage quality: the command's answer.
fn keep(app: &TestApp, id: i64) -> Result<Value, Value> {
    app.invoke("keep_video", json!({ "id": id }))
}

/// The video-progress events the page has heard of VOD `id`, in order.
fn progress_of(app: &TestApp, id: i64) -> Vec<Value> {
    app.heard("video-progress").into_iter().filter(|p| p["id"] == id).collect()
}

/// Waits till the page hears VOD `id`'s video download is over, and gives
/// what it heard then. The queue is done with it a moment later (`downloads`).
fn over(app: &TestApp, id: i64) -> Value {
    eventually("its download over", || progress_of(app, id).iter().any(|p| p["progress"].is_null()));
    progress_of(app, id).into_iter().rfind(|p| p["progress"].is_null()).unwrap()
}

/// Waits till VOD `id` says its video is kept.
fn kept(app: &TestApp, id: i64) {
    eventually("its video kept", || app.db().vod(id).unwrap().unwrap().media);
}

/// The VODs whose video is downloading or waiting to, as the page asks.
fn downloads(app: &TestApp) -> Vec<i64> {
    serde_json::from_value(app.invoke("video_downloads", json!({})).unwrap()).unwrap()
}

/// The part files VOD `id`'s video download has written in the kept videos' folder.
fn parts(app: &TestApp, id: i64) -> Vec<std::path::PathBuf> {
    vodscribe_core::fetch::part_files(&app.paths().source_video_stem(id)).into_iter().map(|(p, _)| p).collect()
}

/// Whether VOD `id` has a file of its own in the kept videos' folder.
fn has_files(app: &TestApp, id: i64) -> bool {
    let stem = id.to_string();
    let Ok(entries) = std::fs::read_dir(app.paths().media()) else { return false };
    entries.flatten().any(|e| e.file_name().to_string_lossy().split('.').next() == Some(stem.as_str()))
}

// Keep video.

/// "Keep video" downloads a site's VOD's whole video and keeps it in the
/// kept videos' folder, the VOD then saying it has it; the page hears the
/// download start, then end with no error (videos.rs, its module doc:
/// "Downloading a VOD's whole video to this computer, on request … Kept
/// like other sites' videos, in `Paths::media`"; videos.rs `keep_video`:
/// "Queues the download of VOD `id`'s whole video"; videos.rs
/// `VideoProgress`: "`progress` is None once it's over").
#[test]
fn keep_video_downloads_a_site_vods_whole_video_and_keeps_it() {
    let app = TestApp::new();
    let vod = a_youtube_vod(&app);
    assert_eq!(keep(&app, vod.id), Ok(Value::Null));
    assert_eq!(progress_of(&app, vod.id)[0]["progress"], 0.0, "the page wasn't told it started");
    let ended = over(&app, vod.id);
    assert_eq!(ended["error"], Value::Null, "{ended}");
    let file = app.db().media_path(vod.id).unwrap().expect("its video recorded");
    assert!(Path::new(&file).starts_with(app.paths().media()), "kept outside the videos' folder: {file}");
    let media = Media::read(Path::new(&file)).expect("its video");
    assert!(near(media.duration, 60.0), "not all of it: {}", media.duration);
    assert_eq!(media.cut_from, Some((vod.info.url.clone(), 0.0)));
    assert!(app.db().vod(vod.id).unwrap().unwrap().media);
    assert!(parts(&app, vod.id).is_empty(), "a part file left");
}

/// A video asked for that the library refuses to record (its disk full) isn't
/// downloaded: the page is told so, and nothing downloads behind that
/// (videos.rs `keep_video`: "refused, the page is told so and nothing
/// downloads").
#[test]
fn a_video_whose_ask_cant_be_recorded_isnt_downloaded() {
    let app = TestApp::new();
    let vod = a_youtube_vod(&app);
    let downloading = Gate::new();
    app.yt_dlp.holds(&downloading);
    let refusing = library::refuses(&app.paths().db(), "UPDATE OF video_height ON vods");
    let asked = keep(&app, vod.id);
    let downloads = downloads(&app);
    downloading.open();
    assert!(asked.is_err(), "the page isn't told: {asked:?}");
    assert_eq!(downloads, Vec::<i64>::new(), "downloads though it was refused");
    refusing.takes();
    keep(&app, vod.id).unwrap();
    kept(&app, vod.id);
}

/// The page hears the VOD has its video before it hears the download is
/// over, so a VOD from a site without its own player isn't taken for
/// unplayable meanwhile (videos.rs `Videos::run`: "The VOD first: told the
/// download's over while the VOD doesn't say it has its video yet, the
/// page of one from a site without a player would take it for unplayable,
/// and take down its player").
#[test]
fn the_page_hears_the_vod_has_its_video_before_it_hears_the_download_is_over() {
    let app = TestApp::new();
    let vod = a_rumble_vod(&app, "r1");
    keep(&app, vod.id).unwrap();
    over(&app, vod.id);
    let told = app.heard("vod");
    assert!(told.iter().any(|v| v["id"] == vod.id && v["media"] == true), "not told it has its video: {told:?}");
}

/// A quality that Settings › Storage doesn't offer is refused, and nothing
/// is downloaded (videos.rs `HEIGHTS`: "The heights a download can be
/// capped at (as Settings → Storage offers)").
#[test]
fn keep_video_refuses_a_quality_storage_does_not_offer() {
    let app = TestApp::new();
    let vod = a_youtube_vod(&app);
    let refused = app.invoke("keep_video", json!({ "id": vod.id, "height": 360 }));
    assert_eq!(refused, Err(json!("That isn't one of the video qualities.")));
    assert_eq!(downloads(&app), Vec::<i64>::new());
    assert_eq!(progress_of(&app, vod.id), Vec::<Value>::new());
    assert_eq!(app.db().wanted_videos().unwrap(), []);
}

/// "Keep video" with no quality asks for the one Settings › Storage
/// chooses, 1080p unless chosen otherwise, and one given is asked as given
/// (videos.rs `keep_video`: "at most `height` tall, or as Settings →
/// Storage says"; core settings.rs `DEFAULT_VIDEO_HEIGHT`: "1080p"; core
/// db.rs `set_video_wanted`: "VOD `id`'s whole video is asked to download
/// at most `height` tall"). Each is held once begun.
#[test]
fn keep_video_with_no_quality_asks_for_the_one_storage_chooses() {
    let app = TestApp::new();
    let first = a_youtube_vod(&app);
    let second = app.add_site_vod("twitch", "2901646294", "Day 4", 60.0);
    let third = app.add_site_vod("kick", "k1", "Day 5", 60.0);
    let begun = Gate::new();
    app.yt_dlp.holds(&begun);
    keep(&app, first.id).unwrap();
    begun.reached();
    let settings = Settings { video_height: Some(480), ..Settings::default() };
    app.invoke("set_settings", json!({ "settings": settings })).unwrap();
    keep(&app, second.id).unwrap();
    app.invoke("keep_video", json!({ "id": third.id, "height": 720 })).unwrap();
    let mut asked = app.db().wanted_videos().unwrap();
    asked.sort();
    assert_eq!(asked, [(first.id, 1080), (second.id, 480), (third.id, 720)]);
}

/// "Keep video" on a VOD whose video is kept already downloads nothing
/// again: its video stays as it is (videos.rs `begin`: "None if it's gone,
/// or has its video already (so a video recorded is never one a download
/// is still writing)").
#[test]
fn keep_video_on_a_vod_whose_video_is_kept_downloads_nothing_again() {
    let app = TestApp::new();
    let vod = a_youtube_vod(&app);
    keep(&app, vod.id).unwrap();
    over(&app, vod.id);
    eventually("none listed", || downloads(&app).is_empty());
    let file = app.db().media_path(vod.id).unwrap().unwrap();
    let had = std::fs::read(&file).unwrap();
    let heard = progress_of(&app, vod.id).len();
    assert_eq!(keep(&app, vod.id), Ok(Value::Null));
    assert_eq!(downloads(&app), Vec::<i64>::new(), "downloading it again");
    assert_eq!(progress_of(&app, vod.id).len(), heard, "the page told of another download");
    assert_eq!(app.db().media_path(vod.id).unwrap(), Some(file.clone()));
    assert_eq!(std::fs::read(&file).unwrap(), had);
}

/// On a site without its own player, "Keep video" (and Play, which asks for
/// it) isn't refused while transcribing all of the VOD downloads its video:
/// it's told to play once that's in, and then has the video kept; nor while
/// only a stretch's sound downloads, which streams as ever (videos.rs
/// `keep_video`: "Unless transcribing all of it has the file: then it
/// waits for that (`try_turn`), and plays once it's in"). Was
/// `keep_video_is_refused_only_while_transcribing_all_of_it_downloads_the_video`,
/// before 0.7.4's sharing (vods/tests/sharing_the_video.rs has the rest).
#[test]
fn keep_video_while_transcribing_all_of_it_downloads_the_video_waits_for_that() {
    let app = TestApp::new();
    let part = a_rumble_vod(&app, "r2");
    app.db()
        .atomically(|db| {
            // At its stage in one go, so the transcription's queue never sees it waiting.
            let stretch = db.request(part.id, 100.0, Some(130.0))?.id;
            db.set_stretch_status(stretch, Status::Downloading, 0.1, None)
        })
        .unwrap();
    assert_eq!(keep(&app, part.id), Ok(Value::Null), "refused while a stretch's sound alone downloads");
    assert_eq!(progress_of(&app, part.id)[0]["streamed"], true);
    kept(&app, part.id);
    let whole = a_rumble_vod(&app, "r1");
    let begun = Gate::new();
    app.yt_dlp.holds(&begun);
    app.invoke("transcribe_stretch", json!({ "vodId": whole.id, "start": 0.0, "end": null })).unwrap();
    begun.reached();
    assert_eq!(keep(&app, whole.id), Ok(Value::Null));
    let told = progress_of(&app, whole.id);
    assert_eq!((told[0]["progress"].as_f64(), told[0]["streamed"].as_bool()), (Some(0.0), Some(false)), "{told:?}");
    begun.open();
    kept(&app, whole.id);
    assert_eq!(over(&app, whole.id)["error"], Value::Null);
}

/// A VOD from a site without its own player, which says how long it is,
/// comes as a section that plays as it's in, and the page is told so from
/// the start; a VOD from YouTube, Twitch or Kick, or one that doesn't say
/// how long it is, plays only once it's all in (videos.rs `keep_video`: "a
/// site without its own player streams it, if it says how long it is";
/// videos.rs `VideoProgress`: "`streamed`: it comes in as a section of all
/// of it, which plays as far as it's in … else it plays only once it's all
/// in, so the page gives the percent"; CHANGELOG.md, 0.7.2: "Download notes
/// say less." ("the percent shows only for a download that plays once it's
/// all in")).
#[test]
fn a_vod_from_a_site_without_its_own_player_comes_as_a_section_that_plays_as_it_is_in() {
    let app = TestApp::new();
    let streamed = a_rumble_vod(&app, "r1");
    let youtube = a_youtube_vod(&app);
    let unsaid = app.add_site_vod("rumble", "r2", "No length", 0.0);
    let begun = Gate::new();
    app.yt_dlp.holds(&begun);
    for vod in [&streamed, &youtube, &unsaid] {
        keep(&app, vod.id).unwrap();
    }
    assert_eq!(progress_of(&app, streamed.id)[0]["streamed"], true);
    assert_eq!(progress_of(&app, youtube.id)[0]["streamed"], false);
    assert_eq!(progress_of(&app, unsaid.id)[0]["streamed"], false);
}

/// A VOD's video that came as a section is kept as an MP4 of all of it,
/// and the section it came as goes (videos.rs `stream_then_keep`: "copies
/// it, as it is, into an MP4 kept as its video (`clips::remux`)"; "It's the
/// kept video now").
#[test]
fn a_video_that_came_as_a_section_is_kept_as_an_mp4_and_the_section_goes() {
    let app = TestApp::new();
    let vod = a_rumble_vod(&app, "r1");
    keep(&app, vod.id).unwrap();
    assert_eq!(over(&app, vod.id)["error"], Value::Null);
    let file = app.db().media_path(vod.id).unwrap().expect("its video recorded");
    assert_eq!(Path::new(&file), app.paths().source_video(vod.id, "mp4"));
    let media = Media::read(Path::new(&file)).expect("its video");
    assert_eq!(media.container, "mp4");
    assert!(near(media.duration, 60.0), "not all of it: {}", media.duration);
    let section = vodscribe_core::footage::section_stem(vod.id, 0.0, 60.0);
    let footage: Vec<_> = std::fs::read_dir(app.paths().source_footage())
        .map(|d| d.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect())
        .unwrap_or_default();
    assert!(!footage.iter().any(|name| name.starts_with(&section)), "its section stays: {footage:?}");
}

/// Play, or Download video, downloads the video of a VOD a clip has all of
/// too: the clip's file, found as its footage, isn't its video (videos.rs
/// `stream_then_keep`: "or a clip has all of it, so no section comes").
#[test]
fn a_vod_a_clip_has_all_of_still_has_its_video_downloaded() {
    let app = TestApp::new();
    let vod = a_rumble_vod(&app, "r1");
    let clip = app.make_clip(vod.id, "0:00", "1:00");
    assert!(clip.file_path.is_some_and(|file| Path::new(&file).is_file()), "the clip isn't made");
    keep(&app, vod.id).unwrap();
    assert_eq!(over(&app, vod.id)["error"], Value::Null);
    assert!(app.db().vod(vod.id).unwrap().unwrap().media, "its video isn't kept");
    let file = app.db().media_path(vod.id).unwrap().expect("its video recorded");
    assert!(near(Media::read(Path::new(&file)).expect("its video").duration, 60.0));
}

/// A video that came as a section is kept to its end, past the length its
/// site gives in whole seconds (videos.rs `stream_then_keep`: "an MP4 kept as
/// its video"; core fetch.rs, `Wanted::Section`: "what there is past that is
/// downloaded too").
#[test]
fn a_video_longer_than_its_site_says_is_kept_to_its_end() {
    let app = TestApp::new();
    let vod = a_rumble_vod(&app, "r1");
    app.yt_dlp.runs(&vod.info.url, 60.6);
    keep(&app, vod.id).unwrap();
    assert_eq!(over(&app, vod.id)["error"], Value::Null);
    let file = app.db().media_path(vod.id).unwrap().expect("its video recorded");
    let long = Media::read(Path::new(&file)).expect("its video").duration;
    assert!(near(long, 60.6), "{long} s of 60.6");
}

/// A VOD is as long as its video kept, once there is one, however it came,
/// where its site said less (core db.rs, `lengthen`): the page is told, and a
/// mark can go in its last moments.
#[test]
fn a_vod_is_as_long_as_its_video_kept() {
    let app = TestApp::new();
    for vod in [a_rumble_vod(&app, "r1"), a_youtube_vod(&app)] {
        let site = &vod.info.platform;
        app.yt_dlp.runs(&vod.info.url, 60.6);
        keep(&app, vod.id).unwrap();
        assert_eq!(over(&app, vod.id)["error"], Value::Null);
        let told = app.heard("vod").into_iter().rfind(|v| v["id"] == vod.id).expect("the page told of it");
        assert_eq!(told["duration"], 60.6, "{site}: its length");
        app.invoke("add_mark", json!({ "vodId": vod.id, "time": 60.3, "kind": "highlight", "text": null })).unwrap();
    }
}

/// A video that turns out shorter than its site says leaves its VOD as long
/// as it was: marks and clips made by that length stay in it (core db.rs,
/// `lengthen`: "Never shorter").
#[test]
fn a_video_shorter_than_its_site_says_leaves_the_vods_length() {
    let app = TestApp::new();
    let vod = a_rumble_vod(&app, "r1");
    app.yt_dlp.runs(&vod.info.url, 59.5);
    keep(&app, vod.id).unwrap();
    assert_eq!(over(&app, vod.id)["error"], Value::Null);
    assert_eq!(app.db().vod(vod.id).unwrap().unwrap().info.duration, Some(60.0));
}

/// A power cut just after leaves the VOD that MP4, whole: the section goes
/// only once the video and its record are on the disk (videos.rs
/// `stream_then_keep`: "Till then the section is all there is to go back to").
#[test]
fn a_video_kept_from_its_section_is_there_after_a_power_cut() {
    let app = TestApp::new();
    let vod = a_rumble_vod(&app, "r1");
    let height = Settings::load(&app.paths().settings()).video_height();
    let made = app.paths().source_video_part(vod.id, height, "mp4");
    let cut = PowerCut::coming(&app.paths());
    keep(&app, vod.id).unwrap();
    assert_eq!(over(&app, vod.id)["error"], Value::Null);
    let folder = app.kill();
    cut.reaches_renamed(&made, &folder.paths().source_video(vod.id, "mp4"));
    cut.strikes();
    let next = TestApp::on(folder);
    let file = next.db().media_path(vod.id).unwrap().expect("its video, whose section is gone");
    assert!(Media::read(Path::new(&file)).is_some(), "its video isn't whole");
}

/// Delete fetched video, pressed as a video that came as a section is copied
/// into its kept file, leaves that section to it (videos.rs
/// `stream_then_keep`: "The section stays till it's kept as the VOD's
/// video").
#[test]
fn delete_fetched_video_leaves_the_section_a_video_is_being_kept_from() {
    let app = TestApp::new();
    let vod = a_rumble_vod(&app, "r1");
    let copying = Gate::new();
    app.ffmpeg.holds_at(0.5, &copying);
    keep(&app, vod.id).unwrap();
    copying.reached();
    app.invoke("clear_footage", json!({})).unwrap();
    let left = vodscribe_core::footage::sections(&app.paths().source_footage(), vod.id).len();
    copying.open();
    assert_eq!(over(&app, vod.id)["error"], Value::Null);
    assert_eq!(left, 1, "the section went as it was read");
    kept(&app, vod.id);
}

/// A VOD of sound alone from a site without its own player (a podcast) is
/// kept as an M4A, which says so (videos.rs `stream_then_keep`: "an M4A for
/// sound alone"; `Vod::audio_only`). A clip cut of it while it comes in, from
/// the Matroska section it comes as, is sound alone too (clips.rs
/// `sound_alone`).
#[test]
fn a_vod_of_sound_alone_is_kept_as_sound_and_its_clips_are_sound() {
    let app = TestApp::new();
    let vod = a_rumble_vod(&app, "r1");
    let mut details = yt_dlp::details("rumble", "r1", &vod.info.url, "A talk", 60.0);
    details["vcodec"] = "none".into();
    app.yt_dlp.serves(details);
    let sound_from = |id: i64| {
        let clip = app.made(id);
        assert_eq!((clip.status, clip.error.as_deref()), (ClipStatus::Ready, None));
        let file = clip.file_path.unwrap();
        assert!(file.ends_with(".m4a"), "{file}");
        assert!(Media::read(Path::new(&file)).unwrap().video.is_none());
    };
    // Its own section, as nothing of it is here yet.
    sound_from(app.add_clip(vod.id, "0:10", "0:20").unwrap().id);
    keep(&app, vod.id).unwrap();
    assert_eq!(over(&app, vod.id)["error"], Value::Null);
    let file = app.db().media_path(vod.id).unwrap().expect("its sound recorded");
    assert_eq!(Path::new(&file), app.paths().source_video(vod.id, "m4a"));
    assert!(app.db().vod(vod.id).unwrap().unwrap().audio_only);
    sound_from(app.add_clip(vod.id, "0:30", "0:40").unwrap().id);
}

/// A video that arrives in a format this computer doesn't play isn't kept,
/// and the page is told why (videos.rs `download`: "Sites only claim their
/// codecs: kept only if what arrived plays here"; CHANGELOG.md, 0.3.0:
/// "VODs from other sites" ("in a format your computer plays")). This
/// computer plays VP9 and Opus alone (setup.rs `set_playable`); the site
/// sends H.264 and AAC.
#[test]
fn a_video_in_a_format_this_computer_does_not_play_is_not_kept_and_says_why() {
    let app = TestApp::new();
    let vod = a_youtube_vod(&app);
    let playable = json!({ "video": [["vp9", "opus"]], "audio": ["opus"] });
    app.invoke("set_playable", json!({ "playable": playable })).unwrap();
    keep(&app, vod.id).unwrap();
    let ended = over(&app, vod.id);
    let error = ended["error"].as_str().expect("no error told");
    assert!(error.contains("doesn't play here") && error.contains("h264"), "{error}");
    assert!(!app.db().vod(vod.id).unwrap().unwrap().media);
    assert!(!has_files(&app, vod.id), "its download left behind");
}

/// A site without its own player whose video comes, as a section of all of
/// it, in a format this computer doesn't play: the page is told so once it's
/// in, and it isn't downloaded whole after, to come in the same one (videos.rs
/// `download`: "Whole, it would come in the same format again"). Nothing of it
/// is kept: the next tidying takes its section, however new it is.
#[test]
fn a_sites_video_in_a_format_this_computer_does_not_play_is_downloaded_once() {
    let app = TestApp::new();
    let vod = a_rumble_vod(&app, "r1");
    let playable = json!({ "video": [["vp9", "opus"]], "audio": ["opus"] });
    app.invoke("set_playable", json!({ "playable": playable })).unwrap();
    keep(&app, vod.id).unwrap();
    let ended = over(&app, vod.id);
    let error = ended["error"].as_str().expect("no error told");
    assert!(error.contains("doesn't play here (h264"), "{error}");
    let told = progress_of(&app, vod.id);
    let whole = |p: &&Value| p["progress"].is_number() && p["streamed"] == false;
    assert_eq!(told.iter().find(whole), None, "downloaded again, whole");
    assert!(!app.db().vod(vod.id).unwrap().unwrap().media);
    assert!(!has_files(&app, vod.id), "its download left behind");
    let hour = std::time::Duration::from_secs(3600);
    let gone = vodscribe_core::footage::tidy(&app.paths().source_footage(), hour, u64::MAX, |_| false);
    assert_eq!(gone.len(), 1, "its section stays");
}

/// Play on such a VOD while an edit's footage of all of it downloads leaves
/// that footage to the edit, and has the video downloaded whole, in a format
/// chosen to play here (videos.rs `stream_then_keep`: "Downloaded for an edit
/// or a clip, whose formats aren't chosen to play here: whole, it may come in
/// another").
#[test]
fn a_section_an_edit_downloaded_stays_its_own_though_it_does_not_play_here() {
    let app = TestApp::new();
    app.with_screen();
    let vod = a_rumble_vod(&app, "r1");
    let playable = json!({ "video": [["vp9", "opus"]], "audio": ["opus"] });
    app.invoke("set_playable", json!({ "playable": playable })).unwrap();
    let begun = Gate::new();
    app.yt_dlp.holds(&begun);
    let edit = app.edit_of(&[(vod.id, 0.0, 60.0)]);
    app.invoke("player_open_edit", json!({ "id": edit, "at": 0.0, "play": false })).unwrap();
    begun.reached();
    keep(&app, vod.id).unwrap();
    eventually("its download begun", || app.state().videos.0.snapshot().0.is_some());
    begun.open();
    assert!(over(&app, vod.id)["error"].is_string(), "no error told");
    let told = progress_of(&app, vod.id);
    assert!(told.iter().any(|p| p["progress"].is_number() && p["streamed"] == false), "not tried whole: {told:?}");
    let sections = vodscribe_core::footage::sections(&app.paths().source_footage(), vod.id);
    assert_eq!(sections.len(), 1, "the edit's footage went");
}

/// A download the site refuses keeps nothing, and the page is told why
/// (videos.rs `VideoProgress`: "`error` is set if it failed").
#[test]
fn a_video_download_the_site_refuses_keeps_nothing_and_says_why() {
    let app = TestApp::new();
    let vod = a_youtube_vod(&app);
    app.yt_dlp.refuses(&vod.info.url);
    keep(&app, vod.id).unwrap();
    let ended = over(&app, vod.id);
    let error = ended["error"].as_str().expect("no error told");
    assert!(error.contains("The site refused the download."), "{error}");
    assert!(!app.db().vod(vod.id).unwrap().unwrap().media);
    assert_eq!(app.db().media_path(vod.id).unwrap(), None);
    eventually("none listed", || downloads(&app).is_empty());
}

/// A video download that failed while another waited behind it is no
/// longer asked for: the next start doesn't try it again unasked (core
/// db.rs `MIGRATE_V45`: "set when it's asked for, cleared when it's done,
/// stopped or failed"). The site refuses the first, held as it's looked up
/// so the next is asked for meanwhile. tests/start.rs
/// `a_video_download_that_failed_is_not_started_again_at_the_next_start`
/// states it for one alone.
#[test]
fn a_video_download_that_failed_while_another_waited_is_no_longer_asked_for() {
    let app = TestApp::new();
    let first = a_youtube_vod(&app);
    let next = app.add_site_vod("twitch", "2901646294", "Day 4", 60.0);
    app.yt_dlp.refuses(&first.info.url);
    let looking = Gate::new();
    app.yt_dlp.holds_details(&looking);
    keep(&app, first.id).unwrap();
    looking.reached();
    keep(&app, next.id).unwrap();
    looking.open();
    assert!(over(&app, first.id)["error"].is_string(), "the first didn't fail");
    kept(&app, next.id);
    assert_eq!(app.db().wanted_videos().unwrap(), [], "asked for though it failed");
    let app = TestApp::on(app.quit());
    assert_eq!(downloads(&app), Vec::<i64>::new(), "tried again, unasked");
}

// The queue.

/// Videos download one at a time, in the order asked: the next waits,
/// writing nothing, till the one under way is in (videos.rs, its module
/// doc: "One download at a time, in a queue of its own"). The first is
/// held once begun.
#[test]
fn videos_download_one_at_a_time_in_the_order_asked() {
    let app = TestApp::new();
    let first = a_youtube_vod(&app);
    let next = app.add_site_vod("twitch", "2901646294", "Day 4", 60.0);
    let begun = Gate::new();
    app.yt_dlp.holds(&begun);
    keep(&app, first.id).unwrap();
    begun.reached();
    keep(&app, next.id).unwrap();
    assert!(!parts(&app, first.id).is_empty(), "the first isn't under way");
    assert!(parts(&app, next.id).is_empty(), "the next began beside the first");
    begun.open();
    kept(&app, first.id);
    kept(&app, next.id);
}

/// The page is told which VODs' videos are downloading or waiting to, the
/// one under way first, then those waiting in their order; none once
/// they're in (videos.rs `video_downloads`: "The VODs whose video is
/// downloading or waiting to (the interface asks at start)"; videos.rs
/// `Videos::listed`: "the running one first").
#[test]
fn video_downloads_lists_the_one_under_way_then_those_waiting() {
    let app = TestApp::new();
    let first = a_youtube_vod(&app);
    let second = app.add_site_vod("twitch", "2901646294", "Day 4", 60.0);
    let third = app.add_site_vod("kick", "k1", "Day 5", 60.0);
    let begun = Gate::new();
    app.yt_dlp.holds(&begun);
    keep(&app, first.id).unwrap();
    begun.reached();
    keep(&app, third.id).unwrap();
    keep(&app, second.id).unwrap();
    assert_eq!(downloads(&app), [first.id, third.id, second.id]);
    begun.open();
    for vod in [&first, &second, &third] {
        kept(&app, vod.id);
    }
    eventually("none listed", || downloads(&app).is_empty());
}

/// A video downloading doesn't hold up a transcription: its queue is its
/// own (videos.rs, its module doc: "in a queue of its own, beside
/// transcription's"). The download is held once begun while a file on this
/// computer is transcribed.
#[test]
fn a_video_downloading_does_not_hold_up_a_transcription() {
    let app = TestApp::new();
    app.worker().hears(said(10.0, "The Eagle has landed"));
    let vod = a_youtube_vod(&app);
    let file = app.add_video_file("Day 3.mp4", 60.0);
    let begun = Gate::new();
    app.yt_dlp.holds(&begun);
    keep(&app, vod.id).unwrap();
    begun.reached();
    app.invoke("transcribe_stretch", json!({ "vodId": file.id, "start": 0.0, "end": null })).unwrap();
    eventually("the file transcribed", || !app.db().segments(file.id).unwrap().is_empty());
    assert_eq!(downloads(&app), [vod.id], "the download isn't still under way");
}

// Stop.

/// Stopping a video download under way discards what it had, the VOD
/// keeps no video and the page hears it's over, with no error (videos.rs
/// `stop_video`: "Stops VOD `id`'s video download, discarding what's
/// downloaded so far"; CHANGELOG.md, 0.3.0 Fixes: "Stopping or removing a
/// download could leave partial files behind."). Held halfway in.
#[test]
fn stopping_a_video_download_discards_what_it_had() {
    let app = TestApp::new();
    let vod = a_youtube_vod(&app);
    let halfway = Gate::new();
    app.yt_dlp.holds_at(0.5, &halfway);
    keep(&app, vod.id).unwrap();
    halfway.reached();
    assert!(!parts(&app, vod.id).is_empty(), "half of it written");
    assert_eq!(app.invoke("stop_video", json!({ "id": vod.id })), Ok(Value::Null));
    assert_eq!(over(&app, vod.id)["error"], Value::Null);
    eventually("what it had discarded", || !has_files(&app, vod.id));
    assert!(!app.db().vod(vod.id).unwrap().unwrap().media);
    eventually("none listed", || downloads(&app).is_empty());
    assert_eq!(app.db().wanted_videos().unwrap(), [], "still asked for");
}

/// Stopping a video download that waits its turn takes it out of the
/// queue: the page hears it's over, and it never downloads, while the one
/// under way goes on (videos.rs `stop_video`: "or takes it out of the
/// queue"). The one under way is held once begun.
#[test]
fn stopping_a_video_download_waiting_its_turn_takes_it_out_of_the_queue() {
    let app = TestApp::new();
    let first = a_youtube_vod(&app);
    let next = app.add_site_vod("twitch", "2901646294", "Day 4", 60.0);
    let begun = Gate::new();
    app.yt_dlp.holds(&begun);
    keep(&app, first.id).unwrap();
    begun.reached();
    keep(&app, next.id).unwrap();
    app.invoke("stop_video", json!({ "id": next.id })).unwrap();
    assert_eq!(over(&app, next.id)["error"], Value::Null);
    assert_eq!(downloads(&app), [first.id]);
    begun.open();
    kept(&app, first.id);
    eventually("none listed", || downloads(&app).is_empty());
    assert!(!app.db().vod(next.id).unwrap().unwrap().media, "downloaded though stopped");
    assert!(!has_files(&app, next.id), "downloaded though stopped");
}

/// A video download stopped while it waits its turn takes its VOD's files
/// that no kept video records with it (a video Delete all videos left of a
/// VOD queued again meanwhile, or a download's parts a quit left), rather
/// than leave them untracked (videos.rs `stop`: "Waiting, it has nothing of
/// its own yet, but the VOD's files may be a video forgotten while it was
/// queued … or a download's parts a quit left: without a video kept,
/// they'd stay untracked"). Moved up from videos.rs's
/// `a_download_stopped_while_waiting_takes_its_vods_untracked_files`. The
/// one under way is held once begun.
#[test]
fn a_download_stopped_while_waiting_takes_its_vods_untracked_files() {
    let app = TestApp::new();
    let first = a_youtube_vod(&app);
    let next = app.add_site_vod("twitch", "2901646294", "Day 4", 60.0);
    let left = app.paths().source_video(next.id, "mp4");
    std::fs::create_dir_all(app.paths().media()).unwrap();
    std::fs::write(&left, b"video").unwrap();
    for path in [Some(&*left.to_string_lossy()), None] {
        app.db().set_media_path(next.id, path).unwrap();
    }
    let begun = Gate::new();
    app.yt_dlp.holds(&begun);
    keep(&app, first.id).unwrap();
    begun.reached();
    keep(&app, next.id).unwrap();
    app.invoke("stop_video", json!({ "id": next.id })).unwrap();
    assert!(!left.exists(), "left untracked");
}

// A kept video that's no longer there.

/// A kept video deleted in its folder: opened, the VOD is told without it, so
/// it plays on its site, and Download video downloads it again (videos.rs
/// `look_for_kept`).
#[test]
fn a_vod_whose_kept_video_was_deleted_in_its_folder_can_be_downloaded_again() {
    let app = TestApp::new();
    let vod = a_youtube_vod(&app);
    keep(&app, vod.id).unwrap();
    over(&app, vod.id);
    let media = |app: &TestApp| app.invoke("list_vods", json!({})).unwrap()[0]["media"].clone();
    let file = app.db().media_path(vod.id).unwrap().expect("its video recorded");
    std::fs::remove_file(&file).unwrap();
    app.invoke("player_open", json!({ "id": vod.id, "at": 0.0, "play": false })).unwrap_err();
    let last = app.heard("vod").into_iter().rfind(|v| v["id"] == vod.id).expect("the page wasn't told");
    assert_eq!((&last["media"], media(&app)), (&json!(false), json!(false)), "still said to be kept");
    keep(&app, vod.id).unwrap();
    eventually("its video downloaded again", || Path::new(&file).is_file());
    eventually("listed as kept", || media(&app) == json!(true));
}

/// One whose disk was only away is the VOD's again once that's back, with
/// nothing downloaded (videos.rs `look_for_kept`: "The library isn't: the disk
/// may be back"). Played in the web view, it's looked for too (`media_url`).
#[test]
fn a_kept_video_that_was_away_is_the_vods_again_once_back() {
    let app = TestApp::new();
    let vod = a_youtube_vod(&app);
    keep(&app, vod.id).unwrap();
    over(&app, vod.id);
    let media = |app: &TestApp| app.invoke("list_vods", json!({})).unwrap()[0]["media"].clone();
    let (folder, away) = (app.paths().media(), app.paths().media().with_extension("away"));
    std::fs::rename(&folder, &away).unwrap();
    app.invoke("media_url", json!({ "id": vod.id })).unwrap_err();
    assert_eq!(media(&app), json!(false));
    std::fs::rename(&away, &folder).unwrap();
    assert_eq!(media(&app), json!(true));
}

/// One asked for again is the VOD's all the same till another is in: that
/// download refused or stopped, and its disk back, the VOD has it as before,
/// and nothing of the download is left (videos.rs `lacks_video`: "The library
/// has that one till the new one is in"). Back as the download is stopped, it
/// isn't deleted with what that had.
#[test]
fn a_missing_video_asked_for_again_is_the_vods_till_another_is_in() {
    for ends in ["refused", "stopped", "stopped with it back"] {
        let app = TestApp::new();
        let vod = a_youtube_vod(&app);
        keep(&app, vod.id).unwrap();
        over(&app, vod.id);
        let media = || app.invoke("list_vods", json!({})).unwrap()[0]["media"].clone();
        let file = app.paths().source_video(vod.id, "mp4");
        let away = app.paths().media().with_file_name("away.mp4");
        std::fs::rename(&file, &away).unwrap();
        let begun = Gate::new();
        if ends == "refused" {
            app.yt_dlp.refuses(&vod.info.url);
            keep(&app, vod.id).unwrap();
        } else {
            app.yt_dlp.holds(&begun);
            keep(&app, vod.id).unwrap();
            begun.reached();
            assert_eq!(media(), json!(false), "{ends}: said to be kept as it downloads");
            if ends == "stopped with it back" {
                std::fs::rename(&away, &file).unwrap();
            }
            app.invoke("stop_video", json!({ "id": vod.id })).unwrap();
        }
        let overs = || progress_of(&app, vod.id).iter().filter(|p| p["progress"].is_null()).count();
        eventually("the second download over", || overs() == 2);
        if !file.exists() {
            std::fs::rename(&away, &file).expect(ends);
        }
        assert_eq!(media(), json!(true), "{ends}: no longer the VOD's");
        assert_eq!(parts(&app, vod.id), Vec::<std::path::PathBuf>::new(), "{ends}: left behind");
        let heard = progress_of(&app, vod.id).len();
        keep(&app, vod.id).unwrap();
        assert_eq!(progress_of(&app, vod.id).len(), heard, "{ends}: downloaded though it's here");
    }
}

// Delete all videos.

/// Settings › Delete all videos deletes every kept video, keeping the
/// transcripts, and the page hears each VOD no longer has its video
/// (videos.rs `delete_all_videos`: "Deletes every downloaded video, keeping
/// the transcripts: they then play on their sites"; "Returns how many are
/// left").
#[test]
fn delete_all_videos_deletes_every_kept_video_keeping_the_transcripts() {
    let app = TestApp::new();
    let vods = [a_youtube_vod(&app), a_rumble_vod(&app, "r1")];
    let mut files = Vec::new();
    for vod in &vods {
        keep(&app, vod.id).unwrap();
        kept(&app, vod.id);
        files.push(app.db().media_path(vod.id).unwrap().unwrap());
        app.says(vod.id, 12.0, "The Eagle has landed");
    }
    assert_eq!(
        app.invoke("delete_all_videos", json!({})),
        Ok(json!({ "stopping": 0, "coming": 0, "unkept": 0 })),
        "a video kept"
    );
    for (vod, file) in vods.iter().zip(&files) {
        assert!(!Path::new(file).exists(), "its video is still there");
        assert!(!app.db().vod(vod.id).unwrap().unwrap().media, "it says its video is kept");
        let last = app.heard("vod").into_iter().rfind(|v| v["id"] == vod.id).expect("the page wasn't told");
        assert_eq!(last["media"], false, "{last}");
        let lines = app.invoke("transcript", json!({ "vodId": vod.id })).unwrap();
        assert_eq!(lines[0]["text"], "The Eagle has landed");
    }
}

/// A library that refuses a change partway through Delete all videos ends it
/// there, and says why; the files of those it has let go of go all the same
/// (videos.rs `delete_all_videos`: "nothing says they're there").
#[test]
fn delete_all_videos_ended_partway_leaves_no_file_of_those_done() {
    let app = TestApp::new();
    let vods = [a_youtube_vod(&app), a_rumble_vod(&app, "r1")];
    for vod in &vods {
        keep(&app, vod.id).unwrap();
        kept(&app, vod.id);
    }
    let files = vods.each_ref().map(|vod| PathBuf::from(app.db().media_path(vod.id).unwrap().unwrap()));
    // The one it comes to second.
    let second = app.db().vods().unwrap()[1].id;
    let full = library::refuses(&app.paths().db(), &format!("UPDATE OF video_ext ON vods WHEN old.id = {second}"));
    let refused = app.invoke("delete_all_videos", json!({})).unwrap_err();
    assert!(refused.as_str().unwrap().contains("disk is full"), "{refused}");
    for (vod, file) in vods.iter().zip(&files) {
        let media = app.db().vod(vod.id).unwrap().unwrap().media;
        assert_eq!((media, file.is_file()), (vod.id == second, vod.id == second), "VOD {}", vod.id);
    }
    full.takes();
    app.invoke("delete_all_videos", json!({})).unwrap();
    assert!(!files.iter().any(|file| file.is_file()));
}

/// Delete video, and Delete all videos, delete one that can't be deleted at
/// once a moment later, not only at the next start: on Windows one open in
/// the player can't be, till the page, told, closes it (vods.rs
/// `delete_left`). A folder it can't write to holds the file here, as Windows
/// holds one open.
#[cfg(unix)]
#[test]
fn a_deleted_video_that_was_open_goes_a_moment_later() {
    use std::os::unix::fs::PermissionsExt;
    for ask in ["delete_video", "delete_all_videos"] {
        let app = TestApp::new();
        let vod = a_youtube_vod(&app);
        keep(&app, vod.id).unwrap();
        over(&app, vod.id);
        let file = app.db().media_path(vod.id).unwrap().expect("its video recorded");
        let media = app.paths().media();
        let mode = |m| std::fs::set_permissions(&media, std::fs::Permissions::from_mode(m)).unwrap();
        mode(0o555);
        let answer = app.invoke(ask, json!({ "id": vod.id }));
        mode(0o755);
        answer.unwrap();
        eventually(&format!("deleted after {ask}"), || !Path::new(&file).exists());
    }
}

/// Delete all videos keeps what edits use of each as footage; a video it
/// can't be kept from (a full disk) stays, counted, and the others go
/// (videos.rs `delete_all_videos`: "What edits use of each is kept first").
#[test]
fn delete_all_videos_keeps_what_edits_use_and_a_video_it_cant_be_kept_from() {
    let app = TestApp::new();
    let vods = [a_youtube_vod(&app), app.add_site_vod("twitch", "2901646294", "Day 4", 60.0)];
    app.edit_of(&[(vods[0].id, 40.0, 50.0)]);
    for vod in &vods {
        keep(&app, vod.id).unwrap();
        kept(&app, vod.id);
        app.yt_dlp.refuses(&vod.info.url);
    }
    let has_video = |app: &TestApp| vods.each_ref().map(|vod| app.db().vod(vod.id).unwrap().unwrap().media);
    app.ffmpeg.fails_at(0.5, "No space left on device");
    assert_eq!(app.invoke("delete_all_videos", json!({})), Ok(json!({ "stopping": 0, "coming": 0, "unkept": 1 })));
    assert_eq!(has_video(&app), [true, false]);
    app.ffmpeg.works();
    assert_eq!(app.invoke("delete_all_videos", json!({})), Ok(json!({ "stopping": 0, "coming": 0, "unkept": 0 })));
    assert_eq!(has_video(&app), [false, false]);
    let footage = crate::footage::find(app.handle(), &app.db(), vods[0].id, 40.0, 50.0);
    assert!(footage.is_some(), "what the edit uses is gone");
}

/// With the kept videos' disk away, Delete video asks about what edits use
/// of one, and Delete all leaves it, as it may be back (footage.rs
/// `keep_used`: "An error if some of it can't be kept, as with the video on a
/// disk that's away"); back, it goes, and what the edit uses stays. The disk
/// is one the folder is on, or one mounted on the folder, which stays empty.
#[test]
fn a_video_on_a_disk_thats_away_isnt_forgotten_with_what_edits_use_of_it() {
    for mounted in [false, true] {
        let app = TestApp::new();
        let vod = a_youtube_vod(&app);
        app.edit_of(&[(vod.id, 40.0, 50.0)]);
        keep(&app, vod.id).unwrap();
        kept(&app, vod.id);
        app.yt_dlp.refuses(&vod.info.url);
        let folder = app.paths().media();
        let away = folder.with_extension("away");
        std::fs::rename(&folder, &away).unwrap();
        if mounted {
            std::fs::create_dir(&folder).unwrap();
        }
        let why = json!("Its video isn't there. Its disk may not be connected.");
        assert_eq!(app.invoke("delete_video", json!({ "id": vod.id })), Ok(why), "mounted: {mounted}");
        let left = json!({ "stopping": 0, "coming": 0, "unkept": 1 });
        assert_eq!(app.invoke("delete_all_videos", json!({})), Ok(left), "mounted: {mounted}");
        if mounted {
            std::fs::remove_dir(&folder).unwrap();
        }
        std::fs::rename(&away, &folder).unwrap();
        let file = app.db().media_path(vod.id).unwrap();
        assert!(file.is_some_and(|file| Path::new(&file).is_file()), "its video is lost, mounted: {mounted}");
        assert_eq!(app.invoke("delete_video", json!({ "id": vod.id })), Ok(Value::Null));
        assert_eq!(app.db().media_path(vod.id).unwrap(), None);
        let footage = crate::footage::find(app.handle(), &app.db(), vod.id, 40.0, 50.0);
        assert!(footage.is_some(), "what the edit uses is gone, mounted: {mounted}");
    }
}

/// A video deleted outside the app, others beside it still there, has
/// nothing left to keep: Delete video only forgets it.
#[test]
fn a_video_deleted_by_hand_is_forgotten_without_asking() {
    let app = TestApp::new();
    let vod = a_youtube_vod(&app);
    app.edit_of(&[(vod.id, 40.0, 50.0)]);
    keep(&app, vod.id).unwrap();
    kept(&app, vod.id);
    let file = std::path::PathBuf::from(app.db().media_path(vod.id).unwrap().unwrap());
    std::fs::write(file.with_file_name("99.mp4"), b"another").unwrap();
    std::fs::remove_file(&file).unwrap();
    assert_eq!(app.invoke("delete_video", json!({ "id": vod.id })), Ok(Value::Null));
    assert_eq!(app.db().media_path(vod.id).unwrap(), None);
}

/// Delete all videos stops the download under way and empties the queue,
/// deleting what each had; the page hears each is over, and neither is kept
/// (videos.rs `delete_all_videos`: "Downloads under way stop"; videos.rs
/// `Videos::stop_all`: "Stops every download and empties the queue
/// (deleting what each had)"). The one under way is held halfway in.
#[test]
fn delete_all_videos_stops_the_downloads_under_way_and_those_waiting() {
    let app = TestApp::new();
    let first = a_youtube_vod(&app);
    let next = app.add_site_vod("twitch", "2901646294", "Day 4", 60.0);
    let halfway = Gate::new();
    app.yt_dlp.holds_at(0.5, &halfway);
    keep(&app, first.id).unwrap();
    halfway.reached();
    keep(&app, next.id).unwrap();
    assert_eq!(app.invoke("delete_all_videos", json!({})), Ok(json!({ "stopping": 0, "coming": 0, "unkept": 0 })));
    for vod in [&first, &next] {
        assert_eq!(over(&app, vod.id)["error"], Value::Null);
    }
    eventually("none listed", || downloads(&app).is_empty());
    eventually("what it had deleted", || !has_files(&app, first.id));
    for vod in [&first, &next] {
        assert!(!app.db().vod(vod.id).unwrap().unwrap().media, "VOD {} kept", vod.id);
        assert!(!has_files(&app, vod.id), "VOD {} has files", vod.id);
    }
}

/// Delete all videos deletes the parts a download left that no one asks
/// for any more, with no kept video to record them (videos.rs
/// `delete_all_videos`: "Those of VODs without a kept video go too (a
/// download paused by quitting leaves its parts)").
#[test]
fn delete_all_videos_deletes_the_parts_a_download_left() {
    let app = TestApp::new();
    let vod = a_youtube_vod(&app);
    let part = std::path::PathBuf::from(format!("{}.part", app.paths().source_video(vod.id, "mp4").display()));
    std::fs::create_dir_all(app.paths().media()).unwrap();
    std::fs::write(&part, b"half").unwrap();
    assert_eq!(app.invoke("delete_all_videos", json!({})), Ok(json!({ "stopping": 0, "coming": 0, "unkept": 0 })));
    assert!(!part.exists(), "its parts stay");
}

/// Delete all videos leaves a transcription that doesn't read a kept
/// video to go on (videos.rs `delete_all_videos`: "Downloads under way
/// stop, and so does transcribing from a video"). A site's VOD with no
/// video kept, ten minutes long, is transcribed from its sound, held after
/// its first minute.
#[test]
fn delete_all_videos_leaves_a_transcription_not_reading_a_video_to_go_on() {
    let app = TestApp::new();
    app.worker().hears([said(10.0, "The Eagle has landed"), said(200.0, "Later on")].concat());
    let vod = app.add_site_vod("youtube", "noa29qsTc4g", "A talk", 600.0);
    let gate = Gate::new();
    app.worker().holds(&gate);
    app.invoke("transcribe_stretch", json!({ "vodId": vod.id, "start": 0.0, "end": null })).unwrap();
    gate.reached();
    assert_eq!(app.invoke("delete_all_videos", json!({})), Ok(json!({ "stopping": 0, "coming": 0, "unkept": 0 })));
    assert!(!app.db().requests(vod.id).unwrap().is_empty(), "its transcription was canceled");
    gate.open();
    eventually("its transcription over", || app.db().requests(vod.id).unwrap().is_empty());
    let lines: Vec<String> = app.db().segments(vod.id).unwrap().into_iter().map(|line| line.text).collect();
    assert_eq!(lines, ["The Eagle has landed", "Later on"], "not transcribed on past its first minute");
}

/// `command` (keep_video, stop_video, delete_video, delete_all_videos) asked
/// for VOD `id` on a thread of its own, as the page awaits it while it goes
/// on: its answer, once it's done. The app's end waits for it.
fn asking(app: &TestApp, command: &'static str, id: i64) -> mpsc::Receiver<CmdResult<()>> {
    let handle = app.handle().clone();
    let (answer, answered) = mpsc::channel();
    let thread = std::thread::spawn(move || {
        let state = handle.state::<AppState>();
        let done = tauri::async_runtime::block_on(async {
            match command {
                "keep_video" => keep_video(handle.clone(), state, id, None).await,
                "stop_video" => stop_video(handle.clone(), state, id).await,
                "delete_video" => crate::vods::delete_video(handle.clone(), state, id, None).await.map(|_| ()),
                "delete_all_videos" => delete_all_videos(handle.clone(), state).await.map(|_| ()),
                other => panic!("not one of these: {other}"),
            }
        });
        let _ = answer.send(done);
    });
    crate::testkit::started(app.handle(), thread);
    answered
}

/// Transcribe pressed for all of VOD `id`, as the page asks.
fn transcribe_all(app: &TestApp, id: i64) {
    app.invoke("transcribe_stretch", json!({ "vodId": id, "start": 0.0, "end": null })).unwrap();
}

/// How far the page was last told VOD `id`'s video download is: null once
/// it's over.
fn last_told(app: &TestApp, id: i64) -> Value {
    progress_of(app, id).pop().expect("heard of its video")["progress"].clone()
}

/// A VOD from a site without its own player, all of it being transcribed:
/// its download, of the kept video's file, held at its first quarter till
/// `gate` opens.
fn downloading_to_transcribe(app: &TestApp, gate: &Gate) -> Vod {
    let vod = a_rumble_vod(app, "r");
    app.yt_dlp.holds(gate);
    transcribe_all(app, vod.id);
    gate.reached();
    vod
}

/// Play of a VOD whose transcription downloads the same file, stopped just
/// as it's passed over to wait for that: the page, told it's over, isn't
/// told it waits after that, which would show it downloading till it's
/// stopped again (videos.rs `waiting_progress`: "stopped meanwhile
/// (`unpass`), it's told nothing").
#[test]
fn a_play_stopped_as_it_starts_to_wait_is_not_shown_downloading() {
    let app = TestApp::new();
    let (downloading, passed, waits) = (Gate::new(), Gate::new(), Gate::new());
    let vod = downloading_to_transcribe(&app, &downloading);
    app.holds_video_passed(&passed);
    app.holds_video_waits(&waits);
    app.invoke("keep_video", json!({ "id": vod.id })).unwrap();
    passed.reached();
    app.invoke("stop_video", json!({ "id": vod.id })).unwrap();
    assert_eq!(last_told(&app, vod.id), Value::Null, "told it's over");
    passed.open();
    waits.reached();
    assert_eq!(last_told(&app, vod.id), Value::Null, "shown downloading after it was stopped");
    // Nor by how far the transcription's download is, looked at as it was
    // stopped (worker.rs `download`).
    waiting_progress(app.handle(), vod.id, 0.5);
    assert_eq!(last_told(&app, vod.id), Value::Null, "shown how far it is after it was stopped");
}

/// A video asked for and stopped at once: the page is told it's asked for
/// first, then that it's over (videos.rs `keep_video`: "how either ends is
/// told after this"). Asked of a VOD whose transcription downloads the same
/// file, so nothing but the two commands takes the library meanwhile.
#[test]
fn a_video_stopped_as_it_is_asked_for_is_not_shown_downloading() {
    let app = TestApp::new();
    let (downloading, asked) = (Gate::new(), Gate::new());
    let vod = downloading_to_transcribe(&app, &downloading);
    app.holds_video_asked(&asked);
    let keeping = asking(&app, "keep_video", vod.id);
    asked.reached();
    // The library held till the page is told: the stop comes after.
    let held = app.state().db.try_lock().is_err();
    let stopping = asking(&app, "stop_video", vod.id);
    if !held {
        assert_eq!(stopping.recv_timeout(WAIT).unwrap(), Ok(()));
        asked.open();
    } else {
        asked.open();
        assert_eq!(stopping.recv_timeout(WAIT).unwrap(), Ok(()));
    }
    assert_eq!(keeping.recv_timeout(WAIT).unwrap(), Ok(()));
    assert_eq!(last_told(&app, vod.id), Value::Null, "shown downloading after it was stopped");
}

/// A video asked for again just as its download is stopped (Stop, or Delete
/// all videos) downloads: the ask finds the download still running, and
/// waits till it's stopped, or finds it stopped, and is a new one (videos.rs
/// `stop`: "one asked for after finds the download stopped, and is a new
/// one"). The page goes on showing it, the stopped one's end told or not
/// (`Videos::run`: "a new download, which this one's end mustn't show as
/// over").
#[test]
fn a_video_asked_for_again_as_its_download_is_stopped_downloads() {
    for command in ["stop_video", "delete_all_videos"] {
        let app = TestApp::new();
        let vod = a_youtube_vod(&app);
        let (downloading, stops) = (Gate::new(), Gate::new());
        app.yt_dlp.holds(&downloading);
        keep(&app, vod.id).unwrap();
        downloading.reached();
        app.holds_video_stops(&stops);
        let stopping = asking(&app, command, vod.id);
        stops.reached();
        // The library held till it's stopped: the ask comes after.
        let held = app.state().db.try_lock().is_err();
        let again = asking(&app, "keep_video", vod.id);
        if !held {
            assert_eq!(again.recv_timeout(WAIT).unwrap(), Ok(()), "{command}");
        }
        // Its download held till the command is done: once kept, Delete all
        // would delete it with the others.
        let done = Gate::new();
        app.yt_dlp.holds(&done);
        stops.open();
        assert_eq!(stopping.recv_timeout(WAIT).unwrap(), Ok(()), "{command}");
        if held {
            assert_eq!(again.recv_timeout(WAIT).unwrap(), Ok(()), "{command}");
        }
        // It downloads, so the stopped one is over.
        done.reached();
        assert_ne!(last_told(&app, vod.id), Value::Null, "{command}: shown over as it downloads");
        done.open();
        kept(&app, vod.id);
    }
}

/// A video asked for again as its last download ends, the queue not yet
/// done with that one, then stopped: the page is told it's over (videos.rs
/// `stop`: "asked for again since another of it was stopped, is over now,
/// whatever that other has yet to say").
#[test]
fn a_video_asked_for_again_and_stopped_as_its_last_download_ends_is_not_shown_downloading() {
    let app = TestApp::new();
    let vod = a_youtube_vod(&app);
    let ending = Gate::new();
    app.holds_video_ends(&ending);
    keep(&app, vod.id).unwrap();
    ending.reached();
    app.invoke("delete_video", json!({ "id": vod.id })).unwrap();
    keep(&app, vod.id).unwrap();
    assert_eq!(last_told(&app, vod.id), 0.0, "asked for again");
    app.invoke("stop_video", json!({ "id": vod.id })).unwrap();
    assert_eq!(last_told(&app, vod.id), Value::Null, "shown downloading after it was stopped");
    ending.open();
}

/// A download's end, whether it was done, stopped or taken out of the
/// queue, is told before the video can be asked for again: told after, it
/// would show the new download as over (videos.rs `stop`: "Under the
/// library's lock with the queue's take, the stop and what the page is
/// told, as `keep_video` asks").
#[test]
fn a_downloads_end_is_told_before_its_video_can_be_asked_for_again() {
    for command in ["keep_video", "stop_video", "delete_all_videos"] {
        let app = TestApp::new();
        let vod = a_youtube_vod(&app);
        let (told, first) = (Gate::new(), Gate::new());
        let id = vod.id;
        app.holds_sent("video-progress", move |p| p["id"] == id && p["progress"].is_null(), &told);
        if command != "keep_video" {
            // Another's downloads, so it waits.
            let other = app.add_site_vod("twitch", "2901646294", "Day 3", 60.0);
            app.yt_dlp.holds(&first);
            keep(&app, other.id).unwrap();
            first.reached();
            keep(&app, id).unwrap();
        }
        let asked = asking(&app, command, id);
        told.reached();
        let held = app.state().db.try_lock().is_err();
        told.open();
        assert_eq!(asked.recv_timeout(WAIT).unwrap(), Ok(()), "{command}");
        assert!(held, "{command}: it could be asked for again before the page is told");
        first.open();
    }
}

/// Waits till transcribing all of VOD `id` has been passed over, another at
/// its video's file, or has some of the video in.
fn transcription_waits_or_downloads(app: &TestApp, id: i64) {
    let media = app.paths().media();
    let waits = |(m, v, w): &(PathBuf, i64, Writer)| *m == media && *v == id && *w == Writer::Transcription;
    eventually("the transcription waits, or downloads", || {
        turns().passed.iter().any(waits) || !parts(app, id).is_empty()
    });
}

/// Transcribing all of a VOD from a site without its own player, asked as
/// its video is being deleted (Delete video, or Delete all videos): what it
/// downloads into the kept video's file isn't deleted under it. It waits
/// till the old video's files are gone, then downloads, and its video is
/// kept (videos.rs `turn_to_delete`: "rather than have what it downloads
/// there deleted under it").
#[test]
fn a_whole_transcription_asked_while_its_video_is_deleted_keeps_what_it_downloads() {
    for command in ["delete_all_videos", "delete_video"] {
        let app = TestApp::new();
        let vod = a_rumble_vod(&app, "r");
        keep(&app, vod.id).unwrap();
        kept(&app, vod.id);
        let (deleting, downloading) = (Gate::new(), Gate::new());
        app.holds_video_deletes(&deleting);
        let deleted = asking(&app, command, vod.id);
        deleting.reached();
        assert!(app.db().media_path(vod.id).unwrap().is_none(), "{command}: not forgotten yet");

        // Its download held once its first quarter is written.
        app.yt_dlp.holds(&downloading);
        transcribe_all(&app, vod.id);
        transcription_waits_or_downloads(&app, vod.id);
        deleting.open();
        assert_eq!(deleted.recv_timeout(WAIT).unwrap(), Ok(()), "{command}");
        eventually("what it downloads is there once the old video is gone", || !parts(&app, vod.id).is_empty());
        downloading.open();
        kept(&app, vod.id);
        let kept = app.db().media_path(vod.id).unwrap().unwrap();
        assert!(Path::new(&kept).is_file(), "{command}: its video isn't there");
    }
}

/// Two deletes of one VOD's video at once (Delete video still at work as
/// Delete all videos comes): transcribing all of it waits for both, not for
/// the first to end, or the second would delete what it downloads (videos.rs
/// `Turn`'s drop: "One, its own: two deletes may each have a turn at the
/// file").
#[test]
fn a_whole_transcription_waits_for_every_delete_of_its_video() {
    let app = TestApp::new();
    let (vod, other) = (a_rumble_vod(&app, "r"), a_youtube_vod(&app));
    for id in [vod.id, other.id] {
        keep(&app, id).unwrap();
        kept(&app, id);
    }
    let (one, all, downloading) = (Gate::new(), Gate::new(), Gate::new());
    app.holds_video_deletes(&one);
    let deleted = asking(&app, "delete_video", vod.id);
    one.reached();
    app.holds_video_deletes(&all);
    let all_deleted = asking(&app, "delete_all_videos", vod.id);
    // It goes through all the VODs in one hold of the library, then waits
    // for the delete under way.
    checked_then(
        || eventually("Delete all videos at work", || app.db().media_path(other.id).unwrap().is_none()),
        || one.open(),
    );
    assert_eq!(deleted.recv_timeout(WAIT).unwrap(), Ok(()));
    all.reached();
    app.yt_dlp.holds(&downloading);
    transcribe_all(&app, vod.id);
    transcription_waits_or_downloads(&app, vod.id);
    all.open();
    assert_eq!(all_deleted.recv_timeout(WAIT).unwrap(), Ok(()));
    eventually("what it downloads is there once both deletes are over", || !parts(&app, vod.id).is_empty());
    downloading.open();
    kept(&app, vod.id);
}

/// VOD `id`'s video being deleted, the app goes on (nothing it waits for is
/// held), but transcribing all of the VOD waits.
fn nothing_held_as_it_is_deleted(app: &TestApp, id: i64) {
    // (Others take them too, for a moment: the app's queues, other tests'.)
    eventually("the library let go of", || app.state().db.try_lock().is_ok());
    eventually("the turns let go of", || !matches!(TURNS.try_lock(), Err(std::sync::TryLockError::WouldBlock)));
    assert!(turn_to_transcribe(app.handle(), id).is_none(), "it downloads as the files there go");
}

/// Stop on a download waiting its turn deletes what a quit left of it with
/// nothing held that the app waits for: that can be many GB on a slow disk
/// (videos.rs `TURNS`: "held for a look or a change only: no other lock is
/// taken under it, and no file deleted"). Transcribing all of the VOD,
/// asked meanwhile, waits till it's gone.
#[test]
fn a_waiting_download_stopped_is_deleted_with_the_app_going_on() {
    let app = TestApp::new();
    let (first, vod) = (a_youtube_vod(&app), a_rumble_vod(&app, "r"));
    let (begun, deleting) = (Gate::new(), Gate::new());
    app.yt_dlp.holds(&begun);
    keep(&app, first.id).unwrap();
    begun.reached();
    keep(&app, vod.id).unwrap();
    std::fs::write(app.paths().source_video(vod.id, "mp4.part"), b"half").unwrap();
    app.holds_video_deletes(&deleting);
    let stopping = asking(&app, "stop_video", vod.id);
    deleting.reached();
    checked_then(|| nothing_held_as_it_is_deleted(&app, vod.id), || deleting.open());
    assert_eq!(stopping.recv_timeout(WAIT).unwrap(), Ok(()));
    assert!(!has_files(&app, vod.id), "left untracked");
    assert!(turn_to_transcribe(app.handle(), vod.id).is_some(), "it waits for no one");
    begun.open();
}

/// So does Stop on a download under way, which deletes what it had as it
/// ends (videos.rs `Videos::run`: "The library is let go of as it goes (it
/// can be a big file), its turn kept: transcribing all of it, asked
/// meanwhile, waits"). A VOD from a site without its own player that doesn't
/// say how long it is: it downloads whole, into the videos' folder.
#[test]
fn a_download_stopped_under_way_is_deleted_with_the_app_going_on() {
    let app = TestApp::new();
    let vod = app.add_site_vod("rumble", "r", "No length", 0.0);
    let (halfway, deleting) = (Gate::new(), Gate::new());
    app.yt_dlp.holds_at(0.5, &halfway);
    keep(&app, vod.id).unwrap();
    halfway.reached();
    app.holds_video_deletes(&deleting);
    app.invoke("stop_video", json!({ "id": vod.id })).unwrap();
    deleting.reached();
    let had = !parts(&app, vod.id).is_empty();
    checked_then(|| nothing_held_as_it_is_deleted(&app, vod.id), || deleting.open());
    assert!(had, "nothing of it to delete");
    assert_eq!(over(&app, vod.id)["error"], Value::Null);
    assert!(!has_files(&app, vod.id), "left untracked");
    eventually("its turn over", || turn_to_transcribe(app.handle(), vod.id).is_some());
}

// The kept videos' folder.

/// Settings › Storage opens the kept videos' folder in the file manager,
/// made first if no video has been kept yet (videos.rs `open_videos_dir`:
/// "Opens the folder of downloaded videos in the system file manager").
#[test]
fn open_videos_dir_opens_the_kept_videos_folder_made_if_missing() {
    let app = TestApp::new();
    let _ = std::fs::remove_dir(app.paths().media());
    assert_eq!(app.invoke("open_videos_dir", json!({})), Ok(Value::Null));
    assert_eq!(app.desktop().opened(), [app.paths().media()]);
    assert!(app.paths().media().is_dir());
}

// The races at the queue's own points: below the commands, since no gate
// holds a download between recording its file and its job's end, nor a
// delete between forgetting a video and deleting its files.

/// A library with one finished YouTube VOD, in a folder of its own
/// (with the media folder made), deleted when the test ends.
struct Setup {
    db: Arc<Mutex<Db>>,
    videos: Arc<Videos>,
    paths: Paths,
    id: i64,
    /// The test's own, not the queue thread's copy.
    owner: bool,
}

impl Drop for Setup {
    fn drop(&mut self) {
        if self.owner {
            let _ = std::fs::remove_dir_all(&self.paths.root);
        }
    }
}

impl Setup {
    fn new() -> Self {
        use std::sync::atomic::AtomicU64;
        static N: AtomicU64 = AtomicU64::new(0);
        let n = N.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!("vodscribe-videos-{}-{n}", std::process::id()));
        let paths = Paths::new(&root);
        std::fs::create_dir_all(paths.media()).unwrap();
        let db = Db::open(&root.join("library.sqlite")).unwrap();
        let info = VodInfo {
            platform: "youtube".into(),
            platform_id: "x".into(),
            url: "https://youtu.be/x".into(),
            title: "t".into(),
            channel: None,
            channel_login: None,
            channel_url: None,
            duration: Some(60.0),
            thumbnail: None,
            published: None,
            started_at: None,
        };
        let id = db.add_vod(&info).unwrap().0.id;
        let whole = db.request(id, 0.0, None).unwrap();
        db.finish_stretch(whole.id).unwrap();
        Setup { db: Arc::new(Mutex::new(db)), videos: Arc::new(Videos::new()), paths, id, owner: true }
    }

    /// Where the VOD's video goes, with `ext`.
    fn file(&self, ext: &str) -> std::path::PathBuf {
        self.db.lock().unwrap().files().source_video(self.id, ext)
    }

    /// A video kept as a download leaves it: the file, recorded.
    fn kept(&self) -> std::path::PathBuf {
        let file = self.file("mp4");
        std::fs::write(&file, b"video").unwrap();
        self.db.lock().unwrap().set_media_path(self.id, Some(&file.to_string_lossy())).unwrap();
        file
    }

    fn media_path(&self) -> Option<String> {
        self.db.lock().unwrap().media_path(self.id).unwrap()
    }

    /// The queue's thread, running `download` as `download` in videos.rs
    /// does: begun, then whatever it does in between, its stop passed on.
    fn run(&self, download: impl Fn(&Setup, &AtomicBool) + Send + 'static) {
        let me = Setup {
            db: self.db.clone(),
            videos: self.videos.clone(),
            paths: self.paths.clone(),
            id: self.id,
            owner: false,
        };
        self.videos
            .0
            .run("videos-test", move |_, stop| {
                if begin(&me.db, &me.videos, me.id).unwrap().is_some() {
                    download(&me, stop);
                }
            })
            .unwrap();
    }

    /// What "Delete video" does.
    fn delete_video(&self) {
        let remove = |paths: &Paths, id| crate::vods::remove_media(&self.db, paths, id);
        crate::vods::delete_kept_video(&self.db, &self.videos, &self.paths, self.id, remove).unwrap();
    }

    /// What "Keep video" does to the queue.
    fn keep_video(&self) {
        let id = self.id;
        self.videos.0.push_new((id, 720), |(v, _)| *v == id);
    }
}

/// A download that has recorded its file, but whose job hasn't ended yet,
/// when "Delete video" comes: the file goes with the record (videos.rs
/// `Videos::files`: "a delete never takes a download's files, nor leaves a
/// recorded video behind untracked").
#[test]
fn a_video_deleted_as_its_download_ends_is_deleted() {
    let s = Setup::new();
    let (recorded, has_recorded) = mpsc::channel();
    let (end, ends) = mpsc::channel::<()>();
    let ends = Mutex::new(ends);
    s.run(move |s, stop| {
        let file = s.paths.source_video_part(s.id, 720, "mp4");
        std::fs::write(&file, b"video").unwrap();
        record(&s.db, &s.videos, &s.paths, s.id, &file, stop).unwrap();
        recorded.send(()).unwrap();
        // Still the queue's running job (the pause).
        let _ = ends.lock().unwrap().recv_timeout(WAIT);
    });
    s.keep_video();
    has_recorded.recv_timeout(WAIT).unwrap();
    s.delete_video();
    end.send(()).unwrap();
    assert_eq!(s.media_path(), None);
    assert!(!s.file("mp4").exists(), "deleted, not left untracked");
}

/// "Keep video" again while "Delete video" deletes the old one: the new
/// download's files aren't deleted with it (videos.rs `Videos::files`: "a
/// delete never takes a download's files").
#[test]
fn a_download_started_during_a_delete_keeps_its_files() {
    let s = Setup::new();
    let old = s.kept();
    let (wrote, has_written) = mpsc::channel();
    s.run(move |s, _| {
        std::fs::write(s.file("mp4.part"), b"new").unwrap();
        wrote.send(()).unwrap();
    });
    crate::vods::delete_kept_video(&s.db, &s.videos, &s.paths, s.id, |paths, id| {
        // Mid-delete (the pause): Keep video, and its download given the
        // time to start.
        s.keep_video();
        let _ = has_written.recv_timeout(Duration::from_millis(500));
        crate::vods::remove_media(&s.db, paths, id);
    })
    .unwrap();
    // The download writes now, if it couldn't during the delete.
    let deadline = Instant::now() + WAIT;
    while !s.file("mp4.part").exists() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(!old.exists(), "the old video goes");
    assert!(s.file("mp4.part").exists(), "the new download's part stays");
}

/// "Keep video" asked while "Delete all videos" is at work leaves that VOD's
/// old file to the new download; stopped before its turn came, no file is
/// left behind with no record of it (videos.rs `stop`: "the VOD's files may
/// be a video forgotten while it was queued"). The first VOD's download, held
/// once begun, keeps the second's waiting.
#[test]
fn a_redownload_stopped_while_waiting_leaves_no_file() {
    let app = TestApp::new();
    a_youtube_vod(&app);
    app.add_site_vod("twitch", "2901646294", "Day 3", 60.0);
    // In the order Delete all goes through them.
    let vods: Vec<i64> = app.db().vods().unwrap().iter().map(|v| v.id).collect();
    let (first, second) = (vods[0], vods[1]);
    keep(&app, second).unwrap();
    over(&app, second);
    let (deleting, begun) = (Gate::new(), Gate::new());
    app.holds_video_deletes(&deleting);
    app.yt_dlp.holds(&begun);
    let deleted = asking(&app, "delete_all_videos", second);
    deleting.reached();
    keep(&app, first).unwrap();
    keep(&app, second).unwrap();
    deleting.open();
    assert_eq!(deleted.recv_timeout(WAIT).unwrap(), Ok(()));
    begun.reached();
    assert_eq!(downloads(&app), [first, second]);
    assert!(app.db().media_path(second).unwrap().is_none() && has_files(&app, second), "not left to the download");
    app.invoke("stop_video", json!({ "id": second })).unwrap();
    assert_eq!(downloads(&app), [first]);
    assert!(!has_files(&app, second), "left untracked");
    begun.open();
}
