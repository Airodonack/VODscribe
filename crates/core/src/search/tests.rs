//! The evaluator's own: the word looked up first, and the ways it passes
//! work over that must find what the long way finds, with the switches the
//! code reads to go the long way. The specs of what a search finds are at
//! its seam, `Db::search`, in db/tests/search.rs.

use super::*;
use crate::chat::{ChatMessage, ChatPart, Kind};
use crate::transcript::Segment;
use std::path::Path;

thread_local! {
    /// Every window read, none passed over: what `may_match` must agree with.
    pub(super) static NO_SHORTCUT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// The exclusions looked for in each window afresh, as they were till
    /// 0.7.2: what `Stream::look_through` must agree with.
    pub(super) static EACH_WINDOW: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// `COMMON`, for a small library to look phrases up whole, or a large one not to.
    pub(super) static COMMON_FROM: std::cell::Cell<i64> = const { std::cell::Cell::new(COMMON) };
}

/// An empty library in memory, for the search specs here and in
/// db/tests/search.rs.
pub(crate) fn library() -> Db {
    Db::open(Path::new(":memory:")).unwrap()
}

/// A VOD of a site, `id`, an hour long, streamed on `channel`.
pub(crate) fn vod(db: &Db, id: &str, channel: &str) -> i64 {
    crate::testkit::library::add_site_vod_of(db, "twitch", id, id, 3600.0, Some(channel)).id
}

/// A line of `text` from `start`, a word every 0.3 s, each 0.25 s long, as
/// the website's demo search says its lines (search.test.mjs).
pub(crate) fn say(db: &mut Db, vod: i64, start: f64, text: &str) {
    crate::testkit::library::says(db, vod, crate::testkit::library::spoken(start, text, 0.3, 0.25));
}

/// The anchor, the word a search looks up first, is the pieces' rarest
/// whole word, by how many lines the index has it in; the word being
/// typed only if it's the only one (decided for 0.6.0: the word looked up
/// first is the rarest whole word of all the pieces, by the index's own
/// counts, the prefix being typed only if it is the only word; search.rs,
/// the doc comment of `Db::anchor`; db.rs `MIGRATE_V28`: "search by who and
/// by the rarest word").
/// The function is the spec: which word comes first changes how quick a
/// search is, never what it finds.
#[test]
fn the_rarest_word_is_looked_up() {
    let mut db = library();
    let v = vod(&db, "a", "s");
    for i in 0..20 {
        say(&mut db, v, i as f64 * 30.0, if i == 7 { "the the zebra" } else { "the the the" });
    }
    let pieces = |q: &str| crate::query::parse(q).unwrap().conjunctions().unwrap().remove(0).pieces;
    let anchor = |q: &str| db.anchor(&pieces(q)).unwrap().map(|a| (a.term, a.prefix));
    assert_eq!(anchor("the zebra the"), Some(("zebra".into(), false)));
    assert_eq!(anchor("the zeb"), Some(("the".into(), false)), "not the word being typed");
    assert_eq!(anchor("zeb"), Some(("zeb".into(), true)), "unless it's the only one");
    assert_eq!(anchor("the \"okapi\""), None, "a word in no line");
    let found = db.search("the zeb", &SearchFilter::default(), 500).unwrap();
    assert_eq!(found.hits[0].time, 210.3);
}

