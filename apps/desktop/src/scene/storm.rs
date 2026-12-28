//! The art of the door: the logo's bolt, as high as the window, standing in a
//! storm. Light falls past it out of the cloud, energy runs down inside it, and
//! now and then it is struck. All of it in six tones with an ordered dither, so
//! that every shade is a pattern of square dots.
//!
//! Pure: a moment in, dots out.

use super::bolt::{self, Channel};

/// From the dark of the room, through the plum of the logo, to its white.
const TONES: [[u8; 3]; 6] = [
    [0x0A, 0x08, 0x0C],
    [0x24, 0x08, 0x1E],
    [0x4C, 0x10, 0x3A],
    [0x8E, 0x3A, 0x7C],
    [0xDF, 0x9F, 0xCC],
    [0xF6, 0xF4, 0xF8],
];

/// The usual 8 x 8 Bayer order.
const BAYER: [[u8; 8]; 8] = [
    [0, 32, 8, 40, 2, 34, 10, 42],
    [48, 16, 56, 24, 50, 18, 58, 26],
    [12, 44, 4, 36, 14, 46, 6, 38],
    [60, 28, 52, 20, 62, 30, 54, 22],
    [3, 35, 11, 43, 1, 33, 9, 41],
    [51, 19, 59, 27, 49, 17, 57, 25],
    [15, 47, 7, 39, 13, 45, 5, 37],
    [63, 31, 55, 23, 61, 29, 53, 21],
];

/// When dot `x`, `y` turns on as light grows from 0 to 1.
pub fn order(x: usize, y: usize) -> f32 {
    (f32::from(BAYER[y % 8][x % 8]) + 0.5) / 64.
}

/// The ends of the bolt, in parts of the logo's tile, as its outline is.
const TIP: (f32, f32) = (0.728, 0.137);
const FOOT: (f32, f32) = (0.327, 0.863);
const MIDDLE: (f32, f32) = (0.5, 0.5);
/// How high the bolt is in the tile, and how wide.
const TALL: f32 = 0.734;
const WIDE: f32 = 0.479;

const NOISE: usize = 256;
/// The table of distances covers the tile and as much again around it.
const FIELD: usize = 192;
const REACH: f32 = 0.75;
const STRIDE: usize = 4;

/// What the storm is doing.
#[derive(Clone, Copy)]
pub struct Moment {
    /// Seconds since it began.
    pub time: f32,
    /// 0 to 1: how much the bolt is charged, by typing.
    pub charge: f32,
    /// Seconds since it was last struck, and by which bolt.
    pub struck: f32,
    pub bolt: u32,
    /// 0 to 1: how badly the picture is shaken, by a wrong password.
    pub shaken: f32,
    /// Where the light comes from, in parts of the picture.
    pub light: (f32, f32),
}

pub struct Storm {
    /// Cloud, computed once and tiling: a frame only looks it up.
    cloud: Vec<f32>,
    /// How far a place is from the outline of the logo; less than 0 inside.
    field: Vec<f32>,
}

fn hash(x: u32, y: u32) -> f32 {
    let mut h = x.wrapping_mul(0x9E37_79B1) ^ y.wrapping_mul(0x85EB_CA77);
    h = (h ^ (h >> 15)).wrapping_mul(0xC2B2_AE3D);
    h ^= h >> 13;
    (h & 0xFFFF) as f32 / 65535.
}

fn smooth(t: f32) -> f32 {
    t * t * (3. - 2. * t)
}

fn step(a: f32, b: f32, x: f32) -> f32 {
    smooth(((x - a) / (b - a)).clamp(0., 1.))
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
        near = near.min(off_line(p, a, b));
        if (a.1 > p.1) != (b.1 > p.1) && p.0 < (b.0 - a.0) * (p.1 - a.1) / (b.1 - a.1) + a.0 {
            inside = !inside;
        }
    }
    if inside { -near } else { near }
}

