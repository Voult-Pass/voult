//! The two pictures the door can have, to choose from: the logo as dark
//! glass, and in scrambled text.
//!
//! Pure: a moment in, the bytes of a picture out.

use super::pixels::{self, order};

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum Look {
    #[default]
    Glass,
    Cipher,
}

/// What is going on at the door.
#[derive(Clone, Copy)]
pub struct Moment {
    /// Seconds since it began.
    pub time: f32,
    /// 0 to 1, by typing.
    pub charge: f32,
    /// 1 right after a wrong password, then falling to 0.
    pub refused: f32,
    /// Where the pointer is, in parts of the picture, and how much it counts.
    pub pointer: (f32, f32),
    pub near: f32,
}

/// The table of distances: dots to a side, and how far it goes from the middle
/// of the logo's tile, in sides of the tile.
const FIELD: usize = 512;
const REACH: f32 = 1.3;
/// How high the bolt is in its tile.
const TALL: f32 = 0.734;

pub struct Looks {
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

const NIGHT: [u8; 3] = [0x0A, 0x0A, 0x0C];
const WHITE: [u8; 3] = [0xF2, 0xF4, 0xF7];

const GLASS: [[u8; 3]; 6] = [
    NIGHT,
    [0x17, 0x16, 0x1B],
    [0x2F, 0x2B, 0x36],
    [0x5D, 0x54, 0x68],
    [0xA7, 0x9B, 0xB4],
    WHITE,
];

/// How much of each pixel the characters 0 to f cover, one after the other, in
/// every size of `SIZES`. Made from DejaVu Sans Mono, 13 pixels high at the
/// usual scale, so that they look the same whatever fonts are installed.
const GLYPHS: &[u8] = include_bytes!("../../assets/hex.bin");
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
        let at = SIZES[..nth].iter().map(|(w, h)| w * h * 16).sum();
        Self { across, down, at }
    }

    /// The pixels of row `y` of a character.
    pub fn row(&self, which: u32, y: usize) -> &'static [u8] {
        let from = self.at + (which as usize % 16 * self.down + y) * self.across;
        &GLYPHS[from..from + self.across]
    }
}

impl Looks {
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

    /// The picture for an area of `w` x `h` pixels: its file, and its size,
    /// which may be a little larger than asked for.
    pub fn picture(
        &self,
        look: Look,
        (w, h): (usize, usize),
        scale: f32,
        now: Moment,
    ) -> (Vec<u8>, (usize, usize)) {
        if look == Look::Cipher {
            return (self.cipher(w, h, scale, now), (w, h));
        }
        // A dot in pixels, larger where there would be too many of them.
        let mut cell = (2. * scale).round().max(1.) as usize;
        while (w / cell) * (h / cell) > 260_000 {
            cell += 1;
        }
        let (columns, rows) = (w.div_ceil(cell).max(1), h.div_ceil(cell).max(1));
        let dots = self.glass(columns, rows, now);
        let file = pixels::picture(&dots, columns, cell, &GLASS);
        (file, (columns * cell, rows * cell))
    }

    /// Dots to a side of the tile, for a bolt that takes `tall` of the height.
    fn side(columns: usize, rows: usize, tall: f32) -> f32 {
        (rows as f32 * tall / TALL).min(columns as f32 * 1.0)
    }

