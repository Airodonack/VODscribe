//! Sources: the VODs clips' pieces are stretches of. A source stays while
//! any piece uses it (`Db::uses`). Removing a VOD and deleting its video
//! first *realizes* each stretch other clips use: the stretch, exactly, is
//! made into a source of its own (a file in the data folder, with that
//! stretch's transcript and chat, in its own time), and the piece moves to
//! it, keeping its id and its origin (the old source's time its file starts
//! at). A source deleted without that (`Db::set_gone`) leaves holes.

use anyhow::{Context, Result};
use rusqlite::{OptionalExtension, params};

use crate::db::{CHAT_COLUMNS, Db, SEGMENT_COLUMNS, now};
use crate::edits::{PIECE_COLUMNS, PieceRow, marks_in_pieces, piece_from_row};
use crate::time::Flicks;
use crate::transcript::{Word, text_of};

impl Db {
    /// The pieces of VOD `vod_id` in clips other than its own and its clip
    /// bar's: what removing it leaves, to realize.
    pub fn pieces_using(&self, vod_id: i64) -> Result<Vec<PieceRow>> {
        let sql = format!(
            "SELECT {PIECE_COLUMNS} FROM items WHERE kind = 'piece' AND vod_id = ?1
               AND clip_id NOT IN (SELECT id FROM clips WHERE whole_of = ?1
                                   OR bar_of IN (SELECT id FROM clips WHERE whole_of = ?1))
             ORDER BY clip_id, id"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        Ok(stmt.query_map([vod_id], piece_from_row)?.collect::<rusqlite::Result<_>>()?)
    }

    /// A new source for `start`..`end` seconds of VOD `vod_id`, which is to
    /// be made into a file (`set_media_path`, once it is): the VOD's title,
    /// link and channel, its day (`stream_day`), and its transcript and chat
    /// in that stretch, moved to the new source's time (from 0), a line cut
    /// at an edge reading as what's left of it did (`text_of`). Not listed.
    /// Its id.
    ///
    /// Its `platform_id` is `<vod>:<start>-<end>:<id>`, by which what
    /// still names the VOD finds it (kept.rs): the new source's own
    /// id, never given again (`vod_ids`), keeps it unique however many
    /// times, and how soon after one another, the same stretch is kept.
    pub fn add_realized(&self, vod_id: i64, start: f64, end: f64) -> Result<i64> {
        self.atomically(|db| {
            let id = db.id_for_vod()?;
            let day = db.vod(vod_id)?.map(|v| db.stream_day(&v.info)).transpose()?.flatten();
            db.conn.execute(
                "INSERT INTO vods (id, platform, platform_id, url, title, channel, channel_login, channel_url, duration, thumbnail, published,
                                   status, progress, added_at, model, chat)
                 SELECT ?6, 'realized', ?1 || ':' || ?2 || '-' || ?3 || ':' || ?6, url, title, channel, channel_login, channel_url, ?4,
                        thumbnail, ?7, 'done', 1.0, ?5, model, chat
                 FROM vods WHERE id = ?1",
                params![vod_id, start, end, end - start, now(), id, day],
            )?;
            let segments: Vec<(f64, f64, String, String, Option<String>)> = {
                let mut stmt = db.conn.prepare(
                    "SELECT start, end, text, words, speaker FROM segments
                     WHERE vod_id = ?1 AND end > ?2 AND start < ?3 ORDER BY start",
                )?;
                stmt.query_map(params![vod_id, start, end], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
                })?
                .collect::<rusqlite::Result<_>>()?
            };
            for (a, b, text, words, speaker) in segments {
                let words: Vec<Word> = serde_json::from_str(&words).unwrap_or_default();
                let kept = |w: &Word| w.end > start && w.start < end;
                // Whole in the stretch, it's as it was, whatever times its
                // words have (an import's aren't checked).
                let whole = a >= start - 1e-6 && b <= end + 1e-6;
                // A stretch within a pause of the line's has none of it.
                if !whole && !words.is_empty() && !words.iter().any(kept) {
                    continue;
                }
                let text = if whole { text.trim().to_string() } else { text_of(&text, &words, kept) };
                let words: Vec<Word> = words
                    .into_iter()
                    .filter(kept)
                    .map(|w| Word { start: (w.start - start).max(0.0), end: (w.end - start).min(end - start), ..w })
                    .collect();
                db.conn.execute(
                    &format!("INSERT INTO segments ({SEGMENT_COLUMNS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6)"),
                    params![
                        id,
                        (a - start).max(0.0),
                        (b - start).min(end - start),
                        text,
                        serde_json::to_string(&words)?,
                        speaker
                    ],
                )?;
            }
            // What of the stretch was transcribed, in the new source's time.
            for done in db.stretches(vod_id)?.into_iter().filter(|s| s.status == crate::db::Status::Done) {
                let (a, b) = (done.start.max(start), done.end.unwrap_or(f64::INFINITY).min(end));
                if b > a {
                    db.insert_done(id, a - start, Some(b - start), done.model.as_deref())?;
                }
            }
            // Every column, in the new source's time (`CHAT_COLUMNS`).
            db.conn.execute(
                &format!(
                    "INSERT INTO chat ({CHAT_COLUMNS})
                     SELECT ?1, time - ?2, author, color, text, parts, kind, amount, event_time - ?2 FROM chat
                     WHERE vod_id = ?3 AND time >= ?2 AND time < ?4 ORDER BY time, id"
                ),
                params![id, start, vod_id, end],
            )?;
            Ok(id)
        })
    }

    /// Moves piece `piece` to source `to`, which holds its stretch from 0
    /// (`add_realized`): its times in `to`'s, its origin where `to` starts in
    /// what it was of. The clip's marks that show in it (its chapters,
    /// highlights and cuts) go with it, on the same moments, or they'd go
    /// with the VOD. A change to its clip against revision `base`, so one
    /// made from the clip as it was before (`Stale` otherwise); false if the
    /// piece is gone or no longer the stretch `to` holds.
    pub fn realize_piece(&self, piece: i64, to: i64, base: i64) -> Result<bool> {
        let sql = format!("SELECT {PIECE_COLUMNS} FROM items WHERE id = ?1");
        let Some(row) = self.conn.query_row(&sql, [piece], piece_from_row).optional()? else { return Ok(false) };
        let length: f64 = self
            .conn
            .query_row("SELECT duration FROM vods WHERE id = ?1", [to], |r| r.get::<_, Option<f64>>(0))?
            .context("That source has no length.")?;
        let Some(end) = row.end else { return Ok(false) };
        if ((end - row.start).seconds() - length).abs() > 0.001 {
            return Ok(false);
        }
        let shift = row.start;
        let origin = row.origin.unwrap_or(Flicks::ZERO) + shift;
        self.change(row.clip_id, Some(base), |db| {
            // Placed over the pieces as they all were, with the marks as they
            // were: one moved already still counts, so each mark's piece is
            // the same one throughout.
            let pieces = db.pieces_before_kept(&db.edit_pieces(row.clip_id)?)?;
            let marks = db.clip_marks(row.clip_id)?;
            let on: Vec<i64> = marks.iter().filter(|(_, m)| m.vod_id == row.vod_id).map(|(id, _)| *id).collect();
            let placed = marks_in_pieces(&pieces, &db.marks_before_kept(&marks)?);
            for (mark, _) in placed.iter().filter(|(mark, its)| *its == piece && on.contains(&mark.id)) {
                // One before the piece (a chapter trimmed off it) stays before it.
                db.conn.execute(
                    "UPDATE marks SET vod_id = ?2, at = at - ?3, end_at = end_at - ?3 WHERE id = ?1",
                    params![mark.id, to, shift.0],
                )?;
            }
            db.conn.execute(
                "UPDATE items SET vod_id = ?2, start = 0, end = ?3, origin = ?4 WHERE id = ?1",
                params![piece, to, (end - shift).0, origin.0],
            )?;
            Ok(())
        })?;
        Ok(true)
    }

    /// Whether VOD `vod_id`'s files, transcript and chat are gone
    /// (`set_gone`): its pieces are holes.
    pub fn is_gone(&self, vod_id: i64) -> Result<bool> {
        Ok(self
            .conn
            .query_row("SELECT gone FROM vods WHERE id = ?1", [vod_id], |r| r.get(0))
            .optional()?
            .unwrap_or(false))
    }

    /// Notes that VOD `vod_id`'s files, transcript and chat are gone while
    /// pieces of it stay: holes, till nothing uses it and it goes too. Its
    /// row still knows the video it had, to delete it by (`VideoLeft`).
    pub fn set_gone(&self, vod_id: i64) -> Result<()> {
        self.conn.execute(
            "UPDATE vods SET gone = 1, video_left = coalesce(video_ext, video_left), video_ext = NULL, media_path = NULL
             WHERE id = ?1",
            [vod_id],
        )?;
        // Its cast and activity go with its transcript.
        self.conn.execute("DELETE FROM vod_annotations WHERE vod_id = ?1", [vod_id])?;
        Ok(())
    }

    /// VOD `vod_id`, gone, is added back while clips still use it: a VOD
    /// like any other again, its pieces no longer holes (its footage is
    /// downloaded again as needed), with nothing left of what it had, as one
    /// nothing used is added anew, its chat and what's known of its
    /// published annotations to get again (`back_from_gone`); `add_vod`
    /// tells it's new. Its erasure may not have finished: what
    /// it left of the transcript, chat and stretches goes now (its files are
    /// the app's to delete: vods.rs `add_with`).
    pub fn clear_gone(&self, vod_id: i64) -> Result<()> {
        self.atomically(|db| {
            db.clear_chat(vod_id)?;
            db.clear_segments(vod_id)?;
            db.clear_stretches(vod_id)?;
            // Its audio, a work file, is deleted with the rest of its files.
            db.set_audio_path(vod_id, None)?;
            db.back_from_gone(vod_id)
        })
    }

    /// VOD `vod_id`, gone, not gone any more, keeping what it has: what its
    /// row still says of what its erasure took is forgotten. Its chat, if
    /// it has none, is to be fetched again (`chat_pending`), and what was
    /// known of its published annotations, if none were brought in since
    /// (`set_gone` deleted what an import brought), is to be asked again.
    /// An ask for its whole video is from before it went gone (nothing asks
    /// one of a gone VOD, and 0.7.3 asks none), so it's not carried on.
    fn back_from_gone(&self, vod_id: i64) -> Result<()> {
        self.conn.execute(
            "UPDATE vods SET chat = NULL, chat_error = NULL, chat_resume = NULL, chat_slices = NULL
             WHERE id = ?1 AND NOT EXISTS (SELECT 1 FROM chat WHERE vod_id = ?1)",
            [vod_id],
        )?;
        self.conn.execute(
            "UPDATE vods SET annotations = NULL, annotations_version = NULL, annotations_imported = NULL
             WHERE id = ?1 AND NOT EXISTS (SELECT 1 FROM vod_annotations WHERE vod_id = ?1)",
            [vod_id],
        )?;
        self.conn.execute("UPDATE vods SET gone = 0, video_height = NULL WHERE id = ?1", [vod_id])?;
        Ok(())
    }

    /// The VODs in the library's list and gone at once, as 0.7.3 left one
    /// it added back after it was removed with its video while clips used
    /// it (its `add_vod` listed it again, leaving it gone, its pieces
    /// holes): each a VOD like any other again (`back_from_gone`). Its files
    /// went when it went gone, and what it has was given it since, as
    /// listed (a transcript, a kept video), so it's kept. A VOD added back
    /// now is never both (`add_vod` runs `clear_gone` as it lists it), and
    /// one out of the list stays gone, for its erasure. The VODs it changed.
    pub fn clear_listed_gone(&self) -> Result<Vec<i64>> {
        self.atomically(|db| {
            let mut stmt = db.conn.prepare(
                "SELECT id FROM vods WHERE gone = 1
                 AND EXISTS (SELECT 1 FROM clips WHERE clips.whole_of = vods.id) ORDER BY id",
            )?;
            let ids: Vec<i64> = stmt.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
            for &id in &ids {
                db.back_from_gone(id)?;
            }
            Ok(ids)
        })
    }

    /// Moves VOD `vod_id`, gone but not yet erased (its work still
    /// stopping), out of the way of the same VOD added again: under an id
    /// of its own, `add_vod` doesn't find it and adds the VOD anew, and its
    /// row stays to name its files till they're erased (`unused_sources`).
    pub fn set_aside(&self, vod_id: i64) -> Result<()> {
        self.conn.execute("UPDATE vods SET platform_id = platform_id || '#' || id WHERE id = ?1", [vod_id])?;
        Ok(())
    }
}

