//! Deno's download behind the library, which some YouTube VODs need: asked
//! for as the page opens, where setup never shows too; a job in the list,
//! with Cancel; stopped by Repair; and named when yt-dlp's update waits for
//! it (setup.rs `begin_deno`, `downloading_deno`, `stop_deno`).

use vodscribe_core::testkit::Gate;

use super::*;

/// A computer with yt-dlp and ffmpeg of its own, on its PATH, and no
/// JavaScript runtime: setup never shows there.
fn has_its_own_tools(app: &TestApp) {
    app.lacks_yt_dlp();
    std::fs::remove_file(app.ffmpeg.path()).unwrap();
    let system = app.paths().root.with_file_name("system");
    on_the_path(&system, "yt-dlp");
    on_the_path(&system, "ffmpeg");
    vodscribe_core::testkit::tools::path_for(&app.paths().bin(), std::slice::from_ref(&system));
}

/// The page opened, as it asks for what's still to come then.
fn opened(app: &TestApp) {
    app.invoke("download_speech_model", json!({ "asked": false })).unwrap();
}

/// The page opened on `app`, its tools there: Deno is asked for, the
/// install that does ended.
fn deno_asked_for(app: &TestApp) {
    let status = ask(app, "setup_status").unwrap();
    assert_eq!(
        (&status["yt_dlp"], &status["ffmpeg"], &status["js_runtime"]),
        (&json!(true), &json!(true), &json!(false))
    );
    let (asked, done) = (app.net.records(deps::deno().unwrap().url), Heard::of(app, "setup-done"));
    opened(app);
    assert_eq!(done.first(), Value::Null);
    assert!(!asked.requests().is_empty(), "Deno wasn't asked for");
}

/// Deno's download held after its first thousand bytes, the page opened, and
/// the speech model there, so nothing else downloads: the gate, and the
/// install's end as the page hears it. Let go, what comes isn't Deno, and
/// it's thrown away.
fn held_deno(app: &TestApp) -> (Gate, Heard<'_>) {
    app.worker();
    let (url, gate) = (deps::deno().unwrap().url, Gate::new());
    app.net.serves(url, vec![0; 2_000]);
    app.net.holds_partway(url, 1_000, &gate);
    let done = Heard::of(app, "setup-done");
    opened(app);
    gate.reached();
    (gate, done)
}

/// Its line in the list of jobs, if it has one.
fn job(app: &TestApp) -> Option<Value> {
    let jobs = app.invoke("list_jobs", json!({})).unwrap();
    jobs.as_array().unwrap().iter().find(|j| j["kind"] == "deno").cloned()
}

/// Deno, which some YouTube VODs need, comes though setup never shows, as
/// the computer has yt-dlp and ffmpeg: it's downloaded as the page opens,
/// behind the library (setup.rs `begin_deno`).
#[test]
fn deno_is_downloaded_where_setup_never_shows() {
    let _turn = turn();
    let app = TestApp::new();
    has_its_own_tools(&app);
    deno_asked_for(&app);
}

/// Repair deletes VODscribe's own Deno, and on such a computer, where no
/// setup follows it, it's downloaded again all the same (setup.rs
/// `clear_cache`: "setup runs again afterwards").
#[test]
fn deno_is_downloaded_again_after_a_repair_where_setup_never_shows() {
    let _turn = turn();
    let app = TestApp::new();
    has_its_own_tools(&app);
    on_the_path(&app.paths().bin(), "deno");
    assert_eq!(ask(&app, "setup_status").unwrap()["js_runtime_managed"], json!(true));
    ask(&app, "clear_cache").unwrap();
    deno_asked_for(&app);
}

/// Deno is asked for as the page opens though the speech model is here: one
/// may have failed without the other, as at a start without a connection
/// (setup.ts `moreToCome`: "either can be here without the other, as each
/// may fail or be canceled alone").
#[test]
fn deno_is_downloaded_though_the_speech_model_is_here() {
    let _turn = turn();
    let app = TestApp::new();
    app.worker();
    assert_eq!(ask(&app, "setup_status").unwrap()["model"], json!(true));
    deno_asked_for(&app);
}

