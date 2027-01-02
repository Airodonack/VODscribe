//! The speech model's download as a job (speech_model.rs): it begins once a
//! transcription is asked for and the user has said so, never by itself;
//! it's listed with the jobs, with Cancel and Try again, carried on from the
//! bytes it has, and the transcriptions asked meanwhile wait for it. The
//! model is the kit's small one (`TestApp::speech_model`), served by the
//! app's fake network. The graphics card's side is in tests/card.rs.

use std::io::ErrorKind;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::AtomicUsize;

use serde_json::{Value, json};
use vodscribe_core::db::Status;
use vodscribe_core::deps;
use vodscribe_core::net::part_of;
use vodscribe_core::testkit::{Gate, Recorded, Reply, SpeechModel, eventually, said};

use super::*;
use crate::testkit::TestApp;

/// The app as setup leaves it: yt-dlp and ffmpeg there, and its speech model
/// served for it to download.
fn set_up() -> (TestApp, SpeechModel) {
    let (app, model) = without_answers();
    model.served_by(&app.net);
    (app, model)
}

/// `set_up`, with nothing serving the model yet. Deno is there too, so its
/// download, which the page's opening begins where it's missing, isn't
/// under way beside the model's (setup/tests/first_run.rs has its specs).
fn without_answers() -> (TestApp, SpeechModel) {
    let app = TestApp::new();
    let model = app.speech_model();
    std::fs::write(deps::managed_path(&app.paths().bin(), "deno"), b"").unwrap();
    (app, model)
}

/// The page opened, as it carries on what was cut short then.
fn opened(app: &TestApp) {
    app.invoke("carry_on_downloads", json!({})).unwrap();
}

/// Download clicked in the dialog, or Try again in the list.
fn chosen(app: &TestApp) {
    app.invoke("download_speech_model", json!({})).unwrap();
}

/// What the page asks the user before a transcription; null for nothing.
fn needs(app: &TestApp) -> Value {
    app.invoke("transcription_needs", json!({})).unwrap()
}

/// The model's line in the list of jobs, if it has one.
fn job(app: &TestApp) -> Option<Value> {
    let jobs = app.invoke("list_jobs", json!({})).unwrap();
    jobs.as_array().unwrap().iter().find(|j| j["kind"] == "model").cloned()
}

fn cancel_job(app: &TestApp) {
    app.invoke("cancel_job", json!({ "kind": "model", "id": 0 })).unwrap();
}

/// Whether the model is here, with nothing left of it to download.
fn here(app: &TestApp) -> bool {
    app.invoke("processor_bytes", json!({})).unwrap() == 0
}

/// Transcribe asked for all of VOD `vod`: the request's id.
fn transcribe(app: &TestApp, vod: i64) -> i64 {
    let asked = app.invoke("transcribe_stretch", json!({ "vodId": vod, "start": 0.0, "end": null })).unwrap();
    asked["id"].as_i64().unwrap()
}

fn status(app: &TestApp, request: i64) -> Option<Status> {
    app.db().stretch(request).unwrap().map(|s| s.status)
}

/// VOD `vod`'s lines.
fn lines(app: &TestApp, vod: i64) -> Vec<String> {
    app.db().lines(vod).unwrap().into_iter().map(|l| l.text).collect()
}

/// Each file asked for (0 the model's first) and the range asked, in order.
fn asked(model: &SpeechModel, recorded: &Recorded) -> Vec<(usize, Option<String>)> {
    let files = model.files();
    let place = |url: &str| files.iter().position(|(file, _)| file == url).unwrap();
    recorded.requests().iter().map(|r| (place(&r.url), r.header("Range").map(String::from))).collect()
}

/// Where the model's files are gathered as they come (core model.rs `staging_dir`).
fn staging(app: &TestApp) -> PathBuf {
    app.paths().models().join(format!(".{}.partial", model::CPU_MODEL.id))
}

/// The model's second file held after its first thousand bytes, its
/// download chosen, and those bytes written: the gate.
fn held_partway(app: &TestApp, model: &SpeechModel) -> Gate {
    let gate = Gate::new();
    let (second, _) = &model.files()[1];
    app.net.holds_partway(second, 1_000, &gate);
    chosen(app);
    gate.reached();
    let part = part_of(&staging(app).join(second.rsplit('/').next().unwrap()));
    eventually("the bytes before the gate written", || part.metadata().is_ok_and(|m| m.len() == 1_000));
    gate
}

