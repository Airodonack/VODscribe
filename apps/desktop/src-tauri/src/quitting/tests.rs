use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use serde_json::json;
use tauri::Manager;
use vodscribe_core::db::Db;
use vodscribe_core::testkit::library::{Stalled, set_stopped};
use vodscribe_core::testkit::{Gate, eventually};

use crate::testkit::{Folder, TestApp};

/// How long "at once" may take here, on a computer busy with other tests:
/// less than the page is told after.
const AT_ONCE: Duration = Duration::from_millis(900);

/// Something the user changed is being saved by one of the app's commands, on
/// a disk that answers once `gate` opens.
struct Change {
    gate: Gate,
    saving: JoinHandle<anyhow::Result<()>>,
}

fn change(app: &TestApp) -> Change {
    change_of(app, |db| db.add_edit("Best of").map(|_| ()))
}

/// The same, the change what `makes` does.
fn change_of(app: &TestApp, makes: impl FnOnce(&Db) -> anyhow::Result<()> + Send + 'static) -> Change {
    let (handle, gate) = (app.handle().clone(), Gate::new());
    let held = gate.clone();
    let saving = std::thread::spawn(move || {
        let state = handle.state::<crate::AppState>();
        let db = state.db.lock().unwrap();
        held.wait();
        makes(&db)
    });
    gate.reached();
    Change { gate, saving }
}

impl Change {
    /// The disk answers.
    fn saved(self) {
        self.gate.open();
        self.saving.join().unwrap().unwrap();
    }

    /// The process is gone with the change, which the app at `app` ended
    /// without, its disk still not answering: what its thread still writes
    /// reaches nothing.
    fn gone(self, app: &TestApp) {
        let _stalled = Stalled::at(&app.paths());
        set_stopped(&app.paths(), true);
        self.gate.open();
        assert!(self.saving.join().unwrap().is_err());
    }
}

fn quits(app: &TestApp) {
    app.invoke("quit_app", json!({})).unwrap();
}

/// The page shows what it's told next, `said`, and says so.
fn page_shows(app: &TestApp, said: &str) {
    eventually("the page is told what to say", || app.heard("quit-waits").last() == Some(&json!(said)));
    app.invoke("quit_shown", json!({ "said": said })).unwrap();
}

/// The titles of the edits in the library of an app that ended on `folder`,
/// which is whole.
fn edits_in(folder: &Folder) -> Vec<String> {
    let whole: String = vodscribe_core::testkit::library::beside(&folder.paths().db())
        .query_row("PRAGMA integrity_check", [], |row| row.get(0))
        .unwrap();
    assert_eq!(whole, "ok");
    let edits = Db::open_in(&folder.paths()).unwrap().edits(Default::default()).unwrap();
    edits.into_iter().map(|edit| edit.title).collect()
}

/// A quit with nothing being saved ends the app before it's answered, and the
/// page is told nothing (quitting.rs `may_end`).
#[test]
fn a_quit_with_nothing_to_save_is_at_once() {
    let app = TestApp::new();
    app.db().add_edit("Best of").unwrap();
    quits(&app);
    assert!(app.has_ended());
    assert!(app.heard("quit-waits").is_empty());
    let (code, folder) = app.exited();
    assert_eq!((code, edits_in(&folder)), (0, vec!["Best of".to_string()]));
}

/// A change saved within a second is waited for with nothing said
/// ("after a second the page says why").
#[test]
fn a_change_saved_soon_is_waited_for_with_nothing_said() {
    let app = TestApp::new();
    let change = change(&app);
    quits(&app);
    assert!(!app.has_ended(), "the app ended without the change");
    change.saved();
    eventually("the app ends", || app.has_ended());
    assert!(app.heard("quit-waits").is_empty());
    let (code, folder) = app.exited();
    assert_eq!((code, edits_in(&folder)), (0, vec!["Best of".to_string()]));
}

/// One that takes longer is said to, the window staying meanwhile whatever is
/// asked again, and the app "ends by itself once the change is saved".
#[test]
fn a_slow_change_is_said_to_be_saved_then_the_app_ends() {
    let app = TestApp::new();
    let change = change(&app);
    let asked = Instant::now();
    quits(&app);
    page_shows(&app, "saving");
    assert!(asked.elapsed() >= super::SAID_AFTER, "said after {:?}", asked.elapsed());
    quits(&app);
    // (Longer than a page that doesn't answer is waited for.)
    std::thread::sleep(super::SHOWN_WITHIN + Duration::from_millis(300));
    assert!(!app.has_ended(), "the app ended without the change");
    change.saved();
    eventually("the app ends", || app.has_ended());
    assert_eq!(app.heard("quit-waits"), [json!("saving")]);
    let (code, folder) = app.exited();
    assert_eq!((code, edits_in(&folder)), (0, vec!["Best of".to_string()]));
}

