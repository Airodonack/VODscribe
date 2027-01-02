//! An ffmpeg or a Deno an older version of VODscribe installed, and this one
//! is pinned to another build: that comes behind the library as the page opens,
//! a job in the list with Cancel, the one there in use meanwhile
//! (newer_tools.rs; the replacing itself is core deps/tests/renew.rs's). What
//! the fake network serves isn't the build pinned, so none here is replaced.

use vodscribe_core::testkit::{Gate, Recorded};

use super::*;

/// The programs, by their jobs' ids.
const PINS: [fn() -> Option<deps::Dep>; 2] = [deps::ffmpeg, deps::deno];

fn url(id: usize) -> &'static str {
    PINS[id]().unwrap().url
}

/// An app with both tools there, each of an older build, and the speech model,
/// so nothing else downloads.
fn behind() -> TestApp {
    let app = TestApp::new();
    app.worker();
    let bin = app.paths().bin();
    on_the_path(&bin, "deno");
    for pinned in PINS {
        let name = pinned().unwrap().name;
        let size = std::fs::metadata(deps::managed_path(&bin, name)).unwrap().len();
        let record = json!({ "sha256": "0".repeat(64), "size": size, "version": "0.7.5" });
        std::fs::write(bin.join(format!("{name}.json")), record.to_string()).unwrap();
    }
    app
}

/// The download of tool `id` held after its first percent.
fn held(app: &TestApp, id: usize) -> Gate {
    let (size, gate) = (PINS[id]().unwrap().size, Gate::new());
    app.net.serves(url(id), vec![0; (size / 50) as usize]);
    app.net.holds_partway(url(id), size / 100 + 1, &gate);
    gate
}

/// The page opened, as it asks for what's still to come then.
fn opened(app: &TestApp) {
    app.invoke("carry_on_downloads", json!({})).unwrap();
}

fn jobs(app: &TestApp) -> Value {
    app.invoke("list_jobs", json!({})).unwrap()
}

fn job(id: usize, label: &str, progress: Value) -> Value {
    json!({ "kind": "newer", "id": id, "label": label, "running": true, "progress": progress, "error": null, "awaited": false })
}

/// The files in the app's folder for its tools that begin with `name`.
fn files_of(app: &TestApp, name: &str) -> Vec<String> {
    let files = std::fs::read_dir(app.paths().bin()).unwrap();
    let mut files: Vec<String> = files.map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    files.retain(|file| file.starts_with(name));
    files.sort();
    files
}

fn asked(recorded: &Recorded) -> usize {
    recorded.requests().len()
}

/// Both come as the page opens, one after the other, each a job named as
/// setup names it, with how far it is; the page opened again begins no
/// other. Failed, they say nothing, the ones there stay, and the next start
/// asks again (newer_tools.rs: "it says nothing if it fails: the next start
/// tries again").
#[test]
fn newer_tools_come_one_after_the_other_as_jobs() {
    let _turn = turn();
    let app = behind();
    let gates = [held(&app, 0), held(&app, 1)];
    let recorded = [0, 1].map(|id| app.net.records(url(id)));
    opened(&app);
    gates[0].reached();
    eventually("its progress listed", || jobs(&app) == json!([job(0, "Video reader", json!(0.01))]));
    opened(&app);
    assert_eq!((asked(&recorded[0]), asked(&recorded[1])), (1, 0));
    assert_eq!(ask(&app, "setup_status").unwrap()["ffmpeg_managed"], json!(true), "the one there is in use");
    gates[0].open();
    gates[1].reached();
    eventually("the other listed", || jobs(&app) == json!([job(1, "YouTube helper", json!(0.01))]));
    gates[1].open();
    app.state().newer_tools.over();
    assert_eq!(jobs(&app), json!([]));
    assert_eq!((asked(&recorded[0]), asked(&recorded[1])), (1, 1));
    assert_eq!(app.heard("setup-done").len(), 0);
    assert!(deps::managed_path(&app.paths().bin(), "ffmpeg").is_file());
    let before = asked(&recorded[0]);
    eventually("the next start asks again", || {
        opened(&app);
        asked(&recorded[0]) > before
    });
}

/// Nothing downloads where the tools are the builds pinned, or the computer's
/// own: 0.7.5 itself has the builds every version before it had (newer_tools.rs
/// `begin`).
#[test]
fn nothing_downloads_where_the_tools_arent_behind() {
    let _turn = turn();
    let app = TestApp::new();
    app.worker();
    let recorded = [0, 1].map(|id| app.net.records(url(id)));
    on_the_path(&app.paths().bin(), "deno");
    opened(&app);
    std::fs::remove_file(app.ffmpeg.path()).unwrap();
    let system = app.paths().root.with_file_name("system");
    on_the_path(&system, "ffmpeg");
    vodscribe_core::testkit::tools::path_for(&app.paths().bin(), std::slice::from_ref(&system));
    opened(&app);
    assert_eq!(jobs(&app), json!([]));
    app.state().newer_tools.end();
    assert_eq!((asked(&recorded[0]), asked(&recorded[1])), (0, 0));
}

