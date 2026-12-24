//! What reading the library, and clearing it, costs however much it holds: a clip read by its own pieces.

use rusqlite::StatementStatus;

use super::*;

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
