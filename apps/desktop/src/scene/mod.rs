//! The door: unlocking, first run and a removed computer. The window has two
//! halves there, the form on the left and on the right a storm around the logo,
//! drawn in code. It moves while somebody is there: it follows the pointer,
//! typing charges it, a wrong password shakes it. Left alone it comes to rest
//! and costs nothing.

mod bolt;
mod logo;
mod pixels;
mod storm;
mod wave;

use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::prelude::FluentBuilder as _;
use gpui::*;

pub use self::logo::mark;
pub use self::wave::Crossing;

use self::storm::{Moment, Storm};
use crate::theme::{self, color};
use crate::ui;

/// Between two frames. More would cost more and look less like dots.
const FRAME: Duration = Duration::from_millis(50);
/// How often a resting storm looks whether it has to go on.
const REST: Duration = Duration::from_millis(200);
/// Without a key or the pointer for this long, it comes to rest.
const PATIENCE: Duration = Duration::from_secs(40);
/// A dot, and how many there are at most: in a huge window they are larger.
const DOT: f32 = 3.;
const MOST_DOTS: usize = 80_000;

#[derive(Default)]
struct Sky {
    /// `None` until they have been computed.
    storm: Option<Arc<Storm>>,
    stencils: Option<wave::Stencils>,
}
impl Global for Sky {}

/// What happened at the form since the last frame.
#[derive(Default)]
struct Weather {
    typed: bool,
    refused: bool,
}
impl Global for Weather {}

/// A key was pressed in a password field.
pub fn charge(cx: &mut App) {
    cx.default_global::<Weather>().typed = true;
}

/// The password was wrong.
pub fn shake(cx: &mut App) {
    cx.default_global::<Weather>().refused = true;
}

/// Computes in the background, once, what every frame looks up.
pub fn prepare(cx: &mut App) {
    cx.set_global(Sky::default());
    let renderer = cx.svg_renderer();
    let made = cx.background_spawn(async move {
        let storm = Some(Arc::new(Storm::new(&logo::BOLT)));
        let stencils = wave::stencils(&renderer);
        Sky { storm, stencils }
    });
    cx.spawn(async move |cx| {
        let sky = made.await;
        cx.update(|cx| cx.set_global(sky));
    })
    .detach();
}

/// How wide the form's half is, or `None` where there is only room for it.
pub fn split(window: &Window) -> Option<Pixels> {
    let (width, rem) = (window.viewport_size().width, window.rem_size());
    (width >= rem * 45.).then(|| (width * 0.5).max(rem * 25.))
}

/// The art's half. Shown by [`beside`].
pub struct Art {
    image: Option<Arc<RenderImage>>,
    /// Columns, rows, and pixels to a dot: wanted, and of `image`.
    room: (usize, usize, usize),
    drawn: (usize, usize, usize),
    now: Moment,
    /// 1 while it moves, 0 at rest.
    pace: f32,
    next_strike: f32,
    last: Instant,
    /// When a key or the pointer was last seen, and where the pointer was.
    stirred: Instant,
    pointer: Option<((f32, f32), Instant)>,
    _frames: Task<()>,
}

