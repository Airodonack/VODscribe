//! The specs of kept stretches: what removing a VOD with its video makes of
//! a stretch other clips use (`Db::add_realized`, `Db::realize_piece`).

use std::path::Path;

use super::*;
use crate::chat::{ChatMessage, ChatPart, Kind};
use crate::edits::tests::info;
use crate::testkit::library::{says, spoken};
use crate::transcript::Segment;

fn word(text: &str, start: f64, end: f64) -> Word {
    Word { text: text.into(), start, end }
}

fn said(db: &mut Db, vod: i64, start: f64, end: f64, words: &[Word]) {
    let text: String = words.iter().map(|w| w.text.as_str()).collect();
    db.insert_segments(vod, &[Segment { start, end, text, words: words.to_vec() }]).unwrap();
}

fn message(time: f64, text: &str) -> ChatMessage {
    ChatMessage {
        time,
        author: "fan".into(),
        color: None,
        parts: vec![ChatPart::Text { text: text.into() }],
        kind: Kind::Message,
        amount: None,
        event_time: None,
        at: None,
    }
}

/// An edit with one piece of `vod`, `start`..`end` seconds: the edit and its piece.
fn an_edit(db: &Db, vod: i64, start: f64, end: f64) -> (i64, i64) {
    let edit = db.add_edit("e").unwrap().id;
    db.add_piece(edit, vod, (start, end), "p", None).unwrap();
    (edit, db.piece_rows(edit).unwrap()[0].id)
}

fn seconds(at: f64) -> Flicks {
    Flicks::from_seconds(at)
}

/// What removing a VOD with its video leaves to keep is the pieces of clips
/// other than its own and its clip bar's, edit by edit (sources.rs
/// `pieces_using`: "The pieces of VOD `vod_id` in clips other than its own
/// and its clip bar's: what removing it leaves, to realize").
#[test]
fn what_removing_a_vod_leaves_to_keep_is_the_pieces_other_clips_have_of_it() {
    let db = Db::open(Path::new(":memory:")).unwrap();
    let vod = db.add_vod(&info("x")).unwrap().0.id;
    let other = db.add_vod(&info("y")).unwrap().0.id;
    db.add_clip(vod, 1.0, 2.0, "snippet", true).unwrap();
    let (first, a) = an_edit(&db, vod, 10.0, 15.0);
    let (_, b) = an_edit(&db, vod, 30.0, 35.0);
    db.add_piece(first, other, (1.0, 2.0), "of another VOD", None).unwrap();
    db.add_piece(first, vod, (50.0, 55.0), "again", None).unwrap();
    let again = db.piece_rows(first).unwrap()[2].id;
    assert_eq!(db.pieces_using(vod).unwrap().iter().map(|p| p.id).collect::<Vec<_>>(), [a, again, b]);
}

/// A stretch kept is a source of its own: the stretch's length, the VOD's
/// title, link and channel, and not in the list (sources.rs `add_realized`:
/// "A new source for `start`..`end` seconds of VOD `vod_id` … the VOD's
/// title, link and channel ... Not listed").
#[test]
fn a_kept_stretch_is_a_source_of_its_own_with_the_vods_title_and_link_not_in_the_list() {
    let db = Db::open(Path::new(":memory:")).unwrap();
    let mut x = info("x");
    x.channel = Some("Marlowe".into());
    let vod = db.add_vod(&x).unwrap().0.id;
    let new = db.add_realized(vod, 10.0, 15.0).unwrap();
    let source = db.vod(new).unwrap().unwrap();
    assert_ne!(new, vod);
    assert_eq!(
        (source.info.duration, source.listed, source.info.title.as_str(), source.info.url.as_str()),
        (Some(5.0), false, "VOD x", "https://youtu.be/x")
    );
    assert_eq!(source.info.channel.as_deref(), Some("Marlowe"));
}

