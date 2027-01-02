//! The specs of `db.rs`: the helpers they share, and the files in `tests/` that hold the rest.

use super::*;
use crate::testkit::{Library, Stalled};
use crate::transcript::{Segment, Segmenter};

mod chat_store;
mod costs;
mod library;
mod migrations_early;
mod migrations_late;
mod search;
mod search_scripts;

/// db.rs `unsaved`: "Why nothing can be saved for now, if that's what `e`
/// came of", said by the library itself or by a file's write, whatever is
/// said around it; nothing of any other error.
#[test]
fn a_full_disk_and_one_that_takes_no_writes_are_told_from_other_errors() {
    use std::io::{Error, ErrorKind};
    let dir = crate::TempDir::new("unsaved");
    let paths = crate::Paths::new(&*dir);
    let db = Db::open_in(&paths).unwrap();
    let fails =
        |db: &Db, sql: &str| unsaved(&anyhow::Error::from(db.conn.execute_batch(sql).unwrap_err()).context("save it"));
    assert_eq!(fails(&db, "INSERT INTO nowhere VALUES (1)"), None);
    assert_eq!(fails(&Db::open_reader(&paths).unwrap(), "CREATE TABLE more (what)"), Some(Unsaved::ReadOnly));
    db.conn.execute_batch("PRAGMA max_page_count = 1").unwrap();
    assert_eq!(fails(&db, "CREATE TABLE more AS SELECT zeroblob(8000000)"), Some(Unsaved::Full));
    let of = |kind| unsaved(&anyhow::Error::from(Error::from(kind)).context("save it"));
    assert_eq!(of(ErrorKind::StorageFull), Some(Unsaved::Full));
    assert_eq!(of(ErrorKind::ReadOnlyFilesystem), Some(Unsaved::ReadOnly));
    assert_eq!(of(ErrorKind::PermissionDenied), None);
}

/// A job a part at a time (an erasure) lets a thread waiting for the
/// library in between its parts, not after the whole job. How many parts that
/// takes is the computer's: a thread slow to wake on a busy one gets in later,
/// and may miss a whole job once. (Without `give_way`, more than half do.)
#[test]
fn a_job_in_parts_lets_a_waiting_thread_in() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    const MESSAGES: usize = 20_000;
    let dir = crate::TempDir::new("give-way");
    let db = Db::open(&dir.join("library.db")).unwrap();
    let vod = db.add_vod(&crate::edits::tests::info("x")).unwrap().0.id;
    let db = Arc::new(Mutex::new(db));
    let mut waited_out = 0;
    for _ in 0..6 {
        {
            let db = db.lock().unwrap();
            db.conn.execute_batch("BEGIN").unwrap();
            for i in 0..MESSAGES {
                db.conn
                    .execute(
                        "INSERT INTO chat (vod_id, time, author, text, parts) VALUES (?1, ?2, 'viewer', ?3, '[]')",
                        params![vod, i as f64, format!("message {i}")],
                    )
                    .unwrap();
            }
            db.conn.execute_batch("COMMIT").unwrap();
        }
        let begun = Arc::new(AtomicBool::new(false));
        let asking = Arc::new(AtomicBool::new(false));
        let job = {
            let (db, begun, asking) = (db.clone(), begun.clone(), asking.clone());
            std::thread::spawn(move || {
                loop {
                    let held = db.lock().unwrap();
                    begun.store(true, Ordering::SeqCst);
                    while !asking.load(Ordering::SeqCst) {
                        std::thread::yield_now();
                    }
                    if held.delete_some_of(vod, 1000).unwrap() == 0 {
                        break;
                    }
                    drop(held);
                    give_way();
                }
            })
        };
        while !begun.load(Ordering::SeqCst) {
            std::thread::yield_now();
        }
        asking.store(true, Ordering::SeqCst);
        let left = db.lock().unwrap().erase_left(vod).unwrap();
        job.join().unwrap();
        waited_out += usize::from(left == 0);
    }
    assert!(waited_out <= 1, "{waited_out} of 6 waited out the whole job");
}

#[test]
fn marks_are_put_back_as_they_were() {
    let db = Db::open(Path::new(":memory:")).unwrap();
    let vod = db.add_vod(&crate::edits::tests::info("x")).unwrap().0.id;
    let cut = db.add_mark(vod, "cut", 5.0, None).unwrap();
    db.add_mark(vod, "chapter", 1.0, Some("Intro")).unwrap();
    let before = db.mark_states(vod).unwrap();
    assert_eq!(db.mark_doc(cut.id).unwrap(), Some(MarkDoc::Vod(vod)));

    db.move_mark(cut.id, 7.0).unwrap();
    db.add_mark(vod, "highlight", 3.0, Some("note")).unwrap();
    db.restore_marks(vod, &before).unwrap();
    assert_eq!(db.mark_states(vod).unwrap(), before);
}

/// A mark undo brings back never has the id of one it takes away, which the
/// page may still have selected (edits.rs `ids_put_back`: "never that of one
/// now gone").
#[test]
fn a_mark_put_back_never_has_the_id_of_one_taken_away() {
    let db = Db::open(Path::new(":memory:")).unwrap();
    let vod = db.add_vod(&crate::edits::tests::info("x")).unwrap().0.id;
    let cut = db.add_mark(vod, "cut", 5.0, None).unwrap();
    let before = db.mark_states(vod).unwrap();
    db.delete_mark(cut.id).unwrap();
    let chapter = db.add_mark(vod, "chapter", 7.0, None).unwrap();
    db.restore_marks(vod, &before).unwrap();
    let back = db.marks(vod).unwrap();
    assert_eq!(back.iter().map(|m| (m.kind.as_str(), m.start)).collect::<Vec<_>>(), [("cut", 5.0)]);
    assert_ne!(back[0].id, chapter.id);
}