/// The windows passed over unread find what reading every one finds, on
/// random lines and queries (search.rs, the doc comment of
/// `Stream::may_match`: "Whether the window ... could hold a match";
/// decided for 0.6.0: the lines around each line the anchor is in are read
/// and matched word by word).
#[test]
fn passing_windows_over_never_loses_a_match() {
    const WORDS: [&str; 6] = ["ah", "be", "cee", "dee", "eh", "eff"];
    let mut seed: u64 = 7;
    let mut next = move |n: usize| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (seed >> 33) as usize % n
    };
    let mut db = library();
    for v in 0..3 {
        let id = vod(&db, &format!("v{v}"), "s");
        let mut t = 0.0;
        for _ in 0..300 {
            let text = match next(10) {
                0 => "…".to_string(),
                _ => (0..1 + next(5)).map(|_| WORDS[next(WORDS.len())]).collect::<Vec<_>>().join(" "),
            };
            say(&mut db, id, t, &text);
            t += 0.5 + next(12) as f64 * 0.5 + text.split(' ').count() as f64 * 0.3;
        }
    }
    let shown = |r: &SearchResults| -> Vec<String> {
        r.hits
            .iter()
            .map(|h| format!("{} {} {} {} {:?} {}", h.vod_id, h.time, h.end, h.lines, h.fit, marked_parts(h)))
            .collect()
    };
    let mut found = 0;
    for _ in 0..300 {
        let mut q = Vec::new();
        for _ in 0..1 + next(3) {
            let phrase: Vec<&str> = (0..1 + next(3)).map(|_| WORDS[next(WORDS.len())]).collect();
            q.push(match next(4) {
                0 => format!("\"{}\"", phrase.join(" ")),
                1 => format!("-{}", phrase[0]),
                _ => format!("{} AND", phrase.join(" ")),
            });
        }
        // Half end in a word, which is then a prefix being typed.
        let q = q.join(" ").trim_end_matches(" AND").to_string();
        let q = if next(2) == 0 { format!("{q} within:{}", 3 + next(20)) } else { q };
        let quick = db.search(&q, &SearchFilter::default(), 10_000).unwrap();
        NO_SHORTCUT.set(true);
        let every = db.search(&q, &SearchFilter::default(), 10_000).unwrap();
        NO_SHORTCUT.set(false);
        assert_eq!(shown(&quick), shown(&every), "{q}");
        found += every.hits.len();
    }
    assert!(found > 1000, "the queries find things: {found}");
}

/// The exclusions found once per stretch of lines (`Stream::look_through`)
/// leave out what looking in each window afresh did, on a library of
/// lines with and without words: minus words and phrases, small windows
/// and the widest, with phrases common to most lines, with a name alone,
/// with a time (CHANGELOG.md, 0.7.2: "Searches leaving words out are
/// quicker.", what they find kept; its budget is the e2e perf-library's).
#[test]
fn exclusions_found_once_leave_out_what_each_window_did() {
    const WORDS: [&str; 6] = ["ah", "be", "cee", "dee", "eh", "eff"];
    let mut seed: u64 = 11;
    let mut next = move |n: usize| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (seed >> 33) as usize % n
    };
    let mut db = library();
    for v in 0..3 {
        let id = vod(&db, &format!("v{v}"), if v == 0 { "streamer" } else { "other" });
        let mut t = 0.0;
        for _ in 0..300 {
            let text = match next(10) {
                0 => "…".to_string(),
                _ => (0..1 + next(5)).map(|_| WORDS[next(WORDS.len())]).collect::<Vec<_>>().join(" "),
            };
            say(&mut db, id, t, &text);
            t += 0.5 + next(30) as f64 * 0.5 + text.split(' ').count() as f64 * 0.3;
        }
    }
    let shown = |r: &SearchResults| -> Vec<String> {
        r.hits
            .iter()
            .map(|h| format!("{} {} {} {} {:?} {}", h.vod_id, h.time, h.end, h.lines, h.fit, marked_parts(h)))
            .collect()
    };
    let mut queries: Vec<String> = [
        "ah be cee",
        "ah be cee within:1h",
        "\"ah\" \"be\" within:1h",
        "ah -be",
        "ah -be within:1h",
        "ah be -cee",
        "\"ah\" \"dee\" -\"be cee\" within:30",
        "ah -\"be cee dee\" within:2",
        "eff OR dee -ah",
        "from:streamer -ah",
        "from:streamer in:audio -ah within:1h",
        "from:streamer in:audio -\"eh eff\" -cee within:10",
        "after:5:00 in:audio -be",
        "after:5:00 in:audio -be -cee -dee within:1",
    ]
    .map(String::from)
    .to_vec();
    for _ in 0..200 {
        let minus: Vec<String> = (0..1 + next(2))
            .map(|_| {
                let phrase: Vec<&str> = (0..1 + next(3)).map(|_| WORDS[next(WORDS.len())]).collect();
                if phrase.len() == 1 { format!("-{}", phrase[0]) } else { format!("-\"{}\"", phrase.join(" ")) }
            })
            .collect();
        let find = match next(4) {
            0 => "from:streamer in:audio".to_string(),
            _ => (0..1 + next(3)).map(|_| WORDS[next(WORDS.len())]).collect::<Vec<_>>().join(" "),
        };
        let within = [3, 10, 40, 600, 3600][next(5)];
        queries.push(format!("{find} {} within:{within}", minus.join(" ")));
    }
    let mut found = 0;
    for q in &queries {
        let once = db.search(q, &SearchFilter::default(), 10_000).unwrap();
        EACH_WINDOW.set(true);
        let each = db.search(q, &SearchFilter::default(), 10_000).unwrap();
        EACH_WINDOW.set(false);
        assert_eq!(once.query.error, None, "{q}");
        assert_eq!(shown(&once), shown(&each), "{q}");
        found += each.hits.len();
    }
    assert!(found > 1000, "the queries find things: {found}");
}

