//! The door: unlocking, first run and a removed computer. The window has two
//! halves there, the form on the left and on the right the logo in
//! scrambled text. It moves while somebody is there and answers the
//! pointer, typing and a wrong password. Left alone it comes to rest and costs
//! nothing.

mod cipher;
mod logo;
mod pixels;
mod wave;

use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::prelude::FluentBuilder as _;
use gpui::*;

pub use self::logo::mark;
pub use self::wave::Crossing;

use self::cipher::{Cipher, Moment, TRAIL};
use crate::theme::{self, color};
use crate::ui;

/// Between two frames. More would cost more and look less like dots.
const FRAME: Duration = Duration::from_millis(50);
/// How often a resting storm looks whether it has to go on.
const REST: Duration = Duration::from_millis(200);
/// Without a key or the pointer for this long, it comes to rest.
const PATIENCE: Duration = Duration::from_secs(40);
#[derive(Default)]
struct Sky {
    /// `None` until they have been computed.
    cipher: Option<Arc<Cipher>>,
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
        let cipher = Some(Arc::new(Cipher::new(&logo::BOLT)));
        let stencils = wave::stencils(&renderer);
        Sky { cipher, stencils }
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
    /// The size of `image`, a little more than the area it is for.
    size: Size<Pixels>,
    /// Pixels across and down, and the scale: wanted, and last drawn.
    room: ((usize, usize), f32),
    drawn: ((usize, usize), f32),
    now: Moment,
    /// What `now.charge` moves towards.
    typed: f32,
    /// 1 while it moves, 0 at rest.
    pace: f32,
    last: Instant,
    /// When a key or the pointer was last seen, and where the pointer was.
    stirred: Instant,
    /// Where the pointer was over the art, the latest place last.
    trail: Vec<((f32, f32), Instant)>,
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
                    && let Some((image, size)) = cx.background_spawn(job).await
                {
                    let shown = this.update_in(cx, |this, window, cx| {
                        this.size = size;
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
            size: Size::default(),
            room: ((0, 0), 1.),
            drawn: ((0, 0), 1.),
            now: Moment {
                time: 0.,
                charge: 0.,
                refused: 0.,
                trail: [(0., 0., 0.); TRAIL],
            },
            typed: 0.,
            pace: 1.,
            last: now,
            stirred: now,
            trail: Vec::new(),
            _frames: frames,
        }
    }

    /// Moves on to the next frame and says how to draw it, if there is one.
    fn next(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<
        impl Future<Output = Option<(Arc<RenderImage>, Size<Pixels>)>> + Send + 'static + use<>,
    > {
        let cipher = cx.global::<Sky>().cipher.clone()?;
        let weather = std::mem::take(cx.default_global::<Weather>());
        let real = self.last.elapsed().as_secs_f32().min(0.1);
        self.last = Instant::now();
        if weather.typed || weather.refused {
            self.stirred = self.last;
        }

        if cx.reduce_motion() {
            // One still picture.
            (self.pace, self.now.time) = (0., 20.);
            (self.now.charge, self.now.refused) = (0., 0.);
            self.now.trail = [(0., 0., 0.); TRAIL];
        } else {
            let watched = window.is_window_active() && self.stirred.elapsed() < PATIENCE;
            let target = if watched { 1. } else { 0. };
            self.pace += (target - self.pace) * (real * 2.5);
            if self.pace < 0.02 && !watched {
                self.pace = 0.;
            }
        }
        let resting = self.pace == 0.;
        if self.room.0.0 == 0 || (resting && self.room == self.drawn) {
            return None;
        }
        if !resting {
            self.advance(real, &weather);
        }
        self.drawn = self.room;

        let ((room, scale), now) = (self.room, self.now);
        let renderer = cx.svg_renderer();
        Some(async move {
            let ((w, h), file) = (room, cipher.picture(room, scale, now));
            let image = Image::from_bytes(ImageFormat::Bmp, file);
            let image = image.to_image_data(renderer).ok()?;
            Some((image, size(px(w as f32 / scale), px(h as f32 / scale))))
        })
    }

    fn advance(&mut self, real: f32, weather: &Weather) {
        let now = &mut self.now;
        now.time += real * self.pace;
        now.refused *= (-real * 4.).exp();
        // Eased, so that nothing jumps with a key.
        let typed = &mut self.typed;
        *typed *= (-real * 1.5).exp();
        if weather.typed {
            *typed = (*typed + 0.3).min(1.);
        }
        if weather.refused {
            (now.refused, *typed) = (1., 0.);
        }
        now.charge += (*typed - now.charge) * (real * 8.).min(1.);

        // Text the pointer has left is readable for a moment longer. Where it
        // stands it stays so, until it has not moved for a while.
        let last = self.trail.len().saturating_sub(1);
        let mut nth = 0;
        now.trail = [(0., 0., 0.); TRAIL];
        self.trail.retain(|(at, seen)| {
            let held = if nth == last { 8. } else { 0. };
            let much = 1. - (seen.elapsed().as_secs_f32() - held).max(0.) / 0.9;
            if much > 0. {
                now.trail[nth.min(TRAIL - 1)] = (at.0, at.1, much);
            }
            nth += 1;
            much > 0.
        });
    }

    fn moved(&mut self, area: Bounds<Pixels>, to: Point<Pixels>) {
        self.stirred = Instant::now();
        if !area.contains(&to) {
            // Off the art: the last place fades like the others.
            if let Some(last) = self.trail.last_mut() {
                last.1 = last.1.min(self.stirred - Duration::from_secs(8));
            }
            return;
        }
        let at = (
            (to.x - area.left()) / area.size.width,
            (to.y - area.top()) / area.size.height,
        );
        // Places close together are one.
        match self.trail.last_mut() {
            Some(last) if (last.0.0 - at.0).hypot(last.0.1 - at.1) < 0.04 => {
                *last = (at, self.stirred);
            }
            _ => {
                if self.trail.len() == TRAIL {
                    self.trail.remove(0);
                }
                self.trail.push((at, self.stirred));
            }
        }
    }
}

impl Render for Art {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let corners = ui::corners(window, cx);
        let radii = Corners {
            top_left: px(0.),
            bottom_left: px(0.),
            ..corners
        };
        let (image, whole) = (self.image.clone(), self.size);
        let this = cx.weak_entity();
        canvas(
            |_, _, _| (),
            move |area, _, window, cx| {
                let night = rgb(0x0A0A0C);
                window.paint_quad(fill(area, night).corner_radii(radii));
                if let Some(image) = image {
                    let _ = window.paint_image(
                        area,
                        Bounds::new(area.origin, whole),
                        radii,
                        image,
                        0,
                        false,
                    );
                }
                let scale = window.scale_factor();
                let room = area.size.scale(scale);
                let pixels = |v: ScaledPixels| v.as_f32().round() as usize;
                let room = ((pixels(room.width), pixels(room.height)), scale);
                let _ = this.update(cx, |this, _| this.room = room);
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
                .child(div().flex().flex_col().flex_1().min_h_0().child(form)),
        )
}