/// Has the hidden clips forgotten: what each left to be let go of, while it
/// was still in the library (db.rs `forget_hidden_clips`: "Killed in between,
/// they're all still here for the next start").
fn forgotten(db: &Db) -> Vec<(i64, Option<String>, bool)> {
    let gone = std::cell::RefCell::new(Vec::new());
    db.forget_hidden_clips(|id, file, out| {
        assert!(db.clip(id).unwrap().is_some(), "forgotten before its file is let go of");
        gone.borrow_mut().push((id, file.map(str::to_string), out));
    })
    .unwrap();
    gone.into_inner()
}

fn message(time: f64, author: &str, text: &str) -> ChatMessage {
    ChatMessage {
        time,
        author: author.into(),
        color: Some("#ff0000".into()),
        parts: vec![ChatPart::Text { text: text.into() }],
        kind: Kind::Message,
        amount: None,
        event_time: None,
        at: None,
    }
}

fn info(id: &str) -> VodInfo {
    VodInfo {
        platform: "youtube".into(),
        platform_id: id.into(),
        url: format!("https://youtu.be/{id}"),
        title: "t".into(),
        channel: None,
        channel_login: None,
        channel_url: None,
        duration: Some(60.0),
        thumbnail: None,
        published: None,
        started_at: None,
    }
}

/// Files received from drops arrive under the name their app gave, which
/// is free again once the first is renamed for its VOD: a second file of
/// that name is a VOD of its own, not the first one found again; nor is
/// it a 0.7.1 library's received file, whose row names where it arrived.
#[test]
fn a_second_file_received_under_the_same_name_is_a_new_vod() {
    let root = crate::TempDir::new("received-twice");
    let paths = crate::Paths::new(root.join("lib"));
    paths.ensure().unwrap();
    std::fs::create_dir_all(paths.shared().received()).unwrap();
    let db = Db::open_in(&paths).unwrap();
    let arrived = shown(&paths.shared().received().join("video.mp4"));
    let mut file = info("x");
    file.platform = "local".into();
    file.platform_id = arrived.clone();
    file.url = arrived.clone();
    // As 0.7.1 added one, moved since by `library::settle`.
    let (old, _) = db.add_vod(&file).unwrap();
    db.set_received(old.id, &shown(&paths.source_received(old.id, "mp4"))).unwrap();

    let first = db.add_received(&file).unwrap();
    assert_ne!(first.id, old.id, "found as the 0.7.1 library's VOD");
    assert_eq!(first.source_path.as_deref(), Some(arrived.as_str()), "played where it arrived till it's moved");
    let to = shown(&paths.source_received(first.id, "mp4"));
    assert_eq!(
        (first.info.platform_id.clone(), first.info.url.clone()),
        (format!("received:{}", first.id), to.clone())
    );
    std::fs::create_dir_all(paths.vod_home(first.id).received()).unwrap();
    std::fs::write(&to, b"first").unwrap();
    db.set_received(first.id, &to).unwrap();
    assert_eq!(db.vod(first.id).unwrap().unwrap().source_path, Some(to));
    // Another drop, another file, the same name.
    let second = db.add_received(&file).unwrap();
    assert!(second.id != first.id && second.id != old.id, "found as VOD {} (the first file's)", second.id);
}

/// `text`'s words said from `start` seconds on, a second apart, each half a second long.
fn words(text: &str, start: f64) -> Vec<Word> {
    crate::testkit::library::spoken(start, text, 1.0, 0.5)
}

/// Adding files while the worker writes on its own connection: a
/// transaction that reads, then writes after another connection's
/// commit, waits its turn instead of failing "database is locked".
#[test]
fn a_transaction_that_reads_then_writes_waits_for_other_writers() {
    let dir = crate::TempDir::new("read-then-write");
    let path = dir.join("library.sqlite");
    let (adder, worker) = (Db::open(&path).unwrap(), Db::open(&path).unwrap());
    let (vod, _) = worker.add_vod(&info("a")).unwrap();
    let stretch = worker.request(vod.id, 0.0, None).unwrap();
    // The worker's connection says when it finds the library taken, and
    // tries again, as its busy timeout would.
    static WAITED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    fn waits(tries: i32) -> bool {
        WAITED.store(true, std::sync::atomic::Ordering::SeqCst);
        std::thread::sleep(std::time::Duration::from_millis(1));
        tries < 5000
    }
    worker.conn.busy_handler(Some(waits)).unwrap();
    let mut writing = None;
    adder
        .atomically(|db| {
            db.vod(vod.id)?;
            // The worker finishes a VOD between the read and the write.
            let finishing = writing.insert(std::thread::spawn(move || worker.finish_stretch(stretch.id)));
            crate::testkit::eventually("the worker waits its turn, or has written", || {
                WAITED.load(std::sync::atomic::Ordering::SeqCst) || finishing.is_finished()
            });
            db.add_vod(&info("b"))
        })
        .unwrap();
    writing.unwrap().join().unwrap().unwrap();
    assert_eq!(adder.vod(vod.id).unwrap().unwrap().status, Status::Done);
}

