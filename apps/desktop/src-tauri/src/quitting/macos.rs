//! Quit in the app's menu and in the Dock's (and ⌘Q where the page doesn't
//! take it) ask the system to end the app, which tells it only as it ends
//! (tao's `applicationWillTerminate`). The app's delegate is asked first
//! (`applicationShouldTerminate:`), a method tao's has none of: it's added to
//! it here.

use std::ffi::CStr;
use std::sync::OnceLock;

use objc2::ffi::class_addMethod;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Imp, NSObjectProtocol, Sel};
use objc2::{MainThreadMarker, msg_send, sel};
use objc2_app_kit::{NSApplication, NSApplicationTerminateReply};
use objc2_foundation::NSAppleEventManager;

use crate::AppHandle;

/// The app whose delegate is asked.
static APP: OnceLock<AppHandle> = OnceLock::new();

/// Has the system ask `app` before it ends it. Called on the main thread, once
/// the app runs.
pub(crate) fn ask_before_ending(app: &AppHandle) {
    /// An `NSUInteger` returned; the object, the selector and the app passed.
    const TYPES: &CStr = c"Q@:@";
    let Some(main) = MainThreadMarker::new() else { return };
    let Some(delegate) = NSApplication::sharedApplication(main).delegate() else { return };
    let method = sel!(applicationShouldTerminate:);
    if delegate.respondsToSelector(method) || APP.set(app.clone()).is_err() {
        return;
    }
    let class: *const AnyClass = AsRef::<AnyObject>::as_ref(&*delegate).class();
    // SAFETY: the function takes and returns what `TYPES` says, as AppKit
    // calls it, and the class is the live delegate's.
    unsafe {
        let asked: Imp = std::mem::transmute(
            should_terminate as extern "C-unwind" fn(&AnyObject, Sel, *mut AnyObject) -> NSApplicationTerminateReply,
        );
        class_addMethod(class.cast_mut(), method, asked, TYPES.as_ptr());
    }
}

extern "C-unwind" fn should_terminate(_: &AnyObject, _: Sel, _: *mut AnyObject) -> NSApplicationTerminateReply {
    let Some(app) = APP.get() else { return NSApplicationTerminateReply::TerminateNow };
    // Logging out or shutting down isn't held up by a window: told no, the
    // system would call it off.
    if system_ends() || super::may_end(app, |app| crate::exit(app, 0)) {
        NSApplicationTerminateReply::TerminateNow
    } else {
        NSApplicationTerminateReply::TerminateCancel
    }
}

/// Whether the quit asked for is the system's own, which gives a reason with
/// it (`kAEQuitReason`): logging out, restarting or shutting down.
fn system_ends() -> bool {
    const REASON: u32 = u32::from_be_bytes(*b"why?");
    let event = NSAppleEventManager::sharedAppleEventManager().currentAppleEvent();
    event.is_some_and(|event| {
        // SAFETY: as AppKit declares it: a keyword of four characters, and a
        // descriptor or none.
        let reason: Option<Retained<AnyObject>> = unsafe { msg_send![&*event, attributeDescriptorForKeyword: REASON] };
        reason.is_some()
    })
}
