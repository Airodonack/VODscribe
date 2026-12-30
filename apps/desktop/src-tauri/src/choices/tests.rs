//! The specs of the page's remembered choices (choices.rs): kept through
//! `keep_choice`, read through `kept_choices`, as the page does.

use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tauri::Manager;
use vodscribe_core::choices::{self, MAX_VALUE};
use vodscribe_core::testkit::{Gate, eventually};

use crate::testkit::{Folder, TestApp};

/// Every choice kept, as the page reads them before it shows.
fn kept(app: &TestApp) -> Value {
    app.invoke("kept_choices", json!({})).unwrap()
}

/// "Remembered choices last after a restart. The volume, the speed, captions
/// on or off, whether chat shows and the other choices VODscribe remembers
/// were forgotten at every restart" (CHANGELOG.md, 0.7.0 Fixes).
#[test]
fn a_choice_kept_is_there_after_a_restart() {
    let app = TestApp::new();
    assert_eq!(kept(&app), json!({}));
    app.invoke("keep_choice", json!({ "key": "vodscribe.volume", "value": "0.4" })).unwrap();
    app.invoke("keep_choice", json!({ "key": "vodscribe.speed", "value": "1.5" })).unwrap();
    app.invoke("keep_choice", json!({ "key": "vodscribe.volume", "value": "0.6" })).unwrap();
    assert_eq!(kept(&app), json!({ "vodscribe.volume": "0.6", "vodscribe.speed": "1.5" }));

    let app = TestApp::on(app.quit());
    assert_eq!(kept(&app), json!({ "vodscribe.volume": "0.6", "vodscribe.speed": "1.5" }));
}

/// Makes choice `key`, as the page sends it.
fn choose(app: &TestApp, key: &str, value: &str) {
    app.invoke("keep_choice", json!({ "key": key, "value": value })).unwrap();
}

/// The page makes `choices`, each once the one before is answered, on a thread
/// of its own: a test that holds the disk goes on, and lets it go, though one
/// is never answered.
fn page_chooses(app: &TestApp, choices: &'static [(&str, &str)]) -> JoinHandle<()> {
    let handle = app.handle().clone();
    std::thread::spawn(move || {
        for (key, value) in choices {
            super::keep_choice(handle.state(), key.to_string(), value.to_string()).unwrap();
        }
    })
}

/// Whether the page has its answers (`page_chooses`) within five seconds.
fn answered(page: &JoinHandle<()>) -> bool {
    let until = Instant::now() + Duration::from_secs(5);
    while !page.is_finished() && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(2));
    }
    page.is_finished()
}

/// Lets the disk go a moment from now, while the app quits.
fn goes_on_soon(disk: &Gate) -> JoinHandle<()> {
    let disk = disk.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(200));
        disk.open();
    })
}

/// "One counts as soon as it's made, in memory, and is written beside that"
/// (choices.rs, module doc): while the disk takes its time with the first, the
/// next ones are answered, and a page loaded meanwhile has them all, as last
/// made. So has the next start: "an older state never lands over a newer"
/// (`Kept::begin`).
#[test]
fn choices_count_at_once_while_the_disk_is_busy() {
    let app = TestApp::new();
    let disk = Gate::new();
    app.holds_writes(&app.paths().choices(), &disk);
    let page = page_chooses(
        &app,
        &[
            ("vodscribe.library", "hidden"),
            ("vodscribe.pane", "hidden"),
            ("vodscribe.volume", "0.4"),
            ("vodscribe.volume", "0.6"),
        ],
    );
    disk.reached();
    let read = answered(&page).then(|| kept(&app));
    disk.open();
    page.join().unwrap();
    let last = json!({ "vodscribe.library": "hidden", "vodscribe.pane": "hidden", "vodscribe.volume": "0.6" });
    assert_eq!(read.as_ref(), Some(&last), "waited for the disk");
    let app = TestApp::on(app.quit());
    assert_eq!(kept(&app), last);
}

/// "waits for the choices made to be in their file" (choices.rs,
/// `Kept::finish`): the app quits right after two choices, the disk still busy
/// with the first, and both are in the file as its process ends.
#[test]
fn a_quit_waits_for_the_disk_to_have_the_last_choices() {
    let app = TestApp::new();
    let disk = Gate::new();
    app.holds_writes(&app.paths().choices(), &disk);
    let page = page_chooses(&app, &[("vodscribe.library", "hidden"), ("vodscribe.pane", "hidden")]);
    disk.reached();
    answered(&page);
    let disk = goes_on_soon(&disk);
    crate::quit(app.handle());
    let left = choices::load(&app.paths().choices()).unwrap();
    disk.join().unwrap();
    page.join().unwrap();
    assert_eq!(json!(left), json!({ "vodscribe.library": "hidden", "vodscribe.pane": "hidden" }));
}

