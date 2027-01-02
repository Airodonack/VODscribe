//! Asking for a VOD's transcription: the commands' promises, each through
//! the command as the page calls it, on the app's own queue, with the
//! transcription worker faked. The queue's own specs (its two stages, the
//! worker process) are worker.rs's.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use vodscribe_core::fetch::VodInfo;
use vodscribe_core::stretches::Transcribed;
use vodscribe_core::testkit::{Gate, Media, eventually, said};

use super::*;
use crate::testkit::TestApp;

/// A fresh gate, open: for the worker to hold at from now, so it holds no more.
fn open_gate() -> Gate {
    let gate = Gate::new();
    gate.open();
    gate
}

/// 0.6.0: "Adding a VOD doesn't transcribe it."; e2e vod-actions.mjs's
/// header: "Transcribe (an added VOD isn't)". The queue has run another
/// VOD's request meanwhile, so it had the chance.
#[test]
fn nothing_is_transcribed_till_asked() {
    let app = transcribing();
    app.hears(&[(10.0, "The Eagle has landed.")]);
    let added = app.file("Day 3.mp4", 2.0);
    let other = app.file("Day 4.mp4", 2.0);
    app.ask(other, 0.0, None).unwrap();
    assert_eq!(app.settled(other).transcribed, Transcribed::All);
    let vod = app.vod(added);
    assert_eq!((vod.status, vod.transcribed), (Status::None, Transcribed::None));
    assert_eq!(app.stretches(added), []);
    assert_eq!(app.lines(added), []);
}

/// vods.rs `transcribe_stretch`: "Asks for `start`..`end` seconds of
/// VOD `vod_id` … to be transcribed"; e2e transcribe-stretch.mjs's header:
/// "2:00–3:00 asked for has lines there and nowhere else".
#[test]
fn a_stretch_asked_for_has_lines_there_and_nowhere_else() {
    let app = transcribing();
    app.hears(&[(30.0, "Said before it."), (150.0, "Said inside it."), (400.0, "Said after it.")]);
    let vod = app.file("Ten minutes.mp4", 10.0);
    app.ask(vod, 120.0, Some(180.0)).unwrap();
    let done = app.settled(vod);
    assert_eq!(app.lines(vod), lines(&[(150.0, "Said inside it.")]));
    assert_eq!(app.stretches(vod), [(120.0, Some(180.0), Status::Done)]);
    assert_eq!(done.transcribed, Transcribed::Some);
}

/// A stretch of a Twitch VOD whose footage is here downloads nothing, so
/// Twitch isn't asked what it muted of it either (muted.rs: "again as its
/// video or sound is downloaded"); one that downloads asks.
#[test]
fn a_stretch_taken_from_footage_here_asks_twitch_nothing() {
    let app = transcribing();
    let vod = app.add_site_vod("twitch", "3100000016", "Day 3", 600.0).id;
    app.net.twitch_muted("3100000016", &[(180, 180)]);
    let name = vodscribe_core::footage::section_stem(vod, 0.0, 200.0);
    let footage = Media { container: "matroska".into(), ..Media::video(200.0) };
    footage.write(&app.paths().source_footage(vod, &name));
    app.ask(vod, 100.0, Some(130.0)).unwrap();
    app.settled(vod);
    app.threads_done();
    assert_eq!(app.vod(vod).muted, []);
    app.ask(vod, 400.0, Some(430.0)).unwrap();
    app.settled(vod);
    app.threads_done();
    assert_eq!(app.vod(vod).muted, [(180.0, 360.0)]);
}

/// vods.rs `transcribe_stretch`: "Its lines replace those there as they
/// come"; e2e
/// transcribe-stretch.mjs's header: "2:30–4:00 after it replaces the lines
/// it covers rather than doubling them, and the two make one stretch,
/// 2:00–4:00".
#[test]
fn a_stretch_asked_for_over_lines_replaces_them_and_the_two_make_one_stretch() {
    let app = transcribing();
    app.hears(&[(160.0, "Said just once."), (200.0, "Said later on.")]);
    let vod = app.file("Ten minutes.mp4", 10.0);
    app.ask(vod, 120.0, Some(180.0)).unwrap();
    app.settled(vod);
    app.ask(vod, 150.0, Some(240.0)).unwrap();
    app.settled(vod);
    assert_eq!(app.lines(vod), lines(&[(160.0, "Said just once."), (200.0, "Said later on.")]));
    assert_eq!(app.stretches(vod), [(120.0, Some(240.0), Status::Done)]);
}

/// Transcribe pressed again on a selection that cuts through lines, its
/// transcription on its way, asks for nothing more: it's widened to those whole
/// lines as it begins, and is the same request still (core stretches.rs
/// `request`: "Transcribe pressed twice mustn't transcribe it twice").
#[test]
fn a_selection_cutting_lines_asked_for_twice_is_transcribed_once() {
    let app = transcribing();
    let said = [(98.0, "One two three four five six seven."), (198.0, "Eight nine ten and so on then.")];
    app.hears(&said);
    let vod = app.file("Ten minutes.mp4", 10.0);
    app.ask(vod, 0.0, None).unwrap();
    app.settled(vod);
    let gate = Gate::new();
    app.worker().holds(&gate);
    let asked = app.asked(vod, 100.0, Some(200.0));
    gate.reached();
    assert_eq!(app.asked(vod, 100.0, Some(200.0)), asked, "asked for again as it begins");
    app.held(vod, &gate);
    assert_eq!(app.asked(vod, 100.0, Some(200.0)), asked, "and with its first minute written");
    assert_eq!(app.requests(vod).len(), 1);
    gate.open();
    app.settled(vod);
    assert_eq!(app.lines(vod), lines(&said));
}

