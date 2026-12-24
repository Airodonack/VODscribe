//! The window's page, WebKitGTK's view on Linux, found in the window.

use gtk::prelude::*;
use webkit2gtk::{PolicyDecisionExt, ResponsePolicyDecision, ResponsePolicyDecisionExt, URIRequestExt, WebViewExt};

/// The page's view in `window`.
pub(crate) fn page(window: &crate::WebviewWindow) -> anyhow::Result<gtk::Widget> {
    find_webview(window.gtk_window()?.upcast_ref()).ok_or_else(|| anyhow::anyhow!("no page in the window"))
}

/// Asks `may` about each page `window` would show instead of the one it has,
/// by its address, once its site has answered: refused, the window's page
/// stays just as it is. Not asked about the frames in the page (whether one
/// is a frame isn't known before the answer), nor told of a site that
/// doesn't answer, whose error page is shown.
pub(crate) fn ask_before(window: &crate::WebviewWindow, may: impl Fn(&str) -> bool + 'static) -> anyhow::Result<()> {
    let view = page(window)?.downcast::<webkit2gtk::WebView>().map_err(|_| anyhow::anyhow!("not a web view"))?;
    view.connect_decide_policy(move |_, decision, _| {
        let Some(answer) = decision.downcast_ref::<ResponsePolicyDecision>() else { return false };
        let Some(url) = answer.request().and_then(|request| request.uri()) else { return false };
        if !answer.is_main_frame_main_resource() || may(&url) {
            return false;
        }
        answer.ignore();
        true
    });
    Ok(())
}

/// The page's WebKitGTK view, inside `widget`.
fn find_webview(widget: &gtk::Widget) -> Option<gtk::Widget> {
    if widget.type_().name() == "WebKitWebView" {
        return Some(widget.clone());
    }
    widget.downcast_ref::<gtk::Container>()?.children().iter().find_map(find_webview)
}