/// The model's second file refused (404, which isn't tried again by itself)
/// the first `times` it's asked for.
fn refuses_second(app: &TestApp, model: &SpeechModel, times: usize) {
    let refused = AtomicUsize::new(0);
    // Ahead of its file's own answer: the longest link first, then the first given.
    app.net.replies(&model.files()[1].0, move |_| {
        (refused.fetch_add(1, Ordering::SeqCst) < times).then(|| Reply::status(404))
    });
    model.served_by(&app.net);
}

/// Why the download failed, as the list says, once it has.
fn failed(app: &TestApp) -> String {
    let why = || job(app).and_then(|j| j["error"].as_str().map(String::from));
    eventually("its failure listed", || why().is_some());
    why().unwrap()
}

/// Once chosen, the model downloads as a job in the list with how far it
/// is; once it's in, the job is gone and nothing of it is left to download.
#[test]
fn the_speech_model_downloads_as_a_job_with_how_far_it_is() {
    let (app, model) = set_up();
    let gate = held_partway(&app, &model);
    let first = model.files()[0].1.len() as f64;
    let along = (first + 1_000.0) / model.total_bytes() as f64;
    let progress = |j: Value| j["progress"].as_f64();
    eventually("its progress listed", || job(&app).and_then(progress).is_some_and(|p| (p - along).abs() < 1e-9));
    let listed = job(&app).unwrap();
    let expected = json!({
        "kind": "model",
        "id": 0,
        "label": "Speech model",
        "running": true,
        "progress": listed["progress"],
        "error": null,
        "awaited": true,
    });
    assert_eq!(listed, expected);
    assert!(!here(&app));
    // The page opened again meanwhile begins no second one.
    let recorded = app.net.records(model.host());
    opened(&app);
    gate.open();
    eventually("the model in", || here(&app));
    eventually("its line gone", || job(&app).is_none());
    assert_eq!(asked(&model, &recorded), [(2, None)], "the rest, once");
    chosen(&app);
    assert_eq!(job(&app), None, "downloaded again");
}

/// The library is used while the model downloads: a VOD is added and a clip
/// of it made.
#[test]
fn a_clip_is_made_while_the_speech_model_downloads() {
    let (app, model) = set_up();
    let gate = held_partway(&app, &model);
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let clip = app.make_clip(vod.id, "0:10", "0:20");
    assert!(clip.file_path.is_some());
    assert!(job(&app).is_some_and(|j| j["running"] == true));
    gate.open();
}

/// A transcription asked for while the model downloads waits, its audio
/// ready, and runs once the model is in, with nothing asked again.
#[test]
fn a_transcription_asked_meanwhile_waits_for_the_model_and_then_runs() {
    let (app, model) = set_up();
    app.worker().hears(said(10.0, "The Eagle has landed."));
    let gate = held_partway(&app, &model);
    let vod = app.add_video_file("Day 3.mp4", 60.0).id;
    let request = transcribe(&app, vod);
    eventually("its audio ready", || status(&app, request) == Some(Status::Ready));
    assert_eq!(lines(&app, vod), Vec::<String>::new());
    gate.open();
    eventually("transcribed", || app.db().vod(vod).unwrap().unwrap().status == Status::Done);
    assert_eq!(lines(&app, vod), ["The Eagle has landed."]);
}

/// A quit partway keeps what the download has, and at the next start it
/// carries on from there: the file it had whole isn't asked for again, and
/// the one it was at is asked for from the byte it had (core model.rs
/// `install`). The transcription that waited still does, and runs.
#[test]
fn a_quit_partway_carries_on_from_the_bytes_it_had() {
    let (app, model) = set_up();
    let _gate = held_partway(&app, &model);
    let vod = app.add_video_file("Day 3.mp4", 60.0).id;
    transcribe(&app, vod);
    let folder = app.quit();
    let recorded = Mutex::new(None);
    let app = TestApp::on_with(folder, |fakes| {
        *recorded.lock().unwrap() = Some(fakes.net.records(model.host()));
        model.served_by(fakes.net);
    });
    app.worker().hears(said(10.0, "The Eagle has landed."));
    opened(&app);
    eventually("transcribed", || app.db().vod(vod).unwrap().unwrap().status == Status::Done);
    assert_eq!(lines(&app, vod), ["The Eagle has landed."]);
    let recorded = recorded.lock().unwrap().take().unwrap();
    assert_eq!(asked(&model, &recorded), [(1, Some("bytes=1000-".into())), (2, None)]);
}