/// vods.rs `transcribe_stretch`: "to be transcribed, after the requests
/// already made". A stretch of the VOD being transcribed, asked for after
/// another VOD's, waits for that one.
#[test]
fn a_stretch_is_asked_for_after_the_requests_already_made() {
    let app = transcribing();
    let first = app.file("Day 3.mp4", 10.0);
    let other = app.file("Day 4.mp4", 2.0);
    let gate = Gate::new();
    app.worker().holds(&gate);
    app.ask(first, 0.0, Some(180.0)).unwrap();
    app.held(first, &gate);
    app.ask(other, 0.0, None).unwrap();
    app.ask(first, 300.0, Some(360.0)).unwrap();
    let next = Gate::new();
    app.worker().holds(&next);
    gate.open();
    app.held(other, &next);
    assert!(app.transcribing(other), "the other VOD's request, asked for first, is next");
    assert!(!app.transcribing(first));
    app.worker().holds(&open_gate());
    next.open();
    app.settled(first);
    assert_eq!(app.stretches(first), [(0.0, Some(180.0), Status::Done), (300.0, Some(360.0), Status::Done)]);
}

/// vods.rs `check_stretch`: "Why `start`..`end` … can't be
/// transcribed": one that's empty, or past the VOD's end, isn't asked for.
#[test]
fn a_stretch_outside_the_vod_or_of_nothing_is_refused() {
    let app = transcribing();
    let vod = app.file("Ten minutes.mp4", 10.0);
    let refused = [(600.0, None), (700.0, Some(800.0)), (200.0, Some(100.0)), (200.0, Some(200.0)), (-1.0, None)];
    for (start, end) in refused {
        let answer = app.ask(vod, start, end).unwrap_err();
        assert!(answer.as_str().is_some_and(|a| a.starts_with("That stretch is")), "{start}..{end:?}: {answer}");
    }
    let nan = app.run(transcribe_stretch(app.handle().clone(), app.state(), vod, f64::NAN, None));
    assert_eq!(nan.unwrap_err().to_string(), "That stretch is empty.");
    assert_eq!(app.stretches(vod), [], "nothing asked for");
    app.ask(vod, 100.0, Some(200.0)).unwrap();
    app.ask(vod, 599.0, None).unwrap();
}

/// The test of `check_stretch` this one moves up (vods/tests/transcribing.rs
/// at d9073e0), its comment: "A length its site or ffmpeg gave as 0
/// isn't known: all of it can be asked for"; the comment in vods.rs
/// `check_stretch`: "A length of 0 (as a site or ffmpeg may give one it
/// doesn't know) isn't one". A site's VOD that gave no length at all is the
/// same.
#[test]
fn a_stretch_of_a_vod_whose_length_is_not_known_can_be_asked_for() {
    let app = transcribing();
    let zero = app.file("Live.mp4", 0.0);
    app.ask(zero, 0.0, None).unwrap();
    app.ask(zero, 100.0, Some(200.0)).unwrap();
    let info = VodInfo {
        platform: "youtube".into(),
        platform_id: "unknown-length".into(),
        url: "https://www.youtube.com/watch?v=unknown-length".into(),
        title: "Still live".into(),
        channel: None,
        channel_login: None,
        channel_url: None,
        duration: None,
        thumbnail: None,
        published: None,
        started_at: None,
    };
    let unknown = app.db().add_vod(&info).unwrap().0.id;
    let asked = app.ask(unknown, 3600.0, None).unwrap();
    assert_eq!((asked["start"].as_f64(), asked["end"].as_f64()), (Some(3600.0), None));
}

/// vods.rs `transcribe_stretch`: "(`end` None: to its end)".
#[test]
fn to_the_end_is_asked_for_with_no_end() {
    let app = transcribing();
    app.hears(&[(100.0, "Said before it."), (500.0, "Said near the end.")]);
    let vod = app.file("Ten minutes.mp4", 10.0);
    let asked = app.ask(vod, 300.0, None).unwrap();
    assert_eq!(asked["end"], Value::Null);
    app.settled(vod);
    assert_eq!(app.lines(vod), lines(&[(500.0, "Said near the end.")]));
    assert_eq!(app.stretches(vod), [(300.0, None, Status::Done)]);
}

/// VOD `vod`, ten minutes, all of it asked for, saying a line in its first
/// minute and one at 5:00; the worker held at `gate` once it has written
/// the first minute.
fn held_from_start(app: &TestApp, vod: i64, gate: &Gate) -> i64 {
    app.hears(&[(10.0, "The Eagle has landed."), (300.0, "Said later on.")]);
    app.worker().holds(gate);
    app.ask(vod, 0.0, None).unwrap();
    app.held(vod, gate);
    vod
}

/// `held_from_start`, of a site's VOD, its whole audio downloaded for it.
fn held_site_vod(app: &TestApp, gate: &Gate) -> i64 {
    held_from_start(app, app.add_site_vod("youtube", "noa29qsTc4g", "Day 3", 600.0).id, gate)
}

/// The whole audio downloaded for VOD `vod`, if it's there.
fn downloaded(app: &TestApp, vod: i64) -> Option<PathBuf> {
    app.db().audio_path(vod).unwrap().map(PathBuf::from).filter(|p| p.is_file())
}

/// vods.rs `pause_vod`: "Stops a VOD's requests, keeping their
/// partial downloads and transcripts."; e2e vod-actions.mjs's header:
/// "Pause while it transcribes (it stands)". The one running and the one
/// waiting both stop. Moves up worker.rs's
/// `a_pause_keeps_the_request_and_its_work`.
#[test]
fn a_pause_stops_the_requests_and_keeps_the_download_and_lines_so_far() {
    let app = transcribing();
    let gate = Gate::new();
    let vod = held_site_vod(&app, &gate);
    app.waiting(vod, 300.0, 360.0);
    app.on("pause_vod", vod);
    let paused = app.settled(vod);
    assert_eq!(paused.status, Status::Paused);
    let requests: Vec<_> = app.requests(vod).into_iter().map(|s| (s.start, s.end, s.status)).collect();
    assert_eq!(requests, [(0.0, None, Status::Paused), (300.0, Some(360.0), Status::Paused)], "they stand");
    assert_eq!(app.lines(vod), lines(&[(10.0, "The Eagle has landed.")]));
    assert!(downloaded(&app, vod).is_some(), "its download is kept");
}

