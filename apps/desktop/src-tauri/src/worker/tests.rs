//! The specs of `worker.rs`: the transcription queue, through the commands
//! as the page calls them and the state they leave, on the app's own queue
//! with the transcription worker faked (`TestApp::worker`). The commands'
//! own promises (Pause, Stop, Retry, Transcribe again) are vods.rs's
//! (vods/tests/transcribing.rs).

use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use vodscribe_core::stretches::Transcribed;
use vodscribe_core::testkit::tools::{fake, path_for};
use vodscribe_core::testkit::{Gate, Media, Stalled, eventually, said};

use super::*;
use crate::testkit::{TestApp, on_the_path};

/// The app with the transcription worker faked and its model installed, so
/// its queue transcribes what's asked: each file says what `hears` says.
fn transcribing() -> TestApp {
    let app = TestApp::new();
    app.worker();
    app
}

/// From now every file `app`'s worker is given says `words`, (second, text)
/// each, at the VOD's own seconds.
fn hears(app: &TestApp, words: &[(f64, &str)]) {
    app.worker().hears(words.iter().flat_map(|(at, text)| said(*at, text)).collect());
}

/// A file on this computer, `minutes` long, added: its id.
fn file(app: &TestApp, name: &str, minutes: f64) -> i64 {
    app.add_video_file(name, minutes * 60.0).id
}

/// A YouTube VOD ten minutes long, added: its id.
fn site_vod(app: &TestApp, id: &str) -> i64 {
    app.add_site_vod("youtube", id, "A talk", 600.0).id
}

/// Transcribe asked for `start`..`end` of VOD `vod` (`end` None: to its
/// end), as the page asks: the request's id.
fn ask(app: &TestApp, vod: i64, start: f64, end: Option<f64>) -> i64 {
    let asked = app.invoke("transcribe_stretch", json!({ "vodId": vod, "start": start, "end": end })).unwrap();
    asked["id"].as_i64().unwrap()
}

/// Command `cmd` (pause_vod, cancel_vod, cancel_stretch, …) on `id`, as the
/// page calls it.
fn on(app: &TestApp, cmd: &str, id: i64) {
    app.invoke(cmd, json!({ "id": id })).unwrap();
}

/// VOD `id` as the library has it.
fn vod(app: &TestApp, id: i64) -> Vod {
    app.db().vod(id).unwrap().unwrap()
}

/// VOD `id` once nothing of it waits or runs: transcribed, paused, stopped
/// or failed, and no stage still at work on a request of it (a stage says
/// how a request ended before it's done with the files: `cancel`).
fn settled(app: &TestApp, id: i64) -> Vod {
    eventually(&format!("VOD {id} settled"), || {
        // A request a stage has just finished is written anew, its row gone.
        let others = |stretch: i64| app.db().stretch(stretch).unwrap().is_some_and(|s| s.vod_id != id);
        !crate::vods::busy(vod(app, id).status) && running(app).into_iter().all(others)
    });
    vod(app, id)
}

/// VOD `id`'s lines, as (start, text).
fn lines(app: &TestApp, id: i64) -> Vec<(f64, String)> {
    app.db().lines(id).unwrap().into_iter().map(|l| (l.start, l.text)).collect()
}

/// Request `id` as the library has it.
fn request(app: &TestApp, id: i64) -> Stretch {
    app.db().stretch(id).unwrap().unwrap()
}

/// Waits till the worker transcribing VOD `id` is held at `gate`, its
/// first minute's lines written.
fn held(app: &TestApp, id: i64, gate: &Gate) {
    gate.reached();
    eventually("its first minute written", || app.db().requests(id).unwrap().iter().any(|s| s.reached.is_some()));
}

/// VOD `vod`, all of it asked for, its worker held at `gate` once it has
/// written its first minute.
fn held_from_start(app: &TestApp, vod: i64, gate: &Gate) {
    app.worker().holds(gate);
    ask(app, vod, 0.0, None);
    held(app, vod, gate);
}

/// The requests a stage is working on now.
fn running(app: &TestApp) -> Vec<i64> {
    let state = app.state();
    let (_held, running) = state.worker.hold_starts();
    running
}

/// Waits till request `id` has its audio and waits for the transcriber,
/// with no stage working on it.
fn ready(app: &TestApp, id: i64) {
    eventually("it waits to be transcribed", || {
        // The download stage marks it ready a moment before it lets go.
        !running(app).contains(&id) && request(app, id).status == Status::Ready
    });
}

/// The whole audio downloaded for VOD `id`, if it's there.
fn downloaded(app: &TestApp, id: i64) -> Option<PathBuf> {
    app.db().audio_path(id).unwrap().map(PathBuf::from).filter(|p| p.is_file())
}

/// Whether the library's work folder holds a file of VOD `id`'s.
fn has_work_files(app: &TestApp, id: i64) -> bool {
    pipeline::file_owners(&app.paths().work()).contains(&id)
}

/// What's said, as the lines it makes: (start, text).
fn said_lines(said: &[(f64, &str)]) -> Vec<(f64, String)> {
    said.iter().map(|(at, text)| (*at, text.to_string())).collect()
}

// Filling in.

/// 0.3.0: "Transcripts fill in steadily while they're made". Held after its
/// first minute, a transcription has written that minute's lines and none
/// of the rest yet.
#[test]
fn a_transcript_fills_in_while_it_is_made() {
    let app = transcribing();
    hears(&app, &[(10.0, "The Eagle has landed."), (300.0, "Said later on.")]);
    let vod = file(&app, "Ten minutes.mp4", 10.0);
    let gate = Gate::new();
    held_from_start(&app, vod, &gate);
    assert_eq!(lines(&app, vod), said_lines(&[(10.0, "The Eagle has landed.")]));
    assert_eq!(app.db().vod(vod).unwrap().unwrap().status, Status::Transcribing);
    gate.open();
    settled(&app, vod);
    assert_eq!(lines(&app, vod), said_lines(&[(10.0, "The Eagle has landed."), (300.0, "Said later on.")]));
}

/// 0.3.0: "pausing or quitting loses at most half a minute of work";
/// core pipeline.rs `transcribe`: "Picks up where it reached, so a paused or
/// interrupted job resumes." What the worker had said before a pause, or a
/// quit, is kept, not transcribed again: the worker now hears other words
/// there, and they don't come. (How much the worker says at a time is the
/// worker's own spec.)
#[test]
fn pausing_or_quitting_keeps_whats_transcribed_and_goes_on_after_it() {
    let before = [(10.0, "Said before the stop."), (40.0, "Said just after."), (300.0, "Said later on.")];
    let again = [(10.0, "Not said again."), (40.0, "Said just after."), (300.0, "Said later on.")];
    // Paused, then resumed.
    let app = transcribing();
    hears(&app, &before);
    let vod = file(&app, "Ten minutes.mp4", 10.0);
    let gate = Gate::new();
    held_from_start(&app, vod, &gate);
    on(&app, "pause_vod", vod);
    assert_eq!(settled(&app, vod).status, Status::Paused);
    hears(&app, &again);
    app.worker().works();
    on(&app, "resume_vod", vod);
    assert_eq!(settled(&app, vod).transcribed, Transcribed::All);
    let done = lines(&app, vod);
    assert_eq!(done.first(), Some(&(10.0, "Said before the stop.".into())), "paused: {done:?}");
    assert_eq!(done.last(), Some(&(300.0, "Said later on.".into())), "paused: {done:?}");
    // Quit, then started again.
    let app = transcribing();
    hears(&app, &before);
    let vod = file(&app, "Ten minutes.mp4", 10.0);
    let gate = Gate::new();
    held_from_start(&app, vod, &gate);
    let folder = app.quit();
    let start = Gate::new();
    folder.holds_worker_start(&start);
    let app = TestApp::on(folder);
    hears(&app, &again);
    start.open();
    assert_eq!(settled(&app, vod).transcribed, Transcribed::All);
    let done = lines(&app, vod);
    assert_eq!(done.first(), Some(&(10.0, "Said before the stop.".into())), "quit: {done:?}");
    assert_eq!(done.last(), Some(&(300.0, "Said later on.".into())), "quit: {done:?}");
}

