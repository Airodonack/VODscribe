//! Transcribing with the graphics card where the processor's model isn't
//! here: the card offered as the first transcription asks, its add-on's
//! download waited for as the speech model's is, and what becomes of a
//! transcription the card doesn't take (decided for 0.7.5: picking the
//! graphics card downloads its parts alone; when the card can't take the job
//! and the processor's model isn't here, the transcription pauses, saying
//! why, and nothing large downloads unasked). The card, its worker and both
//! downloads are the kit's.

use vodscribe_core::stretches::Stretch;
use vodscribe_core::testkit::{Addon, Worker};

use super::*;

const CARD: &str = "NVIDIA GeForce RTX 3080";
const LITTLE_FREE: &str = "Your graphics card has too little memory free.";

/// `set_up`, on a computer with a card that can be used, its add-on served
/// too: nothing of either is here.
fn with_a_card() -> (TestApp, SpeechModel, Addon, Worker) {
    let (app, model) = set_up();
    let card = app.card_program();
    let addon = app.addon();
    addon.served_by(&app.net);
    app.nvidia_smi().shows(CARD, 10_240, 9_000);
    (app, model, addon, card)
}

/// An app whose graphics card transcribes, the add-on installed and chosen,
/// without the processor's model, which is served.
fn on_the_card() -> (TestApp, SpeechModel, Worker) {
    let (app, model) = set_up();
    let card = app.card_worker();
    app.nvidia_smi().shows(CARD, 10_240, 9_000);
    transcribes_with(&app, "gpu");
    (app, model, card)
}

/// Settings' "Transcribe with", as the page saves it.
fn transcribes_with(app: &TestApp, device: &str) {
    let mut settings = app.invoke("get_settings", json!({})).unwrap();
    settings["device"] = device.into();
    app.invoke("set_settings", json!({ "settings": settings })).unwrap();
}

/// "Use graphics card" in the dialog, as the page does it.
fn card_chosen_in_dialog(app: &TestApp) {
    transcribes_with(app, "gpu");
    app.invoke("install_gpu_pack", json!({})).unwrap();
}

fn addon_job(app: &TestApp) -> Option<Value> {
    let jobs = app.invoke("list_jobs", json!({})).unwrap();
    jobs.as_array().unwrap().iter().find(|j| j["kind"] == "addon").cloned()
}

fn request(app: &TestApp, id: i64) -> Stretch {
    app.db().stretch(id).unwrap().unwrap()
}

/// Transcribe asked for a new VOD `name` of a minute: the VOD and the request.
fn transcribe_new(app: &TestApp, name: &str) -> (i64, i64) {
    let vod = app.add_video_file(name, 60.0).id;
    (vod, transcribe(app, vod))
}

/// Once request `id` is paused as the card didn't take it: why.
fn refused(app: &TestApp, id: i64) -> String {
    eventually("the transcription paused", || request(app, id).status == Status::Paused);
    request(app, id).error.expect("why it's paused")
}

fn done(app: &TestApp, vod: i64) -> bool {
    app.db().vod(vod).unwrap().unwrap().status == Status::Done
}

/// A card that can be used is offered beside the processor, each with what
/// it has to download; one too small isn't, nor with none, nor in a build
/// with no pack for it: what Settings asks of a card before it offers the
/// add-on (setup.rs `usable_card`).
#[test]
fn a_card_that_can_be_used_is_offered_with_what_it_downloads() {
    let (app, model, addon, _card) = with_a_card();
    let bytes: u64 = addon.files().iter().map(|(_, b)| b.len() as u64).sum();
    let processor = model.total_bytes();
    assert_eq!(needs(&app), json!({ "processor_bytes": processor, "card": { "name": CARD, "bytes": bytes } }));
    // What it has free now is another matter by the time it's downloaded.
    app.nvidia_smi().shows(CARD, 10_240, 100);
    assert_eq!(needs(&app)["card"]["name"], json!(CARD));
    app.nvidia_smi().shows("NVIDIA GeForce GT 710", 2_048, 1_900);
    assert_eq!(needs(&app), json!({ "processor_bytes": processor, "card": null }));
}

