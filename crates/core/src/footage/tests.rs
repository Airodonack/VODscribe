//! The specs of `footage.rs`: where a stretch of a VOD plays from (its own
//! file, a clip's, a section downloaded for edits, the section still
//! downloading), the sections' extent and names, and their tidying.
//! Tidying by age reads the files' own dates against the system clock, so
//! a file's last use is set back (`used_at`) rather than waited for.

use super::*;
use crate::db::ClipStatus;
use crate::edits::tests::info;
use crate::testkit::{Ffmpeg, Media};

/// Footage is the VOD's own file first, then a section downloaded for clips
/// and edits, never a part file, then the file of a clip covering the stretch
/// (footage.rs's module doc: "First the VOD's own file, where it plays from
/// one here (a file on this computer, or its video downloaded); then a section
/// downloaded for clips and edits …; then the file of any clip on its clip bar
/// whose first piece covers the stretch: last, as it's encoded already").
#[test]
fn footage_is_the_vods_file_a_section_or_a_clips() {
    let dir = crate::TempDir::new("footage");
    let db = Db::open(&dir.join("library.sqlite")).unwrap();
    let vod = db.add_vod(&info("x")).unwrap().0.id;
    assert_eq!(find(&db, &dir, vod, 10.0, 20.0).unwrap(), None, "nothing yet");

    // A clip's file: 8 s to 30 s.
    let clip = db.add_clip(vod, 8.0, 30.0, "c", true).unwrap().id;
    let file = made(&db, clip);
    let clips = Source { path: file, offset: 8.0, section: None };
    assert_eq!(find(&db, &dir, vod, 20.0, 30.0).unwrap(), Some(clips.clone()));

    // A section downloaded: 5 s to 50 s.
    let section = dir.join(format!("{}.mkv", section_stem(vod, 5.0, 50.0)));
    fs::write(&section, b"x").unwrap();
    fs::write(dir.join(format!("{}.part.mkv", section_stem(vod, 0.0, 600.0))), b"x").unwrap();
    let fetched = Source { path: section, offset: 5.0, section: Some(section_stem(vod, 5.0, 50.0)) };
    assert_eq!(find(&db, &dir, vod, 20.0, 30.0).unwrap(), Some(fetched), "encoded again from the clip's file");
    assert_eq!(find(&db, &dir, vod, 40.0, 60.0).unwrap(), None, "past its end (and not a part file)");
    assert_eq!(find(&db, &dir, vod, 10.0, 20.0).unwrap(), Some(clips), "maybe before the section's first keyframe");

    // The VOD's own file, before both.
    let own = db.files().source_video(vod, "mp4");
    fs::create_dir_all(own.parent().unwrap()).unwrap();
    fs::write(&own, b"x").unwrap();
    db.set_media_path(vod, Some(&own.to_string_lossy())).unwrap();
    assert_eq!(find(&db, &dir, vod, 20.0, 30.0).unwrap(), Some(Source { path: own, offset: 0.0, section: None }));
}

/// Of several clips' files that have a stretch, the one of the highest
/// quality is its footage, wherever it is on the clip bar; one made before
/// that was recorded is the last (footage.rs `Here`: "those of the higher
/// quality first"). An edit plays and renders a stretch from the one reaching
/// furthest (`cover`), and that same one of those reaching as far; or from
/// the section, if it reaches as far, as one does at the VOD's end.
#[test]
fn of_clips_files_the_one_of_the_highest_quality_is_footage() {
    use crate::settings::{ClipEncoding, ClipQuality};
    let dir = crate::TempDir::new("footage-quality");
    let db = Db::open(&dir.join("library.sqlite")).unwrap();
    let vod = db.add_vod(&info("x")).unwrap().0.id;
    let of = |quality: Option<ClipQuality>| {
        let clip = db.add_clip(vod, 10.0, 60.0, "c", true).unwrap().id;
        let path = made(&db, clip);
        db.set_made_as(clip, quality.map(|quality| ClipEncoding { quality, ..Default::default() })).unwrap();
        Source { path, offset: 10.0, section: None }
    };
    let found = || find(&db, &dir, vod, 20.0, 30.0).unwrap();
    let played = || cover(&db, &dir, vod, 20.0, 60.0, None).unwrap();
    let unknown = of(None);
    assert_eq!((found(), played()), (Some(unknown.clone()), vec![(20.0, 60.0, unknown)]));
    for quality in [ClipQuality::Proxy, ClipQuality::High] {
        let best = of(Some(quality));
        assert_eq!((found(), played()), (Some(best.clone()), vec![(20.0, 60.0, best)]), "{quality:?}");
    }
    let high = found();
    of(Some(ClipQuality::Standard));
    assert_eq!(found(), high, "the one made last");
    let section = dir.join(format!("{}.mkv", section_stem(vod, 0.0, 60.0)));
    fs::write(&section, b"x").unwrap();
    assert_eq!(played().into_iter().map(|(_, _, source)| source.path).collect::<Vec<_>>(), [section]);
}