/// worker.rs `reporter`: "The event says which request of which VOD, and
/// its progress within it." A stretch 2:00–4:00, paused after its first
/// minute, is half done: its progress is within it, not the VOD. The page
/// heard it start, naming the VOD and the request.
#[test]
fn a_requests_progress_is_within_it_and_the_page_hears_whose_it_is() {
    let app = transcribing();
    let vod = file(&app, "Ten minutes.mp4", 10.0);
    let gate = Gate::new();
    app.worker().holds(&gate);
    let id = ask(&app, vod, 120.0, Some(240.0));
    held(&app, vod, &gate);
    on(&app, "pause_vod", vod);
    settled(&app, vod);
    assert_eq!(request(&app, id).progress, 0.5);
    let heard = app.heard("vod-progress");
    assert_eq!(heard.first(), Some(&json!([vod, id, Status::Transcribing, 0.0])), "{heard:?}");
}

/// worker.rs `reporter`: "A transcription's come a few at once, then none
/// for a while: each is sent, or the page would go on showing the first."
/// Here all three minutes come at once.
#[test]
fn the_page_hears_each_step_of_a_transcription_though_they_come_together() {
    let app = transcribing();
    let vod = file(&app, "Three minutes.mp4", 3.0);
    ask(&app, vod, 0.0, None);
    settled(&app, vod);
    let heard = app.heard("vod-progress");
    let steps: Vec<f64> =
        heard.iter().filter(|e| e[2] == json!(Status::Transcribing)).map(|e| e[3].as_f64().unwrap()).collect();
    assert_eq!(steps, [0.0, 60.0 / 180.0, 120.0 / 180.0, 1.0]);
}

/// 0.6.0: "Adding a VOD doesn't transcribe it." ("its row says "Not
/// transcribed" until you click Transcribe there. One partly transcribed
/// says how much"): once a request is done, the page hears the VOD's row as
/// the library now has it, partly transcribed.
#[test]
fn the_page_hears_a_vods_row_once_its_request_is_done() {
    let app = transcribing();
    let vod = file(&app, "Ten minutes.mp4", 10.0);
    ask(&app, vod, 0.0, Some(60.0));
    let done = settled(&app, vod);
    assert_eq!(done.transcribed, Transcribed::Some);
    eventually("the page told of the row", || {
        let rows: Vec<Value> = app.heard("vod").into_iter().filter(|row| row["id"] == vod).collect();
        rows.last()
            .is_some_and(|row| row["status"] == json!(done.status) && row["transcribed"] == json!(done.transcribed))
    });
}

// The two stages.

/// worker.rs: "one downloads while the other transcribes, so a stretch can
/// download while another is transcribed." A site's VOD's audio comes while
/// a file is transcribed.
#[test]
fn a_stretch_downloads_while_another_is_transcribed() {
    let app = transcribing();
    let first = file(&app, "Ten minutes.mp4", 10.0);
    let other = site_vod(&app, "noa29qsTc4g");
    let gate = Gate::new();
    held_from_start(&app, first, &gate);
    let asked = ask(&app, other, 0.0, None);
    ready(&app, asked);
    assert!(downloaded(&app, other).is_some(), "its audio came");
    assert_eq!(vod(&app, first).status, Status::Transcribing, "still transcribed meanwhile");
    gate.open();
    assert_eq!(settled(&app, first).transcribed, Transcribed::All);
    assert_eq!(settled(&app, other).transcribed, Transcribed::All);
}

/// worker.rs: "Each stage runs one request (`stretches`) at a time". With
/// one request being transcribed, another whose audio is here waits; with
/// one downloading, another to download waits.
#[test]
fn each_stage_runs_one_request_at_a_time() {
    let app = transcribing();
    let first = file(&app, "Ten minutes.mp4", 10.0);
    let gate = Gate::new();
    held_from_start(&app, first, &gate);
    let second = ask(&app, file(&app, "Two minutes.mp4", 2.0), 0.0, None);
    ready(&app, second);
    let downloading = Gate::new();
    app.yt_dlp.holds(&downloading);
    let third = ask(&app, site_vod(&app, "noa29qsTc4g"), 0.0, None);
    downloading.reached();
    let fourth = ask(&app, app.add_site_vod("twitch", "2901646294", "Day 4", 600.0).id, 0.0, None);
    let statuses = [second, third, fourth].map(|id| request(&app, id).status);
    assert_eq!(statuses, [Status::Ready, Status::Downloading, Status::Queued]);
    assert!(!running(&app).contains(&fourth), "two downloads at once");
    downloading.open();
    gate.open();
}

/// worker.rs: "Each stage runs one request … at a time, in the order they
/// were asked for", not the library's: the VOD added last, asked for first,
/// downloads first. (The transcribing stage's order is the commands' too:
/// vods/tests/transcribing.rs `transcribed_vods_one_after_another_in_the_order_picked`.)
#[test]
fn downloads_go_in_the_order_they_were_asked_for() {
    let app = transcribing();
    let added_first = site_vod(&app, "noa29qsTc4g");
    let added_last = app.add_site_vod("twitch", "2901646294", "Day 4", 600.0).id;
    let downloading = Gate::new();
    app.yt_dlp.holds(&downloading);
    let (first, last) = {
        // Both asked before the queue looks.
        let state = app.state();
        let (_held, _) = state.worker.hold_starts();
        (ask(&app, added_last, 0.0, None), ask(&app, added_first, 0.0, None))
    };
    downloading.reached();
    assert_eq!([first, last].map(|id| request(&app, id).status), [Status::Downloading, Status::Queued]);
    downloading.open();
    assert_eq!(settled(&app, added_first).transcribed, Transcribed::All);
}

/// worker.rs `MAX_READY`: "How many downloaded requests may wait for the
/// transcriber before the downloader pauses, so finished audio doesn't pile
/// up on disk." Two wait; the third to download waits its turn till the
/// transcriber takes one.
#[test]
fn at_most_two_downloaded_requests_wait_for_the_transcriber() {
    let app = transcribing();
    let first = file(&app, "Ten minutes.mp4", 10.0);
    let gate = Gate::new();
    held_from_start(&app, first, &gate);
    let asked = ["A.mp4", "B.mp4", "C.mp4"].map(|name| ask(&app, file(&app, name, 2.0), 0.0, None));
    ready(&app, asked[0]);
    ready(&app, asked[1]);
    assert_eq!(request(&app, asked[2]).status, Status::Queued);
    assert!(!running(&app).contains(&asked[2]), "a third downloaded");
    // Their VODs before they run on: a request done is written anew, its row gone.
    let vods = asked.map(|id| request(&app, id).vod_id);
    gate.open();
    for vod_id in vods {
        assert_eq!(settled(&app, vod_id).transcribed, Transcribed::All);
    }
}

// Without a network.

/// Time goes on by `seconds`, and the stages look for work.
fn later(app: &TestApp, seconds: u64) {
    app.clock().advance(Duration::from_secs(seconds));
    app.state().worker.wake();
}

/// All of each of `vods` asked for before the queue looks: the requests' ids.
fn ask_all(app: &TestApp, vods: &[i64]) -> Vec<i64> {
    let state = app.state();
    let (_held, _) = state.worker.hold_starts();
    vods.iter().map(|vod| ask(app, *vod, 0.0, None)).collect()
}

/// Waits till VOD `id` waits for its site, its row saying why.
fn waits_for_its_site(app: &TestApp, id: i64) {
    eventually("it waits for its site", || {
        let vod = vod(app, id);
        vod.status == Status::Queued && vod.error.is_some_and(|why| why.starts_with("Couldn't connect."))
    });
}

/// worker.rs `Away`: "Its requests wait in their places, rather than fail
/// one after another for a reason that isn't theirs, and one of them is
/// tried now and then until the site answers." Files here go ahead.
#[test]
fn without_a_network_requests_wait_and_go_on_by_themselves() {
    let app = transcribing();
    let (first, second) = (site_vod(&app, "noa29qsTc4g"), site_vod(&app, "another"));
    let here = file(&app, "Two minutes.mp4", 2.0);
    app.yt_dlp.loses_network();
    ask_all(&app, &[first, second, here]);
    assert_eq!(settled(&app, here).transcribed, Transcribed::All);
    waits_for_its_site(&app, first);
    assert_eq!((vod(&app, second).status, vod(&app, second).error), (Status::Queued, None));
    assert_eq!(app.yt_dlp.turned_away(), 1, "one try says it for both");
    // Half a minute on it's the second's turn; the network's back a minute after.
    later(&app, 30);
    waits_for_its_site(&app, second);
    assert_eq!(app.yt_dlp.turned_away(), 2);
    app.yt_dlp.finds_network();
    later(&app, 60);
    for id in [first, second] {
        let done = settled(&app, id);
        assert_eq!((done.status, done.transcribed, done.error), (Status::Done, Transcribed::All, None));
    }
}

