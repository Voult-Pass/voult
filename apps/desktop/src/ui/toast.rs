//! One short message at the bottom of the window, gone after a few seconds, and
//! spoken by a screen reader as it appears.

use std::time::Duration;

use gpui::*;

use super::motion::{SETTLE, glide};
use crate::theme::{self, at, color};

#[derive(Default)]
struct Toast {
    text: Option<SharedString>,
    serial: u64,
}
impl Global for Toast {}

const SHOWN_FOR: Duration = Duration::from_secs(4);

/// Shows `text`. Never put secrets in it.
pub fn toast(cx: &mut App, text: impl Into<SharedString>) {
    let text = super::shown(text);
    let toast = cx.default_global::<Toast>();
    toast.text = Some(text);
    toast.serial += 1;
    let serial = toast.serial;
    cx.refresh_windows();
    cx.spawn(async move |cx| {
        cx.background_executor().timer(SHOWN_FOR).await;
        cx.update(|cx| {
            let toast = cx.default_global::<Toast>();
            if toast.serial == serial {
                toast.text = None;
                cx.refresh_windows();
            }
        });
    })
    .detach();
}

/// The overlay, drawn by [`super::frame`] above everything else.
pub(super) fn layer(window: &mut Window, cx: &mut App) -> Option<impl IntoElement> {
    let toast = cx.try_global::<Toast>()?;
    let (text, serial) = (toast.text.clone()?, toast.serial);
    let risen = glide(("toast-rise", serial), 1., Some(0.), SETTLE, window, cx);
    Some(deferred(
        div()
            .absolute()
            .bottom(at(16. + 8. * risen))
            .opacity(risen)
            .w_full()
            .flex()
            .justify_center()
            .child(Announced {
                // A new node for each message, so that the same words are
                // spoken again.
                serial,
                text: text.clone(),
                child: div()
                    .px_4()
                    .py(at(10.))
                    .rounded(theme::SHEET_RADIUS)
                    .bg(color(theme::CONTROL))
                    .shadow(theme::shadow())
                    .font_weight(FontWeight::MEDIUM)
                    .child(text)
                    .into_any_element(),
            }),
    ))
}

/// A polite live region. GPUI's `div` cannot say that it is one, and without it
/// no screen reader mentions a message that does not take the focus.
struct Announced {
    serial: u64,
    text: SharedString,
    child: AnyElement,
}

impl Element for Announced {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        Some(("toast", self.serial).into())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn a11y_role(&self) -> Option<Role> {
        Some(Role::Status)
    }

    fn write_a11y_info(&self, node: &mut accesskit::Node) {
        node.set_label(self.text.to_string());
        node.set_live(accesskit::Live::Polite);
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
    }
}