#[cfg(test)]
mod kept;

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::edits::tests::info;
    use crate::transcript::Segment;

    #[test]
    fn a_vod_set_aside_is_added_anew_and_left_to_erase() {
        let db = Db::open(Path::new(":memory:")).unwrap();
        let old = db.add_vod(&info("x")).unwrap().0.id;
        db.remove_entry(old).unwrap();
        db.set_gone(old).unwrap();
        db.set_aside(old).unwrap();
        let (new, created) = db.add_vod(&info("x")).unwrap();
        assert!(created && new.id != old, "added anew");
        // Still there to name its files, and the next start erases it.
        assert!(db.vod(old).unwrap().is_some(), "its row deleted by the add");
        assert_eq!(db.unused_sources().unwrap(), vec![old]);
    }

    /// A VOD removed whose kept video isn't deleted yet keeps its row as it's
    /// added again, which says the video is the app's to delete; the VOD is
    /// added anew (db.rs `add_vod`: "Set aside while its video isn't known to
    /// be deleted").
    #[test]
    fn a_vod_added_again_before_its_video_is_deleted_leaves_the_row_that_names_it() {
        let db = Db::open(Path::new(":memory:")).unwrap();
        let old = db.add_vod(&info("x")).unwrap().0.id;
        let video = db.files().source_video(old, "mp4");
        db.set_media_path(old, Some(&video.to_string_lossy())).unwrap();
        db.remove_entry(old).unwrap();
        db.set_gone(old).unwrap();
        let (new, created) = db.add_vod(&info("x")).unwrap();
        assert!(created && new.id != old && !new.media, "added anew");
        assert_eq!(db.video_left(old).unwrap(), Some(crate::db::VideoLeft::Deleting("mp4".into())));
        assert_eq!(db.unused_sources().unwrap(), [old], "erased at the next start");
    }

    /// VOD `vod_id`'s published annotations, imported in version "v1",
    /// its chat fetched.
    fn imported_with_chat(db: &Db, vod_id: i64) {
        db.set_annotations_imported(vod_id, Some("\"v1\"")).unwrap();
        db.set_chat_status(vod_id, crate::db::ChatStatus::Done, None).unwrap();
    }

    /// A VOD removed with its video while an edit uses it, then added back,
    /// is new to the library, as one nothing used is added anew (`clear_gone`:
    /// "a VOD like any other again", "with nothing left of what it had"):
    /// its chat is to be fetched again (`chat_pending`), and its published
    /// annotations, brought in before, are to be asked about and offered again.
    #[test]
    fn a_vod_added_back_after_it_went_gone_is_new_its_chat_and_annotations_to_get_again() {
        let db = Db::open(Path::new(":memory:")).unwrap();
        let vod = db.add_vod(&info("y")).unwrap().0.id;
        imported_with_chat(&db, vod);
        let edit = db.add_edit("e").unwrap().id;
        db.add_piece(edit, vod, (1.0, 2.0), "b", None).unwrap();
        assert!(!db.remove_entry(vod).unwrap());
        db.set_gone(vod).unwrap();
        let (back, new) = db.add_vod(&info("y")).unwrap();
        assert_eq!((back.id, new, back.listed), (vod, true, true), "added back, it's new to the library");
        assert_eq!(back.chat, crate::db::ChatStatus::Pending);
        assert_eq!(db.chat_pending().unwrap(), [vod]);
        let offer = db.annotations_offer(vod).unwrap();
        assert_eq!(offer.available, crate::db::Availability::Unknown, "what was known of its annotations kept");
        assert!(!offer.up_to_date, "its annotations taken as brought in still");
    }

    /// A VOD 0.7.3 added back after it was removed with its video while an
    /// edit used it is listed and still gone (0.7.3's `add_vod` listed it
    /// again, leaving it gone): each start makes such a VOD one like any
    /// other again (`clear_listed_gone`), keeping what it was given since
    /// (here a transcript), its chat to be fetched again. A VOD removed with
    /// its video and not added back stays gone, to be erased.
    #[test]
    fn a_vod_listed_and_gone_is_a_vod_like_any_other_again_keeping_what_it_has_since() {
        let mut db = Db::open(Path::new(":memory:")).unwrap();
        let [vod, out] = ["y", "z"].map(|id| db.add_vod(&info(id)).unwrap().0.id);
        let edit = db.add_edit("e").unwrap().id;
        for id in [vod, out] {
            imported_with_chat(&db, id);
            db.add_piece(edit, id, (1.0, 2.0), "b", None).unwrap();
            assert!(!db.remove_entry(id).unwrap());
            db.set_gone(id).unwrap();
        }
        // As 0.7.3's add_vod did: listed again, gone left as it was; then
        // transcribed anew.
        db.atomically(|db| db.add_vod_clip(vod, "y").map(|_| ())).unwrap();
        let word = Word { text: " hi".into(), start: 1.0, end: 1.5 };
        db.insert_segments(vod, &[Segment { start: 1.0, end: 1.5, text: " hi".into(), words: vec![word] }]).unwrap();
        assert!(db.vod(vod).unwrap().unwrap().listed && db.is_gone(vod).unwrap());

        assert_eq!(db.clear_listed_gone().unwrap(), [vod]);
        assert!(!db.is_gone(vod).unwrap(), "listed, still gone: the edit's piece of it a hole");
        assert_eq!(db.lines(vod).unwrap().len(), 1, "its transcript from since lost");
        assert_eq!(db.chat_pending().unwrap(), [vod]);
        assert!(!db.annotations_offer(vod).unwrap().up_to_date);
        assert!(db.is_gone(out).unwrap(), "a VOD out of the list made not gone");
        assert!(db.clear_listed_gone().unwrap().is_empty());
    }
}