/// A write waits for another connection's whose disk has stopped answering
/// (db.rs `TURN`: "one whose disk stops answering has the library till it
/// does: half a minute has been seen"), and is made then.
#[test]
fn a_write_waits_half_a_minute_for_one_whose_disk_doesnt_answer() {
    let library = Library::new();
    let other = Db::open_in(&library.paths).unwrap();
    let stalled = Stalled::at(&library.paths);
    let adding = std::thread::spawn(move || other.add_edit("Best of").map(|_| ()));
    stalled.answers_after(Duration::from_secs(30));
    adding.join().unwrap().unwrap();
    assert_eq!(library.db.edits(Default::default()).unwrap().len(), 1);
}

/// What each opening of a VOD says of it, known since the first, is no write:
/// it doesn't wait for a library whose disk doesn't answer (db.rs `changes`:
/// "A read never waits"). What's new is kept as before.
#[test]
fn a_length_and_a_rate_already_known_wait_for_no_disk() {
    let library = Library::new();
    let db = &library.db;
    let vod = db.add_vod(&info("a")).unwrap().0.id;
    let (rate, other) = (Some(Rate::new(30000, 1001)), Some(Rate::new(60, 1)));
    let length = || db.vod(vod).unwrap().unwrap().info.duration.unwrap();
    let longer = length() + 1.0;
    assert!(db.lengthen(vod, Some(longer)).unwrap());
    db.set_rate(vod, rate).unwrap();
    let stalled = Stalled::at(&library.paths);
    for known in [Some(longer), Some(longer - 0.5), None] {
        assert!(!db.lengthen(vod, known).unwrap(), "{known:?}");
    }
    db.set_rate(vod, rate).unwrap();
    assert_eq!(stalled.waited(), Duration::ZERO);
    drop(stalled);
    assert_eq!((length(), db.rate(vod).unwrap()), (longer, rate));
    assert!(db.lengthen(vod, Some(longer + 1.0)).unwrap());
    for now in [other, None] {
        db.set_rate(vod, now).unwrap();
        assert_eq!((length(), db.rate(vod).unwrap()), (longer + 1.0, now));
    }
}

/// A write that waited its turn out is known to have, once (db.rs `gave_up`),
/// and one refused for another reason hasn't.
#[test]
fn a_write_that_gave_up_waiting_says_so_once() {
    let library = Library::new();
    let db = &library.db;
    assert!(db.conn.execute("INSERT INTO nowhere VALUES (1)", []).is_err());
    assert!(!db.gave_up());
    let stalled = Stalled::for_good(&library.paths);
    assert!(db.add_edit("Best of").is_err());
    drop(stalled);
    assert!(db.gave_up());
    assert!(!db.gave_up());
}

/// So is one its disk refuses, alone or among others (`Db::gave_up`: "or its
/// disk refused it").
#[test]
fn a_write_a_full_disk_refuses_is_known_to_have_been() {
    let library = Library::new();
    let db = &library.db;
    db.conn.execute_batch("PRAGMA max_page_count = 1").unwrap();
    let long = "x".repeat(1 << 20);
    let full = db.conn.execute("INSERT INTO asked (queue, job, at) VALUES (?1, 1, 1)", [&long]).unwrap_err();
    assert_eq!(unsaved(&full.into()), Some(Unsaved::Full));
    assert!(db.gave_up());
    assert!(db.add_edit(&long).is_err());
    assert!(db.gave_up());
    assert!(!db.gave_up());
}

/// The same of a disk that fails its writes.
#[test]
#[cfg(target_os = "linux")]
fn a_write_the_disk_fails_is_known_to_have_been() {
    let library = Library::new();
    library.db.add_edit("Best of").unwrap();
    crate::testkit::library::fails_writes(&library.paths);
    let failed = library.db.add_edit("Worst of").unwrap_err();
    assert!(format!("{failed:#}").contains("disk I/O error"), "{failed:#}");
    assert!(library.db.gave_up());
    assert_eq!(library.db.edits(Default::default()).unwrap().len(), 1);
}

/// A quit waits five seconds for a write whose disk doesn't answer, not as
/// long as a job's write does (db.rs `stop_writes`: "Someone waits for the
/// app to end"). Where it isn't quitting after all (Delete all VODscribe
/// data, refused), that connection's writes wait as long as before.
#[test]
fn a_quit_waits_less_for_a_stalled_library_than_a_write_does() {
    let library = Library::new();
    let stalled = Stalled::at(&library.paths);
    let refused = library.db.stop_writes().unwrap_err();
    assert!(format!("{refused:#}").contains("database is locked"), "{refused:#}");
    let waited = stalled.waited();
    assert!((Duration::from_secs(5)..Duration::from_secs(6)).contains(&waited), "waited {waited:?}");
    assert!(!library.db.writes_stopped());
    drop(stalled);
    let stalled = Stalled::at(&library.paths);
    let db = library.db;
    let adding = std::thread::spawn(move || db.add_edit("Best of").map(|_| ()));
    stalled.answers_after(Duration::from_secs(30));
    adding.join().unwrap().unwrap();
}

/// So does the app as it starts, with no window yet to say anything in, till
/// it has started (db.rs `open_at_start`: "waits only `SHORT_TURN`", "From
/// `started` on it waits as any does").
#[test]
fn a_start_waits_less_for_a_stalled_library_till_it_has_started() {
    let library = Library::new();
    let starting = Db::open_at_start(&library.paths).unwrap();
    let stalled = Stalled::at(&library.paths);
    let refused = starting.add_edit("Best of").unwrap_err();
    assert!(is_busy(&refused), "{refused:#}");
    let waited = stalled.waited();
    assert!((Duration::from_secs(5)..Duration::from_secs(6)).contains(&waited), "waited {waited:?}");
    drop(stalled);
    starting.started().unwrap();
    let stalled = Stalled::at(&library.paths);
    let adding = std::thread::spawn(move || starting.add_edit("Best of").map(|_| ()));
    stalled.answers_after(Duration::from_secs(30));
    adding.join().unwrap().unwrap();
}