impl Storm {
    pub fn new(outline: &[(f32, f32)]) -> Self {
        let mut cloud = vec![0.; NOISE * NOISE];
        let mut size = 0.5;
        for octave in 0..5 {
            let cells = 4u32 << octave;
            let scale = cells as f32 / NOISE as f32;
            for (i, out) in cloud.iter_mut().enumerate() {
                let (x, y) = ((i % NOISE) as f32 * scale, (i / NOISE) as f32 * scale);
                let (cx, cy) = (x as u32, y as u32);
                let (fx, fy) = (smooth(x.fract()), smooth(y.fract()));
                let at = |dx, dy| hash((cx + dx) % cells + octave * 97, (cy + dy) % cells + 31);
                let top = at(0, 0) + (at(1, 0) - at(0, 0)) * fx;
                let low = at(0, 1) + (at(1, 1) - at(0, 1)) * fx;
                *out += (top + (low - top) * fy) * size;
            }
            size *= 0.5;
        }
        // Spread over the whole of 0 to 1.
        let ends = |(l, h): (f32, f32), v: &f32| (l.min(*v), h.max(*v));
        let (low, high) = cloud.iter().fold((1., 0.), ends);
        for v in &mut cloud {
            *v = (*v - low) / (high - low);
        }
        let place = |i: usize| (i as f32 / (FIELD - 1) as f32 * 2. - 1.) * REACH + 0.5;
        let field = (0..FIELD * FIELD)
            .map(|i| distance(outline, (place(i % FIELD), place(i / FIELD))))
            .collect();
        Self { cloud, field }
    }

    /// The cloud at a place, 1 being its whole width.
    fn at(&self, x: f32, y: f32) -> f32 {
        let n = NOISE as f32;
        let (x, y) = ((x - x.floor()) * n, (y - y.floor()) * n);
        let (ix, iy) = (x as usize % NOISE, y as usize % NOISE);
        let (fx, fy) = (x - ix as f32, y - iy as f32);
        let (jx, jy) = ((ix + 1) % NOISE, (iy + 1) % NOISE);
        let row = |iy: usize| {
            let (a, b) = (self.cloud[iy * NOISE + ix], self.cloud[iy * NOISE + jx]);
            a + (b - a) * fx
        };
        let (a, b) = (row(iy), row(jy));
        a + (b - a) * fy
    }

    /// How far a place on the tile is from the logo.
    fn off(&self, p: (f32, f32)) -> f32 {
        let last = (FIELD - 1) as f32;
        let to = |v: f32| (((v - 0.5) / REACH + 1.) / 2. * last).clamp(0., last - 0.01);
        let (x, y) = (to(p.0), to(p.1));
        let (ix, iy) = (x as usize, y as usize);
        let (fx, fy) = (x - ix as f32, y - iy as f32);
        let at = |x: usize, y: usize| self.field[y * FIELD + x];
        let top = at(ix, iy) + (at(ix + 1, iy) - at(ix, iy)) * fx;
        let low = at(ix, iy + 1) + (at(ix + 1, iy + 1) - at(ix, iy + 1)) * fx;
        top + (low - top) * fy
    }