    /// Dark glass, one light from the side, hardly any colour.
    fn glass(&self, columns: usize, rows: usize, now: Moment) -> Vec<u8> {
        let (w, h) = (columns as f32, rows as f32);
        let side = Self::side(columns, rows, 0.60);
        let t = now.time;
        // The light drifts, and leans a little towards the pointer.
        let lamp = (
            1.45 + 0.05 * (t * 0.31).sin(),
            0.45 + 0.30 * (t * 0.23).sin() * (1. - now.near)
                + (now.pointer.1 - 0.5) * 1.1 * now.near,
        );
        let edge = w / side / 2. + 0.5;
        // A wrong password takes the light away for a moment. Nothing else moves.
        let power = (0.92 + 0.08 * (t * 0.5).sin() + 0.18 * now.charge) * (1. - 0.75 * now.refused);
        // A reflection that crosses the glass now and then.
        let sweep = (t * 0.16).fract() * 2.6 - 0.8;
        let mut out = Vec::with_capacity(columns * rows);
        for y in 0..rows {
            for x in 0..columns {
                let p = (
                    (x as f32 + 0.5 - w / 2.) / side + 0.5,
                    (y as f32 + 0.5 - h / 2.) / side + 0.5,
                );
                let d = self.off(p);
                let light = if d < 0. {
                    let e = 0.006;
                    let g = (
                        self.off((p.0 + e, p.1)) - self.off((p.0 - e, p.1)),
                        self.off((p.0, p.1 + e)) - self.off((p.0, p.1 - e)),
                    );
                    let (lx, ly) = (lamp.0 - p.0, lamp.1 - p.1);
                    let long = (g.0.hypot(g.1) * lx.hypot(ly)).max(1e-6);
                    let face = ((g.0 * lx + g.1 * ly) / long).max(0.);
                    let body = ((p.0 - 0.25) * 2.).clamp(0., 1.).powf(1.5);
                    let shine = (1. - ((p.0 + p.1 * 0.45 - sweep) * 5.).abs()).max(0.);
                    0.09 + (0.27 * body * (1. - 0.4 * p.1.clamp(0., 1.))
                        + (d * 45.).exp() * 0.55 * face
                        + (d * 170.).exp() * (0.10 + 0.35 * face)
                        + shine * shine * 0.16)
                        * power
                } else {
                    // The glow stands at the edge of the window, hollow in the middle.
                    let bend = 0.55 * (p.1 - lamp.1 - 0.05).powi(2);
                    let away = (edge + 0.21 - p.0 - bend).max(0.);
                    0.95 * (-away * 3.6).exp() * power
                };
                out.push((light.clamp(0., 1.) * 5. + order(x, y)).min(5.) as u8);
            }
        }
        out
    }

    /// Scrambled text that never stops changing; the logo is where it is lit.
    /// The characters are made up here and stand for nothing.
    fn cipher(&self, width: usize, height: usize, scale: f32, now: Moment) -> Vec<u8> {
        const LIT: [f32; 3] = [242., 226., 240.];
        const DIM: [f32; 3] = [150., 120., 150.];
        const GROUND: [f32; 3] = [9., 9., 11.];
        let font = Type::for_scale(scale);
        let (w, h) = (width as f32, height as f32);
        let side = Self::side(width, height, 0.60);
        let mut colours = vec![GROUND.map(|c| c as u8); width * height];
        for j in 0..height.div_ceil(font.down) {
            for i in 0..width.div_ceil(font.across) {
                let (left, top) = (i * font.across, j * font.down);
                let seed = hash(i as u32 + 1, j as u32 + 1);
                let (x, y) = (
                    left as f32 + font.across as f32 / 2.,
                    top as f32 + font.down as f32 / 2.,
                );
                let d = self.off(((x - w / 2.) / side + 0.5, (y - h / 2.) / side + 0.5));
                // Each at its own pace; its brightness stays.
                let pace = 0.20 + 0.9 * part(seed >> 3);
                let beat = now.time * pace + part(seed) + now.charge * 1.5 + now.refused * 9.;
                let which = hash(seed, beat as u32) >> 7;
                let grain = part(seed >> 9);
                let (light, colour) = if d < 0. {
                    let much = 0.62 + 0.38 * grain + 0.15 * now.charge;
                    (much.min(1.) * (1. - 0.75 * now.refused), LIT)
                } else {
                    let far = (x / w - now.pointer.0).hypot((y / h - now.pointer.1) * h / w);
                    let touch = 0.18 * now.near * (-far * far * 45.).exp();
                    (0.10 + 0.10 * grain + 0.32 * (-d * 14.).exp() + touch, DIM)
                };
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