/// worker.rs `Away::requests`: "one whose video alone can't be reached
/// mustn't keep back the rest": the next asked for has its turn, though the
/// first is first in line.
#[test]
fn a_vod_that_alone_cant_be_reached_keeps_no_other_back() {
    let app = transcribing();
    let (first, second) = (site_vod(&app, "noa29qsTc4g"), site_vod(&app, "another"));
    app.yt_dlp.cant_reach(&vod(&app, first).info.url);
    ask_all(&app, &[first, second]);
    waits_for_its_site(&app, first);
    later(&app, 30);
    assert_eq!(settled(&app, second).transcribed, Transcribed::All);
    waits_for_its_site(&app, first);
}

/// worker.rs `Queue::heard`: only what "came from there" says a site is back,
/// not a VOD of that site whose video is here already. It's tried once more
/// as something is asked for (`Worker::asked`), and not again. The file asked
/// for last has its turn after all that could be tried.
#[test]
fn a_vod_here_already_does_not_say_its_site_is_back() {
    let app = transcribing();
    let (away, here) = (site_vod(&app, "noa29qsTc4g"), site_vod(&app, "another"));
    let video = app.paths().source_video(here, "mp4");
    Media::video(600.0).write(&video);
    app.db().set_media_path(here, Some(&video.to_string_lossy())).unwrap();
    app.yt_dlp.loses_network();
    ask(&app, away, 0.0, None);
    waits_for_its_site(&app, away);
    let last = file(&app, "Two minutes.mp4", 2.0);
    ask_all(&app, &[here, last]);
    for id in [here, last] {
        assert_eq!(settled(&app, id).transcribed, Transcribed::All);
    }
    assert_eq!(app.yt_dlp.turned_away(), 2, "tried again before its time");
    waits_for_its_site(&app, away);
}

/// worker.rs `Queue::heard`: "or the site won't give this one. The next is
/// tried now": the others don't wait on for it.
#[test]
fn a_vod_its_site_refuses_keeps_no_other_waiting() {
    let app = transcribing();
    let (first, second) = (site_vod(&app, "noa29qsTc4g"), site_vod(&app, "another"));
    app.yt_dlp.loses_network();
    ask_all(&app, &[first, second]);
    waits_for_its_site(&app, first);
    app.yt_dlp.finds_network();
    app.yt_dlp.refuses(&vod(&app, second).info.url);
    later(&app, 30);
    assert_eq!(settled(&app, second).status, Status::Error);
    assert_eq!(settled(&app, first).transcribed, Transcribed::All);
}

/// worker.rs `Worker::asked`: "for something the user asked for: a site that
/// couldn't be reached is tried again now, not once its wait is up."
#[test]
fn a_site_that_couldnt_be_reached_is_tried_at_once_when_asked() {
    let app = transcribing();
    let id = site_vod(&app, "noa29qsTc4g");
    app.yt_dlp.loses_network();
    ask(&app, id, 0.0, None);
    waits_for_its_site(&app, id);
    on(&app, "pause_vod", id);
    assert_eq!((vod(&app, id).status, vod(&app, id).error), (Status::Paused, None));
    app.yt_dlp.finds_network();
    on(&app, "resume_vod", id);
    assert_eq!(settled(&app, id).transcribed, Transcribed::All);
}

// Two that overlap.

/// crates/core stretches.rs `Db::fit_stretch`: "Those were written since it
/// was widened to whole lines …, by another request that meets it: they stay
/// as they are, where it would repeat the words of the one and lose those of
/// the other." The second is asked for, and its audio got, before the first
/// has written the line they meet in, at 12:03.
#[test]
fn two_overlapping_stretches_neither_lose_nor_repeat_the_words_where_they_meet() {
    for (start, end) in [(424.0, 724.0), (724.0, 1000.0)] {
        let app = transcribing();
        let all = [(650.0, "Said before."), (723.0, "This line runs across where they meet."), (800.0, "Said after.")];
        hears(&app, &all);
        let vod = file(&app, "Twenty minutes.mp4", 20.0);
        let gate = Gate::new();
        app.worker().holds(&gate);
        ask(&app, vod, 600.0, Some(900.0));
        held(&app, vod, &gate);
        let second = ask(&app, vod, start, Some(end));
        ready(&app, second);
        gate.open();
        settled(&app, vod);
        assert_eq!(lines(&app, vod), said_lines(&all), "{start} to {end}");
    }
}

// What survives.

/// worker.rs: "The queue is the library itself, so it survives a quit."; e2e
/// quit-mid-job.mjs's header: "at the next start the transcription carries
/// on to the end". A request being transcribed and one waiting, whether the
/// app quit or was killed, are both done after the next start, with no
/// failure.
#[test]
fn the_queue_survives_a_quit_or_a_crash() {
    for quit in [true, false] {
        let app = transcribing();
        hears(&app, &[(10.0, "The Eagle has landed."), (100.0, "Said later on.")]);
        let underway = file(&app, "Ten minutes.mp4", 10.0);
        let waiting = file(&app, "Two minutes.mp4", 2.0);
        let gate = Gate::new();
        held_from_start(&app, underway, &gate);
        ask(&app, waiting, 0.0, None);
        let folder = if quit { app.quit() } else { app.kill() };
        let start = Gate::new();
        folder.holds_worker_start(&start);
        let app = TestApp::on(folder);
        hears(&app, &[(10.0, "The Eagle has landed."), (100.0, "Said later on.")]);
        start.open();
        for id in [underway, waiting] {
            let done = settled(&app, id);
            assert_eq!((done.status, done.transcribed, done.error), (Status::Done, Transcribed::All, None), "{quit}");
        }
        assert_eq!(lines(&app, waiting), said_lines(&[(10.0, "The Eagle has landed."), (100.0, "Said later on.")]));
    }
}

// How a request ends.

/// Opens its gate when dropped, as a test ends, passing or failing.
struct OpensWhenDropped(Gate);

impl Drop for OpensWhenDropped {
    fn drop(&mut self) {
        self.0.open();
    }
}

/// Pause (`pause_vod`) or Stop (`cancel_vod`) on VOD `vod`, as the page
/// calls it, on a thread of its own: its answer once it's let go.
fn stopping(app: &TestApp, cmd: &'static str, vod: i64) -> std::thread::JoinHandle<crate::CmdResult<()>> {
    let handle = app.handle().clone();
    std::thread::spawn(move || {
        let state = handle.state::<crate::AppState>();
        match cmd {
            "pause_vod" => tauri::async_runtime::block_on(crate::vods::pause_vod(handle.clone(), state, vod)),
            _ => tauri::async_runtime::block_on(crate::vods::cancel_vod(handle.clone(), state, vod)),
        }
    })
}

/// worker.rs `finish`: "A transcript finished before the stop took effect
/// is kept". The stage has written all of it and is about to say
/// so when Pause, or Stop, reaches it (held where it takes the queue,
/// `Worker::holds_next_control`): it stays transcribed.
#[test]
fn a_transcript_finished_before_a_stop_took_effect_is_kept() {
    for cmd in ["pause_vod", "cancel_vod"] {
        let app = transcribing();
        hears(&app, &[(10.0, "The Eagle has landed."), (100.0, "Said later on.")]);
        let vod = file(&app, "Two minutes.mp4", 2.0);
        let gate = Gate::new();
        held_from_start(&app, vod, &gate);
        let control = Gate::new();
        app.state().worker.holds_next_control(&control);
        // Let go however the test ends: held, the stop keeps the library.
        let _let_go = OpensWhenDropped(control.clone());
        let stopping = stopping(&app, cmd, vod);
        // The stop holds the library and the queue: the stage writes the
        // rest on its own connection, then waits for the queue.
        control.reached();
        gate.open();
        let own = Db::open_in(&app.paths()).unwrap();
        eventually("all of it written", || own.requests(vod).unwrap().is_empty());
        control.open();
        assert_eq!(stopping.join().unwrap(), Ok(()), "{cmd}");
        let done = settled(&app, vod);
        assert_eq!((done.status, done.transcribed), (Status::Done, Transcribed::All), "{cmd}");
        assert_eq!(lines(&app, vod).len(), 2, "{cmd}");
    }
}