/// vods.rs `resume_vod`; e2e vod-actions.mjs's header: "Resume (it
/// finishes)".
#[test]
fn resume_finishes_what_was_paused() {
    let app = transcribing();
    let gate = Gate::new();
    let vod = held_site_vod(&app, &gate);
    app.on("pause_vod", vod);
    app.settled(vod);
    gate.open();
    app.on("resume_vod", vod);
    let done = app.settled(vod);
    assert_eq!((done.status, done.transcribed), (Status::Done, Transcribed::All));
    assert_eq!(app.lines(vod), lines(&[(10.0, "The Eagle has landed."), (300.0, "Said later on.")]));
    assert_eq!(app.requests(vod), []);
}

/// vods.rs `cancel_vod`: "Ends a VOD's requests, keeping the lines
/// they wrote"; 0.6.0 Fixes: "Stopping a transcription keeps its lines."
/// The one running and the one waiting both end.
/// Moves up worker.rs's `a_cancel_keeps_the_lines_so_far_and_lets_the_audio_go`.
#[test]
fn a_cancel_keeps_the_lines_so_far() {
    let app = transcribing();
    let gate = Gate::new();
    let vod = held_site_vod(&app, &gate);
    app.waiting(vod, 300.0, 360.0);
    app.on("cancel_vod", vod);
    let stopped = app.settled(vod);
    assert_eq!((stopped.status, stopped.transcribed, stopped.error), (Status::None, Transcribed::Some, None));
    assert_eq!(app.lines(vod), lines(&[(10.0, "The Eagle has landed.")]));
    assert_eq!(app.requests(vod), [], "nothing is asked any more");
    let [(start, _, done)] = app.stretches(vod).try_into().unwrap();
    assert_eq!((start, done), (0.0, Status::Done), "done as far as it reached");
}

/// e2e vod-actions.mjs's header: "Cancel at once (before a line, it's as
/// if never asked)". Held while it downloads, before any line. Moves up
/// worker.rs's `a_cancel_before_any_line_leaves_nothing_asked`.
#[test]
fn a_cancel_before_any_line_is_as_if_never_asked() {
    let app = transcribing();
    app.hears(&[(10.0, "The Eagle has landed.")]);
    let vod = app.add_site_vod("youtube", "noa29qsTc4g", "Day 3", 600.0).id;
    let gate = Gate::new();
    app.yt_dlp.holds(&gate);
    app.ask(vod, 0.0, None).unwrap();
    gate.reached();
    app.on("cancel_vod", vod);
    let stopped = app.settled(vod);
    assert_eq!((stopped.status, stopped.transcribed, stopped.error), (Status::None, Transcribed::None, None));
    assert_eq!(app.stretches(vod), []);
    assert_eq!(app.lines(vod), []);
}

/// vods.rs `cancel_vod`: "Retry then asks for the rest"; `requeue`:
/// "With no request at all and some of it not transcribed, asks for each
/// part that isn't."
#[test]
fn retry_after_a_cancel_asks_for_the_rest() {
    let app = transcribing();
    let gate = Gate::new();
    // A file, read where it is: the worker hears the rest in the VOD's own
    // seconds, where a section downloaded of a site's VOD has its own 0.
    let vod = held_from_start(&app, app.file("Ten minutes.mp4", 10.0), &gate);
    app.on("cancel_vod", vod);
    app.settled(vod);
    gate.open();
    app.on("retry_vod", vod);
    let done = app.settled(vod);
    assert_eq!((done.status, done.transcribed), (Status::Done, Transcribed::All));
    assert_eq!(app.lines(vod), lines(&[(10.0, "The Eagle has landed."), (300.0, "Said later on.")]));
    assert_eq!(app.stretches(vod), [(0.0, None, Status::Done)]);
}

/// vods.rs `requeue` (Retry's): "Puts VOD `id`'s requests in one of
/// `which` (paused, failed) back in their queues, at whichever stage each
/// needs next": a paused one whose audio is downloaded waits to be
/// transcribed, a failed download waits to download again.
#[test]
fn retry_puts_paused_and_failed_requests_back_at_the_stage_each_needs() {
    let app = transcribing();
    let gate = Gate::new();
    let paused = held_site_vod(&app, &gate);
    app.on("pause_vod", paused);
    app.settled(paused);
    let failed = app.add_site_vod("twitch", "2901646294", "Day 4", 600.0);
    app.yt_dlp.refuses(&failed.info.url);
    app.ask(failed.id, 0.0, None).unwrap();
    assert_eq!(app.settled(failed.id).status, Status::Error);
    // Nothing starts meanwhile, so each is seen where Retry put it.
    let state = app.state();
    let (_held, _) = state.worker.hold_starts();
    app.on("retry_vod", paused);
    app.on("retry_vod", failed.id);
    let [paused] = app.requests(paused).try_into().unwrap();
    let [failed] = app.requests(failed.id).try_into().unwrap();
    assert_eq!((paused.status, failed.status), (Status::Ready, Status::Queued));
    assert_eq!(failed.error, None);
}

/// vods.rs `requeue` (Retry's), "back in their queues, at whichever stage
/// each needs next": a paused request takes up where it stopped, its
/// progress kept, and a failed one starts over, at 0 (decided for 0.7.4).
#[test]
fn retry_keeps_a_paused_requests_progress_and_starts_a_failed_one_at_0() {
    let app = transcribing();
    let gate = Gate::new();
    let paused = held_site_vod(&app, &gate);
    app.on("pause_vod", paused);
    app.settled(paused);
    let [before] = app.requests(paused).try_into().unwrap();
    assert!(before.progress > 0.0, "paused at {}", before.progress);
    let failed = app.add_site_vod("twitch", "2901646294", "Day 4", 600.0);
    app.yt_dlp.refuses(&failed.info.url);
    app.ask(failed.id, 0.0, None).unwrap();
    assert_eq!(app.settled(failed.id).status, Status::Error);
    // Nothing starts meanwhile, so each is seen as Retry left it.
    let state = app.state();
    let (_held, _) = state.worker.hold_starts();
    app.on("retry_vod", paused);
    app.on("retry_vod", failed.id);
    let [paused] = app.requests(paused).try_into().unwrap();
    let [failed] = app.requests(failed.id).try_into().unwrap();
    assert_eq!((paused.progress, failed.progress), (before.progress, 0.0));
}

