//! The world outside the vault: a storm at night, drawn in code. It stands
//! behind unlocking and first run, still, and is drawn again only when the
//! window is. The right password makes one bolt strike, and the sky opens along
//! it, over a vault that can already be used.

mod bolt;
mod mark;
mod sky;

use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::*;

pub use self::mark::mark;

use self::bolt::Channel;
use crate::theme;
use crate::ui;

/// One bolt, then the opening: the whole crossing.
const STRIKE: Duration = Duration::from_millis(240);
/// The part of it in which the bolt stands and nothing moves yet.
const STANDS: f32 = 0.28;

/// How much the sky is darkened behind text: at the left edge of a wide window,
/// and all over a small one.
const SCRIM_WIDE: f32 = 0.55;
const SCRIM_SMALL: f32 = 0.60;

/// Far off, over the horizon: seed, from, to, brightness.
type Far = (u32, bolt::Place, bolt::Place, f32);
const FAR: [Far; 3] = [
    (77, (0.585, 0.612), (0.545, 0.905), 0.55),
    (21, (0.790, 0.600), (0.800, 0.905), 0.75),
    (9, (0.880, 0.612), (0.905, 0.905), 0.40),
];

#[derive(Default)]
struct Sky {
    /// Waiting, and just lit. `None` until they have been computed.
    images: Option<[Arc<RenderImage>; 2]>,
}
impl Global for Sky {}

/// Computes the sky in the background, once, while the window opens.
pub fn prepare(cx: &mut App) {
    cx.set_global(Sky::default());
    let renderer = cx.svg_renderer();
    let made = cx.background_spawn(async move {
        [0., 1.].map(|lit| {
            let image = Image::from_bytes(ImageFormat::Bmp, sky::bitmap(lit));
            image.to_image_data(renderer.clone()).ok()
        })
    });
    cx.spawn(async move |cx| {
        if let [Some(still), Some(lit)] = made.await {
            cx.update(|cx| {
                cx.set_global(Sky {
                    images: Some([still, lit]),
                });
                cx.refresh_windows();
            });
        }
    })
    .detach();
}

/// Where the picture lies: it covers `area`, stands on its bottom edge, and in
/// a high window keeps the light in view.
fn cover(area: Bounds<Pixels>) -> Bounds<Pixels> {
    let aspect = sky::WIDTH as f32 / sky::HEIGHT as f32;
    let height = area.size.height.max(area.size.width / aspect);
    let width = height * aspect;
    let left = (area.size.width * 0.55 - width * 0.735)
        .max(area.size.width - width)
        .min(px(0.));
    Bounds {
        origin: point(area.left() + left, area.top() + area.size.height - height),
        size: size(width, height),
    }
}

fn place(picture: Bounds<Pixels>, (x, y): bolt::Place) -> Point<Pixels> {
    picture.origin + point(picture.size.width * x, picture.size.height * y)
}

fn line(picture: Bounds<Pixels>, points: &[bolt::Place], width: Pixels) -> Option<Path> {
    // It ends where the land begins.
    let mut points = points
        .iter()
        .take_while(|p| p.1 < sky::HORIZON - 0.012)
        .map(|p| place(picture, *p));
    let mut path = PathBuilder::stroke(width);
    path.move_to(points.next()?);
    let mut any = false;
    for p in points {
        path.line_to(p);
        any = true;
    }
    any.then(|| path.build().ok()).flatten()
}

/// Halo, glow, core: each narrower and brighter than the one before.
fn paint_bolt(
    picture: Bounds<Pixels>,
    channels: &[Channel],
    brightness: f32,
    size: f32,
    window: &mut Window,
) {
    const LAYERS: [(f32, u32, f32); 4] = [
        (11., 0xC85A78, 0.10),
        (5.5, 0xE2788A, 0.22),
        (2.6, 0xFFC4C4, 0.60),
        (1.2, 0xFFF6F0, 1.0),
    ];
    for (width, hex, much) in LAYERS {
        for channel in channels {
            let faint = if channel.weight == 1. {
                1.
            } else {
                (channel.weight * 1.6).min(1.)
            };
            let width = (width * size * channel.weight.powf(0.8)).max(0.8);
            let mut stroke = |points: &[bolt::Place], seen: f32| {
                if let Some(path) = line(picture, points, px(width)) {
                    let much = (much * brightness * faint * seen).min(1.);
                    window.paint_path(path, theme::color(hex).opacity(much));
                }
            };
            // A bolt far off comes out of its cloud bit by bit.
            let head = match channel.weight == 1. && channel.points[0].1 > 0. {
                true => channel.points.len() / 4,
                false => 0,
            };
            let step = (head / 5).max(1);
            for i in (0..head).step_by(step) {
                let to = (i + step + 1).min(channel.points.len());
                stroke(&channel.points[i..to], (i as f32 + 0.5) / head as f32);
            }
            let rest = head.div_ceil(step) * step;
            stroke(&channel.points[rest.min(channel.points.len() - 1)..], 1.);
        }
    }
}

