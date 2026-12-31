//! Buttons. Every one is a tab stop with a keyboard-only focus ring, and fires
//! on click, Enter and Space. What gives something away or cannot be undone is
//! `person_only` (`person.rs`).

use std::rc::Rc;

use gpui::prelude::FluentBuilder as _;
use gpui::*;
use gpui_component::tooltip::Tooltip;

use super::icons::icon;
use super::person::Person;
use crate::theme::{self, color};

type Handler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// The 2 px ring, 2 px off the control.
pub fn focus_ring(style: StyleRefinement) -> StyleRefinement {
    let ring = |hex, spread| BoxShadow {
        color: color(hex),
        offset: point(px(0.), px(0.)),
        blur_radius: px(0.),
        spread_radius: px(spread),
        inset: false,
    };
    style.shadow(vec![ring(theme::RING, 4.), ring(theme::GROUND, 2.)])
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Normal,
    /// The main action of a view inside the vault.
    Primary,
    /// The main action at the door: white, as the logo is.
    Door,
    /// Takes something away. Filled, as it is only used where that is confirmed.
    Danger,
    /// Leads to a question about taking something away.
    Careful,
    Link,
    /// No fill: icons and quiet actions.
    Ghost,
}

#[derive(IntoElement)]
pub struct Button {
    id: ElementId,
    label: SharedString,
    kind: Kind,
    icon: Option<&'static str>,
    icon_only: bool,
    disabled: bool,
    busy: bool,
    full: bool,
    tall: bool,
    name: Option<SharedString>,
    focus: Option<FocusHandle>,
    person_only: bool,
    on_click: Option<Handler>,
}

/// A normal button with a text label.
pub fn button(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Button {
    Button {
        id: id.into(),
        label: super::shown(label),
        kind: Kind::Normal,
        icon: None,
        icon_only: false,
        disabled: false,
        busy: false,
        full: false,
        tall: false,
        name: None,
        focus: None,
        person_only: false,
        on_click: None,
    }
}

/// An icon alone. `name` is its tooltip and its name for screen readers.
pub fn icon_button(
    id: impl Into<ElementId>,
    icon: &'static str,
    name: impl Into<SharedString>,
) -> Button {
    let mut b = button(id, name);
    b.kind = Kind::Ghost;
    b.icon = Some(icon);
    b.icon_only = true;
    b
}

impl Button {
    /// The one main action of a view.
    pub fn primary(mut self) -> Self {
        self.kind = Kind::Primary;
        self
    }
    /// The one main action of a step at the door: unlock, first run.
    pub fn door(mut self) -> Self {
        self.kind = Kind::Door;
        self.tall = true;
        self
    }
    /// As high as the fields at the door.
    pub fn tall(mut self) -> Self {
        self.tall = true;
        self
    }
    /// Opens the question that [`Button::danger`] answers.
    pub fn careful(mut self) -> Self {
        self.kind = Kind::Careful;
        self
    }
    /// Takes something away, so it is `person_only` too.
    pub fn danger(mut self) -> Self {
        self.kind = Kind::Danger;
        self.person_only = true;
        self
    }
    /// For what gives something away or cannot be undone: another program cannot
    /// press it through the accessibility interface (`person.rs`).
    pub fn person_only(mut self) -> Self {
        self.person_only = true;
        self
    }
    pub fn link(mut self) -> Self {
        self.kind = Kind::Link;
        self
    }
    pub fn ghost(mut self) -> Self {
        self.kind = Kind::Ghost;
        self
    }
    /// Gives an icon button the fill of a normal one.
    pub fn filled(mut self) -> Self {
        self.kind = Kind::Normal;
        self
    }
    pub fn icon(mut self, name: &'static str) -> Self {
        self.icon = Some(name);
        self
    }
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
    /// Its action is running: looks disabled and ignores presses, but keeps
    /// the keyboard focus it has.
    pub fn busy(mut self, busy: bool) -> Self {
        self.busy = busy;
        self
    }
    /// Stretches to the width of its container.
    pub fn full(mut self) -> Self {
        self.full = true;
        self
    }
    /// A longer name for screen readers than the visible label.
    pub fn name(mut self, name: impl Into<SharedString>) -> Self {
        self.name = Some(super::shown(name));
        self
    }
    /// To give the button focus from code.
    pub fn focus(mut self, handle: &FocusHandle) -> Self {
        self.focus = Some(handle.clone());
        self
    }
    pub fn on_click(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(f));
        self
    }
}

