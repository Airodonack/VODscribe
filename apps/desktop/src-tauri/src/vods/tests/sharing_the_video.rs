//! A VOD from a site without a player of its own (core pipeline.rs
//! `keeps_video`): Play and Keep video download its video into the kept
//! video's file, and transcribing all of it downloads that same file
//! (`pipeline::audio_for`). Decided for 0.7.4: whichever download starts
//! second waits for the first and uses its file; Play works, and the video
//! comes down once (videos.rs `try_turn`).

use std::path::PathBuf;

use serde_json::json;
use vodscribe_core::playable::Playable;
use vodscribe_core::settings::Settings;
use vodscribe_core::testkit::{Gate, Media, eventually};

use super::*;
use crate::testkit::{Folder, TestApp, checked_then};

/// A VOD from a site without its own player, a minute long.
fn site_vod(app: &TestApp, id: &str) -> i64 {
    app.add_site_vod("rumble", id, "Day 3", 60.0).id
}

/// Request `id`'s status.
fn status_of(app: &TestApp, id: i64) -> Status {
    app.db().stretch(id).unwrap().unwrap().status
}

/// Play pressed (or Keep video), as the page asks (videos.svelte.ts `keep`).
fn play(app: &TestApp, vod: i64) {
    app.invoke("keep_video", json!({ "id": vod })).unwrap();
}

/// What the page last heard of VOD `vod`'s video download.
fn last_heard(app: &TestApp, vod: i64) -> Value {
    app.heard("video-progress").into_iter().rev().find(|e| e["id"] == vod).expect("heard of its video")
}

/// Request `request` has its sound from VOD `vod`'s kept video, a whole one.
fn transcribed_from_the_kept_video(app: &TestApp, vod: i64, request: i64) {
    eventually("its sound taken", || status_of(app, request) == Status::Ready);
    let kept = app.db().media_path(vod).unwrap().expect("its video kept");
    assert_eq!(app.db().audio_path(vod).unwrap(), Some(kept.clone()), "its sound from the video kept");
    assert!(Media::read(std::path::Path::new(&kept)).is_some(), "the kept video is whole");
}

/// Play while transcribing all of it waits its turn: Play downloads it, and
/// the transcription, its turn come, waits for that download, then takes its
/// sound from the video kept.
#[test]
fn play_while_a_whole_transcription_waits_its_turn_downloads_the_video_once() {
    let app = TestApp::new();
    let vod = site_vod(&app, "r");
    let waits = Gate::new();
    app.holds_video_waits(&waits);
    let begun = Gate::new();
    app.yt_dlp.holds(&begun);
    let request = {
        let state = app.state();
        let (_held, _) = state.worker.hold_starts();
        let request = app.asked(vod, 0.0, None);
        assert_eq!(status_of(&app, request), Status::Queued);
        play(&app, vod);
        // Play's download begun before the transcription's turn comes.
        begun.reached();
        request
    };
    waits.reached();
    assert_eq!(status_of(&app, request), Status::Queued, "it downloads beside Play's download");
    waits.open();
    begun.open();
    transcribed_from_the_kept_video(&app, vod, request);
    assert!(last_heard(&app, vod)["error"].is_null(), "Play's download failed");
}

/// Play while transcribing all of it waits its turn, Play's download done
/// before that turn: the transcription takes its sound from the video kept.
#[test]
fn a_whole_transcription_after_plays_download_uses_its_video() {
    let app = TestApp::new();
    let vod = site_vod(&app, "r");
    let state = app.state();
    let (held, _) = state.worker.hold_starts();
    let request = app.asked(vod, 0.0, None);
    play(&app, vod);
    eventually("its video kept", || app.vod(vod).media);
    drop(held);
    transcribed_from_the_kept_video(&app, vod, request);
}

/// Transcribing all of it asked while Play's download runs: it waits for
/// that download, then takes its sound from the video kept.
#[test]
fn a_whole_transcription_asked_while_play_downloads_waits_and_uses_its_video() {
    let app = TestApp::new();
    let vod = site_vod(&app, "r");
    let waits = Gate::new();
    app.holds_video_waits(&waits);
    let begun = Gate::new();
    app.yt_dlp.holds(&begun);
    play(&app, vod);
    begun.reached();
    let request = app.asked(vod, 0.0, None);
    waits.reached();
    assert_eq!(status_of(&app, request), Status::Queued, "it downloads beside Play's download");
    waits.open();
    begun.open();
    transcribed_from_the_kept_video(&app, vod, request);
}

/// Play's download stopped while the transcription waits for it: what it
/// had goes, and the transcription downloads the video itself, whole, as it
/// would have with no Play.
#[test]
fn a_whole_transcription_waiting_for_a_stopped_play_downloads_the_video_itself() {
    let app = TestApp::new();
    let vod = site_vod(&app, "r");
    let waits = Gate::new();
    app.holds_video_waits(&waits);
    let begun = Gate::new();
    app.yt_dlp.holds(&begun);
    play(&app, vod);
    begun.reached();
    let request = app.asked(vod, 0.0, None);
    waits.reached();
    waits.open();
    app.invoke("stop_video", json!({ "id": vod })).unwrap();
    app.yt_dlp.holds(&Gate::opened());
    begun.open();
    transcribed_from_the_kept_video(&app, vod, request);
    assert!(last_heard(&app, vod)["error"].is_null(), "a stop isn't a failure");
}

