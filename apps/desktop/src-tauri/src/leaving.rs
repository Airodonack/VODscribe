//! The window kept on the app's page. A link the page doesn't open itself
//! (the web view's own menu has Open Link) would take the window to the
//! site, with no way back to the app: it opens in the user's browser
//! instead. The frames in the page, the sites' players, go where they like.

use tauri::{Manager, Url};

use crate::{AppHandle, AppState, WebviewWindow};

/// Whether `url` is the app's own page, which is served from `home`.
pub(crate) fn ours(url: &Url, home: &Url) -> bool {
    url.origin() == home.origin() || url.scheme() == "about"
}

/// Opens `url` in the user's browser: a web page's (`https`), as the page
/// itself may (capabilities/default.json), and nothing else.
pub(crate) fn to_browser(app: &AppHandle, url: &Url) {
    if url.scheme() != "https" {
        return;
    }
    if let Err(e) = crate::system::open_link(app, url.as_str()) {
        eprintln!("A link couldn't be opened in the browser: {e}");
    }
}

/// On Linux a site is refused before it takes the page's place, so what's
/// open in the app stays as it is.
#[cfg(target_os = "linux")]
pub(crate) fn refuse(window: &WebviewWindow, home: Url) -> anyhow::Result<()> {
    let app = window.app_handle().clone();
    crate::webview::ask_before(window, move |url| {
        let Ok(url) = url.parse() else { return true };
        let ours = ours(&url, &home);
        if !ours {
            to_browser(&app, &url);
        }
        ours
    })
}

/// `window` shows the page at `url`: if it isn't the app's, the app's is put
/// back, as at a start, and `url` goes to the browser.
pub(crate) fn shown(window: &WebviewWindow, url: &Url, home: &Url) {
    if ours(url, home) {
        return;
    }
    // What the page was playing went on without it, with nothing to stop it.
    if window.try_state::<AppState>().is_some() {
        crate::player::close(window.app_handle());
    }
    to_browser(window.app_handle(), url);
    if let Err(e) = window.navigate(home.clone()) {
        eprintln!("The app's page couldn't be put back: {e}");
    }
}

#[cfg(test)]
mod tests;
