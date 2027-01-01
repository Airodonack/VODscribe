//! What the app asks of the system: its desktop, to show a file in its file
//! manager, or open one in the app it opens with, or a link in the browser;
//! the variables it was started with; how it was packaged; the time. The
//! commands ask here rather than the plugins or the process themselves, so
//! in the tests the testkit answers, instead of the person's own desktop
//! (`testkit::Desktop`), the process every test shares (`testkit::Env`) or
//! the real clock (`testkit::Clock`).

use std::path::{Path, PathBuf};
use std::time::Instant;

use crate::{AppHandle, CmdResult};

/// Shows `path` selected in the system's file manager.
pub(crate) fn reveal(app: &AppHandle, path: &Path) -> CmdResult<()> {
    #[cfg(test)]
    return crate::testkit::desktop(app).reveal(path);
    #[cfg(not(test))]
    {
        use tauri_plugin_opener::OpenerExt;
        app.opener().reveal_item_in_dir(path).map_err(crate::err)
    }
}

/// Opens `path` (a file, or a folder in the file manager) as the system
/// opens it.
pub(crate) fn open(app: &AppHandle, path: &Path) -> CmdResult<()> {
    #[cfg(test)]
    return crate::testkit::desktop(app).open(path);
    #[cfg(not(test))]
    {
        // (Not the plugin's `open_path` on the app, which takes text: a path
        // that isn't UTF-8, as one on Linux may be, would lead nowhere.)
        let _ = app;
        tauri_plugin_opener::open_path(path, None::<&str>).map_err(crate::err)
    }
}

/// Opens `url` in the user's browser.
pub(crate) fn open_link(app: &AppHandle, url: &str) -> CmdResult<()> {
    #[cfg(test)]
    return crate::testkit::desktop(app).open(Path::new(url));
    #[cfg(not(test))]
    {
        use tauri_plugin_opener::OpenerExt;
        app.opener().open_url(url, None::<String>).map_err(crate::err)
    }
}

/// The variable `name` the app was started with, if it was. In a test, the
/// test's own (`TestApp::started_with`): the tests run at once, in one process.
pub(crate) fn var(app: &AppHandle, name: &str) -> Option<String> {
    #[cfg(test)]
    return crate::testkit::env(app).var(name);
    #[cfg(not(test))]
    {
        let _ = app;
        std::env::var(name).ok()
    }
}

/// Whether this copy came in a package Tauri's bundler made, which it stamps
/// into the binary. In a test, once the test says so (`TestApp::packaged`).
pub(crate) fn packaged(app: &AppHandle) -> bool {
    #[cfg(test)]
    return crate::testkit::env(app).packaged();
    #[cfg(not(test))]
    {
        let _ = app;
        tauri::utils::platform::bundle_type().is_some()
    }
}

/// The folder the app's resources are installed in (/usr/lib/vodscribe on
/// Linux). In a test, the test's own (`TestApp::ships`).
pub(crate) fn resource_dir(app: &AppHandle) -> Option<PathBuf> {
    #[cfg(test)]
    return Some(crate::testkit::resource_dir(app));
    #[cfg(not(test))]
    {
        use tauri::Manager;
        app.path().resource_dir().ok()
    }
}

/// The time now, for what goes by it (a cut's progress, sent at most so
/// often; how long a VOD's work is waited for). In a test, the test's clock, which stands still till the test
/// moves it (`TestApp::clock`).
pub(crate) fn now(app: &AppHandle) -> Instant {
    #[cfg(test)]
    return crate::testkit::clock(app).now();
    #[cfg(not(test))]
    {
        let _ = app;
        Instant::now()
    }
}
