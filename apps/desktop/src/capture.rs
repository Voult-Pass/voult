//! Keeps the windows out of screenshots, recordings and shared screens, unless
//! the user allows it in Settings. What the systems can do: `voult-capture`.

use gpui::{App, Window};
use logger::Metadata;

use crate::startup::Choice;
use crate::{APP_ID, LOG};

/// The app works without it, so a failure is only reported.
fn report(result: Result<(), voult_capture::Error>) {
    if let Err(error) = result {
        LOG.warn(
            format_args!("cannot change whether screen captures show Voult: {error}"),
            Metadata::new(),
        );
    }
}

/// For systems that hide the windows of an app, before one is opened. Nothing
/// is hidden there unless asked, so with captures allowed there is nothing to do.
pub fn before_window() {
    if Choice::Hidden.is_on() {
        report(voult_capture::set_app(APP_ID, true));
    }
}

/// For systems that hide single windows.
pub fn cover(window: &Window) {
    if Choice::Hidden.is_on() {
        report(voult_capture::set_window(window, true));
    }
}

/// The choice was changed: applies it to the windows that are open.
pub fn apply(window: &Window, cx: &mut App) {
    let hidden = Choice::Hidden.is_on();
    report(voult_capture::set_app(APP_ID, hidden));
    // The window that is being updated is not reachable through `cx`.
    report(voult_capture::set_window(window, hidden));
    for other in cx.windows() {
        let _ = other.update(cx, |_, window, _| {
            report(voult_capture::set_window(window, hidden))
        });
    }
}