/// Clip `clip`'s file, made of it as it is now.
fn made(db: &Db, clip: i64) -> PathBuf {
    let file = db.files().clip_file(clip, "mp4");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, b"x").unwrap();
    db.set_edit_render(clip, ClipStatus::Ready, Some(&file.to_string_lossy()), None, None).unwrap();
    file
}

/// A clip that begins with another VOD's piece is no footage of the VOD whose
/// clip bar it's on, neither to play nor to render (footage.rs
/// `clips_beginning_with`: "a clip can begin with another VOD's piece").
#[test]
fn a_clip_beginning_with_another_vod_is_no_footage_of_its_bars_vod() {
    let dir = crate::TempDir::new("footage-other");
    let db = Db::open(&dir.join("library.sqlite")).unwrap();
    let vod = db.add_vod(&info("x")).unwrap().0.id;
    let other = db.add_vod(&info("y")).unwrap().0.id;
    let clip = db.add_clip(vod, 10.0, 20.0, "c", true).unwrap().id;
    db.add_piece(clip, other, (100.0, 130.0), "other", Some(0)).unwrap();
    made(&db, clip);
    assert_eq!(find(&db, &dir, vod, 110.0, 120.0).unwrap(), None);
    assert_eq!(cover(&db, &dir, vod, 0.0, 600.0, None).unwrap(), [], "what the player plays of it");
    let edit = db.add_edit("e").unwrap().id;
    db.add_piece(edit, vod, (110.0, 120.0), "a", None).unwrap();
    let render = |vod, a, b| cover(&db, &dir, vod, a, b, None).unwrap();
    let pieces = crate::edits::render_pieces(&db.edit_pieces(edit).unwrap(), render).map_err(|e| e.to_string());
    assert!(pieces.as_ref().is_err_and(|e| e.contains("isn't here yet")), "rendered from it: {pieces:?}");

    // One beginning with its own VOD's piece is footage of that piece, and
    // of nothing after it in the file.
    let own = db.add_clip(vod, 200.0, 210.0, "d", true).unwrap().id;
    db.add_piece(own, vod, (300.0, 310.0), "later", None).unwrap();
    let file = made(&db, own);
    let source = Source { path: file, offset: 200.0, section: None };
    assert_eq!(cover(&db, &dir, vod, 0.0, 600.0, None).unwrap(), [(200.0, 210.0, source)]);
}

/// A clip deleted and held for an undo is no footage: its stretch clipped
/// again is downloaded again, as one whose file is damaged has to be; back on
/// its bar, it is (footage.rs `clips_beginning_with`; db.rs `hold_clip`). The
/// library read beside it doesn't know which are held, and still answers.
#[test]
fn a_clip_held_for_an_undo_is_no_footage() {
    let dir = crate::TempDir::new("footage-held");
    let db = Db::open(&dir.join("library.sqlite")).unwrap();
    let vod = db.add_vod(&info("x")).unwrap().0.id;
    let clip = db.add_clip(vod, 10.0, 20.0, "c", true).unwrap().id;
    let source = Source { path: made(&db, clip), offset: 10.0, section: None };
    assert_eq!(find(&db, &dir, vod, 10.0, 20.0).unwrap().as_ref(), Some(&source));
    db.hold_clip(clip).unwrap();
    assert_eq!(find(&db, &dir, vod, 10.0, 20.0).unwrap(), None);
    let reader = Db::open_reader(&crate::Paths::new(&*dir)).unwrap();
    assert!(find(&reader, &dir, vod, 10.0, 20.0).is_ok(), "the reader fails");
    db.show_clip(clip).unwrap();
    assert_eq!(find(&db, &dir, vod, 10.0, 20.0).unwrap(), Some(source));
}