/// "The user can end it at once, giving the change up", and the library is as
/// it was before that change (`quit_now`). What the settings and the page's
/// choices still save at a quit is saved all the same.
#[test]
fn quit_anyway_ends_at_once_without_the_change() {
    let app = TestApp::new();
    app.db().add_edit("Before").unwrap();
    let change = change(&app);
    quits(&app);
    page_shows(&app, "saving");
    app.invoke("keep_choice", json!({ "key": "speed", "value": "2" })).unwrap();
    let pressed = Instant::now();
    app.invoke("quit_now", json!({})).unwrap();
    assert!(app.has_ended());
    assert!(pressed.elapsed() < AT_ONCE, "it took {:?}", pressed.elapsed());
    change.gone(&app);
    let (code, folder) = app.exited();
    assert_eq!((code, edits_in(&folder)), (0, vec!["Before".to_string()]));
    let app = TestApp::on(folder);
    assert_eq!(app.invoke("kept_choices", json!({})).unwrap()["speed"], "2");
}

/// A change whose disk didn't answer in time (core db.rs `TURN`) is said not
/// to be saved, and the app stays till its user quits: by the message's button,
/// or as before.
#[test]
fn a_change_that_couldnt_be_saved_is_said_before_the_app_ends() {
    for ends in ["quit_now", "quit_app"] {
        let app = TestApp::new();
        let change = change(&app);
        quits(&app);
        page_shows(&app, "saving");
        let stalled = Stalled::for_good(&app.paths());
        change.gate.open();
        assert!(change.saving.join().unwrap().is_err(), "the write didn't give up");
        page_shows(&app, "unsaved");
        drop(stalled);
        std::thread::sleep(super::SHOWN_WITHIN + Duration::from_millis(300));
        assert!(!app.has_ended(), "the app ended by itself");
        app.invoke(ends, json!({})).unwrap();
        assert!(app.has_ended(), "{ends} didn't end it");
        assert_eq!(app.heard("quit-waits"), [json!("saving"), json!("unsaved")]);
        let (code, folder) = app.exited();
        assert_eq!((code, edits_in(&folder)), (0, vec![]));
    }
}

/// The page is told that `refused`, which its disk refuses, isn't saved, and
/// the app stays till its user quits.
fn is_said_unsaved(app: TestApp, refused: Change) {
    quits(&app);
    page_shows(&app, "saving");
    refused.gate.open();
    let why = refused.saving.join().unwrap().expect_err("the disk took the change");
    eventually("the page is told, or the app ends", || app.has_ended() || app.heard("quit-waits").len() > 1);
    assert!(!app.has_ended(), "the app ended by itself, the change lost: {why:#}");
    page_shows(&app, "unsaved");
    app.invoke("quit_now", json!({})).unwrap();
    assert!(app.has_ended());
    let (code, folder) = app.exited();
    assert_eq!((code, edits_in(&folder)), (0, vec!["Before".to_string()]));
}

/// So is one a full disk refuses: the user "has to" end the app "where the
/// change couldn't be saved".
#[test]
fn a_change_a_full_disk_refuses_is_said_before_the_app_ends() {
    let app = TestApp::new();
    app.db().add_edit("Before").unwrap();
    quits(&app);
    let (_, folder) = app.exited();
    vodscribe_core::testkit::library::fills_up(&folder.paths());
    let app = TestApp::on(folder);
    let refused = change_of(&app, |db| db.add_edit(&"x".repeat(1 << 20)).map(|_| ()));
    is_said_unsaved(app, refused);
}

/// And one whose disk fails the write.
#[test]
#[cfg(target_os = "linux")]
fn a_change_a_failing_disk_loses_is_said_before_the_app_ends() {
    let app = TestApp::new();
    app.db().add_edit("Before").unwrap();
    let refused = change(&app);
    vodscribe_core::testkit::library::fails_writes(&app.paths());
    is_said_unsaved(app, refused);
}

/// A removal saved while a search reads, which only keeps the library's log
/// from being emptied, isn't said to be lost: the app ends by itself (core
/// db.rs `empty_log`).
#[test]
fn a_removal_saved_under_a_search_ends_the_app() {
    let app = TestApp::new();
    app.db().add_edit("Before").unwrap();
    let removal = change_of(&app, |db| {
        db.add_edit("Best of")?;
        db.delete_vod(12345)
    });
    quits(&app);
    page_shows(&app, "saving");
    let reading = Stalled::reading(&app.paths());
    removal.saved();
    assert!(reading.gave_up(), "the log was emptied");
    eventually("the app ends, or says more", || app.has_ended() || app.heard("quit-waits").len() > 1);
    drop(reading);
    assert_eq!(app.heard("quit-waits"), [json!("saving")]);
    assert!(app.has_ended());
}