/// Canceled, what came of it goes, the one there stays, the other still
/// comes, and the next start doesn't ask for it again (jobs.ts `cancelHint`:
/// "Cancel: the one you have stays in use").
#[test]
fn a_canceled_newer_tool_isnt_asked_for_at_the_next_start() {
    let _turn = turn();
    let app = behind();
    let (_gate, other) = (held(&app, 0), held(&app, 1));
    let recorded = app.net.records(url(0));
    opened(&app);
    eventually("it's listed", || jobs(&app)[0]["id"] == json!(0));
    // (Another's Cancel, pressed as that one ended, isn't this one's.)
    app.invoke("cancel_job", json!({ "kind": "newer", "id": 1 })).unwrap();
    assert_eq!(files_of(&app, "ffmpeg.turned-down"), Vec::<String>::new());
    app.invoke("cancel_job", json!({ "kind": "newer", "id": 0 })).unwrap();
    other.reached();
    assert_eq!(files_of(&app, "ffmpeg.download"), Vec::<String>::new());
    assert!(deps::managed_path(&app.paths().bin(), "ffmpeg").is_file());
    other.open();
    eventually("both are over", || jobs(&app) == json!([]));
    let before = asked(&recorded);
    opened(&app);
    eventually("that's over too", || jobs(&app) == json!([]));
    app.state().newer_tools.end();
    assert_eq!(asked(&recorded), before);
}

/// yt-dlp's update, and Deno's own first download, don't wait for a newer
/// ffmpeg, which is over a hundred MB (newer_tools.rs: "nothing waits for
/// this").
#[test]
fn nothing_waits_for_a_newer_tool() {
    let _turn = turn();
    let app = behind();
    let gate = held(&app, 0);
    opened(&app);
    gate.reached();
    for name in ["deno", "deno.json"] {
        let file =
            if name == "deno" { deps::managed_path(&app.paths().bin(), name) } else { app.paths().bin().join(name) };
        std::fs::remove_file(file).unwrap();
    }
    let (recorded, done) = (app.net.records(url(1)), Heard::of(&app, "setup-done"));
    opened(&app);
    assert_eq!(done.first(), Value::Null);
    assert!(asked(&recorded) > 0);
    eventually("yt-dlp can be updated", || Claim::take(&app.state().setup).is_some());
    assert_eq!(jobs(&app)[0]["kind"], json!("newer"), "it goes on");
}

/// Repair stops the download and leaves nothing of it (setup.rs `clear`).
#[test]
fn repair_stops_a_newer_tool_and_leaves_nothing_of_it() {
    let _turn = turn();
    let app = behind();
    let _gate = held(&app, 0);
    opened(&app);
    eventually("it's listed", || jobs(&app)[0]["id"] == json!(0));
    ask(&app, "clear_cache").unwrap();
    assert_eq!((jobs(&app), ask(&app, "cache_size")), (json!([]), Ok(json!(0))));
    assert_eq!(files_of(&app, ""), Vec::<String>::new());
}

/// A repair that then can't delete the tools has it downloaded again, as
/// Deno is; one refused leaves it going (setup.rs `clear_cache`: "one that's
/// still here may be behind its pin").
#[cfg(unix)]
#[test]
fn a_repair_that_cant_has_a_newer_tool_downloaded_again() {
    use std::os::unix::fs::PermissionsExt;
    let _turn = turn();
    let app = behind();
    let _gate = held(&app, 0);
    opened(&app);
    eventually("it's listed", || jobs(&app)[0]["id"] == json!(0));
    let removing = Claim::take(&app.state().gpu).expect("free");
    assert_eq!(ask(&app, "clear_cache"), Err(json!(PARTS_BUSY)));
    assert_eq!(jobs(&app)[0]["id"], json!(0), "stopped for nothing");
    drop(removing);
    let recorded = app.net.records(url(0));
    // A folder nothing can be deleted from.
    let bin = app.paths().bin();
    let writable = |mode| std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(mode)).unwrap();
    writable(0o500);
    let refused = ask(&app, "clear_cache");
    writable(0o700);
    refused.unwrap_err();
    eventually("it's asked for again", || asked(&recorded) > 0);
}