/// Play's download failing while the transcription waits for it: the
/// transcription downloads the video itself, and fails as the site refuses it.
#[test]
fn a_whole_transcription_waiting_for_a_failed_play_downloads_itself_and_fails_as_it_did() {
    let app = TestApp::new();
    let vod = site_vod(&app, "r");
    app.yt_dlp.refuses(&app.vod(vod).info.url);
    let waits = Gate::new();
    app.holds_video_waits(&waits);
    // Play's download held as it asks the site for the video's details.
    let looked = Gate::new();
    app.yt_dlp.holds_details(&looked);
    play(&app, vod);
    looked.reached();
    let request = app.asked(vod, 0.0, None);
    waits.reached();
    assert_eq!(status_of(&app, request), Status::Queued, "it downloads beside Play's download");
    waits.open();
    looked.open();
    eventually("the transcription failed", || status_of(&app, request) == Status::Error);
    let refused = "The site refused the download.";
    let played = last_heard(&app, vod)["error"].as_str().unwrap_or_default().to_string();
    assert!(played.contains(refused), "Play's download: {played}");
    let error = app.db().stretch(request).unwrap().unwrap().error.unwrap_or_default();
    assert!(error.contains(refused), "the transcription: {error}");
}

/// Removing the VOD while the transcription waits for Play's download: both
/// end, and nothing of the video is left.
#[test]
fn removing_a_vod_whose_transcription_waits_for_play_ends_both() {
    let app = TestApp::new();
    let vod = site_vod(&app, "r");
    let waits = Gate::new();
    app.holds_video_waits(&waits);
    let begun = Gate::new();
    app.yt_dlp.holds(&begun);
    play(&app, vod);
    begun.reached();
    app.asked(vod, 0.0, None);
    waits.reached();
    waits.open();
    app.invoke("delete_vod", json!({ "id": vod })).unwrap();
    eventually("nothing of it runs", || {
        let state = app.state();
        let (_held, running) = state.worker.hold_starts();
        let videos = app.invoke("video_downloads", json!({})).unwrap();
        running.is_empty() && videos.as_array().unwrap().is_empty()
    });
    assert!(app.requests(vod).is_empty(), "its transcription goes on");
    let media = vodscribe_core::pipeline::file_owners(&app.paths().vod_home(vod).media());
    assert!(!media.contains(&vod), "its video's files stay");
    begun.open();
}

/// Play while transcribing all of it downloads the video: Play waits for
/// that download, said to be downloading (to play once it's in), then plays
/// the video kept. The video comes down once.
#[test]
fn play_while_a_whole_transcription_downloads_waits_and_plays_its_video() {
    let app = TestApp::new();
    let vod = site_vod(&app, "r");
    let begun = Gate::new();
    app.yt_dlp.holds(&begun);
    let request = app.asked(vod, 0.0, None);
    begun.reached();
    assert_eq!(status_of(&app, request), Status::Downloading);
    let waits = Gate::new();
    app.holds_video_waits(&waits);
    play(&app, vod);
    waits.reached();
    let told = last_heard(&app, vod);
    let shown = (told["progress"].as_f64(), told["error"].is_null(), told["streamed"].as_bool());
    assert_eq!(shown, (Some(0.0), true, Some(false)), "{told}");
    begun.open();
    transcribed_from_the_kept_video(&app, vod, request);
    let kept = app.db().media_path(vod).unwrap().unwrap();
    let written = std::fs::metadata(&kept).unwrap().modified().unwrap();
    waits.open();
    eventually("Play's download over", || last_heard(&app, vod)["progress"].is_null());
    assert!(last_heard(&app, vod)["error"].is_null(), "{}", last_heard(&app, vod));
    assert_eq!(app.db().media_path(vod).unwrap(), Some(kept.clone()));
    assert_eq!(std::fs::metadata(&kept).unwrap().modified().unwrap(), written, "it came down again");
}

/// Transcribing all of it stopped while Play waits for its download: Play
/// downloads the video itself, whole.
#[test]
fn play_waiting_for_a_stopped_whole_transcription_downloads_the_video_itself() {
    let app = TestApp::new();
    let vod = site_vod(&app, "r");
    let begun = Gate::new();
    app.yt_dlp.holds(&begun);
    app.asked(vod, 0.0, None);
    begun.reached();
    let waits = Gate::new();
    app.holds_video_waits(&waits);
    play(&app, vod);
    waits.reached();
    waits.open();
    app.on("cancel_vod", vod);
    app.yt_dlp.holds(&Gate::opened());
    begun.open();
    eventually("Play's download over", || last_heard(&app, vod)["progress"].is_null());
    assert!(last_heard(&app, vod)["error"].is_null(), "{}", last_heard(&app, vod));
    let kept = app.db().media_path(vod).unwrap().expect("its video kept");
    assert!(Media::read(std::path::Path::new(&kept)).is_some(), "the kept video is whole");
    assert!(app.requests(vod).is_empty(), "the transcription goes on");
}