/// A stretch kept of a removed VOD still says the day its stream began
/// (sources.rs `add_realized`; db.rs `stream_day`), which a Kick VOD has only
/// its id to tell by: clips of it are named by the day as before.
#[test]
fn a_kept_stretch_of_a_kick_vod_has_the_day_its_stream_began() {
    let db = Db::open(Path::new(":memory:")).unwrap();
    // From 11:00 on the 15th in UTC, which is the 15th about everywhere.
    let kick = crate::fetch::VodInfo { platform: "kick".into(), ..info("01a13f38-0b80-797e-9646-df39aa9989ee") };
    let vod = db.add_vod(&kick).unwrap().0.id;
    let new = db.add_realized(vod, 10.0, 15.0).unwrap();
    assert_eq!(db.vod(new).unwrap().unwrap().info.published.as_deref(), Some("2026-10-15"));
}

/// A stretch kept has the words said in it, in its own time from 0, a line
/// cut at the stretch's edges keeping only the words inside it (sources.rs
/// `add_realized`: "its transcript and chat in that stretch, moved to the
/// new source's time (from 0)").
#[test]
fn a_kept_stretch_has_the_words_said_in_it_in_its_own_time() {
    let mut db = Db::open(Path::new(":memory:")).unwrap();
    let vod = db.add_vod(&info("x")).unwrap().0.id;
    // A line and words cut at the stretch's start and end, and ones that only touch it.
    said(&mut db, vod, 5.0, 12.0, &[word(" a", 5.0, 6.0), word(" k", 8.0, 10.0), word(" b", 9.5, 12.0)]);
    said(&mut db, vod, 8.0, 10.0, &[word(" e", 8.0, 10.0)]);
    said(&mut db, vod, 12.5, 14.0, &[word(" c", 12.5, 14.0)]);
    said(&mut db, vod, 14.0, 16.0, &[word(" i", 14.5, 15.5), word(" m", 15.0, 16.0)]);
    said(&mut db, vod, 15.0, 16.0, &[word(" f", 15.0, 16.0)]);
    said(&mut db, vod, 20.0, 21.0, &[word(" d", 20.0, 21.0)]);
    let new = db.add_realized(vod, 10.0, 15.0).unwrap();
    let lines = db.lines(new).unwrap();
    assert_eq!(
        lines.iter().map(|l| (l.start, l.end, l.text.as_str())).collect::<Vec<_>>(),
        [(0.0, 2.0, "b"), (2.5, 4.0, "c"), (4.0, 5.0, "i")]
    );
    let words = db.words_between(new, 0.0, 5.0).unwrap();
    assert_eq!(
        words.iter().map(|w| (w.text.as_str(), w.start, w.end)).collect::<Vec<_>>(),
        [(" b", 0.0, 2.0), (" c", 2.5, 4.0), (" i", 4.5, 5.0)]
    );
}

/// The lines of `source`'s transcript, as text.
fn texts(db: &Db, source: i64) -> Vec<String> {
    db.lines(source).unwrap().into_iter().map(|l| l.text).collect()
}

/// A transcribed line kept keeps the spaces between its words, and so does
/// what's left of one cut at the stretch's edge (sources.rs `add_realized`:
/// "a line cut at an edge reading as what's left of it did"; transcript.rs
/// `Segmenter` puts a space between words).
#[test]
fn a_kept_stretchs_lines_keep_the_spaces_between_their_words() {
    let mut db = Db::open(Path::new(":memory:")).unwrap();
    let vod = db.add_vod(&info("x")).unwrap().0.id;
    // A word a second: this line's last two are in the stretch.
    says(&mut db, vod, spoken(7.0, "So what do you mean?", 1.0, 0.8));
    says(&mut db, vod, spoken(12.0, "You know what.", 0.3, 0.2));
    says(&mut db, vod, spoken(13.0, "Right, that one there.", 1.0, 0.8));
    let new = db.add_realized(vod, 10.0, 15.0).unwrap();
    assert_eq!(texts(&db, new), ["you mean?", "You know what.", "Right, that"]);
}

