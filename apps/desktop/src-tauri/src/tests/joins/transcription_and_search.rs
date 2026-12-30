//! Transcription and search together: what a transcription has written is
//! what a search finds, while it's written, once it's replaced, and where
//! nothing is transcribed. Each asks and searches through the commands as
//! the page calls them, on the app's own queue with the transcription worker
//! faked. What a request writes is the transcription's own spec
//! (vods/tests/transcribing.rs, worker/tests.rs), what matches is search's
//! (core db/tests/search.rs), and the words the page shows for an empty
//! search are transcribe-stretch.mjs's.

use serde_json::{Value, json};
use vodscribe_core::db::Status;
use vodscribe_core::stretches::Transcribed;
use vodscribe_core::testkit::{Gate, eventually};

use super::hears;
use crate::testkit::TestApp;

/// The app with the transcription worker faked, each file saying `words`,
/// (second, text) each.
fn hearing(words: &[(f64, &str)]) -> TestApp {
    let app = TestApp::new();
    hears(&app, words);
    app
}

/// A file on this computer, ten minutes long, added: its id.
fn ten_minutes(app: &TestApp, name: &str) -> i64 {
    app.add_video_file(name, 600.0).id
}

/// Transcribe asked for `start`..`end` of VOD `vod` (`end` None: to its end).
fn ask(app: &TestApp, vod: i64, start: f64, end: Option<f64>) {
    app.invoke("transcribe_stretch", json!({ "vodId": vod, "start": start, "end": end })).unwrap();
}

/// Waits till the worker is held at `gate` in VOD `vod`'s request, the
/// request's first minute written.
fn held(app: &TestApp, vod: i64, gate: &Gate) {
    gate.reached();
    eventually("its first minute written", || app.db().requests(vod).unwrap().iter().any(|s| s.reached.is_some()));
}

/// Waits till nothing asked of VOD `vod` waits or runs.
fn settled(app: &TestApp, vod: i64) {
    eventually("transcribed", || !crate::vods::busy(app.db().vod(vod).unwrap().unwrap().status));
}

/// VOD `vod`'s row, as the page has it (`list_vods`).
fn row(app: &TestApp, vod: i64) -> Value {
    let rows = app.invoke("list_vods", json!({})).unwrap();
    rows.as_array().unwrap().iter().find(|row| row["id"] == vod).expect("its row").clone()
}

/// The matches the search box finds for `query`, in VOD `vod` or in all.
fn hits(app: &TestApp, query: &str, vod: Option<i64>) -> Vec<Value> {
    let found = app.invoke("search", json!({ "query": query, "filter": { "vodId": vod } })).unwrap();
    assert_eq!(found["query"]["error"], Value::Null, "{query}");
    found["hits"].as_array().unwrap().clone()
}

/// The lines `hits` finds, each as it shows.
fn found(app: &TestApp, query: &str, vod: Option<i64>) -> Vec<String> {
    let text = |hit: &Value| {
        let parts = hit["parts"].as_array().unwrap();
        parts.iter().map(|part| part["text"].as_str().unwrap()).collect::<String>()
    };
    hits(app, query, vod).iter().map(text).collect()
}

/// Lines are found as they come (CHANGELOG.md, 0.3.0: "Transcripts fill in
/// steadily while they're made"; core stretches.rs's module doc: "The lines
/// themselves stay in `segments`, by time, so search, captions and clips
/// read them as before"). Held after its first minute, a transcription's
/// first line is found, in its VOD and across all, and the rest once it's
/// there. The row says by then that some of it is transcribed, so a search
/// across all VODs doesn't count it among those whose chat alone was
/// searched (0.6.0: "across all VODs, it says how many aren't transcribed").
#[test]
fn lines_are_found_as_they_come() {
    let app = hearing(&[(10.0, "The Eagle has landed."), (300.0, "One small step.")]);
    let vod = ten_minutes(&app, "Day 3.mp4");
    assert_eq!(found(&app, "eagle", None), Vec::<String>::new());
    assert_eq!(row(&app, vod)["transcribed"], json!(Transcribed::None));
    let gate = Gate::new();
    app.worker().holds(&gate);
    ask(&app, vod, 0.0, None);
    held(&app, vod, &gate);
    for scope in [None, Some(vod)] {
        assert_eq!(found(&app, "eagle", scope), ["The Eagle has landed."], "in {scope:?}");
        assert_eq!(found(&app, "small step", scope), Vec::<String>::new(), "in {scope:?}");
    }
    assert_eq!(row(&app, vod)["transcribed"], json!(Transcribed::Some));
    gate.open();
    settled(&app, vod);
    assert_eq!(found(&app, "eagle", None), ["The Eagle has landed."]);
    assert_eq!(found(&app, "small step", None), ["One small step."]);
}

