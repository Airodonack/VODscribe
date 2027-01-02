use std::sync::mpsc;
use std::time::{Duration, Instant};

use vodscribe_core::db::Db;
use vodscribe_core::testkit::library::Stalled;
use vodscribe_core::testkit::{Gate, TempDir};

use super::{Library, Saved, own_work};

fn library() -> (TempDir, vodscribe_core::Paths, Library) {
    let dir = TempDir::new("library");
    let paths = vodscribe_core::Paths::new(dir.join("data"));
    std::fs::create_dir_all(&paths.root).unwrap();
    let db = Db::open_in(&paths).unwrap();
    db.started().unwrap();
    (dir, paths, Library::new(db))
}

fn soon() -> Instant {
    Instant::now() + Duration::from_millis(50)
}

/// What takes the library to change it is waited for from when it asks for it,
/// its turn not yet come (`Changes`: "or waits for its turn to be"); what
/// shows something, and the app's own work, isn't.
#[test]
fn only_what_the_user_changed_is_waited_for() {
    let (_dir, _paths, library) = library();
    assert_eq!(library.changes_saved(soon()), Saved::Yes);
    let shown = library.look();
    assert!(!library.is_saving());
    std::thread::scope(|scope| {
        scope.spawn(|| {
            own_work();
            drop(library.lock());
        });
        std::thread::sleep(Duration::from_millis(50));
        assert!(!library.is_saving(), "the app's own work is waited for");
        scope.spawn(|| drop(library.lock()));
        vodscribe_core::testkit::eventually("the change waits its turn", || library.is_saving());
        assert_eq!(library.changes_saved(soon()), Saved::NotYet);
        drop(shown);
        assert_eq!(library.changes_saved(Instant::now() + Duration::from_secs(30)), Saved::Yes);
    });
}

/// A change whose write gave up is lost, which a quit asked for later doesn't
/// say (`saves_from_now`).
#[test]
fn a_write_that_gives_up_is_a_change_lost() {
    let (_dir, paths, library) = library();
    let stalled = Stalled::for_good(&paths);
    assert!(library.lock().unwrap().add_edit("Best of").is_err());
    assert_eq!(library.changes_saved(soon()), Saved::No);
    drop(stalled);
    assert!(!library.saves_from_now());
    assert_eq!(library.changes_saved(soon()), Saved::Yes);
}

/// So is one its disk refuses (`Changes::lost`). One refused for what it is
/// isn't: it couldn't be saved on any disk.
#[test]
fn a_write_the_disk_refuses_is_a_change_lost() {
    let (_dir, paths, library) = library();
    drop(library);
    vodscribe_core::testkit::library::fills_up(&paths);
    let library = Library::new(Db::open_in(&paths).unwrap());
    let edit = library.lock().unwrap().add_edit("Best of").unwrap().id;
    let no_vod = library.lock().unwrap().add_clip_mark(edit, 12345, "chapter", 0.0, None).unwrap_err();
    assert!(format!("{no_vod:#}").contains("constraint"), "{no_vod:#}");
    assert_eq!(library.changes_saved(soon()), Saved::Yes);
    assert!(library.lock().unwrap().add_edit(&"x".repeat(1 << 20)).is_err());
    assert_eq!(library.changes_saved(soon()), Saved::No);
}

/// A search that keeps the library's log from being emptied loses no change
/// (core db.rs `empty_log`: "No change is lost with that"), and hides none
/// lost before it.
#[test]
fn a_log_left_for_a_search_is_no_change_lost() {
    let (_dir, paths, library) = library();
    library.lock().unwrap().add_edit("Best of").unwrap();
    let reading = Stalled::reading(&paths);
    {
        let db = library.lock().unwrap();
        db.add_edit("Second").unwrap();
        db.empty_log().unwrap();
        assert!(reading.gave_up(), "the log was emptied");
    }
    assert_eq!(library.changes_saved(soon()), Saved::Yes);
    drop(reading);
    {
        let db = library.lock().unwrap();
        let stalled = Stalled::for_good(&paths);
        assert!(db.add_edit("Third").is_err());
        drop(stalled);
        db.empty_log().unwrap();
    }
    assert_eq!(library.changes_saved(soon()), Saved::No);
}

/// The app's end waits for the user's change "however long that takes", for
/// its own work no longer than it has patience, and for neither once it's given
/// up (`at_the_end`).
#[test]
fn the_apps_end_waits_for_the_users_change_alone() {
    let (_dir, _paths, library) = library();
    let (none, little) = (Duration::ZERO, Duration::from_millis(50));
    assert!(library.at_the_end(false, none).is_some());
    let shown = library.look();
    assert!(library.at_the_end(false, little).is_none(), "its own work is waited for too long");
    drop(shown);
    let gate = Gate::new();
    std::thread::scope(|scope| {
        scope.spawn(|| {
            let _changing = library.lock().unwrap();
            gate.wait();
        });
        gate.reached();
        assert!(library.at_the_end(true, little).is_none(), "a change given up is waited for");
        let (had, has) = mpsc::channel();
        let library = &library;
        scope.spawn(move || had.send(library.at_the_end(false, none).is_some()));
        assert!(has.recv_timeout(Duration::from_millis(300)).is_err(), "the change isn't waited for");
        gate.open();
        assert!(has.recv_timeout(Duration::from_secs(30)).unwrap());
    });
}

/// It takes the library ahead of no change whose turn hasn't come, though
/// nothing has it for a moment (`at_the_end`: "once all the user changed is
/// saved").
#[test]
fn the_apps_end_goes_before_no_change_that_waits_its_turn() {
    let (_dir, _paths, library) = library();
    // (As `lock` counts it before its turn.)
    library.changes().under_way += 1;
    assert!(library.at_the_end(true, Duration::ZERO).is_some(), "one given up is waited for");
    std::thread::scope(|scope| {
        let (had, has) = mpsc::channel();
        let library = &library;
        scope.spawn(move || had.send(library.at_the_end(false, Duration::ZERO).is_some()));
        let early = has.recv_timeout(Duration::from_millis(300));
        library.changes().under_way -= 1;
        assert!(early.is_err(), "the app's end had the library before the change");
        assert!(has.recv_timeout(Duration::from_secs(30)).unwrap());
    });
}