/// An edit reads the same once its VOD is removed with its video: its
/// transcript and its captions, on the stretch kept, say what they did on
/// the VOD (sources.rs module doc: "the stretch, exactly, is made into a
/// source of its own (... with that stretch's transcript and chat ...)").
#[test]
fn an_edits_transcript_and_captions_read_the_same_on_the_stretch_kept() {
    let mut db = Db::open(Path::new(":memory:")).unwrap();
    let vod = db.add_vod(&info("x")).unwrap().0.id;
    says(&mut db, vod, spoken(7.0, "So what do you mean?", 1.0, 0.8));
    says(&mut db, vod, spoken(12.0, "You know what.", 0.3, 0.2));
    let (edit, piece) = an_edit(&db, vod, 10.0, 15.0);
    let read = |db: &Db| {
        let pieces = db.edit_pieces(edit).unwrap();
        let lines = crate::edits::clip_segments(&pieces, |vod| db.segments(vod)).unwrap();
        let cues = crate::edits::clip_cues(&pieces, |vod| db.segments(vod)).unwrap();
        (lines.into_iter().map(|l| l.text).collect::<Vec<_>>(), cues.into_iter().map(|c| c.text).collect::<Vec<_>>())
    };
    let before = read(&db);
    let new = db.add_realized(vod, 10.0, 15.0).unwrap();
    assert!(db.realize_piece(piece, new, db.revision(edit).unwrap().unwrap()).unwrap());
    db.delete_vod(vod).unwrap();
    assert_eq!(before.0, ["you mean?", "You know what."]);
    assert_eq!(read(&db), before);
}

/// An imported line kept is as its file wrote it: whole, its text, though
/// the words timed for it differ (a corrected line's do); cut, what's left
/// of its text, with its punctuation, and without spaces in a language
/// that has none (transcript.rs `text_of`: "so it's spaced and punctuated
/// as it was in any language").
#[test]
fn a_kept_stretchs_imported_lines_read_as_their_file_wrote_them() {
    let mut db = Db::open(Path::new(":memory:")).unwrap();
    let vod = db.add_vod(&info("x")).unwrap().0.id;
    let lines = [
        // Cut at the stretch's start, after "said" and after 今日.
        (
            "He said: “well, no”.",
            vec![word("He", 9.0, 9.5), word("said", 9.5, 10.0), word("well", 10.1, 10.5), word("no", 10.5, 11.0)],
        ),
        (
            "今日は、いい天気。",
            vec![word("今日", 9.1, 9.9), word("は", 10.2, 10.4), word("いい", 10.4, 10.8), word("天気", 10.8, 11.1)],
        ),
        (
            "彼は「いい」と",
            vec![word("彼", 9.2, 9.5), word("は", 9.5, 9.9), word("いい", 10.2, 10.8), word("と", 10.8, 11.0)],
        ),
        // Whole, its text not the words timed.
        ("The Eagle has landed.", vec![word("the", 12.0, 12.2), word("angle", 12.2, 12.6), word("landed", 12.6, 13.0)]),
        // Cut at the stretch's end, its text not the words timed.
        (
            "Tranquility Base here.",
            vec![word("tranguelity", 14.0, 14.5), word("base", 14.5, 14.9), word("hear", 15.2, 15.5)],
        ),
        // The same, its words with spaces of their own.
        (
            "We don't go.",
            vec![word(" we", 14.2, 14.4), word(" don", 14.4, 14.6), word("'t", 14.6, 14.7), word(" goh", 15.1, 15.3)],
        ),
    ];
    let lines = lines.map(|(text, words)| Segment {
        start: words[0].start,
        end: words[words.len() - 1].end,
        text: text.into(),
        words,
    });
    db.insert_segments(vod, &lines).unwrap();
    let new = db.add_realized(vod, 10.0, 15.0).unwrap();
    assert_eq!(
        texts(&db, new),
        ["“well, no”.", "は、いい天気。", "「いい」と", "The Eagle has landed.", "tranguelity base", "we don't"]
    );
}