/// Numbers from 0 to below the one asked for, the same on every run.
fn numbers(mut seed: u64) -> impl FnMut(usize) -> usize {
    move |n| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (seed >> 33) as usize % n
    }
}

/// A search's hits as all of them that's shown, and whether there were more.
fn shown(r: &SearchResults) -> (Vec<String>, bool) {
    let hits =
        r.hits.iter().map(|h| format!("{} {} {} {} {:?} {}", h.vod_id, h.time, h.end, h.lines, h.fit, marked_parts(h)));
    (hits.collect(), r.truncated)
}

/// Phrases of common words looked up whole (`phrase_ends`) find what reading
/// around their rarest word does, line for line and however few are asked
/// for: over lines of a word or none, a word repeated in the phrase, the last
/// one being typed, a minus, a time, and in an imported transcript, whose
/// lines' text needn't be their words (search.rs, the module doc: "each
/// phrase contiguous in the stream (across any number of lines)").
#[test]
fn common_phrases_looked_up_whole_find_what_their_rarest_word_does() {
    const WORDS: [&str; 6] = ["ah", "be", "cee", "dee", "eh", "eff"];
    let mut next = numbers(23);
    let mut db = library();
    for v in 0..4 {
        let id = vod(&db, &format!("v{v}"), if v == 1 { "streamer" } else { "other" });
        let mut t = 0.0;
        for _ in 0..300 {
            // Mostly the first words, so that phrases of them are found often.
            let few = 2 + next(5);
            let text = match next(8) {
                0 => "…".to_string(),
                _ => (0..1 + next(5)).map(|_| WORDS[next(few)]).collect::<Vec<_>>().join(" "),
            };
            if v == 2 && next(4) == 0 {
                // As a file can have it: said otherwise than its text.
                let mut line = crate::testkit::library::line(crate::testkit::library::spoken(t, &text, 0.3, 0.25));
                line.text = format!("Um, {} be", line.text);
                db.insert_segments(id, &[line]).unwrap();
            } else {
                say(&mut db, id, t, &text);
            }
            t += 0.5 + next(12) as f64 * 0.5 + text.split(' ').count() as f64 * 0.3;
        }
        if v == 2 {
            db.conn
                .execute(
                    "INSERT INTO vod_annotations (vod_id, cast_members, activity, imported_at) VALUES (?1, '[]', '[]', 0)",
                    [id],
                )
                .unwrap();
        }
    }
    let mut found = 0;
    for _ in 0..200 {
        let few = 2 + next(5);
        let phrase = (0..2 + next(5)).map(|_| WORDS[next(few)]).collect::<Vec<_>>().join(" ");
        let mut q = match next(3) {
            0 => format!("\"{phrase}\""),
            _ => phrase,
        };
        match next(6) {
            0 => q += &format!(" -{}", WORDS[next(WORDS.len())]),
            1 => q += " after:3:00 before:15:00",
            2 => q += " from:streamer",
            _ => {}
        }
        if next(2) == 0 {
            q += &format!(" within:{}", 1 + next(20));
        }
        for limit in [1, 4, 30, 10_000] {
            COMMON_FROM.set(0);
            let whole = db.search(&q, &SearchFilter::default(), limit).unwrap();
            COMMON_FROM.set(i64::MAX);
            let around = db.search(&q, &SearchFilter::default(), limit).unwrap();
            COMMON_FROM.set(COMMON);
            assert_eq!(whole.query.error, None, "{q}");
            assert_eq!(shown(&whole), shown(&around), "{q}, the first {limit}");
            found += around.hits.len();
        }
    }
    assert!(found > 1000, "the queries find things: {found}");
}

