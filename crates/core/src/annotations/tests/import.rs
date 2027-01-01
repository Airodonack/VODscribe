//! Importing a VODscription, and asking the file host for one.

use super::*;

/// A library of its own, in memory.
fn library() -> Db {
    Db::open(std::path::Path::new(":memory:")).unwrap()
}

/// VOD `vod_id`'s marks as (kind, start, text, source), in time order.
fn marks_of(db: &Db, vod_id: i64) -> Vec<(String, f64, Option<String>, String)> {
    db.marks(vod_id).unwrap().into_iter().map(|m| (m.kind, m.start, m.text, m.detail.source)).collect()
}

/// db.rs `MIGRATE_V33` ("else an annotations file's `recorded_at` (`set_start_if_unknown`). A chat always
/// replaces the others; the others never replace anything"); `Source::recorded_at` ("an import keeps it as
/// the VOD's `started_at` when nothing better says").
#[test]
fn a_files_recorded_at_is_when_the_vod_started_only_if_nothing_better_says() {
    let db = library();
    let started = |id: i64| db.vod(id).unwrap().unwrap().info.started_at;
    // Nothing says: the file does.
    let (vod, _) = db.import_annotations(&file("twitch", "v123"), None).unwrap();
    assert_eq!(vod.info.started_at.as_deref(), Some("2026-10-01T18:00:00Z"));
    // The chat says better, and a file imported again doesn't undo it.
    db.set_chat_start(vod.id, 1790631004.6).unwrap();
    db.import_annotations(&file("twitch", "v123"), None).unwrap();
    assert_eq!(started(vod.id).as_deref(), Some("2026-09-28T21:30:05Z"));
    // The site said when it was added: that stays too, till a chat says.
    let mut info = crate::edits::tests::info("abc");
    info.started_at = Some("2026-10-01T17:59:30Z".into());
    let (site, _) = db.add_vod(&info).unwrap();
    db.import_annotations(&file("youtube", "abc"), None).unwrap();
    assert_eq!(started(site.id).as_deref(), Some("2026-10-01T17:59:30Z"));
    db.set_chat_start(site.id, 1790631005.0).unwrap();
    assert_eq!(started(site.id).as_deref(), Some("2026-09-28T21:30:05Z"));
    // A time that doesn't read as one is left out.
    let mut odd = file("youtube", "xyzxyzxyz12");
    odd.source.recorded_at = Some("yesterday".into());
    let (odd, _) = db.import_annotations(&odd, None).unwrap();
    assert_eq!(odd.info.started_at, None);
    // One with spaces around it reads as without, its day too.
    let mut spaced = file("youtube", "spacedspace");
    spaced.source.recorded_at = Some(" 2026-10-01T18:00:00Z ".into());
    let (spaced, _) = db.import_annotations(&spaced, None).unwrap();
    assert_eq!(spaced.info.started_at.as_deref(), Some("2026-10-01T18:00:00Z"));
    assert_eq!(spaced.info.published.as_deref(), Some("2026-10-01"));
}

/// A line corrected after it was timed comes in with the words its text has, at the times they were heard
/// (transcript.rs `words_of`), so its captions say what the transcript shows. One whose words are its
/// text's own parts keeps them, each with its time, where the language has no spaces too.
#[test]
fn a_corrected_line_comes_in_with_its_texts_words() {
    let db = library();
    let mut corrected = file("twitch", "v123");
    let [first, second] = &mut corrected.transcript.segments[..] else { panic!("two lines") };
    first.text = "Hello, Theo.".into();
    let word = |text: &str, start: f64| Word { text: text.into(), start, end: start + 0.5 };
    (second.text, second.words) = ("今日は。".into(), vec![word("今日", 10.0), word("は", 10.5)]);
    let (vod, _) = db.import_annotations(&corrected, None).unwrap();
    let lines = db.segments(vod.id).unwrap();
    let words = |i: usize| lines[i].words.iter().map(|w| (w.text.as_str(), w.start, w.end)).collect::<Vec<_>>();
    assert_eq!(words(0), [("Hello,", 1.0, 1.5), ("Theo.", 1.6, 3.0)]);
    assert_eq!(words(1), [("今日", 10.0, 10.5), ("は", 10.5, 11.0)]);
    assert_eq!(crate::transcript::cues(&lines)[0].text, "Hello, Theo.");
}

/// CHANGELOG.md, 0.7.0: "A VOD can come with annotations." ("They bring its transcript, chapters,
/// highlights, who's speaking, what the stream is doing, and its chat"); `annotations.rs`'s module doc
/// ("its transcript, all of it transcribed; its chapters and highlights as marks from the import …; its
/// cast and activity; and its chat, if given") and `import_annotations` ("adding the VOD if the library
/// doesn't have it (from a site …). Returns the VOD, and whether it's new to the library"). The VOD added has the
/// file's title and channel, and the day it was published from `recorded_at` ("YYYY-MM-DD, from an ISO
/// 8601 time").
#[test]
fn an_import_adds_the_vod_transcribed_with_its_marks_cast_and_chat() {
    let db = library();
    let chat = [message(2.0, "hi"), message(4.0, "KEKW")];
    let (vod, created) = db.import_annotations(&file("twitch", "v123"), Some(&chat)).unwrap();
    assert!(created);
    assert_eq!(vod.info.url, "https://www.twitch.tv/videos/123");
    assert_eq!(vod.info.duration, Some(60.0));
    assert_eq!(vod.info.published.as_deref(), Some("2026-10-01"));
    assert_eq!((vod.info.title.as_str(), vod.info.channel.as_deref()), ("A stream", Some("Marlowe")));
    assert_eq!(vod.transcribed, Transcribed::All);
    assert!(!vod.outdated, "an imported transcript isn't from an older model");
    assert_eq!(vod.chat, ChatStatus::Done);
    let lines = db.lines(vod.id).unwrap();
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0].speaker.as_deref(), Some("Marlowe"));
    assert_eq!(lines[1].speaker, None);
    assert_eq!(db.words_between(vod.id, 0.0, 60.0).unwrap().len(), 2);
    let marks = db.marks(vod.id).unwrap();
    let kinds: Vec<_> = marks.iter().map(|m| (m.kind.as_str(), m.start, m.text.as_deref())).collect();
    assert_eq!(
        kinds,
        [("chapter", 0.0, Some("Start")), ("highlight", 5.0, Some("Big laugh")), ("chapter", 20.0, Some("Middle"))]
    );
    let h = &marks[1].detail;
    assert_eq!(
        (h.end, h.category.as_deref(), h.note.as_deref()),
        (Some(9.0), Some("funny"), Some("everyone loses it"))
    );
    assert_eq!(h.cast, ["Marlowe", "Ada"], "names trimmed, blanks left out");
    assert!(marks[0].detail.cast.is_empty(), "a chapter has no cast");
    assert_eq!(marks[0].detail.icon.as_deref(), Some("🎮"), "an icon, trimmed");
    assert_eq!(marks[2].detail.icon, None, "an icon that isn't one emoji is left out");
    assert!(marks.iter().all(|m| m.detail.source == SOURCE));
    let extra = db.vod_annotations(vod.id).unwrap().unwrap();
    assert_eq!(extra.cast[0].aliases, ["Mar"]);
    assert_eq!(extra.activity[1].name.as_deref(), Some("Chess"));
    assert_eq!(db.chat(vod.id).unwrap().len(), 2);
    let found = db.search("general", &Default::default(), 10).unwrap();
    assert_eq!(found.hits.len(), 1, "imported lines are searched");
    // The day it was published is read only from a time written as one ("YYYY-MM-DD, from an ISO 8601 time").
    for (id, odd) in [("pubdate0001", "sometime soon"), ("pubdate0002", "20261-0-01T18:00:00Z")] {
        let mut dated = file("youtube", id);
        dated.source.recorded_at = Some(odd.into());
        assert_eq!(db.import_annotations(&dated, None).unwrap().0.info.published, None, "{odd}");
    }
}

