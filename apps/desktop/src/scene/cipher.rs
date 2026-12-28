//! The picture of the door: the logo in scrambled text. Under the pointer the
//! text can be read.
//!
//! Pure: a moment in, the bytes of a picture out.

use std::sync::Mutex;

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
    /// Where the pointer went since the last frame, in parts of the picture.
    pub pointer: Option<[(f32, f32); 2]>,
    /// Seconds since the last frame.
    pub passed: f32,
}

/// The table of distances: dots to a side, and how far it goes from the middle
/// of the logo's tile, in sides of the tile.
const FIELD: usize = 512;
const REACH: f32 = 1.3;
/// How high the bolt is in its tile.
const TALL: f32 = 0.734;

/// The place of one character.
struct Cell {
    /// Its middle, in pixels, and how far that is from the logo.
    middle: (f32, f32),
    off: f32,
    /// How much of it lies on the logo.
    covered: f32,
    seed: u32,
    /// 0 to 1: how far it has been made readable. It follows the pointer
    /// slowly, which is what makes the text settle and dissolve.
    heat: f32,
}

#[derive(Default)]
struct Page {
    size: (usize, usize),
    across: usize,
    cells: Vec<Cell>,
}

pub struct Cipher {
    page: Mutex<Page>,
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

fn smooth(t: f32) -> f32 {
    t * t * (3. - 2. * t)
}

/// How far `p` is from the line from `a` to `b`.
fn off_line(p: (f32, f32), a: (f32, f32), b: (f32, f32)) -> f32 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let along = ((p.0 - a.0) * dx + (p.1 - a.1) * dy) / (dx * dx + dy * dy).max(1e-9);
    let t = along.clamp(0., 1.);
    (p.0 - a.0 - dx * t).hypot(p.1 - a.1 - dy * t)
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
/// Short, so that one fits under the pointer.
const SAYS: [&[u8]; 7] = [
    b"only yours",
    b"no account",
    b"encrypted",
    b"no server",
    b"private",
    b"no tracking",
    b"locked",
];

/// The character that column `i` of row `j` hides, as a place in `GLYPHS`.
fn hidden(i: usize, j: usize) -> u32 {
    // The same words in every row, begun at another place.
    let whole: usize = SAYS.iter().map(|s| s.len() + 2).sum();
    let mut at = (i + j * 29) % whole;
    for says in SAYS {
        if at < says.len() {
            return match says[at] {
                b' ' => 36,
                c => u32::from(c - b'a') + 10,
            };
        }
        if at < says.len() + 2 {
            return 36;
        }
        at -= says.len() + 2;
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
        Self {
            field,
            page: Mutex::default(),
        }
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

    fn page(&self, width: usize, height: usize, font: Type) -> Page {
        let (w, h) = (width as f32, height as f32);
        let side = (h * 0.60 / TALL).min(w);
        let tile = |x: f32, y: f32| ((x - w / 2.) / side + 0.5, (y - h / 2.) / side + 0.5);
        let across = width.div_ceil(font.across);
        let cells = (0..across * height.div_ceil(font.down)).map(|n| {
            let (i, j) = (n % across, n / across);
            let (left, top) = ((i * font.across) as f32, (j * font.down) as f32);
            let at = |x: f32, y: f32| (left + x * font.across as f32, top + y * font.down as f32);
            let middle = at(0.5, 0.5);
            // Not only its middle: the corners of the logo are narrower than a
            // character.
            let inside = (0..25).filter(|n| {
                let (x, y) = at(((n % 5) as f32 + 0.5) / 5., ((n / 5) as f32 + 0.5) / 5.);
                logo(self, tile(x, y))
            });
            Cell {
                middle,
                off: self.off(tile(middle.0, middle.1)) * side,
                covered: inside.count() as f32 / 25.,
                seed: hash(i as u32 + 1, j as u32 + 1),
                heat: 0.,
            }
        });
        Page {
            size: (width, height),
            across,
            cells: cells.collect(),
        }
    }

    /// Scrambled text that never stops changing; the logo is where it is lit.
    /// The characters are made up here and stand for nothing.
    pub fn picture(&self, (width, height): (usize, usize), scale: f32, now: Moment) -> Vec<u8> {
        const LIT: [f32; 3] = [242., 226., 240.];
        const DIM: [f32; 3] = [150., 120., 150.];
        const CLEAR: [f32; 3] = [196., 150., 182.];
        const GROUND: [f32; 3] = [9., 9., 11.];
        let font = Type::for_scale(scale);
        let mut page = self.page.lock().unwrap_or_else(|e| e.into_inner());
        if page.size != (width, height) {
            *page = self.page(width, height, font);
        }
        let (w, h) = (width as f32, height as f32);
        let across = page.across;
        // Quick to settle, slower to dissolve.
        let (rise, fall) = (
            1. - (-now.passed * 13.).exp(),
            1. - (-now.passed * 4.).exp(),
        );
        // The way of the pointer, on a scale that makes the lens a circle.
        let lens = |(x, y): (f32, f32)| (x / scale / 92., y / scale / 46.);
        let way = now
            .pointer
            .map(|way| way.map(|(x, y)| lens((x * w, y * h))));

        let mut colours = vec![GROUND.map(|c| c as u8); width * height];
        for (n, cell) in page.cells.iter_mut().enumerate() {
            let (i, j) = (n % across, n / across);
            let (left, top) = (i * font.across, j * font.down);
            let seed = cell.seed;
            let grain = part(seed >> 9);
            // Each at its own pace; its brightness stays. A new one fades in.
            let pace = 0.20 + 0.9 * part(seed >> 3);
            let beat = now.time * pace + part(seed) + now.charge * 1.5 + now.refused * 9.;
            let mut which = (hash(seed, beat as u32) >> 7) % 16;
            let mut ink = 0.35 + 0.65 * (beat.fract() / pace / 0.18).min(1.);

            let colour = if cell.covered >= 0.3 {
                // The logo is left alone by the pointer.
                let much = (0.62 + 0.38 * grain) * (0.7 + 0.3 * cell.covered);
                let much = (much + 0.15 * now.charge).min(1.) * (1. - 0.75 * now.refused);
                LIT.map(|c| c * much)
            } else {
                // Around the logo too, a character wide, so that its edge stays.
                let clear = ((cell.off / scale - 7.) / 8.).clamp(0., 1.);
                let wanted = way.map_or(0., |[a, b]| {
                    let far = off_line(lens(cell.middle), a, b);
                    smooth((1.25 - far).clamp(0., 1.)) * clear
                });
                let part = if wanted > cell.heat { rise } else { fall };
                cell.heat += (wanted - cell.heat) * part;
                let near = 0.32 * (-cell.off.max(0.) * 14. * TALL / (h * 0.60)).exp();
                let much = 0.10 + 0.10 * grain + near;
                // It changes places with the hidden one while neither is seen.
                let turn = 0.30 + 0.30 * grain;
                if cell.heat > turn {
                    (which, ink) = (hidden(i, j), 1.);
                }
                if cell.heat > 0.02 {
                    ink *= ((cell.heat - turn).abs() / 0.16).min(1.);
                }
                let heat = smooth(cell.heat);
                std::array::from_fn(|c| {
                    let dim = DIM[c] * much;
                    dim + (CLEAR[c] - dim) * heat
                })
            };
            // Quiet behind the window's buttons.
            let (in_x, in_y) = ((w - cell.middle.0) / scale, cell.middle.1 / scale);
            ink *= ((in_x - 130.) / 60.).max((in_y - 44.) / 30.).clamp(0., 1.);
            if ink <= 0. {
                continue;
            }
            for y in 0..font.down.min(height - top) {
                let line = &mut colours[(top + y) * width + left..];
                let wide = font.across.min(width - left);
                for (pixel, cover) in line[..wide].iter_mut().zip(font.row(which, y)) {
                    if *cover > 0 {
                        let ink = f32::from(*cover) / 255. * ink;
                        *pixel = std::array::from_fn(|c| {
                            (GROUND[c] + (colour[c] - GROUND[c]) * ink) as u8
                        });
                    }
                }
            }
        }
        pixels::colours(&colours, width)
    }
}