/// A kept stretch plays from its own file alone: a section named for it is
/// of the first seconds of the VOD its link leads to (footage.rs `is_kept`).
#[test]
fn a_section_is_no_footage_of_a_kept_stretch() {
    let dir = crate::TempDir::new("footage-kept");
    let db = Db::open(&dir.join("library.sqlite")).unwrap();
    let vod = db.add_vod(&info("x")).unwrap().0.id;
    let kept = db.add_realized(vod, 100.0, 110.0).unwrap();
    fs::write(dir.join(format!("{}.mkv", section_stem(kept, 0.0, 10.0))), b"x").unwrap();
    assert_eq!(find(&db, &dir, kept, 0.0, 10.0).unwrap(), None);
    assert_eq!(cover(&db, &dir, kept, 0.0, 10.0, None).unwrap(), [], "what the player plays of it");
    let own = db.files().source_video(kept, "mp4");
    fs::create_dir_all(own.parent().unwrap()).unwrap();
    fs::write(&own, b"x").unwrap();
    db.set_media_path(kept, Some(&own.to_string_lossy())).unwrap();
    assert_eq!(find(&db, &dir, kept, 0.0, 10.0).unwrap(), Some(Source { path: own, offset: 0.0, section: None }));
}

/// A first piece too short to play isn't in its clip's file, so the file is
/// no footage of it (edits.rs `spans`: "or nothing if it's a sliver").
#[test]
fn a_clip_beginning_with_a_sliver_is_no_footage_of_it() {
    let dir = crate::TempDir::new("footage-sliver");
    let db = Db::open(&dir.join("library.sqlite")).unwrap();
    let vod = db.add_vod(&info("x")).unwrap().0.id;
    let clip = db.add_clip(vod, 10.0, 20.0, "c", true).unwrap().id;
    db.add_piece(clip, vod, (300.0, 300.03), "sliver", Some(0)).unwrap();
    made(&db, clip);
    assert_eq!(cover(&db, &dir, vod, 0.0, 600.0, None).unwrap(), []);
}

/// A stretch plays from the file reaching furthest at each point, and
/// what none holds is left out (footage.rs `cover`: "the one reaching
/// furthest at each point ... What none of them holds is left out: there
/// the player waits").
#[test]
fn a_long_stretch_plays_from_each_section_with_waits_between() {
    let dir = crate::TempDir::new("cover");
    let db = Db::open(Path::new(":memory:")).unwrap();
    let vod = db.add_vod(&info("x")).unwrap().0.id;
    let file = |from: f64, to: f64| {
        let path = dir.join(format!("{}.mkv", section_stem(vod, from, to)));
        fs::write(&path, b"x").unwrap();
        path
    };
    // Sections 0-100 and 80-200 (its picture from 90), then 300-400 (from 310).
    let (a, b, c) = (file(0.0, 100.0), file(80.0, 200.0), file(300.0, 400.0));
    let growing = Growing { vod_id: vod, from: 380.0, to: 500.0, path: "/w/g.part".into(), whole: 451.0 };
    let got: Vec<(f64, f64, PathBuf)> = cover(&db, &dir, vod, 0.0, 600.0, Some(&growing))
        .unwrap()
        .into_iter()
        .map(|(from, to, s)| (from, to, s.path))
        .collect();
    assert_eq!(
        got,
        [(0.0, 100.0, a), (100.0, 200.0, b), (310.0, 400.0, c), (400.0, 450.0, PathBuf::from("/w/g.part")),],
        "the furthest reaching at each point; 200-310 and from 450 wait"
    );
    assert_eq!(cover(&db, &dir, vod, 210.0, 300.0, None).unwrap(), [], "none of it here");
}