/// A stretch transcribed again is found by its new lines alone, each once,
/// and what's outside it as before (core stretches.rs `replace_segments`:
/// "in place of the lines that start from `from` to before `to` ... so a
/// stop never leaves both lines or neither").
/// Held after its first minute, the search finds the new line there and the
/// old one still to be replaced, neither twice.
#[test]
fn a_stretch_transcribed_again_is_found_once_by_its_new_lines() {
    let app = hearing(&[(10.0, "The Eagle has landed."), (100.0, "One small step."), (300.0, "We came in peace.")]);
    let vod = ten_minutes(&app, "Day 3.mp4");
    ask(&app, vod, 0.0, None);
    settled(&app, vod);
    hears(&app, &[(10.0, "Our Eagle has landed."), (100.0, "One giant leap."), (300.0, "Not asked for.")]);
    let gate = Gate::new();
    app.worker().holds(&gate);
    ask(&app, vod, 0.0, Some(180.0));
    held(&app, vod, &gate);
    assert_eq!(found(&app, "eagle has landed", None), ["Our Eagle has landed."], "partway");
    assert_eq!(found(&app, "the eagle", None), Vec::<String>::new(), "partway");
    assert_eq!(found(&app, "small step", None), ["One small step."], "still to be replaced");
    gate.open();
    settled(&app, vod);
    assert_eq!(found(&app, "eagle has landed", None), ["Our Eagle has landed."]);
    assert_eq!(found(&app, "one", None), ["One giant leap."], "the line replaced is found still, or the new one twice");
    assert_eq!(found(&app, "came in peace", None), ["We came in peace."], "outside the stretch");
}

/// Stretches asked for apart are one transcript to a search, whichever was
/// transcribed first: a phrase that runs from the end of one into the start
/// of the next is found, over both lines (CHANGELOG.md, 0.6.0: "Search finds
/// phrases across lines"; core search.rs's module doc: "What was said is one
/// stream of timed words per VOD; its lines are only how it's shown"). The
/// later stretch is transcribed first, so its lines are the older ones.
#[test]
fn a_phrase_across_two_stretches_is_found_whichever_was_transcribed_first() {
    // The first line's last word ends at 2:00, where the second begins.
    let app = hearing(&[(118.0, "That's one small step."), (120.0, "For a man.")]);
    let vod = ten_minutes(&app, "Day 3.mp4");
    ask(&app, vod, 120.0, Some(240.0));
    settled(&app, vod);
    assert_eq!(found(&app, "small step for a man", None), Vec::<String>::new());
    ask(&app, vod, 0.0, Some(120.0));
    settled(&app, vod);
    let hits = hits(&app, "small step for a man", None);
    let seen: Vec<_> = hits.iter().map(|hit| (hit["time"].as_f64().unwrap(), hit["lines"].clone())).collect();
    assert_eq!(seen, [(119.0, json!(2))]);
}

/// In a VOD transcribed only in part, a search finds nothing said in the
/// rest, and its row says so for as long as that holds: the page then says
/// that only chat and the transcribed parts were searched, and offers the
/// rest while nothing is asked for (CHANGELOG.md, 0.6.0: "Empty searches say
/// what wasn't searched"; Results.svelte: "With a request waiting or under
/// way, the rest is already asked for, or soon will be"). The rest
/// transcribed, what was said there is found, and the row says all of it is.
#[test]
fn an_empty_search_of_a_part_transcribed_vod_is_told_from_one_of_all_of_it() {
    let app = hearing(&[(150.0, "Said inside it."), (400.0, "Said after it.")]);
    let vod = ten_minutes(&app, "Day 3.mp4");
    let shown = |app: &TestApp| (row(app, vod)["transcribed"].clone(), row(app, vod)["status"].clone());
    ask(&app, vod, 120.0, Some(180.0));
    settled(&app, vod);
    assert_eq!(found(&app, "said inside", Some(vod)), ["Said inside it."]);
    assert_eq!(found(&app, "said after", Some(vod)), Vec::<String>::new());
    assert_eq!(shown(&app), (json!(Transcribed::Some), json!(Status::None)), "the rest isn't offered");
    // Transcribe the rest: a request for each part (stretches.ts `transcribeRest`).
    let gate = Gate::new();
    app.worker().holds(&gate);
    ask(&app, vod, 0.0, Some(120.0));
    ask(&app, vod, 180.0, None);
    held(&app, vod, &gate);
    assert_eq!(found(&app, "said after", Some(vod)), Vec::<String>::new());
    assert_eq!(shown(&app), (json!(Transcribed::Some), json!(Status::Transcribing)), "the rest is offered again");
    gate.open();
    settled(&app, vod);
    assert_eq!(found(&app, "said after", Some(vod)), ["Said after it."]);
    assert_eq!(shown(&app), (json!(Transcribed::All), json!(Status::Done)));
}