/// Words found apart are the best match there is through each place of the
/// word looked up: of every way to give each word typed a word of its own,
/// within the window and none a match has already, one near and in the order
/// typed if there is any, else a near one, and the tightest of those. Tried
/// way by way on short random VODs, with windows below and above the usual
/// one, some of lines that overlap, in a window with all of them (search.rs,
/// the doc comment of `Stream::apart`: "near each other (`DEFAULT_WITHIN`),
/// the tightest in the order typed, else the tightest in any; else the
/// tightest in the rest of a wider window").
#[test]
fn words_apart_are_the_best_of_every_way_to_take_them() {
    const WORDS: [&str; 6] = ["go", "gone", "nice", "don't", "you", "…"];
    /// The best fit and least span of the ways to add to `set` one of the
    /// occurrences `found` has for each of `pieces` it's without.
    fn every(
        (stream, places, pieces): (&Stream, &[Place], &[Piece]),
        found: &[Vec<Range<usize>>],
        set: &mut Vec<Range<usize>>,
        best: &mut Option<(Fit, f64)>,
        (at, within): (Place, f64),
    ) {
        let Some(occurrences) = found.get(set.len()) else {
            let (start, end) = stream.extent(places, set);
            let span = end - start;
            if span > within + HAIR || !set.iter().any(|r| places[r.clone()].contains(&at)) {
                return;
            }
            let ordered = (1..set.len()).all(|i| !pieces[i].follows || set[i - 1].end <= set[i].start);
            let fit = if span > DEFAULT_WITHIN + HAIR {
                Fit::Far
            } else if ordered {
                Fit::InOrder
            } else {
                Fit::AnyOrder
            };
            if best.is_none_or(|(f, least)| fit < f || (fit == f && span < least)) {
                *best = Some((fit, span));
            }
            return;
        };
        for r in occurrences {
            if !set.iter().any(|other| stream.share(places, other, r)) {
                set.push(r.clone());
                every((stream, places, pieces), found, set, best, (at, within));
                set.pop();
            }
        }
    }
    let mut next = numbers(41);
    let mut db = library();
    // How many fit each way, and aren't there.
    let mut seen = [0; 4];
    for v in 0..60 {
        let id = vod(&db, &format!("v{v}"), "s");
        let overlap = v % 3 == 0;
        let mut t = 0.0;
        for _ in 0..9 {
            let text = (0..1 + next(4)).map(|_| WORDS[next(WORDS.len())]).collect::<Vec<_>>().join(" ");
            say(&mut db, id, t, &text);
            t += if overlap { next(9) as f64 * 0.1 } else { 1.5 + next(16) as f64 * 0.7 };
        }
        let mut stream = Stream::new(id, 0);
        stream.cover(&db, -1.0, 1000.0).unwrap();
        let lines = 0..stream.lines.len();
        stream.read_lines(&db, lines.clone()).unwrap();
        let all = stream.places(-1.0, 1000.0, &lines);
        for _ in 0..6 {
            let mut typed = (0..2 + next(2)).map(|_| WORDS[next(5)]).collect::<Vec<_>>().join(" ");
            if next(3) == 0 {
                typed += &format!(" \"{}\"", WORDS[next(5)]);
            }
            let c = crate::query::parse(&typed).unwrap().words_apart().unwrap().remove(0);
            let Some(anchor) = db.anchor(&c.pieces).unwrap() else { continue };
            let within = [2.0, 8.0, 30.0, 100.0][if overlap { 2 } else { next(4) }];
            // A word some match has.
            let (l, w) = all[next(all.len())];
            let taken = Taken::from([(stream.lines[l].id, stream.lines[l].terms[w].1)]);
            let mut found: Vec<Vec<Range<usize>>> = c.pieces.iter().map(|p| stream.occurrences(&all, p)).collect();
            for occurrences in &mut found {
                occurrences.retain(|r| {
                    all[r.clone()].iter().all(|&(l, t)| {
                        let line = &stream.lines[l];
                        !taken.contains(&(line.id, line.terms[t].1))
                    })
                });
            }
            for &at in all.iter().filter(|&&at| stream.term(at) == anchor.term) {
                let mut best = None;
                every((&stream, &all[..], &c.pieces[..]), &found, &mut Vec::new(), &mut best, (at, within));
                let got = stream.apart(at, &c, within, &lines, &taken).map(|b| {
                    let (start, end) = stream.extent(&b.places, &b.set);
                    (b.fit, end - start)
                });
                let about = format!("{typed} within {within} at {at:?} of VOD {v}: {got:?}, of every way {best:?}");
                match (got, best) {
                    (Some((fit, span)), Some((best_fit, least))) => {
                        assert!(fit == best_fit && (span - least).abs() < 1e-6, "{about}");
                        seen[fit as usize - 1] += 1;
                    }
                    (None, None) => seen[3] += 1,
                    _ => panic!("{about}"),
                }
            }
        }
    }
    assert!(seen.iter().all(|&n| n > 50), "{seen:?}");
}