    /// The tone of every dot, row by row.
    pub fn dots(&self, columns: usize, rows: usize, now: Moment) -> Vec<u8> {
        let t = now.time;
        let (w, h) = (columns as f32, rows as f32);
        // Dots to one side of the logo's tile.
        let side = (h * 0.66 / TALL).min(w * 0.66 / WIDE);
        let (cx, cy) = (w * 0.5, h * 0.5);
        let on_tile = |x: f32, y: f32| ((x - cx) / side + MIDDLE.0, (y - cy) / side + MIDDLE.1);
        let on_dots = |(x, y): (f32, f32)| (cx + (x - MIDDLE.0) * side, cy + (y - MIDDLE.1) * side);

        // A strike is there at once, stutters, and dies away.
        let s = now.struck;
        let flash = match s {
            ..0.06 => 1.,
            ..0.12 => 0.35,
            ..0.20 => 0.9,
            _ => 0.9 * (-(s - 0.20) * 3.2).exp(),
        };
        // What it leaves in the bolt runs down and out of it.
        let surge = s * 1.5;
        let lamp = on_tile(now.light.0 * w, now.light.1 * h);
        let power = 0.92 + 0.08 * (t * 0.9).sin() + 0.45 * flash + 0.20 * now.charge;

        // Cloud and shafts change slowly from place to place, so they are worked
        // out for every fourth dot each way, and what lies between is between.
        let (wide, high) = (columns / STRIDE + 2, rows / STRIDE + 2);
        let air: Vec<f32> = (0..wide * high)
            .map(|i| {
                let (x, y) = (i % wide, i / wide);
                let p = on_tile((x * STRIDE) as f32, (y * STRIDE) as f32);
                self.air(p, lamp, order(x, y), t, flash) * power
            })
            .collect();

        let mut light = vec![0f32; columns * rows];
        for (i, out) in light.iter_mut().enumerate() {
            let (dx, dy) = (i % columns, i / columns);
            let p = on_tile(dx as f32 + 0.5, dy as f32 + 0.5);
            let off = self.off(p);

            *out = if off < 0. {
                let deep = -off;
                let (lx, ly) = (lamp.0 - p.0, lamp.1 - p.1);
                let far = lx.hypot(ly).max(1e-3);
                // How far down the bolt: 0 at its tip.
                let along = ((p.1 - TIP.1) / (FOOT.1 - TIP.1)).clamp(0., 1.);
                // Energy: thin bright folds that stream down through it.
                let (u, v) = (p.0 * 0.62 + p.1 * 0.20, p.1 * 0.40 - t * 0.050);
                let warp = self.at(u * 0.8 + 0.1, v + 0.4);
                let fold = self.at(u + warp * 0.30, v * 1.4 + warp * 0.24);
                let vein = (1. - (fold - 0.5).abs() * 8.).max(0.);
                let fine = (1. - (warp - 0.52).abs() * 11.).max(0.);
                // Lit on the side of the lamp, like glass that is thick.
                let e = 0.012;
                let slope = (
                    self.off((p.0 + e, p.1)) - self.off((p.0 - e, p.1)),
                    self.off((p.0, p.1 + e)) - self.off((p.0, p.1 - e)),
                );
                let facing = ((slope.0 * lx + slope.1 * ly) / (2. * e * far)).max(0.);
                let rim = (1. - deep / 0.050).max(0.).powi(2);
                let edge = (1. - deep * side / 1.6).max(0.);
                let body = 0.05 + 0.10 * (1. - along) + 0.09 * fold;
                let run = (1. - (along - surge).abs() * 3.2).max(0.) * (1. - s * 0.5).max(0.);
                body + vein * vein * (0.46 + 0.40 * now.charge)
                    + fine * 0.18
                    + rim * (0.08 + 0.50 * facing) * power
                    + edge * (0.38 + 0.4 * facing)
                    + run * 0.50
                    + flash * 0.42
            } else {
                let (x, y) = (dx / STRIDE, dy / STRIDE);
                let part = |v: usize| (v % STRIDE) as f32 / STRIDE as f32;
                let (fx, fy) = (part(dx), part(dy));
                let at = |x: usize, y: usize| air[y * wide + x];
                let top = at(x, y) + (at(x + 1, y) - at(x, y)) * fx;
                let low = at(x, y + 1) + (at(x + 1, y + 1) - at(x, y + 1)) * fx;
                let halo = (-off * 11.).exp() * (0.03 + 0.12 * now.charge + 0.34 * flash);
                top + (low - top) * fy + halo
            };
        }

        self.rain(&mut light, columns, t, side, &on_tile);
        // Darker at the top, where the window's buttons are.
        for (y, row) in light.chunks_exact_mut(columns).enumerate() {
            let much = 0.3 + 0.7 * step(0.03, 0.13, y as f32 / h);
            row.iter_mut().for_each(|v| *v *= much);
        }

        // Out of the cloud into the tip, and from the foot into the ground.
        if flash > 0.03 {
            let lean = hash(now.bolt, 77) - 0.5;
            let (tip, foot) = (on_dots(TIP), on_dots(FOOT));
            for (seed, from, to) in [
                (now.bolt * 2 + 1, (tip.0 + w * lean * 0.5, -4.), tip),
                (now.bolt * 2 + 90, foot, (foot.0 - w * lean * 0.4, h + 4.)),
            ] {
                for Channel { points, weight } in bolt::strike(seed, from, to, 2) {
                    let much = flash * (0.4 + 0.9 * weight);
                    draw(&mut light, columns, &points, much, side * 0.0075 * weight);
                }
            }
        }

        let last = (TONES.len() - 1) as f32;
        let mut dots: Vec<u8> = light
            .iter()
            .enumerate()
            .map(|(i, light)| (light.clamp(0., 1.) * last + order(i % columns, i / columns)) as u8)
            .collect();
        if now.shaken > 0.02 {
            // Bands of rows slip sideways, others every few hundredths.
            let beat = (t * 24.) as u32;
            for (y, row) in dots.chunks_exact_mut(columns).enumerate() {
                let band = hash(y as u32 / 7, beat) - 0.5;
                if band.abs() > 0.5 - 0.45 * now.shaken {
                    let slip = (band * now.shaken * w * 0.32) as isize;
                    row.rotate_right(slip.rem_euclid(columns as isize) as usize);
                }
            }
        }
        dots
    }

