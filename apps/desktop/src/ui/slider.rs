//! A slider with a few places to stop at. The thumb is always on one of them:
//! dragging jumps from stop to stop, so what is shown is what is set.

use std::cell::Cell;
use std::rc::Rc;

use gpui::prelude::FluentBuilder as _;
use gpui::*;

use super::button::focus_ring;
use super::motion::{QUICK, glide};
use crate::theme::{self, at, color};

type Pick = Rc<dyn Fn(usize, &mut Window, &mut App)>;

/// One place to stop: the short words under the track, and the full ones that a
/// screen reader says.
pub struct Stop {
    pub label: SharedString,
    pub spoken: SharedString,
}

#[derive(IntoElement)]
pub struct Slider {
    id: ElementId,
    name: SharedString,
    stops: Vec<Stop>,
    chosen: usize,
    disabled: bool,
    pick: Pick,
}

/// `pick` gets the index of the stop, each time another one is reached.
pub fn slider(
    id: impl Into<ElementId>,
    name: impl Into<SharedString>,
    stops: Vec<Stop>,
    chosen: usize,
    pick: impl Fn(usize, &mut Window, &mut App) + 'static,
) -> Slider {
    Slider {
        id: id.into(),
        name: name.into(),
        chosen: chosen.min(stops.len().saturating_sub(1)),
        stops,
        disabled: false,
        pick: Rc::new(pick),
    }
}

impl Slider {
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

const THUMB: f32 = 20.;
const TRACK: f32 = 6.;
const AREA: f32 = 36.;
const LABEL: f32 = 80.;

/// Shared by the frames of one drag.
#[derive(Default)]
struct Hold {
    dragging: Cell<bool>,
    chosen: Cell<usize>,
}

/// The stop nearest to `x`. The first and the last lie at the ends of `line`.
fn nearest(x: Pixels, line: Bounds<Pixels>, count: usize) -> usize {
    let part = ((x - line.left()) / line.size.width).clamp(0., 1.);
    (part * (count - 1) as f32).round() as usize
}

impl RenderOnce for Slider {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let count = self.stops.len().max(1);
        let (chosen, off) = (self.chosen, self.disabled);
        let key = |what: &str| ElementId::Name(format!("{what}-{}", self.name).into());
        let hold = window
            .use_keyed_state(key("hold"), cx, |_, _| Rc::new(Hold::default()))
            .read(cx)
            .clone();
        hold.chosen.set(chosen);
        let centre = |i: f32| i / (count.max(2) - 1) as f32;
        let along = glide(key("thumb"), centre(chosen as f32), None, QUICK, window, cx);

        let pick = self.pick.clone();
        let go = move |to: usize, window: &mut Window, cx: &mut App| {
            if to != chosen {
                pick(to, window, cx);
            }
        };
        let (key_go, less, more) = (go.clone(), go.clone(), go.clone());
        let keys = move |event: &KeyDownEvent, window: &mut Window, cx: &mut App| {
            let modifiers = event.keystroke.modifiers;
            if modifiers.control || modifiers.alt || modifiers.platform {
                return;
            }
            let to = match event.keystroke.key.as_str() {
                "left" | "down" | "pagedown" => chosen.saturating_sub(1),
                "right" | "up" | "pageup" => (chosen + 1).min(count - 1),
                "home" => 0,
                "end" => count - 1,
                _ => return,
            };
            cx.stop_propagation();
            key_go(to, window, cx);
        };

