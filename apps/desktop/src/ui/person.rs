//! Controls that only a person may press: those that give something away or
//! cannot be undone (plan `agent-access` 6.2).
//!
//! Any program of the user can talk to the accessibility interface, and for a
//! press from there the toolkit makes up a mouse press in the middle of the
//! element. So two things:
//!
//! - Such a press on the control itself only moves the keyboard to it. A screen
//!   reader user then presses Enter, which arrives as a real key.
//! - A made-up press on something bigger can land on the control too. So a mouse
//!   press counts only where the pointer itself was last seen over the control:
//!   a made-up press moves no pointer.

use std::cell::Cell;
use std::rc::Rc;

use gpui::prelude::FluentBuilder as _;
use gpui::*;

/// How far a press may be from where the pointer was last seen and still be that
/// pointer's.
const SAME_PLACE: f32 = 1.;

/// What such a control remembers between frames.
#[derive(Clone)]
pub struct Person {
    /// For the accessibility interface to move the keyboard to.
    pub focus: FocusHandle,
    /// Where the pointer was last seen over the control, until it leaves.
    pointer: Rc<Cell<Option<Point<Pixels>>>>,
}

impl Person {
    /// The one of the control with this id. Call while drawing it.
    pub fn of(id: &ElementId, window: &mut Window, cx: &mut App) -> Self {
        window
            .use_keyed_state(id.clone(), cx, |_, cx| Person {
                focus: cx.focus_handle(),
                pointer: Rc::default(),
            })
            .read(cx)
            .clone()
    }

    /// Adds to `control` what it needs. `focus` is the handle it is tracked by.
    pub fn guard(&self, control: Stateful<Div>, focus: &FocusHandle) -> Stateful<Div> {
        let focus = focus.clone();
        control
            .when(!left_to_the_toolkit(), |d| {
                d.on_a11y_action(AccessibleAction::Click, move |_, window, cx| {
                    window.focus(&focus, cx)
                })
            })
            .child(watch(self.pointer.clone()))
    }

    /// Whether this is a press of a person. To be asked in the click handler.
    pub fn pressed(&self, event: &ClickEvent) -> bool {
        match event {
            ClickEvent::Mouse(click) => under_pointer(self.pointer.get(), click.up.position),
            // Keys and fingers cannot be made up through that interface.
            ClickEvent::Keyboard(_) | ClickEvent::Touch(_) => true,
        }
    }
}

fn under_pointer(seen: Option<Point<Pixels>>, press: Point<Pixels>) -> bool {
    seen.is_some_and(|seen| {
        f32::from(seen.x - press.x).abs() <= SAME_PLACE
            && f32::from(seen.y - press.y).abs() <= SAME_PLACE
    })
}

/// Follows the pointer over the control it lies on. It takes no room and no
/// presses.
fn watch(pointer: Rc<Cell<Option<Point<Pixels>>>>) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let seen = pointer.clone();
            // While capturing: nothing drawn above can keep it from here.
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, _| {
                if phase == DispatchPhase::Capture {
                    seen.set(bounds.contains(&event.position).then_some(event.position));
                }
            });
            window.on_mouse_event(move |_: &MouseExitEvent, phase, _, _| {
                if phase == DispatchPhase::Capture {
                    pointer.set(None);
                }
            });
        },
    )
    .absolute()
    .inset_0()
}

/// Debug builds only, for the test of the second rule: a press from the
/// accessibility interface is then made into a mouse press as usual.
fn left_to_the_toolkit() -> bool {
    cfg!(debug_assertions) && std::env::var_os("VOULT_TEST_MADE_UP_PRESS").is_some()
}

#[cfg(test)]
mod tests {
    // Not `super::*`: see `daemon.rs`.
    use gpui::{point, px};

    use super::under_pointer;

    #[test]
    fn a_press_counts_only_where_the_pointer_is() {
        let at = |x: f32, y: f32| point(px(x), px(y));
        assert!(under_pointer(Some(at(10., 20.)), at(10., 20.)));
        assert!(under_pointer(Some(at(10.4, 20.)), at(10., 20.6)));
        // Never there, gone again, or somewhere else on the control.
        assert!(!under_pointer(None, at(10., 20.)));
        assert!(!under_pointer(Some(at(10., 20.)), at(40., 20.)));
        assert!(!under_pointer(Some(at(10., 20.)), at(10., 23.)));
    }
}