/// Asked for an edit's pieces one after another, each plays from where `cover`
/// says, and the files of its VOD are looked for once: one gone since the
/// first was asked is still there for the next (footage.rs `covering`:
/// "what's here of a VOD is looked for once, not for each of them").
#[test]
fn an_edits_pieces_are_covered_by_one_look_for_a_vods_files() {
    let dir = crate::TempDir::new("covering");
    let db = Db::open(&dir.join("library.sqlite")).unwrap();
    let [vod, own, none] = ["x", "y", "z"].map(|id| db.add_vod(&info(id)).unwrap().0.id);
    let clip = made(&db, db.add_clip(vod, 50.0, 90.0, "c", true).unwrap().id);
    let section = dir.join(format!("{}.mkv", section_stem(vod, 0.0, 60.0)));
    fs::write(&section, b"x").unwrap();
    let video = db.files().source_video(own, "mp4");
    fs::create_dir_all(video.parent().unwrap()).unwrap();
    fs::write(&video, b"x").unwrap();
    db.set_media_path(own, Some(&video.to_string_lossy())).unwrap();
    let growing = Growing { vod_id: vod, from: 80.0, to: 200.0, path: "/w/g.part".into(), whole: 151.0 };

    let asked = [(vod, 20.0, 140.0), (own, 0.0, 600.0), (vod, 55.0, 58.0), (none, 0.0, 10.0), (vod, 300.0, 310.0)];
    let one_by_one = asked.map(|(vod, a, b)| cover(&db, &dir, vod, a, b, Some(&growing)).unwrap());
    assert_eq!(one_by_one[0].len(), 3, "the section's, the clip's and the one downloading");
    let covering = covering(&db, dir.to_path_buf(), Some(growing));
    assert_eq!(asked.map(|(vod, a, b)| covering(vod, a, b).unwrap()), one_by_one);

    [clip, section, video].iter().for_each(|file| fs::remove_file(file).unwrap());
    assert_eq!(asked.map(|(vod, a, b)| covering(vod, a, b).unwrap()), one_by_one, "looked for again");
}

/// A section still downloading holds a stretch once it's in, a second
/// behind what's whole (footage.rs's module doc: "One still downloading
/// (`Growing`) plays as far as it's in"; `Growing::find`).
#[test]
fn a_section_downloading_plays_as_far_as_it_is_in() {
    let g = Growing { vod_id: 3, from: 40.0, to: 120.0, path: "/w/s.part".into(), whole: 75.0 };
    let found = g.find(3, 50.0, 74.0).unwrap();
    assert_eq!((found.offset, found.section.as_deref()), (40.0, Some("3-40000-120000")));
    assert!(g.find(3, 50.0, 74.5).is_none(), "too near what's whole");
    assert!(g.find(3, 45.0, 60.0).is_none(), "maybe before its first keyframe");
    assert!(g.find(4, 50.0, 60.0).is_none(), "another VOD");
}

/// How far towards a stretch's end a section downloading is in
/// (footage.rs `Growing::reach`: "how far towards `end` it's in already").
#[test]
fn a_section_downloading_reaches_as_far_as_it_is_in() {
    let g = Growing { vod_id: 3, from: 40.0, to: 120.0, path: "/w/s.part".into(), whole: 75.0 };
    let (source, until) = g.reach(3, 50.0, 100.0).unwrap();
    assert_eq!((source.offset, until), (40.0, 74.0), "a second behind what's whole");
    assert_eq!(g.reach(3, 50.0, 60.0).unwrap().1, 60.0, "all of a span that's in");
    assert!(g.reach(3, 74.0, 100.0).is_none(), "none of it in yet");
    assert!(g.reach(3, 45.0, 60.0).is_none(), "maybe before its first keyframe");
}

/// A section starts and ends on a millisecond, as its file is cut
/// (footage.rs `section`: "To the millisecond, as its file is cut and
/// named"), so what's said of it while it downloads is what its name says
/// after.
#[test]
fn a_section_is_a_whole_number_of_milliseconds() {
    // Frames of a VOD at 30 and at 29.97 a second.
    for (start, end) in [(1001.0 / 30.0, 1202.0 / 30.0), (1234.0 * 1.001 / 30.0, 1301.0 * 1.001 / 30.0)] {
        let (from, to) = section(start, end, Some(3600.0));
        assert!((from - (start - MARGIN)).abs() <= 0.0005 && (to - (end + MARGIN)).abs() <= 0.0005);
        assert_eq!(section_of(Path::new(&section_stem(7, from, to))), Some((7, from, to)));
    }
    assert_eq!(section(10.0, 20.0, Some(40.0004)), (0.0, 40.0));
}

/// A section holds half a minute more either side, within the VOD, and is
/// named for the VOD and the stretch it holds (footage.rs's module doc: "a
/// little longer than asked, so a piece grown a little needs no new
/// download. Sections are named for the VOD and the stretch they hold";
/// `section`, `section_stem`).
#[test]
fn sections_reach_past_what_is_asked() {
    assert_eq!(section(10.0, 20.0, Some(600.0)), (0.0, 50.0));
    assert_eq!(section(100.0, 590.0, Some(600.0)), (70.0, 600.0));
    assert_eq!(section(100.0, 120.0, None), (70.0, 150.0));
    assert_eq!(section_stem(7, 70.0, 150.5), "7-70000-150500");
}