/// Cancel stops the download and what it had goes. The transcriptions that
/// waited for it are paused, and it isn't begun again unasked, at the next
/// start either; resuming one asks again, and then downloads it from the start.
#[test]
fn cancel_pauses_what_waited_and_the_model_comes_only_once_asked() {
    let (app, model) = set_up();
    let _gate = held_partway(&app, &model);
    let vod = app.add_video_file("Day 3.mp4", 60.0).id;
    let request = transcribe(&app, vod);
    eventually("its audio ready", || status(&app, request) == Some(Status::Ready));
    cancel_job(&app);
    assert_eq!(job(&app), None, "still listed");
    eventually("the transcription paused", || status(&app, request) == Some(Status::Paused));
    eventually("what it had gone", || !staging(&app).exists());
    opened(&app);
    assert_eq!(job(&app), None, "begun again unasked");

    let app = TestApp::on(app.quit());
    opened(&app);
    assert_eq!(job(&app), None, "begun again unasked at the next start");
    assert_eq!(status(&app, request), Some(Status::Paused));

    app.worker().hears(said(10.0, "The Eagle has landed."));
    let recorded = app.net.records(model.host());
    model.served_by(&app.net);
    assert_ne!(needs(&app), Value::Null);
    chosen(&app);
    app.invoke("resume_vod", json!({ "id": vod })).unwrap();
    eventually("transcribed", || app.db().vod(vod).unwrap().unwrap().status == Status::Done);
    assert_eq!(asked(&model, &recorded), [(0, None), (1, None), (2, None)]);
}

/// Asked for again before a canceled download has stopped, it begins once
/// that one has, and is listed meanwhile: the ask isn't lost.
#[test]
fn a_transcription_asked_just_after_cancel_still_gets_its_model() {
    let (app, model) = set_up();
    let vod = app.add_video_file("Day 3.mp4", 60.0).id;
    let recorded = app.net.records(model.host());
    let gate = Gate::new();
    // The request itself held, which a cancel doesn't reach.
    app.net.holds(&model.files()[1].0, &gate);
    chosen(&app);
    gate.reached();
    cancel_job(&app);
    assert_eq!(job(&app), None);
    chosen(&app);
    transcribe(&app, vod);
    assert!(job(&app).is_some_and(|j| j["running"] == true && j["progress"].is_null()), "{:?}", job(&app));
    gate.open();
    eventually("transcribed", || app.db().vod(vod).unwrap().unwrap().status == Status::Done);
    let files: Vec<usize> = asked(&model, &recorded).into_iter().map(|(file, _)| file).collect();
    assert_eq!(files, [0, 1, 0, 1, 2], "what the canceled one had was kept");
}

/// A download that failed stays in the list, saying why, and what waited
/// for it waits on. Try again downloads what's missing, and what waited runs.
#[test]
fn a_failed_download_stays_listed_and_retry_carries_on() {
    let (app, model) = without_answers();
    refuses_second(&app, &model, 1);
    let vod = app.add_video_file("Day 3.mp4", 60.0).id;
    // Held till the transcription waits for it: one asked for once it has
    // failed tries it again.
    let gate = Gate::new();
    app.net.holds(&model.files()[0].0, &gate);
    chosen(&app);
    let request = transcribe(&app, vod);
    gate.open();
    eventually("its failure listed", || job(&app).is_some_and(|j| j["error"].is_string()));
    let failed = job(&app).unwrap();
    assert_eq!((&failed["running"], &failed["progress"]), (&json!(false), &Value::Null));
    assert!(failed["error"].as_str().unwrap().contains("404"), "{failed}");
    eventually("the page told", || app.heard("jobs").last() == Some(&json!([failed])));
    eventually("its audio ready", || status(&app, request) == Some(Status::Ready));
    let recorded = app.net.records(model.host());
    chosen(&app);
    eventually("transcribed", || app.db().vod(vod).unwrap().unwrap().status == Status::Done);
    assert_eq!(asked(&model, &recorded), [(1, None), (2, None)]);
    eventually("its line gone", || job(&app).is_none());
}

