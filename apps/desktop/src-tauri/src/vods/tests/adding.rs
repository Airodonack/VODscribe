//! Adding VODs, and refreshing their details: `add_vod` and `cancel_add`
//! (a link pasted), `add_files` (files dropped or picked), `media_extensions`
//! (the file picker's), and `refresh_details` (a site VOD's menu), through the
//! commands as the page calls them, and what they leave in the library.
//!
//! A link's host is resolved before anything else (`net::public_url`): on
//! the kit's network (`TestApp::net`), where every site's host is public
//! and one a test names is public or local, as it says.
//!
//! The site most specs add from is a fake one (`peertube.example`): its
//! details and channel come from yt-dlp's, as for any site without an API
//! of its own the app asks, and it has no chat and no VODscription, so
//! neither is fetched nor the file host asked. The specs of those add or
//! refresh a YouTube or Twitch VOD, answered by the kit's network.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;

use serde_json::{Value, json};
use vodscribe_core::db::ChatStatus;
use vodscribe_core::stretches::Transcribed;
use vodscribe_core::testkit::sites::{KickClip, KickVod};
use vodscribe_core::testkit::{Gate, Media, Reply, TempDir, eventually, yt_dlp};

use super::*;
use crate::testkit::TestApp;

/// A folder of the user's own, outside the library, holding `media` as each
/// of `names`: the files a test drops on the window.
fn user_files(names: &[&str], media: &Media) -> (TempDir, Vec<PathBuf>) {
    let dir = TempDir::new("user-files");
    let paths = names.iter().map(|name| dir.join(name)).collect::<Vec<_>>();
    paths.iter().for_each(|path| media.write(path));
    (dir, paths)
}

/// `add_files`'s answer for `paths`, as the page gets it. The thread it
/// starts to ask for each VOD's picture is waited for by the kit.
fn add_files(app: &TestApp, paths: &[PathBuf]) -> AddedFiles {
    app.run(crate::vods::add_files(app.handle().clone(), as_strings(paths), None)).unwrap()
}

fn as_strings(paths: &[PathBuf]) -> Vec<String> {
    paths.iter().map(|p| p.to_string_lossy().into_owned()).collect()
}

/// Whether `a` and `b` are the same file.
fn same_file(a: &str, b: &Path) -> bool {
    std::fs::canonicalize(a).unwrap() == std::fs::canonicalize(b).unwrap()
}

/// `add_vod`'s answer for `url`, as the page gets it.
fn add_link(app: &TestApp, url: &str) -> Result<Value, Value> {
    app.invoke("add_vod", json!({ "url": url }))
}

/// The VODs the library has, gone ones too.
fn vods(app: &TestApp) -> Vec<Vod> {
    app.db().vods().unwrap()
}

/// A link of nothing (empty, or spaces) is answered with what to do,
/// and adds nothing (vods.rs `add_vod`: "Paste a VOD link first.").
#[test]
fn a_link_of_nothing_says_paste_a_vod_link_first() {
    let app = TestApp::new();
    for url in ["", "   ", "\n\t"] {
        assert_eq!(add_link(&app, url), Err(json!("Paste a VOD link first.")), "{url:?}");
    }
    assert!(vods(&app).is_empty());
}

/// A link to this computer or the local network is refused, and nothing is
/// added (CHANGELOG.md, 0.3.0: "VODscribe won't follow links to this
/// computer or your local network."). Its host is checked as the name it
/// resolves as (vods.rs `add_vod`: "Checked, and passed on as the name
/// it resolves as"), so one written in look-alike characters is refused
/// too, and so is a name that resolves there.
#[test]
fn a_link_to_this_computer_or_the_local_network_is_refused() {
    let app = TestApp::new();
    app.net.local("router.example");
    let refused = Err(json!("VODscribe doesn't follow links to this computer or the local network."));
    for url in [
        "http://127.0.0.1:1420/media/1",
        "https://localhost/videos/1",
        "https://[::1]/videos/1",
        "http://192.168.1.10/videos/1",
        "https://nas.local/videos/1",
        "https://ⓛocalhost/videos/1",
        "https://127。0。0。1/videos/1",
        // A name like any site's, that resolves to the local network.
        "https://router.example/videos/1",
    ] {
        assert_eq!(add_link(&app, url), refused, "{url}");
    }
    assert!(vods(&app).is_empty());
}

/// A ✕ that reaches the app before its add has begun is found by the add,
/// which then fails as canceled and adds nothing (vods.rs `cancel_add`:
/// "A cancel that gets here before its add has started is left for the add
/// to find"). The link is an address, so it needs no lookup, and the add is
/// canceled before the site is asked.
#[test]
fn a_cancel_that_comes_before_its_add_is_found_by_the_add() {
    let app = TestApp::new();
    app.invoke("cancel_add", json!({ "ticket": 7 })).unwrap();
    let added = app.invoke("add_vod", json!({ "url": "https://8.8.8.8/videos/1", "ticket": 7 }));
    assert_eq!(added, Err(json!("canceled")));
    assert!(vods(&app).is_empty());
}

/// A link to a talk on the fake site (`peertube.example`, public), which
/// serves its details: `title`, ten minutes long.
fn a_talk(app: &TestApp, id: &str, title: &str) -> String {
    app.net.public("peertube.example");
    let link = format!("https://peertube.example/w/{id}");
    app.yt_dlp.serves(yt_dlp::details("PeerTube", id, &link, title, 600.0));
    link
}

/// A VOD added from a site is in the library, and isn't transcribed till
/// asked (CHANGELOG.md, 0.6.0: "Adding a VOD doesn't transcribe it.";
/// `vods.rs` `add_vod`: "Not transcribed: that's asked for").
#[test]
fn a_site_vod_added_is_in_the_library_not_transcribed() {
    let app = TestApp::new();
    let link = a_talk(&app, "talk-1", "The talk");
    let added = add_link(&app, &link).unwrap();
    assert_eq!(added["created"], true);
    let library = vods(&app);
    assert_eq!(
        library.iter().map(|v| (v.info.url.as_str(), v.info.title.as_str())).collect::<Vec<_>>(),
        [(link.as_str(), "The talk")]
    );
    assert_eq!(added["vod"]["id"], library[0].id);
    assert!(app.db().requests(library[0].id).unwrap().is_empty(), "nothing asked of the transcriber");
    assert!(app.db().lines(library[0].id).unwrap().is_empty());
}

