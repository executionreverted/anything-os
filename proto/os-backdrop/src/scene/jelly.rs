//! Jellyfish: dotted bells with a bright rim and a tinted fill, fine tentacles of line glyphs that
//! trail and sway. Each bell pulses (a quick contraction that pushes it up, then a slow relax while
//! it sinks a little), drifts sideways on a slow sine, and comes back in from below once it has left
//! the top. Units are cells and seconds.

use super::{backdrop, smooth, Glyph, Grid, Rng, Tones};
use std::f32::consts::TAU;

/// The upward push of one pulse (cells/s), the drag (1/s) and the sink (cells/s).
pub const THRUST: f32 = 5.0;
const DRAG: f32 = 1.4;
const SINK: f32 = 0.35;
/// Fastest a bell may move (cells/s).
pub const MAX_V: f32 = 5.0;

struct Jelly {
    x: f32,
    y: f32,
    vy: f32,
    r: f32,
    period: f32,
    phase: f32,
    sway: f32,
    home: f32,
    colour: u32,
    tentacles: Vec<(f32, f32, f32)>,
}

pub struct Jellies {
    list: Vec<Jelly>,
}

const COLOURS: [u32; 3] = [0xE07C8B, 0x4FB3BF, 0x9D8CFF];

impl Jellies {
    pub fn new(cols: f32, rows: f32) -> Self {
        let mut rng = Rng::new(0x1e11_7f15);
        let n = ((cols / 70.0).round() as usize).clamp(2, 5);
        let list = (0..n)
            .map(|i| {
                let r = rng.range(10.0, 17.0);
                let home = (i as f32 + 0.5) / n as f32 * cols + rng.range(-6.0, 6.0);
                let tentacles = (0..(r as usize / 2 + 3)).map(|_| (rng.range(-0.8, 0.8), rng.range(r * 1.2, r * 2.6), rng.range(0.0, TAU))).collect();
                let sway = rng.range(0.0, TAU);
                let x = (home + sway.sin() * 8.0).clamp(r + 1.0, cols - r - 1.0);
                Jelly { x, y: rng.range(rows * 0.3, rows * 0.9), vy: 0.0, r, period: rng.range(2.6, 3.6), phase: rng.range(0.0, 1.0), sway, home, colour: COLOURS[i % COLOURS.len()], tentacles }
            })
            .collect();
        Self { list }
    }

    /// How contracted a bell is (0 relaxed, 1 fully in) at its pulse phase.
    fn squeeze(phase: f32) -> f32 {
        let p = phase.fract();
        if p < 0.25 { smooth(0.0, 0.25, p) } else { 1.0 - smooth(0.25, 1.0, p) }
    }

    pub fn step(&mut self, dt: f32, cols: f32, rows: f32) {
        if dt <= 0.0 {
            return;
        }
        for j in &mut self.list {
            let before = j.phase.fract();
            j.phase += dt / j.period;
            // The push comes while the bell contracts.
            if j.phase.fract() < 0.25 && before < 0.25 {
                j.vy -= THRUST * 4.0 * dt;
            }
            j.vy += (SINK - j.vy) * (1.0 - (-DRAG * dt).exp());
            j.vy = j.vy.clamp(-MAX_V, MAX_V);
            j.y += j.vy * dt;
            j.sway += dt * 0.12;
            j.x = (j.home + j.sway.sin() * 8.0).clamp(j.r + 1.0, cols - j.r - 1.0);
            let reach = j.r * 4.0;
            if j.y < -reach {
                j.y = rows + j.r;
                j.vy = 0.0;
            }
            j.y = j.y.min(rows + reach);
        }
    }

    #[cfg(test)]
    fn positions(&self) -> Vec<(f32, f32)> {
        self.list.iter().map(|j| (j.x, j.y)).collect()
    }

    #[cfg(test)]
    fn speeds(&self) -> Vec<f32> {
        self.list.iter().map(|j| j.vy.abs()).collect()
    }

    pub fn draw(&self, grid: &mut Grid, t: f32, tones: &Tones) {
        backdrop(grid, t, tones, tones.tint(0x5C83FF), 0.6);
        for j in &self.list {
            let sq = Self::squeeze(j.phase);
            let w = j.r * (1.0 - 0.18 * sq);
            let h = j.r * (0.72 + 0.14 * sq);
            let colour = tones.tint(j.colour);
            let rim = tones.fade(tones.ink, 0.08);
            // The tentacles first, so the bell covers their roots.
            for (k, &(at, len, seed)) in j.tentacles.iter().enumerate() {
                let x0 = j.x + at * w;
                let mut prev = x0;
                for s in 1..len as i32 {
                    let d = s as f32;
                    let wave = (t * 1.1 + seed - d * 0.28).sin() * d * 0.09 + j.vy * d * 0.02;
                    let x = x0 + wave;
                    let glyph = if x - prev > 0.3 { Glyph::Slash } else if prev - x > 0.3 { Glyph::Backslash } else { Glyph::Bar };
                    let fade = 0.1 + 0.55 * d / len;
                    let c = if k % 2 == 0 { colour } else { tones.fade(colour, 0.2) };
                    grid.put(x.round() as i32, (j.y + d).round() as i32, tones.fade(c, fade), 0.9, glyph);
                    prev = x;
                }
            }
            let (x0, x1) = ((j.x - w - 1.0) as i32, (j.x + w + 1.0) as i32);
            let (y0, y1) = ((j.y - h - 1.0) as i32, j.y as i32);
            for y in y0..=y1 {
                for x in x0..=x1 {
                    let (dx, dy) = ((x as f32 - j.x) / w, (y as f32 - j.y) / h);
                    let d = dx * dx + dy * dy;
                    if d > 1.0 || dy > 0.05 {
                        continue;
                    }
                    let edge = d > 0.72 || dy > -0.12;
                    if edge {
                        grid.put(x, y, rim, 0.8, Glyph::Dot);
                    } else {
                        // The fill: denser toward the crown.
                        let k = 0.35 + 0.4 * (1.0 - d);
                        grid.put(x, y, tones.fade(colour, 0.25 * d), k, Glyph::Dot);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bells_move_smoothly_and_stay_in_their_lane() {
        let (cols, rows) = (320.0, 180.0);
        let mut j = Jellies::new(cols, rows);
        let dt = 1.0 / 15.0;
        let mut last = j.positions();
        for _ in 0..(15 * 600) {
            j.step(dt, cols, rows);
            for (k, ((x, y), (lx, ly))) in j.positions().into_iter().zip(&last).enumerate() {
                let r = j.list[k].r;
                assert!(x >= r && x <= cols - r, "x {x}");
                assert!(y >= -r * 4.0 - 1.0 && y <= rows + r * 4.0, "y {y}");
                // Sideways drift is slow; vertical moves are bounded except the wrap from the top.
                assert!((x - lx).abs() <= 8.0 * 0.12 * dt + 1e-3, "x jumped {}", (x - lx).abs());
                assert!((y - ly).abs() <= MAX_V * dt + 1e-3 || y > rows, "y jumped {}", (y - ly).abs());
            }
            assert!(j.speeds().iter().all(|v| *v <= MAX_V));
            last = j.positions();
        }
    }
}