impl Art {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let frames = cx.spawn_in(window, async move |this, cx| {
            // Ends when the door is gone.
            while let Ok(job) = this.update_in(cx, Self::next) {
                let rest = if job.is_some() { FRAME } else { REST };
                let began = Instant::now();
                if let Some(job) = job
                    && let Some(image) = cx.background_spawn(job).await
                {
                    let shown = this.update_in(cx, |this, window, cx| {
                        if let Some(old) = this.image.replace(image) {
                            let _ = window.drop_image(old);
                        }
                        cx.notify();
                    });
                    if shown.is_err() {
                        return;
                    }
                }
                let rest = rest.saturating_sub(began.elapsed());
                cx.background_executor().timer(rest).await;
            }
        });
        let now = Instant::now();
        Self {
            image: None,
            room: (0, 0, 0),
            drawn: (0, 0, 0),
            now: Moment {
                time: 0.,
                charge: 0.,
                struck: 9.,
                bolt: 1,
                shaken: 0.,
                light: lamp(0.),
            },
            pace: 1.,
            next_strike: 0.7,
            last: now,
            stirred: now,
            pointer: None,
            _frames: frames,
        }
    }

    /// Moves on to the next frame and says how to draw it, if there is one.
    fn next(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<impl Future<Output = Option<Arc<RenderImage>>> + Send + 'static + use<>> {
        let storm = cx.global::<Sky>().storm.clone()?;
        let weather = std::mem::take(cx.default_global::<Weather>());
        let real = self.last.elapsed().as_secs_f32().min(0.1);
        self.last = Instant::now();
        if weather.typed || weather.refused {
            self.stirred = self.last;
        }

        if cx.reduce_motion() {
            // One still picture.
            (self.pace, self.now.time, self.now.light) = (0., 20., lamp(20.));
            (self.now.struck, self.now.charge, self.now.shaken) = (9., 0., 0.);
        } else {
            let watched = window.is_window_active() && self.stirred.elapsed() < PATIENCE;
            let target = if watched { 1. } else { 0. };
            self.pace += (target - self.pace) * (real * 2.5);
            if self.pace < 0.02 && !watched {
                self.pace = 0.;
            }
        }
        let resting = self.pace == 0.;
        if self.room.0 == 0 || (resting && self.room == self.drawn) {
            return None;
        }
        if !resting {
            self.advance(real, &weather);
        }
        self.drawn = self.room;

        let ((columns, rows, cell), now) = (self.room, self.now);
        let renderer = cx.svg_renderer();
        Some(async move {
            let dots = storm.dots(columns, rows, now);
            let file = pixels::picture(&dots, columns, cell, storm::tones());
            let image = Image::from_bytes(ImageFormat::Bmp, file);
            image.to_image_data(renderer).ok()
        })
    }

    fn advance(&mut self, real: f32, weather: &Weather) {
        let step = real * self.pace;
        let now = &mut self.now;
        now.time += step;
        now.struck += step;
        now.charge *= (-real * 1.5).exp();
        now.shaken *= (-real * 5.).exp();
        if weather.typed {
            now.charge = (now.charge + 0.3).min(1.);
        }
        if weather.refused {
            now.shaken = 1.;
        }
        if now.time > self.next_strike {
            now.struck = 0.;
            now.bolt += 1;
            // Unevenly, but never close together.
            self.next_strike = now.time + 6. + 4. * (now.bolt as f32 * 2.4).sin().abs();
        }
        let wanted = match self.pointer {
            Some((at, seen)) if seen.elapsed() < Duration::from_secs(4) => at,
            _ => lamp(now.time),
        };
        let part = (real * 3.5).min(1.);
        now.light.0 += (wanted.0 - now.light.0) * part;
        now.light.1 += (wanted.1 - now.light.1) * part;
    }

    fn moved(&mut self, area: Bounds<Pixels>, to: Point<Pixels>) {
        let at = (
            (to.x - area.left()) / area.size.width,
            (to.y - area.top()) / area.size.height,
        );
        // Over the form it still lights the bolt, from that side.
        let at = (at.0.max(-0.35), at.1);
        self.stirred = Instant::now();
        self.pointer = Some((at, self.stirred));
    }
}

/// Where the light is when nobody moves it: off to the lower right, clear of
/// the window's buttons.
fn lamp(time: f32) -> (f32, f32) {
    let (a, b) = ((time * 0.21).sin(), (time * 0.13).sin());
    (1.06 + 0.05 * a, 0.70 + 0.14 * b)
}

impl Render for Art {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let corners = ui::corners(window, cx);
        let radii = Corners {
            top_left: px(0.),
            bottom_left: px(0.),
            ..corners
        };
        let image = self.image.clone();
        let this = cx.weak_entity();
        canvas(
            |_, _, _| (),
            move |area, _, window, cx| {
                let night = rgb(0x0A080C);
                window.paint_quad(fill(area, night).corner_radii(radii));
                if let Some(image) = image {
                    let _ = window.paint_image(area, area, radii, image, 0, false);
                }
                let scale = window.scale_factor();
                let room = area.size.scale(scale);
                let (w, h) = (room.width.as_f32(), room.height.as_f32());
                let mut cell = (DOT * scale).round().max(2.) as usize;
                let fit = |cell: usize| {
                    let along = |v: f32| (v / cell as f32).round().max(1.) as usize;
                    (along(w), along(h), cell)
                };
                while fit(cell).0 * fit(cell).1 > MOST_DOTS {
                    cell += 1;
                }
                let _ = this.update(cx, |this, _| this.room = fit(cell));
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture {
                        let _ = this.update(cx, |this, _| this.moved(area, event.position));
                    }
                });
            },
        )
        .size_full()
    }
}

/// A door: `form` with the art beside it, if there is room for both. Fills its
/// container, which is the whole window; `bar` is the title bar.
pub fn door(
    art: Option<&Entity<Art>>,
    bar: ui::TitleBar,
    form: impl IntoElement,
    window: &Window,
) -> Div {
    let left = split(window);
    let name = div()
        .flex()
        .flex_1()
        .items_center()
        .gap(theme::at(9.))
        .child(mark(theme::at(24.)))
        .child(div().font_weight(FontWeight::SEMIBOLD).child("Voult"));
    div()
        .relative()
        .flex()
        .flex_col()
        .size_full()
        .children(left.zip(art).map(|(left, art)| {
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .right_0()
                .left(left)
                .child(art.clone())
        }))
        .child(bar.child(name))
        .child(
            div()
                .relative()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .map(|d| match left {
                    Some(left) => d.w(left),
                    None => d.w_full(),
                })
                .text_color(color(theme::TEXT))
                .child(form),
        )
}

#[cfg(test)]
mod tests {
    use super::bolt;

    #[test]
    fn a_bolt_is_the_same_every_time_and_reaches_the_ground() {
        let make = || bolt::strike(40, (100., 0.), (90., 200.), 2);
        let (one, two) = (make(), make());
        let main = &one[one.len() - 1];
        assert_eq!(main.points, two[two.len() - 1].points);
        assert_eq!(*main.points.last().unwrap(), (90., 200.));
        assert!(one.len() > 4, "no branches");
    }
}
