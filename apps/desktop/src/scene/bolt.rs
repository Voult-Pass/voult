//! Lightning from a small seeded function: a line broken in the middle again
//! and again, which sheds thinner branches on its way down. Pure and the same
//! on every computer.

/// Places are in dots, or any other unit that is as wide as it is high.
pub type Place = (f32, f32);

pub struct Channel {
    pub points: Vec<Place>,
    /// 1 for the main channel, less for each branch off it.
    pub weight: f32,
}

/// xorshift; the quality of the randomness does not matter here.
struct Dice(u32);

impl Dice {
    /// -1 to 1.
    fn roll(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        (self.0 >> 8) as f32 / (1u32 << 23) as f32 - 1.
    }
}

fn crooked(from: Place, to: Place, rough: f32, dice: &mut Dice) -> Vec<Place> {
    let mut points = vec![from, to];
    let length = (to.0 - from.0).hypot(to.1 - from.1);
    let mut sway = length * rough;
    while length / points.len() as f32 > 2.5 {
        let mut finer = Vec::with_capacity(points.len() * 2);
        for pair in points.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let long = dx.hypot(dy).max(1e-6);
            // Across the line, and never exactly at its middle.
            let (off, along) = (dice.roll() * sway, 0.5 + dice.roll() * 0.14);
            finer.push(a);
            finer.push((
                a.0 + (b.0 - a.0) * along - dy / long * off,
                a.1 + (b.1 - a.1) * along + dx / long * off,
            ));
        }
        finer.push(points[points.len() - 1]);
        points = finer;
        sway *= 0.54;
    }
    points
}

fn grow(from: Place, to: Place, weight: f32, depth: u8, dice: &mut Dice, out: &mut Vec<Channel>) {
    let points = crooked(from, to, 0.15, dice);
    if depth > 0 {
        let length = (to.0 - from.0).hypot(to.1 - from.1);
        let every = if depth > 1 { 5 } else { 9 };
        for at in (4..points.len().saturating_sub(4)).step_by(every) {
            if dice.roll() < 0.15 {
                continue;
            }
            // Branches leave to one side and go on downwards.
            let side = dice.roll().signum();
            let reach = length * (0.18 + dice.roll().abs() * 0.34);
            let lean = 0.55 + dice.roll().abs() * 0.75;
            let end = (
                points[at].0 + side * lean.sin() * reach,
                points[at].1 + lean.cos() * reach,
            );
            grow(points[at], end, weight * 0.5, depth - 1, dice, out);
        }
    }
    out.push(Channel { points, weight });
}

/// The main channel comes last.
pub fn strike(seed: u32, from: Place, to: Place, depth: u8) -> Vec<Channel> {
    let mut out = Vec::new();
    grow(
        from,
        to,
        1.,
        depth,
        &mut Dice(seed.wrapping_mul(0x9E37_79B1) | 1),
        &mut out,
    );
    out
}