/// An imported line whole in the stretch keeps its text whatever times its
/// words have, which an import doesn't check (sources.rs `add_realized`:
/// "Whole in the stretch, it's as it was"): untimed, timed from the line's
/// own start, or one of them untimed.
#[test]
fn a_line_whole_in_a_kept_stretch_keeps_its_text_whatever_its_words_times() {
    let mut db = Db::open(Path::new(":memory:")).unwrap();
    let vod = db.add_vod(&info("x")).unwrap().0.id;
    let line = |start: f64, text: &str, words: Vec<Word>| Segment { start, end: start + 1.0, text: text.into(), words };
    let lines = [
        line(11.0, "Hello there.", vec![word("Hello", 0.0, 0.0), word("there.", 0.0, 0.0)]),
        line(12.0, "Hello again.", vec![word("Hello", 0.0, 0.4), word("again.", 0.4, 0.8)]),
        line(
            13.0,
            "In 2026 we won.",
            vec![word("In", 13.0, 13.2), word("2026", 0.0, 0.0), word("we", 13.4, 13.6), word("won.", 13.6, 14.0)],
        ),
    ];
    db.insert_segments(vod, &lines).unwrap();
    let new = db.add_realized(vod, 10.0, 15.0).unwrap();
    assert_eq!(texts(&db, new), ["Hello there.", "Hello again.", "In 2026 we won."]);
}

/// A stretch within a pause of a line, none of its words in it, has none of
/// that line (sources.rs `add_realized`: "its transcript and chat in that
/// stretch"): not all of it, as if it were said there.
#[test]
fn a_kept_stretch_within_a_pause_of_a_line_has_none_of_it() {
    let mut db = Db::open(Path::new(":memory:")).unwrap();
    let vod = db.add_vod(&info("x")).unwrap().0.id;
    says(&mut db, vod, vec![word("Wait", 9.0, 9.5), word("for", 11.0, 11.2), word("it", 11.2, 11.4)]);
    let new = db.add_realized(vod, 9.8, 10.8).unwrap();
    assert_eq!(texts(&db, new), Vec::<String>::new());
}

/// A stretch kept has the chat sent in it, in its own time from 0 (sources.rs
/// `add_realized`: "its transcript and chat in that stretch, moved to the
/// new source's time (from 0)"): from its start up to, not including, its end.
#[test]
fn a_kept_stretch_has_the_chat_sent_in_it_in_its_own_time() {
    let db = Db::open(Path::new(":memory:")).unwrap();
    let vod = db.add_vod(&info("x")).unwrap().0.id;
    let chat: Vec<_> = [(9.5, "before"), (10.0, "first"), (12.5, "middle"), (14.9, "last"), (15.0, "after")]
        .map(|(at, text)| message(at, text))
        .into();
    crate::db::insert_chat(&db.conn, vod, &chat).unwrap();
    let new = db.add_realized(vod, 10.0, 15.0).unwrap();
    let kept = db.chat_of_kind(new, Kind::Message).unwrap();
    let said: Vec<_> = kept.iter().map(|(_, m)| (m.time, m.parts.clone())).collect();
    assert_eq!(
        said,
        [
            (0.0, vec![ChatPart::Text { text: "first".into() }]),
            (2.5, vec![ChatPart::Text { text: "middle".into() }]),
            (4.9, vec![ChatPart::Text { text: "last".into() }]),
        ]
    );
}

