//! Reading a VOD's transcript, and the files it is on this computer; and
//! what plays a site's video where the site has no player of its own: a
//! Twitch clip's video, a Kick VOD's quality levels, asked of the sites'
//! APIs on the kit's network (`TestApp::net`).

use crate::testkit::TestApp;
use crate::testkit::api_ts::answers;
use crate::vods::{Line, SearchResponse};
use serde_json::{Value, json};
use vodscribe_core::chat::{ChatMessage, ChatPart, Kind};
use vodscribe_core::db::{Fit, SearchHit, Source, TextPart};
use vodscribe_core::query::{Key, Node, QueryInfo, Sources};
use vodscribe_core::testkit::Reply;

impl TestApp {
    /// VOD `vod`'s lines as `transcript` answers, as (start, text), for the
    /// whole VOD or from `from` to before `to`.
    fn lines(&self, vod: i64, from: Option<f64>, to: Option<f64>) -> Vec<(f64, String)> {
        let lines = self.invoke("transcript", json!({ "vodId": vod, "from": from, "to": to })).unwrap();
        lines.as_array().unwrap().iter().map(|l| (l["start"].as_f64().unwrap(), text(l))).collect()
    }

    /// `author` writes `messages` messages in VOD `vod`'s chat.
    fn chats(&self, vod: i64, author: &str, messages: usize) {
        let messages: Vec<ChatMessage> = (0..messages)
            .map(|i| ChatMessage {
                time: i as f64,
                author: author.into(),
                color: None,
                parts: vec![ChatPart::Text { text: "hello".into() }],
                kind: Kind::Message,
                amount: None,
                event_time: None,
                at: None,
            })
            .collect();
        self.db().add_chat(vod, &messages, &[]).unwrap();
    }

    /// The names `author_suggestions` gives for `prefix`, with whether each is a channel.
    fn suggested(&self, prefix: &str, vod: Option<i64>) -> Vec<(String, bool)> {
        let names = self.invoke("author_suggestions", json!({ "prefix": prefix, "vodId": vod })).unwrap();
        names.as_array().unwrap().iter().map(|n| (n["name"].as_str().unwrap().into(), n["streamer"] == true)).collect()
    }
}

fn text(line: &Value) -> String {
    line["text"].as_str().unwrap().to_string()
}

/// A VOD with four lines, said at 0, 10, 20 and 30 seconds.
fn four_lines(app: &TestApp) -> i64 {
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    for (at, line) in [(0.0, "one is first"), (10.0, "two is next"), (20.0, "three is after"), (30.0, "four is last")] {
        app.says(vod.id, at, line);
    }
    vod.id
}

fn said(lines: &[(f64, String)]) -> Vec<&str> {
    lines.iter().map(|(_, t)| t.as_str()).collect()
}

/// A VOD's lines are all of them, or with `from`, those starting from it to
/// before `to` (None: on to the end)
/// (vods.rs, the doc comment of `transcript`: "all of them, or with `from`,
/// those starting from it to before `to`").
#[test]
fn a_vods_lines_are_all_of_them_or_those_from_a_moment_to_another() {
    let app = TestApp::new();
    let vod = four_lines(&app);
    assert_eq!(said(&app.lines(vod, None, None)), ["one is first", "two is next", "three is after", "four is last"]);
    assert_eq!(said(&app.lines(vod, Some(10.0), Some(30.0))), ["two is next", "three is after"]);
    assert_eq!(said(&app.lines(vod, Some(20.0), None)), ["three is after", "four is last"]);
    assert_eq!(said(&app.lines(vod, Some(10.0), Some(10.0))), Vec::<&str>::new());
}