/// vods.rs `pause_vod`: "Stops a VOD's requests": those running or
/// waiting; a failed one isn't, and is left as it is, its error kept
/// (decided for 0.7.4). Paused beside another of its requests, being
/// transcribed.
#[test]
fn a_pause_leaves_failed_requests_alone_their_errors_kept() {
    let app = transcribing();
    let vod = app.file("Ten minutes.mp4", 10.0);
    app.worker().fails_at(30.0, "Error: the model couldn't be read");
    app.ask(vod, 0.0, Some(60.0)).unwrap();
    assert_eq!(app.settled(vod).status, Status::Error);
    let [failed] = app.requests(vod).try_into().unwrap();
    assert!(failed.error.is_some());
    // The worker works again.
    app.worker().works();
    let gate = Gate::new();
    app.worker().holds(&gate);
    app.ask(vod, 300.0, Some(420.0)).unwrap();
    app.held(vod, &gate);
    app.on("pause_vod", vod);
    app.settled(vod);
    let requests = app.requests(vod);
    assert_eq!(requests.iter().map(|s| s.status).collect::<Vec<_>>(), [Status::Error, Status::Paused]);
    assert_eq!(requests[0].error, failed.error, "its error went");
}

/// A VOD and a request of it, asked for and waiting for the transcriber,
/// which isn't installed: for the commands that take the queue
/// (`took_the_library_first`).
fn one_asked() -> (TestApp, i64, i64) {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 600.0).id;
    let request = {
        let state = app.state();
        let (_held, _) = state.worker.hold_starts();
        app.awaits_model();
        let asked = app.invoke("transcribe_stretch", json!({ "vodId": vod, "start": 0.0, "end": null }));
        asked.unwrap()["id"].as_i64().unwrap()
    };
    app.ready(request);
    (app, vod, request)
}

/// Pause takes the library before the queue, as an erasure does, so Pause
/// beside another VOD's erasure can't wait for it for good (worker.rs
/// `control`: "the library's lock before the queue's, everywhere").
#[test]
fn a_pause_takes_the_library_before_the_queue() {
    let (app, vod, _) = one_asked();
    let pause = move |app: AppHandle| tauri::async_runtime::block_on(pause_vod(app.clone(), app.state(), vod));
    let (first, paused) = took_the_library_first(&app, pause);
    assert_eq!(paused, Ok(()));
    assert!(first, "the queue taken before the library");
}

/// Stop takes the library before the queue, as an erasure does (worker.rs
/// `control`: "the library's lock before the queue's, everywhere").
#[test]
fn a_stop_takes_the_library_before_the_queue() {
    let (app, vod, _) = one_asked();
    let stop = move |app: AppHandle| tauri::async_runtime::block_on(cancel_vod(app.clone(), app.state(), vod));
    let (first, stopped) = took_the_library_first(&app, stop);
    assert_eq!(stopped, Ok(()));
    assert!(first, "the queue taken before the library");
}

/// The transcript's Stop takes the library before the queue, as an erasure
/// does (worker.rs `control`: "the library's lock before the queue's,
/// everywhere").
#[test]
fn the_transcripts_stop_takes_the_library_before_the_queue() {
    let (app, _, request) = one_asked();
    let stop = move |app: AppHandle| tauri::async_runtime::block_on(cancel_stretch(app.clone(), app.state(), request));
    let (first, stopped) = took_the_library_first(&app, stop);
    assert_eq!(stopped, Ok(()));
    assert!(first, "the queue taken before the library");
}

/// vods.rs `cancel_stretch`: "Ends request `id` alone (the
/// transcript's Stop), keeping the lines it wrote"; 0.6.0: "The transcript
/// marks untranscribed parts." ("… with Stop"). The VOD's other request goes on.
#[test]
fn the_transcripts_stop_ends_its_request_alone() {
    let app = transcribing();
    app.hears(&[(10.0, "In the first minute."), (100.0, "In the second minute."), (320.0, "In the other part.")]);
    let vod = app.file("Ten minutes.mp4", 10.0);
    let gate = Gate::new();
    app.worker().holds(&gate);
    let stopped = app.ask(vod, 0.0, Some(180.0)).unwrap()["id"].as_i64().unwrap();
    app.held(vod, &gate);
    app.ask(vod, 300.0, Some(360.0)).unwrap();
    app.worker().holds(&open_gate());
    app.on("cancel_stretch", stopped);
    app.settled(vod);
    assert_eq!(app.lines(vod), lines(&[(10.0, "In the first minute."), (320.0, "In the other part.")]));
    let stretches = app.stretches(vod);
    assert_eq!(stretches.len(), 2, "{stretches:?}");
    assert_eq!((stretches[0].0, stretches[0].2), (0.0, Status::Done), "kept as far as it reached");
    assert!(stretches[0].1.is_some_and(|end| end < 100.0), "{stretches:?}");
    assert_eq!(stretches[1], (300.0, Some(360.0), Status::Done));
}

/// worker.rs's `a_cancel_of_a_stretch_already_done_changes_nothing`, its
/// comment: "Only requests are ended: a done stretch is the record of
/// what's transcribed"; worker.rs `cancel`: "A stretch already done
/// isn't a request: it's left as it is."
#[test]
fn a_cancel_of_a_stretch_already_done_changes_nothing() {
    let app = transcribing();
    app.hears(&[(150.0, "Said inside it.")]);
    let vod = app.file("Ten minutes.mp4", 10.0);
    app.ask(vod, 120.0, Some(180.0)).unwrap();
    app.settled(vod);
    let done = app.db().stretches(vod).unwrap();
    app.on("cancel_stretch", done[0].id);
    assert_eq!(app.db().stretches(vod).unwrap(), done);
    assert_eq!(app.lines(vod), lines(&[(150.0, "Said inside it.")]));
}