/// Towns on the horizon.
fn paint_lights(area: Bounds<Pixels>, picture: Bounds<Pixels>, window: &mut Window) {
    const TONES: [u32; 4] = [0xFFD6A0, 0xFFC48C, 0xBEF0E1, 0xFFECD6];
    // Any fixed scatter will do; towns come in clusters.
    let mut seed = 0x1D2Fu32;
    let mut roll = || {
        seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        ((seed >> 16) & 0x7FFF) as f32 / 32_767.
    };
    let mut town = 0.;
    for i in 0..84 {
        if i % 6 == 0 {
            town = roll();
        }
        let spread = (roll() - 0.5) * (roll() * 0.16);
        let at = (
            town + spread,
            sky::HORIZON + 0.012 + roll() * roll() * 0.020,
        );
        let (tone, glow, size) = (TONES[(roll() * 3.99) as usize], roll(), roll());
        let at = place(picture, at);
        // Clear of the window's rounded corners.
        if at.x < area.left() + px(16.) || at.x > area.right() - px(16.) {
            continue;
        }
        let size = px(if size > 0.8 { 2.5 } else { 1.6 });
        let dot = Bounds::centered_at(at, gpui::size(size, size));
        let tone = theme::color(tone).opacity(0.35 + glow * 0.6);
        window.paint_quad(fill(dot, tone).corner_radii(size / 2.));
    }
}

fn paint_sky(
    area: Bounds<Pixels>,
    picture: Bounds<Pixels>,
    lit: bool,
    corners: Corners<Pixels>,
    window: &mut Window,
    cx: &App,
) {
    match &cx.global::<Sky>().images {
        Some(images) => {
            let image = images[usize::from(lit)].clone();
            let _ = window.paint_image(area, picture, corners, image, 0, false);
        }
        // For the moment before it is ready: its colours, without its clouds.
        None => {
            let night = linear_gradient(
                180.,
                linear_color_stop(rgb(0x07060A), 0.),
                linear_color_stop(rgb(0x1B1220), 1.),
            );
            window.paint_quad(fill(area, night).corner_radii(corners));
        }
    }
}

/// The still scene, filling its container. Put text on it only in `MUTED_ON_SKY`
/// or `TEXT`, on the left of a wide window or anywhere in a small one.
pub fn backdrop(window: &Window, cx: &App) -> impl IntoElement + use<> {
    let small = theme::narrow(window);
    let corners = ui::corners(window, cx);
    canvas(
        |_, _, _| (),
        move |area, _, window, cx| {
            let picture = cover(area);
            paint_sky(area, picture, false, corners, window, cx);
            for (seed, from, to, brightness) in FAR {
                paint_bolt(
                    picture,
                    &bolt::strike(seed, from, to, 2),
                    brightness,
                    1.,
                    window,
                );
            }
            let night = |much| theme::color(0x07060A).opacity(much);
            let scrim: Background = match small {
                true => night(SCRIM_SMALL).into(),
                false => linear_gradient(
                    90.,
                    linear_color_stop(night(SCRIM_WIDE), 0.),
                    linear_color_stop(night(0.), 0.55),
                ),
            };
            window.paint_quad(fill(area, scrim).corner_radii(corners));
            paint_lights(area, picture, window);
        },
    )
    .absolute()
    .inset_0()
}

/// The crossing, once. Lies over the open vault and lets everything through to
/// it: no hitbox, no focus, nothing for a screen reader.
pub struct Crossing {
    began: Instant,
    channels: Rc<Vec<Channel>>,
}

impl Crossing {
    /// `None` when the user wants no motion.
    pub fn begin(cx: &App) -> Option<Self> {
        (!cx.reduce_motion()).then(|| Self {
            began: Instant::now(),
            channels: Rc::new(bolt::strike(40, (0.67, -0.02), (0.60, 0.925), 2)),
        })
    }