/// A file's captions are its lines
/// (vods.rs, the doc comment of `captions`: "VOD `vod_id`'s captions, for
/// the player of a file played here").
#[test]
fn a_files_captions_are_its_lines() {
    let app = TestApp::new();
    let vod = four_lines(&app);
    let captions = app.invoke("captions", json!({ "vodId": vod })).unwrap();
    let captions: Vec<(f64, String)> =
        captions.as_array().unwrap().iter().map(|c| (c["start"].as_f64().unwrap(), text(c))).collect();
    assert_eq!(captions, app.lines(vod, None, None));
    // Off, only whether there are any: "its first line's alone".
    let first = |vod: i64| {
        let first = app.invoke("captions", json!({ "vodId": vod, "all": false })).unwrap();
        first.as_array().unwrap().iter().map(text).collect::<Vec<_>>()
    };
    assert_eq!(first(vod), ["one is first"]);
    assert_eq!(first(app.add_video_file("Day 4.mp4", 60.0).id), Vec::<String>::new());
}

/// `from:` suggests channels first, then the people in chat
/// (CHANGELOG.md, 0.6.0: "The search filter gains Within and From whom.";
/// vods.rs, the doc comment of `author_suggestions`; core search.rs: "the
/// channels of the library's VODs first, then chatters with the most
/// messages"; "(in VOD `vod_id`, if given)").
#[test]
fn from_suggests_channels_first_then_chatters() {
    let app = TestApp::new();
    let vod = app.add_site_vod_of("twitch", "1", "1", 60.0, "Stormy");
    app.chats(vod.id, "stormfan", 3);
    app.chats(vod.id, "stormlover", 5);
    app.chats(vod.id, "elsewhere", 9);
    assert_eq!(
        app.suggested("sto", None),
        [("Stormy".to_string(), true), ("stormlover".to_string(), false), ("stormfan".to_string(), false)]
    );

    // In one VOD, only its own channel and chat.
    let other = app.add_site_vod_of("twitch", "2", "2", 60.0, "Stoneface");
    app.chats(other.id, "stoic", 1);
    assert_eq!(app.suggested("sto", Some(other.id)), [("Stoneface".to_string(), true), ("stoic".to_string(), false)]);
}

/// Show in folder shows a VOD's file by its id, never a path
/// (vods.rs, the doc comment of `show_file`: "Takes the VOD's id, not a
/// path, so the UI can't point it anywhere else").
#[test]
fn show_in_folder_shows_a_vods_file_by_its_id_never_a_path() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    app.invoke("show_file", json!({ "id": vod.id })).unwrap();
    assert_eq!(app.desktop().shown(), [std::path::PathBuf::from(vod.source_path.unwrap())]);

    let elsewhere = app.invoke("show_file", json!({ "id": vod.info.url.clone() }));
    assert!(elsewhere.is_err());
    assert!(app.invoke("show_file", json!({ "id": vod.id + 100 })).is_err());
    assert_eq!(app.desktop().shown().len(), 1);
}

/// Show in folder shows a download as far as it is
/// (vods.rs, the doc comment of `show_file`: "the part of a download so
/// far, as it is"; CHANGELOG.md, 0.7.1 Fixes: "Show in folder works during
/// a download.").
#[test]
fn show_in_folder_shows_a_download_as_far_as_it_is() {
    let app = TestApp::new();
    let vod = app.add_site_vod("twitch", "2901646294", "A stream", 60.0);
    assert!(app.invoke("show_file", json!({ "id": vod.id })).is_err(), "nothing has been downloaded yet");

    let part = app.paths().source_video_stem(vod.id).with_extension("mp4.part");
    std::fs::create_dir_all(part.parent().unwrap()).unwrap();
    std::fs::write(&part, b"the first part").unwrap();
    app.invoke("show_file", json!({ "id": vod.id })).unwrap();
    assert_eq!(app.desktop().shown(), [part]);
}