/// vods.rs `retranscribe_vod`: "a request for all of it, whose lines
/// replace the old ones as they come"; e2e vod-actions.mjs's header: "then
/// Transcribe again, after asking (it's transcribed anew)". Held after its
/// first minute, that minute's lines are the new ones and the rest the old.
#[test]
fn transcribe_again_replaces_the_lines_as_they_come() {
    let app = transcribing();
    app.hears(&[(10.0, "The old start."), (300.0, "The old later part.")]);
    let vod = app.file("Ten minutes.mp4", 10.0);
    app.ask(vod, 0.0, None).unwrap();
    app.settled(vod);
    app.hears(&[(10.0, "The new start."), (300.0, "The new later part.")]);
    let gate = Gate::new();
    app.worker().holds(&gate);
    app.on("retranscribe_vod", vod);
    app.held(vod, &gate);
    assert_eq!(app.lines(vod), lines(&[(10.0, "The new start."), (300.0, "The old later part.")]));
    gate.open();
    let done = app.settled(vod);
    assert_eq!((done.status, done.transcribed), (Status::Done, Transcribed::All));
    assert_eq!(app.lines(vod), lines(&[(10.0, "The new start."), (300.0, "The new later part.")]));
    assert_eq!(app.stretches(vod), [(0.0, None, Status::Done)]);
}

/// vods.rs `retranscribe_vod`: "(a failed request it replaces goes …)".
#[test]
fn transcribe_again_takes_the_place_of_a_failed_request() {
    let app = transcribing();
    app.hears(&[(10.0, "The Eagle has landed.")]);
    let vod = app.file("Ten minutes.mp4", 10.0);
    app.worker().fails_at(200.0, "Error: the model couldn't be read");
    app.ask(vod, 0.0, None).unwrap();
    let failed = app.settled(vod);
    assert_eq!(failed.status, Status::Error);
    // The worker works again.
    app.worker().works();
    app.on("retranscribe_vod", vod);
    assert!(app.requests(vod).iter().all(|s| s.status != Status::Error), "the failed request is gone");
    let done = app.settled(vod);
    assert_eq!((done.status, done.transcribed, done.error), (Status::Done, Transcribed::All, None));
    assert_eq!(app.stretches(vod), [(0.0, None, Status::Done)]);
}

/// vods.rs `retranscribe_vod`: "Transcribes a finished VOD again",
/// and its answer otherwise: "Only finished VODs can be transcribed
/// again." One being transcribed, or paused, is left as it is.
#[test]
fn only_a_finished_vod_is_transcribed_again() {
    let app = transcribing();
    let gate = Gate::new();
    let vod = held_from_start(&app, app.file("Ten minutes.mp4", 10.0), &gate);
    for (unfinished, cmd) in [(Status::Transcribing, None), (Status::Paused, Some("pause_vod"))] {
        if let Some(cmd) = cmd {
            app.on(cmd, vod);
            app.settled(vod);
        }
        let before = app.requests(vod);
        assert_eq!(app.vod(vod).status, unfinished);
        let answer = app.invoke("retranscribe_vod", json!({ "id": vod })).unwrap_err();
        assert_eq!(answer, "Only finished VODs can be transcribed again.");
        assert_eq!(app.requests(vod), before);
    }
}

/// vods.rs `retranscribe_vod`: "With `outdated`, only the parts transcribed
/// by a model this version no longer uses, each a request." The first
/// minute was transcribed before models were recorded; the rest by this
/// version's.
#[test]
fn transcribing_whats_outdated_asks_only_for_the_parts_an_older_model_made() {
    let app = transcribing();
    app.hears(&[(10.0, "The old start."), (300.0, "The kept later part.")]);
    let vod = app.file("Ten minutes.mp4", 10.0);
    app.ask(vod, 60.0, None).unwrap();
    app.settled(vod);
    {
        let mut db = app.db();
        vodscribe_core::testkit::library::says(&mut db, vod, said(10.0, "The old start."));
        // Done as it's asked for, in one go, so the queue never sees it waiting.
        db.atomically(|db| db.finish_stretch(db.request(vod, 0.0, Some(60.0))?.id)).unwrap();
    }
    assert!(app.vod(vod).outdated);
    app.hears(&[(10.0, "The new start."), (300.0, "The new later part.")]);
    let gate = Gate::new();
    app.worker().holds(&gate);
    app.invoke("retranscribe_vod", json!({ "id": vod, "outdated": true })).unwrap();
    let asked: Vec<_> = app.requests(vod).iter().map(|s| (s.start, s.end)).collect();
    assert_eq!(asked, [(0.0, Some(60.0))]);
    gate.open();
    app.settled(vod);
    assert_eq!(app.lines(vod), lines(&[(10.0, "The new start."), (300.0, "The kept later part.")]));
    assert!(!app.vod(vod).outdated);
}

/// vods.rs `transcript_stretches`: "VOD `vod_id`'s stretches,
/// transcribed and asked for, in time order."
#[test]
fn a_vods_stretches_are_listed_in_time_order() {
    let app = transcribing();
    let vod = app.file("Ten minutes.mp4", 10.0);
    app.ask(vod, 400.0, Some(460.0)).unwrap();
    app.settled(vod);
    let gate = Gate::new();
    app.worker().holds(&gate);
    app.ask(vod, 300.0, Some(420.0)).unwrap();
    app.held(vod, &gate);
    app.ask(vod, 100.0, Some(160.0)).unwrap();
    let listed = app.stretches(vod);
    let starts: Vec<f64> = listed.iter().map(|s| s.0).collect();
    assert_eq!(starts, [100.0, 300.0, 400.0], "{listed:?}");
    assert_eq!(listed[1].2, Status::Transcribing);
}

