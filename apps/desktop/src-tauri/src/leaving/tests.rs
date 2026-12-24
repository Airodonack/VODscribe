//! The window kept on the app's page (leaving.rs), on Tauri's mock runtime,
//! whose window says where it was last taken.

use std::path::PathBuf;

use serde_json::json;

use super::*;
use crate::testkit::TestApp;

const HOME: &str = "http://localhost:41723/";
const SITE: &str = "https://www.twitch.tv/quill";

fn url(at: &str) -> Url {
    at.parse().unwrap()
}

/// The app with its window's page at `at`, once the guard has seen it.
fn taken_to(at: &str) -> (TestApp, WebviewWindow) {
    let app = TestApp::new();
    let window = app.handle().get_webview_window("main").unwrap();
    window.navigate(url(at)).unwrap();
    shown(&window, &url(at), &url(HOME));
    (app, window)
}

#[test]
fn the_apps_own_pages_are_left_alone() {
    for at in [HOME, "http://localhost:41723/index.html?a#b", "about:blank"] {
        let (app, window) = taken_to(at);
        assert_eq!(window.url().unwrap(), url(at));
        assert!(app.desktop().opened().is_empty(), "{at}");
    }
}

#[test]
fn a_site_in_the_window_goes_to_the_browser_and_the_app_comes_back() {
    let (app, window) = taken_to(SITE);
    assert_eq!(window.url().unwrap(), url(HOME));
    assert_eq!(app.desktop().opened(), [PathBuf::from(SITE)]);
}

/// Another port of this computer is another program's; only `https` goes to
/// the browser (leaving.rs `to_browser`).
#[test]
fn what_isnt_a_web_page_is_left_without_opening_it() {
    for at in ["http://localhost:41724/", "http://127.0.0.1:41723/", "file:///etc/passwd", "data:text/html,x"] {
        let (app, window) = taken_to(at);
        assert_eq!(window.url().unwrap(), url(HOME), "{at}");
        assert!(app.desktop().opened().is_empty(), "{at}");
    }
}

/// leaving.rs `shown`: "What the page was playing went on without it".
#[test]
fn what_was_playing_stops_with_the_page() {
    let app = TestApp::new();
    app.with_screen();
    let vod = app.add_video_file("a.mp4", 60.0);
    app.invoke("player_open", json!({ "id": vod.id, "at": 1.0, "play": false })).unwrap();
    let window = app.handle().get_webview_window("main").unwrap();
    shown(&window, &url(HOME), &url(HOME));
    app.invoke("player_pause", json!({})).expect("still open");
    shown(&window, &url(SITE), &url(HOME));
    assert!(app.invoke("player_pause", json!({})).is_err(), "still playing");
}
