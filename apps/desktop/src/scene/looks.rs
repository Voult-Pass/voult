//! The three pictures the door can have, to choose from: the logo as dark
//! glass, in scrambled text, and in the fine lines of a banknote.
//!
//! Pure: a moment in, the bytes of a picture out.

use std::f32::consts::TAU;
use std::sync::Mutex;

use super::pixels::{self, order};

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum Look {
    #[default]
    Glass,
    Cipher,
    Print,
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

/// What a pixel of the line work needs, worked out once for a size.
struct Line {
    phase: f32,
    sway: f32,
    /// 0 to 15: how plum and strong the line is there.
    fade: u8,
    /// 0 to 15: how much of the pixel is the logo.
    logo: u8,
}

pub struct Looks {
    /// How far a place is from the outline of the logo; less than 0 inside.
    field: Vec<f32>,
    lines: Mutex<(usize, usize, Vec<Line>)>,
    wave: Vec<f32>,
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

fn blend(a: [u8; 3], b: [u8; 3], t: f32) -> [u8; 3] {
    std::array::from_fn(|i| (f32::from(a[i]) + (f32::from(b[i]) - f32::from(a[i])) * t) as u8)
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

/// The sixteen characters, 4 x 6 dots each, one row to four bits.
const GLYPHS: [u32; 16] = [
    0x699996, 0x262227, 0x69124F, 0xE1611E, 0x1359F1, 0xF8E11E, 0x68E996, 0xF12244, 0x696996,
    0x699716, 0x061797, 0x88E99E, 0x069896, 0x117997, 0x069F86, 0x34E444,
];
/// The place of a character, in dots.
pub const ACROSS: usize = 5;
pub const DOWN: usize = 8;

/// Whether dot `x`, `y` of the place of a character is lit.
pub fn glyph(which: u32, x: usize, y: usize) -> bool {
    x < 4 && (1..7).contains(&y) && GLYPHS[which as usize % 16] >> ((6 - y) * 4 + 3 - x) & 1 == 1
}

impl Looks {
    pub fn new(outline: &[(f32, f32)]) -> Self {
        let place = |i: usize| (i as f32 / (FIELD - 1) as f32 * 2. - 1.) * REACH + 0.5;
        let field = (0..FIELD * FIELD)
            .map(|i| distance(outline, (place(i % FIELD), place(i / FIELD))))
            .collect();
        let wave = (0..1024).map(|i| (i as f32 / 1024. * TAU).cos()).collect();
        Self {
            field,
            lines: Mutex::new((0, 0, Vec::new())),
            wave,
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

    /// The picture for an area of `w` x `h` pixels: its file, and its size,
    /// which may be a little larger than asked for.
    pub fn picture(
        &self,
        look: Look,
        (w, h): (usize, usize),
        scale: f32,
        now: Moment,
    ) -> (Vec<u8>, (usize, usize)) {
        // A dot in pixels, larger where there would be too many of them.
        let (dot, most) = match look {
            Look::Print => (1., 800_000),
            _ => ((2. * scale).round().max(1.), 260_000),
        };
        let mut cell = dot as usize;
        while (w / cell) * (h / cell) > most {
            cell += 1;
        }
        let (columns, rows) = (w.div_ceil(cell).max(1), h.div_ceil(cell).max(1));
        let (dots, palette) = match look {
            Look::Glass => (self.glass(columns, rows, now), GLASS.to_vec()),
            Look::Cipher => self.cipher(columns, rows, now),
            Look::Print => self.print(columns, rows, now),
        };
        let file = pixels::picture(&dots, columns, cell, &palette);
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
    fn cipher(&self, columns: usize, rows: usize, now: Moment) -> (Vec<u8>, Vec<[u8; 3]>) {
        const STEPS: usize = 24;
        let shades = |to: [u8; 3]| (0..STEPS).map(move |i| blend(NIGHT, to, i as f32 / 23.));
        let palette = shades([0xA8, 0x86, 0xA4])
            .chain(shades([0xF6, 0xEC, 0xF6]))
            .collect();
        let (w, h) = (columns as f32, rows as f32);
        let side = Self::side(columns, rows, 0.62);
        let mut dots = vec![0u8; columns * rows];
        for j in 0..rows.div_ceil(DOWN) {
            for i in 0..columns.div_ceil(ACROSS) {
                let seed = hash(i as u32 + 1, j as u32 + 1);
                let middle = ((i * ACROSS) as f32 + 2., (j * DOWN) as f32 + 4.);
                let p = (
                    (middle.0 - w / 2.) / side + 0.5,
                    (middle.1 - h / 2.) / side + 0.5,
                );
                let d = self.off(p);
                // Each at its own pace.
                let pace = 0.25 + 1.1 * part(seed >> 3);
                let beat = now.time * pace + part(seed) + now.charge * 1.5 + now.refused * 9.;
                let which = hash(seed, beat as u32);
                // Just changed: a little brighter.
                let fresh = (1. - beat.fract() * 4.).max(0.);
                let far =
                    (middle.0 / w - now.pointer.0).hypot((middle.1 / h - now.pointer.1) * h / w);
                let touch = now.near * (-far * far * 45.).exp();
                let grain = part(which >> 5);
                let (light, base) = if d < 0. {
                    let much = 0.55 + 0.30 * grain + 0.25 * fresh + 0.2 * now.charge;
                    (much * (1. - 0.7 * now.refused), STEPS)
                } else {
                    let much = 0.09 + 0.09 * grain + 0.30 * (-d * 14.).exp();
                    (much + 0.14 * fresh + 0.40 * touch, 0)
                };
                let tone = base + (light.clamp(0., 1.) * 23.) as usize;
                for y in 0..DOWN.min(rows - j * DOWN) {
                    for x in 0..ACROSS.min(columns - i * ACROSS) {
                        if glyph(which, x, y) {
                            dots[(j * DOWN + y) * columns + i * ACROSS + x] = tone as u8;
                        }
                    }
                }
            }
        }
        (dots, palette)
    }

    /// Two sets of fine lines that cross, as on a banknote, around the logo.
    fn print(&self, columns: usize, rows: usize, now: Moment) -> (Vec<u8>, Vec<[u8; 3]>) {
        // 16 strengths of 15 shades of the line, then 16 of the logo's edge.
        let palette = (0..240)
            .map(|i| {
                let (fade, shade) = ((i / 15) as f32 / 15., (i % 15) as f32 / 14.);
                let line = blend([0x4C, 0x4A, 0x55], [0xAE, 0x66, 0x9E], fade);
                blend(NIGHT, line, shade * (0.30 + 0.70 * fade))
            })
            .chain((0..16).map(|i| blend(NIGHT, WHITE, i as f32 / 15.)))
            .collect();
        let mut lines = self.lines.lock().unwrap_or_else(|e| e.into_inner());
        if (lines.0, lines.1) != (columns, rows) {
            *lines = (columns, rows, self.lines(columns, rows));
        }
        let wave = |phase: f32| self.wave[(phase * (1024. / TAU)) as i32 as usize & 1023];
        // Typing draws the lines in; a wrong password pulls them straight.
        let flow = now.time * 0.45 - now.charge * 3.;
        let sway = (1. + 0.25 * (now.time * 0.4).sin()) * (1. - now.refused);
        let dots = lines.2.iter().map(|line| {
            if line.logo > 0 {
                return 240 + line.logo;
            }
            let a = wave(line.phase - flow + line.sway * sway + 1e4 * TAU);
            let b = wave(line.phase - flow - line.sway * sway + 1e4 * TAU);
            let ink = ((a.max(b) - 0.80) / 0.17).clamp(0., 1.);
            line.fade * 15 + (ink * 14.) as u8
        });
        (dots.collect(), palette)
    }

    fn lines(&self, columns: usize, rows: usize) -> Vec<Line> {
        let (w, h) = (columns as f32, rows as f32);
        let side = Self::side(columns, rows, 0.46).min(w * 0.95);
        (0..columns * rows)
            .map(|i| {
                let (x, y) = ((i % columns) as f32 + 0.5, (i / columns) as f32 + 0.5);
                let (px, py) = ((x - w / 2.) / side, (y - h / 2.) / side);
                let d = self.off((px + 0.5, py + 0.5));
                // The outline of the logo near it, circles far from it.
                let round = (d / 0.6).clamp(0., 1.);
                let e = d * (1. - round) + (px.hypot(py) - 0.18) * round;
                // A clear margin around the logo.
                let start = ((d - 0.018) * 60.).clamp(0., 1.);
                let fade = (-d.max(0.) * 2.6).exp() * start;
                Line {
                    phase: e * TAU * 25.,
                    sway: 2.1 * (py.atan2(px) * 9.).sin() * (d * 4.).clamp(0., 1.),
                    fade: (fade * 15.) as u8,
                    logo: ((0.5 - d * side).clamp(0., 1.) * 15.) as u8,
                }
            })
            .collect()
    }
}
