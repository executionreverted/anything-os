//! Topography: contour lines in dots over a terrain of noise that drifts very slowly, like a map
//! sliding under a lens. Every fifth line is an index contour, a little stronger. The terrain is
//! evaluated on a lattice of every third cell and interpolated (it is smooth), so a frame is cheap.

use super::{backdrop, noise, Glyph, Grid, Tones};

/// Contour levels over the terrain's 0..1 and the index interval.
const LEVELS: f32 = 15.0;
const INDEX: i32 = 5;
/// Lattice step (cells), the terrain's scale (per cell) and its drift (noise units per second).
const S: u32 = 3;
const SCALE: f32 = 0.014;
pub const DRIFT: f32 = 0.004;

pub struct Topo {
    heights: Vec<f32>,
}

impl Topo {
    pub fn new() -> Self {
        Self { heights: Vec::new() }
    }

    /// The terrain's height (0..1) at cell (x, y), time `t`: three octaves, drifting apart.
    pub fn height(x: f32, y: f32, t: f32) -> f32 {
        let (u, v) = (x * SCALE, y * SCALE * 1.3);
        let d = t * DRIFT;
        let h = noise(u + d, v - d * 0.6) * 0.6 + noise(u * 2.1 - d * 1.4 + 5.3, v * 2.1 + 1.7) * 0.28 + noise(u * 4.3 + 2.2, v * 4.3 - d * 2.0 + 8.1) * 0.12;
        // Spread the middle out so the lines fill the screen rather than bunch at mid height.
        ((h - 0.5) * 1.6 + 0.5).clamp(0.0, 1.0)
    }

    pub fn draw(&mut self, grid: &mut Grid, t: f32, tones: &Tones) {
        backdrop(grid, t, tones, tones.dot, 0.0);
        let (cols, rows) = (grid.cols, grid.rows);
        let lw = cols / S + 2;
        let lattice: Vec<f32> = (0..rows / S + 2).flat_map(|j| (0..lw).map(move |i| ((i * S) as f32, (j * S) as f32))).map(|(x, y)| Self::height(x, y, t)).collect();
        self.heights.resize((cols * rows) as usize, 0.0);
        for y in 0..rows {
            let (j, fy) = ((y / S) as usize, (y % S) as f32 / S as f32);
            let (r0, r1) = (&lattice[j * lw as usize..], &lattice[(j + 1) * lw as usize..]);
            for x in 0..cols {
                let (i, fx) = ((x / S) as usize, (x % S) as f32 / S as f32);
                let top = r0[i] + (r0[i + 1] - r0[i]) * fx;
                self.heights[(y * cols + x) as usize] = top + (r1[i] + (r1[i + 1] - r1[i]) * fx - top) * fy;
            }
        }
        let level = |h: f32| (h * LEVELS).floor() as i32;
        let line = tones.fade(tones.ink, 0.55);
        let index = tones.fade(tones.ink, 0.28);
        for y in 0..rows {
            for x in 0..cols {
                let here = level(self.heights[(y * cols + x) as usize]);
                // A cell is on a contour when the level changes to its right or below: one cell thick.
                let right = (x + 1 < cols).then(|| level(self.heights[(y * cols + x + 1) as usize]));
                let below = (y + 1 < rows).then(|| level(self.heights[((y + 1) * cols + x) as usize]));
                let crossed = [right, below].into_iter().flatten().filter(|&l| l != here).map(|l| l.max(here)).max();
                if let Some(l) = crossed {
                    let (c, size) = if l % INDEX == 0 { (index, 0.62) } else { (line, 0.48) };
                    grid.put(x as i32, y as i32, c, size, Glyph::Dot);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::heartbeat::Palette as Theme;

    #[test]
    fn the_map_drifts_very_slowly() {
        // A second moves the terrain by well under a contour interval anywhere.
        for i in 0..200 {
            let (x, y) = ((i * 37 % 320) as f32, (i * 53 % 180) as f32);
            let (a, b) = (Topo::height(x, y, 100.0), Topo::height(x, y, 101.0));
            assert!((0.0..=1.0).contains(&a));
            assert!((a - b).abs() < 0.25 / LEVELS, "{}", (a - b).abs());
        }
    }

    #[test]
    fn contours_are_drawn_and_thin() {
        let tones = Tones::of(Theme::Paper);
        let mut g = Grid::new(960, 540, 6);
        let mut topo = Topo::new();
        topo.draw(&mut g, 3.0, &tones);
        let on = g.cells.iter().filter(|c| c[3] & 63 > 20).count();
        // Lines, not fills: a few percent to a quarter of the cells.
        assert!(on * 50 > g.cells.len() && on * 4 < g.cells.len(), "{on} of {}", g.cells.len());
        let mut h = Grid::new(960, 540, 6);
        topo.draw(&mut h, 3.0, &tones);
        assert_eq!(g, h);
    }
}
