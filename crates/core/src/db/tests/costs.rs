//! What reading and clearing the library costs, however much it holds: a clip is read by its own pieces, and the
//! search indexes, which are every VOD's, are rewritten only when words are to go, a part at a time.

use std::cell::Cell;
use std::sync::Mutex;

use rusqlite::StatementStatus;

use super::*;
use crate::chat::ChatStore;

/// Gives clip `clip` another `n` pieces of VOD `vod`.
fn add_pieces(db: &Db, clip: i64, vod: i64, n: i64) {
    db.conn
        .execute(
            "INSERT INTO items (clip_id, position, kind, vod_id, start, end)
             WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < ?3)
             SELECT ?1, i, 'piece', ?2, 0, 705600000 FROM n",
            params![clip, vod, n],
        )
        .unwrap();
}

/// How many steps SQLite takes to read clip `id`, as `Db::clip` reads it.
fn steps_to_read(db: &Db, id: i64) -> i32 {
    let mut stmt = db.conn.prepare(&format!("SELECT {CLIP_COLUMNS} FROM clips c {CLIP_JOIN} WHERE c.id = ?1")).unwrap();
    stmt.query_row([id], |r| clip_from_row(r, &db.files)).unwrap();
    stmt.get_status(StatementStatus::VmStep)
}

/// A clip is read by its own pieces, however many the library has (db.rs `CLIP_JOIN`: "A piece's own pieces are looked
/// up in its clip"), and by each of them once, however many it has itself ("The CROSS JOIN keeps `walk` first").
#[test]
fn reading_a_clip_reads_its_own_pieces_alone_and_each_once() {
    let db = Db::open(Path::new(":memory:")).unwrap();
    let vod = db.add_vod(&info("a")).unwrap().0.id;
    let clip = db.add_clip(vod, 10.0, 20.0, "c", true).unwrap().id;
    let edit = db.add_edit("e").unwrap().id;
    add_pieces(&db, edit, vod, 200);
    let (small, short) = (steps_to_read(&db, clip), steps_to_read(&db, edit));

    add_pieces(&db, db.add_edit("another").unwrap().id, vod, 5000);
    let big = steps_to_read(&db, clip);
    assert!(big < 2 * small, "{big} steps with 5000 pieces more in the library, {small} without");

    add_pieces(&db, edit, vod, 200);
    let long = steps_to_read(&db, edit);
    assert!(long < 3 * short, "{long} steps for an edit of 400 pieces, {short} for one of 200");
}

/// VOD `id`'s chat in the library, as a fetch of it saves it.
fn store_of(db: &Mutex<Db>, id: i64) -> LibraryChat<'_> {
    LibraryChat { db, vod_id: id, stopped: Default::default(), on_save: Box::new(|| {}), starts: Vec::new() }
}

/// What chat's search index is made of: each of its pages.
fn index_pages(db: &Db) -> Vec<(i64, Vec<u8>)> {
    let mut stmt = db.conn.prepare("SELECT id, block FROM chat_fts_data ORDER BY id").unwrap();
    stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().collect::<rusqlite::Result<_>>().unwrap()
}

/// Whether chat's search index has `word`, deleted or not.
fn index_has(db: &Db, word: &str) -> bool {
    index_pages(db).iter().any(|(_, page)| page.windows(word.len()).any(|w| w == word.as_bytes()))
}

/// The first fetch of a VOD's chat leaves the search index, which is every VOD's, as it is (db.rs `LibraryChat`'s
/// `clear`: "Not for a VOD with no old chat, as each one added is: that rewrites every VOD's").
#[test]
fn a_new_vods_chat_leaves_the_index_of_the_others_as_it_is() {
    let mut db = Db::open(Path::new(":memory:")).unwrap();
    let [other, new] = ["a", "b"].map(|id| db.add_vod(&info(id)).unwrap().0.id);
    // Two batches, as a fetch saves them: the index isn't in one part.
    db.add_chat(other, &[message(1.0, "v", "first")], &[1.0]).unwrap();
    db.add_chat(other, &[message(2.0, "v", "second")], &[2.0]).unwrap();
    let before = index_pages(&db);
    let db = Mutex::new(db);
    store_of(&db, new).clear().unwrap();
    assert!(index_pages(&db.lock().unwrap()) == before, "the index written again");
}