/// Tidying removes what's unused for longer than asked, then the least
/// recently used over the cap (footage.rs `tidy`: "Removes sections in `dir`
/// not used for `max_age` (`touch`), then the least recently used until
/// they take at most `max_bytes`").
#[test]
fn tidying_keeps_the_newest_within_the_cap() {
    let dir = crate::TempDir::new("footage-tidy");
    for (name, age) in [("7-0-1000", 100), ("7-0-2000", 20), ("7-0-3000", 0)] {
        let p = dir.join(format!("{name}.mkv"));
        fs::write(&p, [0u8; 100]).unwrap();
        let when = SystemTime::now() - Duration::from_secs(age * 86_400);
        used_at(&p, when);
    }
    tidy(&dir, Duration::from_secs(30 * 86_400), 150, |_| false);
    let left = ["7-0-1000", "7-0-2000", "7-0-3000"].map(|n| dir.join(format!("{n}.mkv")).exists());
    assert_eq!(left, [false, false, true], "too old, then over the cap");
}

/// Tidying takes a section out of use at once and leaves its deletion to the
/// caller: found no more, its file is there under the name given back, which
/// removing its VOD still deletes (footage.rs `tidy`: "Each is only renamed
/// ... returns them, for the caller to delete").
#[test]
fn tidying_takes_sections_out_of_use_for_the_caller_to_delete() {
    let dir = crate::TempDir::new("footage-tidy-aside");
    let name = section_stem(7, 0.0, 60.0);
    fs::write(dir.join(format!("{name}.mkv")), b"x").unwrap();
    let gone = tidy(&dir, Duration::ZERO, 0, |_| false);
    assert_eq!(gone, [dir.join(format!("{name}.part.gone"))]);
    assert!(gone[0].exists(), "deleted already");
    assert_eq!(sections(&dir, 7), []);
    remove(&dir, 7);
    assert!(!gone[0].exists());
}

/// Tidying never removes what an edit uses (footage.rs `tidy`: "never
/// those `kept` says to keep (footage an edit uses: its site may not have
/// the VOD any more)").
#[test]
fn tidying_keeps_what_edits_use_however_old() {
    let dir = crate::TempDir::new("footage-tidy-kept");
    for name in ["7-0-1000", "7-0-2000"] {
        let p = dir.join(format!("{name}.mkv"));
        fs::write(&p, [0u8; 100]).unwrap();
        let when = SystemTime::now() - Duration::from_secs(100 * 86_400);
        used_at(&p, when);
    }
    tidy(&dir, Duration::from_secs(30 * 86_400), 50, |p| p.ends_with("7-0-1000.mkv"));
    assert!(dir.join("7-0-1000.mkv").exists(), "an edit uses it");
    assert!(!dir.join("7-0-2000.mkv").exists());
}

/// Tidying never removes a file that isn't a section, even when it removes
/// all at once (footage.rs `tidy`: "nor a file that isn't a section
/// (`kept_section`), which the app didn't put there"; `is_section`: "A version
/// reads as a few milliseconds (`3-0-2.mkv`), and a date as that
/// (`2024-10-15.mp4`) or as seconds (`24-12-2024.mp4`)"). Nor does removing
/// the VOD such a name reads as (`remove`), and none of them is played as its
/// footage (`sections`).
#[test]
fn tidying_leaves_files_that_are_not_sections() {
    let dir = crate::TempDir::new("footage-tidy-others");
    let others = [
        "wedding.mkv",
        "3-0-2.mkv",
        "2024-10-15.mp4",
        "24-12-2024.mp4",
        "24-12-2024.mkv",
        "24-12-2024.pdf",
        "24-12-2024.tax.pdf",
        "1-2-2024.jpg",
        "555-123-4567.txt",
        "007-0-60000.mkv",
        "7-0-60000 copy.mkv",
        "7-0-60000.mp4",
        "7-0-60000.old.mkv",
        "notes.txt",
    ];
    for name in others.into_iter().chain(["7-0-60000.mkv"]) {
        fs::write(dir.join(name), [0u8; 100]).unwrap();
        used_at(&dir.join(name), SystemTime::now() - Duration::from_secs(100 * 86_400));
    }
    assert_eq!(sections(&dir, 7), [(dir.join("7-0-60000.mkv"), 0.0, 60.0)]);
    for id in [1, 3, 7, 24, 555, 2024] {
        assert!(id == 7 || sections(&dir, id).is_empty(), "played as VOD {id}'s footage");
    }
    tidy(&dir, Duration::ZERO, 0, |_| false);
    for id in [1, 3, 7, 24, 555, 2024] {
        remove(&dir, id);
    }
    let gone: Vec<_> = others.iter().filter(|n| !dir.join(n).exists()).collect();
    assert!(gone.is_empty(), "deleted: {gone:?}");
    assert!(!dir.join("7-0-60000.mkv").exists(), "a section stayed");
}