/// A transcription asked for after the download failed tries it again, with
/// nothing to choose: that was chosen already.
#[test]
fn a_transcription_asked_after_a_failure_tries_the_download_again() {
    let (app, model) = without_answers();
    refuses_second(&app, &model, 1);
    chosen(&app);
    eventually("its failure listed", || job(&app).is_some_and(|j| j["error"].is_string()));
    let vod = app.add_video_file("Day 3.mp4", 60.0).id;
    assert_eq!(needs(&app), Value::Null);
    transcribe(&app, vod);
    eventually("transcribed", || app.db().vod(vod).unwrap().unwrap().status == Status::Done);
}

/// A download that failed is tried again by itself at the next start, from
/// what it had, while a transcription waits for it; and not otherwise
/// (`carry_on`: "one that failed while a transcription waits for it").
#[test]
fn a_failed_download_is_tried_at_the_next_start_only_if_one_waits() {
    let (app, model) = without_answers();
    refuses_second(&app, &model, usize::MAX);
    chosen(&app);
    failed(&app);
    let app = TestApp::on(app.quit());
    opened(&app);
    assert_eq!(job(&app), None, "begun with nothing waiting for it");

    refuses_second(&app, &model, usize::MAX);
    chosen(&app);
    failed(&app);
    let vod = app.add_video_file("Day 3.mp4", 60.0).id;
    app.db().request(vod, 0.0, None).unwrap();
    let app = TestApp::on(app.quit());
    let recorded = app.net.records(model.host());
    model.served_by(&app.net);
    opened(&app);
    eventually("the model in", || here(&app));
    assert_eq!(asked(&model, &recorded), [(1, None), (2, None)]);
}

/// Cancel on one that failed takes it out of the list, deletes what it had
/// and pauses what waited for it.
#[test]
fn cancel_gives_up_a_failed_download() {
    let (app, model) = without_answers();
    refuses_second(&app, &model, usize::MAX);
    let vod = app.add_video_file("Day 3.mp4", 60.0).id;
    chosen(&app);
    let request = transcribe(&app, vod);
    eventually("its failure listed", || job(&app).is_some_and(|j| j["error"].is_string()));
    assert!(staging(&app).exists(), "what it had is kept for Try again");
    cancel_job(&app);
    assert_eq!((job(&app), staging(&app).exists()), (None, false));
    eventually("the transcription paused", || status(&app, request) == Some(Status::Paused));
    opened(&app);
    assert_eq!(job(&app), None, "begun again unasked");
}

/// The app ended just after Cancel, before what the download had was gone
/// and what waited for it paused (or that couldn't be written, the disk
/// full): the next start does both, rather than leave them waiting with
/// nothing on its way and nothing said.
#[test]
fn a_cancel_cut_short_is_finished_at_the_next_start() {
    let (app, model) = set_up();
    let _gate = held_partway(&app, &model);
    let vod = app.add_video_file("Day 3.mp4", 60.0).id;
    let request = transcribe(&app, vod);
    eventually("its audio ready", || status(&app, request) == Some(Status::Ready));
    // The mark, which Cancel leaves first, and nothing else of it.
    model::turn_down(&app.paths().models(), "").unwrap();
    let app = TestApp::on(app.quit());
    assert!(staging(&app).exists());
    assert_eq!(status(&app, request), Some(Status::Ready));
    opened(&app);
    assert_eq!((job(&app), status(&app, request)), (None, Some(Status::Paused)));
    assert!(!staging(&app).exists(), "what it had is still there");
}

/// A disk that fills up gets back what the download had taken, before the
/// failure is said, so the rest of the app has room; and the download isn't
/// begun again unasked at the next start, which would fill it again, but
/// says why as it did, till Try again.
#[test]
fn a_full_disk_gets_its_room_back_and_isnt_filled_again_unasked() {
    let (app, model) = set_up();
    app.net.breaks_partway(&model.files()[1].0, 1_000, ErrorKind::StorageFull, 1);
    chosen(&app);
    let full = "There's no room for it on your disk. It takes 1 MB.";
    assert_eq!(failed(&app), full);
    assert!(!staging(&app).exists(), "what it had is still there");

    let app = TestApp::on(app.quit());
    let recorded = app.net.records(model.host());
    model.served_by(&app.net);
    opened(&app);
    assert_eq!(failed(&app), full);
    assert_eq!(asked(&model, &recorded), [], "begun again unasked");
    chosen(&app);
    eventually("the model in", || here(&app));
    assert_eq!(asked(&model, &recorded), [(0, None), (1, None), (2, None)]);
    eventually("the failure forgotten", || model::turned_down(&app.paths().models()).is_none());
}

