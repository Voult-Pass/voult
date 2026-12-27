//! The night sky behind the door, computed once per process: layered noise for
//! the clouds, two glows under them, and a little grain, which also hides the
//! steps that 8 bits leave in dark gradients. Pure, so that tests can hold the
//! text that stands on it to its contrast.

/// Small on purpose: everything in it is soft, and the GPU scales it up.
pub const WIDTH: usize = 480;
pub const HEIGHT: usize = 300;
/// Where the land begins, as a part of the height.
pub const HORIZON: f32 = 0.915;

type Rgb = [f32; 3];

const TOP: Rgb = [7., 6., 10.];
const LOW: Rgb = [16., 10., 21.];
const HAZE: Rgb = [64., 38., 60.];
const MAUVE: Rgb = [112., 66., 84.];
const CORAL: Rgb = [226., 122., 122.];
const LAND: Rgb = [5., 4., 7.];

fn hash(x: i32, y: i32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x9E37_79B1) ^ (y as u32).wrapping_mul(0x85EB_CA77);
    h = (h ^ (h >> 15)).wrapping_mul(0xC2B2_AE3D);
    h ^= h >> 13;
    (h & 0xFFFF) as f32 / 65535.
}

fn smooth(t: f32) -> f32 {
    t * t * (3. - 2. * t)
}

/// 0 below `a`, 1 above `b`, smooth between; also with `a` above `b`.
fn step(a: f32, b: f32, x: f32) -> f32 {
    smooth(((x - a) / (b - a)).clamp(0., 1.))
}

fn noise(x: f32, y: f32) -> f32 {
    let (cx, cy) = (x.floor(), y.floor());
    let (fx, fy) = (smooth(x - cx), smooth(y - cy));
    let (ix, iy) = (cx as i32, cy as i32);
    let mix = |a: f32, b: f32, t: f32| a + (b - a) * t;
    mix(
        mix(hash(ix, iy), hash(ix + 1, iy), fx),
        mix(hash(ix, iy + 1), hash(ix + 1, iy + 1), fx),
        fy,
    )
}

/// Five octaves, about 0..1.
fn clouds(mut x: f32, mut y: f32) -> f32 {
    let (mut sum, mut size) = (0., 0.5);
    for _ in 0..5 {
        sum += noise(x, y) * size;
        (x, y) = (x * 2.03 + 17.1, y * 2.03 + 9.2);
        size *= 0.5;
    }
    sum / 0.97
}

fn blob(x: f32, y: f32, cx: f32, cy: f32, rx: f32, ry: f32) -> f32 {
    let (dx, dy) = ((x - cx) / rx, (y - cy) / ry);
    (-(dx * dx + dy * dy)).exp()
}

/// The colour at a place, both from 0 to 1, in 0..=255 per channel. `lit` is 0
/// for the waiting sky and 1 for the sky a bolt has just lit.
fn at(x: f32, y: f32, lit: f32) -> Rgb {
    // Low hills and trees, so that the land does not end on a ruler.
    let hills = clouds(x * 14., 3.) * 0.012 + noise(x * 130., 8.) * 0.004;
    let land = step(HORIZON - hills - 0.002, HORIZON - hills + 0.002, y);
    let down = y / HORIZON;
    let wide = x * 1.6;
    // Drawn out sideways, as clouds far away are; a second noise bends the first.
    let bend = clouds(wide * 1.7 + 3., y * 2.4);
    let deck = clouds(wide * 2.1 + bend * 1.1, y * 5.2 + bend * 0.9);
    let fine = clouds(wide * 5. + bend * 2., y * 13. + 40.);
    // Rain hanging below the clouds, in faint columns.
    let rain = noise(wide * 26. + bend * 3., y * 1.2) * 0.6 + noise(wide * 61., y * 2.) * 0.4;

    // The ragged lower edge of the cloud deck.
    let edge = 0.50 + (bend - 0.5) * 0.22 - (x - 0.55).abs() * 0.06;
    let below = step(edge - 0.05, edge + 0.10, y);

    let mut out = [0.; 3];
    let mut add = |colour: Rgb, much: f32| {
        for (o, c) in out.iter_mut().zip(colour) {
            *o += c * much.max(0.);
        }
    };
    let low = step(0.35, 1., down);
    add(TOP, 1. - low);
    add(LOW, low);
    let haze = blob(x, y, 0.70, 0.66, 0.40, 0.27);
    add(
        HAZE,
        haze * (0.22 + 0.78 * below) * (0.45 + deck * 0.9) * (0.84 + rain * 0.24),
    );
    let mauve = blob(x, y, 0.72, 0.62, 0.27, 0.15);
    add(MAUVE, mauve * below * (0.25 + fine * 0.95) * 0.62);
    // The light itself: a torn band just under the deck.
    let line = 0.585 + (bend - 0.5) * 0.10 + (x - 0.7) * 0.06;
    let band = blob(x, y, 0.735, line, 0.165, 0.050);
    add(
        CORAL,
        band * below * step(0.30, 0.74, fine * 0.55 + deck * 0.5) * 0.74,
    );
    // Faint cloud tops where the deck thins out.
    let tops = blob(x, y, 0.52, 0.30, 0.42, 0.18) * step(0.52, 0.80, deck);
    add(HAZE, tops * 0.30);
    if lit > 0. {
        let flash = blob(x, y, 0.66, 0.50, 0.60, 0.40);
        add(MAUVE, lit * flash * (0.20 + deck * 0.95));
        add(
            CORAL,
            lit * blob(x, y, 0.68, 0.46, 0.26, 0.20) * (0.10 + fine * 0.62),
        );
    }
    for (o, ground) in out.iter_mut().zip(LAND) {
        // Bright places level off instead of clipping to white.
        let bright = *o / 255.;
        let kept = if bright > 0.45 {
            0.45 + (1. - (-(bright - 0.45) * 1.4).exp()) * 0.45
        } else {
            bright
        };
        *o = kept * 255. * (1. - land) + ground * land;
    }
    out
}

/// A 24 bit BMP of the sky: the one format that needs no encoder.
pub fn bitmap(lit: f32) -> Vec<u8> {
    let row = WIDTH * 3;
    debug_assert!(row.is_multiple_of(4), "BMP rows end on 4 bytes");
    let size = 54 + row * HEIGHT;
    let mut out = Vec::with_capacity(size);
    out.extend(b"BM");
    for field in [size as u32, 0, 54, 40, WIDTH as u32, HEIGHT as u32] {
        out.extend(field.to_le_bytes());
    }
    out.extend([1, 0, 24, 0]);
    out.extend([0; 24]);
    // From the bottom up, blue first.
    for line in (0..HEIGHT).rev() {
        for column in 0..WIDTH {
            let x = (column as f32 + 0.5) / WIDTH as f32;
            let y = (line as f32 + 0.5) / HEIGHT as f32;
            let colour = at(x, y, lit);
            let grain = hash(column as i32 + 911, line as i32 * 7 + 5) - 0.5;
            let light: f32 = colour.iter().sum::<f32>() / 3.;
            let grain = grain * (1.6 + light * 0.035);
            for c in [colour[2], colour[1], colour[0]] {
                out.push((c + grain).round().clamp(0., 255.) as u8);
            }
        }
    }
    out
}