/// A search reads for longer than the log is waited for: the log is left as
/// it is after five seconds in all, as no other write gets its turn meanwhile
/// (db.rs `empty_log`: "it's given up after `SHORT_TURN` in all"). With the
/// search over it's emptied, and a write waits as long as before.
#[test]
fn a_search_under_way_holds_up_a_tidying_for_five_seconds_at_most() {
    let library = Library::new();
    let log = || std::fs::metadata(library.paths.db().with_extension("sqlite-wal")).map_or(0, |log| log.len());
    library.db.add_edit("Best of").unwrap();
    let searching = Stalled::reading(&library.paths);
    library.db.add_edit("Worst of").unwrap();
    library.db.tidy_indexes().unwrap();
    let waited = searching.waited_in_all();
    assert!((Duration::from_secs(1)..Duration::from_secs(6)).contains(&waited), "waited {waited:?}");
    assert!(log() > 0, "the log emptied under a search");
    drop(searching);
    library.db.tidy_indexes().unwrap();
    assert_eq!(log(), 0, "the log not emptied");
    let stalled = Stalled::at(&library.paths);
    let db = library.db;
    let adding = std::thread::spawn(move || db.add_edit("Best of").map(|_| ()));
    stalled.answers_after(Duration::from_secs(30));
    adding.join().unwrap().unwrap();
}

#[test]
fn a_vods_start_by_its_site_is_kept_till_its_chat_says_better() {
    let db = Db::open(Path::new(":memory:")).unwrap();
    let mut info = crate::edits::tests::info("abc");
    info.started_at = Some("2026-09-28T21:29:40Z".into());
    let (vod, _) = db.add_vod(&info).unwrap();
    assert_eq!(vod.info.started_at.as_deref(), Some("2026-09-28T21:29:40Z"));
    // A file's time doesn't replace the site's.
    db.set_start_if_unknown(vod.id, "2026-09-28T21:00:00Z").unwrap();
    assert_eq!(db.vod(vod.id).unwrap().unwrap().info.started_at.as_deref(), Some("2026-09-28T21:29:40Z"));
    // The chat's does, to the nearest second; and a later chat's replaces that.
    db.set_chat_start(vod.id, 1790631004.5).unwrap();
    assert_eq!(db.vod(vod.id).unwrap().unwrap().info.started_at.as_deref(), Some("2026-09-28T21:30:05Z"));
    db.set_chat_start(vod.id, 1790631001.2).unwrap();
    assert_eq!(db.vod(vod.id).unwrap().unwrap().info.started_at.as_deref(), Some("2026-09-28T21:30:01Z"));
    // And on a VOD with nothing yet, a file's time stands, read in any zone and kept in UTC.
    let (other, _) = db.add_vod(&crate::edits::tests::info("xyz")).unwrap();
    db.set_start_if_unknown(other.id, "2026-09-28T23:30:05.6+02:00").unwrap();
    assert_eq!(db.vod(other.id).unwrap().unwrap().info.started_at.as_deref(), Some("2026-09-28T21:30:06Z"));
}

/// A length of 0, as a site or ffmpeg may give for one it doesn't know, is
/// none (db.rs `add_vod`): a clip of the VOD isn't past its end, and its
/// first minute transcribed isn't all of it.
#[test]
fn a_vod_whose_length_is_given_as_0_has_none() {
    let db = Db::open(Path::new(":memory:")).unwrap();
    let id = db.add_vod(&VodInfo { duration: Some(0.0), ..info("a") }).unwrap().0.id;
    let clip = db.add_clip(id, 10.0, 20.0, "", true).unwrap();
    assert_eq!((clip.start, clip.end), (10.0, 20.0));
    db.insert_done(id, 0.0, Some(60.0), None).unwrap();
    let vod = db.vod(id).unwrap().unwrap();
    assert_eq!(vod.transcribed, crate::stretches::Transcribed::Some);
    assert_eq!(crate::stretches::gaps(&db.stretches(id).unwrap(), vod.info.duration), [(60.0, None)]);
}

#[test]
fn utc_times_read_back() {
    assert_eq!(utc_time(0.0), "1970-01-01T00:00:00Z");
    assert_eq!(utc_time(1790631005.0), "2026-09-28T21:30:05Z");
    assert_eq!(utc_time(1709251199.6), "2024-03-01T00:00:00Z", "rounded, over a leap day's end");
    for t in [0.0, 951782400.0, 1790631005.0] {
        assert_eq!(crate::chat::parse_time(&utc_time(t)), Some(t));
    }
}