/// worker.rs `finish`: only "A transcript finished before the stop took
/// effect is kept"; vods.rs `pause_vod`: "Stops a VOD's requests, keeping
/// their partial downloads"; `cancel_vod`: "Ends a VOD's requests". A
/// download that has just come in as Pause, or Stop, reaches it (held where
/// it takes the queue, `Worker::holds_next_control`) is paused, its audio
/// kept, or ended, its audio gone: it isn't transcribed. Nor does it look
/// so: worker.rs `download`: "Paused from now, it shows none done, as while
/// it waits for the transcriber".
#[test]
fn a_download_just_finished_as_a_stop_reaches_it_is_stopped() {
    for cmd in ["pause_vod", "cancel_vod"] {
        let app = transcribing();
        let vod = site_vod(&app, "noa29qsTc4g");
        let downloading = Gate::new();
        app.yt_dlp.holds(&downloading);
        let id = ask(&app, vod, 0.0, None);
        downloading.reached();
        let control = Gate::new();
        app.state().worker.holds_next_control(&control);
        let _let_go = OpensWhenDropped(control.clone());
        let stopping = stopping(&app, cmd, vod);
        control.reached();
        downloading.open();
        let own = Db::open_in(&app.paths()).unwrap();
        eventually("its audio in", || own.stretch(id).unwrap().is_some_and(|s| s.status == Status::Ready));
        control.open();
        assert_eq!(stopping.join().unwrap(), Ok(()), "{cmd}");
        let stopped = settled(&app, vod);
        assert_eq!(stopped.transcribed, Transcribed::None, "{cmd}");
        if cmd == "pause_vod" {
            assert_eq!((stopped.status, stopped.progress), (Status::Paused, 0.0));
            assert!(downloaded(&app, vod).is_some(), "its download went");
        } else {
            assert_eq!(app.db().requests(vod).unwrap(), []);
            assert!(!has_work_files(&app, vod), "its download kept");
        }
    }
}

/// worker.rs `finish`: "Records how a job ended: success, a stop the user
/// asked for, or an error": a request whose worker fails, or whose download
/// the site refuses, says why.
#[test]
fn a_request_that_fails_says_why() {
    let app = transcribing();
    let vod = file(&app, "Ten minutes.mp4", 10.0);
    app.worker().fails_at(30.0, "Error: the model couldn't be read");
    ask(&app, vod, 0.0, None);
    let failed = settled(&app, vod);
    assert_eq!(failed.status, Status::Error);
    assert!(failed.error.as_deref().is_some_and(|e| e.contains("the model couldn't be read")), "{:?}", failed.error);
    let refused = app.add_site_vod("twitch", "2901646294", "Day 4", 600.0);
    app.yt_dlp.refuses(&refused.info.url);
    let id = ask(&app, refused.id, 0.0, None);
    assert_eq!(settled(&app, refused.id).status, Status::Error);
    assert!(request(&app, id).error.is_some_and(|e| !e.is_empty()));
}

/// worker.rs `finish`: "The VOD may have been deleted while running;
/// ignore that case." Its row gone from the library while its worker is
/// held, the queue goes on to the next request, and nothing of it is left.
#[test]
fn a_vod_deleted_while_its_request_runs_leaves_the_queue_going() {
    let app = transcribing();
    hears(&app, &[(10.0, "The Eagle has landed."), (100.0, "Said later on.")]);
    let deleted = file(&app, "Ten minutes.mp4", 10.0);
    let next = file(&app, "Two minutes.mp4", 2.0);
    let gate = Gate::new();
    held_from_start(&app, deleted, &gate);
    ask(&app, next, 0.0, None);
    app.db().delete_vod(deleted).unwrap();
    gate.open();
    assert_eq!(settled(&app, next).transcribed, Transcribed::All);
    assert!(app.db().vod(deleted).unwrap().is_none());
    assert_eq!(app.db().stretches(deleted).unwrap(), []);
    assert_eq!(lines(&app, deleted), [], "its worker's last lines kept");
}

/// worker.rs `run`: "An end the library doesn't take (the disk full, another
/// program writing to it) is written again till it does". Meanwhile its work
/// is over, so Repair, which may make the room, isn't held up by it
/// (`Worker::hold`).
#[test]
fn a_request_whose_end_the_library_refused_says_how_it_ended_once_it_takes_it() {
    let app = transcribing();
    app.worker().fails_at(30.0, "Error: the model couldn't be read");
    let vod = file(&app, "Ten minutes.mp4", 10.0);
    let library = vodscribe_core::testkit::library::beside(&app.paths().db());
    library
        .execute_batch(
            "CREATE TABLE tries (at);
             CREATE TRIGGER full BEFORE UPDATE ON stretches WHEN NEW.status IN ('error', 'paused') BEGIN
               INSERT INTO tries VALUES (1);
               SELECT RAISE(FAIL, 'database or disk is full');
             END;",
        )
        .unwrap();
    let id = ask(&app, vod, 0.0, None);
    let tries = || library.query_row("SELECT count(*) FROM tries", [], |r| r.get::<_, i64>(0)).unwrap();
    eventually("its end refused", || tries() > 0);
    assert_eq!(request(&app, id).status, Status::Transcribing, "the library took its end");
    app.state().worker.hold(Duration::from_secs(5)).expect("Repair waits for what's over");
    library.execute_batch("DROP TRIGGER full").unwrap();
    assert_eq!(settled(&app, vod).status, Status::Error);
    assert_eq!(request(&app, id).error.as_deref(), Some("Error: the model couldn't be read"));
}

/// worker.rs `run`: an end refused "is written again till it does", and
/// nothing is begun meanwhile: with the disk full, a request whose every
/// write was refused was begun again at once, over and over.
#[test]
fn a_request_the_library_refuses_all_of_is_not_begun_over_and_over() {
    let app = transcribing();
    let vod = file(&app, "Ten minutes.mp4", 10.0);
    let library = vodscribe_core::testkit::library::beside(&app.paths().db());
    library
        .execute_batch(
            "CREATE TABLE refused (status);
             CREATE TRIGGER full BEFORE UPDATE ON stretches WHEN NEW.status IN ('transcribing', 'error') BEGIN
               INSERT INTO refused VALUES (NEW.status);
               SELECT RAISE(FAIL, 'database or disk is full');
             END;",
        )
        .unwrap();
    let refused = |status: &str| {
        let sql = "SELECT count(*) FROM refused WHERE status = ?1";
        library.query_row(sql, [status], |r| r.get::<_, i64>(0)).unwrap()
    };
    ask(&app, vod, 0.0, None);
    eventually("its end refused twice", || refused("error") > 1);
    // (Twice: tried once more as it runs, `pipeline::transcribe`.)
    assert_eq!(refused("transcribing"), 2, "begun again");
    library.execute_batch("DROP TRIGGER full").unwrap();
    assert_eq!(settled(&app, vod).status, Status::Error);
}

/// A look at the queue that fails, the library busy or its drive slow to
/// wake, isn't an empty queue: what waits in it starts once the library can
/// be read, with no other news (worker.rs `LOOK_AGAIN`: "no news tells that
/// it can be").
#[test]
fn a_queue_that_could_not_be_read_goes_on_by_itself() {
    let app = transcribing();
    let vod = file(&app, "Ten minutes.mp4", 10.0);
    let failed = Gate::new();
    app.holds_failed_looks(&failed);
    // What only the looks read, gone for now.
    let library = vodscribe_core::testkit::library::beside(&app.paths().db());
    let sql = "SELECT sql FROM sqlite_master WHERE name = 'vod_order'";
    let order = library.query_row(sql, [], |r| r.get::<_, String>(0)).unwrap();
    library.execute_batch("DROP VIEW vod_order").unwrap();
    ask(&app, vod, 0.0, None);
    failed.reached();
    library.execute_batch(&order).unwrap();
    failed.open();
    assert_eq!(settled(&app, vod).status, Status::Done);
}