/// A stretch kept holds as transcribed what of it the VOD had transcribed,
/// in its own time (sources.rs `add_realized`: "What of the stretch was
/// transcribed, in the new source's time"), and nothing of what was only asked.
#[test]
fn a_kept_stretch_is_transcribed_where_the_vod_was() {
    let db = Db::open(Path::new(":memory:")).unwrap();
    let vod = db.add_vod(&info("x")).unwrap().0.id;
    db.insert_done(vod, 0.0, Some(12.0), Some("m")).unwrap();
    db.insert_done(vod, 14.0, Some(30.0), Some("m")).unwrap();
    db.insert_done(vod, 40.0, Some(50.0), Some("m")).unwrap();
    // Touching the stretch's edges only: nothing of it.
    db.insert_done(vod, 2.0, Some(10.0), Some("m")).unwrap();
    db.insert_done(vod, 15.0, Some(20.0), Some("m")).unwrap();
    db.conn.execute("UPDATE stretches SET status = 'waiting' WHERE start = 14.0", []).unwrap();
    let new = db.add_realized(vod, 10.0, 15.0).unwrap();
    let done: Vec<_> = db
        .stretches(new)
        .unwrap()
        .iter()
        .map(|s| (s.start, s.end, s.status == crate::db::Status::Done, s.model.clone()))
        .collect();
    assert_eq!(done, [(0.0, Some(2.0), true, Some("m".to_string()))]);
}

/// A stretch kept keeps who speaks, and subs, gifts and tips with their
/// amounts and when they happened (CHANGELOG.md, 0.7.0 Fixes: "Kept
/// stretches keep subs, gifts and tips.").
#[test]
fn a_kept_stretch_keeps_who_speaks_and_chat_events() {
    let mut db = Db::open(Path::new(":memory:")).unwrap();
    let vod = db.add_vod(&info("x")).unwrap().0.id;
    said(&mut db, vod, 11.0, 12.0, &[word(" hi", 11.0, 12.0)]);
    db.conn.execute("UPDATE segments SET speaker = 'Marlowe' WHERE vod_id = ?1", [vod]).unwrap();
    let sub = ChatMessage {
        color: Some("#ff0000".into()),
        kind: Kind::Sub,
        amount: Some(2.0),
        event_time: Some(12.5),
        ..message(13.0, "resubbed")
    };
    crate::db::insert_chat(&db.conn, vod, &[sub]).unwrap();
    let (edit, piece) = an_edit(&db, vod, 10.0, 15.0);

    // Kept, then the VOD deleted with its video.
    let new = db.add_realized(vod, 10.0, 15.0).unwrap();
    let base = db.revision(edit).unwrap().unwrap();
    assert!(db.realize_piece(piece, new, base).unwrap());
    db.delete_vod(vod).unwrap();

    let lines = db.lines(new).unwrap();
    assert_eq!(
        lines.iter().map(|l| (l.start, l.text.as_str(), l.speaker.as_deref())).collect::<Vec<_>>(),
        [(1.0, "hi", Some("Marlowe"))]
    );
    let subs = db.chat_of_kind(new, Kind::Sub).unwrap();
    assert_eq!(
        subs.iter().map(|(_, m)| (m.time, m.author.as_str(), m.amount, m.event_time)).collect::<Vec<_>>(),
        [(3.0, "fan", Some(2.0), Some(2.5))]
    );
}

/// A piece moves to the stretch kept for it: it keeps its id, plays the
/// stretch from 0, and has as its origin the time its file starts at in the
/// VOD it was of (sources.rs `realize_piece`: "Moves piece `piece` to source
/// `to`, which holds its stretch from 0 …: its times in `to`'s, its origin
/// where `to` starts in what it was of"; module doc: "the piece moves to it,
/// keeping its id and its origin").
#[test]
fn a_piece_moves_to_its_kept_stretch_keeping_its_id_with_the_origin_where_it_starts() {
    let db = Db::open(Path::new(":memory:")).unwrap();
    let vod = db.add_vod(&info("x")).unwrap().0.id;
    db.add_clip(vod, 1.0, 2.0, "snippet", true).unwrap();
    let (edit, piece) = an_edit(&db, vod, 10.0, 15.0);
    let new = db.add_realized(vod, 10.0, 15.0).unwrap();
    assert!(db.realize_piece(piece, new, db.revision(edit).unwrap().unwrap()).unwrap());
    let row = db.piece_rows(edit).unwrap().remove(0);
    assert_eq!((row.id, row.vod_id, row.start, row.end), (piece, new, Flicks::ZERO, Some(seconds(5.0))));
    assert_eq!(row.origin, Some(seconds(10.0)));
    assert_eq!((db.uses(vod).unwrap(), db.uses(new).unwrap()), (2, 1), "the VOD's own clip and snippet still use it");
    assert!(db.pieces_using(vod).unwrap().is_empty());
}

