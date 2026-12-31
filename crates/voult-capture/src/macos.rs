//! `NSWindow.sharingType`. Since macOS 15.4 recorders that use ScreenCaptureKit
//! are reported to ignore it, and Apple offers nothing in its place, so this
//! covers only the older ways of capturing.

use objc2::MainThreadMarker;
use objc2_app_kit::{NSView, NSWindowSharingType};
use raw_window_handle::RawWindowHandle;

use crate::{Error, Support};

pub fn support() -> Support {
    Support::Partial
}

pub fn set_window(handle: RawWindowHandle, hidden: bool) -> Result<(), Error> {
    let RawWindowHandle::AppKit(handle) = handle else {
        return Err("not an AppKit window".into());
    };
    MainThreadMarker::new().ok_or("not on the main thread")?;
    // SAFETY: the handle holds a live NSView while it is borrowed from the
    // window, and we are on the main thread, where views may be used.
    let view: &NSView = unsafe { handle.ns_view.cast().as_ref() };
    let window = view.window().ok_or("the view has no window yet")?;
    window.setSharingType(match hidden {
        true => NSWindowSharingType::None,
        // The default of AppKit.
        false => NSWindowSharingType::ReadOnly,
    });
    Ok(())
}
