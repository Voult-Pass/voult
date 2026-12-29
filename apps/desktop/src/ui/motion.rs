//! Motion that explains a change, and nothing else. A value glides to where it
//! should be, from wherever it is: a new target in the middle of a glide turns
//! it round at once. Frames are asked for only while something moves, and not
//! at all when the user wants no motion.

use std::time::{Duration, Instant};

use gpui::*;

/// Something small changes in place: a switch, a thumb.
pub const QUICK: Duration = Duration::from_millis(90);
/// Something comes in or leaves: the sheet, a dialog.
pub const SETTLE: Duration = Duration::from_millis(150);

struct Glide {
    from: f32,
    to: f32,
    began: Option<Instant>,
}

impl Glide {
    fn at(&self, time: Duration) -> f32 {
        let Some(began) = self.began else {
            return self.to;
        };
        let t = (began.elapsed().as_secs_f32() / time.as_secs_f32()).min(1.);
        // Fast at first: the change shows in the first frame.
        let eased = 1. - (1. - t).powi(3);
        self.from + (self.to - self.from) * eased
    }
}

/// The value to draw now on the way to `target`. It starts at `target`, or at
/// `start` if the thing should come in from somewhere when it first appears.
/// `id` names it within the element or view being drawn.
pub fn glide(
    id: impl Into<ElementId>,
    target: f32,
    start: Option<f32>,
    time: Duration,
    window: &mut Window,
    cx: &mut App,
) -> f32 {
    let still = cx.reduce_motion();
    let state = window.use_keyed_state(id, cx, |_, _| {
        let from = start.unwrap_or(target);
        Glide {
            from,
            to: target,
            began: (from != target && !still).then(Instant::now),
        }
    });
    // Without a notification: this frame is already drawing it.
    let now = state.update(cx, |glide, _| {
        if glide.to != target {
            glide.from = glide.at(time);
            glide.to = target;
            glide.began = (!still).then(Instant::now);
        }
        if glide.began.is_some_and(|b| b.elapsed() >= time) {
            glide.began = None;
        }
        (glide.at(time), glide.began.is_some())
    });
    if now.1 {
        window.request_animation_frame();
    }
    now.0
}