/// A piece kept twice (its kept stretch itself removed with its video) still
/// has its origin in the VOD it first came from (edits.rs `PieceRow::origin`:
/// "A realized piece: the VOD's time its file starts at").
#[test]
fn a_piece_kept_twice_has_its_origin_where_it_first_came_from() {
    let db = Db::open(Path::new(":memory:")).unwrap();
    let vod = db.add_vod(&info("x")).unwrap().0.id;
    let (edit, piece) = an_edit(&db, vod, 10.0, 20.0);
    let first = db.add_realized(vod, 10.0, 20.0).unwrap();
    assert!(db.realize_piece(piece, first, db.revision(edit).unwrap().unwrap()).unwrap());
    let trimmed = db.piece_rows(edit).unwrap()[0].clone();
    assert_eq!(trimmed.origin, Some(seconds(10.0)));
    // The edit uses 2..5 s of what was kept; keeping that is a stretch again.
    db.change(edit, None, |db| {
        db.conn.execute(
            "UPDATE items SET start = ?2, end = ?3 WHERE id = ?1",
            params![piece, seconds(2.0).0, seconds(5.0).0],
        )?;
        Ok(())
    })
    .unwrap();
    let second = db.add_realized(first, 2.0, 5.0).unwrap();
    assert!(db.realize_piece(piece, second, db.revision(edit).unwrap().unwrap()).unwrap());
    let row = db.piece_rows(edit).unwrap().remove(0);
    assert_eq!((row.vod_id, row.start, row.end), (second, Flicks::ZERO, Some(seconds(3.0))));
    assert_eq!(row.origin, Some(seconds(12.0)));
}

/// A piece of a clip that changed since the stretch was made isn't moved: it
/// is told so, for the stretch to be made again (sources.rs `realize_piece`:
/// "A change to its clip against revision `base`, so one made from the clip
/// as it was before (`Stale` otherwise)").
#[test]
fn a_piece_of_a_clip_changed_since_its_stretch_was_made_is_not_moved() {
    let db = Db::open(Path::new(":memory:")).unwrap();
    let vod = db.add_vod(&info("x")).unwrap().0.id;
    let (edit, piece) = an_edit(&db, vod, 10.0, 15.0);
    let new = db.add_realized(vod, 10.0, 15.0).unwrap();
    let base = db.revision(edit).unwrap().unwrap();
    db.change(edit, None, |_| Ok(())).unwrap();
    let err = db.realize_piece(piece, new, base).unwrap_err();
    assert!(err.downcast_ref::<crate::edits::Stale>().is_some(), "{err:#}");
    let row = db.piece_rows(edit).unwrap().remove(0);
    assert_eq!((row.vod_id, row.start, row.end), (vod, seconds(10.0), Some(seconds(15.0))));
}

/// A piece isn't moved to a stretch that isn't its own: not one of another
/// length, and not a piece that's gone (sources.rs `realize_piece`: "false if
/// the piece is gone or no longer the stretch `to` holds").
#[test]
fn a_piece_is_not_moved_to_a_stretch_that_is_no_longer_its_own() {
    let db = Db::open(Path::new(":memory:")).unwrap();
    let vod = db.add_vod(&info("x")).unwrap().0.id;
    let (edit, piece) = an_edit(&db, vod, 10.0, 15.0);
    let longer = db.add_realized(vod, 10.0, 16.0).unwrap();
    let base = db.revision(edit).unwrap().unwrap();
    assert!(!db.realize_piece(piece, longer, base).unwrap());
    let row = db.piece_rows(edit).unwrap().remove(0);
    assert_eq!((row.vod_id, row.start, row.end), (vod, seconds(10.0), Some(seconds(15.0))));
    let new = db.add_realized(vod, 10.0, 15.0).unwrap();
    db.remove_piece(piece).unwrap();
    assert!(!db.realize_piece(piece, new, db.revision(edit).unwrap().unwrap()).unwrap());
}

