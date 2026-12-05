//! The aquarium: a few fish steer toward wandering targets (a bounded turn rate and eased speed, so
//! they glide and bank instead of jittering), bubbles rise and wobble, weed sways from the floor in
//! line glyphs. Units are cells and seconds.

use super::{backdrop, Glyph, Grid, Rng, Tones};
use std::f32::consts::{PI, TAU};

/// Cruise speed range (cells/s), the most a fish turns per second (rad), and how close to a target
/// counts as there (cells).
pub const SPEED: (f32, f32) = (1.6, 3.2);
pub const TURN: f32 = 0.7;
const ARRIVE: f32 = 6.0;
/// Fish keep this share of the height away from the top and the floor.
pub const BAND: (f32, f32) = (0.12, 0.80);

struct Fish {
    x: f32,
    y: f32,
    heading: f32,
    speed: f32,
    cruise: f32,
    target: (f32, f32),
    len: f32,
    colour: u32,
    phase: f32,
}

struct Bubble {
    x: f32,
    y: f32,
    seed: f32,
}

pub struct Aquarium {
    fish: Vec<Fish>,
    bubbles: Vec<Bubble>,
    weeds: Vec<(f32, f32, f32)>,
    rng: Rng,
    bubble_in: f32,
}

/// The calm fish colours: amber, teal, coral, pale blue.
const COLOURS: [u32; 4] = [0xE8A85A, 0x5FC4B8, 0xE07C6B, 0x8FA9FF];

fn margin_x(len: f32) -> f32 {
    len + 2.0
}

impl Aquarium {
    pub fn new(cols: f32, rows: f32) -> Self {
        let mut rng = Rng::new(0x0a9a_1234);
        let count = ((cols * rows) / 9000.0).round().clamp(3.0, 5.0) as usize;
        let mut fish = Vec::with_capacity(count);
        for i in 0..count {
            let len = rng.range(14.0, 24.0);
            let x = rng.range(margin_x(len), cols - margin_x(len));
            let y = rng.range(rows * BAND.0, rows * BAND.1);
            let cruise = rng.range(SPEED.0, SPEED.1);
            let mut f = Fish { x, y, heading: rng.range(-PI, PI), speed: cruise, cruise, target: (x, y), len, colour: COLOURS[i % COLOURS.len()], phase: rng.range(0.0, TAU) };
            f.target = Self::wander(&mut rng, len, cols, rows);
            fish.push(f);
        }
        let weeds = (0..((cols / 22.0) as usize).clamp(3, 10)).map(|_| (rng.range(3.0, cols - 3.0), rng.range(rows * 0.10, rows * 0.22), rng.range(0.0, TAU))).collect();
        Self { fish, bubbles: Vec::new(), weeds, rng, bubble_in: 1.0 }
    }

    fn wander(rng: &mut Rng, len: f32, cols: f32, rows: f32) -> (f32, f32) {
        (rng.range(margin_x(len), cols - margin_x(len)), rng.range(rows * BAND.0, rows * BAND.1))
    }

    pub fn step(&mut self, dt: f32, cols: f32, rows: f32) {
        if dt <= 0.0 {
            return;
        }
        for f in &mut self.fish {
            let (dx, dy) = (f.target.0 - f.x, f.target.1 - f.y);
            if dx.hypot(dy) < ARRIVE {
                f.target = Self::wander(&mut self.rng, f.len, cols, rows);
                f.cruise = self.rng.range(SPEED.0, SPEED.1);
            }
            let want = (f.target.1 - f.y).atan2(f.target.0 - f.x);
            let mut turn = want - f.heading;
            while turn > PI {
                turn -= TAU;
            }
            while turn < -PI {
                turn += TAU;
            }
            // Bounded and eased: a gentle bank, never a snap.
            let step = (turn * 1.5 * dt).clamp(-TURN * dt, TURN * dt);
            f.heading += step;
            // Slow down while turning hard, ease back to cruise.
            let goal = f.cruise * (1.0 - 0.5 * (turn.abs() / PI));
            f.speed += (goal - f.speed) * (1.0 - (-dt * 0.8).exp());
            f.x += f.heading.cos() * f.speed * dt;
            // Fish swim flatter than they turn: vertical motion is damped.
            f.y += f.heading.sin() * f.speed * dt * 0.6;
            let m = margin_x(f.len) * 0.5;
            f.x = f.x.clamp(m, cols - m);
            f.y = f.y.clamp(rows * BAND.0 * 0.5, rows * (BAND.1 + 0.08));
            f.phase += dt * (3.0 + f.speed);
        }
        self.bubble_in -= dt;
        if self.bubble_in <= 0.0 && self.bubbles.len() < 12 {
            let f = &self.fish[(self.rng.next() * self.fish.len() as f32) as usize % self.fish.len()];
            self.bubbles.push(Bubble { x: f.x + f.heading.cos() * f.len * 0.5, y: f.y - 1.0, seed: self.rng.range(0.0, TAU) });
            self.bubble_in = self.rng.range(1.2, 3.0);
        }
        for b in &mut self.bubbles {
            b.y -= dt * 2.4;
        }
        self.bubbles.retain(|b| b.y > -1.0);
    }