/// A file that arrives whole and doesn't match, as something on the way
/// changes it, isn't downloaded again unasked at the next start.
#[test]
fn a_file_that_doesnt_match_isnt_downloaded_again_unasked() {
    let (app, model) = without_answers();
    let (second, bytes) = model.files()[1].clone();
    app.net.serves(&second, vec![0; bytes.len()]);
    model.served_by(&app.net);
    let recorded = app.net.records(model.host());
    chosen(&app);
    let why = failed(&app);
    assert!(why.starts_with("A download was damaged or changed on the way"), "{why}");
    assert_eq!(asked(&model, &recorded), [(0, None), (1, None)]);

    let app = TestApp::on(app.quit());
    let recorded = app.net.records(model.host());
    model.served_by(&app.net);
    opened(&app);
    assert_eq!(failed(&app), why);
    assert_eq!(asked(&model, &recorded), [], "begun again unasked");
}

/// A connection lost partway (a laptop asleep, the Wi-Fi gone) is tried
/// again by itself, from the bytes it had, with nothing clicked.
#[test]
fn a_lost_connection_is_tried_again_by_itself() {
    let (app, model) = set_up();
    app.net.breaks_partway(&model.files()[1].0, 1_000, ErrorKind::ConnectionReset, 2);
    let recorded = app.net.records(model.host());
    chosen(&app);
    eventually("the model in", || here(&app));
    let rest = || Some("bytes=1000-".to_string());
    assert_eq!(asked(&model, &recorded), [(0, None), (1, None), (1, rest()), (1, rest()), (2, None)]);
}

/// A connection that stays lost fails after a few tries, in plain words,
/// with what came kept; the next start tries again by itself, from there,
/// for the transcription that waits for it.
#[test]
fn a_connection_that_stays_lost_says_so_and_is_tried_at_the_next_start() {
    let (app, model) = set_up();
    app.net.breaks_partway(&model.files()[1].0, 1_000, ErrorKind::ConnectionReset, usize::MAX);
    let recorded = app.net.records(model.host());
    // Held, as above.
    let gate = Gate::new();
    app.net.holds(&model.files()[0].0, &gate);
    chosen(&app);
    let vod = app.add_video_file("Day 3.mp4", 60.0).id;
    transcribe(&app, vod);
    gate.open();
    assert_eq!(failed(&app), "Couldn't connect. Check your internet connection and try again.");
    let tries = asked(&model, &recorded).iter().filter(|(file, _)| *file == 1).count();
    assert_eq!(tries, 1 + PAUSES.len());

    let app = TestApp::on(app.quit());
    let recorded = app.net.records(model.host());
    model.served_by(&app.net);
    opened(&app);
    eventually("the model in", || here(&app));
    assert_eq!(asked(&model, &recorded), [(1, Some("bytes=1000-".into())), (2, None)]);
}

/// Repair stops the model's download itself, rather than refusing, and
/// deletes what it had; it isn't begun again while the tools are missing,
/// which setup downloads first.
#[test]
fn repair_stops_the_download_and_leaves_nothing_of_it() {
    let (app, model) = set_up();
    let _gate = held_partway(&app, &model);
    app.invoke("clear_cache", json!({})).unwrap();
    assert_eq!((job(&app), staging(&app).exists(), here(&app)), (None, false, false));
    opened(&app);
    assert_eq!(job(&app), None, "begun before setup");
}

/// While Repair holds the models' folder no download begins, one asked for
/// included; what the one it stopped had is kept till Repair deletes it, and
/// if Repair can't, the download carries on from it.
#[test]
fn a_repair_that_cant_lets_the_download_carry_on() {
    let (app, model) = set_up();
    let gate = held_partway(&app, &model);
    let held = hold(app.handle(), Duration::from_secs(5)).unwrap();
    assert_eq!(job(&app), None);
    chosen(&app);
    assert!(app.state().speech_model.now().under_way.is_none(), "begun while Repair has the folder");
    let recorded = app.net.records(model.host());
    gate.open();
    drop(held);
    eventually("the model in", || here(&app));
    assert_eq!(asked(&model, &recorded), [(1, Some("bytes=1000-".into())), (2, None)]);
}