/// A chat fetched again begins with the old one's words out of the search index, also when the app ended after its
/// last message was erased and before that (db.rs `note_old_chat`: "the app ending before the words are out leaves no
/// message to tell by"), and when its VOD was removed and added back meanwhile (sources.rs `back_from_gone`: "the
/// words of the old one going first").
#[test]
fn a_chat_fetched_again_begins_with_the_old_ones_words_gone() {
    for cut_short in ["not", "the app ended", "removed and added back"] {
        let mut db = Db::open(Path::new(":memory:")).unwrap();
        let [vod, other] = ["a", "b"].map(|id| db.add_vod(&info(id)).unwrap().0.id);
        db.add_chat(vod, &[message(1.0, "v", "zanzibarquokka")], &[1.0]).unwrap();
        db.add_chat(other, &[message(1.0, "v", "plain")], &[1.0]).unwrap();
        match cut_short {
            "the app ended" => {
                assert!(db.note_old_chat(vod).unwrap());
                db.clear_some_chat(vod, 1000).unwrap();
            }
            "removed and added back" => {
                let edit = db.add_edit("e").unwrap().id;
                db.add_piece(edit, vod, (1.0, 2.0), "p", None).unwrap();
                db.remove_entry(vod).unwrap();
                db.set_gone(vod).unwrap();
                db.clear_some_chat(vod, 1000).unwrap();
                assert_eq!(db.add_vod(&info("a")).unwrap().0.id, vod);
            }
            _ => {}
        }
        assert!(index_has(&db, "quokka"), "{cut_short}: its words went by themselves");
        let db = Mutex::new(db);
        let mut store = store_of(&db, vod);
        assert_eq!(store.resume().unwrap().filter(|_| cut_short != "not"), None, "{cut_short}: from the start");
        store.clear().unwrap();
        let db = db.lock().unwrap();
        assert!(!index_has(&db, "quokka") && index_has(&db, "plain"), "{cut_short}");
        assert!(!db.note_old_chat(vod).unwrap(), "{cut_short}: nothing left to clear");
    }
}

/// Six thousand messages, each of words of its own beginning with `of`: an index of a few megabytes.
fn much_chat(of: &str) -> Vec<ChatMessage> {
    let words = |i: usize| (0..40).map(|w| format!("{of}{:08x} ", (i * 40 + w) * 2_654_435)).collect::<String>();
    (0..6000).map(|i| message(i as f64, "v", &words(i))).collect()
}

/// The search indexes are rewritten without what was deleted a part at a time, the library free between them (db.rs
/// `tidy`: "letting go of the library between the parts"), and once stopped no further, for the next one to do.
#[test]
fn the_indexes_are_tidied_a_part_at_a_time_and_stop_when_told() {
    let mut db = Db::open(Path::new(":memory:")).unwrap();
    let [gone, kept] = ["a", "b"].map(|id| db.add_vod(&info(id)).unwrap().0.id);
    db.add_chat(gone, &much_chat("quokka"), &[]).unwrap();
    db.add_chat(kept, &much_chat("plain"), &[]).unwrap();
    while db.clear_some_chat(gone, 1000).unwrap() > 0 {}

    let db = Mutex::new(db);
    let parts = Cell::new(0);
    let tidied = |last: usize| {
        parts.set(0);
        tidy(&db, || {
            assert!(db.try_lock().is_ok(), "the library held between the parts");
            parts.set(parts.get() + 1);
            parts.get() > last
        })
        .unwrap();
    };
    tidied(1);
    assert!(index_has(&db.lock().unwrap(), "quokka"), "stopped after its first part");
    tidied(usize::MAX);
    assert!(parts.get() > 3, "in {} parts", parts.get());
    let db = db.lock().unwrap();
    assert!(!index_has(&db, "quokka"), "the words erased are still in the index");
    db.conn.execute("INSERT INTO chat_fts (chat_fts) VALUES ('integrity-check')", []).unwrap();
    assert_eq!(db.search("plain00000000", &SearchFilter::default(), 10).unwrap().hits.len(), 1, "the other's stay");
}

/// The words erased go also when another VOD's chat is saved between the parts, however many batches of it (db.rs
/// `tidy_part`: "with two or three new ones it'd find nothing to do, the old words half taken out").
#[test]
fn the_words_erased_go_though_another_chat_is_saved_meanwhile() {
    for batches in 1..=3 {
        let mut db = Db::open(Path::new(":memory:")).unwrap();
        let [gone, kept, fetched] = ["a", "b", "c"].map(|id| db.add_vod(&info(id)).unwrap().0.id);
        db.add_chat(kept, &much_chat("plain"), &[]).unwrap();
        db.add_chat(gone, &[message(1.0, "v", "zanzibarquokka")], &[]).unwrap();
        // In one piece, as an earlier removal leaves it; what's erased since is a second.
        db.tidy_index("chat_fts").unwrap();
        while db.clear_some_chat(gone, 1000).unwrap() > 0 {}

        let db = Mutex::new(db);
        let parts = Cell::new(0);
        tidy(&db, || {
            parts.set(parts.get() + 1);
            if parts.get() == 2 {
                let mut db = db.lock().unwrap();
                assert!(index_has(&db, "quokka"), "gone in one part, with nothing saved meanwhile");
                for i in 0..batches {
                    db.add_chat(fetched, &[message(i as f64, "v", "newer")], &[]).unwrap();
                }
            }
            false
        })
        .unwrap();
        let db = db.lock().unwrap();
        assert!(
            !index_has(&db, "quokka"),
            "{batches} batches saved meanwhile: the words erased are still in the index"
        );
        assert!(index_has(&db, "newer"), "{batches} batches saved meanwhile: theirs went");
    }
}