    /// The layer for this frame, or `None` once it is over.
    pub fn layer(&self, window: &Window, cx: &App) -> Option<impl IntoElement + use<>> {
        let t = self.began.elapsed().as_secs_f32() / STRIKE.as_secs_f32();
        if t >= 1. {
            return None;
        }
        window.request_animation_frame();
        let (channels, corners) = (self.channels.clone(), ui::corners(window, cx));
        let layer = canvas(
            |_, _, _| (),
            move |area, _, window, cx| paint_crossing(area, t, &channels, corners, window, cx),
        )
        .absolute()
        .inset_0();
        Some(deferred(layer).with_priority(3))
    }
}

fn paint_crossing(
    area: Bounds<Pixels>,
    t: f32,
    channels: &[Channel],
    corners: Corners<Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    let picture = cover(area);
    let open = ((t - STANDS) / (1. - STANDS)).clamp(0., 1.);
    if open == 0. {
        paint_sky(area, picture, true, corners, window, cx);
        paint_bolt(picture, channels, 1., 1.9, window);
        return;
    }
    // Slow to give way, then gone.
    let apart = area.size.width * (open * open * (0.55 + 0.45 * open)) * 0.8;
    let Some(images) = &cx.global::<Sky>().images else {
        return;
    };
    let (image, seam) = (images[1].clone(), &channels[channels.len() - 1].points);
    // The clip of a picture is a rectangle, so the torn edge is made of strips.
    let strip = px(5.);
    let mut top = area.top();
    let mut along = 0;
    while top < area.bottom() {
        let y = (top + strip / 2. - picture.top()) / picture.size.height;
        while along + 1 < seam.len() && seam[along].1 < y {
            along += 1;
        }
        let edge = picture.left() + picture.size.width * seam[along].0;
        let bottom = (top + strip).min(area.bottom());
        for (from, to, by) in [(area.left(), edge, -apart), (edge, area.right(), apart)] {
            let part = Bounds::from_corners(point(from + by, top), point(to + by, bottom));
            let part = part.intersect(&area);
            if part.size.width > px(0.) {
                let shifted = Bounds::new(picture.origin + point(by, px(0.)), picture.size);
                let _ =
                    window.paint_image(part, shifted, Corners::default(), image.clone(), 0, false);
            }
        }
        top = bottom;
    }
    // The light of the bolt stays on both edges and goes out.
    let glow = (1. - open).powi(2);
    for by in [-apart, apart] {
        let shifted = Bounds::new(picture.origin + point(by, px(0.)), picture.size);
        paint_bolt(shifted, &channels[channels.len() - 1..], glow, 1.6, window);
    }
}

#[cfg(test)]
mod tests {
    use super::{SCRIM_SMALL, SCRIM_WIDE, bolt, sky};
    use crate::theme::tests::{contrast, luminance};
    use crate::theme::{MUTED_ON_SKY, RING, TEXT};

    /// The brightest place of the sky in a part of it, after its scrim.
    fn brightest(columns: std::ops::Range<f32>, scrim: impl Fn(f32) -> f32) -> u32 {
        let picture = sky::bitmap(0.);
        let mut worst = 0;
        for (i, pixel) in picture[54..].chunks_exact(3).enumerate() {
            let x = (i % sky::WIDTH) as f32 / sky::WIDTH as f32;
            if columns.contains(&x) {
                let kept = 1. - scrim(x);
                let c = |i: usize| (f32::from(pixel[i]) * kept).round() as u32;
                let hex = c(2) << 16 | c(1) << 8 | c(0);
                if luminance(hex) > luminance(worst) {
                    worst = hex;
                }
            }
        }
        worst
    }

    #[test]
    fn text_on_the_sky_is_readable() {
        let wide = brightest(0.0..0.42, |x| SCRIM_WIDE * (1. - x / 0.55));
        let small = brightest(0.0..1., |_| SCRIM_SMALL);
        for bg in [wide, small] {
            for fg in [TEXT, MUTED_ON_SKY, RING] {
                let ratio = contrast(fg, bg);
                assert!(ratio >= 4.5, "{fg:06X} on {bg:06X} is {ratio:.2}:1");
            }
        }
    }

    #[test]
    fn a_bolt_is_the_same_every_time_and_reaches_the_ground() {
        let make = || bolt::strike(40, (0.67, 0.), (0.6, 0.9), 2);
        let (one, two) = (make(), make());
        assert_eq!(one.len(), two.len());
        let main = &one[one.len() - 1];
        assert_eq!(main.points, two[two.len() - 1].points);
        assert_eq!(main.weight, 1.);
        assert_eq!(*main.points.last().unwrap(), (0.6, 0.9));
        assert!(one.len() > 4, "no branches");
    }
}