/// Found (a clip cut, a frame shown) or covering an edit's piece (an
/// edit planned, played, its thumbnails shown), a section is marked used
/// for tidying, and its modification time stays: what's made of the file
/// (its storyboard) is made of it as it was changed last, and made again
/// if it changes, so a look at it mustn't count as a change.
#[test]
fn finding_a_section_marks_it_used_and_leaves_it_unchanged() {
    let dir = crate::TempDir::new("footage-find-touch");
    let db = Db::open(&dir.join("library.db")).unwrap();
    let (vod, _) = db.add_vod(&crate::edits::tests::info("a")).unwrap();
    let path = dir.join(format!("{}.mkv", section_stem(vod.id, 0.0, 100.0)));
    fs::write(&path, [0u8; 10]).unwrap();
    let old = SystemTime::now() - Duration::from_secs(40 * 86_400);
    fs::File::options().append(true).open(&path).unwrap().set_modified(old).unwrap();
    let changed = fs::metadata(&path).unwrap().modified().unwrap();
    for look in ["found", "covering"] {
        used_at(&path, old);
        match look {
            "found" => assert!(find(&db, &dir, vod.id, 10.0, 20.0).unwrap().is_some()),
            _ => assert_eq!(cover(&db, &dir, vod.id, 10.0, 20.0, None).unwrap().len(), 1),
        }
        let meta = fs::metadata(&path).unwrap();
        let used = meta.accessed().unwrap();
        assert!(SystemTime::now().duration_since(used).unwrap() < Duration::from_secs(60), "{look}: dated now");
        assert_eq!(meta.modified().unwrap(), changed, "{look}: its modification time changed");
    }
    tidy(&dir, Duration::from_secs(30 * 86_400), u64::MAX, |_| false);
    assert!(path.exists(), "used now, it's kept");
}

/// Removing a VOD deletes its sections, downloaded or not, and no other
/// VOD's or file (footage.rs `remove`: "Deletes VOD `vod_id`'s sections in
/// `dir` (it's removed), downloaded or not"; `section_of`).
#[test]
fn removing_a_vod_removes_its_sections_only() {
    let dir = crate::TempDir::new("footage-remove");
    for name in ["7-0-1000.mkv", "7-0-2000.part.mkv", "70-0-1000.mkv", "8-0-1000.mkv", "notes.txt"] {
        fs::write(dir.join(name), b"x").unwrap();
    }
    remove(&dir, 7);
    let left: Vec<bool> = ["7-0-1000.mkv", "7-0-2000.part.mkv", "70-0-1000.mkv", "8-0-1000.mkv", "notes.txt"]
        .iter()
        .map(|n| dir.join(n).exists())
        .collect();
    assert_eq!(left, [false, false, true, true, true]);
    assert_eq!(section_of(Path::new("12-1500-90250.mkv")), Some((12, 1.5, 90.25)));
    assert_eq!(section_of(Path::new("notes.txt")), None);
}

/// A VOD with a file of its own plays all of any stretch from it, at its
/// own times (footage.rs `Here::Own`: "Its own file: a file's, or its kept
/// video. It has all of it"; `cover`: "the VOD's own file, a clip's, a
/// section").
#[test]
fn a_vods_own_file_covers_all_of_any_stretch() {
    let dir = crate::TempDir::new("footage-cover-own");
    let db = Db::open(&dir.join("library.sqlite")).unwrap();
    let vod = db.add_vod(&info("x")).unwrap().0.id;
    // A section too, which the VOD's own file comes before.
    fs::write(dir.join(format!("{}.mkv", section_stem(vod, 0.0, 100.0))), b"x").unwrap();
    let own = db.files().source_video(vod, "mp4");
    fs::create_dir_all(own.parent().unwrap()).unwrap();
    fs::write(&own, b"x").unwrap();
    db.set_media_path(vod, Some(&own.to_string_lossy())).unwrap();
    let got = cover(&db, &dir, vod, 250.0, 900.0, None).unwrap();
    assert_eq!(got, [(250.0, 900.0, Source { path: own, offset: 0.0, section: None })]);
}