/// Only a phrase alone, its rarest word in many lines, is looked up whole
/// (search.rs, the doc comments of `COMMON` and `MOST_ENDS`). The function
/// is the spec, as for `the_rarest_word_is_looked_up`.
#[test]
fn a_phrase_is_looked_up_whole_when_all_its_words_are_common() {
    let pieces = |q: &str| crate::query::parse(q).unwrap().conjunctions().unwrap().remove(0).pieces;
    let whole = |q: &str, lines: i64| {
        let pieces = pieces(q);
        let anchor = Anchor { term: pieces[0].terms[0].clone(), prefix: false, lines };
        common_phrase(&pieces, &anchor).map(phrase_ends)
    };
    let ends = "\"you know what\"* OR ^\"know what\"* OR ^\"what\"*";
    assert_eq!(whole("you know what", COMMON + 1).as_deref(), Some(ends));
    assert_eq!(whole("\"you know\"", COMMON + 1).as_deref(), Some("\"you know\" OR ^\"know\""));
    assert_eq!(whole("you know what", COMMON), None, "a rare enough word");
    assert_eq!(whole("\"you\"", COMMON + 1), None, "a word alone");
    assert_eq!(whole("\"you know\" \"what\"", COMMON + 1), None, "two pieces");
    assert_eq!(whole("a b c d e f g h i j k", COMMON + 1), None, "a long one");
}

/// Names alone with a minus list each line without the word in the window
/// around it, as the lines are listed without the minus: checked word by
/// word against what was said (search.rs, the doc comment of
/// `Stream::excluded`: "the match widened equally on both sides to the
/// window's full size").
#[test]
fn a_minus_leaves_the_other_lines_listed_as_they_were() {
    const WORDS: [&str; 5] = ["ah", "be", "cee", "dee", "eh"];
    let mut next = numbers(31);
    let mut db = library();
    let v = vod(&db, "a", "streamer");
    let mut said: Vec<Word> = Vec::new();
    let mut t = 0.0;
    for _ in 0..300 {
        let text = (0..1 + next(5)).map(|_| WORDS[next(WORDS.len())]).collect::<Vec<_>>().join(" ");
        let words = crate::testkit::library::spoken(t, &text, 0.3, 0.25);
        say(&mut db, v, t, &text);
        // To the millionth, so that no word is just at a window's edge.
        t = words[words.len() - 1].end + 0.5 + next(20_000_000) as f64 / 1e6;
        said.extend(words);
    }
    let all = find_all(&db, "from:streamer");
    assert_eq!(all.hits.len(), 300);
    for (minus, within) in [("ah", 1), ("ah", 10), ("be", 25), ("eh", 60), ("dee", 3600)] {
        let left = find_all(&db, &format!("from:streamer -{minus} within:{within}"));
        let half = within as f64 / 2.0;
        let clear = |h: &&SearchHit| {
            let centre = (h.time + h.end) / 2.0;
            !said.iter().any(|w| w.text == minus && w.end >= centre - half && w.start <= centre + half)
        };
        let expected: Vec<String> = all.hits.iter().filter(clear).map(|h| format!("{h:?}")).collect();
        let listed: Vec<String> = left.hits.iter().map(|h| format!("{h:?}")).collect();
        assert_eq!(listed, expected, "-{minus} within:{within}");
    }
}