/// As a VOD removed from the library is pasted again while its erasure is
/// under way (desktop vods.rs `add_to_library` finishes the erasure first
/// where it can): the gone row goes with all that was left of it, and the
/// VOD is added anew, under an id never given before though the old one
/// was the newest. One removed but not yet marked gone is listed again,
/// the same row as it was.
#[test]
fn a_vod_added_back_while_being_erased_is_added_anew_under_a_new_id() {
    let mut db = Db::open(Path::new(":memory:")).unwrap();
    let older = db.add_vod(&info("older")).unwrap().0.id;
    let vod = db.add_vod(&info("x")).unwrap().0.id;
    let chat: Vec<_> = (0..5).map(|i| message(i as f64, "a", "hi")).collect();
    db.add_chat(vod, &chat, &[]).unwrap();
    db.insert_segments(vod, &[Segment { start: 0.0, end: 1.0, text: "hi".into(), words: Vec::new() }]).unwrap();
    assert!(db.remove_entry(vod).unwrap(), "used by nothing now");
    db.set_gone(vod).unwrap();
    assert_eq!(db.delete_some_of(vod, 2).unwrap(), 2, "a part of its chat erased");
    assert_eq!(db.erase_left(vod).unwrap(), 4, "three messages and a segment left");
    let (again, created) = db.add_vod(&info("x")).unwrap();
    assert!(created && again.listed && !db.is_gone(again.id).unwrap());
    assert!(again.id > vod, "the gone VOD's id {vod} given again: {}", again.id);
    assert!(db.vod(vod).unwrap().is_none(), "the gone row is still there");
    assert_eq!(db.erase_left(vod).unwrap(), 0, "what was left of it went with its row");
    assert_eq!(db.erase_left(again.id).unwrap(), 0);
    assert!(db.vod(older).unwrap().is_some_and(|v| v.listed), "another VOD went too");
    // Removed, its erasure not begun.
    assert!(db.remove_entry(again.id).unwrap());
    let (back, created) = db.add_vod(&info("x")).unwrap();
    assert_eq!((back.id, created, back.listed), (again.id, false, true));
}

#[test]
fn audio_alone_by_file_type() {
    let db = Db::open(Path::new(":memory:")).unwrap();
    let vod = |name: &str| db.add_vod(&info(name)).unwrap().0.id;
    let (song, film, kept, nothing) = (vod("a"), vod("b"), vod("c"), vod("d"));
    db.set_source_path(song, "/music/song.MP3").unwrap();
    db.set_source_path(film, "/videos/film.mkv").unwrap();
    let video = |ext| db.files().source_video(kept, ext).to_string_lossy().into_owned();
    db.set_media_path(kept, Some(&video("m4a"))).unwrap();
    let audio_only = |id| db.vod(id).unwrap().unwrap().audio_only;
    assert!(audio_only(song) && audio_only(kept));
    assert!(!audio_only(film) && !audio_only(nothing));
    db.set_media_path(kept, Some(&video("mp4"))).unwrap();
    assert!(!audio_only(kept));
    assert!(db.set_media_path(kept, Some("/data/media/3.mp4")).is_err(), "only where it goes");
}

/// A file found to have no picture is audio alone though its type is a
/// video's (`Vod::audio_only`: "or a file with no picture in it"), one added
/// by an older version too, whose empty `thumb` says so. Not one whose length
/// isn't known, which got no thumbnail either way, nor a site's VOD without
/// an image.
#[test]
fn audio_alone_by_what_the_file_holds() {
    let db = Db::open(Path::new(":memory:")).unwrap();
    let vod = |name: &str, duration| db.add_vod(&VodInfo { duration, ..info(name) }).unwrap().0.id;
    let (call, film, endless, site) =
        (vod("a", Some(60.0)), vod("b", Some(60.0)), vod("c", None), vod("d", Some(60.0)));
    for (id, path) in [(call, "/calls/call.webm"), (film, "/videos/film.webm"), (endless, "/videos/endless.webm")] {
        db.set_source_path(id, path).unwrap();
    }
    let audio_only = |id| db.vod(id).unwrap().unwrap().audio_only;
    assert!(!audio_only(call), "not looked at yet");
    for id in [call, endless, site] {
        db.set_thumb(id, "").unwrap();
    }
    db.set_thumb(film, "2.jpg").unwrap();
    assert!(audio_only(call));
    assert!(!audio_only(film) && !audio_only(endless) && !audio_only(site));
}

#[test]
fn marks_come_in_time_order_and_go_with_their_vod() {
    let db = Db::open(Path::new(":memory:")).unwrap();
    let vod = db.add_vod(&info("x")).unwrap().0.id;
    let b = db.add_mark(vod, "cut", 20.0, None).unwrap();
    let a = db.add_mark(vod, "cut", 10.0, None).unwrap();
    let starts = |db: &Db| db.marks(vod).unwrap().into_iter().map(|m| m.start).collect::<Vec<_>>();
    assert_eq!(starts(&db), [10.0, 20.0]);
    assert!(db.move_mark(a.id, 30.0).unwrap());
    assert_eq!(starts(&db), [20.0, 30.0]);
    db.delete_mark(b.id).unwrap();
    assert_eq!(starts(&db), [30.0]);
    assert!(!db.move_mark(b.id, 1.0).unwrap(), "gone");
    let chapter = db.add_mark(vod, "chapter", 5.0, Some("Intro")).unwrap();
    assert!(db.set_mark_text(chapter.id, Some("Lunch")).unwrap());
    let marks = db.marks(vod).unwrap();
    assert_eq!((marks[0].kind.as_str(), marks[0].text.as_deref()), ("chapter", Some("Lunch")));
    assert!(db.set_mark_text(chapter.id, None).unwrap());
    assert_eq!(db.marks(vod).unwrap()[0].text, None);
    assert!(!db.set_mark_text(b.id, None).unwrap(), "gone");
    db.delete_vod(vod).unwrap();
    assert!(db.marks(vod).unwrap().is_empty());
}

