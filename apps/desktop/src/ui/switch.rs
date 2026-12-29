//! A switch, and a tick box for lists of choices.

use gpui::prelude::FluentBuilder as _;
use gpui::*;

use super::button::focus_ring;
use super::motion::{QUICK, glide};
use crate::theme::{self, at, color};

type Handler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct Switch {
    id: ElementId,
    name: SharedString,
    on: bool,
    handler: Handler,
}

/// On or off, at once. `name` says what is switched, for screen readers: the
/// visible words stand beside it.
pub fn switch(
    id: impl Into<ElementId>,
    name: impl Into<SharedString>,
    on: bool,
    handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Switch {
    Switch {
        id: id.into(),
        name: super::shown(name),
        on,
        handler: Box::new(handler),
    }
}

impl RenderOnce for Switch {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (on, wide, high, knob) = (self.on, 40., 24., 18.);
        let along = glide(
            ElementId::Name(format!("switch-{}", self.name).into()),
            f32::from(u8::from(on)),
            None,
            QUICK,
            window,
            cx,
        );
        div()
            .id(self.id)
            .role(Role::Switch)
            .aria_label(self.name)
            .aria_toggled(if on { Toggled::True } else { Toggled::False })
            .tab_index(0)
            .relative()
            .flex_none()
            .w(at(wide))
            .h(at(high))
            .rounded(at(high / 2.))
            .bg(color(if on { theme::ON } else { theme::CONTROL_HOVER }))
            .cursor_pointer()
            .hover(move |s| {
                s.bg(color(if on { theme::ON } else { theme::CONTROL_HOVER }).opacity(0.85))
            })
            .focus_visible(focus_ring)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(self.handler)
            .child(
                div()
                    .absolute()
                    .top(at((high - knob) / 2.))
                    .left(at(3. + (wide - knob - 6.) * along))
                    .size(at(knob))
                    .rounded(at(knob / 2.))
                    .bg(color(theme::TEXT)),
            )
    }
}

/// A box to tick, with its words. Unlike a switch it takes effect later, with
/// the button of its form.
pub fn checkbox(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    checked: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let label = super::shown(label);
    div()
        .id(id)
        .group("box")
        .role(Role::CheckBox)
        .aria_label(label.clone())
        .aria_toggled(if checked {
            Toggled::True
        } else {
            Toggled::False
        })
        .tab_index(0)
        .flex()
        .flex_none()
        .items_center()
        .gap_3()
        .min_h(theme::CONTROL_HEIGHT)
        .px_2()
        .ml_neg_2()
        .rounded(theme::RADIUS)
        .cursor_pointer()
        .hover(|s| s.bg(color(theme::LIFT)))
        .focus_visible(focus_ring)
        .on_click(on_click)
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(at(20.))
                .rounded(px(6.))
                .border_1()
                .border_color(color(if checked { theme::ON } else { theme::TEXT_OFF }))
                .bg(color(if checked { theme::ON } else { theme::WELL }))
                .when(checked, |d| {
                    d.child(super::icon("check", color(theme::TEXT)))
                }),
        )
        .child(div().flex_1().min_w_0().child(label))
}