/// Play waiting for transcribing all of it to download the video, then a
/// quit: the next start takes both up, and with the transcription stopped
/// there, Play downloads the video itself, whole, as it would have before
/// the quit (videos.rs `left_unfinished`: "shares that download, as before
/// the quit").
#[test]
fn play_waiting_at_a_quit_downloads_the_video_though_the_transcription_is_stopped_after() {
    let app = TestApp::new();
    let vod = site_vod(&app, "r");
    let begun = Gate::new();
    app.yt_dlp.holds(&begun);
    app.asked(vod, 0.0, None);
    begun.reached();
    let waits = Gate::new();
    app.holds_video_waits(&waits);
    play(&app, vod);
    waits.reached();
    waits.open();
    let folder = app.quit();
    let again = Gate::new();
    let app = TestApp::on_with(folder, |fakes| fakes.yt_dlp.holds(&again));
    // One of the two downloads: which began first is no matter here.
    again.reached();
    let listed = app.invoke("video_downloads", json!({})).unwrap();
    assert_eq!(listed, json!([vod]), "Play wasn't carried on");
    app.on("cancel_vod", vod);
    app.yt_dlp.holds(&Gate::opened());
    again.open();
    eventually("its video kept", || app.vod(vod).media);
    let kept = app.db().media_path(vod).unwrap().unwrap();
    assert!(Media::read(std::path::Path::new(&kept)).is_some(), "the kept video is whole");
    assert!(app.requests(vod).is_empty(), "the transcription goes on");
}

/// Transcribing all of it stopped while it waits for Play's download, that
/// download just written and being recorded: Play's video stays, kept
/// (worker.rs `cancel`: "a video kept whole, or downloaded on request
/// (videos.rs), stays").
#[test]
fn stopping_a_whole_transcription_that_waits_for_play_keeps_plays_video() {
    let app = TestApp::new();
    let vod = site_vod(&app, "r");
    let waits = Gate::new();
    app.holds_video_waits(&waits);
    let remux = Gate::new();
    app.ffmpeg.holds_at(0.5, &remux);
    play(&app, vod);
    remux.reached();
    app.asked(vod, 0.0, None);
    waits.reached();
    waits.open();
    let file = app.paths().source_video(vod, "mp4");
    let state = app.state();
    // Play's download held as it records its file.
    let files = state.videos.files();
    remux.open();
    eventually("Play's video written", || app.paths().source_video_part(vod, STORAGE, "mp4").is_file());
    app.on("cancel_vod", vod);
    eventually("the transcription ended", || {
        let (_held, running) = state.worker.hold_starts();
        running.is_empty() && app.requests(vod).is_empty()
    });
    drop(files);
    eventually("Play's download over", || last_heard(&app, vod)["progress"].is_null());
    assert!(last_heard(&app, vod)["error"].is_null(), "{}", last_heard(&app, vod));
    assert!(file.is_file(), "Play's video was deleted");
    assert_eq!(app.db().media_path(vod).unwrap(), Some(file.to_string_lossy().into_owned()));
}

/// Play of the VOD, queued behind another VOD's video, stopped while
/// transcribing all of it downloads the video: the transcription's
/// download stays (videos.rs `stop`).
#[test]
fn stopping_a_queued_play_keeps_the_transcriptions_download() {
    let app = TestApp::new();
    let vod = site_vod(&app, "r");
    let other = app.add_site_vod("youtube", "y", "Other", 60.0).id;
    let begun = Gate::new();
    app.yt_dlp.holds(&begun);
    let request = app.asked(vod, 0.0, None);
    begun.reached();
    eventually("the transcription downloading", || status_of(&app, request) == Status::Downloading);
    let media = app.paths().vod_home(vod).media();
    eventually("its part written", || vodscribe_core::pipeline::file_owners(&media).contains(&vod));
    play(&app, other);
    play(&app, vod);
    let listed = app.invoke("video_downloads", json!({})).unwrap();
    assert_eq!(listed, json!([other, vod]), "Play of the VOD queued behind the other's");
    app.invoke("stop_video", json!({ "id": vod })).unwrap();
    let left = vodscribe_core::pipeline::file_owners(&media).contains(&vod);
    begun.open();
    assert!(left, "the transcription's download was deleted under it");
    eventually("the transcription's download over", || status_of(&app, request) == Status::Ready);
}

/// Quitting while Play waits for transcribing all of it to download the
/// video: the app ends.
#[test]
fn quitting_while_play_waits_for_a_transcription_ends() {
    let app = TestApp::new();
    let vod = site_vod(&app, "r");
    let begun = Gate::new();
    app.yt_dlp.holds(&begun);
    app.asked(vod, 0.0, None);
    begun.reached();
    let waits = Gate::new();
    app.holds_video_waits(&waits);
    play(&app, vod);
    waits.reached();
    waits.open();
    let _folder = app.quit();
}

/// Quitting while transcribing all of it waits for Play's download: Play's
/// part files stay for the next start to carry on from, as a real exit
/// leaves them (videos.rs `run`: "left as after a crash").
#[test]
fn quitting_while_a_transcription_waits_for_play_leaves_plays_parts() {
    let app = TestApp::new();
    // No length known: Play downloads it whole, into the kept video's file.
    let vod = app.add_site_vod("rumble", "r", "Day 3", 0.0).id;
    let waits = Gate::new();
    app.holds_video_waits(&waits);
    let begun = Gate::new();
    app.yt_dlp.holds(&begun);
    play(&app, vod);
    begun.reached();
    app.asked(vod, 0.0, None);
    waits.reached();
    waits.open();
    let media = app.paths().vod_home(vod).media();
    eventually("Play's part written", || vodscribe_core::pipeline::file_owners(&media).contains(&vod));
    let _folder = app.quit();
    assert!(vodscribe_core::pipeline::file_owners(&media).contains(&vod), "Play's part deleted by the quit");
}