fn find_all(db: &Db, query: &str) -> SearchResults {
    db.search(query, &SearchFilter::default(), 10_000).unwrap()
}

fn marked_parts(h: &SearchHit) -> String {
    h.parts.iter().map(|p| if p.hit { format!("[{}]", p.text) } else { p.text.clone() }).collect()
}

/// The cases timed, as (what, query): the e2e perf pass's three, and
/// what this search adds. The library has no "i" or "mean", so the
/// all-common phrase is one of its own common words.
const BENCHMARK: [(&str, &str); 22] = [
    ("one line a VOD", "tranquility base relay"),
    ("many lines", "chat"),
    ("none", "zyzzyva"),
    ("all-common phrase", "you know what"),
    ("all-common word pair", "the game"),
    ("three-line phrase", "eagle has landed safely"),
    ("words apart, one rare", "relay chat"),
    ("words apart, all common", "game chat the"),
    ("words apart, all common, widest window", "game chat the within:1h"),
    ("prefix, the only word", "cha"),
    ("prefix after words", "tranquility base rel"),
    ("quoted, any order", "\"relay\" \"tranquility\""),
    ("from: a chatter", "from:viewer7"),
    ("from: a chatter, a word", "from:viewer7 good"),
    ("from: a streamer, a phrase", "from:streamer_a tranquility base"),
    // A name alone: a scan of their lines and messages, no word to look up.
    ("from: a streamer alone", "from:streamer_a"),
    ("from: a streamer alone, late", "from:streamer_a after:1:50:00"),
    ("from: two names", "from:streamer_b,viewer7"),
    ("from: a streamer alone, -word", "from:streamer_a -the"),
    // The minus, an hour either way, leaves out every line, so the scan
    // reads all of the channel's: the slowest a name alone can be.
    ("from: a streamer alone, -word everywhere", "from:streamer_a in:audio -the within:1h"),
    ("-word", "chat -the"),
    // The widest window (MOST_WITHIN) over common words, the slowest a
    // search can be: about 1.4 s on 10 VODs of 10 hours (grown with
    // `hours: 10`), where within:3h took 15 s and within:10h over a minute.
    ("widest window, common words", "\"the\" \"a\" \"game\" within:1h"),
];

/// Times `BENCHMARK` on a large synthetic library, never a real one: a
/// copy of tests/e2e/fixtures/library-0.5.0.sqlite grown by
/// tests/e2e/fixtures/large-library.mjs (`grow(file, { vods: 60, hours: 2 })`,
/// as scenarios/search-large.mjs does), then
///   VODSCRIBE_SEARCH_BENCH=<file> cargo test --release -p vodscribe-core search_benchmark -- --ignored --nocapture
/// The first run adds what the grown library lacks: a phrase over three
/// lines in each VOD, channels, and chat from 200 chatters.
#[test]
#[ignore = "needs a library grown by tests/e2e/fixtures/large-library.mjs"]
fn search_benchmark() {
    let path = std::env::var("VODSCRIBE_SEARCH_BENCH").expect("VODSCRIBE_SEARCH_BENCH: the grown library");
    let mut db = Db::open(Path::new(&path)).unwrap();
    plant(&mut db);
    drop(db);
    let db = Db::open(Path::new(&path)).unwrap();
    println!("| case | query | hits | ms (median of 7) | slowest |");
    println!("|---|---|---|---|---|");
    for (what, query) in BENCHMARK {
        let r = db.search(query, &SearchFilter::default(), 500).unwrap();
        assert_eq!(r.query.error, None, "{query}");
        let mut times: Vec<f64> = (0..7)
            .map(|_| {
                let started = std::time::Instant::now();
                db.search(query, &SearchFilter::default(), 500).unwrap();
                started.elapsed().as_secs_f64() * 1000.0
            })
            .collect();
        times.sort_by(f64::total_cmp);
        let hits = format!("{}{}", r.hits.len(), if r.truncated { "+" } else { "" });
        println!("| {what} | `{query}` | {hits} | {:.1} | {:.1} |", times[3], times[6]);
    }
}