/// "Use graphics card" downloads the add-on and nothing of the speech model;
/// the transcription waits for it, its audio ready, then the card does it;
/// and nothing is asked again, as it downloads or after.
#[test]
fn the_card_chosen_downloads_its_parts_alone_and_the_transcription_waits() {
    let (app, model, addon, card) = with_a_card();
    card.hears(said(10.0, "The Eagle has landed."));
    let recorded = app.net.records(model.host());
    let gate = Gate::new();
    app.net.holds(&addon.files()[1].0, &gate);
    card_chosen_in_dialog(&app);
    gate.reached();
    assert_eq!(needs(&app), Value::Null);
    let (vod, asked_for) = transcribe_new(&app, "Day 3.mp4");
    eventually("its audio ready", || status(&app, asked_for) == Some(Status::Ready));
    let listed = addon_job(&app).unwrap();
    assert_eq!((&listed["running"], &listed["awaited"]), (&json!(true), &json!(true)));
    gate.open();
    eventually("transcribed", || done(&app, vod));
    assert_eq!(lines(&app, vod), ["The Eagle has landed."]);
    assert_eq!(needs(&app), Value::Null);
    assert_eq!((asked(&model, &recorded), here(&app)), (vec![], false));
}

/// Cancel on the add-on's download does what the speech model's does:
/// what waited is paused, what it had goes, it isn't begun again unasked, at
/// the next start either, and the next transcription asks. Chosen again at
/// once, before the canceled one has ended, it begins once that has.
#[test]
fn canceling_the_add_on_pauses_what_waited_and_the_next_asks() {
    let (app, _model, addon, card) = with_a_card();
    card.hears(said(10.0, "The Eagle has landed."));
    let gate = Gate::new();
    app.net.holds(&addon.files()[1].0, &gate);
    card_chosen_in_dialog(&app);
    gate.reached();
    let (vod, asked_for) = transcribe_new(&app, "Day 3.mp4");
    eventually("its audio ready", || status(&app, asked_for) == Some(Status::Ready));
    app.invoke("cancel_job", json!({ "kind": "addon", "id": 0 })).unwrap();
    assert_eq!(status(&app, asked_for), Some(Status::Paused));
    assert!(needs(&app).is_object());
    gate.open();
    eventually("its line gone", || addon_job(&app).is_none());
    opened(&app);
    assert_eq!((addon_job(&app), job(&app)), (None, None), "begun again unasked");

    let app = TestApp::on(app.quit());
    addon.served_by(&app.net);
    let _card = app.card_program();
    app.nvidia_smi().shows(CARD, 10_240, 9_000);
    opened(&app);
    assert_eq!((addon_job(&app), job(&app)), (None, None), "begun again unasked at the next start");

    let gate = Gate::new();
    app.net.holds(&addon.files()[1].0, &gate);
    card_chosen_in_dialog(&app);
    gate.reached();
    app.invoke("cancel_job", json!({ "kind": "addon", "id": 0 })).unwrap();
    card_chosen_in_dialog(&app);
    app.invoke("resume_vod", json!({ "id": vod })).unwrap();
    gate.open();
    app.net.let_go();
    eventually("transcribed", || done(&app, vod));
}

/// An add-on that didn't download stays in the list, saying why, as the
/// speech model does, and what waited waits on; tried again, it's done. At
/// the next start it's tried by itself, for what waits.
#[test]
fn a_failed_add_on_stays_listed_and_what_waited_waits_on() {
    let (app, model) = set_up();
    let _card = app.card_program();
    let addon = app.addon();
    app.nvidia_smi().shows(CARD, 10_240, 9_000);
    let refusals = AtomicUsize::new(0);
    app.net.replies(&addon.files()[1].0, move |_| {
        (refusals.fetch_add(1, Ordering::SeqCst) < 2).then(|| Reply::status(404))
    });
    addon.served_by(&app.net);
    // Held till the transcription waits for it: one asked for once it has
    // failed tries it again.
    let gate = Gate::new();
    app.net.holds(&addon.files()[0].0, &gate);
    card_chosen_in_dialog(&app);
    let (vod, asked_for) = transcribe_new(&app, "Day 3.mp4");
    gate.open();
    let failure = |app: &TestApp| addon_job(app).and_then(|j| j["error"].as_str().map(String::from));
    eventually("its failure listed", || failure(&app).is_some());
    assert!(failure(&app).unwrap().contains("404"));
    eventually("its audio ready", || status(&app, asked_for) == Some(Status::Ready));
    assert_eq!(needs(&app), Value::Null, "chosen already");

    // Another transcription tries it again: it fails again.
    let (other, _) = transcribe_new(&app, "Day 4.mp4");
    eventually("its failure listed again", || failure(&app).is_some());
    let app = TestApp::on_with(app.quit(), |fakes| addon.served_by(fakes.net));
    let _card = app.card_program();
    app.nvidia_smi().shows(CARD, 10_240, 9_000);
    opened(&app);
    eventually("both transcribed", || done(&app, vod) && done(&app, other));
    assert!(model.total_bytes() > 0 && !here(&app), "the speech model downloaded too");
}