/// Removing the VOD while Play waits for transcribing all of it: both end,
/// and nothing of the video is left.
#[test]
fn removing_a_vod_whose_play_waits_for_a_transcription_ends_both() {
    let app = TestApp::new();
    let vod = site_vod(&app, "r");
    let begun = Gate::new();
    app.yt_dlp.holds(&begun);
    app.asked(vod, 0.0, None);
    begun.reached();
    let waits = Gate::new();
    app.holds_video_waits(&waits);
    play(&app, vod);
    waits.reached();
    waits.open();
    app.invoke("delete_vod", json!({ "id": vod })).unwrap();
    eventually("nothing of it runs", || {
        let state = app.state();
        let (_held, running) = state.worker.hold_starts();
        let videos = app.invoke("video_downloads", json!({})).unwrap();
        running.is_empty() && videos.as_array().unwrap().is_empty()
    });
    assert!(app.requests(vod).is_empty(), "its transcription goes on");
    let media = vodscribe_core::pipeline::file_owners(&app.paths().vod_home(vod).media());
    assert!(!media.contains(&vod), "its video's files stay");
    begun.open();
}

/// Delete all videos while Play waits for transcribing all of it: Play
/// ends, and the transcription keeps the video it downloads, which the page
/// is told is still coming (videos.rs `Left`).
#[test]
fn delete_all_videos_while_play_waits_for_a_transcription_ends_play() {
    let app = TestApp::new();
    let vod = site_vod(&app, "r");
    let begun = Gate::new();
    app.yt_dlp.holds(&begun);
    let request = app.asked(vod, 0.0, None);
    begun.reached();
    let waits = Gate::new();
    app.holds_video_waits(&waits);
    play(&app, vod);
    waits.reached();
    waits.open();
    assert_eq!(
        app.invoke("delete_all_videos", json!({})),
        Ok(json!({ "stopping": 0, "coming": 1, "unkept": 0, "given": 0 }))
    );
    eventually("Play's download over", || last_heard(&app, vod)["progress"].is_null());
    begun.open();
    transcribed_from_the_kept_video(&app, vod, request);
}

/// Play of another VOD while Play of this one waits for transcribing all of
/// this one: the other's download begins, held back by nothing of this VOD.
#[test]
fn play_of_another_vod_begins_while_one_waits_for_a_transcription() {
    let app = TestApp::new();
    let vod = site_vod(&app, "r");
    let other = app.add_site_vod("youtube", "y", "Other", 60.0).id;
    let begun = Gate::new();
    app.yt_dlp.holds(&begun);
    app.asked(vod, 0.0, None);
    begun.reached();
    let waits = Gate::new();
    app.holds_video_waits(&waits);
    play(&app, vod);
    waits.reached();
    waits.open();
    play(&app, other);
    let media = app.paths().vod_home(other).media();
    checked_then(
        || eventually("the other's download begun", || vodscribe_core::pipeline::file_owners(&media).contains(&other)),
        || begun.open(),
    );
}

/// Transcribing another VOD while transcribing all of this one waits for
/// Play's download: the other's download begins, held back by nothing of
/// this VOD.
#[test]
fn another_vods_transcription_begins_while_one_waits_for_play() {
    let app = TestApp::new();
    let vod = site_vod(&app, "r");
    let other = app.add_site_vod("youtube", "y", "Other", 60.0).id;
    let waits = Gate::new();
    app.holds_video_waits(&waits);
    let begun = Gate::new();
    app.yt_dlp.holds(&begun);
    play(&app, vod);
    begun.reached();
    app.asked(vod, 0.0, None);
    waits.reached();
    waits.open();
    let request = app.asked(other, 0.0, None);
    checked_then(
        || eventually("the other's download begun", || status_of(&app, request) == Status::Downloading),
        || begun.open(),
    );
}

/// Play waiting for transcribing all of it to download the video shows how
/// far that download is, to play once it's in.
#[test]
fn play_waiting_for_a_transcription_shows_its_download_progress() {
    let app = TestApp::new();
    let vod = site_vod(&app, "r");
    let begun = Gate::new();
    app.yt_dlp.holds(&begun);
    let request = app.asked(vod, 0.0, None);
    begun.reached();
    let waits = Gate::new();
    app.holds_video_waits(&waits);
    play(&app, vod);
    waits.reached();
    waits.open();
    begun.open();
    transcribed_from_the_kept_video(&app, vod, request);
    let heard = app.heard("video-progress");
    let partway = heard.iter().filter(|e| e["id"] == vod).any(|e| {
        e["progress"].as_f64().is_some_and(|p| p > 0.0 && p < 1.0) && e["streamed"] == false && e["error"].is_null()
    });
    assert!(partway, "no progress shown: {heard:?}");
}

/// Play passed over behind a whole transcription, then a quit, and the app
/// started on the same library with that Play no longer asked for: no Play
/// is left waiting there, as in a new process (videos.rs `forget_turns`: "an
/// app started on its folder again starts with none, as a new process
/// does").
#[test]
fn a_play_waiting_for_a_transcription_is_not_left_waiting_after_a_quit_and_a_start() {
    let app = TestApp::new();
    let vod = site_vod(&app, "r");
    let begun = Gate::new();
    app.yt_dlp.holds(&begun);
    app.asked(vod, 0.0, None);
    begun.reached();
    let waits = Gate::new();
    app.holds_video_waits(&waits);
    play(&app, vod);
    waits.reached();
    waits.open();
    assert!(crate::videos::play_waits(&app.paths(), vod), "Play passed over");
    let folder = app.quit();
    // Still asked for, the start would take it up (`left_unfinished`).
    Db::open_in(&folder.paths()).unwrap().set_video_wanted(vod, None).unwrap();
    let app = TestApp::on(folder);
    assert!(!crate::videos::play_waits(&app.paths(), vod), "Play still waiting in the app started again");
}