/// A transcription there's no room to save on the disk isn't failed: it's
/// back in its queue, the page told why, and goes on once there's room
/// (worker.rs `finish`: "its request is back in the stage's queue"; `run`:
/// "begun again after a while, or as soon as there's news").
#[test]
fn a_transcription_there_is_no_room_for_waits_says_why_and_goes_on() {
    use vodscribe_core::testkit::library;
    let app = transcribing();
    let vod = file(&app, "Ten minutes.mp4", 10.0);
    let db = app.paths().db();
    library::beside(&db).execute_batch("CREATE TABLE old AS SELECT zeroblob(8000000) AS videos").unwrap();
    let folder = app.quit();
    library::fills_up(&folder.paths());
    let app = TestApp::on(folder);
    // A megabyte of it, more than what little fits.
    let text = vec!["a".repeat(200); 5000].join(" ");
    app.worker().hears(library::spoken(1.0, &text, 0.01, 0.01));
    let id = ask(&app, vod, 0.0, None);
    let why = "The disk is full. This goes on once there's room.";
    eventually("it says why it waits", || app.heard("vod").iter().any(|v| v["id"] == vod && v["note"] == why));
    // News before it began to wait has it begun again at once.
    eventually("it's back in its queue", || request(&app, id).status == Status::Ready);
    assert_eq!(request(&app, id).error, None);
    library::beside(&db).execute_batch("DROP TABLE old").unwrap();
    app.state().worker.wake();
    assert_eq!(settled(&app, vod).status, Status::Done);
    assert!(!lines(&app, vod).is_empty(), "nothing transcribed");
}

/// Nor has a download that fills the disk failed: it's back in its queue,
/// the page told why, and goes on once there's room (fetch.rs `failed`: "the
/// system's own error if the disk is full, which the download can wait out").
#[test]
fn a_download_that_fills_the_disk_waits_says_why_and_goes_on() {
    let app = transcribing();
    let vod = site_vod(&app, "noa29qsTc4g");
    app.yt_dlp.fills_the_disk();
    let id = ask(&app, vod, 0.0, None);
    let why = "The disk is full. This goes on once there's room.";
    eventually("it says why it waits", || app.heard("vod").iter().any(|v| v["id"] == vod && v["note"] == why));
    // News before it began to wait has it begun again at once.
    eventually("it's back in its queue", || request(&app, id).status == Status::Queued);
    assert_eq!(request(&app, id).error, None);
    app.yt_dlp.finds_room();
    app.state().worker.wake();
    assert_eq!(settled(&app, vod).status, Status::Done);
}

/// A request whose download, or whose transcription, is over while another
/// connection has the library and its disk doesn't answer goes on once it
/// does, and is done (core db.rs `TURN`: "What a job had downloaded or made
/// was lost with a write that gave up sooner: its request failed, or stayed
/// under way with nothing working on it till the next start").
#[test]
fn a_request_over_while_the_disk_doesnt_answer_goes_on_once_it_does() {
    for stage in ["download", "transcription"] {
        let app = transcribing();
        hears(&app, &[(70.0, "The Eagle has landed.")]);
        let id = site_vod(&app, "noa29qsTc4g");
        let gate = Gate::new();
        match stage {
            "download" => app.yt_dlp.holds(&gate),
            _ => app.worker().holds(&gate),
        }
        ask(&app, id, 60.0, Some(120.0));
        gate.reached();
        let stalled = Stalled::at(&app.paths());
        gate.open();
        stalled.answers_after(Duration::from_secs(30));
        let vod = settled(&app, id);
        assert_eq!((vod.status, vod.error), (Status::None, None), "its {stage}");
        assert_eq!(lines(&app, id), said_lines(&[(70.0, "The Eagle has landed.")]), "its {stage}");
    }
}

// A stopped request's files.

/// worker.rs `Stop::Cancel`: "End the request, keeping the lines it wrote;
/// its audio goes."; `cancel`: "Its section of audio goes. With no other
/// request of its VOD left, the VOD's work files go too". A site's VOD's
/// stretch, downloaded alone, then its whole audio downloaded for two
/// requests, each stopped in turn from the transcript.
#[test]
fn a_stopped_requests_audio_goes_and_the_vods_once_none_of_its_requests_is_left() {
    let app = transcribing();
    let busy = file(&app, "Ten minutes.mp4", 10.0);
    let gate = Gate::new();
    held_from_start(&app, busy, &gate);
    let vod = site_vod(&app, "noa29qsTc4g");
    let section = ask(&app, vod, 100.0, Some(160.0));
    ready(&app, section);
    let audio = PathBuf::from(request(&app, section).audio.expect("its own section"));
    assert!(audio.is_file());
    on(&app, "cancel_stretch", section);
    assert!(!audio.exists(), "its section kept");
    let whole = ask(&app, vod, 0.0, None);
    ready(&app, whole);
    let other = ask(&app, vod, 300.0, Some(360.0));
    ready(&app, other);
    on(&app, "cancel_stretch", whole);
    assert!(downloaded(&app, vod).is_some(), "the whole audio went while a request of it waits");
    on(&app, "cancel_stretch", other);
    assert_eq!(app.db().requests(vod).unwrap(), []);
    assert_eq!(app.db().audio_path(vod).unwrap(), None);
    assert!(!has_work_files(&app, vod), "its work files kept");
    gate.open();
}

/// worker.rs `cancel`: "A stretch's own section never downloads the video:
/// a download there is "Keep video"'s, or Play's." A VOD from a site
/// without its own player, its video downloading on request: a stretch of
/// it stopped leaves what that download has written be.
#[test]
fn a_stopped_stretch_leaves_a_video_downloading_on_request() {
    let app = transcribing();
    let busy = file(&app, "Ten minutes.mp4", 10.0);
    let gate = Gate::new();
    held_from_start(&app, busy, &gate);
    let vod = app.add_site_vod("rumble", "v5abcd", "Day 3", 600.0).id;
    let video = Gate::new();
    app.yt_dlp.holds(&video);
    app.invoke("keep_video", json!({ "id": vod })).unwrap();
    video.reached();
    let written: Vec<PathBuf> = [app.paths().work(), app.paths().vod_home(vod).media()]
        .iter()
        .flat_map(|dir| std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()))
        .collect();
    assert!(!written.is_empty(), "the video's download has written nothing");
    app.yt_dlp.holds(&Gate::opened());
    let stretch = ask(&app, vod, 100.0, Some(130.0));
    ready(&app, stretch);
    on(&app, "cancel_stretch", stretch);
    assert_eq!(app.db().requests(vod).unwrap(), []);
    let gone: Vec<&PathBuf> = written.iter().filter(|p| !p.exists()).collect();
    assert_eq!(gone, Vec::<&PathBuf>::new(), "the video's download lost them with the stretch");
    video.open();
    gate.open();
}

/// worker.rs `cancel`: "if it asked for all of the VOD, so does a partly
/// downloaded video where downloading it is part of transcribing"; 0.3.0
/// Fixes: "Stopping or removing a download could leave partial files
/// behind." A VOD from a site without its own player, all of it asked for,
/// stopped halfway through its download.
#[test]
fn a_whole_request_stopped_while_its_video_downloads_leaves_no_part_of_it() {
    let app = transcribing();
    let vod = app.add_site_vod("rumble", "v5abcd", "Day 3", 600.0).id;
    let halfway = Gate::new();
    app.yt_dlp.holds_at(0.5, &halfway);
    ask(&app, vod, 0.0, None);
    halfway.reached();
    let parts = || vodscribe_core::fetch::part_files(&app.paths().source_video_stem(vod));
    assert!(!parts().is_empty(), "the download has its part");
    on(&app, "cancel_vod", vod);
    let stopped = settled(&app, vod);
    assert_eq!((stopped.status, stopped.media), (Status::None, false));
    assert_eq!(parts(), [], "a part of the video left");
    assert!(!has_work_files(&app, vod));
}