/// `annotations.rs`'s module doc ("its cast and activity"); `Annotations::contexts` and `CastMember`'s
/// `streamer`, `player` and `account`, each read as `format.rs`'s specs say, kept by the import as read;
/// `vod_annotations` gives them back, leaving out what a member hasn't.
#[test]
fn an_import_keeps_the_cast_and_the_contexts_as_read() {
    let mut json = serde_json::to_value(file("youtube", "abcdefghijk")).unwrap();
    json["cast"] = serde_json::json!([
        { "name": "Marlowe", "role": "streamer", "streamer": " marlowe-01 ", "player": " Marlowe Plays ",
          "account": { "platform": "Twitch", "login": " marlowe_plays " } },
        { "name": "Ada", "role": "friend", "streamer": "../ada", "account": { "platform": "youtube", "login": "@ada.makes" } },
        { "name": "Bo", "role": "friend", "streamer": "Bo", "player": 3, "account": { "platform": "vimeo", "login": "bo" } },
        { "name": "Cy", "role": "friend", "streamer": 7 }
    ]);
    json["contexts"] = serde_json::json!(["nopixel", " nopixel", "No Pixel", 3, "gta_rp"]);
    let annotations = from_value(json).expect("a card, player, account or context that can't be read isn't fatal");
    let cards: Vec<_> = annotations.cast.iter().map(|m| m.streamer.as_deref()).collect();
    assert_eq!(cards, [Some("marlowe-01"), None, None, None], "trimmed; a path, a capital or a number left out");

    let db = library();
    let (vod, _) = db.import_annotations(&annotations, None).unwrap();
    let kept = db.vod_annotations(vod.id).unwrap().unwrap();
    assert_eq!(
        (&kept.cast, &kept.contexts),
        (&annotations.cast, &annotations.contexts),
        "the import keeps them as read"
    );
    assert_eq!(kept.activity, annotations.activity);
    assert_eq!(
        serde_json::to_value(&kept.cast[1]).unwrap(),
        serde_json::json!({ "name": "Ada", "aliases": [], "role": "friend",
                            "account": { "platform": "youtube", "login": "@ada.makes" } }),
        "and leaves out what's not there"
    );
    // A file with none: none kept, and none said.
    let (plain, _) = db.import_annotations(&file("youtube", "bcdefghijkl"), None).unwrap();
    let kept = db.vod_annotations(plain.id).unwrap().unwrap();
    assert!(kept.contexts.is_empty() && kept.cast.iter().all(|m| m.streamer.is_none()));
    assert!(serde_json::to_value(&kept.cast[0]).unwrap().get("streamer").is_none());
}