// Carrying on what's there: a download that can carry on does, and a file is
// never made of two heights (core lib.rs `Paths::source_video_part_stem`).
// Their VOD's site doesn't say how long it is, so Play downloads its video
// whole, into the part file the transcription downloads into at that height.
// The fake yt-dlp writes a quarter at a time, 4000 bytes in all: of a half
// left, 2000 bytes, one carried on is next 3000 long, one started over 1000.

/// The Storage quality no one has set (core settings.rs `video_height`).
const STORAGE: u32 = 1080;

/// A VOD whose site doesn't say how long it is.
fn unsaid_length(app: &TestApp) -> i64 {
    app.add_site_vod("rumble", "r", "Day 3", 0.0).id
}

/// Keep video of VOD `vod`, at most `height` tall.
fn keep_at(app: &TestApp, vod: i64, height: u32) {
    app.invoke("keep_video", json!({ "id": vod, "height": height })).unwrap();
}

/// The Storage quality set to `height`.
fn set_storage(app: &TestApp, height: u32) {
    let settings = Settings { video_height: Some(height), ..Settings::default() };
    app.invoke("set_settings", json!({ "settings": settings })).unwrap();
}

/// The part file of VOD `vod`'s video at `height`, in the library at `paths`.
fn part_file(paths: &Paths, vod: i64, height: u32) -> PathBuf {
    paths.vod_home(vod).media().join(format!("{vod}.{height}p.mp4.part"))
}

/// How long that is, if it's there.
fn part_size(app: &TestApp, vod: i64, height: u32) -> Option<u64> {
    std::fs::metadata(part_file(&app.paths(), vod, height)).ok().map(|m| m.len())
}

/// The files named for VOD `vod` where its kept video goes.
fn files_of(app: &TestApp, vod: i64) -> Vec<String> {
    let entries = std::fs::read_dir(app.paths().vod_home(vod).media()).into_iter().flatten();
    let names = entries.map(|e| e.unwrap().file_name().to_string_lossy().into_owned());
    names.filter(|name| name.starts_with(&format!("{vod}."))).collect()
}

/// VOD `vod`'s video is kept, with nothing any download of it left beside it.
fn kept_alone(app: &TestApp, vod: i64) {
    eventually("its video kept", || app.vod(vod).media);
    eventually("nothing left beside it", || files_of(app, vod) == [format!("{vod}.mp4")]);
}

/// Whether the page heard VOD `vod`'s video download is over.
fn over(app: &TestApp, vod: i64) -> bool {
    app.heard("video-progress").iter().any(|e| e["id"] == vod && e["progress"].is_null())
}

/// Half of VOD `vod`'s video downloaded, held there, by Play at `height` if
/// it's `plays`, else by transcribing all of it, the other waiting for it.
/// The transcription's request.
fn half_in(app: &TestApp, vod: i64, plays: bool, height: u32) -> i64 {
    let half = Gate::new();
    app.yt_dlp.holds_at(0.5, &half);
    let waits = Gate::new();
    app.holds_video_waits(&waits);
    if plays {
        keep_at(app, vod, height);
        half.reached();
    }
    let request = app.asked(vod, 0.0, None);
    if !plays {
        half.reached();
        keep_at(app, vod, height);
    }
    waits.reached();
    waits.open();
    assert_eq!(part_size(app, vod, if plays { height } else { STORAGE }), Some(2000), "half of it");
    request
}

/// `app` quit and started again, its worker held till `worker` opens (as two
/// requests downloaded hold its next download back: worker.rs `MAX_READY`),
/// so that Play's download begins first, held at `begun` once it has written
/// something.
fn started_again_play_first(app: TestApp, worker: &Gate, begun: &Gate) -> TestApp {
    let folder = app.quit();
    folder.holds_worker_start(worker);
    let app = TestApp::on_with(folder, |fakes| fakes.yt_dlp.holds(begun));
    begun.reached();
    app
}

/// A folder an app quit on with Play of another VOD's video under way, and
/// behind it Play of `vod` at `height`, half of whose video is in; all of
/// `vod` asked to be transcribed too. With `vod` and that request.
fn left_behind_another(height: u32) -> (Folder, i64, i64) {
    let app = TestApp::new();
    let vod = unsaid_length(&app);
    let other = app.add_site_vod("youtube", "y", "Other", 60.0).id;
    let begun = Gate::new();
    app.yt_dlp.holds(&begun);
    play(&app, other);
    begun.reached();
    keep_at(&app, vod, height);
    let folder = app.quit();
    let request = Db::open_in(&folder.paths()).unwrap().request(vod, 0.0, None).unwrap().id;
    let part = part_file(&folder.paths(), vod, height);
    std::fs::create_dir_all(part.parent().unwrap()).unwrap();
    std::fs::write(part, [b'x'; 2000]).unwrap();
    (folder, vod, request)
}