/// Nothing of it downloads by itself: not as the page opens, nor after
/// setup, nor at a start, with nothing that waits for it (decided for 0.7.5:
/// setup and the library neither mention nor download the model).
#[test]
fn nothing_downloads_till_a_transcription_is_asked_for() {
    let (app, model) = set_up();
    let recorded = app.net.records(model.host());
    opened(&app);
    assert_eq!(job(&app), None);
    app.add_video_file("Day 3.mp4", 60.0);
    let app = TestApp::on(app.quit());
    model.served_by(&app.net);
    let again = app.net.records(model.host());
    opened(&app);
    assert_eq!(job(&app), None);
    assert_eq!((asked(&model, &recorded), asked(&model, &again)), (vec![], vec![]));
}

/// The first transcription asks: with no graphics card that can be used,
/// what the processor needs; and without an answer, each way of asking for
/// one is refused with nothing queued and nothing downloaded. Chosen, it's
/// asked for, and while it downloads, here or not, nobody is asked again.
#[test]
fn the_first_transcription_asks_what_to_download_and_no_other() {
    let (app, model) = set_up();
    app.worker().hears(said(10.0, "The Eagle has landed."));
    let recorded = app.net.records(model.host());
    let vod = app.add_video_file("Day 3.mp4", 60.0).id;
    let edit = app.db().add_edit("Best of").unwrap().id;
    app.db().add_piece(edit, vod, (10.0, 30.0), "p", None).unwrap();
    assert_eq!(needs(&app), json!({ "processor_bytes": model.total_bytes(), "card": null }));
    let whole = json!({ "vodId": vod, "start": 0.0, "end": null });
    for (command, args) in [
        ("transcribe_stretch", whole.clone()),
        ("transcribe_edit", json!({ "id": edit })),
        ("retranscribe_vod", json!({ "id": vod })),
        ("retry_vod", json!({ "id": vod })),
    ] {
        let refused = app.invoke(command, args).unwrap_err();
        assert_eq!(refused, json!("Transcribing needs a one-time download first."), "{command}");
        assert_eq!((app.db().requests(vod).unwrap().len(), job(&app)), (0, None), "{command}");
    }
    let paused = app.db().request(vod, 0.0, None).unwrap();
    app.db().set_stretch_status(paused.id, Status::Paused, 0.0, None).unwrap();
    app.invoke("resume_vod", json!({ "id": vod })).unwrap_err();
    assert_eq!((status(&app, paused.id), job(&app)), (Some(Status::Paused), None));
    assert_eq!(asked(&model, &recorded), []);

    let gate = held_partway(&app, &model);
    assert_eq!(needs(&app), Value::Null, "asked again while it downloads");
    app.invoke("resume_vod", json!({ "id": vod })).unwrap();
    gate.open();
    eventually("transcribed", || app.db().vod(vod).unwrap().unwrap().status == Status::Done);
    assert_eq!(needs(&app), Value::Null, "asked again with the model here");
}

/// The dialog's size is what's left to download (`Needs`): not the files a
/// download that Repair stopped, say, already has.
#[test]
fn the_size_asked_about_is_whats_left() {
    let (app, model) = set_up();
    let (first, bytes) = &model.files()[0];
    std::fs::create_dir_all(staging(&app)).unwrap();
    std::fs::write(staging(&app).join(first.rsplit('/').next().unwrap()), bytes).unwrap();
    let left = model.total_bytes() - bytes.len() as u64;
    assert_eq!(needs(&app)["processor_bytes"], json!(left));
}

/// A transcription that waits, with what transcribes it gone, gets it at the
/// next start with nothing asked (`carry_on`: "one a transcription waits
/// for").
#[test]
fn a_transcription_waiting_at_the_start_gets_its_model() {
    let (app, model) = set_up();
    let vod = app.add_video_file("Day 3.mp4", 60.0).id;
    app.db().request(vod, 0.0, None).unwrap();
    opened(&app);
    eventually("transcribed", || app.db().vod(vod).unwrap().unwrap().status == Status::Done);
    assert!(model.total_bytes() > 0 && here(&app));
}