/// worker.rs `transcribe`: "The whole audio stays while another request of
/// the VOD may use it." Once the last is done, it goes.
#[test]
fn a_vods_audio_stays_while_another_request_may_use_it() {
    let app = transcribing();
    let vod = site_vod(&app, "noa29qsTc4g");
    let first = Gate::new();
    held_from_start(&app, vod, &first);
    ask(&app, vod, 300.0, Some(360.0));
    let second = Gate::new();
    app.worker().holds(&second);
    first.open();
    second.reached();
    assert!(downloaded(&app, vod).is_some(), "the whole audio went while a request of it was transcribed");
    second.open();
    assert_eq!(settled(&app, vod).transcribed, Transcribed::All);
    assert_eq!(app.db().audio_path(vod).unwrap(), None);
    assert!(!has_work_files(&app, vod), "its work files kept once all is done");
}

/// worker.rs `transcribe`: "The download went missing (e.g. the work dir
/// was cleared): fetch it again." A site's VOD's audio, downloaded and
/// waiting for the transcriber, deleted meanwhile, is downloaded again and
/// transcribed.
#[test]
fn a_request_whose_download_went_missing_is_downloaded_again() {
    let app = transcribing();
    hears(&app, &[(10.0, "The Eagle has landed.")]);
    let busy = file(&app, "Ten minutes.mp4", 10.0);
    let gate = Gate::new();
    held_from_start(&app, busy, &gate);
    let vod = site_vod(&app, "noa29qsTc4g");
    let id = ask(&app, vod, 0.0, None);
    ready(&app, id);
    std::fs::remove_file(downloaded(&app, vod).unwrap()).unwrap();
    gate.open();
    let done = settled(&app, vod);
    assert_eq!((done.status, done.transcribed, done.error), (Status::Done, Transcribed::All, None));
    assert_eq!(lines(&app, vod), said_lines(&[(10.0, "The Eagle has landed.")]));
}

/// `start`..`end` of a YouTube VOD asked for and downloaded, its file waiting
/// for the transcriber, which another VOD holds till the gate given back
/// opens: the VOD, the request and the file.
fn downloaded_and_waiting(app: &TestApp, start: f64, end: Option<f64>) -> (i64, i64, PathBuf, Gate) {
    let busy = file(app, "Ten minutes.mp4", 10.0);
    let gate = Gate::new();
    held_from_start(app, busy, &gate);
    let vod = site_vod(app, "noa29qsTc4g");
    let id = ask(app, vod, start, end);
    ready(app, id);
    let audio = request(app, id).audio.map(PathBuf::from).or_else(|| downloaded(app, vod)).unwrap();
    (vod, id, audio, gate)
}

/// A download that can't be read, damaged on the disk since it came, isn't
/// read again at every Retry: that downloads it again (worker.rs `transcribe`:
/// "A download damaged on the disk since it came goes"). All of a site's VOD
/// or a stretch of it, failed for that, is transcribed by Retry.
#[test]
fn retry_downloads_again_what_could_not_be_read() {
    for (start, end, all) in [(0.0, None, Transcribed::All), (60.0, Some(120.0), Transcribed::Some)] {
        let app = transcribing();
        hears(&app, &[(70.0, "The Eagle has landed.")]);
        let (vod, _, audio, gate) = downloaded_and_waiting(&app, start, end);
        std::fs::write(&audio, vec![0; 1000]).unwrap();
        gate.open();
        let failed = settled(&app, vod);
        assert!(failed.error.is_some_and(|e| e.contains("couldn't be read")), "read all the same");
        on(&app, "retry_vod", vod);
        let done = settled(&app, vod);
        assert_eq!((done.transcribed, done.error), (all, None), "from {start}");
        assert_eq!(lines(&app, vod), said_lines(&[(70.0, "The Eagle has landed.")]));
    }
}

/// ... but not one that ffmpeg couldn't look at, as it can't start or can't
/// open the file just then (core local.rs `codecs_until`: "the file may be
/// whole, and is to be kept"): Retry transcribes it once ffmpeg works, though
/// the site has the VOD no more.
#[test]
fn a_download_ffmpeg_could_not_look_at_is_kept_for_retry() {
    for says in
        ["ffmpeg: error while loading shared libraries: libavdevice.so.61", "Error opening input: Permission denied"]
    {
        let app = transcribing();
        hears(&app, &[(70.0, "The Eagle has landed.")]);
        let (id, _, audio, gate) = downloaded_and_waiting(&app, 0.0, None);
        app.ffmpeg.refuses(says);
        gate.open();
        let failed = settled(&app, id);
        assert!(failed.error.as_deref().is_some_and(|e| e.ends_with(says)), "{:?}", failed.error);
        assert!(audio.is_file(), "deleted, though nothing is wrong with it: {says}");
        app.ffmpeg.works();
        app.yt_dlp.refuses(&vod(&app, id).info.url);
        on(&app, "retry_vod", id);
        let done = settled(&app, id);
        assert_eq!((done.status, done.error), (Status::Done, None), "{says}");
        assert_eq!(lines(&app, id), said_lines(&[(70.0, "The Eagle has landed.")]));
    }
}

/// ... nor one the app quit in the middle of the look at ("is stopped
/// partway, as a quit stops it", the same): the next start transcribes it
/// from the file that's there.
#[test]
fn a_quit_as_ffmpeg_looks_at_a_download_keeps_it() {
    let app = transcribing();
    let (id, asked, audio, gate) = downloaded_and_waiting(&app, 0.0, None);
    let look = Gate::new();
    app.ffmpeg.holds_details(&look);
    let looks = || app.ffmpeg.runs().iter().filter(|run| run.last().is_some_and(|at| Path::new(at) == audio)).count();
    let before = looks();
    gate.open();
    eventually("ffmpeg looks at it", || running(&app).contains(&asked) && looks() > before);
    let url = vod(&app, id).info.url;
    let folder = app.quit();
    assert!(audio.is_file(), "deleted as the app quit");
    let app = TestApp::on_with(folder, |fakes| fakes.yt_dlp.refuses(&url));
    let done = settled(&app, id);
    assert_eq!((done.status, done.error), (Status::Done, None));
}

/// ... but a file on this computer that can't be read stays where it is (the
/// same: "A file from anywhere else is the user's").
#[test]
fn a_file_that_cannot_be_read_is_not_deleted() {
    let app = transcribing();
    let added = app.add_video_file("Ten minutes.mp4", 600.0);
    let path = PathBuf::from(added.source_path.unwrap());
    std::fs::write(&path, vec![0; 1000]).unwrap();
    ask(&app, added.id, 0.0, None);
    assert!(settled(&app, added.id).error.is_some_and(|e| e.contains("couldn't be read")));
    assert!(path.is_file(), "the user's file was deleted");
}

/// VOD `id`'s waveform as the page gets it (media.rs `peaks`): ten levels a
/// second.
fn waveform(app: &TestApp, id: i64) -> Vec<u8> {
    app.invoke_bytes("peaks", json!({ "id": id })).unwrap()
}

/// worker.rs `download`: "The waveform, read while the audio is here … A
/// section's levels go at their place; whole audio just downloaded is read
/// anew over them". A site's VOD's stretch 1:40–2:40, paused once its audio came,
/// has its levels to its end; all of it, once its whole audio comes, to the
/// VOD's.
#[test]
fn a_vods_waveform_is_read_as_its_audio_comes() {
    let app = transcribing();
    let busy = file(&app, "Ten minutes.mp4", 10.0);
    let gate = Gate::new();
    held_from_start(&app, busy, &gate);
    let vod = site_vod(&app, "noa29qsTc4g");
    assert!(waveform(&app, vod).is_empty(), "a waveform before any audio");
    let section = ask(&app, vod, 100.0, Some(160.0));
    ready(&app, section);
    on(&app, "pause_vod", vod);
    assert_eq!(request(&app, section).status, Status::Paused);
    assert_eq!(waveform(&app, vod).len(), 1600, "levels to the stretch's end");
    let listed = app.invoke("transcript_stretches", json!({ "vodId": vod })).unwrap();
    assert_eq!(listed[0]["audio"], Value::Bool(true), "{listed}");
    let whole = ask(&app, vod, 0.0, None);
    ready(&app, whole);
    assert_eq!(waveform(&app, vod).len(), 6000, "levels to the VOD's end");
    gate.open();
}

