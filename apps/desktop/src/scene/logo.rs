//! The logo: the bolt of `packaging/linux/voult.svg` as an outline that can be
//! painted at any size and lit in the storm. In the app it stands alone; its
//! plum tile is only for the launcher icon.

use gpui::*;

use crate::theme::color;

const GLYPH: u32 = 0xF2F4F7;

/// The outline of the bolt, in parts of the tile's side. Flattened from the
/// svg, which stays the original: change it there first.
pub const BOLT: [(f32, f32); 63] = [
    (0.6869, 0.1531),
    (0.5583, 0.2521),
    (0.4152, 0.3654),
    (0.2659, 0.4859),
    (0.2626, 0.4894),
    (0.2606, 0.4942),
    (0.2610, 0.5000),
    (0.2639, 0.5043),
    (0.2679, 0.5071),
    (0.2820, 0.5140),
    (0.3116, 0.5259),
    (0.3878, 0.5527),
    (0.4238, 0.5688),
    (0.4463, 0.5828),
    (0.4509, 0.5890),
    (0.4534, 0.5964),
    (0.4534, 0.6027),
    (0.4490, 0.6166),
    (0.4339, 0.6498),
    (0.3975, 0.7161),
    (0.3652, 0.7712),
    (0.3321, 0.8332),
    (0.3281, 0.8421),
    (0.3248, 0.8531),
    (0.3245, 0.8608),
    (0.3271, 0.8654),
    (0.3325, 0.8666),
    (0.3406, 0.8645),
    (0.3512, 0.8589),
    (0.3596, 0.8531),
    (0.5801, 0.6836),
    (0.7338, 0.5661),
    (0.7385, 0.5603),
    (0.7395, 0.5538),
    (0.7377, 0.5496),
    (0.7337, 0.5464),
    (0.6477, 0.5089),
    (0.5515, 0.4649),
    (0.5599, 0.4804),
    (0.5633, 0.4915),
    (0.5647, 0.5004),
    (0.5645, 0.5180),
    (0.5626, 0.5262),
    (0.5594, 0.5336),
    (0.5094, 0.6009),
    (0.4693, 0.6517),
    (0.4489, 0.6740),
    (0.4447, 0.6768),
    (0.4426, 0.6765),
    (0.4424, 0.6731),
    (0.4477, 0.6578),
    (0.4597, 0.6322),
    (0.5139, 0.5314),
    (0.5753, 0.4235),
    (0.7187, 0.1779),
    (0.7272, 0.1618),
    (0.7307, 0.1530),
    (0.7329, 0.1427),
    (0.7314, 0.1362),
    (0.7265, 0.1334),
    (0.7183, 0.1346),
    (0.7110, 0.1376),
    (0.6975, 0.1455),
];

/// The box around `BOLT`: left, top, width and height, in parts of the tile.
const BOUNDS: (f32, f32, f32, f32) = (0.2606, 0.1334, 0.4789, 0.7332);

/// The bare bolt, `height` high and as wide as it needs, without the empty
/// edge it has on its tile. Decoration: the window's title says the name.
pub fn mark(height: Rems) -> impl IntoElement {
    let (left, top, wide, high) = BOUNDS;
    canvas(
        |_, _, _| (),
        move |area, _, window, _| {
            // The side of the tile whose bolt fills this area.
            let side = area.size.height / high;
            let at = |(x, y): (f32, f32)| area.origin + point(side * (x - left), side * (y - top));
            let mut path = PathBuilder::fill();
            path.move_to(at(BOLT[0]));
            for p in &BOLT[1..] {
                path.line_to(at(*p));
            }
            path.close();
            if let Ok(path) = path.build() {
                window.paint_path(path, color(GLYPH));
            }
        },
    )
    .h(height)
    .w(rems(height.0 * wide / high))
    .flex_none()
    // Below the middle of the title bar: as far from the window's top edge as
    // from its side, not pushed into the corner.
    .relative()
    .top(crate::theme::at(4.))
}