#[test]
fn a_streamer_card_is_there_not_there_or_fails() {
    let (base, asked) = host(|line| match line {
        l if l.contains("/streamers/marlowe.json") => ("HTTP/1.1 200 OK".into(), r#"{"id":"marlowe"}"#.into()),
        l if l.contains("/streamers/broken.json") => ("HTTP/1.1 500 Internal Server Error".into(), String::new()),
        l if l.contains("/streamers/garbled.json") => ("HTTP/1.1 200 OK".into(), "{".into()),
        _ => ("HTTP/1.1 404 Not Found".into(), String::new()),
    });
    assert_eq!(streamer_card_at(&base, "marlowe").unwrap(), Some(serde_json::json!({ "id": "marlowe" })));
    assert_eq!(streamer_card_at(&base, "ada").unwrap(), None);
    assert!(streamer_card_at(&base, "broken").is_err());
    assert!(streamer_card_at(&base, "garbled").is_err());
    // An id that can't be one is never asked for.
    assert_eq!(streamer_card_at(&base, "../annotations/filter").unwrap(), None);
    let asked = asked.lock().unwrap().clone();
    assert_eq!(asked.len(), 4, "{asked:?}");
    assert!(asked.iter().all(|l| l.starts_with("GET /streamers/")), "{asked:?}");
}

/// `Annotations::povs` ("Other points of view: cast members' own VODs that ran alongside this one"), read as
/// `format.rs`'s specs say and kept by the import; `annotations.rs`'s module doc ("Importing again replaces
/// what the last import brought"): imported again without them, the VOD has none.
#[test]
fn an_import_keeps_the_other_points_of_view_and_the_next_replaces_them() {
    let mut json = serde_json::to_value(file("twitch", "v123")).unwrap();
    json["povs"] = serde_json::json!([
        { "player": " Burn ", "account": { "platform": "twitch", "login": "burn" },
          "video": { "platform": "Twitch", "id": " v2906773722 " }, "start": "2026-10-01T17:30:00Z", "duration": 7200.0 },
        "Burn"
    ]);
    let annotations = from_value(json).unwrap();
    assert_eq!(annotations.povs.len(), 1);
    let db = library();
    let (vod, _) = db.import_annotations(&annotations, None).unwrap();
    assert_eq!(db.vod_annotations(vod.id).unwrap().unwrap().povs, annotations.povs);
    db.import_annotations(&file("twitch", "v123"), None).unwrap();
    assert!(db.vod_annotations(vod.id).unwrap().unwrap().povs.is_empty());
}

/// Decided for 0.7.4: what a library has isn't refused by what an import refuses since. A point of view kept
/// with a start that is no time (`Pov::read` took one before) is read back as it was kept.
#[test]
fn a_point_of_view_kept_with_a_start_that_is_no_time_is_still_read() {
    let mut annotations = file("twitch", "v123");
    annotations.povs = vec![Pov {
        player: "Burn".into(),
        account: Account { platform: "twitch".into(), login: "burn".into() },
        video: Video { platform: "twitch".into(), id: "v2906773722".into() },
        start: "2026-10-32T17:30:00Z".into(),
        duration: 7200.0,
    }];
    let db = library();
    let (vod, _) = db.import_annotations(&annotations, None).unwrap();
    assert_eq!(db.vod_annotations(vod.id).unwrap().unwrap().povs, annotations.povs);
}

/// CHANGELOG.md, 0.7.4: "VODscriptions' impossible start times are ignored."; db.rs `set_start_if_unknown` ("only a
/// time that reads as one").
#[test]
fn a_file_that_says_a_day_there_is_not_gives_its_vod_no_start() {
    let mut annotations = file("twitch", "v123");
    annotations.source.recorded_at = Some("2026-02-30T18:00:00Z".into());
    let db = library();
    let (vod, _) = db.import_annotations(&annotations, None).unwrap();
    assert_eq!(vod.info.started_at, None);
}

/// CHANGELOG.md, 0.7.0: "Newer annotations keep your own changes." ("They replace what the last ones
/// brought, but your own marks stay, and so does an imported chapter or highlight you renamed or moved");
/// `annotations.rs`'s module doc ("Importing again replaces what the last import brought") and
/// `import_marks`. Its transcript, cast and chat are the new file's too.
#[test]
fn importing_again_replaces_the_import_and_keeps_the_users_marks() {
    let db = library();
    let (vod, _) = db.import_annotations(&file("youtube", "abcdefghijk"), None).unwrap();
    assert_eq!(vod.chat, ChatStatus::Pending, "with no chat file, the site's chat is fetched as for any VOD");
    let mine = db.add_mark(vod.id, "highlight", 30.0, Some("mine")).unwrap();
    // An imported chapter the user renames is theirs from then on.
    let middle = db.marks(vod.id).unwrap().into_iter().find(|m| m.text.as_deref() == Some("Middle")).unwrap();
    db.set_mark_text(middle.id, Some("My middle")).unwrap();

    let mut next = file("youtube", "abcdefghijk");
    next.chapters = vec![Chapter { start: 0.0, title: "Opening".into(), icon: None }];
    next.highlights.clear();
    next.cast.push(CastMember {
        name: "Ada".into(),
        aliases: vec![],
        role: "chatter".into(),
        player: None,
        account: None,
        streamer: None,
    });
    next.transcript.segments.truncate(1);
    let (again, created) = db.import_annotations(&next, Some(&[message(1.0, "first")])).unwrap();
    assert_eq!((again.id, created), (vod.id, false));
    let texts: Vec<_> = db.marks(vod.id).unwrap().into_iter().map(|m| (m.text.unwrap(), m.detail.source)).collect();
    assert_eq!(
        texts,
        [("Opening".into(), SOURCE.into()), ("My middle".into(), "user".into()), ("mine".into(), "user".into())]
    );
    assert!(db.marks(vod.id).unwrap().iter().any(|m| m.id == mine.id));
    assert_eq!(db.lines(vod.id).unwrap().len(), 1);
    assert_eq!(db.stretches(vod.id).unwrap().len(), 1, "one done stretch, the whole VOD");
    assert_eq!(db.vod_annotations(vod.id).unwrap().unwrap().cast.len(), 2);
    assert_eq!(db.chat(vod.id).unwrap().len(), 1, "the new chat in place of none");
}

/// CHANGELOG.md, 0.7.0: "Newer annotations keep your own changes." ("an imported chapter or highlight you
/// renamed or moved, without the newer annotations adding their copy beside yours"); db.rs `MIGRATE_V35`
/// ("kept when the user changes it, so the next import doesn't add that one again beside theirs"). Decided
/// for 0.7.4: a re-import keeps that rule. Once the user's copy is deleted, nothing stands in for the
/// file's, which the next import brings again.
#[test]
fn an_imported_mark_the_user_changed_is_not_imported_again() {
    let db = library();
    let (vod, _) = db.import_annotations(&file("youtube", "abcdefghijk"), None).unwrap();
    let find = |text: &str| db.marks(vod.id).unwrap().into_iter().find(|m| m.text.as_deref() == Some(text)).unwrap();
    // "Middle" renamed, "Big laugh" moved, then undone to the state after both (as undo does).
    db.set_mark_text(find("Middle").id, Some("My middle")).unwrap();
    db.move_mark(find("Big laugh").id, 6.0).unwrap();
    let states = db.mark_states(vod.id).unwrap();
    db.restore_marks(vod.id, &states).unwrap();

    db.import_annotations(&file("youtube", "abcdefghijk"), None).unwrap();
    let marks: Vec<_> =
        db.marks(vod.id).unwrap().into_iter().map(|m| (m.start, m.text.unwrap(), m.detail.source)).collect();
    assert_eq!(
        marks,
        [
            (0.0, "Start".into(), SOURCE.into()),
            (6.0, "Big laugh".into(), "user".into()),
            (20.0, "My middle".into(), "user".into()),
        ],
        "the user's changed copies stand in for the import's"
    );
    // Deleted, the import brings the original back.
    db.delete_mark(find("My middle").id).unwrap();
    db.import_annotations(&file("youtube", "abcdefghijk"), None).unwrap();
    assert_eq!(find("Middle").detail.source, SOURCE);
}

/// Two of a file's highlights that start together are told apart: one the user renamed stands in for itself alone, and
/// the next import brings the other, also where 0.7.4 brought both in under one name (annotations.rs `import_marks`:
/// "the user's own stay, and so do the imported ones they changed, which the file's copy doesn't join again").
#[test]
fn a_changed_highlight_stands_in_for_itself_alone_among_those_that_start_together() {
    let mut json = serde_json::to_value(file("youtube", "abcdefghijk")).unwrap();
    let highlight = |title: &str, end: f64| serde_json::json!({ "start": 5.0, "end": end, "title": title, "kind": "funny", "why": "" });
    json["chapters"] = serde_json::json!([]);
    json["highlights"] = serde_json::json!([highlight("short", 9.0), highlight("long", 30.0)]);
    let both = from_value(json).unwrap();
    for (renamed, as_0_7_4, want) in [
        (&["short"][..], false, ["long", "mine short"]),
        (&["long"], false, ["mine long", "short"]),
        (&["short", "long"], false, ["mine long", "mine short"]),
        (&["short"], true, ["long", "mine short"]),
        (&["short", "long"], true, ["mine long", "mine short"]),
    ] {
        let db = library();
        let (vod, _) = db.import_annotations(&both, None).unwrap();
        if as_0_7_4 {
            let one_name = "UPDATE marks SET imported_as = (SELECT min(imported_as) FROM marks)";
            db.conn.execute_batch(one_name).unwrap();
        }
        for mark in db.marks(vod.id).unwrap() {
            let title = mark.text.unwrap();
            if renamed.contains(&title.as_str()) {
                db.set_mark_text(mark.id, Some(&format!("mine {title}"))).unwrap();
            }
        }
        for _ in 0..2 {
            db.import_annotations(&both, None).unwrap();
            let mut titles: Vec<_> = db.marks(vod.id).unwrap().into_iter().filter_map(|m| m.text).collect();
            titles.sort();
            assert_eq!(titles, want, "{renamed:?} renamed, as 0.7.4 named them: {as_0_7_4}");
        }
    }
}

/// What starts past the VOD's end, as in a file made before the VOD was cut shorter on its site, stays out of its
/// transcript, chapters and highlights; what starts in the last second or so, which a site's length can leave out,
/// comes in, and so does everything in a VOD whose length isn't known (annotations.rs `usable`; db.rs `lengthen`: "a
/// site gives a length in whole seconds, up to a second or so short").
#[test]
fn what_is_past_the_vods_end_is_not_imported() {
    let mut longer = file("youtube", "abcdefghijk");
    longer.source.duration = 90.0;
    let at = |start: f64| AnnotatedSegment {
        start,
        end: start + 1.0,
        text: format!("at {start}"),
        words: vec![],
        speaker: None,
    };
    longer.transcript.segments = vec![at(1.0), at(60.9), at(75.0)];
    let chapter = |start: f64| Chapter { start, title: format!("chapter {start}"), icon: None };
    longer.chapters = vec![chapter(0.0), chapter(60.5), chapter(75.0)];
    longer.highlights[0].start = 80.0;
    longer.highlights[0].end = 85.0;
    let brought = |known: &str| {
        let db = library();
        let (vod, _) = db.import_annotations(&file("youtube", "abcdefghijk"), None).unwrap();
        db.conn.execute_batch(&format!("UPDATE vods SET duration = {known}")).unwrap();
        db.import_annotations(&longer, None).unwrap();
        let marks: Vec<f64> = marks_of(&db, vod.id).into_iter().map(|(_, start, ..)| start).collect();
        (db.lines(vod.id).unwrap().into_iter().map(|l| l.start).collect::<Vec<_>>(), marks)
    };
    assert_eq!(brought("60"), (vec![1.0, 60.9], vec![0.0, 60.5]));
    assert_eq!(brought("0"), (vec![1.0, 60.9, 75.0], vec![0.0, 60.5, 75.0, 80.0]));
    assert_eq!(brought("NULL").1.len(), 4);
}

/// A VOD a file adds is its channel's, whatever spaces the file has round the name, so the search's channels and the
/// channel's other VODs have it among them (annotations.rs `import_annotations`).
#[test]
fn a_vod_a_file_adds_has_its_channels_name_alone() {
    let db = library();
    for (id, written, want) in [("v123", " Marlowe \n", Some("Marlowe")), ("v124", "  ", None)] {
        let mut spaced = file("twitch", id);
        spaced.source.channel = Some(written.into());
        assert_eq!(db.import_annotations(&spaced, None).unwrap().0.info.channel.as_deref(), want);
    }
}

/// A published VODscription and its version come in together or not at all (annotations.rs `import_published`: "kept
/// in the same transaction"): with the version not kept, nothing is imported.
#[test]
fn a_published_vodscription_comes_in_with_its_version_or_not_at_all() {
    let db = library();
    let (vod, _) = db.add_vod(&crate::edits::tests::info("abcdefghijk")).unwrap();
    let stop = "CREATE TRIGGER stop BEFORE UPDATE OF annotations_imported ON vods BEGIN SELECT RAISE(ABORT, 'no'); END";
    db.conn.execute_batch(stop).unwrap();
    db.import_published(&file("youtube", "abcdefghijk"), Some("\"v1\"")).unwrap_err();
    assert_eq!((marks_of(&db, vod.id).len(), db.lines(vod.id).unwrap().len()), (0, 0));
    db.conn.execute_batch("DROP TRIGGER stop").unwrap();
    db.import_published(&file("youtube", "abcdefghijk"), Some("\"v1\"")).unwrap();
    assert_eq!(marks_of(&db, vod.id).len(), 3);
    assert_eq!(db.annotations_candidates().unwrap()[0].imported.as_deref(), Some("\"v1\""));
}

/// VOD `vod_id`'s highlight, moved to `to`: its start and end then.
fn highlight_moved(db: &Db, vod_id: i64, to: f64) -> (f64, Option<f64>) {
    let highlight = || db.marks(vod_id).unwrap().into_iter().find(|m| m.kind == "highlight").unwrap();
    assert!(db.move_mark(highlight().id, to).unwrap());
    (highlight().start, highlight().detail.end)
}

/// Puts the highlights in `db` from `start` to `end`, as moves in 0.7.3 could leave them.
fn highlight_left(db: &Db, start: f64, end: f64) {
    let [start, end] = [start, end].map(|t| Flicks::from_seconds(t).0);
    db.conn.execute("UPDATE marks SET at = ?1, end_at = ?2 WHERE kind = 'highlight'", [start, end]).unwrap();
}

/// db.rs `put_mark_at` ("An imported highlight goes whole, its end as far after it as it was: it stops where its end
/// meets the VOD's"): against the end of its VOD, a minute long, it's as long as it was, moved a step at a time or
/// at once, and so it is moved back, and with its moves undone (`restore_marks`).
#[test]
fn an_imported_highlight_moves_whole() {
    let db = library();
    let (vod, _) = db.import_annotations(&file("youtube", "abcdefghijk"), None).unwrap();
    let before = db.mark_states(vod.id).unwrap();
    assert_eq!(highlight_moved(&db, vod.id, 3.0), (3.0, Some(7.0)), "from 5 to 9 s");
    assert_eq!(highlight_moved(&db, vod.id, 55.5), (55.5, Some(59.5)));
    for to in [56.5, 57.0, 60.0] {
        assert_eq!(highlight_moved(&db, vod.id, to), (56.0, Some(60.0)), "moved to {to}");
    }
    assert_eq!(highlight_moved(&db, vod.id, 50.0), (50.0, Some(54.0)));
    db.restore_marks(vod.id, &before).unwrap();
    let ends: Vec<_> = db.marks(vod.id).unwrap().into_iter().filter_map(|m| Some((m.start, m.detail.end?))).collect();
    assert_eq!(ends, [(5.0, 9.0)]);
}

/// db.rs `put_mark_at` ("if the VOD's length is known (0 isn't one"): a highlight goes anywhere in a VOD whose length
/// its site didn't say, or said as 0, as long as it was.
#[test]
fn a_highlight_moves_whole_in_a_vod_of_unknown_length() {
    for length in ["0", "NULL"] {
        let db = library();
        let (vod, _) = db.import_annotations(&file("youtube", "abcdefghijk"), None).unwrap();
        db.conn.execute_batch(&format!("UPDATE vods SET duration = {length}")).unwrap();
        assert_eq!(highlight_moved(&db, vod.id, 3.0), (3.0, Some(7.0)), "{length}");
        assert_eq!(highlight_moved(&db, vod.id, 5000.0), (5000.0, Some(5004.0)), "{length}");
    }
}

/// db.rs `put_mark_at` ("An end that isn't after its start (0.7.3 left it behind) stays where it is, so moving the
/// mark back before it mends it").
#[test]
fn a_highlight_left_past_its_end_is_mended_by_moving_it_back() {
    let db = library();
    let (vod, _) = db.import_annotations(&file("youtube", "abcdefghijk"), None).unwrap();
    highlight_left(&db, 20.0, 9.0);
    assert_eq!(highlight_moved(&db, vod.id, 30.0), (30.0, Some(9.0)));
    assert_eq!(highlight_moved(&db, vod.id, 6.0), (6.0, Some(9.0)));
}

/// db.rs `put_mark_at` ("One past the VOD's end already goes no further on"), nor back to where it would end there:
/// only moved back, by as much as it's moved.
#[test]
fn a_highlight_past_its_vods_end_already_goes_no_further_on() {
    let db = library();
    let (vod, _) = db.import_annotations(&file("youtube", "abcdefghijk"), None).unwrap();
    highlight_left(&db, 58.0, 65.0);
    assert_eq!(highlight_moved(&db, vod.id, 59.0), (58.0, Some(65.0)));
    assert_eq!(highlight_moved(&db, vod.id, 57.0), (57.0, Some(64.0)));
    assert_eq!(highlight_moved(&db, vod.id, 50.0), (50.0, Some(57.0)));
    assert_eq!(highlight_moved(&db, vod.id, 55.0), (53.0, Some(60.0)));
}

/// db.rs `MarkDetail::source` ("annotations" for one an import brought, "which the next import replaces"):
/// undo puts a mark back as it was, an imported one as imported, with what the import gave it, so the next
/// import still replaces it.
#[test]
fn undo_puts_imported_marks_back_as_imported() {
    let db = library();
    let (vod, _) = db.import_annotations(&file("youtube", "abcdefghijk"), None).unwrap();
    let before = db.mark_states(vod.id).unwrap();
    db.add_mark(vod.id, "cut", 3.0, None).unwrap();
    db.restore_marks(vod.id, &before).unwrap();
    assert_eq!(db.mark_states(vod.id).unwrap(), before);
    assert!(before.iter().any(|m| m.detail.cast == ["Marlowe", "Ada"]), "with the highlight's cast");
    // So the next import still replaces them.
    db.import_annotations(&file("youtube", "abcdefghijk"), None).unwrap();
    assert_eq!(db.marks(vod.id).unwrap().len(), 3);
}

/// `import_annotations` ("adding the VOD if the library doesn't have it (from a site; a file on this
/// computer is added first)"): a file's VOD on this computer the library hasn't is not added, and the
/// import says to add it first.
#[test]
fn a_file_on_this_computer_is_added_before_its_vodscription_is_imported() {
    let db = library();
    let err = db.import_annotations(&file("local", "/videos/a.mp4"), None).unwrap_err();
    assert_eq!(err.to_string(), "Add the video file first, then import its annotations.");
    assert!(db.vods().unwrap().is_empty(), "nothing added");
}

/// `import_annotations` ("adding the VOD if the library doesn't have it (from a site …)") and `watch_url`
/// ("None for a platform it can't be added for that way", "a Kick link" made with its channel): a VOD of
/// another site, or a Kick VOD whose channel the file doesn't say, isn't added, and the import says why.
#[test]
fn a_vodscription_adds_only_a_youtube_twitch_or_kick_vod_it_can_link_to() {
    let db = library();
    let err = db.import_annotations(&file("vimeo", "1"), None).unwrap_err();
    assert_eq!(
        err.to_string(),
        "Annotations can only add a YouTube, Twitch or Kick VOD, not one from vimeo: add the VOD first."
    );
    let mut kick = file("kick", "01a169a1-9aa8-7653-8a9e-390e694cc11a");
    kick.source.channel = None;
    let err = db.import_annotations(&kick, None).unwrap_err();
    assert_eq!(err.to_string(), "The annotations file doesn't say the Kick VOD's channel.");
    assert!(db.vods().unwrap().is_empty(), "nothing added");
    // Its link is the site's own, as one added by its link has.
    kick.source.channel = Some("Marlowe".into());
    let (vod, _) = db.import_annotations(&kick, None).unwrap();
    assert_eq!(vod.info.url, "https://kick.com/marlowe/videos/01a169a1-9aa8-7653-8a9e-390e694cc11a");
    let (vod, _) = db.import_annotations(&file("youtube", "noa29qsTc4g"), None).unwrap();
    assert_eq!(vod.info.url, "https://www.youtube.com/watch?v=noa29qsTc4g");
}

/// `import_annotations` ("adding the VOD if the library doesn't have it"; "Returns the VOD, and whether it's
/// new to the library") and the module doc's list of what an import makes the VOD's: one the library has is that VOD,
/// not added again, and keeps the details it has (its title among them), now transcribed whole.
#[test]
fn an_import_onto_a_vod_the_library_has_keeps_that_vod_and_its_details() {
    let db = library();
    let (vod, _) = db.add_vod(&crate::edits::tests::info("abc")).unwrap();
    let (imported, created) = db.import_annotations(&file("youtube", "abc"), None).unwrap();
    assert_eq!((imported.id, created), (vod.id, false));
    assert_eq!(imported.info.title, "VOD abc", "the library's title stays");
    assert_eq!(imported.transcribed, Transcribed::All);
    assert_eq!(db.vods().unwrap().len(), 1);
}

/// `import_transcript` ("what the lines before were transcribed with isn't noted of it any more"): its row said the
/// imported ones were transcribed with the processor.
#[test]
fn an_imported_transcript_is_not_noted_as_transcribed_here() {
    let db = library();
    let (vod, _) = db.add_vod(&crate::edits::tests::info("abc")).unwrap();
    db.set_note(vod.id, Some("Transcribed with the graphics card.")).unwrap();
    let (imported, _) = db.import_annotations(&file("youtube", "abc"), None).unwrap();
    assert_eq!(imported.note, None);
}

/// Decided for 0.7.4: a VOD added back after "Remove and delete the video" is a normal VOD again; `add_vod` ("new
/// to the library: inserted, or one removed with its video added back with nothing of what it had"). One an import
/// adds back, an edit using it, is that VOD, added by the import, its chat the one the import brings, or, with
/// none, to be fetched.
#[test]
fn a_vod_removed_with_its_video_is_added_again_by_an_import_with_the_chat_it_brings() {
    let imports_chat = [message(2.0, "first!")];
    for (chat, status) in [(None, ChatStatus::Pending), (Some(&imports_chat[..]), ChatStatus::Done)] {
        let mut db = library();
        let vod = db.add_vod(&crate::edits::tests::info("abc")).unwrap().0.id;
        db.set_chat(vod, &[message(5.0, "old")]).unwrap();
        let edit = db.add_edit("e").unwrap().id;
        db.add_piece(edit, vod, (1.0, 2.0), "b", None).unwrap();
        db.remove_entry(vod).unwrap();
        db.set_gone(vod).unwrap();
        let (back, created) = db.import_annotations(&file("youtube", "abc"), chat).unwrap();
        assert_eq!((back.id, back.listed, created), (vod, true, true));
        assert_eq!(back.chat, status);
        let texts: Vec<_> = db.chat(vod).unwrap().into_iter().map(|m| m.parts).collect();
        assert_eq!(texts, chat.unwrap_or_default().iter().map(|m| m.parts.clone()).collect::<Vec<_>>());
    }
}

/// db.rs `add_vod` ("Its marks went with the clip it had, an import's among them: what's published for it is to
/// bring in again, not what it has"): a VOD removed while an edit uses it, its video kept, and added back has none
/// of its VODscription's chapters, and isn't said to have the latest; brought in again, it has both.
#[test]
fn a_vod_added_back_without_its_marks_has_its_vodscription_to_bring_in_again() {
    let db = library();
    let info = crate::edits::tests::info("abc");
    let vod = db.add_vod(&info).unwrap().0.id;
    let brings_in = || {
        db.import_annotations(&file("youtube", "abc"), None).unwrap();
        db.set_annotations_imported(vod, Some("v1")).unwrap();
    };
    brings_in();
    let edit = db.add_edit("e").unwrap().id;
    db.add_piece(edit, vod, (1.0, 2.0), "b", None).unwrap();
    db.remove_entry(vod).unwrap();
    let (back, created) = db.add_vod(&info).unwrap();
    assert_eq!((back.id, back.listed, created), (vod, true, false));
    assert!(db.marks(vod).unwrap().is_empty());
    assert_eq!(
        db.annotations_offer(vod).unwrap(),
        Offer { available: Availability::Available, up_to_date: false, local_transcript: false, newer: false }
    );
    brings_in();
    assert!(!db.marks(vod).unwrap().is_empty() && db.annotations_offer(vod).unwrap().up_to_date);
}

/// `import_annotations` ("adding the VOD if the library doesn't have it") and `add_vod` (one removed and erased,
/// its row kept for the session, is "added anew rather than listed again empty"): one an import names is added
/// anew, with what the import brings.
#[test]
fn a_vod_removed_and_erased_is_added_anew_by_an_import() {
    let db = library();
    let vod = db.add_vod(&crate::edits::tests::info("abc")).unwrap().0.id;
    db.remove_entry(vod).unwrap();
    db.set_gone(vod).unwrap();
    let (new, created) = db.import_annotations(&file("youtube", "abc"), None).unwrap();
    assert!(new.listed && created);
    assert_eq!(new.transcribed, Transcribed::All);
    assert_eq!(db.vods().unwrap().len(), 1, "the erased one's row gone");
}

/// Unstated: no source says an import is refused while the VOD is transcribed or waits to be (only the
/// refusal's own words, "stop that first, then use its VODscription"). Kept from before as what the app
/// does, for the owner to decide.
#[test]
fn unstated_an_import_is_refused_while_the_vod_is_transcribed_or_waits_to_be() {
    let db = library();
    let (vod, _) = db.add_vod(&crate::edits::tests::info("abc")).unwrap();
    db.request(vod.id, 0.0, None).unwrap();
    let err = db.import_annotations(&file("youtube", "abc"), None).unwrap_err();
    assert!(err.to_string().starts_with("That VOD is being transcribed"));
    assert!(db.marks(vod.id).unwrap().is_empty(), "nothing imported");
}

/// A transcription that failed has nothing to stop: the import's transcript takes its place
/// (`import_annotations`: "One that failed is over").
#[test]
fn a_vod_whose_transcription_failed_takes_an_import() {
    let db = library();
    let (vod, _) = db.add_vod(&crate::edits::tests::info("abc")).unwrap();
    let failed = db.request(vod.id, 0.0, None).unwrap();
    db.set_stretch_status(failed.id, Status::Error, 0.4, Some("The sound couldn't be downloaded.")).unwrap();
    let (vod, _) = db.import_annotations(&file("youtube", "abc"), None).unwrap();
    assert_eq!((vod.status, vod.transcribed), (Status::Done, Transcribed::All));
    assert_eq!(db.lines(vod.id).unwrap().len(), 2);
    assert!(db.requests(vod.id).unwrap().is_empty(), "the failed one still offers Retry");
}

/// A paused transcription isn't being made, and there's no Stop on it: the refusal says it's paused, and to
/// cancel it, as its row offers. One waiting beside it is to be stopped first.
#[test]
fn an_import_onto_a_paused_transcription_says_to_cancel_it() {
    let db = library();
    let (vod, _) = db.add_vod(&crate::edits::tests::info("abc")).unwrap();
    let paused = db.request(vod.id, 0.0, Some(20.0)).unwrap();
    db.set_stretch_status(paused.id, Status::Paused, 0.4, None).unwrap();
    let refused = |db: &Db| db.import_annotations(&file("youtube", "abc"), None).unwrap_err().to_string();
    assert_eq!(refused(&db), "That VOD's transcription is paused: cancel it first, then use its VODscription.");
    assert!(db.marks(vod.id).unwrap().is_empty(), "nothing imported");
    db.request(vod.id, 30.0, Some(40.0)).unwrap();
    assert!(refused(&db).starts_with("That VOD is being transcribed, or waits to be: stop that first"));
}

/// A file with no lines to use brings no transcript (`import_transcript`: "the VOD's own, or what's left to
/// transcribe, stays as it is"): the one made here couldn't be got back. Its marks and cast come in all the
/// same.
#[test]
fn a_file_with_no_lines_to_use_leaves_the_vods_transcript_as_it_is() {
    let db = library();
    let (vod, _) = db.import_annotations(&file("youtube", "abcdefghijk"), None).unwrap();
    // As if transcribed here, its first half.
    db.clear_stretches(vod.id).unwrap();
    db.insert_done(vod.id, 0.0, Some(30.0), Some(crate::model::CPU_MODEL.id)).unwrap();
    let transcript = || (db.lines(vod.id).unwrap(), db.stretches(vod.id).unwrap());
    let before = transcript();
    assert_eq!(before.0.len(), 2);

    let mut none = file("youtube", "abcdefghijk");
    none.transcript.segments.clear();
    none.chapters[0].title = "Opening".into();
    let mut unusable = file("youtube", "abcdefghijk");
    unusable.transcript.segments[0].text = " ".into();
    unusable.transcript.segments[1].start = -1.0;
    for bare in [none, unusable] {
        let (after, _) = db.import_annotations(&bare, None).unwrap();
        assert_eq!(transcript(), before);
        assert_eq!(after.transcribed, Transcribed::Some);
        assert_eq!(marks_of(&db, vod.id)[0].2, Some(bare.chapters[0].title.clone()));
        assert_eq!(db.vod_annotations(vod.id).unwrap().unwrap().cast.len(), 1);
    }
}

/// A VOD a file with no lines adds has no transcript, and can still be transcribed (`import_transcript`).
#[test]
fn a_vod_added_by_a_file_with_no_lines_is_not_transcribed() {
    let mut bare = file("youtube", "abcdefghijk");
    bare.transcript.segments.clear();
    let (vod, created) = library().import_annotations(&bare, None).unwrap();
    assert!(created);
    assert_eq!((vod.status, vod.transcribed), (Status::None, Transcribed::None));
}

/// `annotations.rs`'s module doc ("and its chat, if given"): imported again with no chat, the VOD keeps
/// the chat it has, and its status.
#[test]
fn an_import_without_a_chat_leaves_the_vods_chat_as_it_was() {
    let db = library();
    let (vod, _) = db.import_annotations(&file("twitch", "v123"), Some(&[message(2.0, "hi")])).unwrap();
    db.import_annotations(&file("twitch", "v123"), None).unwrap();
    assert_eq!(db.chat(vod.id).unwrap().len(), 1);
    assert_eq!(db.vod(vod.id).unwrap().unwrap().chat, ChatStatus::Done);
}

/// `annotations.rs` `usable` ("A time from the file that can stand as one: finite and not before the
/// start"): a line, chapter or highlight at a time that can't stand as one isn't imported, the rest are.
#[test]
fn a_line_or_mark_at_a_time_that_cannot_stand_as_one_is_left_out() {
    let mut odd = file("twitch", "v123");
    odd.transcript.segments[0].start = -1.0;
    odd.transcript.segments[1].end = f64::INFINITY;
    odd.transcript.segments.push(AnnotatedSegment {
        start: 30.0,
        end: 31.0,
        text: "still here".into(),
        words: vec![],
        speaker: None,
    });
    odd.chapters[1].start = f64::NAN;
    odd.highlights[0].start = -0.5;
    let db = library();
    let (vod, _) = db.import_annotations(&odd, None).unwrap();
    let lines: Vec<_> = db.lines(vod.id).unwrap().into_iter().map(|l| l.text).collect();
    assert_eq!(lines, ["still here"]);
    assert_eq!(marks_of(&db, vod.id), [("chapter".into(), 0.0, Some("Start".into()), SOURCE.into())]);
}

/// `import_annotations` ("The replaced lines' and messages' words, out of the search indexes"), as db.rs
/// `tidy_index` says ("which otherwise stay in the file"): imported again, the words of the lines and
/// messages it replaced aren't left in the library's file.
#[test]
fn a_reimport_leaves_no_words_it_replaced_in_the_library_file() {
    let dir = crate::TempDir::new("reimport");
    let path = dir.join("library.sqlite");
    let db = Db::open(&path).unwrap();
    let mut first = file("twitch", "v123");
    first.transcript.segments[1].text = "the zanzibarquokka spoke".into();
    db.import_annotations(&first, Some(&[message(2.0, "a quokkazanzibar here")])).unwrap();
    assert_eq!(db.search("zanzibarquokka", &Default::default(), 10).unwrap().hits.len(), 1);
    db.import_annotations(&file("twitch", "v123"), Some(&[message(2.0, "hi")])).unwrap();
    assert!(db.search("zanzibarquokka", &Default::default(), 10).unwrap().hits.is_empty());
    drop(db);
    let bytes =
        [std::fs::read(&path).unwrap(), std::fs::read(path.with_extension("sqlite-wal")).unwrap_or_default()].concat();
    let has = |word: &[u8]| bytes.windows(word.len()).any(|w| w == word);
    assert!(!has(b"zanzibar") && !has(b"quokka"), "a replaced line's or message's words in the file");
}

/// `import_annotations` ("It's all in by now … and this one didn't fail"): the search index can't be tidied
/// (here a page of it is damaged, which only the tidying reads), and the import is still told as done.
#[test]
fn an_import_is_done_though_the_search_index_cannot_be_tidied_after() {
    let db = library();
    let (vod, _) = db.import_annotations(&file("twitch", "v123"), None).unwrap();
    assert!(db.conn.execute("DELETE FROM segments_fts_data WHERE id > 10", []).unwrap() > 0);
    let mut newer = file("twitch", "v123");
    newer.transcript.segments[0].text = "the newer line".into();
    let (again, created) = db.import_annotations(&newer, None).expect("done");
    assert_eq!((again.id, created), (vod.id, false));
    assert_eq!(db.lines(vod.id).unwrap()[0].text, "the newer line");
    assert!(db.tidy_index("segments_fts").is_err(), "nor can it be now");
}

use std::io::{Read as _, Write as _};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

/// A file host on this computer answering each request with `answer`
/// (status line and headers, and a body) for its request line, as many
/// as come; its address, and the request lines it was sent.
fn host(answer: fn(&str) -> (String, String)) -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let asked = Arc::new(Mutex::new(Vec::new()));
    let seen = asked.clone();
    std::thread::spawn(move || {
        for conn in listener.incoming() {
            let Ok(mut conn) = conn else { return };
            let mut req = [0u8; 4096];
            let n = conn.read(&mut req).unwrap_or(0);
            let line = String::from_utf8_lossy(&req[..n]).lines().next().unwrap_or("").to_string();
            let (head, body) = answer(&line);
            seen.lock().unwrap().push(line.clone());
            let body = if line.starts_with("HEAD") { String::new() } else { body };
            let _ = write!(conn, "{head}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        }
    });
    (format!("http://{addr}"), asked)
}

/// A VOD added by a link to a plain video file is never asked about: its
/// id is the link's file name, which would tell the file host what the
/// user watches, and from where.
#[test]
fn a_plain_video_links_vod_is_never_asked_about() {
    let info = crate::fetch::parse_info(&serde_json::json!({
        "id": "q3-all-hands-recording", "extractor_key": "Generic", "title": "q3-all-hands-recording",
        "webpage_url": "https://files.example.internal/q3-all-hands-recording.mp4"
    }))
    .unwrap();
    assert!(!can_be_published(&info.platform), "{}", info.platform);
    for site in ["twitch", "youtube", "kick"] {
        assert!(can_be_published(site), "{site}");
    }
}

/// The file host holds only Twitch's, YouTube's and Kick's VODs: a VOD
/// from another site is never asked about, as nothing can be there for it.
#[test]
fn only_twitch_youtube_and_kick_vods_are_asked_about() {
    for site in ["dailymotion", "vimeo", "rumble", "generic", crate::local::PLATFORM, ""] {
        assert!(!can_be_published(site), "{site}");
    }
}

/// A file of a million highlights was read, then imported one mark at a
/// time with the library locked: minutes in which the app answered
/// nothing, then a pane and a timeline of a million rows.
#[test]
fn a_file_that_would_hold_the_app_up_is_refused_before_anything_is_imported() {
    let highlight = serde_json::json!({ "start": 1.0, "end": 2.0, "title": "Big laugh", "kind": "funny" });
    let json = file_with(&["highlights"], many(1_000_000, highlight));
    let db = Db::open(std::path::Path::new(":memory:")).unwrap();
    let err = from_value(json).and_then(|a| db.import_annotations(&a, None)).unwrap_err();
    assert_eq!(err.to_string(), "This annotations file is too big: it has more than 5,000 highlights.");
    assert!(db.vods().unwrap().is_empty(), "nothing added");
}

/// A VOD an import adds has an id of its site's shape, and a Kick VOD a
/// channel that is one: the id goes into the path of the requests made
/// for it (Kick's `/api/v1/stream/<id>/playback` on web.kick.com).
#[test]
fn a_vod_an_import_adds_has_its_sites_shape_of_id_and_channel() {
    let db = Db::open(std::path::Path::new(":memory:")).unwrap();
    let kick = "01a169a1-9aa8-7653-8a9e-390e694cc11a";
    let refused = [
        ("kick", "../../x?", "Marlowe"),
        ("kick", "01a169a1-9aa8-7653-8a9e-390e694cc11a/../x", "Marlowe"),
        ("kick", kick, "../marlowe"),
        ("kick", kick, "marlowe/videos"),
        ("youtube", "abc", "Marlowe"),
        ("youtube", "noa29qsTc4/", "Marlowe"),
        ("twitch", "v12x", "Marlowe"),
        ("twitch", "../123", "Marlowe"),
        ("kick", "zzzzzzzz-zzzz-zzzz-zzzz-zzzzzzzzzzzz", "Marlowe"),
    ];
    for (platform, id, channel) in refused {
        let mut odd = file(platform, id);
        odd.source.channel = Some(channel.into());
        let err = db.import_annotations(&odd, None).unwrap_err().to_string();
        assert!(err.starts_with("The annotations file's VOD isn't one"), "{platform} {id} {channel}: {err}");
    }
    // Named as the site writes its name.
    let err = db.import_annotations(&file("kick", "../../x?"), None).unwrap_err().to_string();
    assert_eq!(
        err,
        "The annotations file's VOD isn't one Kick could have: its id or channel isn't the shape of Kick's."
    );
    assert!(db.vods().unwrap().is_empty(), "nothing added");
    for (platform, id) in [("kick", kick), ("youtube", "noa29qsTc4g"), ("twitch", "v2901646294"), ("twitch", "123")] {
        let (vod, created) = db.import_annotations(&file(platform, id), None).unwrap();
        assert!(created, "{platform} {id}");
        assert_eq!(vod.info.platform_id, id);
    }
    // A VOD the library has already is its own, whatever its id.
    let (vod, _) = db.add_vod(&crate::edits::tests::info("abc")).unwrap();
    let (imported, created) = db.import_annotations(&file("youtube", "abc"), None).unwrap();
    assert_eq!((imported.id, created), (vod.id, false));
}

#[test]
fn the_file_host_is_followed_to_no_other_host() {
    // A redirect could lead anywhere, the local network included: not followed,
    // the look-up fails, and no second request goes out.
    let (base, asked) = host(|_| {
        ("HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:9/annotations/youtube/moved.json".into(), String::new())
    });
    assert!(look_up_at(&base, "youtube", "moved").is_err());
    assert_eq!(asked.lock().unwrap().len(), 1);
}

#[test]
fn looking_up_says_there_not_there_or_fails() {
    let (base, asked) = host(|line| match line {
        l if l.contains("/annotations/youtube/there.json") => ("HTTP/1.1 200 OK\r\nETag: \"v1\"".into(), String::new()),
        l if l.contains("/dated.json") => {
            ("HTTP/1.1 200 OK\r\nLast-Modified: Sat, 24 Oct 2026 10:00:00 GMT".into(), String::new())
        }
        l if l.contains("/broken.json") => ("HTTP/1.1 500 Internal Server Error".into(), String::new()),
        _ => ("HTTP/1.1 404 Not Found".into(), String::new()),
    });
    assert_eq!(look_up_at(&base, "youtube", "there").unwrap(), Found::Available { version: Some("\"v1\"".into()) });
    let dated = look_up_at(&base, "youtube", "dated").unwrap();
    assert_eq!(dated, Found::Available { version: Some("Sat, 24 Oct 2026 10:00:00 GMT".into()) });
    assert_eq!(look_up_at(&base, "twitch", "v1").unwrap(), Found::None);
    assert!(look_up_at(&base, "youtube", "broken").is_err());
    let asked = asked.lock().unwrap().clone();
    assert!(asked.iter().all(|l| l.starts_with("HEAD ")), "only asked, never fetched: {asked:?}");
    assert_eq!(asked[2], "HEAD /annotations/twitch/v1.json HTTP/1.1");
    // Nothing listening, nor can another spec's host: a failure, which tells nothing.
    assert!(look_up_at("http://127.0.0.1:9", "youtube", "there").is_err());
}

#[test]
fn a_download_is_the_vods_own_file_with_its_version() {
    let (base, _) = host(|line| {
        let platform = if line.contains("/youtube/") { "youtube" } else { "twitch" };
        let json = serde_json::to_string(&file(platform, "abc")).unwrap();
        ("HTTP/1.1 200 OK\r\nETag: \"v2\"".into(), json)
    });
    let (annotations, version) = download_from(&base, "youtube", "abc").unwrap();
    assert_eq!((annotations.source.id.as_str(), version.as_deref()), ("abc", Some("\"v2\"")));
    // A file whose source is another VOD isn't this one's.
    let err = download_from(&base, "youtube", "xyz").unwrap_err();
    assert_eq!(err.to_string(), "The VODscription found is of another VOD.");
    let (_, _) = download_from(&base, "twitch", "abc").unwrap();
    let (gone, _) = host(|_| ("HTTP/1.1 404 Not Found".into(), String::new()));
    let err = download_from(&gone, "youtube", "abc").unwrap_err();
    assert_eq!(err.to_string(), "There's no VODscription for this VOD any more.");
}

/// annotations.rs `download_from`: a file this version can't read is told of as a VODscription, with why, and not
/// as a file the user picked.
#[test]
fn a_download_that_cant_be_read_says_so_of_the_vodscription() {
    let (base, _) = host(|line| {
        let mut json = serde_json::to_value(file("youtube", "abc")).unwrap();
        if line.contains("/newer.json") {
            json["version"] = 2.into();
        } else {
            json["contexts"] = vec!["x".repeat(MAX_TEXT + 1)].into();
        }
        ("HTTP/1.1 200 OK".into(), json.to_string())
    });
    let said = |id| download_from(&base, "youtube", id).unwrap_err().to_string();
    assert_eq!(said("newer"), "This VODscription can't be read by this version of VODscribe: version 2 isn't 1.");
    assert_eq!(
        said("long"),
        "This VODscription can't be read by this version of VODscribe: a text in it is longer than 10,000 characters."
    );
}

#[test]
fn an_answer_for_a_deleted_vod_never_lands_on_the_next_one_given_its_id() {
    let db = Db::open(std::path::Path::new(":memory:")).unwrap();
    let (old, _) = db.add_vod(&crate::edits::tests::info("abc")).unwrap();
    // Deleted with its video while the file host is asked, then another VOD added: a
    // deleted VOD's id is never given again (`vod_ids`), so the answer finds no row.
    db.delete_vod(old.id).unwrap();
    let (new, _) = db.add_vod(&crate::edits::tests::info("xyz")).unwrap();
    assert_ne!(new.id, old.id);
    db.set_annotations_found(old.id, &Found::Available { version: Some("v1".into()) }).unwrap();
    assert_eq!(db.vod(new.id).unwrap().unwrap().annotations, Availability::Unknown);
}

#[test]
fn what_is_found_is_kept_and_an_import_of_it_is_up_to_date_till_it_changes() {
    let db = Db::open(std::path::Path::new(":memory:")).unwrap();
    let (vod, _) = db.add_vod(&crate::edits::tests::info("abc")).unwrap();
    assert_eq!(vod.annotations, Availability::Unknown);
    let offer = db.annotations_offer(vod.id).unwrap();
    assert_eq!(
        offer,
        Offer { available: Availability::Unknown, up_to_date: false, local_transcript: false, newer: false }
    );

    db.set_annotations_found(vod.id, &Found::None).unwrap();
    assert_eq!(db.vod(vod.id).unwrap().unwrap().annotations, Availability::None);
    let v1 = Found::Available { version: Some("v1".into()) };
    db.set_annotations_found(vod.id, &v1).unwrap();
    assert_eq!(db.vod(vod.id).unwrap().unwrap().annotations, Availability::Available);
    assert!(!db.annotations_offer(vod.id).unwrap().up_to_date, "found, not brought in");

    db.import_annotations(&file("youtube", "abc"), None).unwrap();
    db.set_annotations_imported(vod.id, Some("v1")).unwrap();
    let offer = db.annotations_offer(vod.id).unwrap();
    assert_eq!(
        offer,
        Offer { available: Availability::Available, up_to_date: true, local_transcript: false, newer: false }
    );
    // Asked again: the same file is still up to date; a new one isn't.
    db.set_annotations_found(vod.id, &v1).unwrap();
    assert!(db.annotations_offer(vod.id).unwrap().up_to_date);
    db.set_annotations_found(vod.id, &Found::Available { version: Some("v2".into()) }).unwrap();
    assert!(!db.annotations_offer(vod.id).unwrap().up_to_date);
    // A server that gives no version can't be told up to date.
    db.set_annotations_imported(vod.id, None).unwrap();
    assert!(!db.annotations_offer(vod.id).unwrap().up_to_date);
}

/// The file host gives a file's ETag as `"<md5>"`, or `W/"<md5>"` when it
/// compresses the answer: the same file, whichever way it's given.
#[test]
fn a_version_given_weak_or_in_capitals_is_the_same_file() {
    let db = Db::open(std::path::Path::new(":memory:")).unwrap();
    let (vod, _) = db.import_annotations(&file("youtube", "abcdefghijk"), None).unwrap();
    db.set_annotations_imported(vod.id, Some("\"0123456789abcdef0123456789abcdef\"")).unwrap();
    let seen = Found::Available { version: Some("W/\"0123456789ABCDEF0123456789ABCDEF\"".into()) };
    db.set_annotations_found(vod.id, &seen).unwrap();
    let offer = db.annotations_offer(vod.id).unwrap();
    assert_eq!(
        offer,
        Offer { available: Availability::Available, up_to_date: true, local_transcript: false, newer: false }
    );
    assert!(!db.vod(vod.id).unwrap().unwrap().annotations_newer);
    // Another file is still newer.
    let other = Found::Available { version: Some("W/\"fedcba9876543210fedcba9876543210\"".into()) };
    db.set_annotations_found(vod.id, &other).unwrap();
    assert!(db.annotations_offer(vod.id).unwrap().newer);
    assert!(db.vod(vod.id).unwrap().unwrap().annotations_newer);
}

#[test]
fn a_transcript_made_here_is_told_from_an_imported_one() {
    let db = Db::open(std::path::Path::new(":memory:")).unwrap();
    let (vod, _) = db.add_vod(&crate::edits::tests::info("abc")).unwrap();
    db.conn
        .execute("INSERT INTO segments (vod_id, start, end, text, words) VALUES (?1, 0, 1, 'hi', '[]')", [vod.id])
        .unwrap();
    db.insert_done(vod.id, 0.0, None, Some(crate::model::CPU_MODEL.id)).unwrap();
    assert!(db.annotations_offer(vod.id).unwrap().local_transcript);
    db.import_annotations(&file("youtube", "abc"), None).unwrap();
    assert!(!db.annotations_offer(vod.id).unwrap().local_transcript, "replaced by the import's");
}

#[test]
fn transcribed_here_after_the_import_it_no_longer_has_the_latest() {
    let db = Db::open(std::path::Path::new(":memory:")).unwrap();
    let (vod, _) = db.import_annotations(&file("youtube", "abcdefghijk"), None).unwrap();
    db.set_annotations_imported(vod.id, Some("v1")).unwrap();
    assert!(db.annotations_offer(vod.id).unwrap().up_to_date);
    // Transcribe again (a part of it, or all): the lines there are this computer's now.
    db.insert_done(vod.id, 0.0, Some(30.0), Some(crate::model::CPU_MODEL.id)).unwrap();
    let offer = db.annotations_offer(vod.id).unwrap();
    // Not "the latest already" with Replace anyway and no word of the transcript it replaces.
    assert_eq!(
        offer,
        Offer { available: Availability::Available, up_to_date: false, local_transcript: true, newer: false }
    );
}
