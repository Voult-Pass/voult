//! Out of the door: a wave of dots runs from the bolt over the whole window.
//! Before it stands the door, behind it the vault, which can already be used.

use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::*;

use super::storm::{order, tones};
use super::{Art, Sky, pixels, split};
use crate::theme::{self, color};
use crate::ui;

const TAKES: Duration = Duration::from_millis(460);
/// The window is painted in squares of 8 x 8 dots.
const SIDE: usize = 8;
const SQUARE: Pixels = px(24.);
/// Steps from no dot of a square to all of them.
const LEVELS: usize = 16;
/// How deep the wave is.
const BAND: f32 = 300.;

/// Every step of a square, in the colours the wave has from front to back.
pub type Stencils = [Vec<Arc<RenderImage>>; 3];

pub fn stencils(renderer: &SvgRenderer) -> Option<Stencils> {
    let of = |tone: usize| {
        (1..=LEVELS)
            .map(|level| {
                // Twice the usual size, which is sharp enough for its half second.
                let much = level as f32 / LEVELS as f32;
                let on = |x, y| order(x, y) < much;
                let file = pixels::stencil(SIDE, 6, tones()[tone], on);
                let image = Image::from_bytes(ImageFormat::Bmp, file);
                image.to_image_data(renderer.clone()).ok()
            })
            .collect::<Option<Vec<_>>>()
    };
    Some([of(4)?, of(3)?, of(2)?])
}

pub struct Crossing {
    began: Instant,
    /// The door as it was last seen.
    door: Option<Arc<RenderImage>>,
}

impl Crossing {
    /// `None` when the user wants no motion.
    pub fn begin(art: Option<&Entity<Art>>, cx: &App) -> Option<Self> {
        (!cx.reduce_motion()).then(|| Self {
            began: Instant::now(),
            door: art.and_then(|art| art.read(cx).image.clone()),
        })
    }

    /// The layer for this frame, or `None` once it is over. It has no hitbox,
    /// no focus, and nothing for a screen reader.
    pub fn layer(&self, window: &Window, cx: &App) -> Option<impl IntoElement + use<>> {
        let t = self.began.elapsed().as_secs_f32() / TAKES.as_secs_f32();
        if t >= 1. {
            return None;
        }
        window.request_animation_frame();
        let door = self.door.clone();
        let left = split(window);
        let corners = ui::corners(window, cx);
        let layer = canvas(
            |_, _, _| (),
            move |area, _, window, cx| paint(area, t, door, left, corners, window, cx),
        )
        .absolute()
        .inset_0();
        Some(deferred(layer).with_priority(3))
    }
}

fn paint(
    area: Bounds<Pixels>,
    t: f32,
    door: Option<Arc<RenderImage>>,
    left: Option<Pixels>,
    corners: Corners<Pixels>,
    window: &mut Window,
    cx: &App,
) {
    let Some(stencils) = &cx.global::<Sky>().stencils else {
        return;
    };
    let art = left.map(|left| {
        let origin = area.origin + point(left, px(0.));
        Bounds::from_corners(origin, area.bottom_right())
    });
    let from = art.unwrap_or(area).center();
    let far = |p: Point<Pixels>| f32::from(p.x - from.x).hypot(f32::from(p.y - from.y));
    let longest = far(area.origin).max(far(area.bottom_right()));
    // Fast at first, as a shock is.
    let front = (1. - (1. - t).powf(1.7)) * (longest + BAND);

    let (across, down) = (area.size.width / SQUARE, area.size.height / SQUARE);
    for y in 0..down.ceil() as usize {
        for x in 0..across.ceil() as usize {
            let origin = area.origin + point(SQUARE * x as f32, SQUARE * y as f32);
            let square = Bounds::new(origin, size(SQUARE, SQUARE));
            // An uneven front, the same in every frame.
            let ragged = (order(x * 5 + y * 3, y * 5 + x) - 0.5) * 70.;
            let passed = (front - far(square.center()) + ragged) / BAND;
            if passed >= 1. {
                continue;
            }
            // It rises over the door and falls off the vault.
            let (before, much) = match passed {
                ..0. => (true, 0.),
                ..0.3 => (true, passed / 0.3),
                _ => (false, (1. - passed) / 0.7),
            };
            let visible = square.intersect(&area);
            // Only the squares in the corners of the window are cut round.
            let round =
                |at: Point<Pixels>, r: Pixels| if visible.contains(&at) { r } else { px(0.) };
            let last = area.bottom_right() - point(px(1.), px(1.));
            let radii = Corners {
                top_left: round(area.origin, corners.top_left),
                top_right: round(point(last.x, area.top()), corners.top_right),
                bottom_right: round(last, corners.bottom_right),
                bottom_left: round(point(area.left(), last.y), corners.bottom_left),
            };
            if before {
                window.paint_quad(fill(visible, color(theme::GROUND)).corner_radii(radii));
                if let (Some(art), Some(door)) = (art, &door) {
                    let part = visible.intersect(&art);
                    if part.size.width > px(0.) {
                        let _ = window.paint_image(part, art, radii, door.clone(), 0, false);
                    }
                }
            }
            let level = (much * LEVELS as f32) as usize;
            if level > 0 {
                let tone = match passed {
                    ..0.42 => 0,
                    ..0.68 => 1,
                    _ => 2,
                };
                let image = stencils[tone][level.min(LEVELS) - 1].clone();
                let _ = window.paint_image(visible, square, radii, image, 0, false);
            }
        }
    }
}