/// 0.3.0 Fixes: "Stop, Pause and Remove could miss a VOD that had just
/// started transcribing." Its first minute out, the worker is held: Pause
/// and Stop each reach it, and it doesn't carry on. (Remove is removing.rs's.)
#[test]
fn a_pause_or_stop_reaches_a_vod_that_just_started_transcribing() {
    for (cmd, ends_as) in [("pause_vod", Status::Paused), ("cancel_vod", Status::None)] {
        let app = transcribing();
        app.hears(&[(10.0, "The Eagle has landed."), (100.0, "Said later on.")]);
        let vod = app.file("Ten minutes.mp4", 10.0);
        let gate = Gate::new();
        app.worker().holds(&gate);
        app.ask(vod, 0.0, None).unwrap();
        app.held(vod, &gate);
        app.on(cmd, vod);
        assert_eq!(app.settled(vod).status, ends_as, "{cmd}");
        assert_eq!(app.lines(vod), lines(&[(10.0, "The Eagle has landed.")]), "{cmd}");
    }
}

/// 0.6.0: "Transcribe works on picked VODs." ("… a click asks for them
/// all, transcribed one after another in the order you picked them"): the
/// page asks for each in that order (bulk.ts), and each is transcribed in
/// turn, the next only once the one before is done.
#[test]
fn transcribed_vods_one_after_another_in_the_order_picked() {
    let app = transcribing();
    app.hears(&[(10.0, "The Eagle has landed.")]);
    let [a, b, c] = ["A.mp4", "B.mp4", "C.mp4"].map(|name| app.file(name, 2.0));
    let picked = [c, a, b];
    let mut gate = Gate::new();
    app.worker().holds(&gate);
    for vod in picked {
        app.ask(vod, 0.0, None).unwrap();
    }
    for (i, &vod) in picked.iter().enumerate() {
        app.held(vod, &gate);
        let others: Vec<i64> = picked.iter().copied().filter(|v| *v != vod).collect();
        assert!(others.iter().all(|v| !app.transcribing(*v)), "VOD {vod} transcribed alone");
        assert!(picked[..i].iter().all(|v| app.vod(*v).transcribed == Transcribed::All), "those before it done");
        let next = Gate::new();
        app.worker().holds(&next);
        std::mem::replace(&mut gate, next).open();
    }
    gate.open();
    for vod in picked {
        assert_eq!(app.settled(vod).transcribed, Transcribed::All);
    }
}

/// worker.rs `cancel`: "if it asked for all of the VOD, so does a partly
/// downloaded video where downloading it is part of transcribing …; a video
/// kept whole, or downloaded on request (videos.rs), stays"; Keep video
/// (videos.rs `keep_video`) on a site without its own player. Moves up
/// worker.rs's `a_cancel_keeps_a_video_downloaded_on_request`.
#[test]
fn a_cancel_keeps_a_video_downloaded_on_request() {
    let app = transcribing();
    app.hears(&[(10.0, "The Eagle has landed.")]);
    let vod = app.add_site_vod("rumble", "v5abcd", "Day 3", 600.0).id;
    app.on("keep_video", vod);
    eventually("its video downloaded", || app.vod(vod).media);
    let video = app.db().media_path(vod).unwrap().unwrap();
    let gate = Gate::new();
    app.worker().holds(&gate);
    app.ask(vod, 0.0, None).unwrap();
    app.held(vod, &gate);
    app.on("cancel_vod", vod);
    assert_eq!(app.settled(vod).status, Status::None);
    assert!(Path::new(&video).is_file(), "its video stays");
    assert_eq!(app.db().media_path(vod).unwrap(), Some(video));
}

/// Transcribe pressed in edit `edit`'s transcript, for all it plays
/// (`transcribe_edit`).
fn transcribe_edit(app: &TestApp, edit: i64) {
    app.awaits_model();
    app.invoke("transcribe_edit", json!({ "id": edit })).unwrap();
}

/// Transcribe in an edit transcribes what the edit plays and no more of its
/// VOD (vods.rs `transcribe_edit`: "Only what the pieces play is asked for,
/// not the VOD around it").
#[test]
fn an_edit_transcribed_has_only_what_it_plays_of_its_vod_transcribed() {
    let app = transcribing();
    app.hears(&[(10.0, "Said before it."), (330.0, "Said in the edit."), (500.0, "Said after it.")]);
    let vod = app.file("Ten minutes.mp4", 10.0);
    let edit = app.edit_of(&[(vod, 300.0, 360.0)]);
    transcribe_edit(&app, edit);
    app.settled(vod);
    assert_eq!(app.lines(vod), lines(&[(330.0, "Said in the edit.")]));
    assert_eq!(app.stretches(vod), [(300.0, Some(360.0), Status::Done)]);
    let shown = app.invoke("edit_lines", json!({ "id": edit })).unwrap();
    assert_eq!(shown[0]["text"], json!("Said in the edit."));
}

/// A part of what an edit plays can be asked for alone, from its row in the
/// edit's transcript (vods.rs `transcribe_edit`: "with `vod_id`, `start` and
/// `end` ..., what it plays of that stretch").
#[test]
fn a_part_of_an_edit_is_transcribed_alone() {
    let app = transcribing();
    app.hears(&[(330.0, "Said in the edit.")]);
    let vod = app.file("Ten minutes.mp4", 10.0);
    let edit = app.edit_of(&[(vod, 0.0, 60.0), (vod, 300.0, 360.0)]);
    app.invoke("transcribe_edit", json!({ "id": edit, "vodId": vod, "start": 330.0, "end": 420.0 })).unwrap();
    app.settled(vod);
    assert_eq!(app.stretches(vod), [(330.0, Some(360.0), Status::Done)]);
}