/// "till `until` at the latest" (choices.rs, `Kept::finish`), which is
/// lib.rs's `DISK_WAIT`: a disk that doesn't answer keeps no quit for good.
#[test]
fn a_quit_does_not_wait_for_good_for_a_disk_that_does_not_answer() {
    let app = TestApp::new();
    let disk = Gate::new();
    app.holds_writes(&app.paths().choices(), &disk);
    let page = page_chooses(&app, &[("vodscribe.library", "hidden")]);
    disk.reached();
    let asked = Instant::now();
    crate::quit(app.handle());
    let took = asked.elapsed();
    disk.open();
    page.join().unwrap();
    assert!(took < Duration::from_secs(10), "{took:?}");
}

/// "Tried again now if there's been another choice since, else at the next
/// one, or as the app quits" (choices.rs, `Inner::write`). A folder where the
/// file is written first has the write fail, as a full disk does.
#[test]
fn choices_that_could_not_be_written_are_tried_again() {
    let app = TestApp::new();
    let file = app.paths().choices();
    let first = file.with_extension("tmp");
    std::fs::create_dir(&first).unwrap();
    let tried = || app.choices().finish(Instant::now() + Duration::from_secs(30));
    choose(&app, "vodscribe.volume", "0.4");
    tried();
    assert_eq!(kept(&app), json!({ "vodscribe.volume": "0.4" }), "forgotten, as it couldn't be written");
    assert!(!file.exists());
    std::fs::remove_dir(&first).unwrap();
    // The next choice.
    choose(&app, "vodscribe.speed", "1.5");
    eventually("written with the next choice", || file.exists());
    tried();
    assert_eq!(json!(choices::load(&file).unwrap()), json!({ "vodscribe.volume": "0.4", "vodscribe.speed": "1.5" }));
    // The app's quit.
    std::fs::create_dir(&first).unwrap();
    choose(&app, "vodscribe.speed", "2");
    tried();
    std::fs::remove_dir(&first).unwrap();
    let app = TestApp::on(app.quit());
    assert_eq!(kept(&app), json!({ "vodscribe.volume": "0.4", "vodscribe.speed": "2" }));
}

/// "refused (and nothing changed) if it doesn't fit" (choices.rs, `keep`
/// in core): the page is told it wasn't kept, and the choice stays as it was.
#[test]
fn a_choice_too_long_to_keep_is_refused_and_the_old_one_stays() {
    let app = TestApp::new();
    app.invoke("keep_choice", json!({ "key": "vodscribe.search", "value": "[\"chat\"]" })).unwrap();
    let refused = app.invoke("keep_choice", json!({ "key": "vodscribe.search", "value": "x".repeat(MAX_VALUE + 1) }));
    assert!(refused.is_err());
    assert_eq!(kept(&app), json!({ "vodscribe.search": "[\"chat\"]" }));
    let app = TestApp::on(app.quit());
    assert_eq!(kept(&app), json!({ "vodscribe.search": "[\"chat\"]" }));
}

/// Choices that can't be read as the app starts aren't lost: "tried again at
/// each use, and nothing is written over them till then" (choices.rs,
/// `Now`). A folder in the file's place can't be read, as a file another
/// program has locked can't on Windows.
#[test]
fn choices_that_cannot_be_read_yet_are_not_written_over() {
    let app = TestApp::new();
    app.invoke("keep_choice", json!({ "key": "vodscribe.volume", "value": "0.4" })).unwrap();
    let folder: Folder = app.quit();
    let file = folder.paths().choices();
    let away = file.with_extension("away");
    std::fs::rename(&file, &away).unwrap();
    std::fs::create_dir(&file).unwrap();
    let app = TestApp::on(folder);
    assert_eq!(kept(&app), json!({}));
    let speed = json!({ "key": "vodscribe.speed", "value": "1.5" });
    assert!(app.invoke("keep_choice", speed.clone()).is_err(), "said to be kept");
    std::fs::remove_dir(&file).unwrap();
    std::fs::rename(&away, &file).unwrap();
    app.invoke("keep_choice", speed).unwrap();
    assert_eq!(kept(&app), json!({ "vodscribe.volume": "0.4", "vodscribe.speed": "1.5" }));
}

/// "Apart from the library's state, so they're there on the recovery screen
/// too" (choices.rs, module doc): a library that won't open starts the app
/// on the recovery screen, which has the choices as they were.
#[test]
fn the_choices_are_there_on_the_recovery_screen_too() {
    let app = TestApp::new();
    app.invoke("keep_choice", json!({ "key": "vodscribe.library", "value": "hidden" })).unwrap();
    let folder: Folder = app.quit();
    std::fs::write(folder.paths().db(), b"not a database").unwrap();
    let app = TestApp::on(folder);
    assert_eq!(kept(&app), json!({ "vodscribe.library": "hidden" }));
}