/// What a clip's file was made with is kept with it (`set_made_as`),
/// for the page to make it again when that changes; unknown till then.
#[test]
fn a_clip_keeps_what_its_file_was_made_with() {
    use crate::settings::{ClipCodec, ClipQuality};
    let db = Db::open(Path::new(":memory:")).unwrap();
    let vod = db.add_vod(&info("x")).unwrap().0.id;
    let clip = db.add_clip(vod, 1.0, 2.0, "c", true).unwrap();
    assert_eq!(clip.encoding, None);
    let h265 = ClipEncoding { codec: ClipCodec::H265, quality: ClipQuality::High };
    db.set_made_as(clip.id, Some(h265)).unwrap();
    assert_eq!(db.clip(clip.id).unwrap().unwrap().encoding, Some(h265));
    assert_eq!(db.made_as(clip.id).unwrap(), Some(h265));
    db.set_made_as(clip.id, None).unwrap();
    assert_eq!(db.clip(clip.id).unwrap().unwrap().encoding, None);
    // As the page reads it.
    let json = serde_json::to_value(Some(h265)).unwrap();
    assert_eq!(json, serde_json::json!({ "codec": "h265", "quality": "high" }));
}

/// The mark that a drag took a clip's file is of the make it has (db.rs
/// `handed_out::TAKEN`: "cleared as the next is recorded"), but once its folder
/// of names was shown its names are the user's to take with every make
/// (`SHOWN`: "never cleared"), and so once its own file went, that file apart
/// (`OWN_FILE`). What's said of the file it has (its status, an error, the
/// file itself again) leaves each as it was.
#[test]
fn a_clip_s_mark_as_handed_out_is_of_the_make_it_has_unless_its_folder_was_shown() {
    let db = Db::open(Path::new(":memory:")).unwrap();
    let vod = db.add_vod(&info("x")).unwrap().0.id;
    let file = |id: i64, make: i64, ext: &str| db.files().clip_make(id, make, ext).to_string_lossy().into_owned();
    let marks = |id: i64| (db.clip_handed_out(id).unwrap(), db.clip_file_handed_out(id).unwrap());
    type Mark = fn(&Db, i64) -> Result<()>;
    type Case<'a> = (&'a str, &'a [Mark], (bool, bool), bool);
    // Each mark, what it says of the make it's put on, and of those after.
    let cases: [Case; 5] = [
        ("taken", &[Db::hand_out_clip], (true, false), false),
        ("shown", &[Db::hand_out_shown], (true, false), true),
        ("shown, then taken", &[Db::hand_out_shown, Db::hand_out_clip], (true, false), true),
        ("its own file", &[Db::hand_out_clip_file], (true, true), true),
        ("its own file, then shown", &[Db::hand_out_clip_file, Db::hand_out_shown], (true, true), true),
    ];
    for (what, noted, now, after) in cases {
        for cut in [true, false] {
            let id = db.add_clip(vod, 10.0, 20.0, what, true).unwrap().id;
            let record = |status: ClipStatus, file: Option<&str>| {
                if cut {
                    assert!(db.set_clip_file(id, 10.0, 20.0, status, file, None).unwrap());
                } else {
                    db.set_edit_render(id, status, file, None, None).unwrap();
                }
            };
            record(ClipStatus::Ready, Some(&file(id, 1, "mp4")));
            assert_eq!(marks(id), (false, false), "{what}, cut {cut}: a first file marked");
            for note in noted {
                note(&db, id).unwrap();
            }
            for status in [ClipStatus::Waiting, ClipStatus::Cutting, ClipStatus::Error] {
                record(status, None);
            }
            record(ClipStatus::Ready, Some(&file(id, 1, "mp4")));
            assert_eq!(marks(id), now, "{what}, cut {cut}: the make it has");
            record(ClipStatus::Waiting, Some(&file(id, 2, "mp4")));
            assert_eq!(marks(id), (after, false), "{what}, cut {cut}: the next make");
            record(ClipStatus::Ready, Some(&file(id, 3, "mov")));
            assert_eq!(marks(id), (after, false), "{what}, cut {cut}: the make after that");
        }
    }
}

/// What 0.7.3 makes of each mark, and this version of what 0.7.3 leaves
/// (db.rs `handed_out`: "a value new here must be one they keep more by, not
/// less"). 0.7.3 reads any but 0 as handed out, notes a clip shown or dragged
/// as the greater of its mark and 1, and leaves that as it makes it again. The
/// next make here then keeps every name, as one of them may be of a folder
/// shown ("Versions before wrote it for a drag as well").
#[test]
fn a_mark_073_left_or_read_keeps_a_clip_s_names() {
    let db = Db::open(Path::new(":memory:")).unwrap();
    let vod = db.add_vod(&info("x")).unwrap().0.id;
    let id = db.add_clip(vod, 10.0, 20.0, "c", true).unwrap().id;
    let record = |make: i64| {
        let file = db.files().clip_make(id, make, "mp4").to_string_lossy().into_owned();
        assert!(db.set_clip_file(id, 10.0, 20.0, ClipStatus::Ready, Some(&file), None).unwrap());
    };
    record(1);
    db.hand_out_clip(id).unwrap();
    let read_by_073: bool =
        db.conn.query_row("SELECT handed_out FROM renders WHERE clip_id = ?1", [id], |r| r.get(0)).unwrap();
    assert!(read_by_073, "0.7.3 takes a clip dragged out here for one nobody has");
    // Shown in its folder by 0.7.3.
    db.conn.execute("UPDATE renders SET handed_out = max(handed_out, 1) WHERE clip_id = ?1", [id]).unwrap();
    for make in 2..=3 {
        record(make);
        assert!(db.clip_handed_out(id).unwrap(), "make {make}: 0.7.3's mark cleared");
        assert!(!db.clip_file_handed_out(id).unwrap(), "make {make}: its own file taken for one that went");
    }
}

