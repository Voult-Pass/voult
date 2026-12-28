//! From the door into the vault, in the manner of the look the door had: a
//! light that crosses the window, text that falls away, lines that open. The
//! vault lies under it from the first frame and can already be used.

use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::*;

use super::looks::{ACROSS, DOWN, Look, glyph};
use super::pixels::{self, order};
use super::{Art, Sky, split};
use crate::theme::{self, color};
use crate::ui;

const TAKES: Duration = Duration::from_millis(460);

/// Characters to one square of the falling text, and its size.
const SQUARE: (usize, usize) = (3, 2);
/// Steps from none of its characters to all of them.
const LEVELS: usize = 6;
/// Different texts, so that no pattern shows.
const TEXTS: usize = 8;

/// Squares of text, by how many of the characters are there.
pub type Stencils = Vec<Arc<RenderImage>>;

pub fn stencils(renderer: &SvgRenderer) -> Option<Stencils> {
    (0..TEXTS * LEVELS)
        .map(|i| {
            let (text, level) = (i / LEVELS, i % LEVELS + 1);
            let on = |x: usize, y: usize| {
                let nth = y / DOWN * SQUARE.0 + x / ACROSS;
                (nth * 5 + text) % LEVELS < level
                    && glyph(
                        (nth * 7 + level * 3 + text * 11 + text * nth) as u32,
                        x % ACROSS,
                        y % DOWN,
                    )
            };
            let dots = (SQUARE.0 * ACROSS, SQUARE.1 * DOWN);
            let file = pixels::stencil(dots, 4, [0x9C, 0x88, 0x9A], on);
            let image = Image::from_bytes(ImageFormat::Bmp, file);
            image.to_image_data(renderer.clone()).ok()
        })
        .collect()
}

pub struct Crossing {
    began: Instant,
    door: Door,
}

/// The door as it was last seen.
#[derive(Clone, Default)]
struct Door {
    look: Look,
    image: Option<Arc<RenderImage>>,
    size: Size<Pixels>,
}

