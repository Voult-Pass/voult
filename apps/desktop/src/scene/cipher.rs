//! The picture of the door: the logo in scrambled text. Under the pointer the
//! text can be read.
//!
//! Pure: a moment in, the bytes of a picture out.

use super::pixels;

/// What is going on at the door.
#[derive(Clone, Copy)]
pub struct Moment {
    /// Seconds since it began.
    pub time: f32,
    /// 0 to 1, by typing.
    pub charge: f32,
    /// 1 right after a wrong password, then falling to 0.
    pub refused: f32,
    /// Where the pointer has just been, in parts of the picture, and how much
    /// each place still counts, from 1 down to 0.
    pub trail: [(f32, f32, f32); TRAIL],
}

pub const TRAIL: usize = 12;

/// The table of distances: dots to a side, and how far it goes from the middle
/// of the logo's tile, in sides of the tile.
const FIELD: usize = 512;
const REACH: f32 = 1.3;
/// How high the bolt is in its tile.
const TALL: f32 = 0.734;

pub struct Cipher {
    /// How far a place is from the outline of the logo; less than 0 inside.
    field: Vec<f32>,
}

fn hash(x: u32, y: u32) -> u32 {
    let mut h = x.wrapping_mul(0x9E37_79B1) ^ y.wrapping_mul(0x85EB_CA77);
    h = (h ^ (h >> 15)).wrapping_mul(0xC2B2_AE3D);
    h ^ (h >> 13)
}

fn part(h: u32) -> f32 {
    (h & 0xFFFF) as f32 / 65535.
}

/// Whether a place on the tile is lit as the logo. In text its upper corner
/// would look cut off, so there it goes on a little to a point.
fn logo(cipher: &Cipher, p: (f32, f32)) -> bool {
    let along = (0.150 - p.1) / 0.055;
    let middle = 0.722 + 0.028 * along;
    let point = (0. ..1.).contains(&along) && (p.0 - middle).abs() < 0.013;
    point || cipher.off(p) < 0.
}

fn distance(outline: &[(f32, f32)], p: (f32, f32)) -> f32 {
    let (mut inside, mut near) = (false, f32::MAX);
    for (i, &a) in outline.iter().enumerate() {
        let b = outline[(i + 1) % outline.len()];
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let along = ((p.0 - a.0) * dx + (p.1 - a.1) * dy) / (dx * dx + dy * dy).max(1e-9);
        let t = along.clamp(0., 1.);
        let (x, y) = (p.0 - a.0 - dx * t, p.1 - a.1 - dy * t);
        near = near.min(x * x + y * y);
        if (a.1 > p.1) != (b.1 > p.1) && p.0 < dx * (p.1 - a.1) / dy + a.0 {
            inside = !inside;
        }
    }
    if inside { -near.sqrt() } else { near.sqrt() }
}

/// What the text says where it can be read. All of it is true, and none of it
/// comes from the vault: this is seen while the vault is locked.
const SAYS: [&[u8]; 7] = [
    b"only you hold the key",
    b"no account",
    b"encrypted on this computer",
    b"no server",
    b"your passwords stay yours",
    b"no tracking",
    b"locked",
];

/// The character that column `i` of row `j` hides, as a place in `GLYPHS`.
fn hidden(i: usize, j: usize) -> u32 {
    // The same words in every row, begun at another place.
    let whole: usize = SAYS.iter().map(|s| s.len() + 3).sum();
    let mut at = (i + j * 41) % whole;
    for says in SAYS {
        if at < says.len() {
            return match says[at] {
                b' ' => 36,
                c => u32::from(c - b'a') + 10,
            };
        }
        if at < says.len() + 3 {
            return 36;
        }
        at -= says.len() + 3;
    }
    36
}

/// How much of each pixel the characters 0 to 9, a to z and the space cover, one after the other, in
/// every size of `SIZES`. Made from DejaVu Sans Mono, 13 pixels high at the
/// usual scale, so that they look the same whatever fonts are installed.
const GLYPHS: &[u8] = include_bytes!("../../assets/type.bin");
/// The place of a character in pixels, for scales of 1 to 2 by quarters, and 3.
const SIZES: [(usize, usize); 6] = [(10, 16), (13, 20), (15, 24), (18, 28), (20, 32), (30, 48)];

/// The characters in one size.
#[derive(Clone, Copy)]
pub struct Type {
    pub across: usize,
    pub down: usize,
    at: usize,
}

impl Type {
    pub fn for_scale(scale: f32) -> Self {
        let nth = match scale {
            2.5.. => 5,
            _ => ((scale - 1.) * 4.).round().clamp(0., 4.) as usize,
        };
        let (across, down) = SIZES[nth];
        let at = SIZES[..nth].iter().map(|(w, h)| w * h * 37).sum();
        Self { across, down, at }
    }

    /// The pixels of row `y` of a character.
    pub fn row(&self, which: u32, y: usize) -> &'static [u8] {
        let from = self.at + (which as usize % 37 * self.down + y) * self.across;
        &GLYPHS[from..from + self.across]
    }
}

impl Cipher {
    pub fn new(outline: &[(f32, f32)]) -> Self {
        let place = |i: usize| (i as f32 / (FIELD - 1) as f32 * 2. - 1.) * REACH + 0.5;
        let field = (0..FIELD * FIELD)
            .map(|i| distance(outline, (place(i % FIELD), place(i / FIELD))))
            .collect();
        Self { field }
    }