/// The transcription's download, half in at a quit, Play waiting for it at
/// the same height: Play, beginning first at the next start, carries it on
/// (videos.rs `left_unfinished`: "whichever begins first carries on the part
/// file of its height").
#[test]
fn play_beginning_first_after_a_quit_carries_on_the_transcriptions_download() {
    let app = TestApp::new();
    let vod = unsaid_length(&app);
    let request = half_in(&app, vod, false, STORAGE);
    let (worker, begun) = (Gate::new(), Gate::new());
    let app = started_again_play_first(app, &worker, &begun);
    assert_eq!(part_size(&app, vod, STORAGE), Some(3000), "the transcription's half wasn't carried on");
    begun.open();
    worker.open();
    transcribed_from_the_kept_video(&app, vod, request);
}

/// Play's own download, half in at a quit, the transcription waiting for it:
/// Play, beginning first at the next start, carries it on, whether the
/// transcription's height is the same or another (videos.rs
/// `left_unfinished`, as above).
#[test]
fn play_beginning_first_after_a_quit_carries_on_its_own_download() {
    for height in [STORAGE, 480] {
        let app = TestApp::new();
        let vod = unsaid_length(&app);
        let request = half_in(&app, vod, true, height);
        let (worker, begun) = (Gate::new(), Gate::new());
        let app = started_again_play_first(app, &worker, &begun);
        assert_eq!(part_size(&app, vod, height), Some(3000), "Play's own half at {height} wasn't carried on");
        begun.open();
        worker.open();
        transcribed_from_the_kept_video(&app, vod, request);
    }
}

/// The transcription's download, half in at a quit, Play waiting for it at
/// another height: Play, beginning first at the next start, starts its own,
/// and the transcription's half goes once the video is kept (core lib.rs
/// `Paths::source_video_part_stem`: "a part of another height, or of none in
/// its name …, isn't carried on"; videos.rs `record`: "What other downloads
/// of it left goes in between").
#[test]
fn play_beginning_first_after_a_quit_does_not_carry_on_another_height() {
    let app = TestApp::new();
    let vod = unsaid_length(&app);
    let request = half_in(&app, vod, false, 480);
    let (worker, begun) = (Gate::new(), Gate::new());
    let app = started_again_play_first(app, &worker, &begun);
    assert_eq!(part_size(&app, vod, 480), Some(1000), "Play didn't start its own");
    assert_eq!(part_size(&app, vod, STORAGE), Some(2000), "the transcription's half written to");
    begun.open();
    worker.open();
    transcribed_from_the_kept_video(&app, vod, request);
    kept_alone(&app, vod);
}

/// Play's download at another height, partway at a quit, and transcribing
/// all of it beginning first at the next start: it starts its own, rather
/// than make one file of two heights (core lib.rs
/// `Paths::source_video_part_stem`, as above). Another VOD's video holds Play
/// back.
#[test]
fn a_transcription_beginning_first_after_a_quit_does_not_carry_on_plays_other_height() {
    let (folder, vod, request) = left_behind_another(480);
    let begun = Gate::new();
    let app = TestApp::on_with(folder, |fakes| fakes.yt_dlp.holds(&begun));
    eventually("the transcription's first quarter", || part_size(&app, vod, STORAGE) == Some(1000));
    assert_eq!(status_of(&app, request), Status::Downloading);
    assert_eq!(part_size(&app, vod, 480), Some(2000), "Play's half, of another height, written to");
    begun.open();
    transcribed_from_the_kept_video(&app, vod, request);
    kept_alone(&app, vod);
}

/// The Storage quality changed while transcribing all of a VOD downloads its
/// video, then a quit: at the next start it downloads at the new quality from
/// the beginning, and carries on none of the old one (core lib.rs
/// `Paths::source_video_part_stem`, as above).
#[test]
fn a_quality_changed_during_a_download_is_not_mixed_in_after_a_quit() {
    let app = TestApp::new();
    let vod = unsaid_length(&app);
    let half = Gate::new();
    app.yt_dlp.holds_at(0.5, &half);
    let request = app.asked(vod, 0.0, None);
    half.reached();
    set_storage(&app, 480);
    let folder = app.quit();
    let begun = Gate::new();
    let app = TestApp::on_with(folder, |fakes| fakes.yt_dlp.holds(&begun));
    begun.reached();
    let sizes = [480, STORAGE].map(|height| part_size(&app, vod, height));
    assert_eq!(sizes, [Some(1000), Some(2000)], "one file of two heights");
    begun.open();
    transcribed_from_the_kept_video(&app, vod, request);
    kept_alone(&app, vod);
}

/// A part file with no height in its name, as versions before 0.7.4 leave,
/// or of another height, which no one asks for any more (a failed Keep
/// video's): Play and transcribing all of it start over, and it goes once
/// the video is kept (core lib.rs `Paths::source_video_part_stem`, as above).
#[test]
fn a_part_of_no_known_or_another_height_is_never_carried_on() {
    for name in ["mp4.part", "480p.mp4.part"] {
        for plays in [true, false] {
            let app = TestApp::new();
            let vod = unsaid_length(&app);
            let folder = app.quit();
            let left = folder.paths().vod_home(vod).media().join(format!("{vod}.{name}"));
            std::fs::create_dir_all(left.parent().unwrap()).unwrap();
            std::fs::write(&left, [b'x'; 2000]).unwrap();
            let begun = Gate::new();
            let app = TestApp::on_with(folder, |fakes| fakes.yt_dlp.holds(&begun));
            if plays {
                play(&app, vod);
            } else {
                app.asked(vod, 0.0, None);
            }
            begun.reached();
            assert_eq!(part_size(&app, vod, STORAGE), Some(1000), "{name} carried on, Play's: {plays}");
            assert_eq!(std::fs::metadata(&left).unwrap().len(), 2000, "{name} written to, Play's: {plays}");
            begun.open();
            kept_alone(&app, vod);
        }
    }
}