/// A file the built-in player can't play opens in the system's player, and
/// only a media file does
/// (vods.rs, the doc comment of `open_file`: "Opens a local VOD's file in
/// the system's video player, for formats the built-in player can't play.
/// Takes the VOD's id, not a path"; its comment: "only ever open media files").
#[test]
fn a_file_the_player_cannot_play_opens_in_the_systems_player() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mkv", 60.0);
    app.invoke("open_file", json!({ "id": vod.id })).unwrap();
    assert_eq!(app.desktop().opened(), [std::path::PathBuf::from(vod.source_path.unwrap())]);

    let program = app.add_file("setup.exe", &vodscribe_core::testkit::media::Media::video(60.0));
    assert!(app.invoke("open_file", json!({ "id": program.id })).is_err());
    let site = app.add_site_vod("twitch", "2901646294", "A stream", 60.0);
    assert!(app.invoke("open_file", json!({ "id": site.id })).is_err());
    assert_eq!(app.desktop().opened().len(), 1);
}

/// A Twitch clip plays from its video as Twitch serves it: a quality of
/// 720p at most, signed for the viewing (CHANGELOG.md, 0.3.0: "Twitch clips
/// play"; `vods.rs` `twitch_clip_video`: "A URL that plays Twitch clip
/// `slug`'s video"; `twitch.rs` `clip_video`: "(720p at most when
/// offered, plenty for a preview pane), signed by Twitch for a while"),
/// from Twitch's API. A slug that isn't a clip's is refused.
#[test]
fn a_twitch_clip_plays_from_its_video() {
    let app = TestApp::new();
    let slug = "CoweringRudeDiamondMikeHogu-somPr5Um-WHGc4ga";
    let video = |quality: &str| format!("https://clips-media.example/{slug}/{quality}.mp4");
    let clip = json!({ "data": { "clip": {
        "playbackAccessToken": { "signature": "5ig", "value": "{\"clip_uri\":\"x\"}" },
        "videoQualities": [
            { "quality": "1080", "sourceURL": video("1080") },
            { "quality": "720", "sourceURL": video("720") },
            { "quality": "360", "sourceURL": video("360") },
        ],
    } } });
    app.net.replies("https://gql.twitch.tv/gql", move |asked| {
        let ours = asked.json()?.pointer("/variables/slug").and_then(Value::as_str) == Some(slug);
        ours.then(|| Reply::json(&clip))
    });
    let plays = app.invoke("twitch_clip_video", json!({ "slug": slug })).unwrap();
    assert_eq!(plays, json!(format!("{}?sig=5ig&token=%7B%22clip_uri%22%3A%22x%22%7D", video("720"))));
    assert_eq!(app.invoke("twitch_clip_video", json!({ "slug": "2901646294" })), Err(json!("not a Twitch clip")));
}

/// A Kick VOD has its quality levels, to play them, from Kick's API and its
/// stream's list (`vods.rs` `kick_stream`: "Playable quality levels for
/// a Kick VOD or clip; Kick has no embeddable VOD player"; `kick.rs` `variants`:
/// "Lists a VOD's quality levels, for playback").
#[test]
fn a_kick_vod_has_its_quality_levels() {
    let app = TestApp::new();
    let id = "01a0b0d6-75c0-75a7-8050-a72ab4dc9e0f";
    let stream = "https://stream.kick.com/ivs/v1/1/abc/2026/11/13/1/xyz/media/hls";
    let master = format!("{stream}/master.m3u8");
    let playback = json!({
        "playback_url": { "vod": master },
        "video_session": { "video_title": "A stream", "video_duration": 600.0, "creator_id": "42" },
    });
    app.net.replies(&format!("https://web.kick.com/api/v1/stream/{id}/playback"), move |asked| {
        (asked.method == "POST").then(|| Reply::json(&playback))
    });
    app.net.serves(
        &master,
        format!(
            "#EXTM3U\n\
             #EXT-X-STREAM-INF:BANDWIDTH=8000000,RESOLUTION=1920x1080,VIDEO=\"1080p60\"\n{stream}/1080p60/playlist.m3u8\n\
             #EXT-X-STREAM-INF:BANDWIDTH=3000000,RESOLUTION=1280x720,VIDEO=\"720p30\"\n{stream}/720p30/playlist.m3u8\n"
        ),
    );
    let levels = app.invoke("kick_stream", json!({ "url": format!("https://kick.com/barky/videos/{id}") })).unwrap();
    assert_eq!(
        levels,
        json!([
            { "name": "1080p60", "height": 1080, "url": format!("{stream}/1080p60/playlist.m3u8") },
            { "name": "720p30", "height": 720, "url": format!("{stream}/720p30/playlist.m3u8") },
        ])
    );
}