#[test]
fn clips_keep_their_order_and_follow_their_range() {
    let db = Db::open(Path::new(":memory:")).unwrap();
    let vod = db.add_vod(&info("x")).unwrap().0.id;
    let a = db.add_clip(vod, 10.0, 20.0, "first", true).unwrap();
    let b = db.add_clip(vod, 5.0, 8.0, "second", false).unwrap();
    assert_eq!(a.status, ClipStatus::Waiting);
    assert!(!b.shown, "dragged out only");
    db.show_clip(b.id).unwrap();
    assert!(db.clip(b.id).unwrap().unwrap().shown);
    let titles = |db: &Db| db.clips(vod).unwrap().into_iter().map(|c| c.title).collect::<Vec<_>>();
    assert_eq!(titles(&db), ["first", "second"], "in the order they were made");
    assert_eq!(db.unfinished_clips().unwrap().len(), 2);

    // A cut that finishes after its range moved isn't recorded.
    db.set_clip_range(a.id, 11.0, 20.0).unwrap();
    let file = db.files().clip_file(a.id, "mp4").to_string_lossy().into_owned();
    assert!(!db.set_clip_file(a.id, 10.0, 20.0, ClipStatus::Ready, Some(&file), None).unwrap());
    assert!(db.set_clip_file(a.id, 11.0, 20.0, ClipStatus::Ready, Some(&file), None).unwrap());
    let a = db.clip(a.id).unwrap().unwrap();
    assert_eq!((a.status, a.file_path.as_deref()), (ClipStatus::Ready, Some(&*file)));
    // Moved again: made again, at the same file.
    db.set_clip_range(a.id, 12.0, 20.0).unwrap();
    let a = db.clip(a.id).unwrap().unwrap();
    assert_eq!((a.status, a.file_path.as_deref()), (ClipStatus::Waiting, Some(&*file)));
    db.rename_clip(b.id, "renamed").unwrap();
    db.delete_clip(a.id).unwrap();
    assert_eq!(titles(&db), ["renamed"]);
    // One made only to drag out is forgotten later; its file was handed out.
    let c = db.add_clip(vod, 1.0, 2.0, "dragged", false).unwrap();
    assert!(!db.clip_handed_out(c.id).unwrap());
    db.hand_out_clip(c.id).unwrap();
    assert!(db.clip_handed_out(c.id).unwrap());
    assert!(db.has_hidden_clips().unwrap());
    assert_eq!(forgotten(&db), [(c.id, None, true)]);
    assert!(!db.has_hidden_clips().unwrap());
    assert_eq!(titles(&db), ["renamed"]);
    // They go with their VOD.
    db.delete_vod(vod).unwrap();
    assert!(db.clip(b.id).unwrap().is_none());
}

/// A clip cut stays in the library at the start, off its bar, while one
/// pasted from it has never had a file, and goes once that one has; one made
/// only to be dragged out goes at once (db.rs `forget_hidden_clips`: "but
/// those a clip pasted from them still needs").
#[test]
fn a_clip_cut_is_not_forgotten_while_its_paste_has_no_file() {
    let lib = crate::testkit::library::Library::new();
    let db = &lib.db;
    let vod = lib.add_site_vod("youtube", "x", "VOD x", 600.0).id;
    let cut = db.add_clip(vod, 10.0, 20.0, "cut", true).unwrap().id;
    let copy = db.copy_of(&crate::edits::Put::Clip { id: cut }).unwrap();
    let make = |id: i64| {
        let file = db.next_clip_file(id, "mp4").unwrap();
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, b"clip").unwrap();
        let file = file.to_string_lossy().into_owned();
        assert!(db.set_clip_file(id, 10.0, 20.0, ClipStatus::Ready, Some(&file), None).unwrap());
        file
    };
    let file = make(cut);
    db.hide_clip(cut).unwrap();
    let bar = db.vod_clip(vod).unwrap().unwrap();
    let onto = crate::clipboard::Paste::Bar { bar, after: None };
    let pasted = db.paste(onto, &[copy]).unwrap().clips[0].0;
    let dragged = db.add_clip(vod, 30.0, 40.0, "dragged", false).unwrap().id;
    // On a bar, waiting too, and of other footage.
    db.add_clip(vod, 50.0, 60.0, "waiting", true).unwrap();
    assert_eq!(db.held_for_pastes().unwrap(), [(pasted, cut)]);
    // Nor one that couldn't be made again as it is: its file may be the last.
    db.set_edit_render(cut, ClipStatus::Error, None, Some("Its video is gone."), None).unwrap();
    assert_eq!(db.held_for_pastes().unwrap(), [(pasted, cut)]);
    assert_eq!(forgotten(db), [(dragged, None, false)]);
    assert!(db.clip(cut).unwrap().is_some_and(|c| !c.shown), "forgotten, or back on its bar");
    make(pasted);
    assert!(db.held_for_pastes().unwrap().is_empty(), "still needed");
    assert_eq!(forgotten(db), [(cut, Some(file), false)]);
}

#[test]
fn lines_all_or_between() {
    let mut db = Db::open(Path::new(":memory:")).unwrap();
    let vod = db.add_vod(&info("x")).unwrap().0.id;
    let line = |start: f64, text: &str| Segment { start, end: start + 1.0, text: text.into(), words: Vec::new() };
    db.insert_segments(vod, &[line(0.0, "one"), line(2.5, "two")]).unwrap();
    db.insert_segments(vod, &[line(4.0, "three")]).unwrap();
    let texts = db.lines(vod).unwrap().into_iter().map(|l| l.text).collect::<Vec<_>>();
    assert_eq!(texts, ["one", "two", "three"]);
    let between = |from, to| db.lines_between(vod, from, to).unwrap().into_iter().map(|l| l.text).collect::<Vec<_>>();
    assert_eq!(between(2.5, Some(4.0)), ["two"], "from its start, to before its end");
    assert_eq!(between(1.0, None), ["two", "three"], "on to the end");
}