        // Follows the pointer wherever it goes until the button is let go.
        let (drag, grip) = (self.pick.clone(), hold.clone());
        let follow = canvas(
            |_, _, _| (),
            move |line, _, window, _| {
                if off {
                    return;
                }
                // Half a thumb hangs over at each end, and is pressed too.
                let area = line.dilate(px(THUMB / 2. / theme::REM * f32::from(window.rem_size())));
                let (press, moved, let_go) = (grip.clone(), grip.clone(), grip);
                let (on_press, on_move) = (drag.clone(), drag);
                let to = move |hold: &Hold, x, pick: &Pick, window: &mut Window, cx: &mut App| {
                    let stop = nearest(x, line, count);
                    if hold.chosen.replace(stop) != stop {
                        pick(stop, window, cx);
                    }
                };
                window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                    if phase.bubble()
                        && event.button == MouseButton::Left
                        && area.contains(&event.position)
                        && !super::dialog_open()
                    {
                        press.dragging.set(true);
                        to(&press, event.position.x, &on_press, window, cx);
                    }
                });
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                    if phase.bubble() && moved.dragging.get() {
                        if event.pressed_button == Some(MouseButton::Left) {
                            to(&moved, event.position.x, &on_move, window, cx);
                        } else {
                            moved.dragging.set(false);
                        }
                    }
                });
                window.on_mouse_event(move |_: &MouseUpEvent, _, _, _| let_go.dragging.set(false));
            },
        )
        .absolute()
        .inset_0();

        let (fill, thumb) = match off {
            true => (theme::CONTROL_HOVER, theme::TEXT_OFF),
            false => (theme::ON, theme::TEXT),
        };
        let line = |hex| {
            div()
                .absolute()
                .top(at((AREA - TRACK) / 2.))
                .h(at(TRACK))
                .rounded(at(TRACK / 2.))
                .bg(color(hex))
        };
        let dots = (0..count).map(|i| {
            let passed = i <= chosen && !off;
            div()
                .absolute()
                .top(at(AREA / 2. - 1.5))
                .left(relative(centre(i as f32)))
                .ml(at(-1.5))
                .size(at(3.))
                .rounded(at(1.5))
                .bg(color(if passed { theme::TEXT } else { theme::TEXT_OFF }))
        });
        let track = div()
            .id(self.id)
            .role(Role::Slider)
            .aria_label(self.name.clone())
            .aria_value(self.stops[chosen].spoken.clone())
            .aria_numeric_value(chosen as f64)
            .aria_min_numeric_value(0.)
            .aria_max_numeric_value((count - 1) as f64)
            .aria_numeric_value_step(1.)
            .aria_orientation(accesskit::Orientation::Horizontal)
            .h(at(AREA))
            .w_full()
            .px(at(THUMB / 2.))
            .rounded(theme::RADIUS)
            .when(!off, |d| {
                d.tab_index(0)
                    .cursor_pointer()
                    .focus_visible(focus_ring)
                    .on_key_down(keys)
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_a11y_action(accesskit::Action::Decrement, move |_, window, cx| {
                        less(chosen.saturating_sub(1), window, cx)
                    })
                    .on_a11y_action(accesskit::Action::Increment, move |_, window, cx| {
                        more((chosen + 1).min(count - 1), window, cx)
                    })
            })
            .child(
                div()
                    .relative()
                    .size_full()
                    .child(line(theme::CONTROL_HOVER).left_0().right_0())
                    .child(line(fill).left_0().w(relative(along)))
                    .children(dots)
                    .child(
                        div()
                            .absolute()
                            .top(at((AREA - THUMB) / 2.))
                            .left(relative(along))
                            .ml(at(-THUMB / 2.))
                            .size(at(THUMB))
                            .rounded(at(THUMB / 2.))
                            .bg(color(thumb))
                            .shadow(theme::shadow()),
                    )
                    .child(follow),
            );
        // Under their stops; the outer ones end where the thumb does.
        let labels = self.stops.into_iter().enumerate().map(|(i, stop)| {
            let at_it = i == chosen && !off;
            div()
                .absolute()
                .top_0()
                .map(|d| match i {
                    0 => d.left(at(-THUMB / 2.)),
                    i if i + 1 == count => d.right(at(-THUMB / 2.)),
                    i => d
                        .left(relative(centre(i as f32)))
                        .ml(at(-LABEL / 2.))
                        .w(at(LABEL))
                        .text_center(),
                })
                .whitespace_nowrap()
                .text_color(color(match (off, at_it) {
                    (true, _) => theme::TEXT_OFF,
                    (_, true) => theme::TEXT,
                    _ => theme::MUTED,
                }))
                .when(at_it, |d| d.font_weight(FontWeight::MEDIUM))
                .child(stop.label)
        });
        div().flex().flex_col().w_full().child(track).child(
            div().px(at(THUMB / 2.)).child(
                div()
                    .relative()
                    .h(at(20.))
                    .text_size(theme::SMALL)
                    .children(labels),
            ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::nearest;
    use gpui::{Bounds, point, px, size};

    #[test]
    fn the_nearest_stop_is_chosen_and_the_ends_reach() {
        let line = Bounds::new(point(px(100.), px(0.)), size(px(500.), px(36.)));
        for (x, stop) in [
            (0., 0),
            (100., 0),
            (149., 0),
            (151., 1),
            (420., 3),
            (560., 5),
            (900., 5),
        ] {
            assert_eq!(nearest(px(x), line, 6), stop, "at {x}");
        }
    }
}