/// A stretch kept that no piece moved to is a source nothing uses, left to
/// erase (sources.rs module doc: "A source stays while any piece uses it").
#[test]
fn a_kept_stretch_no_piece_moved_to_is_a_source_nothing_uses() {
    let db = Db::open(Path::new(":memory:")).unwrap();
    let vod = db.add_vod(&info("x")).unwrap().0.id;
    let (edit, piece) = an_edit(&db, vod, 10.0, 15.0);
    let unused = db.add_realized(vod, 10.0, 15.0).unwrap();
    assert_eq!(db.unused_sources().unwrap(), [unused]);
    assert!(db.realize_piece(piece, unused, db.revision(edit).unwrap().unwrap()).unwrap());
    assert!(db.unused_sources().unwrap().is_empty());
}

/// Every stretch other clips use is kept, though two pieces are of the same
/// stretch (sources.rs module doc: "removing a VOD and deleting its video
/// first realizes each stretch other clips use"), as two edits using the same
/// moments are.
#[test]
fn two_pieces_of_the_same_stretch_are_each_kept() {
    let db = Db::open(Path::new(":memory:")).unwrap();
    let vod = db.add_vod(&info("x")).unwrap().0.id;
    let (a, one) = an_edit(&db, vod, 10.0, 15.0);
    let (b, two) = an_edit(&db, vod, 10.0, 15.0);
    let first = db.add_realized(vod, 10.0, 15.0).unwrap();
    assert!(db.realize_piece(one, first, db.revision(a).unwrap().unwrap()).unwrap());
    let second = db.add_realized(vod, 10.0, 15.0).unwrap();
    assert_ne!(first, second);
    assert!(db.realize_piece(two, second, db.revision(b).unwrap().unwrap()).unwrap());
    assert!(db.pieces_using(vod).unwrap().is_empty());
}

/// What an edit asked to be transcribed of a stretch goes with the stretch
/// as it's kept: asked of the new source, in its time, for the part the
/// piece plays; a paused one stays paused, and the VOD's own aren't asked
/// (sources.rs `realize_piece`: "What the piece's edit asked to be
/// transcribed there, and isn't yet, it asks of `to` too"). One that only
/// reaches into the piece from its neighbour, to the edge of a line, isn't
/// asked of it ("nor a sliver").
#[test]
fn an_edits_transcription_goes_with_the_stretch_kept() {
    let db = Db::open(Path::new(":memory:")).unwrap();
    let vod = db.add_vod(&info("x")).unwrap().0.id;
    let (edit, piece) = an_edit(&db, vod, 10.0, 20.0);
    db.request(vod, 11.0, Some(12.0)).unwrap();
    db.request_from(vod, 5.0, Some(14.0), Some(edit)).unwrap();
    let paused = db.request_from(vod, 16.0, Some(18.0), Some(edit)).unwrap().id;
    db.set_stretch_status(paused, crate::db::Status::Paused, 0.0, None).unwrap();
    db.request_from(vod, 19.7, Some(30.0), Some(edit)).unwrap();
    let kept = db.add_realized(vod, 10.0, 20.0).unwrap();
    assert!(db.realize_piece(piece, kept, db.revision(edit).unwrap().unwrap()).unwrap());
    let asked: Vec<_> = db.requests(kept).unwrap().iter().map(|s| (s.start, s.end, s.status, s.asked_by)).collect();
    assert_eq!(
        asked,
        [
            (0.0, Some(4.0), crate::db::Status::Queued, Some(edit)),
            (6.0, Some(8.0), crate::db::Status::Paused, Some(edit)),
        ]
    );
}