/// A transcript's line is of the type the page reads it as (src/lib/api.ts
/// `Line`), with and without who says it.
#[test]
fn a_line_is_answered_as_the_page_declares_it() {
    let line = |speaker: Option<String>| Line { start: 1.0, end: 2.0, text: "Hello".into(), speaker };
    answers("transcript", &[line(Some("Ada".into())), line(None)]);
}

/// A search answers its matches as typed alone, if the page asks for those,
/// and says there's more to look for; asked for all, it answers them first
/// (vods.rs `search`: "`exact`: only the matches as typed, for the page to show
/// while it asks for the rest (`more`)").
#[test]
fn a_search_answers_its_matches_as_typed_alone_if_asked() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    app.says(vod.id, 10.0, "The Eagle has landed");
    app.says(vod.id, 30.0, "Eagle landed");
    let found = |exact: Option<bool>| {
        let asked = json!({ "query": "eagle landed", "filter": {}, "typed": true, "exact": exact });
        let r = app.invoke("search", asked).unwrap();
        let fits: Vec<Value> = r["hits"].as_array().unwrap().iter().map(|h| h["fit"].clone()).collect();
        (fits, r["more"].clone())
    };
    assert_eq!(found(Some(true)), (vec![json!("exact")], json!(true)));
    assert_eq!(found(None), (vec![json!("exact"), json!("in_order")], json!(false)));
}

/// What a search answers is of the type the page reads it as (src/lib/api.ts
/// `SearchResponse`): a hit in what was said and one in chat, of every way to
/// fit, and the query with every kind of `QueryNode` and filter, or empty.
#[test]
fn a_search_is_answered_as_the_page_declares_it() {
    let said = SearchHit {
        vod_id: 1,
        source: Source::Speech,
        id: 1,
        time: 10.0,
        end: 11.0,
        lines: 1,
        parts: vec![TextPart { text: "hello".into(), hit: true }],
        fit: Fit::Exact,
        author: None,
        color: None,
    };
    let written =
        SearchHit { source: Source::Chat, author: Some("ada".into()), color: Some("#ff0000".into()), ..said.clone() };
    let apart = [Fit::InOrder, Fit::AnyOrder, Fit::Far].map(|fit| SearchHit { fit, ..said.clone() });
    let filters = [Key::From, Key::In, Key::Within, Key::After, Key::Before];
    let mut items = filters.map(|key| Node::Filter { key, value: "1".into() }).to_vec();
    items.push(Node::Phrase { text: "hello".into(), strict: true, prefix: false });
    let not = Node::Not { item: Box::new(Node::Or { items: items.clone() }) };
    items.push(not);
    let set = QueryInfo {
        tree: Some(Node::And { items }),
        within: Some(20.0),
        from: Some("ada, bo".into()),
        sources: Some(Sources { audio: true, chat: false }),
        after: Some(1.0),
        before: Some(2.0),
        error: Some("A quote isn't closed.".into()),
    };
    let hits = [said, written].into_iter().chain(apart).collect();
    answers("search", &SearchResponse { hits, truncated: true, more: false, stopped: true, query: set });
    let none = QueryInfo::default();
    answers("search", &SearchResponse { hits: Vec::new(), truncated: false, more: true, stopped: false, query: none });
}