    /// `light`: the time of the light through the water (held on Lean, scene/mod.rs).
    pub fn draw(&self, grid: &mut Grid, t: f32, light: f32, tones: &Tones) {
        backdrop(grid, light, tones, tones.tint(0x4FB3BF), 0.45);
        let rows = grid.rows as f32;
        // Weed: a stalk of line glyphs swaying with height.
        for &(bx, h, ph) in &self.weeds {
            let colour = tones.tint(0x6FAF7A);
            let mut prev = bx;
            for k in 0..h as i32 {
                let y = rows - 1.0 - k as f32;
                let sway = (t * 0.7 + ph + k as f32 * 0.22).sin() * (k as f32 / h) * 3.0;
                let x = bx + sway;
                let glyph = if x - prev > 0.25 { Glyph::Slash } else if prev - x > 0.25 { Glyph::Backslash } else { Glyph::Bar };
                grid.put(x.round() as i32, y as i32, tones.fade(colour, 0.15 + 0.3 * (1.0 - k as f32 / h)), 0.9, glyph);
                prev = x;
            }
        }
        for f in &self.fish {
            let colour = tones.tint(f.colour);
            let (c, s) = (f.heading.cos(), f.heading.sin());
            let half = f.len * 0.5;
            let thick = f.len * 0.2;
            let tail = f.len * 0.32;
            let wag = f.phase.sin() * 0.25;
            let r = (half + tail + 1.0) as i32;
            let (fx, fy) = (f.x.round() as i32, f.y.round() as i32);
            for gy in -r..=r {
                for gx in -r..=r {
                    let (px, py) = (gx as f32 + fx as f32 - f.x, (gy as f32 + fy as f32 - f.y) / 0.9);
                    // Fish space: a along the heading, b across.
                    let a = px * c + py * s;
                    let b = -px * s + py * c;
                    let body = (a / half).powi(2) + (b / thick).powi(2);
                    let x = fx + gx;
                    let y = fy + gy;
                    if body <= 1.0 {
                        let rim = body > 0.62;
                        let shade = 0.15 * (b / thick).max(0.0);
                        grid.put(x, y, tones.fade(colour, shade), if rim { 0.7 } else { 0.85 }, Glyph::Dot);
                        // The eye.
                        if (a - half * 0.55).abs() < 0.7 && (b + thick * 0.25).abs() < 0.7 {
                            grid.put(x, y, tones.desk, 1.0, Glyph::Dot);
                        }
                    } else {
                        // The tail fin, wagging.
                        let at = -a - half + 0.5;
                        let bw = b - wag * at;
                        if at > 0.0 && at < tail && bw.abs() < at * 0.9 + 0.4 {
                            grid.put(x, y, tones.fade(colour, 0.25), 0.6, Glyph::Dot);
                        }
                    }
                }
            }
        }
        for b in &self.bubbles {
            let x = b.x + (t * 1.7 + b.seed).sin() * 0.8;
            grid.put(x.round() as i32, b.y.round() as i32, tones.fade(tones.ink, 0.45), 0.55, Glyph::Dot);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fish_stay_in_the_tank_and_glide() {
        let (cols, rows) = (320.0, 180.0);
        let mut a = Aquarium::new(cols, rows);
        let dt = 1.0 / 15.0;
        let mut prev: Vec<f32> = a.fish.iter().map(|f| f.heading).collect();
        for _ in 0..(15 * 600) {
            a.step(dt, cols, rows);
            for (f, h) in a.fish.iter().zip(&prev) {
                assert!(f.x >= 0.0 && f.x <= cols && f.y >= rows * BAND.0 * 0.5 - 1e-3 && f.y <= rows * (BAND.1 + 0.08) + 1e-3, "out of the tank: {} {}", f.x, f.y);
                assert!(f.speed > 0.0 && f.speed <= SPEED.1 + 1e-3, "speed {}", f.speed);
                assert!((f.heading - h).abs() <= TURN * dt + 1e-4, "turned {} in one step", (f.heading - h).abs());
            }
            prev = a.fish.iter().map(|f| f.heading).collect();
        }
        assert!(a.bubbles.len() <= 12);
    }
}