/// Times the searches a minus with a wide window, a phrase of common words
/// and words apart make slow, on a library made here: 60 VODs of 1800 lines,
/// 108,000 in all, in memory; first the matches as typed alone, which show
/// first (`search_exact`), then all of them. Each row ends with a sum of all
/// it found, so that runs of two versions show whether they found the same.
///   cargo test --release -p vodscribe-core common_words_benchmark -- --ignored --nocapture
#[test]
#[ignore = "a benchmark"]
fn common_words_benchmark() {
    use std::hash::{Hash, Hasher};
    const WORDS: [&str; 40] = [
        "you", "know", "what", "the", "game", "a", "and", "to", "it", "that", "is", "of", "in", "this", "for", "on",
        "we", "so", "not", "just", "like", "have", "can", "there", "they", "do", "all", "if", "up", "out", "get", "go",
        "yeah", "right", "now", "one", "here", "think", "okay", "chat",
    ];
    let mut seed: u64 = 1969;
    let mut next = move |n: usize| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (seed >> 33) as usize % n
    };
    let mut db = library();
    for v in 0..60 {
        let id = vod(&db, &format!("v{v}"), if v % 2 == 0 { "streamer_a" } else { "streamer_b" });
        let lines: Vec<Segment> = (0..1800)
            .map(|i| {
                let start = i as f64 * 4.0;
                let mut said: Vec<&str> = (0..6 + next(8)).map(|_| WORDS[next(WORDS.len())]).collect();
                // Said about once in three hours, and once a VOD.
                if next(2700) == 0 {
                    said.push("frick");
                }
                if i == 900 {
                    said.extend(["tranquility", "base"]);
                }
                let step = 3.6 / said.len() as f64;
                let words: Vec<Word> = said
                    .iter()
                    .enumerate()
                    .map(|(w, text)| {
                        let start = start + w as f64 * step;
                        Word { text: text.to_string(), start, end: start + step }
                    })
                    .collect();
                Segment { start, end: start + 3.6, text: said.join(" "), words }
            })
            .collect();
        db.insert_segments(id, &lines).unwrap();
    }
    println!("| query | as typed | ms (median of 7) | all | ms (median of 7) | slowest | found |");
    println!("|---|---|---|---|---|---|---|");
    for query in [
        // A minus with a wide window: first what this is for, then the usual one.
        "from:streamer_a in:audio -the within:1h",
        "chat -the within:1h",
        "from:streamer_a in:audio -frick within:1h",
        "chat -the",
        // Phrases of common words alone.
        "you know what",
        "\"you know what\"",
        "you know what the game",
        "the game",
        "the game -chat",
        "you know what the game is",
        // Several pieces with a minus.
        "\"you know\" \"what\" -frick",
        "\"chat\" \"game\" -the",
        "\"tranquility\" \"game\" \"chat\" -the within:1h",
        "\"chat\" \"game\" -frick within:1h",
        // Words apart: one rare, all common, a word twice, many, in no order
        // typed often, with a minus, and in the widest window.
        "tranquility chat",
        "frick game",
        "game chat okay",
        "chat chat",
        "okay so you know what the game is not",
        "chat game right -frick",
        "chat game okay within:1h",
        // Half typed, after a common word, and two rare ones an hour apart.
        "the ga",
        "you kn",
        "frick tranquility within:1h",
        "frick chat okay within:1h",
        // As they were.
        "chat",
        "tranquility base",
        "\"chat\" \"game\"",
    ] {
        let (mut first, mut times) = (Vec::new(), Vec::new());
        let mut sum = std::hash::DefaultHasher::new();
        let (mut typed, mut hits) = (String::new(), String::new());
        let counted = |r: &SearchResults| format!("{}{}", r.hits.len(), if r.truncated { "+" } else { "" });
        for run in 0..7 {
            let started = std::time::Instant::now();
            let r = db.search_exact(query, &SearchFilter::default(), 500).unwrap();
            first.push(started.elapsed().as_secs_f64() * 1000.0);
            typed = counted(&r);
            let started = std::time::Instant::now();
            let r = db.search(query, &SearchFilter::default(), 500).unwrap();
            times.push(started.elapsed().as_secs_f64() * 1000.0);
            assert_eq!(r.query.error, None, "{query}");
            if run == 0 {
                hits = counted(&r);
                format!("{:?}", r.hits).hash(&mut sum);
            }
        }
        first.sort_by(f64::total_cmp);
        times.sort_by(f64::total_cmp);
        let (first, all, slowest) = (first[3], times[3], times[6]);
        println!("| `{query}` | {typed} | {first:.1} | {hits} | {all:.1} | {slowest:.1} | {:016x} |", sum.finish());
    }
}