/// "A page that doesn't say it shows the message is taken not to answer, and
/// the app ends", still waiting for the change.
#[test]
fn a_page_that_doesnt_answer_holds_no_quit_up() {
    let app = TestApp::new();
    let change = change(&app);
    quits(&app);
    eventually("the app ends though the page shows nothing", || app.has_ended());
    change.saved();
    let (code, folder) = app.exited();
    assert_eq!((code, edits_in(&folder)), (0, vec!["Best of".to_string()]));
}

/// The restart into an update waits for the change as a quit does, then starts
/// the app again (lib.rs `restart_app`).
#[test]
fn a_restart_waits_for_the_change_too() {
    let app = TestApp::new();
    let change = change(&app);
    app.invoke("restart_app", json!({})).unwrap();
    page_shows(&app, "saving");
    assert!(!app.has_ended(), "the app ended without the change");
    change.saved();
    eventually("the app ends", || app.has_ended());
    let (code, folder) = app.exited();
    assert_eq!((code, edits_in(&folder)), (tauri::RESTART_EXIT_CODE, vec!["Best of".to_string()]));
}

/// The app's own work isn't the user's last change: the library held by it
/// alone has nothing said, and the app is asked to end at once (library.rs
/// `own_work`).
#[test]
fn the_apps_own_work_has_nothing_said() {
    let app = TestApp::new();
    let (handle, has_it) = (app.handle().clone(), Gate::opened());
    let had = has_it.clone();
    let work = std::thread::spawn(move || {
        crate::library::own_work();
        let state = handle.state::<crate::AppState>();
        let _db = state.db.lock().unwrap();
        had.wait();
        // (Once the app ends, it waits for the library.)
        eventually("the quit begins", || handle.try_state::<crate::Quitting>().is_some());
    });
    has_it.reached();
    quits(&app);
    assert!(app.has_ended());
    work.join().unwrap();
    assert!(app.heard("quit-waits").is_empty());
}

/// Nor is an edit opened, none of its footage missing, a change: while the
/// app's own work has the library, no quit waits for it (library.rs `look`).
#[test]
fn an_edit_opened_holds_no_quit_up() {
    let app = TestApp::new();
    let edit = app.db().add_edit("Best of").unwrap().id;
    let (handle, has_it, over) = (app.handle().clone(), Gate::opened(), Gate::new());
    let (had, till) = (has_it.clone(), over.clone());
    let work = std::thread::spawn(move || {
        crate::library::own_work();
        let state = handle.state::<crate::AppState>();
        let _db = state.db.lock().unwrap();
        had.wait();
        till.wait();
    });
    has_it.reached();
    over.reached();
    let (opens, (asks, asked)) = (app.handle().clone(), std::sync::mpsc::channel());
    let opening = std::thread::spawn(move || {
        asks.send(()).unwrap();
        tauri::async_runtime::block_on(crate::player::player_plan(opens, edit)).map(drop)
    });
    asked.recv().unwrap();
    // (By then it waits for the library.)
    std::thread::sleep(Duration::from_millis(300));
    let waited_for = app.state().db.is_saving();
    over.open();
    work.join().unwrap();
    opening.join().unwrap().unwrap();
    assert!(!waited_for, "a quit would wait for it");
}

/// The app's end waits for its own work no longer than lib.rs `WORK_WAIT` in
/// all: for what has the library here, then for another connection's write.
#[test]
fn the_apps_own_work_is_waited_for_once() {
    const HELD: Duration = Duration::from_millis(1500);
    let app = TestApp::new();
    let (handle, has_it) = (app.handle().clone(), Gate::opened());
    let had = has_it.clone();
    let work = std::thread::spawn(move || {
        crate::library::own_work();
        let state = handle.state::<crate::AppState>();
        let _db = state.db.lock().unwrap();
        had.wait();
        eventually("the quit begins", || handle.try_state::<crate::Quitting>().is_some());
        std::thread::sleep(HELD);
    });
    has_it.reached();
    let stalled = Stalled::at(&app.paths());
    quits(&app);
    assert!(app.has_ended());
    work.join().unwrap();
    eventually("the other's write is given up on", || stalled.gave_up());
    // (Half a second for what the quit does before it waits.)
    let most = crate::WORK_WAIT - HELD + Duration::from_millis(500);
    assert!(stalled.waited() <= most, "waited {:?} more", stalled.waited());
}
