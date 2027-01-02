//! What Twitch has muted of a VOD, asked as the library's commands and
//! queues do, on the kit's network (`Net::twitch_muted`). Each spec's VODs
//! have ids of their own: the specs run at once, and one's answer for a VOD
//! would be another's too.

use serde_json::{Value, json};
use vodscribe_core::testkit::{eventually, yt_dlp};

use crate::testkit::TestApp;

/// The muted stretches the page was last told VOD `id` has.
fn told(app: &TestApp, id: i64) -> Option<Value> {
    app.heard("vod").into_iter().rfind(|v| v["id"] == id).map(|v| v["muted"].clone())
}

/// A Twitch VOD added has what Twitch muted of it, and the page is told
/// (muted.rs: "it's asked when a VOD is added"; `look_up`: "tells the page
/// if that's news").
#[test]
fn a_twitch_vod_added_has_what_twitch_muted_of_it() {
    let app = TestApp::new();
    let link = "https://www.twitch.tv/videos/3100000011";
    app.yt_dlp.serves(yt_dlp::details("twitch", "v3100000011", link, "A stream", 600.0));
    app.net.twitch_muted("3100000011", &[(0, 180), (180, 60)]);
    let added = app.invoke("add_vod", json!({ "url": link })).unwrap();
    let id = added["vod"]["id"].as_i64().unwrap();
    assert_eq!(added["vod"]["muted"], json!([]), "not waited for");
    app.threads_done();
    assert_eq!(app.db().vod(id).unwrap().unwrap().muted, [(0.0, 240.0)]);
    assert_eq!(told(&app, id), Some(json!([[0.0, 240.0]])));
}

/// Refresh details asks again, as Twitch mutes some time after a
/// broadcast; an answer Twitch can't give changes nothing (muted.rs
/// `look_up`: "what was known stays").
#[test]
fn refresh_details_asks_again_and_a_failure_keeps_what_was_known() {
    let app = TestApp::new();
    let vod = app.add_site_vod("twitch", "3100000012", "Day 3", 600.0);
    app.net.twitch_muted("3100000012", &[(180, 180)]);
    app.invoke("refresh_details", json!({ "vodId": vod.id })).unwrap();
    app.threads_done();
    assert_eq!(told(&app, vod.id), Some(json!([[180.0, 360.0]])));

    let other = app.add_site_vod("twitch", "3100000013", "Day 4", 600.0);
    app.db().set_muted(other.id, &[(0.0, 180.0)]).unwrap();
    // Nothing answers for this one: 404, as a site that's down for a moment.
    app.invoke("refresh_details", json!({ "vodId": other.id })).unwrap();
    app.threads_done();
    assert_eq!(app.db().vod(other.id).unwrap().unwrap().muted, [(0.0, 180.0)]);
}

/// Played in Twitch's player, a VOD added before Twitch muted it is asked
/// about, once each time the app is open; a failure to ask isn't that once
/// (muted.rs `muted_asked`).
#[test]
fn playing_it_asks_once_while_the_app_is_open() {
    let app = TestApp::new();
    let vod = app.add_site_vod("twitch", "3100000015", "Day 3", 600.0);
    let muted = || app.db().vod(vod.id).unwrap().unwrap().muted;
    let plays = || {
        app.invoke("muted_asked", json!({ "vodId": vod.id })).unwrap();
        app.threads_done();
    };
    // Nothing answers yet: 404.
    plays();
    assert_eq!(muted(), []);
    app.net.twitch_muted("3100000015", &[(180, 180)]);
    plays();
    assert_eq!(muted(), [(180.0, 360.0)]);
    assert_eq!(told(&app, vod.id), Some(json!([[180.0, 360.0]])));
    // Asked again, this would come back.
    app.db().set_muted(vod.id, &[]).unwrap();
    plays();
    assert_eq!(muted(), []);
}

/// Its video downloaded, for a clip or an edit, asks too: what came is
/// silent where Twitch muted it (muted.rs: "again as its video or sound is
/// downloaded").
#[test]
fn a_download_of_its_video_asks_what_is_muted() {
    let app = TestApp::new();
    let vod = app.add_site_vod("twitch", "3100000014", "Day 3", 600.0);
    app.net.twitch_muted("3100000014", &[(180, 180)]);
    app.invoke("keep_video", json!({ "id": vod.id })).unwrap();
    eventually("what's muted known", || app.db().vod(vod.id).unwrap().unwrap().muted == [(180.0, 360.0)]);
}

/// Another site's VOD, and a clip, ask nothing of it (muted.rs `look_up`:
/// "Nothing for a VOD that isn't Twitch's, or a clip").
#[test]
fn another_sites_vod_and_a_clip_ask_nothing() {
    let app = TestApp::new();
    let youtube = app.add_site_vod("youtube", "noa29qsTc4g", "Day 3", 600.0);
    let clip = app.add_site_vod("twitch", "CoweringRudeDiamondMikeHogu-somPr5Um-WHGc4ga", "A clip", 30.0);
    for vod in [&youtube, &clip] {
        // Were it asked, this would be the answer.
        app.net.twitch_muted(&vod.info.platform_id, &[(0, 180)]);
        super::look_up(app.handle(), vod);
    }
    app.threads_done();
    assert_eq!((told(&app, youtube.id), told(&app, clip.id)), (None, None));
}