/// A section still downloading is used for its own VOD only, beside what's
/// here (footage.rs `cover`: "or `growing`, the section downloading, as far
/// as it's in").
#[test]
fn a_section_downloading_covers_only_its_own_vod() {
    let dir = crate::TempDir::new("footage-cover-growing");
    let db = Db::open(&dir.join("library.sqlite")).unwrap();
    let vod = db.add_vod(&info("x")).unwrap().0.id;
    let other = db.add_vod(&info("y")).unwrap().0.id;
    let growing = Growing { vod_id: vod, from: 0.0, to: 120.0, path: "/w/g.part".into(), whole: 61.0 };
    let paths = |id: i64| -> Vec<(f64, f64, PathBuf)> {
        cover(&db, &dir, id, 0.0, 100.0, Some(&growing)).unwrap().into_iter().map(|(a, b, s)| (a, b, s.path)).collect()
    };
    assert_eq!(paths(vod), [(0.0, 60.0, PathBuf::from("/w/g.part"))], "a second behind what's whole");
    assert_eq!(paths(other), [], "another VOD's download");
}

/// Tidying leaves a file still being moved into place, however old, even
/// when it removes all at once (footage.rs `tidy`: "Not a part file: one
/// being moved into place"; "or 0 to remove all at once").
#[test]
fn tidying_leaves_a_section_being_moved_into_place() {
    let dir = crate::TempDir::new("footage-tidy-part");
    let long_ago = SystemTime::now() - Duration::from_secs(100 * 86_400);
    for name in ["7-0-60000.part.mkv", "7-0-60000.mkv"] {
        fs::write(dir.join(name), [0u8; 100]).unwrap();
        used_at(&dir.join(name), long_ago);
    }
    tidy(&dir, Duration::ZERO, 0, |_| false);
    assert!(dir.join("7-0-60000.part.mkv").exists(), "the section being moved into place went");
    assert!(!dir.join("7-0-60000.mkv").exists(), "all at once, but the one being moved");
}

/// A stretch is matched to footage's ends within a millisecond: one
/// starting a little before a section's picture does, or ending a little
/// past its end, is still in it (footage.rs `EPSILON`: "Leeway in matching
/// a stretch to footage's ends: a millisecond").
#[test]
fn a_stretch_is_matched_to_footages_ends_within_a_millisecond() {
    let dir = crate::TempDir::new("footage-epsilon");
    let db = Db::open(&dir.join("library.sqlite")).unwrap();
    let vod = db.add_vod(&info("x")).unwrap().0.id;
    // From 5 s to 50 s: its picture from 15 s (`KEYFRAME_GAP`).
    fs::write(dir.join(format!("{}.mkv", section_stem(vod, 5.0, 50.0))), b"x").unwrap();
    assert!(find(&db, &dir, vod, 14.9995, 50.0005).unwrap().is_some(), "within a millisecond of its ends");
    assert!(find(&db, &dir, vod, 14.99, 50.0).unwrap().is_none(), "a hundredth before its picture");
    assert!(find(&db, &dir, vod, 15.0, 50.01).unwrap().is_none(), "a hundredth past its end");
}

/// A section just begun downloading, none of it in a second behind what's
/// whole, covers nothing yet (footage.rs's module doc: "One still
/// downloading (`Growing`) plays as far as it's in"; `cover`: "What none of
/// them holds is left out").
#[test]
fn a_section_just_begun_downloading_covers_nothing_yet() {
    let dir = crate::TempDir::new("footage-cover-begun");
    let db = Db::open(&dir.join("library.sqlite")).unwrap();
    let vod = db.add_vod(&info("x")).unwrap().0.id;
    let growing = Growing { vod_id: vod, from: 0.0, to: 120.0, path: "/w/g.part".into(), whole: 0.5 };
    assert_eq!(cover(&db, &dir, vod, 0.0, 100.0, Some(&growing)).unwrap(), []);
}