/// While it downloads behind the library, Deno is a job in the list, named
/// as setup's screen names it, with how far it is; ended, though it failed,
/// it's gone (setup.rs `begin_deno`: "quiet if it fails, as setup is about
/// Deno").
#[test]
fn deno_downloading_is_a_job_with_how_far_it_is() {
    let _turn = turn();
    let app = TestApp::new();
    let (gate, done) = held_deno(&app);
    let along = 1_000.0 / deps::deno().unwrap().size as f64;
    let progress = |j: Value| j["progress"].as_f64();
    eventually("its progress listed", || job(&app).and_then(progress).is_some_and(|p| (p - along).abs() < 1e-12));
    let listed = job(&app).unwrap();
    let expected = json!({
        "kind": "deno",
        "id": 0,
        "label": "YouTube helper",
        "running": true,
        "progress": listed["progress"],
        "error": null,
    });
    assert_eq!(listed, expected);
    let told = || app.heard("jobs").pop();
    eventually("the page told of it", || told().is_some_and(|jobs| jobs[0]["kind"] == "deno"));
    gate.open();
    assert_eq!(done.first(), Value::Null);
    assert_eq!(job(&app), None);
    eventually("the page told it's over", || told() == Some(json!([])));
}

/// Cancel in the list stops Deno's download, and the page's next opening, as
/// a start's, asks for it again (jobs.ts `cancelHint`: "Cancel: it downloads
/// when VODscribe next starts"): what came of it stays for that (core deps.rs
/// `install`: "What an earlier one that was stopped").
#[test]
fn canceled_deno_comes_at_the_next_start() {
    let _turn = turn();
    let app = TestApp::new();
    let (_gate, done) = held_deno(&app);
    app.invoke("cancel_job", json!({ "kind": "deno", "id": 0 })).unwrap();
    assert_eq!(done.first(), Value::Null);
    assert_eq!(job(&app), None);
    let files = std::fs::read_dir(app.paths().bin()).unwrap().map(|e| e.unwrap().file_name());
    let left: Vec<_> = files.filter(|n| n.to_string_lossy().starts_with("deno")).collect();
    assert_eq!(left, ["deno.download.part"]);
    let recorded = app.net.records(deps::deno().unwrap().url);
    opened(&app);
    eventually("it's asked for again", || !recorded.requests().is_empty());
}

/// yt-dlp's update waits for Deno too, and says what for by the name the
/// jobs list has for it, as setup looks over (setup.rs `update_yt_dlp`).
#[test]
fn yt_dlps_update_says_it_waits_for_deno() {
    let _turn = turn();
    let app = TestApp::new();
    let (gate, done) = held_deno(&app);
    let refused = ask(&app, "update_yt_dlp").unwrap_err();
    assert_eq!(refused, json!("The YouTube helper is still downloading. Try again when it's done."));
    gate.open();
    done.first();
}

/// Repair stops Deno's download, as it does the speech model's, and leaves
/// nothing of it (setup.rs `clear_cache`).
#[test]
fn repair_stops_denos_download_and_leaves_nothing_of_it() {
    let _turn = turn();
    let app = TestApp::new();
    let (_gate, done) = held_deno(&app);
    ask(&app, "clear_cache").unwrap();
    assert_eq!(done.first(), Value::Null);
    assert_eq!((job(&app), ask(&app, "cache_size")), (None, Ok(json!(0))));
}

/// A repair refused, as the GPU add-on is being removed or downloaded,
/// leaves Deno's download going (setup.rs `clear`).
#[test]
fn a_refused_repair_leaves_denos_download_going() {
    let _turn = turn();
    let app = TestApp::new();
    let (gate, done) = held_deno(&app);
    let removing = Claim::take(&app.state().gpu).expect("free");
    assert_eq!(ask(&app, "clear_cache"), Err(json!(super::PARTS_BUSY)));
    assert!(job(&app).is_some() && done.all().is_empty(), "stopped for nothing");
    drop(removing);
    gate.open();
    done.first();
}

/// Stopped for a repair that then can't delete everything, Deno is
/// downloaded again (setup.rs `clear_cache`: "Stopped for a repair that
/// couldn't, Deno is still to come"): here a file is where the GPU
/// add-on's folder would be.
#[test]
fn a_repair_that_cant_has_deno_downloaded_again() {
    let _turn = turn();
    let app = TestApp::new();
    // Its tools aren't VODscribe's, for Repair to delete.
    has_its_own_tools(&app);
    let (_gate, done) = held_deno(&app);
    let pack = app.paths().gpu_pack();
    std::fs::create_dir_all(pack.parent().unwrap()).unwrap();
    std::fs::write(&pack, b"").unwrap();
    let recorded = app.net.records(deps::deno().unwrap().url);
    ask(&app, "clear_cache").unwrap_err();
    assert_eq!(done.first(), Value::Null);
    eventually("it's asked for again", || !recorded.requests().is_empty());
}