/// A VOD removed can still be transcribed from an edit that uses it, though
/// not as a VOD (vods.rs `transcribe_edit`; `transcribe_stretch`).
#[test]
fn a_removed_vods_footage_an_edit_uses_is_transcribed_from_the_edit() {
    let app = transcribing();
    app.hears(&[(330.0, "Said in the edit.")]);
    let vod = app.file("Ten minutes.mp4", 10.0);
    let edit = app.edit_of(&[(vod, 300.0, 360.0)]);
    app.invoke("delete_vod", json!({ "id": vod })).unwrap();
    assert!(app.ask(vod, 300.0, Some(360.0)).is_err(), "asked as a VOD of the list");
    transcribe_edit(&app, edit);
    app.settled(vod);
    assert_eq!(app.lines(vod), lines(&[(330.0, "Said in the edit.")]));
}

/// The same stretch asked from its VOD and from an edit is transcribed once:
/// the edit's request ends with nothing to do (worker.rs `ended_as_met`).
#[test]
fn a_stretch_asked_from_a_vod_and_an_edit_is_transcribed_once() {
    let app = transcribing();
    app.hears(&[(330.0, "Said in the edit.")]);
    let vod = app.file("Ten minutes.mp4", 10.0);
    let edit = app.edit_of(&[(vod, 300.0, 360.0)]);
    let gate = Gate::new();
    app.worker().holds(&gate);
    {
        // The edit's asked first, then the VOD's, ahead of it.
        let state = app.state();
        let (_held, _) = state.worker.hold_starts();
        transcribe_edit(&app, edit);
        let own = app.asked(vod, 300.0, Some(360.0));
        app.db().keep_place_first(Queue::Transcribe, own);
    }
    app.held(vod, &gate);
    // What a second transcription of it would hear.
    app.hears(&[(330.0, "Said again.")]);
    gate.open();
    app.settled(vod);
    assert_eq!(app.requests(vod), []);
    assert_eq!(app.stretches(vod), [(300.0, Some(360.0), Status::Done)]);
    assert_eq!(app.lines(vod), lines(&[(330.0, "Said in the edit.")]));
}

/// An edit's parts are transcribed in the order asked, before a VOD asked
/// for after them: each is made ready while the one before is transcribed
/// (core stretches.rs `next_stretch`).
#[test]
fn an_edits_parts_go_before_a_vod_asked_for_after_them() {
    let app = transcribing();
    let vod = app.file("Ten minutes.mp4", 10.0);
    let after = app.file("Day 4.mp4", 10.0);
    let edit = app.edit_of(&[(vod, 0.0, 120.0), (vod, 200.0, 260.0), (vod, 300.0, 360.0)]);
    let gate = Gate::new();
    app.worker().holds(&gate);
    transcribe_edit(&app, edit);
    app.asked(after, 0.0, None);
    app.held(vod, &gate);
    let parts: Vec<i64> = app.requests(vod).iter().map(|s| s.id).collect();
    app.ready(parts[1]);
    app.ready(parts[2]);
    assert_eq!(app.vod(after).status, Status::Queued, "it's ahead of the edit's parts");
}

/// A site's VOD, ten minutes, 5:00 to 7:00 of it asked for from an edit,
/// its section downloaded, and the site refusing any download from then on;
/// the worker held at `gate`, the first minute's line written. The VOD's id
/// and the edit's.
fn held_section(app: &TestApp, gate: &Gate) -> (i64, i64) {
    app.hears(&[(310.0, "The Eagle has landed."), (400.0, "Said later on.")]);
    let vod = app.add_site_vod("youtube", "noa29qsTc4g", "Day 3", 600.0);
    let edit = app.edit_of(&[(vod.id, 300.0, 420.0)]);
    app.worker().holds(gate);
    transcribe_edit(app, edit);
    app.held(vod.id, gate);
    app.yt_dlp.refuses(&vod.info.url);
    (vod.id, edit)
}

/// An edit's paused part goes on from the audio it has, with its site
/// refusing or no network, on Resume in the VOD's row (vods.rs
/// `requeue_request`: "the transcriber's if its audio is here, so it goes on
/// with no site to ask").
#[test]
fn an_edits_part_resumed_uses_the_audio_it_has() {
    let app = transcribing();
    let gate = Gate::new();
    let (vod, _) = held_section(&app, &gate);
    app.on("pause_vod", vod);
    app.settled(vod);
    gate.open();
    app.on("resume_vod", vod);
    assert_eq!(app.settled(vod).error, None);
    assert_eq!(app.stretches(vod), [(300.0, Some(420.0), Status::Done)]);
    assert_eq!(app.lines(vod), lines(&[(310.0, "The Eagle has landed."), (400.0, "Said later on.")]));
}

/// An edit's failed part goes on from the audio it has too, on Try again in
/// the edit's transcript (vods.rs `transcribe_edit`: "Its own requests there
/// that were paused or failed go on again").
#[test]
fn an_edits_failed_part_tried_again_uses_the_audio_it_has() {
    let app = transcribing();
    app.hears(&[(310.0, "The Eagle has landed.")]);
    let vod = app.add_site_vod("youtube", "noa29qsTc4g", "Day 3", 600.0);
    let edit = app.edit_of(&[(vod.id, 300.0, 420.0)]);
    app.worker().fails_at(0.0, "Error: the model couldn't be read");
    transcribe_edit(&app, edit);
    assert_eq!(app.settled(vod.id).status, Status::Error);
    app.yt_dlp.refuses(&vod.info.url);
    app.worker().works();
    transcribe_edit(&app, edit);
    assert_eq!(app.settled(vod.id).error, None);
    assert_eq!(app.stretches(vod.id), [(300.0, Some(420.0), Status::Done)]);
    assert_eq!(app.lines(vod.id), lines(&[(310.0, "The Eagle has landed.")]));
}

