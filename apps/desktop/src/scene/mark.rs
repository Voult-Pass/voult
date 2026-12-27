//! The mark: a round vault door, split by lightning. The gap is the bolt.

use gpui::*;

use crate::theme::color;

const FROM: u32 = 0x9648A0;
const TO: u32 = 0xF0807C;

/// The crack on a 24 x 24 grid, and half of its width.
const CRACK: [(f32, f32); 4] = [(15.75, 0.), (9.6, 13.2), (14.4, 10.8), (8.2, 24.)];
const HALF: f32 = 1.2;

/// One half of the door: the crack, then back along the rim.
fn half(area: Bounds<Pixels>, side: f32) -> Option<Path> {
    let unit = area.size.width / 24.;
    let at = |x: f32, y: f32| area.origin + point(unit * x, unit * y);
    let (centre, radius) = (12., 11.5);
    // Where the crack, moved to this side, meets the rim.
    let cut = |(ax, ay): (f32, f32), (bx, by): (f32, f32)| {
        let (mut inside, mut outside) = (1., 0.);
        for _ in 0..24 {
            let t = (inside + outside) / 2.;
            let (x, y) = (ax + (bx - ax) * t, ay + (by - ay) * t);
            let far = (x - centre).hypot(y - centre) > radius;
            if far { outside = t } else { inside = t }
        }
        (ax + (bx - ax) * inside, ay + (by - ay) * inside)
    };
    let shift = |(x, y): (f32, f32)| (x + side * HALF, y);
    let [a, b, c, d] = CRACK.map(shift);
    let (top, bottom) = (cut(a, b), cut(d, c));
    let mut path = PathBuilder::fill();
    path.move_to(at(top.0, top.1));
    for p in [b, c, bottom] {
        path.line_to(at(p.0, p.1));
    }
    // Round the outside, from the bottom of the crack to its top.
    let angle = |(x, y): (f32, f32)| (y - centre).atan2(x - centre);
    let (from, to) = (angle(bottom), angle(top));
    let turn = std::f32::consts::TAU;
    let sweep = match side < 0. {
        true => (to - from).rem_euclid(turn),
        false => (to - from).rem_euclid(turn) - turn,
    };
    for i in 1..48 {
        let a = from + sweep * i as f32 / 48.;
        path.line_to(at(centre + radius * a.cos(), centre + radius * a.sin()));
    }
    path.close();
    path.build().ok()
}

/// The mark, `size` high and wide. Decoration: the name stands beside it.
pub fn mark(size: Rems) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        |area, _, window, _| {
            for side in [-1., 1.] {
                if let Some(path) = half(area, side) {
                    let storm = linear_gradient(
                        155.,
                        linear_color_stop(color(FROM), 0.05),
                        linear_color_stop(color(TO), 0.95),
                    );
                    window.paint_path(path, storm);
                }
            }
        },
    )
    .size(size)
    .flex_none()
}