/// A VOD added goes to the top of the library (`db.rs` `add_vod`: "New VODs
/// go to the top of the library: their own clip does"), above what was
/// there, as the page lists it.
#[test]
fn a_vod_added_goes_to_the_top_of_the_library() {
    let app = TestApp::new();
    let before = app.add_video_file("Day 3.mp4", 60.0);
    let link = a_talk(&app, "talk-1", "The talk");
    let added = add_link(&app, &link).unwrap()["vod"]["id"].as_i64().unwrap();
    let listed = app.run(crate::vods::list_vods(app.handle().clone())).unwrap();
    assert_eq!(listed.iter().map(|v| v.id).collect::<Vec<_>>(), [added, before.id]);
}

/// A VOD added again is the one already there, left as it is
/// (`vods.rs` `add_to_library`: "one already there is left as it is").
#[test]
fn a_vod_added_twice_is_the_one_already_there() {
    let app = TestApp::new();
    let link = a_talk(&app, "talk-1", "The talk");
    let first = add_link(&app, &link).unwrap();
    app.says(first["vod"]["id"].as_i64().unwrap(), 12.0, "The Eagle has landed");
    let again = add_link(&app, &link).unwrap();
    assert_eq!((&again["created"], &again["vod"]["id"]), (&json!(false), &first["vod"]["id"]));
    let library = vods(&app);
    assert_eq!(library.len(), 1);
    assert_eq!(app.db().lines(library[0].id).unwrap().len(), 1, "its transcript as it was");
}

/// The link of a VOD there already, part of it downloaded, leaves its row as
/// it was, "Show in folder" among its actions (vods.rs `add_vod`: told "as its row
/// is shown": `partial` is looked for on the disk, not read from the library).
#[test]
fn a_link_added_again_leaves_its_row_as_it_was() {
    let app = TestApp::new();
    let link = a_talk(&app, "talk-1", "The talk");
    let id = add_link(&app, &link).unwrap()["vod"]["id"].as_i64().unwrap();
    let request = app.db().request(id, 0.0, None).unwrap().id;
    app.db().set_stretch_status(request, Status::Paused, 0.4, None).unwrap();
    std::fs::create_dir_all(app.paths().work()).unwrap();
    std::fs::write(app.paths().work().join(format!("{id}.m4a.part")), b"half of it").unwrap();
    let listed = app.invoke("list_vods", json!({})).unwrap();
    assert_eq!(listed[0]["partial"], json!(true), "part of it is here");
    add_link(&app, &link).unwrap();
    assert_eq!(app.heard("vod").last().unwrap()["partial"], json!(true), "its row lost what's here of it");
}

/// A link no site the video downloader knows serves is answered with why,
/// and nothing is added (e2e add-link-error.mjs: "A link VODscribe can't
/// use: an error under the box, and nothing added"), on the scenario's own
/// link.
#[test]
fn a_link_the_site_refuses_adds_nothing_and_says_why() {
    let app = TestApp::new();
    app.net.public("example.invalid");
    let said = add_link(&app, "https://example.invalid/not-a-vod");
    assert_eq!(
        said,
        Err(json!(
            "VODscribe can't use that link: it isn't a site the video downloader knows. Paste a link to a video page."
        ))
    );
    assert!(vods(&app).is_empty());
}

/// A channel's or playlist's link is answered with what to do, without its
/// videos being looked up, so whatever is among them (fetch.rs `parse_info`:
/// "That's a playlist or channel link. Paste a link to a single VOD.";
/// fetch.rs `dump_json`: "A channel or playlist answers as one without its
/// videos").
#[test]
fn a_channels_link_is_refused_whatever_videos_it_has() {
    let app = TestApp::new();
    app.net.public("peertube.example");
    let (talk, private) = (a_talk(&app, "talk-1", "The talk"), "https://peertube.example/w/private");
    let channel = "https://peertube.example/c/talks";
    app.yt_dlp.serves_list(channel, &[talk.as_str(), private]);
    let refused = Err(json!("That's a playlist or channel link. Paste a link to a single VOD."));
    assert_eq!(add_link(&app, channel), refused);
    assert!(vods(&app).is_empty());
}

/// An add canceled while its link is looked up fails as canceled and adds
/// nothing (`vods.rs` `cancel_add`: "Stops looking up the link, … being
/// added under `ticket` … which then fails as canceled";
/// CHANGELOG.md, 0.3.0: "Links and files being added show in the library
/// right away, with a spinner, and ✕ cancels one."). The site is held while
/// it looks the link up.
#[test]
fn an_add_canceled_while_it_is_looked_up_is_not_added() {
    let app = TestApp::new();
    let link = a_talk(&app, "talk-1", "The talk");
    let looking = Gate::new();
    app.yt_dlp.holds_details(&looking);
    // As the page awaits it, on a thread of its own.
    let handle = app.handle().clone();
    let adding = thread::spawn(move || tauri::async_runtime::block_on(crate::vods::add_vod(handle, link, Some(3))));
    looking.reached();
    app.invoke("cancel_add", json!({ "ticket": 3 })).unwrap();
    looking.open();
    assert_eq!(adding.join().unwrap().err().as_deref(), Some("canceled"));
    assert!(vods(&app).is_empty());
}

/// The file host is asked about one VOD at a time in the whole process
/// (annotations.rs `ASKING`, by the VOD's id), and tests run at once, each
/// library's first VOD numbered 1. A test that waits on its answer adds its
/// site VOD after `before` files, so it's numbered apart from the others'.
fn numbered_apart(app: &TestApp, before: usize) {
    for i in 0..before {
        app.add_video_file(&format!("Before {i}.mp4"), 60.0);
    }
}

/// The file host publishes a VODscription of YouTube video `id`, in version `etag`.
fn publishes(app: &TestApp, id: &str, etag: &'static str) {
    app.net.replies(&format!("https://dl.vodscribe.com/annotations/youtube/{id}.json"), move |asked| {
        (asked.method == "HEAD").then(|| Reply::status(200).with_header("ETag", etag))
    });
}

/// A VOD added from a site is offered its VODscription once the file host
/// is found to have one (`vods.rs` `add_vod`, `look_up_added`; CHANGELOG.md, 0.7.0:
/// "Adding a VOD offers its annotations."): the page hears it's found.
#[test]
fn a_vod_added_from_a_site_is_offered_its_vodscription_once_found() {
    let app = TestApp::new();
    numbered_apart(&app, 1);
    let link = "https://www.youtube.com/watch?v=added000001";
    app.yt_dlp.serves(yt_dlp::details("youtube", "added000001", link, "A stream", 600.0));
    publishes(&app, "added000001", "\"v1\"");
    let id = add_link(&app, link).unwrap()["vod"]["id"].as_i64().unwrap();
    // The look-up runs beside the add, which didn't wait for it.
    app.threads_done();
    assert_eq!(app.heard("annotations-found"), [json!(id)]);
}