    /// The light in the cloud at a place outside the logo.
    fn air(&self, p: (f32, f32), lamp: (f32, f32), jitter: f32, t: f32, flash: f32) -> f32 {
        let (lx, ly) = (lamp.0 - p.0, lamp.1 - p.1);
        let far = lx.hypot(ly).max(1e-3);
        // Cloud bent by cloud: it folds and tears as it drifts.
        let (u, v) = (p.0 * 0.30 + t * 0.012, p.1 * 0.30);
        let bend = self.at(u * 0.9 + 0.3, v * 0.9 - t * 0.009);
        let cloud = self.at(u + bend * 0.45, v * 1.5 + bend * 0.35);
        // Towards the lamp: whatever of the logo lies between keeps the light
        // off, which draws shafts into the cloud.
        const STEPS: usize = 14;
        let reach = far.min(0.85);
        let mut open = 0f32;
        for k in 0..STEPS {
            let d = (k as f32 + jitter * 0.5) / STEPS as f32 * reach / far;
            open += step(-0.012, 0.020, self.off((p.0 + lx * d, p.1 + ly * d)));
        }
        let open = (open / STEPS as f32).powi(2);
        // Soft where the lamp itself is: it lights the cloud, not the room.
        let beam = (-(far * far + 0.16).sqrt() * 1.45).exp() * 1.22;
        let mist = 0.24 + 0.95 * step(0.12, 0.88, cloud);
        // Light thins out quickly: most of the picture is night.
        let lit = beam * mist * (0.06 + 0.94 * open);
        0.01 + 0.95 * lit.powf(1.35) + cloud * cloud * (0.06 + 0.16 * flash)
    }

    /// Thin slanted streaks, brighter where there is light to catch.
    fn rain(
        &self,
        light: &mut [f32],
        columns: usize,
        t: f32,
        side: f32,
        on_tile: &impl Fn(f32, f32) -> (f32, f32),
    ) {
        let rows = light.len() / columns;
        let long = (side * 0.055) as usize;
        for drop in 0..(columns / 2) as u32 {
            let speed = 0.55 + 0.6 * hash(drop, 5);
            let fall = t * speed + hash(drop, 9);
            let (turn, down) = (fall.floor() as u32, fall.fract());
            let x = hash(drop * 31 + turn, 13) * columns as f32 * 1.2;
            let y = down * (rows + long * 2) as f32 - long as f32;
            for k in 0..long {
                let (x, y) = (x - (y + k as f32) * 0.16, y + k as f32);
                if x < 0. || y < 0. || x as usize >= columns || y as usize >= rows {
                    continue;
                }
                // In front of nothing: the logo stands nearer than the rain.
                if self.off(on_tile(x, y)) > 0. {
                    let at = &mut light[y as usize * columns + x as usize];
                    *at += (0.05 + *at * 0.35) * (k as f32 / long as f32);
                }
            }
        }
    }
}

/// Adds a glowing line to the light. `width` is half that of its core.
fn draw(light: &mut [f32], columns: usize, points: &[(f32, f32)], much: f32, width: f32) {
    let rows = light.len() / columns;
    let reach = (width * 7.).max(3.);
    for pair in points.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let range = |a: f32, b: f32, end: usize| {
            let from = (a.min(b) - reach).max(0.) as usize;
            from.min(end)..((a.max(b) + reach + 1.).max(0.) as usize).min(end)
        };
        for y in range(a.1, b.1, rows) {
            for x in range(a.0, b.0, columns) {
                let off = off_line((x as f32 + 0.5, y as f32 + 0.5), a, b);
                let glow = match off < width.max(0.6) {
                    true => much,
                    false => much * 0.5 * (1. - off / reach).max(0.).powi(2),
                };
                let at = &mut light[y * columns + x];
                *at = at.max(glow);
            }
        }
    }
}

/// The colour of every tone.
pub fn tones() -> &'static [[u8; 3]] {
    &TONES
}