/// worker.rs `download`: "Its video kept since the section was asked for:
/// the page reads all of it from that". A site's VOD whose video is kept
/// while a stretch's audio downloads has its whole waveform, not the
/// stretch's.
#[test]
fn a_video_kept_while_a_stretchs_audio_downloads_has_its_whole_waveform() {
    let app = transcribing();
    let vod = site_vod(&app, "noa29qsTc4g");
    let downloading = Gate::new();
    app.yt_dlp.holds(&downloading);
    ask(&app, vod, 100.0, Some(160.0));
    downloading.reached();
    let kept = app.paths().source_video(vod, "mp4");
    std::fs::create_dir_all(kept.parent().unwrap()).unwrap();
    vodscribe_core::testkit::Media::video(600.0).write(&kept);
    app.db().set_media_path(vod, Some(&kept.to_string_lossy())).unwrap();
    downloading.open();
    settled(&app, vod);
    assert_eq!(waveform(&app, vod).len(), 6000, "levels to the VOD's end");
}

/// worker.rs `download`: "a file or kept video only if all of it is asked
/// for and there's none of it as it is (the page reads theirs". A file with no waveform has its own once it's
/// transcribed; one whose waveform the page already has keeps it.
#[test]
fn a_files_waveform_is_read_as_it_is_transcribed_unless_it_has_one() {
    let app = transcribing();
    let fresh = file(&app, "Two minutes.mp4", 2.0);
    let read = file(&app, "Read before.mp4", 2.0);
    let before = vec![9; 1200];
    vodscribe_core::peaks::save(&app.paths().vod_home(read).peaks(), read, &before).unwrap();
    for vod in [fresh, read] {
        ask(&app, vod, 0.0, None);
        settled(&app, vod);
    }
    let kept = |vod| vodscribe_core::peaks::load(&app.paths().vod_home(vod).peaks(), vod);
    assert_eq!(kept(fresh).map(|l| l.len()), Some(1200));
    assert_eq!(kept(read), Some(before), "read again over the page's");
}

/// A minute of a long file is transcribed without all of its sound read first,
/// which takes minutes, its row saying only that it's queued: its waveform is read
/// when the page asks (worker.rs `download`: "a file or kept video only if all
/// of it is asked for").
#[test]
fn a_minute_of_a_file_waits_for_no_waveform_of_all_of_it() {
    let app = transcribing();
    hears(&app, &[(70.0, "The Eagle has landed.")]);
    let vod = file(&app, "Two hours.mp4", 120.0);
    ask(&app, vod, 60.0, Some(120.0));
    settled(&app, vod);
    assert_eq!(lines(&app, vod), said_lines(&[(70.0, "The Eagle has landed.")]));
    assert!(
        !vodscribe_core::peaks::path(&app.paths().vod_home(vod).peaks(), vod).exists(),
        "all of its sound was read"
    );
    assert_eq!(waveform(&app, vod).len(), 72_000, "its waveform, as the page asks");
}

// What the queue needs.

/// worker.rs `next_job`: "Without the video downloader, only local files
/// can be fetched; online VODs wait." Without yt-dlp, a file asked for after
/// a site's VOD is transcribed, and the site's VOD waits, failing nothing,
/// till the app starts again with it.
#[test]
fn without_yt_dlp_files_are_transcribed_and_site_vods_wait() {
    let app = transcribing();
    hears(&app, &[(10.0, "The Eagle has landed.")]);
    app.lacks_yt_dlp();
    let online = site_vod(&app, "noa29qsTc4g");
    let waits = ask(&app, online, 0.0, None);
    let local = file(&app, "Two minutes.mp4", 2.0);
    ask(&app, local, 0.0, None);
    assert_eq!(settled(&app, local).transcribed, Transcribed::All);
    let waiting = request(&app, waits);
    assert_eq!((waiting.status, waiting.error), (Status::Queued, None));
    let start = Gate::new();
    let folder = app.quit();
    folder.holds_worker_start(&start);
    let app = TestApp::on(folder);
    hears(&app, &[(10.0, "The Eagle has landed.")]);
    start.open();
    assert_eq!(settled(&app, online).transcribed, Transcribed::All);
}

/// A program on the PATH that hangs as it's asked its version, as a version
/// manager's Node may with its folder on a drive that's away, holds up only
/// the download that wants it, never Pause, Stop or Delete, which wait for
/// the queue (worker.rs `next_job`: "`download` finds its JavaScript runtime,
/// which may hang, and the queue is locked here").
#[test]
fn a_node_that_hangs_holds_up_no_pause() {
    let app = transcribing();
    let vod = site_vod(&app, "noa29qsTc4g");
    let system = app.paths().root.with_file_name("system");
    let hangs = Gate::new();
    let _let_go = OpensWhenDropped(hangs.clone());
    let _node = fake(on_the_path(&system, "node"), {
        let hangs = hangs.clone();
        move |run| i32::from(run.hold(&hangs))
    });
    {
        // Nothing looks for work till it's asked for.
        let state = app.state();
        let _held = state.worker.hold_starts();
        path_for(&app.paths().bin(), &[system]);
        ask(&app, vod, 0.0, None);
    }
    hangs.reached();
    let pausing = stopping(&app, "pause_vod", vod);
    eventually("the pause taken", || pausing.is_finished());
    assert_eq!(pausing.join().unwrap(), Ok(()));
    hangs.open();
    assert_eq!(settled(&app, vod).status, Status::Paused);
}

/// Settings → Transcription's device set to `device` ("cpu", "gpu"), as
/// the page saves it (`set_settings`).
fn transcribes_with(app: &TestApp, device: &str) {
    let mut settings = app.invoke("get_settings", json!({})).unwrap();
    settings["device"] = device.into();
    app.invoke("set_settings", json!({ "settings": settings })).unwrap();
}

/// worker.rs `plan_transcription`: "GPU is used only when selected,
/// installed and free enough; otherwise the CPU runs it and the note says
/// why." Not selected, the processor transcribes, and the VOD has no note.
#[test]
fn the_processor_transcribes_unless_the_graphics_card_is_chosen() {
    let app = transcribing();
    transcribes_with(&app, "cpu");
    let vod = file(&app, "Two minutes.mp4", 2.0);
    ask(&app, vod, 0.0, None);
    let done = settled(&app, vod);
    assert_eq!((done.transcribed, done.note), (Transcribed::All, None));
}

/// worker.rs `plan_transcription`: "otherwise the CPU runs it and the note
/// says why": the graphics card chosen without its add-on installed, the
/// processor transcribes, saying so.
#[test]
fn the_graphics_card_chosen_without_its_add_on_the_processor_transcribes_saying_why() {
    let app = transcribing();
    transcribes_with(&app, "gpu");
    let vod = file(&app, "Two minutes.mp4", 2.0);
    ask(&app, vod, 0.0, None);
    let done = settled(&app, vod);
    assert_eq!(done.transcribed, Transcribed::All);
    assert_eq!(done.note.as_deref(), Some("Transcribed with the processor: the GPU add-on isn't installed."));
}

/// worker.rs `plan_transcription`: "GPU is used only when selected,
/// installed and free enough; otherwise the CPU runs it and the note says
/// why": a card with less memory in all than the smallest job needs free
/// (gpu.rs `MIN_FREE_MB`) is too small, which waiting doesn't change; one
/// with enough, taken by other programs, has too little free; and one with
/// it free transcribes.
#[test]
fn the_note_says_whether_the_card_is_too_small_or_only_too_full() {
    let app = transcribing();
    let _card = app.card_worker();
    transcribes_with(&app, "gpu");
    let note = |name: &str, total_mb: u64, free_mb: u64| {
        app.nvidia_smi().shows("NVIDIA GeForce", total_mb, free_mb);
        let vod = file(&app, name, 2.0);
        ask(&app, vod, 0.0, None);
        let done = settled(&app, vod);
        assert_eq!(done.transcribed, Transcribed::All);
        done.note.unwrap()
    };
    let processor = |why: &str| format!("Transcribed with the processor: {why}.");
    assert_eq!(note("Day 1.mp4", 2048, 1900), processor("the graphics card has too little memory"));
    assert_eq!(note("Day 2.mp4", 8192, 3000), processor("the graphics card had too little memory free"));
    assert_eq!(note("Day 3.mp4", 8192, 7000), "Transcribed with the graphics card.");
}