/// An edit's paused part that its VOD's own transcription then does ends:
/// nothing would show it any more (worker.rs `end_others_met`: "a paused or
/// failed one too, which no stage would take up to find out").
#[test]
fn an_edits_paused_part_ends_once_its_vod_is_transcribed() {
    let app = transcribing();
    app.hears(&[(330.0, "Said in the edit.")]);
    let vod = app.file("Ten minutes.mp4", 10.0);
    let edit = app.edit_of(&[(vod, 300.0, 360.0)]);
    {
        let state = app.state();
        let (_held, _) = state.worker.hold_starts();
        transcribe_edit(&app, edit);
        app.on("pause_vod", vod);
        app.asked(vod, 0.0, None);
    }
    eventually("nothing asked any more", || app.requests(vod).is_empty());
    assert_eq!(app.vod(vod).status, Status::Done);
    assert_eq!(app.lines(vod), lines(&[(330.0, "Said in the edit.")]));
}

/// An edit's paused part whose piece was taken out of it is ended at the next
/// start, and one it still plays is kept (vods.rs `end_unlisted_requests`:
/// "its paused or failed ones of what it no longer plays").
#[test]
fn an_edits_paused_part_it_no_longer_plays_is_ended_at_the_next_start() {
    let app = TestApp::new();
    let vod = app.file("Ten minutes.mp4", 10.0);
    let edit = app.edit_of(&[(vod, 100.0, 160.0), (vod, 300.0, 360.0)]);
    {
        let state = app.state();
        let (_held, _) = state.worker.hold_starts();
        transcribe_edit(&app, edit);
        app.on("pause_vod", vod);
    }
    let shown = app.invoke("get_edit", json!({ "id": edit })).unwrap();
    app.invoke("remove_piece", json!({ "id": shown["pieces"][0]["id"] })).unwrap();
    assert_eq!(app.requests(vod).len(), 2, "ended before an undo could bring it back");
    let app = TestApp::on(app.quit());
    let left: Vec<_> = app.requests(vod).iter().map(|s| (s.start, s.status)).collect();
    assert_eq!(left, [(300.0, Status::Paused)]);
}

/// Transcribing again only what's outdated leaves an edit's failed part of
/// the rest as it is (vods.rs `retranscribe_vod`: "an edit's failed one of
/// another part stays").
#[test]
fn transcribing_whats_outdated_leaves_an_edits_failed_part_elsewhere() {
    let app = TestApp::new();
    let vod = app.file("Ten minutes.mp4", 10.0);
    let edit = app.edit_of(&[(vod, 30.0, 50.0), (vod, 300.0, 360.0)]);
    let state = app.state();
    let (_held, _) = state.worker.hold_starts();
    transcribe_edit(&app, edit);
    for request in app.requests(vod) {
        app.db().set_stretch_status(request.id, Status::Error, 0.0, Some("It failed.")).unwrap();
    }
    {
        // The first minute transcribed before models were recorded.
        let mut db = app.db();
        vodscribe_core::testkit::library::says(&mut db, vod, said(10.0, "The old start."));
        db.atomically(|db| db.finish_stretch(db.request(vod, 0.0, Some(60.0))?.id)).unwrap();
    }
    app.invoke("retranscribe_vod", json!({ "id": vod, "outdated": true })).unwrap();
    let asked: Vec<_> = app.requests(vod).iter().map(|s| (s.start, s.asked_by)).collect();
    assert_eq!(asked, [(300.0, Some(edit)), (0.0, None)]);
}

/// What an edit's transcript reads of its VODs says which requests are the
/// edit's own (vods.rs `EditStretches::mine`: "The ids of the requests among
/// them asked from this edit").
#[test]
fn an_edits_transcript_tells_its_own_requests_from_its_vods() {
    let app = TestApp::new();
    let vod = app.file("Ten minutes.mp4", 10.0);
    let edit = app.edit_of(&[(vod, 0.0, 60.0), (vod, 300.0, 360.0)]);
    app.asked(vod, 0.0, Some(60.0));
    transcribe_edit(&app, edit);
    let read = app.invoke("edit_stretches", json!({ "id": edit })).unwrap();
    let vods = read.as_array().unwrap();
    assert_eq!(vods.len(), 1, "a VOD it plays twice is read once: {read}");
    assert_eq!(vods[0]["vod_id"], json!(vod));
    let requests = app.requests(vod);
    let whose: Vec<_> = requests.iter().map(|s| (s.start, s.asked_by)).collect();
    assert_eq!(whose, [(0.0, None), (300.0, Some(edit))]);
    assert_eq!(vods[0]["stretches"].as_array().unwrap().len(), 2, "{read}");
    assert_eq!(vods[0]["mine"], json!([requests[1].id]));
}

/// An edit deleted ends the transcription started from it, keeping its lines
/// so far, and not its VOD's (edits.rs `delete_edit`: "the transcription
/// started from it ends, its lines so far kept").
#[test]
fn deleting_an_edit_ends_its_transcription_keeping_its_lines_and_not_the_vods() {
    let app = transcribing();
    app.hears(&[(10.0, "The Eagle has landed.")]);
    let vod = app.file("Ten minutes.mp4", 10.0);
    let edit = app.edit_of(&[(vod, 0.0, 180.0), (vod, 200.0, 260.0)]);
    let gate = Gate::new();
    app.worker().holds(&gate);
    transcribe_edit(&app, edit);
    app.held(vod, &gate);
    let vods = app.asked(vod, 400.0, Some(460.0));
    app.on("delete_edit", edit);
    eventually("the edit's requests ended", || app.requests(vod).iter().all(|s| s.id == vods));
    gate.open();
    app.settled(vod);
    assert_eq!(app.lines(vod), lines(&[(10.0, "The Eagle has landed.")]));
    let stretches = app.stretches(vod);
    assert!(stretches.iter().all(|s| s.2 == Status::Done), "{stretches:?}");
    assert_eq!(stretches.last().map(|s| (s.0, s.1)), Some((400.0, Some(460.0))), "the VOD's own ended too");
    assert!(stretches.iter().all(|s| s.0 != 200.0), "what waited was transcribed: {stretches:?}");
}