/// `app` quit while transcribing all of `vod` downloads its video at 480,
/// half in, with what yt-dlp leaves of one whose picture and sound come
/// apart: the picture whole, and the sound's part file.
fn quit_with_the_picture_in(app: TestApp, vod: i64) -> Folder {
    let folder = app.quit();
    let left = |end: &str| folder.paths().vod_home(vod).media().join(format!("{vod}.480p.{end}"));
    std::fs::rename(left("mp4.part"), left("f140.m4a.part")).unwrap();
    Media::video(60.0).write(&left("f137.mp4"));
    folder
}

/// A picture downloaded whole at one height when the app quit, its sound
/// still coming, goes when the video is kept at another, by the
/// transcription or by Play: it isn't left for good beside the video (core
/// pipeline.rs `remove_parts`: "a whole file but that one is no longer known
/// to be the VOD's").
#[test]
fn a_picture_a_quit_left_whole_goes_once_the_video_is_kept_at_another_height() {
    for plays in [false, true] {
        let app = TestApp::new();
        let vod = unsaid_length(&app);
        set_storage(&app, 480);
        let half = Gate::new();
        app.yt_dlp.holds_at(0.5, &half);
        let request = app.asked(vod, 0.0, None);
        half.reached();
        if plays {
            keep_at(&app, vod, STORAGE);
        } else {
            set_storage(&app, STORAGE);
        }
        let folder = quit_with_the_picture_in(app, vod);
        let worker = Gate::new();
        if plays {
            folder.holds_worker_start(&worker);
        }
        let app = TestApp::on(folder);
        kept_alone(&app, vod);
        worker.open();
        transcribed_from_the_kept_video(&app, vod, request);
    }
}

/// Play waiting its turn after a start, stopped while the transcription
/// waits too: the half there stays, for the transcription to carry on
/// (videos.rs `stop`: "Not while all of it is asked to be transcribed").
#[test]
fn stopping_a_waiting_play_keeps_the_download_of_a_transcription_still_queued() {
    let (folder, vod, request) = left_behind_another(STORAGE);
    let (worker, begun) = (Gate::new(), Gate::new());
    folder.holds_worker_start(&worker);
    let app = TestApp::on_with(folder, |fakes| fakes.yt_dlp.holds(&begun));
    begun.reached();
    app.invoke("stop_video", json!({ "id": vod })).unwrap();
    assert!(over(&app, vod), "Play wasn't waiting");
    assert_eq!(status_of(&app, request), Status::Queued);
    assert_eq!(part_size(&app, vod, STORAGE), Some(2000), "the transcription's half was deleted");
    begun.open();
    worker.open();
    transcribed_from_the_kept_video(&app, vod, request);
}

/// Play stopped as it carries on the transcription's download, that still
/// queued: what's in stays, for the transcription to carry on (videos.rs
/// `no_ones`: "no transcription may carry them on").
#[test]
fn stopping_play_as_it_downloads_keeps_what_a_queued_transcription_carries_on() {
    let app = TestApp::new();
    let vod = unsaid_length(&app);
    let request = half_in(&app, vod, false, STORAGE);
    let (worker, begun) = (Gate::new(), Gate::new());
    let app = started_again_play_first(app, &worker, &begun);
    app.invoke("stop_video", json!({ "id": vod })).unwrap();
    eventually("Play's download over", || over(&app, vod));
    assert_eq!(part_size(&app, vod, STORAGE), Some(3000), "what the transcription carries on was deleted");
    app.yt_dlp.holds(&Gate::opened());
    begun.open();
    worker.open();
    transcribed_from_the_kept_video(&app, vod, request);
}

/// The transcription stopped while Play of its VOD waits its turn, both
/// after a start: the half there stays, for Play to carry on (worker.rs
/// `cancel`: "or waiting to, which carries them on").
#[test]
fn stopping_a_queued_transcription_keeps_the_download_of_a_waiting_play() {
    let (folder, vod, _) = left_behind_another(STORAGE);
    let (worker, begun) = (Gate::new(), Gate::new());
    folder.holds_worker_start(&worker);
    let app = TestApp::on_with(folder, |fakes| fakes.yt_dlp.holds(&begun));
    begun.reached();
    app.on("cancel_vod", vod);
    assert!(app.requests(vod).is_empty(), "the transcription goes on");
    assert_eq!(part_size(&app, vod, STORAGE), Some(2000), "Play's half was deleted");
    begun.open();
    eventually("its video kept", || app.vod(vod).media);
}

