//! The screen the player draws on, a native surface in the window
//! (crates/player `present`), over the page's player box. The page says
//! where its box is (Screen.svelte).

use std::sync::Mutex;

use tauri::Manager;
use vodscribe_player::{Rect, View};

use crate::AppHandle;

/// The native screen, once the window has one.
#[derive(Default)]
pub(crate) struct Screen(Mutex<Option<vodscribe_player::present::Screen>>);

/// Puts the screen in `window`.
pub(crate) fn attach(app: &AppHandle, window: &crate::WebviewWindow) -> anyhow::Result<()> {
    #[cfg(target_os = "linux")]
    {
        // Over the page's view: the box the page reports is in its coordinates.
        let page = crate::webview::page(window)?;
        let screen = vodscribe_player::present::Screen::attach(&page);
        // The page draws the picture itself from then on.
        let told = app.clone();
        screen.on_refused(move || crate::page::emit(&told, "screen-refused", ()));
        *app.state::<Screen>().0.lock().unwrap() = Some(screen);
    }
    #[cfg(windows)]
    {
        let screen = vodscribe_player::present::Screen::attach(window.hwnd()?.0 as isize)?;
        *app.state::<Screen>().0.lock().unwrap() = Some(screen);
    }
    #[cfg(target_os = "macos")]
    {
        // Over the page's WKWebView, from the main thread, where it's handed out.
        let app = app.clone();
        window.with_webview(move |webview| match vodscribe_player::present::Screen::attach(webview.inner()) {
            Ok(screen) => *app.state::<Screen>().0.lock().unwrap() = Some(screen),
            Err(e) => eprintln!("no screen: {e:#}"),
        })?;
    }
    Ok(())
}

/// Whether the window has a screen. In a test, whether the test gave it one
/// (`TestApp::with_screen`): the mock runtime's window has none.
pub(crate) fn attached(app: &AppHandle) -> bool {
    #[cfg(test)]
    return crate::testkit::screen(app).attached();
    #[cfg(not(test))]
    app.state::<Screen>().0.lock().unwrap().is_some()
}

/// Takes the screen away for good, before the window goes or the app ends:
/// the player's thread paints each frame as it comes and isn't stopped, and a
/// paint into a surface torn down under it (the window closed, or the GPU
/// driver's teardown as the program exits) crashed NVIDIA's driver on quit
/// while playing. Waits out a paint under way; none comes after.
pub(crate) fn close(app: &AppHandle) {
    #[cfg(test)]
    return crate::testkit::screen(app).close();
    #[cfg(not(test))]
    if let Some(screen) = app.try_state::<Screen>()
        && let Some(screen) = screen.0.lock().unwrap().as_ref()
    {
        screen.close();
    }
}

/// Shows `frame` on the screen (none: black), if there is one. In a test,
/// the test's screen keeps it (`TestApp::screen`).
pub(crate) fn show(app: &AppHandle, frame: Option<std::sync::Arc<vodscribe_player::decode::Frame>>) {
    #[cfg(test)]
    return crate::testkit::screen(app).show(frame);
    #[cfg(not(test))]
    if let Some(screen) = app.state::<Screen>().0.lock().unwrap().as_ref() {
        screen.show(frame);
    }
}

/// Where the page's player box is, in CSS pixels from the page's top-left
/// corner (none when no player is open), and whether the picture goes under
/// the page there (a site's player in the page over it: `screen_under`
/// says where it can) or over it (as for a file).
/// `view` is the page as it was when it measured the box. Answers whether the
/// picture can show there: where nothing can draw it, the page does
/// (player_frame), as it does once "screen-refused" says so later.
#[tauri::command]
pub(crate) fn set_screen(app: AppHandle, rect: Option<Rect>, under: Option<bool>, view: Option<View>) -> bool {
    let rect = rect.filter(Rect::sane);
    let view = view.filter(View::sane);
    if let Some(screen) = app.state::<Screen>().0.lock().unwrap().as_ref() {
        screen.set_under(under.unwrap_or(false));
        // On macOS the page's pixels are its view's, whatever the screen's.
        #[cfg(target_os = "macos")]
        {
            let _ = view;
            screen.set(rect);
        }
        #[cfg(not(target_os = "macos"))]
        screen.set_measured(rect, view);
        #[cfg(target_os = "linux")]
        return screen.draws();
    }
    true
}

/// Whether the picture can go under the page here: everywhere but X11 (a
/// child window is always over its parent's drawing, where the page is),
/// where the page draws the picture itself instead (player_frame).
#[tauri::command]
pub(crate) fn screen_under() -> bool {
    vodscribe_player::present::can_go_under()
}

/// What the page draws over the picture (captions): the body is RGBA pixels
/// as a canvas gives them (not premultiplied), the `overlay` header its box
/// and size as JSON (`{"rect": Rect, "size": [w, h]}`). An empty body takes
/// it away.
#[tauri::command]
pub(crate) fn set_screen_overlay(app: AppHandle, request: tauri::ipc::Request<'_>) -> Result<(), String> {
    #[derive(serde::Deserialize)]
    struct Placed {
        rect: Rect,
        size: (u32, u32),
    }
    let tauri::ipc::InvokeBody::Raw(rgba) = request.body() else {
        return Err("Send the overlay's pixels as bytes.".into());
    };
    let overlay = if rgba.is_empty() {
        None
    } else {
        let header = request.headers().get("overlay").ok_or("No overlay header.")?;
        let placed: Placed = serde_json::from_slice(header.as_bytes()).map_err(|e| e.to_string())?;
        let max = vodscribe_player::MAX_CSS as u32;
        if !placed.rect.sane() || placed.size.0 > max || placed.size.1 > max {
            return Err("The overlay is larger than a screen.".into());
        }
        if rgba.len() as u64 != placed.size.0 as u64 * placed.size.1 as u64 * 4 {
            return Err("The overlay's pixels don't fill its size.".into());
        }
        let mut pixels = rgba.clone();
        for p in pixels.as_chunks_mut::<4>().0 {
            let a = p[3] as u16;
            for c in &mut p[..3] {
                *c = ((*c as u16 * a + 127) / 255) as u8;
            }
        }
        Some(std::sync::Arc::new(vodscribe_player::Overlay::new(placed.rect, placed.size, pixels)))
    };
    if let Some(screen) = app.state::<Screen>().0.lock().unwrap().as_ref() {
        screen.overlay(overlay);
    }
    Ok(())
}