/// What the card has free is told with whether a VOD of ours is on it
/// (setup.rs `GpuStatus`: "A VOD is being transcribed with the card now,
/// which takes most of what it had free"): from its start to its end, or
/// till the card fails and the processor goes on.
#[test]
fn the_card_is_said_to_be_transcribing_only_while_it_is() {
    let app = transcribing();
    let card = app.card_worker();
    app.nvidia_smi().shows("NVIDIA GeForce", 8192, 7000);
    transcribes_with(&app, "gpu");
    let on_card = || app.invoke("gpu_status", json!({})).unwrap()["transcribing"] == true;
    assert!(!on_card(), "before any");

    let gate = Gate::new();
    card.holds(&gate);
    let whole = file(&app, "Ten minutes.mp4", 10.0);
    ask(&app, whole, 0.0, None);
    held(&app, whole, &gate);
    assert!(on_card(), "as it transcribes");
    gate.open();
    settled(&app, whole);
    assert!(!on_card(), "once it has");

    let gate = Gate::new();
    card.works();
    card.fails_at(0.0, "CUDA failed with error out of memory");
    let failed = file(&app, "Day 3.mp4", 10.0);
    held_from_start(&app, failed, &gate);
    assert!(!on_card(), "as the processor transcribes the rest");
    gate.open();
    assert_eq!(settled(&app, failed).transcribed, Transcribed::All);
}

/// worker.rs `Worker::hold`: "Stops new jobs from starting, pauses the
/// running ones, and waits … for them to exit"; setup.rs `clear_cache`:
/// "Deletes everything that can be downloaded again …, pausing transcriptions,
/// … first …. The library, transcripts and settings are kept". Repair
/// VODscribe (Settings → Help) while a VOD is transcribed pauses it before it
/// deletes anything, its lines kept.
#[test]
fn repairing_vodscribe_pauses_whats_transcribed_keeping_its_lines() {
    let app = transcribing();
    hears(&app, &[(10.0, "The Eagle has landed."), (300.0, "Said later on.")]);
    let vod = file(&app, "Ten minutes.mp4", 10.0);
    let gate = Gate::new();
    held_from_start(&app, vod, &gate);
    app.invoke("clear_cache", json!({})).unwrap();
    // Paused by the time it's done: it waited for the transcription to stop.
    let [paused] = app.db().requests(vod).unwrap().try_into().unwrap();
    assert_eq!(paused.status, Status::Paused);
    assert_eq!(lines(&app, vod), said_lines(&[(10.0, "The Eagle has landed.")]));
}

// Below the seam, till a stage can be held once its run is over, before it
// records how it ended: what's recorded then can't be reached through the
// commands in a set order.

/// A library's work dir, which it reads as, and its `paths`; the
/// library's folder goes when the test ends.
struct Work {
    paths: Paths,
    dir: PathBuf,
    _root: vodscribe_core::testkit::TempDir,
}

impl std::ops::Deref for Work {
    type Target = Path;
    fn deref(&self) -> &Path {
        &self.dir
    }
}

/// A library with one VOD and a request for all of it in `status`, and a
/// work dir holding its audio. Returns the request's id.
fn setup(status: Status) -> (Db, Work, i64) {
    let root = vodscribe_core::testkit::TempDir::new("worker");
    let paths = Paths::new(root.join("library"));
    let work = paths.work();
    std::fs::create_dir_all(&work).unwrap();
    let db = Db::open(&paths.db()).unwrap();
    let id = vodscribe_core::testkit::library::add_site_vod(&db, "youtube", "x", "t", 60.0).id;
    let stretch = db.request(id, 0.0, None).unwrap().id;
    db.set_stretch_status(stretch, status, 0.5, None).unwrap();
    std::fs::write(work.join(format!("{id}.m4a")), b"audio").unwrap();
    db.set_audio_path(id, Some(&work.join(format!("{id}.m4a")).to_string_lossy())).unwrap();
    (db, Work { paths, dir: work, _root: root }, stretch)
}

/// The VOD of request `stretch`.
fn vod_of(db: &Db, stretch: i64) -> i64 {
    db.stretch(stretch).unwrap().unwrap().vod_id
}

/// Writes a line from 0 to 10 s for request `id`, which reached its end.
fn write_a_line(db: &mut Db, id: i64) {
    let vod = vod_of(db, id);
    let line = vodscribe_core::transcript::Segment { start: 0.0, end: 10.0, text: "hi".into(), words: Vec::new() };
    db.replace_segments(vod, id, (0.0, Some(10.0)), &[line], 10.0).unwrap();
}

/// worker.rs `finish`: "A request sent back to download is one still": its
/// audio had gone (`transcribe`: "The download went missing …: fetch it
/// again") as Pause, or Stop, reached the stage. It's paused, or ended,
/// where it went on to download as if neither was pressed.
#[test]
fn a_stop_counts_for_a_request_sent_back_to_download() {
    for (stop, left) in [(Stop::Pause, vec![Status::Paused]), (Stop::Cancel, vec![])] {
        let (db, work, id) = setup(Status::Queued);
        let vod = vod_of(&db, id);
        finish(Stage::Transcribe, &db, &work.paths, id, &Ok(()), Some(stop), 0.0).unwrap();
        let requests: Vec<_> = db.requests(vod).unwrap().iter().map(|s| s.status).collect();
        assert_eq!(requests, left, "{stop:?}");
    }
}

/// worker.rs `forget_if_erased`: "if it was erased meanwhile (out of the
/// list and gone, its work slow to stop as it was removed with its video:
/// `vods::delete_vod`), what the job wrote as it stopped goes too, its last
/// lines and its stretch done over lines erased". Whether it was canceled,
/// paused or had just finished. (Through the commands, vods/tests/removing.rs
/// has the removal; a stage still running after Remove's wait can't be
/// made there yet.)
#[test]
fn a_stage_ending_on_a_vod_erased_meanwhile_leaves_nothing_of_it() {
    for stop in [Some(Stop::Cancel), Some(Stop::Pause), None] {
        let (mut db, work, id) = setup(Status::Transcribing);
        let vod = vod_of(&db, id);
        db.remove_entry(vod).unwrap();
        db.set_gone(vod).unwrap();
        // Its last words, written as it stopped, after the erasure.
        write_a_line(&mut db, id);
        // Or it finished just then, done.
        let result = if stop.is_some() { Err(vodscribe_core::Canceled.into()) } else { Ok(()) };
        if stop.is_none() {
            db.finish_stretch(id).unwrap();
        }
        finish(Stage::Transcribe, &db, &work.paths, id, &result, stop, 0.4).unwrap();
        forget_if_erased(&db, vod).unwrap();
        assert_eq!(db.stretches(vod).unwrap(), [], "{stop:?}");
        assert_eq!(db.lines(vod).unwrap(), [], "{stop:?}");
    }
}

/// worker.rs `Job::stop`: "Stops the job for `reason`, unless it's already
/// stopping for a more final one: clearing the cache pauses every job,
/// which mustn't turn a cancel on its way into a pause."
#[test]
fn stops_never_become_less_final() {
    let job = Job { stretch_id: 1, vod_id: 1, flag: Arc::default(), reason: Arc::default(), over: false };
    job.stop(Stop::Pause);
    assert_eq!(*job.reason.lock().unwrap(), Some(Stop::Pause));
    job.stop(Stop::Cancel);
    // Clearing the cache pauses every job, after the cancel.
    job.stop(Stop::Pause);
    assert_eq!(*job.reason.lock().unwrap(), Some(Stop::Cancel));
    assert!(job.flag.load(Ordering::Relaxed));
}

/// worker.rs `finish`: "Stopped without a recorded reason: keep the work,
/// as a pause would."
#[test]
fn a_stop_with_no_reason_is_a_pause() {
    let (db, work, id) = setup(Status::Downloading);
    finish(Stage::Download, &db, &work.paths, id, &Err(vodscribe_core::Canceled.into()), None, 0.3).unwrap();
    let stretch = db.stretch(id).unwrap().unwrap();
    assert_eq!((stretch.status, stretch.progress), (Status::Paused, 0.3));
}