/// Play stopped as it downloads the video of a VOD whose whole transcription
/// has its sound already, the video having come in a format that doesn't
/// play here: what Play had goes, since the transcription downloads nothing
/// more (videos.rs `asked_all`: "Not once the VOD has its sound").
#[test]
fn stopping_play_leaves_no_part_for_a_transcription_that_has_its_sound() {
    let app = TestApp::new();
    let vod = unsaid_length(&app);
    let folder = app.quit();
    let paths = folder.paths();
    {
        let db = Db::open_in(&paths).unwrap();
        let sound = paths.source_audio(vod, "mp4");
        std::fs::create_dir_all(paths.work()).unwrap();
        Media::video(60.0).write(&sound);
        db.set_audio_path(vod, Some(&sound.to_string_lossy())).unwrap();
        let request = db.request(vod, 0.0, None).unwrap().id;
        db.set_stretch_status(request, Status::Ready, 0.0, None).unwrap();
    }
    let begun = Gate::new();
    let app = TestApp::on_with(folder, |fakes| fakes.yt_dlp.holds(&begun));
    play(&app, vod);
    begun.reached();
    assert_eq!(part_size(&app, vod, STORAGE), Some(1000));
    app.invoke("stop_video", json!({ "id": vod })).unwrap();
    eventually("Play's download over", || over(&app, vod));
    assert_eq!(app.requests(vod).len(), 1, "the transcription ended");
    assert_eq!(files_of(&app, vod), Vec::<String>::new(), "a part no one carries on stays");
}

/// A part Play left, stopped while the transcription was to download the
/// video too, whose video then comes in a format that doesn't play here, so
/// it isn't kept: the part goes as the transcription has its sound (videos.rs
/// `let_go_parts`: "it ended, or has its sound").
#[test]
fn a_part_spared_for_a_transcription_goes_once_that_has_its_sound() {
    let (folder, vod, request) = left_behind_another(480);
    let (worker, begun) = (Gate::new(), Gate::new());
    folder.holds_worker_start(&worker);
    let app = TestApp::on_with(folder, |fakes| fakes.yt_dlp.holds(&begun));
    begun.reached();
    app.invoke("stop_video", json!({ "id": vod })).unwrap();
    assert_eq!(part_size(&app, vod, 480), Some(2000), "spared for the transcription");
    begun.open();
    eventually("the other's video kept", || app.invoke("video_downloads", json!({})).unwrap() == json!([]));
    Playable { video: Vec::new(), audio: Vec::new() }.save(&app.paths().playable()).unwrap();
    worker.open();
    eventually("its sound taken", || status_of(&app, request) == Status::Ready);
    assert!(!app.vod(vod).media, "a video that doesn't play here was kept");
    assert_eq!(files_of(&app, vod), Vec::<String>::new(), "a part no one carries on stays");
}

/// The whole transcription stopped while a stretch of its VOD is still
/// asked for: what was downloaded of the video goes with it, since a stretch
/// downloads no video (worker.rs `cancel`: "Other requests left or not, if
/// it asked for all of the VOD, so does a partly downloaded video").
#[test]
fn stopping_a_whole_transcription_leaves_no_part_though_a_stretch_is_asked() {
    let app = TestApp::new();
    let vod = unsaid_length(&app);
    let folder = app.quit();
    let (whole, stretch) = {
        let db = Db::open_in(&folder.paths()).unwrap();
        (db.request(vod, 0.0, None).unwrap().id, db.request(vod, 10.0, Some(20.0)).unwrap().id)
    };
    let part = part_file(&folder.paths(), vod, STORAGE);
    std::fs::create_dir_all(part.parent().unwrap()).unwrap();
    std::fs::write(&part, [b'x'; 2000]).unwrap();
    folder.holds_worker_start(&Gate::new());
    let app = TestApp::on(folder);
    app.on("cancel_stretch", whole);
    let left: Vec<i64> = app.requests(vod).iter().map(|request| request.id).collect();
    assert_eq!(left, [stretch]);
    assert_eq!(files_of(&app, vod), Vec::<String>::new(), "a part no one carries on stays");
}

/// The transcription paused halfway through its download, Play waiting for
/// it: Play carries that download on at the same height, and starts its own
/// at another (core lib.rs `Paths::source_video_part_stem`, as above).
#[test]
fn play_carries_on_a_paused_transcriptions_download_of_its_height() {
    for (height, next) in [(STORAGE, 3000), (480, 1000)] {
        let app = TestApp::new();
        let vod = unsaid_length(&app);
        half_in(&app, vod, false, height);
        let begun = Gate::new();
        app.yt_dlp.holds(&begun);
        app.on("pause_vod", vod);
        begun.reached();
        assert_eq!(part_size(&app, vod, height), Some(next), "Play at {height}");
        begun.open();
        kept_alone(&app, vod);
    }
}

/// The transcription paused halfway through its download, the Storage
/// quality changed, then resumed: it starts over at the new one (core lib.rs
/// `Paths::source_video_part_stem`, as above).
#[test]
fn a_transcription_resumed_at_another_quality_starts_its_download_over() {
    let app = TestApp::new();
    let vod = unsaid_length(&app);
    let half = Gate::new();
    app.yt_dlp.holds_at(0.5, &half);
    let request = app.asked(vod, 0.0, None);
    half.reached();
    app.on("pause_vod", vod);
    eventually("paused", || status_of(&app, request) == Status::Paused);
    set_storage(&app, 480);
    let begun = Gate::new();
    app.yt_dlp.holds(&begun);
    app.on("resume_vod", vod);
    begun.reached();
    let sizes = [480, STORAGE].map(|height| part_size(&app, vod, height));
    assert_eq!(sizes, [Some(1000), Some(2000)], "one file of two heights");
    begun.open();
    transcribed_from_the_kept_video(&app, vod, request);
    kept_alone(&app, vod);
}