impl Crossing {
    /// `None` when the user wants no motion.
    pub fn begin(art: Option<&Entity<Art>>, cx: &App) -> Option<Self> {
        let door = art.map(|art| art.read(cx)).map(|art| Door {
            look: art.look,
            image: art.image.clone(),
            size: art.size,
        });
        (!cx.reduce_motion()).then(|| Self {
            began: Instant::now(),
            door: door.unwrap_or_default(),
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
        let (door, left) = (self.door.clone(), split(window));
        let corners = ui::corners(window, cx);
        let layer = canvas(
            |_, _, _| (),
            move |area, _, window, cx| {
                let at = left.unwrap_or(area.size.width);
                let art =
                    Bounds::from_corners(area.origin + point(at, px(0.)), area.bottom_right());
                let view = View {
                    area,
                    art,
                    door,
                    corners,
                };
                match view.door.look {
                    Look::Glass => view.light(t, window),
                    Look::Cipher => view.text(t, window, cx),
                    Look::Print => view.lines(t, window),
                }
            },
        )
        .absolute()
        .inset_0();
        Some(deferred(layer).with_priority(3))
    }
}

struct View {
    area: Bounds<Pixels>,
    art: Bounds<Pixels>,
    door: Door,
    corners: Corners<Pixels>,
}

impl View {
    /// A part of the door that is still there.
    fn still(&self, part: Bounds<Pixels>, window: &mut Window) {
        let part = part.intersect(&self.area);
        if part.size.width <= px(0.) || part.size.height <= px(0.) {
            return;
        }
        // Rounded only where it touches the corners of the window.
        let (a, p, c) = (self.area, part, self.corners);
        let near = |x: Pixels, y: Pixels| (x - y).abs() < px(1.);
        let (l, r) = (near(p.left(), a.left()), near(p.right(), a.right()));
        let (t, b) = (near(p.top(), a.top()), near(p.bottom(), a.bottom()));
        let round = |on: bool, r: Pixels| if on { r } else { px(0.) };
        let radii = Corners {
            top_left: round(t && l, c.top_left),
            top_right: round(t && r, c.top_right),
            bottom_right: round(b && r, c.bottom_right),
            bottom_left: round(b && l, c.bottom_left),
        };
        window.paint_quad(fill(part, color(theme::GROUND)).corner_radii(radii));
        let art = part.intersect(&self.art);
        if let Some(image) = &self.door.image
            && art.size.width > px(0.)
        {
            let whole = Bounds::new(self.art.origin, self.door.size);
            let _ = window.paint_image(art, whole, radii, image.clone(), 0, false);
        }
    }

    /// Glass: the light at the edge crosses the window and takes the door along.
    fn light(&self, t: f32, window: &mut Window) {
        let area = self.area;
        let gone = t * t * (3. - 2. * t);
        let trail = area.size.width * 0.30;
        let front = area.right() - (area.size.width + trail) * gone;
        let rest = Bounds::from_corners(area.origin, point(front, area.bottom()));
        self.still(rest, window);
        let pale = |much: f32| color(0xD9D2E2).opacity(much * (1. - gone * 0.6));
        for (from, to, a, b) in [
            (front - trail * 0.25, front, 0., 0.55),
            (front, front + trail, 0.55, 0.),
        ] {
            let band = Bounds::from_corners(point(from, area.top()), point(to, area.bottom()));
            let seen = band.intersect(&area);
            if seen.size.width > px(0.) {
                // The stops stay with the band where the window cuts it off.
                let at = |x: Pixels| a + (b - a) * ((x - from) / (to - from));
                let fade = linear_gradient(
                    90.,
                    linear_color_stop(pale(at(seen.left())), 0.),
                    linear_color_stop(pale(at(seen.right())), 1.),
                );
                window.paint_quad(fill(seen, fade));
            }
        }
    }

    /// Text: it spreads from the logo and falls away, character by character.
    fn text(&self, t: f32, window: &mut Window, cx: &App) {
        let Some(stencils) = &cx.global::<Sky>().stencils else {
            return;
        };
        const BAND: f32 = 340.;
        let one = size(px(30.), px(32.));
        let from = self.middle();
        let front = (1. - (1. - t).powf(1.6)) * (self.longest() + BAND);
        let across = (self.area.size.width / one.width).ceil() as usize;
        let down = (self.area.size.height / one.height).ceil() as usize;
        for (x, y) in (0..down).flat_map(|y| (0..across).map(move |x| (x, y))) {
            let at = point(one.width * x as f32, one.height * y as f32);
            let square = Bounds::new(self.area.origin + at, one);
            let ragged = (order(x * 5 + y * 3, y * 5 + x) - 0.5) * 120.;
            let passed = (front - far(square.center(), from) + ragged) / BAND;
            if passed >= 1. {
                continue;
            }
            if passed < 0.25 {
                self.still(square, window);
            }
            let much = match passed {
                ..0.25 => passed / 0.25,
                _ => (1. - passed) / 0.75,
            };
            let level = (much * (LEVELS as f32 + 0.99)) as usize;
            if level > 0 {
                let image = stencils
                    [(x * 5 + y * 3 + x * y) % TEXTS * LEVELS + level.min(LEVELS) - 1]
                    .clone();
                let seen = square.intersect(&self.area);
                let _ = window.paint_image(seen, square, Corners::default(), image, 0, false);
            }
        }
    }

    /// Lines: the innermost opens until the vault fills the window.
    fn lines(&self, t: f32, window: &mut Window) {
        let (area, from) = (self.area, self.middle());
        let radius = t.powf(1.5) * (self.longest() + 60.);
        // Outside the circle, in thin rows: to its left and to its right.
        let row = px(2.);
        let mut top = area.top();
        while top < area.bottom() {
            let low = (top + row).min(area.bottom());
            let off = f32::from((top + low) / 2. - from.y);
            if off.abs() >= radius {
                self.still(
                    Bounds::from_corners(point(area.left(), top), point(area.right(), low)),
                    window,
                );
            } else {
                let half = px((radius * radius - off * off).sqrt());
                self.still(
                    Bounds::from_corners(point(area.left(), top), point(from.x - half, low)),
                    window,
                );
                self.still(
                    Bounds::from_corners(point(from.x + half, top), point(area.right(), low)),
                    window,
                );
            }
            top = low;
        }
        // Lines run ahead of the opening and trail behind it.
        window.with_content_mask(Some(ContentMask { bounds: area }), |window| {
            for i in -5..=4 {
                let r = px(radius + i as f32 * (9. + 16. * t));
                if r > px(2.) {
                    let much = (1. - (i as f32).abs() / 6.) * (1. - t * t);
                    let ring = Bounds::centered_at(from, size(r * 2., r * 2.));
                    window.paint_quad(quad(
                        ring,
                        r,
                        transparent_black(),
                        px(if i == 0 { 2. } else { 1.2 }),
                        color(0xDFA3CB).opacity(much),
                        BorderStyle::Solid,
                    ));
                }
            }
        });
    }

    fn middle(&self) -> Point<Pixels> {
        match self.art.size.width > px(0.) {
            true => self.art.center(),
            false => self.area.center(),
        }
    }

    fn longest(&self) -> f32 {
        let from = self.middle();
        far(self.area.origin, from).max(far(self.area.bottom_right(), from))
    }
}

fn far(a: Point<Pixels>, b: Point<Pixels>) -> f32 {
    f32::from(a.x - b.x).hypot(f32::from(a.y - b.y))
}