#[test]
fn status_names_round_trip() {
    use Status::*;
    for status in [Queued, Downloading, Ready, Transcribing, Paused, Done, Error, Status::None] {
        assert_eq!(Status::parse(status.as_str()), status);
    }
}

#[test]
fn keeps_the_library_order() {
    let db = Db::open(Path::new(":memory:")).unwrap();
    let a = db.add_vod(&info("a")).unwrap().0.id;
    let b = db.add_vod(&info("b")).unwrap().0.id;
    let ids = |db: &Db| db.vods().unwrap().iter().map(|v| v.id).collect::<Vec<_>>();
    assert_eq!(ids(&db), [b, a], "newest first");
    db.reorder_library(&[crate::edits::LibraryItem::Vod(a), crate::edits::LibraryItem::Vod(b)]).unwrap();
    assert_eq!(ids(&db), [a, b]);
    let c = db.add_vod(&info("c")).unwrap().0.id;
    assert_eq!(ids(&db), [c, a, b], "added on top");
}

#[test]
fn interrupted_jobs_return_to_their_queues() {
    let db = Db::open(Path::new(":memory:")).unwrap();
    let [down, trans, ready, done] = ["d", "t", "r", "x"].map(|id| db.add_vod(&info(id)).unwrap().0.id);
    let ask = |id, status, progress| {
        let stretch = db.request(id, 0.0, None).unwrap().id;
        db.set_stretch_status(stretch, status, progress, None).unwrap();
    };
    ask(down, Status::Downloading, 0.4);
    ask(trans, Status::Transcribing, 0.6);
    ask(ready, Status::Ready, 0.0);
    db.finish_stretch(db.request(done, 0.0, None).unwrap().id).unwrap();
    let status = |id| db.vod(id).unwrap().unwrap().status;

    // A quit mid-stage: each VOD goes back to wait for the stage it was in.
    db.requeue_interrupted().unwrap();
    assert_eq!(
        [status(down), status(trans), status(ready), status(done)],
        [Status::Queued, Status::Ready, Status::Ready, Status::Done]
    );

    // "Free up space" deleted the audio: VODs waiting to transcribe must download again.
    db.set_audio_path(ready, Some(&db.files().source_audio(ready, "m4a").to_string_lossy())).unwrap();
    db.forget_downloads().unwrap();
    assert_eq!(db.audio_path(ready).unwrap(), None);
    assert_eq!([status(trans), status(ready), status(done)], [Status::Queued, Status::Queued, Status::Done]);
}

#[test]
fn local_files_queue_separately() {
    let db = Db::open(Path::new(":memory:")).unwrap();
    let [link, file_a, file_b] = ["l", "a", "b"].map(|id| db.add_vod(&info(id)).unwrap().0.id);
    db.set_source_path(file_a, "/videos/a.mp4").unwrap();
    db.set_source_path(file_b, "/videos/b.mp4").unwrap();
    let [_, a, b] = [link, file_a, file_b].map(|id| db.request(id, 0.0, None).unwrap().id);
    let next = |local| db.next_stretch(Status::Queued, local).unwrap().map(|(v, _)| v.id);
    // In the order asked, as for links, but never a link.
    assert_eq!(next(false), Some(link));
    assert_eq!(next(true), Some(file_a));
    db.finish_stretch(a).unwrap();
    assert_eq!(next(true), Some(file_b));
    db.finish_stretch(b).unwrap();
    assert_eq!(next(true), None);
}

#[test]
fn reads_dont_wait_for_writes() {
    let dir = crate::TempDir::new("reader");
    let path = dir.join("library.sqlite");
    let db = Db::open(&path).unwrap();
    db.add_vod(&info("a")).unwrap();
    let reader = Db::open_reader(&crate::Paths::new(&*dir)).unwrap();
    // A write under way on the other connection, not yet committed.
    db.conn.execute_batch("BEGIN IMMEDIATE; DELETE FROM vods;").unwrap();
    let started = std::time::Instant::now();
    assert_eq!(reader.vods().unwrap().len(), 1, "what was there before the write");
    assert!(started.elapsed() < std::time::Duration::from_millis(500), "didn't wait for the writer");
    db.conn.execute_batch("COMMIT;").unwrap();
    assert!(reader.vods().unwrap().is_empty(), "and the write once it's done");
    assert!(reader.add_vod(&info("b")).is_err(), "it only reads");
}

/// A sound file's row gets the length counted, shorter or longer, and only a
/// file's on this computer (db.rs `correct_length`).
#[test]
fn only_a_file_on_this_computer_gets_a_length_counted() {
    let db = Db::open(Path::new(":memory:")).unwrap();
    let song = VodInfo { platform: "local".into(), duration: Some(17.94), ..info("/music/song.mp3") };
    let (file, site) = (db.add_vod(&song).unwrap().0.id, db.add_vod(&info("a")).unwrap().0.id);
    let length = |id| db.vod(id).unwrap().unwrap().info.duration;
    let sites = length(site);
    for seconds in [30.04, 12.5] {
        assert!(db.correct_length(file, seconds).unwrap());
        assert!(!db.correct_length(file, seconds).unwrap(), "known already");
        assert_eq!(length(file), Some(seconds));
    }
    assert!(!db.correct_length(site, 12.5).unwrap());
    assert_eq!(length(site), sites);
}