/// A card that can't take the job, the processor's model not here: the
/// transcription pauses with why, and nothing downloads. Try again tries the
/// card again.
#[test]
fn a_job_the_card_cant_take_pauses_saying_why_and_downloads_nothing() {
    let (app, model, card) = on_the_card();
    card.hears(said(10.0, "The Eagle has landed."));
    let recorded = app.net.records(model.host());
    app.nvidia_smi().shows(CARD, 10_240, 1_000);
    let (vod, asked_for) = transcribe_new(&app, "Day 3.mp4");
    assert_eq!(refused(&app, asked_for), LITTLE_FREE);
    // Its row says it, as the transcript does.
    let row = app.db().vod(vod).unwrap().unwrap();
    assert_eq!((row.status, row.error.as_deref()), (Status::Paused, Some(LITTLE_FREE)));
    app.nvidia_smi().shows(CARD, 2_048, 1_900);
    app.invoke("resume_vod", json!({ "id": vod })).unwrap();
    eventually("refused again", || {
        request(&app, asked_for).error.as_deref() == Some("Your graphics card has too little memory.")
    });
    assert_eq!((job(&app), asked(&model, &recorded)), (None, vec![]), "downloaded unasked");
    eventually("paused", || status(&app, asked_for) == Some(Status::Paused));
    app.nvidia_smi().shows(CARD, 10_240, 9_000);
    app.invoke("resume_vod", json!({ "id": vod })).unwrap();
    eventually("transcribed by the card", || done(&app, vod));
    assert_eq!(app.db().vod(vod).unwrap().unwrap().note.as_deref(), Some("Transcribed with the graphics card."));
}

/// A card that fails partway: the transcription pauses with the lines so
/// far, and "Use processor" downloads its model and goes on from there.
/// What Settings has stays: the next VOD is the card's.
#[test]
fn use_processor_goes_on_from_the_lines_so_far_and_leaves_the_setting() {
    let (app, model, card) = on_the_card();
    let words = [said(10.0, "The Eagle has landed."), said(150.0, "Said later on.")].concat();
    card.hears(words.clone());
    app.worker().hears(words);
    card.fails_at(100.0, "CUDA failed with error out of memory");
    let vod = app.add_video_file("Day 3.mp4", 180.0).id;
    let asked_for = transcribe(&app, vod);
    assert_eq!(refused(&app, asked_for), "Your graphics card ran into a problem.");
    assert_eq!(lines(&app, vod), ["The Eagle has landed."], "the lines so far");
    assert!(request(&app, asked_for).reached.is_some());
    assert_eq!(job(&app), None, "downloaded unasked");

    let gate = Gate::new();
    app.net.holds(&model.files()[1].0, &gate);
    app.invoke("use_processor", json!({ "id": vod })).unwrap();
    gate.reached();
    let waiting = request(&app, asked_for);
    assert_eq!(waiting.status, Status::Ready);
    assert!(waiting.refused().is_some(), "the card would be tried again");
    let listed = job(&app).unwrap();
    assert_eq!((&listed["running"], &listed["awaited"]), (&json!(true), &json!(false)));
    // The card goes on with the others meanwhile.
    card.works();
    let (other, _) = transcribe_new(&app, "Day 4.mp4");
    eventually("the other transcribed by the card", || done(&app, other));
    assert!(!here(&app));

    gate.open();
    eventually("transcribed", || done(&app, vod));
    assert_eq!(lines(&app, vod), ["The Eagle has landed.", "Said later on."]);
    assert_eq!(app.db().vod(vod).unwrap().unwrap().note.as_deref(), Some("Transcribed with the processor."));
    assert_eq!(app.invoke("get_settings", json!({})).unwrap()["device"], json!("gpu"));
}

/// The processor's download canceled: what it was to do is paused again,
/// still saying why the card didn't take it; what the card has waiting isn't
/// touched. A quit partway carries it on instead.
#[test]
fn canceling_the_processors_download_pauses_only_what_it_was_to_do() {
    let (app, model, card) = on_the_card();
    app.nvidia_smi().shows(CARD, 10_240, 1_000);
    let (vod, asked_for) = transcribe_new(&app, "Day 3.mp4");
    assert_eq!(refused(&app, asked_for), LITTLE_FREE);
    app.nvidia_smi().shows(CARD, 10_240, 9_000);
    let held = Gate::new();
    card.holds(&held);
    let (_, on_it) = transcribe_new(&app, "Day 4.mp4");
    held.reached();
    let (last, waiting) = transcribe_new(&app, "Day 5.mp4");
    eventually("its audio ready", || status(&app, waiting) == Some(Status::Ready));

    let gate = Gate::new();
    app.net.holds(&model.files()[1].0, &gate);
    app.invoke("use_processor", json!({ "id": vod })).unwrap();
    gate.reached();
    cancel_job(&app);
    assert_eq!(refused(&app, asked_for), LITTLE_FREE);
    assert_eq!(status(&app, waiting), Some(Status::Ready));
    assert_eq!(status(&app, on_it), Some(Status::Transcribing));
    gate.open();
    held.open();
    eventually("the others transcribed", || done(&app, last));

    app.net.let_go();
    let gate = Gate::new();
    app.net.holds(&model.files()[1].0, &gate);
    app.invoke("use_processor", json!({ "id": vod })).unwrap();
    gate.reached();
    let app = TestApp::on_with(app.quit(), |fakes| model.served_by(fakes.net));
    opened(&app);
    eventually("transcribed after the quit", || done(&app, vod));
}