/// Tidying removes what's unused for longer than asked however little
/// room it takes, and keeps the rest (footage.rs `tidy`: "Removes sections in
/// `dir` not used for `max_age`").
#[test]
fn tidying_removes_what_is_unused_too_long_however_little_it_takes() {
    let dir = crate::TempDir::new("footage-tidy-age");
    for (name, days) in [("7-0-1000", 31), ("7-0-2000", 29)] {
        let p = dir.join(format!("{name}.mkv"));
        fs::write(&p, [0u8; 10]).unwrap();
        used_at(&p, SystemTime::now() - Duration::from_secs(days * 86_400));
    }
    tidy(&dir, Duration::from_secs(30 * 86_400), u64::MAX, |_| false);
    assert!(!dir.join("7-0-1000.mkv").exists(), "unused for longer than asked, it stayed");
    assert!(dir.join("7-0-2000.mkv").exists());
}

/// Files that take exactly the cap are all kept (footage.rs `tidy`: "until
/// they take at most `max_bytes`").
#[test]
fn tidying_keeps_files_that_take_exactly_the_cap() {
    let dir = crate::TempDir::new("footage-tidy-cap");
    let sections = ["7-0-1000.mkv", "7-0-2000.mkv"];
    for name in sections {
        fs::write(dir.join(name), [0u8; 100]).unwrap();
    }
    tidy(&dir, Duration::from_secs(86_400), 200, |_| false);
    assert!(sections.iter().all(|name| dir.join(name).exists()), "200 bytes is at most 200");
}

/// The sections of VOD 7 in `dir`, in order: each one's stretch, and where
/// in the video it was copied from its own 0 is.
fn kept(dir: &Path) -> Vec<(f64, f64, f64)> {
    let mut kept: Vec<_> = sections(dir, 7)
        .into_iter()
        .map(|(path, from, to)| (from, to, Media::read(&path).unwrap().cut_from.unwrap().1))
        .collect();
    kept.sort_by(|a, b| a.0.total_cmp(&b.0));
    kept
}

/// Stretches kept of a video being deleted are found as sections, each with
/// what one downloaded has around it, and its 0 where its name says; close
/// ones share one, and one there already isn't copied again (footage.rs
/// `keep`: "each is copied as it is into a section in `dir`, as one
/// downloaded has it, unless one there holds it already. Those whose
/// sections would meet share one").
#[test]
fn stretches_kept_of_a_video_are_sections_of_it() {
    let dir = crate::TempDir::new("footage-keep");
    let ffmpeg = Ffmpeg::at(dir.join("bin/ffmpeg"));
    let (video, footage) = (dir.join("7.mp4"), dir.join("footage"));
    Media::video(3600.0).write(&video);
    let keep = |stretches: &[(f64, f64)]| keep(ffmpeg.path(), &video, &footage, 7, stretches, Some(3600.0)).unwrap();
    keep(&[(3000.0, f64::INFINITY), (70.0, 110.0), (12.0, 20.0), (105.0, 160.0)]);
    assert_eq!(kept(&footage), [(0.0, 190.0, 0.0), (2970.0, 3600.0, 2970.0)]);
    let ran = ffmpeg.runs().len();
    keep(&[(100.0, 110.0), (3500.0, 3600.0)]);
    assert_eq!(ffmpeg.runs().len(), ran, "copied again though they're here");
    keep(&[(1000.0, 1010.0)]);
    assert_eq!(kept(&footage).len(), 3);
    keep(&[]);
    assert_eq!(kept(&footage).len(), 3);
}

/// A copy that fails partway (a full disk) is an error, and leaves neither a
/// section nor its part file (footage.rs `keep`: "an error (a full disk)
/// leaves those made before it").
#[test]
fn a_stretch_that_cant_be_copied_is_an_error_and_leaves_nothing() {
    let dir = crate::TempDir::new("footage-keep-fails");
    let ffmpeg = Ffmpeg::at(dir.join("bin/ffmpeg"));
    let (video, footage) = (dir.join("7.mp4"), dir.join("footage"));
    Media::video(3600.0).write(&video);
    ffmpeg.fails_at(0.5, "No space left on device");
    let error = keep(ffmpeg.path(), &video, &footage, 7, &[(100.0, 110.0)], Some(3600.0)).unwrap_err();
    assert!(format!("{error:#}").contains("No space left on device"), "{error:#}");
    assert_eq!(fs::read_dir(&footage).unwrap().count(), 0, "it left a file");
}
