//! The blob: four metaballs on slow Lissajous paths melt into one shape, printed as a halftone (dots
//! grow toward its heart), its rim lit, a sparse ordered-dither glow just outside it.

use super::{backdrop, smooth, Glyph, Grid, Tones};
use os_fx::color::bayer4;

pub struct Blob {
    balls: [(f32, f32, f32, f32, f32); 4],
}

impl Blob {
    pub fn new(_cols: f32, _rows: f32) -> Self {
        // (x amplitude, y amplitude, x rate, y rate, phase), as fractions of the short side.
        Self { balls: [(0.22, 0.12, 0.071, 0.053, 0.0), (0.18, 0.16, 0.047, 0.067, 1.7), (0.12, 0.20, 0.059, 0.041, 3.1), (0.25, 0.10, 0.037, 0.079, 4.4)] }
    }

    /// The balls' centres and radii (cells) at scene time `t`.
    pub fn centres(&self, t: f32, cols: f32, rows: f32) -> Vec<(f32, f32, f32)> {
        let s = cols.min(rows);
        self.balls
            .iter()
            .enumerate()
            .map(|(i, &(ax, ay, fx, fy, ph))| {
                let x = cols * 0.5 + (t * fx + ph).sin() * ax * s * 1.6;
                let y = rows * 0.5 + (t * fy + ph * 1.3).cos() * ay * s;
                (x, y, s * (0.13 + 0.03 * i as f32))
            })
            .collect()
    }

    /// `lean`: stop-motion (scene/mod.rs): the colour holds its turn and the halftone grows in
    /// three steps, so a frame changes the shape's edge and bands, not every cell in it.
    pub fn draw(&self, grid: &mut Grid, t: f32, tones: &Tones, lean: bool) {
        backdrop(grid, t, tones, tones.dot, 0.0);
        let (cols, rows) = (grid.cols as f32, grid.rows as f32);
        let balls = self.centres(t, cols, rows);
        let (a, b) = (tones.tint(0x5C83FF), tones.tint(0xE07C8B));
        let pad = balls.iter().map(|b| b.2).fold(0.0, f32::max) * 1.6;
        let x0 = balls.iter().map(|b| b.0).fold(f32::MAX, f32::min) - pad;
        let x1 = balls.iter().map(|b| b.0).fold(f32::MIN, f32::max) + pad;
        let y0 = balls.iter().map(|b| b.1).fold(f32::MAX, f32::min) - pad;
        let y1 = balls.iter().map(|b| b.1).fold(f32::MIN, f32::max) + pad;
        for y in (y0.max(0.0) as u32)..(y1.min(rows - 1.0).max(0.0) as u32 + 1) {
            for x in (x0.max(0.0) as u32)..(x1.min(cols - 1.0).max(0.0) as u32 + 1) {
                let (fx, fy) = (x as f32, y as f32);
                let f: f32 = balls.iter().map(|&(bx, by, r)| r * r / ((fx - bx).powi(2) + (fy - by).powi(2) + 1.0)).sum();
                if f >= 1.0 {
                    // Colour runs across the shape, slowly turning.
                    let turn = if lean { 0.0 } else { t * 0.05 };
                    let k = (0.5 + 0.5 * ((fx - cols * 0.5) * 0.02 + (fy - rows * 0.5) * 0.015 + turn).sin()).clamp(0.0, 1.0);
                    let c = [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * k);
                    let rim = f < 1.07;
                    let grow = smooth(1.2, 3.0, f);
                    let grow = if lean { (grow * 3.0).round() / 3.0 } else { grow };
                    let size = if rim { 0.8 } else { 0.45 + 0.4 * grow };
                    grid.put(x as i32, y as i32, if rim { tones.fade(tones.ink, 0.35) } else { c }, size, Glyph::Dot);
                } else if f > 0.55 && bayer4(x as i64, y as i64) < smooth(0.55, 1.0, f) * 0.5 {
                    grid.put(x as i32, y as i32, tones.fade(a, 0.45), 0.42, Glyph::Dot);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_blob_stays_on_screen_and_moves_slowly() {
        let (cols, rows) = (320.0, 180.0);
        let b = Blob::new(cols, rows);
        let mut last = b.centres(0.0, cols, rows);
        for i in 1..3000 {
            let t = i as f32 / 15.0;
            let now = b.centres(t, cols, rows);
            for ((x, y, r), (lx, ly, _)) in now.iter().zip(&last) {
                assert!(*x > *r * 0.5 && *x < cols - r * 0.5 && *y > 0.0 && *y < rows, "{x} {y}");
                assert!((x - lx).hypot(y - ly) < 1.0, "moved {} cells in a frame", (x - lx).hypot(y - ly));
            }
            last = now;
        }
    }
}