/// A download asked for that a quit cut short carries on with no
/// transcription waiting for it too: it was canceled, say, while it came.
/// Canceled itself, it doesn't.
#[test]
fn a_download_cut_short_by_a_quit_carries_on_with_nothing_waiting() {
    let (app, model) = set_up();
    let _gate = held_partway(&app, &model);
    let app = TestApp::on(app.quit());
    model.served_by(&app.net);
    opened(&app);
    eventually("the model in, its download over", || here(&app) && job(&app).is_none());
    let app = TestApp::on(app.quit());
    assert!(!model::was_asked(&app.paths().models()), "still to carry on");
}

/// Nor does one a quit cut short with the model just in: the next start finds
/// it here, and nothing of it is to carry on, such as after a Repair
/// (`carry_on`: "its download is over").
#[test]
fn a_quit_just_as_the_model_is_in_leaves_nothing_to_carry_on() {
    let (app, model) = set_up();
    chosen(&app);
    eventually("the model in, its download over", || here(&app) && job(&app).is_none());
    let models = app.paths().models();
    model::keep_asked(&models).unwrap();
    let app = TestApp::on(app.quit());
    assert!(model.total_bytes() > 0 && here(&app));
    opened(&app);
    eventually("nothing to carry on", || !model::was_asked(&models));
}

/// An update that changes the model: the user agreed to one once, so the
/// next transcription downloads the new one with nothing asked
/// (`model::had_earlier`), and nothing does before that.
#[test]
fn a_changed_model_downloads_at_the_next_transcription_unasked() {
    let (app, model) = set_up();
    app.worker().hears(said(10.0, "The Eagle has landed."));
    let earlier = app.paths().models().join("sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8");
    std::fs::create_dir_all(&earlier).unwrap();
    let recorded = app.net.records(model.host());
    opened(&app);
    assert_eq!((job(&app), needs(&app)), (None, Value::Null));
    assert_eq!(asked(&model, &recorded), []);
    let vod = app.add_video_file("Day 3.mp4", 60.0).id;
    transcribe(&app, vod);
    eventually("transcribed", || app.db().vod(vod).unwrap().unwrap().status == Status::Done);
}

/// Before the tools are there nothing carries on: setup is still to be done.
#[test]
fn a_download_cut_short_waits_for_setup() {
    let (app, model) = set_up();
    model::keep_asked(&app.paths().models()).unwrap();
    let recorded = app.net.records(model.host());
    app.lacks_yt_dlp();
    opened(&app);
    assert_eq!(job(&app), None);
    assert_eq!(asked(&model, &recorded), []);
}

/// The speech models earlier versions used are deleted once this version's
/// is in, not before; the GPU add-on's stays (core model.rs
/// `remove_others`).
#[test]
fn the_models_earlier_versions_used_go_once_this_ones_is_in() {
    let (app, model) = set_up();
    let models = app.paths().models();
    let earlier = models.join("sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8");
    std::fs::create_dir_all(&earlier).unwrap();
    std::fs::write(earlier.join("encoder.int8.onnx"), b"an earlier model").unwrap();
    crate::testkit::install_model(&app.paths().gpu_model_dir(), &model::GPU_MODEL);
    let gate = held_partway(&app, &model);
    assert!(earlier.exists(), "gone before the new one is in");
    gate.open();
    eventually("the model in", || here(&app));
    eventually("the earlier model gone", || !earlier.exists());
    assert!(model::is_installed(&app.paths().gpu_model_dir(), &model::GPU_MODEL));
}

/// A disk that fills up is said in plain words, with the room the model
/// takes; a failure of another kind is said as it came.
#[test]
fn a_full_disk_says_the_room_the_model_takes() {
    use anyhow::Context;
    let failed = |kind: ErrorKind| {
        Err::<(), _>(std::io::Error::from(kind)).context("download encoder.int8.weights").unwrap_err()
    };
    let full = why(&failed(ErrorKind::StorageFull), 949_807_475);
    assert_eq!(full, "There's no room for it on your disk. It takes 950 MB.");
    let other = why(&failed(ErrorKind::PermissionDenied), 949_807_475);
    assert!(other.starts_with("download encoder.int8.weights: "), "{other}");
}

mod card;