/// What `search_benchmark` needs that the grown library lacks, added once.
fn plant(db: &mut Db) {
    let grown: Vec<i64> = {
        let mut stmt = db.conn.prepare("SELECT id FROM vods WHERE title LIKE 'Long stream %' ORDER BY id").unwrap();
        stmt.query_map([], |r| r.get(0)).unwrap().map(|r| r.unwrap()).collect()
    };
    assert!(grown.len() >= 10, "not a library grown by large-library.mjs");
    if db.conn.query_row("SELECT count(*) FROM chat", [], |r| r.get::<_, i64>(0)).unwrap() > 0 {
        return;
    }
    const WORDS: [&str; 12] = ["good", "nice", "lol", "gg", "the", "play", "wow", "chat", "what", "yes", "no", "hi"];
    let mut seed: u64 = 1969;
    let mut next = move |n: usize| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (seed >> 33) as usize % n
    };
    for (n, &vod) in grown.iter().enumerate() {
        let channel = if n % 2 == 0 { "streamer_a" } else { "streamer_b" };
        db.conn.execute("UPDATE vods SET channel = ?2 WHERE id = ?1", params![vod, channel]).unwrap();
        // "… eagle / has landed / safely …" over the lines at 1000, 1004 and 1008 s.
        let mut lines = Vec::new();
        for (start, words) in
            [(1000.0, vec![(-1, "eagle")]), (1004.0, vec![(0, "has"), (1, "landed")]), (1008.0, vec![(0, "safely")])]
        {
            let (id, end, json): (i64, f64, String) = db
                .conn
                .query_row(
                    "SELECT id, end, words FROM segments WHERE vod_id = ?1 AND start = ?2",
                    params![vod, start],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .unwrap();
            let mut said: Vec<Word> = serde_json::from_str(&json).unwrap();
            if start == 1004.0 {
                said.truncate(2);
            }
            for (i, text) in words {
                let i = if i < 0 { said.len() - 1 } else { i as usize };
                said[i].text = text.into();
            }
            db.conn.execute("DELETE FROM segments WHERE id = ?1", [id]).unwrap();
            let text = said.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" ");
            lines.push(Segment { start, end, text, words: said });
        }
        db.insert_segments(vod, &lines).unwrap();
        let messages: Vec<ChatMessage> = (0..1440)
            .map(|i| ChatMessage {
                time: i as f64 * 5.0,
                author: format!("viewer{}", next(200)),
                color: None,
                parts: vec![ChatPart::Text {
                    text: (0..1 + next(6)).map(|_| WORDS[next(WORDS.len())]).collect::<Vec<_>>().join(" "),
                }],
                kind: Kind::Message,
                amount: None,
                event_time: None,
                at: None,
            })
            .collect();
        db.add_chat(vod, &messages, &[]).unwrap();
    }
}