    /// How far a place on the tile is from the logo.
    fn off(&self, p: (f32, f32)) -> f32 {
        let last = (FIELD - 1) as f32;
        let to = |v: f32| ((v - 0.5) / REACH + 1.) / 2. * last;
        let (wx, wy) = (to(p.0), to(p.1));
        let (x, y) = (wx.clamp(0., last - 0.01), wy.clamp(0., last - 0.01));
        // Past the table the rest is added, which is close enough out there.
        let past = (wx - x).hypot(wy - y) / last * 2. * REACH;
        let (ix, iy) = (x as usize, y as usize);
        let (fx, fy) = (x - ix as f32, y - iy as f32);
        let at = |x: usize, y: usize| self.field[y * FIELD + x];
        let top = at(ix, iy) + (at(ix + 1, iy) - at(ix, iy)) * fx;
        let low = at(ix, iy + 1) + (at(ix + 1, iy + 1) - at(ix, iy + 1)) * fx;
        top + (low - top) * fy + if past > 0.02 { past } else { 0. }
    }

    /// Scrambled text that never stops changing; the logo is where it is lit.
    /// The characters are made up here and stand for nothing.
    pub fn picture(&self, (width, height): (usize, usize), scale: f32, now: Moment) -> Vec<u8> {
        const LIT: [f32; 3] = [242., 226., 240.];
        const DIM: [f32; 3] = [150., 120., 150.];
        const CLEAR: [f32; 3] = [244., 190., 226.];
        const GROUND: [f32; 3] = [9., 9., 11.];
        let font = Type::for_scale(scale);
        let (w, h) = (width as f32, height as f32);
        let side = (h * 0.60 / TALL).min(w);
        let mut colours = vec![GROUND.map(|c| c as u8); width * height];
        for j in 0..height.div_ceil(font.down) {
            for i in 0..width.div_ceil(font.across) {
                let (left, top) = (i * font.across, j * font.down);
                let seed = hash(i as u32 + 1, j as u32 + 1);
                let (x, y) = (
                    left as f32 + font.across as f32 / 2.,
                    top as f32 + font.down as f32 / 2.,
                );
                let tile = |x: f32, y: f32| ((x - w / 2.) / side + 0.5, (y - h / 2.) / side + 0.5);
                let d = self.off(tile(x, y));
                // How much of the character lies on the logo, not only its middle:
                // the corners of the logo are narrower than a character.
                let covered = match d.abs() * side < font.down as f32 {
                    false => f32::from(d < 0.),
                    true => {
                        let inside = (0..25).filter(|n| {
                            let part = |n: usize| (n as f32 + 0.5) / 5.;
                            let x = left as f32 + part(n % 5) * font.across as f32;
                            let y = top as f32 + part(n / 5) * font.down as f32;
                            logo(self, tile(x, y))
                        });
                        inside.count() as f32 / 25.
                    }
                };
                // Each at its own pace; its brightness stays.
                let pace = 0.20 + 0.9 * part(seed >> 3);
                let beat = now.time * pace + part(seed) + now.charge * 1.5 + now.refused * 9.;
                let mut which = (hash(seed, beat as u32) >> 7) % 16;
                let grain = part(seed >> 9);
                let (mut light, mut colour) = if covered >= 0.3 {
                    let much = (0.62 + 0.38 * grain) * (0.7 + 0.3 * covered);
                    let much = (much + 0.15 * now.charge).min(1.);
                    (much * (1. - 0.75 * now.refused), LIT)
                } else {
                    let near = 0.32 * (-d.max(0.) * 14.).exp();
                    (0.10 + 0.10 * grain + near, DIM)
                };
                // A lens, wider than high as words are. At its edge characters are
                // still being tried; further in they have settled.
                let lens = now.trail.iter().fold(0f32, |most, (px, py, much)| {
                    let (dx, dy) = ((x - px * w) / scale / 165., (y - py * h) / scale / 72.);
                    most.max(much * (1. - dx.hypot(dy)))
                });
                if lens > 0.10 + 0.22 * grain {
                    which = hidden(i, j);
                    light = light.max(0.55 + 0.45 * (lens * 2.).min(1.));
                    colour = CLEAR;
                } else if lens > 0. {
                    which = hash(seed, (now.time * 14.) as u32) % 16;
                    light = light.max(0.30 + lens);
                }
                // Quiet behind the window's buttons.
                let (in_x, in_y) = ((w - x) / scale, y / scale);
                let clear = ((in_x - 130.) / 60.).max((in_y - 44.) / 30.).clamp(0., 1.);
                for y in 0..font.down.min(height - top) {
                    let line = &mut colours[(top + y) * width + left..];
                    let wide = font.across.min(width - left);
                    for (pixel, ink) in line[..wide].iter_mut().zip(font.row(which, y)) {
                        if *ink > 0 {
                            let ink = f32::from(*ink) / 255. * clear;
                            *pixel = std::array::from_fn(|c| {
                                (GROUND[c] + (colour[c] * light - GROUND[c]) * ink) as u8
                            });
                        }
                    }
                }
            }
        }
        pixels::colours(&colours, width)
    }
}