/// Settings downloads nothing by itself: with the add-on removed, or the
/// processor picked, and no speech model here, nothing begins, what waited
/// is paused, and the next transcription asks.
#[test]
fn what_settings_has_changed_downloads_nothing_and_the_next_asks() {
    for change in ["remove", "processor"] {
        let (app, model, card) = on_the_card();
        let recorded = app.net.records(model.host());
        assert_eq!(needs(&app), Value::Null);
        app.nvidia_smi().shows(CARD, 10_240, 1_000);
        drop(card);
        let (vod, asked_for) = transcribe_new(&app, "Day 3.mp4");
        refused(&app, asked_for);
        match change {
            "remove" => _ = app.invoke("remove_gpu_pack", json!({})).unwrap(),
            _ => transcribes_with(&app, "cpu"),
        }
        assert!(needs(&app).is_object(), "{change}");
        app.invoke("resume_vod", json!({ "id": vod })).unwrap_err();
        opened(&app);
        assert_eq!((job(&app), addon_job(&app)), (None, None), "{change}");
        assert_eq!(asked(&model, &recorded), [], "{change}");
    }
}

/// The processor picked in Settings, without its model, while the card has
/// transcriptions waiting: they pause, rather than wait for a download that
/// isn't coming, and the one under way goes on. Resuming one asks
/// (`device_changed`). With the card picked again, the card does it.
#[test]
fn what_waited_for_the_card_pauses_once_the_processor_is_picked() {
    let (app, _model, card) = on_the_card();
    let held = Gate::new();
    card.holds(&held);
    let (vod, _) = transcribe_new(&app, "Day 3.mp4");
    held.reached();
    let (other, waiting) = transcribe_new(&app, "Day 4.mp4");
    eventually("its audio ready", || status(&app, waiting) == Some(Status::Ready));
    transcribes_with(&app, "cpu");
    assert_eq!(status(&app, waiting), Some(Status::Paused));
    assert_eq!(request(&app, waiting).error, None, "the card's refusal, though it wasn't asked");
    app.invoke("resume_vod", json!({ "id": other })).unwrap_err();
    held.open();
    eventually("the one under way transcribed", || done(&app, vod));
    assert_eq!((job(&app), addon_job(&app)), (None, None));
    transcribes_with(&app, "gpu");
    app.invoke("resume_vod", json!({ "id": other })).unwrap();
    eventually("transcribed by the card", || done(&app, other));
}

/// The processor picked in Settings with the add-on here: the question is
/// its download alone, as the card was turned down there (`transcription_needs`).
#[test]
fn a_card_turned_down_in_settings_isnt_offered_again() {
    let (app, model, _card) = on_the_card();
    transcribes_with(&app, "cpu");
    assert_eq!(needs(&app), json!({ "processor_bytes": model.total_bytes(), "card": null }));
}

/// An update that changes the add-on: its user agreed to it once, so the
/// next transcription downloads the new one unasked (`gpu::was_installed`);
/// not once the card is gone, when it asks for the processor's.
#[test]
fn a_changed_add_on_downloads_at_the_next_transcription_unasked() {
    let (app, model, addon, _card) = with_a_card();
    transcribes_with(&app, "gpu");
    let pack = app.paths().gpu_pack();
    std::fs::create_dir_all(&pack).unwrap();
    std::fs::write(pack.join("installed"), "1").unwrap();
    opened(&app);
    assert_eq!(addon_job(&app), None, "begun before one was asked for");
    app.nvidia_smi().shows("NVIDIA GeForce GT 710", 2_048, 1_900);
    assert_eq!(needs(&app), json!({ "processor_bytes": model.total_bytes(), "card": null }));
    app.nvidia_smi().shows(CARD, 10_240, 9_000);
    assert_eq!(needs(&app), Value::Null);
    let (vod, _) = transcribe_new(&app, "Day 3.mp4");
    eventually("transcribed", || done(&app, vod));
    assert!(!addon.files().is_empty() && !here(&app));
}