/// A VOD added from a site has its chat fetched in the background (`vods.rs`
/// `add_vod`; CHANGELOG.md, 0.2.0: "Chat: for Kick, Twitch and YouTube
/// livestreams, the chat replay sits beside the transcript … It's fetched
/// in the background"), here a Twitch VOD's, from Twitch's API.
#[test]
fn a_vod_added_from_a_site_has_its_chat_fetched() {
    let app = TestApp::new();
    app.fetches_chats();
    let link = "https://www.twitch.tv/videos/2901646294";
    app.yt_dlp.serves(yt_dlp::details("twitch", "v2901646294", link, "A stream", 300.0));
    app.net.twitch_chat("2901646294", &[(10.0, "ada", "hello"), (20.0, "bo", "o7")]);
    let id = add_link(&app, link).unwrap()["vod"]["id"].as_i64().unwrap();
    eventually("the chat is fetched", || app.db().vod(id).unwrap().unwrap().chat == ChatStatus::Done);
    let shown = app.invoke("chat_windows", json!({ "vodId": id, "ranges": [[0.0, 300.0]], "cap": 10 })).unwrap();
    let said: Vec<(f64, &str)> = shown[0]["messages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| (m["time"].as_f64().unwrap(), m["author"].as_str().unwrap()))
        .collect();
    assert_eq!(said, [(10.0, "ada"), (20.0, "bo")]);
}

/// A JPEG's first bytes, which is all the fetching of a picture looks at.
const JPEG: &[u8] = &[0xFF, 0xD8, 0xFF, 0xE0, 1, 2, 3, 0xFF, 0xD9];

/// Kick VOD `n` of these tests', an hour long, on a channel of its own.
fn a_kick_vod(n: u64) -> KickVod {
    KickVod::new(&format!("01a0e9a8-a9e0-797e-964a-{n:012x}"), 6_400_000 + n, 3600.0)
}

/// Kick serves `vod`, whose manifest yt-dlp reads as a plain HLS stream.
/// Its own link it can't read, till the test says what it does (`listed`,
/// `unlisted`).
fn on_kick(app: &TestApp, vod: &KickVod) {
    app.net.kick_vod(vod);
    app.yt_dlp.serves(yt_dlp::details("Generic", "master", &vod.master(), "master", 3600.0));
}

/// The id in Kick VOD `vod`'s link.
fn kick_id(vod: &KickVod) -> String {
    vod.url().rsplit('/').next().unwrap().to_string()
}

/// What yt-dlp says of Kick VOD `vod` when it's on its channel's list: all
/// but its picture, as Kick's list gives it.
fn listed(vod: &KickVod) -> Value {
    let mut details = yt_dlp::details("kick", &kick_id(vod), &vod.url(), "A stream", 3600.0);
    for (key, value) in [("channel", "Barky"), ("uploader", "Barky"), ("uploader_id", "barky")] {
        details[key] = value.into();
    }
    details
}

/// What yt-dlp says of Kick VOD `vod` when 30 newer ones have taken its
/// place on the list: a title of its own making, and no more.
fn unlisted(vod: &KickVod) -> Value {
    let id = kick_id(vod);
    let mut details = yt_dlp::details("kick", &id, &vod.url(), &format!("kick-vod video #{id}"), 0.0);
    details["duration"] = Value::Null;
    details
}

/// A Kick stream still running isn't added, whoever says it's running:
/// yt-dlp, or Kick where yt-dlp doesn't know (a VOD not on its channel's
/// list) or can't read the link (fetch.rs `parse_info`: "That stream is
/// still live. Add it once the VOD is available."; kick.rs `finished`: "not
/// one whose stream is still running, which has no length yet and only
/// what's been streamed so far").
#[test]
fn a_kick_stream_still_running_is_not_added() {
    let app = TestApp::new();
    let [known, unknown, unread] = [a_kick_vod(1).live(), a_kick_vod(2).live().unlisted(), a_kick_vod(3).live()];
    for vod in [&known, &unknown, &unread] {
        on_kick(&app, vod);
    }
    let mut running = listed(&known);
    (running["is_live"], running["duration"]) = (true.into(), Value::Null);
    app.yt_dlp.serves(running);
    app.yt_dlp.serves(unlisted(&unknown));
    for vod in [known, unknown, unread] {
        let said = add_link(&app, &vod.url());
        assert_eq!(said, Err(json!("That stream is still live. Add it once the VOD is available.")), "{}", vod.url());
    }
    assert!(vods(&app).is_empty());
}

/// A Kick VOD whose channel has 30 newer ones, which yt-dlp then knows
/// nothing of, is added with what Kick itself says of it: its title,
/// channel, length and day (fetch.rs `look_up`: "for a VOD not among its
/// channel's 30 newest its title, channel and length too").
#[test]
fn a_kick_vod_past_its_channels_newest_is_added_as_kick_names_it() {
    let app = TestApp::new();
    let vod = a_kick_vod(4).unlisted();
    on_kick(&app, &vod);
    app.yt_dlp.serves(unlisted(&vod));
    add_link(&app, &vod.url()).unwrap();
    let info = vods(&app).remove(0).info;
    assert_eq!((info.title.as_str(), info.channel.as_deref()), ("A stream", Some("Barky")));
    assert_eq!((info.channel_login.as_deref(), info.duration), (Some("barky"), Some(3600.0)));
    assert_eq!(info.published.as_deref(), Some("2026-09-28"));
    assert_eq!((info.platform.as_str(), info.platform_id), ("kick", kick_id(&vod)));
}

/// A Kick VOD gets its picture, which yt-dlp never gives, from its
/// channel's list, whether yt-dlp reads its link or not (kick.rs
/// `finished`: "With its picture, which Kick gives only in its channel's
/// list"; CHANGELOG.md, 0.1.0 and on: each VOD in the library shows its
/// thumbnail).
#[test]
fn a_kick_vod_gets_its_picture_from_its_channels_list() {
    let app = TestApp::new();
    let (read, unread) = (a_kick_vod(5), a_kick_vod(6));
    for vod in [&read, &unread] {
        on_kick(&app, vod);
        app.net.serves(&vod.picture(), JPEG);
    }
    app.yt_dlp.serves(listed(&read));
    for vod in [read, unread] {
        add_link(&app, &vod.url()).unwrap();
        app.threads_done();
        let thumb = app.db().find_vod("kick", &kick_id(&vod)).unwrap().unwrap().thumb;
        assert!(thumb.as_deref().is_some_and(|name| name.ends_with(".jpg")), "{}: {thumb:?}", vod.url());
    }
}

/// While Kick doesn't answer the app, a VOD yt-dlp knows is added without
/// its picture, and one it doesn't isn't, as it would never have a length
/// (fetch.rs `look_up`: "such a VOD is only added once Kick has answered").
#[test]
fn a_kick_vod_yt_dlp_does_not_know_waits_till_kick_answers() {
    let app = TestApp::new();
    let (known, unknown) = (a_kick_vod(7), a_kick_vod(8).unlisted());
    for vod in [&known, &unknown] {
        // (The first answer given for a link is its answer.)
        app.net.answers(&format!("https://web.kick.com/api/v1/stream/{}/playback", kick_id(vod)), 503);
        on_kick(&app, vod);
    }
    app.yt_dlp.serves(listed(&known));
    app.yt_dlp.serves(unlisted(&unknown));
    let refused = add_link(&app, &unknown.url()).unwrap_err();
    assert!(refused.as_str().unwrap().starts_with("Kick isn't responding right now (503"), "{refused}");
    assert_eq!(add_link(&app, &known.url()).unwrap()["created"], true);
    let library = vods(&app);
    assert_eq!(library.iter().map(|v| &v.info.platform_id).collect::<Vec<_>>(), [&kick_id(&known)]);
    assert_eq!((library[0].info.title.as_str(), library[0].info.duration), ("A stream", Some(3600.0)));
    let looked_up = std::fs::read_dir(app.paths().work()).unwrap().map(|f| f.unwrap().file_name());
    let left: Vec<_> = looked_up.filter(|name| name.to_string_lossy().starts_with("probe-")).collect();
    assert!(left.is_empty(), "the refused one's look-up is left: {left:?}");
}

/// The link of a Kick VOD that's gone is answered with Kick's word for it
/// alone, not yt-dlp's behind it (fetch.rs `probe`: "Kick's own answer says
/// best why it can't be had").
#[test]
fn a_kick_vod_that_is_gone_says_so_once() {
    let app = TestApp::new();
    let vod = a_kick_vod(9);
    app.net.answers(&format!("https://web.kick.com/api/v1/stream/{}/playback", kick_id(&vod)), 404);
    assert_eq!(
        add_link(&app, &vod.url()),
        Err(json!("Kick says this VOD doesn't exist. It may have been deleted or made private."))
    );
    assert!(vods(&app).is_empty());
}

/// A YouTube clip's link is answered with what to paste instead, before
/// yt-dlp or YouTube is asked anything, and adds nothing (CHANGELOG.md, 0.7.5
/// Fixes: "Links to YouTube clips are refused."; youtube.rs `is_clip_link`:
/// "Added, it was a VOD with that for its id, which neither plays nor opens on
/// YouTube").
#[test]
fn a_youtube_clips_link_is_refused_before_anything_is_asked() {
    let app = TestApp::new();
    let asked = app.net.records("https://www.youtube.com");
    let link = "https://www.youtube.com/clip/UgkxKitClip";
    app.yt_dlp.serves(yt_dlp::details("YoutubeClip", "UgkxKitClip", link, "A clip", 30.0));
    let refused = Err(json!("That's a YouTube clip. Paste the link of the video it's from."));
    assert_eq!(add_link(&app, link), refused);
    std::fs::remove_file(app.yt_dlp.path()).unwrap();
    assert_eq!(add_link(&app, link), refused, "said before yt-dlp is looked for");
    assert!(vods(&app).is_empty() && asked.requests().is_empty());
}

/// Kick clip `n` of these tests', 30 s long, on a channel of its own, which
/// Kick serves, its playlist read by yt-dlp as a plain HLS stream.
fn a_kick_clip(app: &TestApp, n: u64) -> KickClip {
    let clip = KickClip::new(&format!("clip_01ADDTESTS{n:04}"), 6_410_000 + n, 30.0, 1790631100.0);
    app.net.kick_clip(&clip);
    app.yt_dlp.serves(yt_dlp::details("Generic", "playlist", &clip.playlist(), "playlist", 30.0));
    clip
}

/// A Kick clip is added by either form of its link, once, as Kick names it,
/// with its picture, and plays from its own video; one Kick has nothing of is
/// answered with Kick's word for it (CHANGELOG.md, 0.7.5: "Kick clips play and
/// transcribe."; kick.rs `clip`).
#[test]
fn a_kick_clip_is_added_as_kick_names_it_and_plays() {
    let app = TestApp::new();
    let clip = a_kick_clip(&app, 1);
    app.net.serves(&clip.picture(), JPEG);
    let added = add_link(&app, "https://www.kick.com/barky?clip=clip_01ADDTESTS0001").unwrap();
    assert_eq!(added["created"], true);
    assert_eq!(add_link(&app, &clip.url()).unwrap()["created"], false);
    app.threads_done();
    let vod = vods(&app).remove(0);
    assert_eq!((vod.info.platform.as_str(), vod.info.platform_id.as_str()), ("kick", "clip_01ADDTESTS0001"));
    assert_eq!((vod.info.title.as_str(), vod.info.channel.as_deref()), ("A clip", Some("Barky")));
    assert_eq!((vod.info.channel_login.as_deref(), vod.info.duration), (Some("barky"), Some(30.0)));
    assert_eq!((vod.info.url, vod.info.published.as_deref()), (clip.url(), Some("2026-09-28")));
    assert!(vod.thumb.is_some_and(|name| name.ends_with(".jpg")));
    let plays = app.invoke("kick_stream", json!({ "url": clip.url() })).unwrap();
    assert_eq!(plays, json!([{ "name": "source", "height": 0, "url": clip.playlist() }]));

    app.net.answers("https://web.kick.com/api/v1/clips/clip_01ADDTESTS0002", 404);
    assert_eq!(
        add_link(&app, "https://kick.com/barky/clips/clip_01ADDTESTS0002"),
        Err(json!("Kick says this clip doesn't exist. It may have been deleted."))
    );
}

/// A Kick clip is transcribed and its video kept as a VOD's is, its stream's
/// address asked of Kick again once the one it was added with is refused; and
/// one Kick doesn't say the place of has no chat replay, which is no failure
/// (fetch.rs `download_or_reprobe`: "probing `url` again … and trying once more
/// if the site refuses"; chat.rs `fetch_kick`: "False when there's no chat
/// replay: a clip Kick doesn't say the place of").
#[test]
fn a_kick_clip_is_transcribed_and_kept_from_an_address_asked_again() {
    let app = transcribing();
    app.fetches_chats();
    app.hears(&[(10.0, "The Eagle has landed.")]);
    let address = |signed: &str| format!("https://clips.kick.com/test/again/playlist.m3u8?sig={signed}");
    let first = AtomicBool::new(true);
    app.net.replies("https://web.kick.com/api/v1/clips/clip_01ADDTESTS0004", move |_| {
        let signed = address(if first.swap(false, Ordering::SeqCst) { "old" } else { "new" });
        let clip = KickClip::new("clip_01ADDTESTS0004", 6_410_004, 30.0, 1790631100.0);
        let clip = clip.saying("playback_url", json!(signed));
        Some(Reply::json(&json!({ "message": "success", "data": clip.data() })))
    });
    app.net.serves(&address("new"), "#EXTM3U\n#EXTINF:30.000,\n0.ts\n");
    for signed in ["old", "new"] {
        app.yt_dlp.serves(yt_dlp::details("Generic", "playlist", &address(signed), "playlist", 30.0));
    }
    app.yt_dlp.refuses(&address("old"));
    let id = add_link(&app, "https://kick.com/barky/clips/clip_01ADDTESTS0004").unwrap()["vod"]["id"].as_i64().unwrap();
    app.ask(id, 0.0, None).unwrap();
    let done = app.settled(id);
    assert_eq!((done.transcribed, done.error), (Transcribed::All, None));
    assert_eq!(app.lines(id), lines(&[(10.0, "The Eagle has landed.")]));
    app.invoke("keep_video", json!({ "id": id })).unwrap();
    eventually("its video kept", || app.vod(id).media);
    eventually("its chat looked for", || app.vod(id).chat != ChatStatus::Pending);
    assert_eq!((app.vod(id).chat, app.vod(id).chat_error), (ChatStatus::None, None));
}

/// A Kick clip added before 0.7.5, its link as yt-dlp kept it, plays now, and
/// its Refresh details asks Kick, which yt-dlp can't (pipeline.rs
/// `channel_by_api`: "Kick (`kick::resolve`, `kick::clip`): the login, its
/// slug, and no page").
#[test]
fn an_older_kick_clip_plays_and_refreshes() {
    let app = TestApp::new();
    let clip = a_kick_clip(&app, 3);
    let link = "https://kick.com/barky?clip=clip_01ADDTESTS0003";
    let (info, _) = vodscribe_core::kick::clip(&clip.url()).unwrap();
    let older = fetch::VodInfo { url: link.into(), channel_login: None, ..info };
    let id = app.db().add_vod(&older).unwrap().0.id;
    let plays = app.invoke("kick_stream", json!({ "url": link })).unwrap();
    assert_eq!(plays[0]["url"], clip.playlist().as_str());
    let refreshed = refresh(&app, id).unwrap().unwrap();
    assert_eq!((refreshed.info.channel_login.as_deref(), refreshed.info.url.as_str()), (Some("barky"), link));
}

/// Files dropped on the window or picked are added as VODs that play from
/// where they are, and the files are left as they were (vods.rs
/// `add_files`: "They're played and transcribed in place and never
/// modified").
#[test]
fn files_dropped_or_picked_are_added_and_played_where_they_are_never_changed() {
    let app = TestApp::new();
    let (_dir, files) = user_files(&["Day 3.mp4", "Day 4.mkv"], &Media::video(60.0));
    let before = files.iter().map(|f| std::fs::read(f).unwrap()).collect::<Vec<_>>();
    let added = add_files(&app, &files);
    assert_eq!(added.errors, Vec::<String>::new());
    assert_eq!(added.vods.len(), 2);
    for (vod, file) in added.vods.iter().zip(&files) {
        let plays = app.db().playable_path(vod.id).unwrap().expect("it plays from a file");
        assert!(same_file(&plays, file), "VOD {} plays {plays}, not {file:?}", vod.id);
        assert!(vod.source_path.as_deref().is_some_and(|p| same_file(p, file)));
    }
    let after = files.iter().map(|f| std::fs::read(f).unwrap()).collect::<Vec<_>>();
    assert_eq!(after, before, "a file was changed");
    let told = app.heard("vod").iter().map(|v| v["id"].as_i64().unwrap()).collect::<Vec<_>>();
    assert!(added.vods.iter().all(|v| told.contains(&v.id)), "the page told of each: {told:?}");
}

/// A sound file added again gets its true length where the library has the
/// one an earlier version guessed (vods.rs `add_to_library`: "left as it is,
/// but for a sound file's length"; core db.rs, `correct_length`).
#[test]
fn a_sound_file_added_again_gets_its_true_length() {
    for guess in [17.94, 41.0] {
        let app = TestApp::new();
        let (_dir, files) = user_files(&["Song.ts"], &Media { container: "mpegts".into(), ..Media::sound(30.0) });
        let probed = local::probe(app.ffmpeg.path(), &files[0], &AtomicBool::new(false)).unwrap();
        let info = fetch::VodInfo { duration: Some(guess), ..probed };
        let id = app.db().add_vod(&info).unwrap().0.id;
        app.db().set_source_path(id, &info.url).unwrap();
        let added = add_files(&app, &files);
        assert_eq!(added.vods.iter().map(|v| (v.id, v.info.duration)).collect::<Vec<_>>(), [(id, Some(30.0))]);
        assert_eq!(app.db().vod(id).unwrap().unwrap().info.duration, Some(30.0), "guessed {guess}");
    }
}

/// Of files added together, each that can't be added says why in a message
/// of its own, naming it, and the others are added (vods.rs
/// `AddedFiles::errors`: "One message per file that couldn't be added").
#[test]
fn each_file_that_cannot_be_added_says_why_and_the_others_are_added() {
    let app = TestApp::new();
    let (dir, mut files) = user_files(&["Day 3.mp4", "Day 4.mp4"], &Media::video(60.0));
    std::fs::write(dir.join("notes.txt"), "not a video").unwrap();
    files.insert(1, dir.join("notes.txt"));
    files.push(dir.join("Missing.mp4"));
    let added = add_files(&app, &files);
    assert_eq!(added.vods.len(), 2, "{:?}", added.errors);
    assert!(same_file(added.vods[0].source_path.as_deref().unwrap(), &files[0]));
    assert!(same_file(added.vods[1].source_path.as_deref().unwrap(), &files[2]));
    assert_eq!(added.errors.len(), 2, "{:?}", added.errors);
    assert!(added.errors[0].contains("notes.txt"), "{}", added.errors[0]);
    assert!(added.errors[1].contains("Missing.mp4"), "{}", added.errors[1]);
    assert_eq!(vods(&app).len(), 2);
}

/// A file canceled while it's read is let go of at once, and isn't added
/// (vods.rs `cancel_add`: "Stops … reading the file, being added under
/// `ticket`"): on a drive that doesn't answer ffmpeg never ends, and what's
/// added next waits for it.
#[test]
fn a_file_canceled_while_it_is_read_is_let_go_of_and_not_added() {
    let app = TestApp::new();
    let (_dir, files) = user_files(&["Day 3.mp4"], &Media::video(60.0));
    let reading = Gate::new();
    app.ffmpeg.holds_details(&reading);
    // As the page awaits it, on a thread of its own.
    let (handle, paths) = (app.handle().clone(), as_strings(&files));
    let adding = thread::spawn(move || tauri::async_runtime::block_on(crate::vods::add_files(handle, paths, Some(3))));
    reading.reached();
    app.invoke("cancel_add", json!({ "ticket": 3 })).unwrap();
    eventually("the file is let go of", || adding.is_finished());
    assert_eq!(adding.join().unwrap().unwrap().errors, ["canceled"]);
    assert!(vods(&app).is_empty());
}

/// Several files added at once are all added: in one drop, and in drops
/// made at the same time, none fails for another's add (CHANGELOG.md, 0.4.0
/// Fixes: "Adding several files at once could fail with "database is
/// locked".").
#[test]
fn several_files_added_at_once_are_all_added() {
    let app = TestApp::new();
    let names = (1..=12).map(|n| format!("Day {n}.mp4")).collect::<Vec<_>>();
    let (_dir, files) = user_files(&names.iter().map(String::as_str).collect::<Vec<_>>(), &Media::video(60.0));
    let (one_drop, drops) = files.split_at(4);
    let answers = thread::scope(|s| {
        let at_once = drops
            .chunks(2)
            .map(|drop| {
                let (handle, paths) = (app.handle().clone(), as_strings(drop));
                s.spawn(move || tauri::async_runtime::block_on(crate::vods::add_files(handle, paths, None)).unwrap())
            })
            .collect::<Vec<_>>();
        let mut answers = vec![add_files(&app, one_drop)];
        answers.extend(at_once.into_iter().map(|t| t.join().unwrap()));
        answers
    });
    for answer in &answers {
        assert_eq!(answer.errors, Vec::<String>::new());
    }
    assert_eq!(answers.iter().map(|a| a.vods.len()).sum::<usize>(), 12);
    let titles = vods(&app).into_iter().map(|v| v.info.title).collect::<std::collections::BTreeSet<_>>();
    let wanted = names.iter().map(|n| n.trim_end_matches(".mp4").to_string()).collect();
    assert_eq!(titles, wanted);
}

/// A file ffmpeg can't read is refused, saying so, rather than added as a
/// silent VOD (CHANGELOG.md, 0.4.0 Fixes: "A file ffmpeg can't read passed
/// as silent instead of failing.").
#[test]
fn a_file_ffmpeg_cannot_read_is_refused_not_added_as_silence() {
    let app = TestApp::new();
    let dir = TempDir::new("user-files");
    let broken = dir.join("Broken.mp4");
    std::fs::write(&broken, "half a download, cut off").unwrap();
    let added = add_files(&app, std::slice::from_ref(&broken));
    assert!(added.vods.is_empty());
    assert_eq!(added.errors.len(), 1);
    assert!(added.errors[0].contains("Broken.mp4"), "{}", added.errors[0]);
    assert!(vods(&app).is_empty());
}

/// A video without sound can be added, to play and edit (CHANGELOG.md,
/// 0.4.0: "VODscribe's own player plays your files …": "Videos without
/// sound can be added.").
#[test]
fn a_video_without_sound_can_be_added() {
    let app = TestApp::new();
    let silent = Media { audio: None, ..Media::video(60.0) };
    let (_dir, files) = user_files(&["Screen.mp4"], &silent);
    let added = add_files(&app, &files);
    assert_eq!(added.errors, Vec::<String>::new());
    assert_eq!(added.vods.len(), 1);
    assert!(!added.vods[0].audio_only, "a video");
}

/// A sound file is added as sound alone, which plays in a slim bar
/// (CHANGELOG.md, 0.3.0: "Audio alone (a podcast, a song, an audio file)
/// plays in a slim bar instead of an empty video frame."; db.rs
/// `Vod::audio_only`: "the player needs none"). A video beside it isn't.
#[test]
fn a_sound_file_is_added_as_sound_alone() {
    let app = TestApp::new();
    let (_dir, sound) = user_files(&["Talk.m4a"], &Media::sound(60.0));
    let (_other, video) = user_files(&["Day 3.mp4"], &Media::video(60.0));
    let added = add_files(&app, &[sound[0].clone(), video[0].clone()]);
    assert_eq!(added.errors, Vec::<String>::new());
    let audio_only = added.vods.iter().map(|v| v.audio_only).collect::<Vec<_>>();
    assert_eq!(audio_only, [true, false]);
}

/// A file of the app's own data (a clip's file, a kept video, one received
/// from another app's drag) can't be added; one in the kept videos' folder
/// is only when it's received there, as another app's drag gives it
/// (vods.rs `add_local`: "one in the app's own data only if it's one
/// `received` (into the kept videos' folder)"). Received, it's the app's
/// own copy (`Vod::received`).
#[test]
fn a_file_of_the_apps_own_data_is_added_only_if_it_was_received() {
    let app = TestApp::new();
    let paths = app.paths();
    let kept = paths.shared().media().join("4.mp4");
    let clip = paths.shared().clips().join("Day 3 0.10.mp4");
    let arrived = paths.received_incoming().join("Day 3.mp4");
    Media::video(60.0).write(&kept);
    Media::video(10.0).write(&clip);
    Media::video(60.0).write(&arrived);
    let added = add_files(&app, &[kept.clone(), clip.clone(), arrived.clone()]);
    assert!(added.vods.is_empty(), "{:?}", added.vods.iter().map(|v| &v.source_path).collect::<Vec<_>>());
    assert_eq!(added.errors.len(), 3);
    for (error, name) in added.errors.iter().zip(["4.mp4", "Day 3 0.10.mp4", "Day 3.mp4"]) {
        assert!(error.contains(name) && error.ends_with("is part of VODscribe's own data."), "{error}");
    }
    assert!(crate::vods::add_received(app.handle(), &clip).is_err(), "a clip's file taken as received");
    let id = crate::vods::add_received(app.handle(), &arrived).unwrap();
    let vod = app.db().vod(id).unwrap().unwrap();
    assert!(vod.received && vod.listed);
    assert_eq!(vods(&app).len(), 1);
}

/// A second file received from a drop under the same name as the first is
/// a VOD of its own, each with its own file, not the first found again
/// (core db/tests.rs `a_second_file_received_under_the_same_name_is_a_new_vod`,
/// moved up to the drop: its doc, "Files received from drops arrive under
/// the name their app gave, which is free again once the first is renamed
/// for its VOD: a second file of that name is a VOD of its own").
#[test]
fn a_second_file_received_under_the_same_name_is_a_new_vod() {
    let app = TestApp::new();
    let received = |media: &Media| {
        let mut file = app.drop_files(&[("Day 3.mp4", None)]).remove(0);
        file.give(&media.to_bytes()).unwrap();
        file.whole();
        app.threads_done();
        let opened = app.heard("received").last().cloned().unwrap();
        assert_eq!(opened["kind"], "open", "{opened}");
        app.db().vod(opened["vod"].as_i64().unwrap()).unwrap().unwrap()
    };
    let first = received(&Media::video(60.0));
    let second = received(&Media::video(90.0));
    assert_ne!(first.id, second.id, "the first file's VOD found again");
    let length = |vod: &Vod| Media::read(Path::new(vod.source_path.as_deref().unwrap())).map(|m| m.duration);
    assert_eq!((length(&first), length(&second)), (Some(60.0), Some(90.0)));
    assert_eq!(vods(&app).len(), 2);
}

/// yt-dlp's details of site VOD `vod`, naming no channel.
fn details_of(vod: &Vod) -> Value {
    let info = &vod.info;
    yt_dlp::details(&info.platform, &info.platform_id, &info.url, &info.title, info.duration.unwrap())
}

/// `details_of` VOD `vod`, its channel `login` named, with its page.
fn with_channel(vod: &Vod, login: &str) -> Value {
    let mut details = details_of(vod);
    details["uploader"] = json!(login);
    details["uploader_id"] = json!(login);
    details["uploader_url"] = json!(format!("https://peertube.example/c/{login}"));
    details
}

/// A VOD of the fake site, ten minutes long, its channel unknown.
fn site_vod(app: &TestApp) -> Vod {
    app.add_site_vod("peertube", "talk-1", "The talk", 600.0)
}

/// `refresh_details`'s answer for VOD `id`, as the page gets it.
fn refresh(app: &TestApp, id: i64) -> CmdResult<Option<Vod>> {
    app.run(crate::vods::refresh_details(app.handle().clone(), id))
}

/// VOD `id` as the library has it, as the page reads it.
fn as_read(app: &TestApp, id: i64) -> Value {
    serde_json::to_value(app.db().vod(id).unwrap().unwrap()).unwrap()
}

/// Refresh details gets the channel's link the site names now, keeps it
/// on the VOD and tells the page; and it asks the file host again, which
/// offers a VODscription published since (CHANGELOG.md, 0.7.2: "Refresh a
/// VOD's details." ("gets its channel's link and any VODscription or
/// streamer card published since"); `vods.rs` `refresh_details`). The
/// streamer card is the page's to ask for (streamers.ts).
#[test]
fn refresh_details_gets_the_channels_link_and_asks_the_file_host_again() {
    let app = TestApp::new();
    let vod = site_vod(&app);
    app.yt_dlp.serves(with_channel(&vod, "quill"));
    let refreshed = refresh(&app, vod.id).unwrap().expect("refreshed");
    let channel = (refreshed.info.channel_login.as_deref(), refreshed.info.channel_url.as_deref());
    assert_eq!(channel, (Some("quill"), Some("https://peertube.example/c/quill")));
    let kept = app.db().vod(vod.id).unwrap().unwrap();
    assert_eq!((kept.info.channel_login, kept.info.channel_url), (Some("quill".into()), refreshed.info.channel_url));
    let told = app.heard("vod");
    assert_eq!(told.last().map(|v| (&v["id"], &v["channel_login"])), Some((&json!(vod.id), &json!("quill"))));

    // A YouTube VOD added before its VODscription was published.
    numbered_apart(&app, 1);
    let video = app.add_site_vod("youtube", "refresh0001", "A stream", 600.0);
    publishes(&app, "refresh0001", "\"v1\"");
    refresh(&app, video.id).unwrap().expect("refreshed");
    // The file host's answer comes after the refresh's, which didn't wait for it.
    app.threads_done();
    assert_eq!(app.heard("annotations-found"), [json!(video.id)]);
}

/// A refresh loses nothing the VOD has: a site that names no channel now
/// leaves the one it had, and a refresh that fails changes nothing
/// (CHANGELOG.md, 0.7.2: "Refresh a VOD's details." ("Nothing the VOD has
/// is lost."); vods.rs `refresh_details`: "a failure changes nothing").
#[test]
fn refresh_details_loses_nothing_the_vod_has() {
    let app = TestApp::new();
    let vod = site_vod(&app);
    app.says(vod.id, 12.0, "The Eagle has landed");
    app.yt_dlp.serves(with_channel(&vod, "quill"));
    refresh(&app, vod.id).unwrap().unwrap();
    let had = as_read(&app, vod.id);

    app.yt_dlp.serves(details_of(&vod));
    let answer = refresh(&app, vod.id).unwrap().expect("refreshed");
    assert_eq!(answer.info.channel_login.as_deref(), Some("quill"), "the channel the site no longer names");
    assert_eq!(as_read(&app, vod.id), had);

    let mut another = with_channel(&vod, "someone-else");
    another["id"] = json!("talk-2");
    app.yt_dlp.serves(another);
    assert!(refresh(&app, vod.id).is_err(), "the site answered for another video");
    assert_eq!(as_read(&app, vod.id), had);
    let said = app.db().segments(vod.id).unwrap();
    assert_eq!(said.iter().map(|s| s.text.as_str()).collect::<Vec<_>>(), ["The Eagle has landed"]);
}

/// A refresh runs beside the VOD's video downloading, and leaves it to
/// finish: the refresh is answered while the download is under way, and the
/// download then keeps its video (vods.rs `refresh_details`: "It runs
/// beside a download or transcription of the VOD without touching either").
#[test]
fn refresh_details_runs_beside_a_download_or_transcription_without_touching_either() {
    let app = TestApp::new();
    let vod = site_vod(&app);
    let downloading = Gate::new();
    app.yt_dlp.holds(&downloading);
    app.invoke("keep_video", json!({ "id": vod.id })).unwrap();
    downloading.reached();
    app.yt_dlp.serves(with_channel(&vod, "quill"));
    let refreshed = refresh(&app, vod.id).unwrap().expect("refreshed beside the download");
    assert_eq!(refreshed.info.channel_login.as_deref(), Some("quill"));
    assert!(!app.db().vod(vod.id).unwrap().unwrap().media, "kept before its download was let go");
    downloading.open();
    eventually("its video kept", || app.db().vod(vod.id).unwrap().unwrap().media);
    let kept = app.db().vod(vod.id).unwrap().unwrap();
    assert_eq!(kept.info.channel_login.as_deref(), Some("quill"));
    let ended = app.heard("video-progress").into_iter().rfind(|p| p["id"] == vod.id).unwrap();
    assert_eq!(ended["error"], Value::Null, "{ended}");
}

/// A second Refresh details of a VOD while its first is under way gets
/// nothing to do; another VOD's goes ahead, and once the first ends, its
/// next does (vods.rs `refresh_details`: "None when one for the VOD is
/// under way already: a second press does nothing"). The first is held
/// while the site looks it up.
#[test]
fn a_second_refresh_of_a_vod_under_way_does_nothing_and_another_vods_goes_ahead() {
    let app = TestApp::new();
    let vod = site_vod(&app);
    let other = app.add_site_vod("peertube", "talk-2", "Another talk", 600.0);
    let looking = Gate::new();
    app.yt_dlp.holds_details(&looking);
    // As the page awaits it, on a thread of its own.
    let handle = app.handle().clone();
    let first = thread::spawn(move || tauri::async_runtime::block_on(crate::vods::refresh_details(handle, vod.id)));
    looking.reached();
    assert_eq!(refresh(&app, vod.id).unwrap().map(|v| v.id), None, "a second press does nothing");
    // The site answers what's asked from now at once; the first is still held.
    app.yt_dlp.holds_details(&Gate::opened());
    assert_eq!(refresh(&app, other.id).unwrap().map(|v| v.id), Some(other.id), "another VOD's goes ahead");
    looking.open();
    assert_eq!(first.join().unwrap().unwrap().map(|v| v.id), Some(vod.id));
    assert_eq!(refresh(&app, vod.id).unwrap().map(|v| v.id), Some(vod.id), "its next, once the first ended");
}

/// Sound alone in a video's file type (a browser's recording, a call's) is
/// added as sound, from the start: it plays as a song does, and a clip of it
/// is a sound file, where taken for a video it did neither (core db.rs
/// `Vod::audio_only`: "or a file with no picture in it (`thumb`): the player
/// needs none").
#[test]
fn sound_alone_in_a_videos_file_type_is_added_as_sound() {
    let app = TestApp::new();
    let names = ["Call.webm", "Call.mp4", "Call.mkv", "Call.mov"];
    let (_dir, sound) = user_files(&names, &Media::sound(60.0));
    let (_other, film) = user_files(&["Film.webm"], &Media::video(60.0));
    let added = add_files(&app, &[sound, film].concat());
    assert_eq!(added.errors, Vec::<String>::new());
    let audio_only: Vec<_> = added.vods.iter().map(|v| (v.info.title.as_str(), v.audio_only)).collect();
    assert_eq!(audio_only, [("Call", true), ("Call", true), ("Call", true), ("Call", true), ("Film", false)]);
}

/// A recording whose header doesn't say how long it is (a browser's, one
/// whose program was killed) is added with its length, which the player, a cut
/// and an edit go by (core local.rs `length`).
#[test]
fn a_recording_that_doesnt_say_its_length_is_added_with_it() {
    let app = TestApp::new();
    let recorded = |media: Media| Media { no_length: true, container: "matroska".into(), ..media };
    let (_dir, film) = user_files(&["Recording.webm"], &recorded(Media::video(60.0)));
    let (_other, sound) = user_files(&["Call.webm"], &recorded(Media::sound(90.0)));
    let added = add_files(&app, &[film, sound].concat());
    assert_eq!(added.errors, Vec::<String>::new());
    let rows: Vec<_> = added.vods.iter().map(|v| (v.info.duration, v.audio_only)).collect();
    assert_eq!(rows, [(Some(60.0), false), (Some(90.0), true)]);
}

/// The file picker offers the extensions VODscribe plays, and a file of each
/// is added (vods.rs `media_extensions`: "The file extensions VODscribe
/// accepts, for the file picker"). Decided for 0.7.4: the test pins
/// today's list. On Linux, whose picker tells capitals from small letters, a
/// camera's .MP4 is offered too ("each is a pattern that takes both").
#[test]
fn the_file_picker_takes_the_extensions_vodscribe_plays() {
    let app = TestApp::new();
    let offered = app.invoke("media_extensions", json!({})).unwrap();
    let today =
        ["mp4", "m4v", "mkv", "webm", "mov", "avi", "ts", "flv", "mp3", "m4a", "aac", "wav", "flac", "ogg", "opus"];
    let either = [
        "[mM][pP]4",
        "[mM]4[vV]",
        "[mM][kK][vV]",
        "[wW][eE][bB][mM]",
        "[mM][oO][vV]",
        "[aA][vV][iI]",
        "[tT][sS]",
        "[fF][lL][vV]",
        "[mM][pP]3",
        "[mM]4[aA]",
        "[aA][aA][cC]",
        "[wW][aA][vV]",
        "[fF][lL][aA][cC]",
        "[oO][gG][gG]",
        "[oO][pP][uU][sS]",
    ];
    assert_eq!(offered, if cfg!(target_os = "linux") { json!(either) } else { json!(today) });
    let names = today.iter().map(|ext| format!("File.{ext}")).collect::<Vec<_>>();
    let (_dir, files) = user_files(&names.iter().map(String::as_str).collect::<Vec<_>>(), &Media::video(60.0));
    let added = add_files(&app, &files);
    assert_eq!(added.errors, Vec::<String>::new());
    assert_eq!(added.vods.len(), today.len());
}