impl RenderOnce for Button {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let person = self.person_only.then(|| Person::of(&self.id, window, cx));
        // A handle of our own, to which the keyboard can be moved.
        let focus = match &person {
            Some(person) => self.focus.clone().or_else(|| Some(person.focus.clone())),
            None => self.focus.clone(),
        };
        // Fill, under the pointer, pressed, text.
        let (bg, hover, down, fg) = match self.kind {
            Kind::Normal => (
                Some(theme::CONTROL),
                theme::CONTROL_HOVER,
                theme::CONTROL_DOWN,
                theme::TEXT,
            ),
            Kind::Primary => (
                Some(theme::PLUM),
                theme::PLUM_HOVER,
                theme::PLUM,
                theme::TEXT,
            ),
            Kind::Door => (
                Some(theme::BRIGHT),
                theme::BRIGHT_HOVER,
                theme::BRIGHT_DOWN,
                theme::GROUND,
            ),
            Kind::Danger => (
                Some(theme::DANGER_FILL),
                theme::DANGER_FILL_HOVER,
                theme::DANGER_FILL,
                theme::TEXT,
            ),
            Kind::Careful => (
                Some(theme::CONTROL),
                theme::CONTROL_HOVER,
                theme::CONTROL_DOWN,
                theme::DANGER,
            ),
            Kind::Link => (None, theme::LIFT, theme::CONTROL_DOWN, theme::RING),
            Kind::Ghost => (None, theme::CONTROL, theme::CONTROL_DOWN, theme::TEXT),
        };
        let off = self.disabled || self.busy;
        // Off is a state to read, not a faded button.
        let (bg, fg) = match off {
            true => (
                bg.map(|_| theme::CONTROL_OFF),
                match self.busy && self.kind != Kind::Door {
                    true => fg,
                    false => theme::TEXT_OFF,
                },
            ),
            false => (bg, fg),
        };
        let label = self.label.clone();
        let tooltip = self.icon_only.then(|| label.clone());
        div()
            .id(self.id)
            .role(Role::Button)
            .aria_label(self.name.unwrap_or_else(|| label.clone()))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .gap_2()
            .h(if self.tall {
                theme::DOOR_CONTROL
            } else {
                theme::CONTROL_HEIGHT
            })
            .map(|d| match self.icon_only {
                true => d.w(theme::CONTROL_HEIGHT),
                // A link's words line up with the text around it.
                false if self.kind == Kind::Link => d.px(theme::at(6.)).mx(theme::at(-6.)),
                false => d.px(theme::at(14.)),
            })
            .when(self.full, |d| d.w_full())
            .rounded(theme::RADIUS)
            .when_some(bg, |d, bg| d.bg(color(bg)))
            .text_color(color(fg))
            .font_weight(FontWeight::MEDIUM)
            .whitespace_nowrap()
            .when(!off, |d| {
                d.cursor_pointer()
                    .hover(move |s| s.bg(color(hover)))
                    .active(move |s| s.bg(color(down)))
            })
            .when(!self.disabled || self.busy, |d| {
                d.map(|d| match &focus {
                    Some(handle) => d.track_focus(&handle.clone().tab_stop(true)),
                    None => d.tab_index(0),
                })
                .focus_visible(focus_ring)
            })
            .when_some(tooltip, |d, text| {
                d.tooltip(move |window, cx| Tooltip::new(text.clone()).build(window, cx))
            })
            // A press on a button must not start a window drag or move focus away.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .when_some(self.icon, |d, name| d.child(icon(name, color(fg))))
            .when(!self.icon_only, |d| d.child(label))
            .map(|d| {
                let Some(f) = self.on_click.filter(|_| !off) else {
                    return d;
                };
                match (person, &focus) {
                    (Some(person), Some(focus)) => {
                        let d = person.guard(d, focus);
                        d.on_click(move |event, window, cx| {
                            if person.pressed(event) {
                                f(event, window, cx)
                            }
                        })
                    }
                    _ => d.on_click(move |event, window, cx| f(event, window, cx)),
                }
            })
    }
}
