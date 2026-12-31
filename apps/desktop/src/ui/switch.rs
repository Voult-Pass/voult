//! A switch, a tick box for lists of choices, and one of several to pick.

use gpui::prelude::FluentBuilder as _;
use gpui::*;

use super::button::focus_ring;
use super::motion::{QUICK, glide};
use super::person::Person;
use crate::theme::{self, at, color};

type Handler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;
type Pick = Box<dyn Fn(&mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct Switch {
    id: ElementId,
    name: SharedString,
    on: bool,
    person_only: bool,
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
        person_only: false,
        handler: Box::new(handler),
    }
}

impl Switch {
    /// As [`super::Button::person_only`]: for switching something on that gives
    /// something away.
    pub fn person_only(mut self) -> Self {
        self.person_only = true;
        self
    }
}

impl RenderOnce for Switch {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (on, wide, high, knob) = (self.on, 40., 24., 18.);
        let person = self.person_only.then(|| Person::of(&self.id, window, cx));
        let along = glide(
            ElementId::Name(format!("switch-{}", self.name).into()),
            f32::from(u8::from(on)),
            None,
            QUICK,
            window,
            cx,
        );
        let switch = div()
            .id(self.id)
            .role(Role::Switch)
            .aria_label(self.name)
            .aria_toggled(if on { Toggled::True } else { Toggled::False })
            .map(|d| match &person {
                Some(person) => d.track_focus(&person.focus.clone().tab_stop(true)),
                None => d.tab_index(0),
            })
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
            .child(
                div()
                    .absolute()
                    .top(at((high - knob) / 2.))
                    .left(at(3. + (wide - knob - 6.) * along))
                    .size(at(knob))
                    .rounded(at(knob / 2.))
                    .bg(color(theme::TEXT)),
            );
        let handler = self.handler;
        match person {
            Some(person) => {
                let focus = person.focus.clone();
                person
                    .guard(switch, &focus)
                    .on_click(move |event, window, cx| {
                        if person.pressed(event) {
                            handler(event, window, cx)
                        }
                    })
            }
            None => switch.on_click(handler),
        }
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

/// One of several, of which one can be picked: what the button of the form then
/// acts on. `person_only`, as picking decides what that button gives away.
pub fn radio(
    id: impl Into<ElementId>,
    title: impl Into<SharedString>,
    detail: impl Into<SharedString>,
    chosen: bool,
    on_pick: impl Fn(&mut Window, &mut App) + 'static,
) -> Radio {
    Radio {
        id: id.into(),
        title: super::shown(title),
        detail: super::shown(detail),
        chosen,
        on_pick: Box::new(on_pick),
    }
}

#[derive(IntoElement)]
pub struct Radio {
    id: ElementId,
    title: SharedString,
    detail: SharedString,
    chosen: bool,
    on_pick: Pick,
}

impl RenderOnce for Radio {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let chosen = self.chosen;
        let person = Person::of(&self.id, window, cx);
        let focus = person.focus.clone();
        let name: SharedString = match self.detail.is_empty() {
            true => self.title.clone(),
            false => format!("{}, {}", self.title, self.detail).into(),
        };
        let fill = if chosen { theme::VIOLET } else { theme::LIFT };
        let dot = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(at(18.))
            .rounded(at(9.))
            .border_1()
            .border_color(color(if chosen { theme::RING } else { theme::TEXT_OFF }))
            .when(chosen, |d| {
                d.child(div().size(at(8.)).rounded(at(4.)).bg(color(theme::RING)))
            });
        let row = div()
            .id(self.id)
            .role(Role::RadioButton)
            .aria_label(name)
            .aria_toggled(if chosen {
                Toggled::True
            } else {
                Toggled::False
            })
            .track_focus(&focus.clone().tab_stop(true))
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .gap_3()
            .px_3()
            .py_2()
            .rounded(theme::RADIUS)
            .cursor_pointer()
            .when(chosen, |d| d.bg(color(fill)))
            // In both states: GPUI bug, see `ui::nav_row`.
            .hover(move |s| s.bg(color(fill)))
            .focus_visible(focus_ring)
            .child(dot)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(div().font_weight(FontWeight::MEDIUM).child(self.title))
                    .when(!self.detail.is_empty(), |d| {
                        d.child(
                            div()
                                .text_size(theme::SMALL)
                                .text_color(color(if chosen {
                                    theme::MUTED_ON_VIOLET
                                } else {
                                    theme::MUTED
                                }))
                                .child(self.detail),
                        )
                    }),
            );
        let on_pick = self.on_pick;
        person
            .guard(row, &focus)
            .on_click(move |event, window, cx| {
                if person.pressed(event) {
                    on_pick(window, cx)
                }
            })
    }
}
