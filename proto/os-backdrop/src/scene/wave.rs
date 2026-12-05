//! The wave surface: rows of dots receding in perspective, each a ridge line lifted by a slow swell
//! that is tallest down the middle (the Unknown Pleasures plot, seen from a little above). Drawn
//! front to back, each line hides what lies behind it, as a solid surface would.

use super::{backdrop, noise, Glyph, Grid, Tones};

/// Depth range: the front line at 1, the back one at `FAR`.
const FAR: f32 = 3.2;

pub struct Wave;

impl Wave {
    /// The number of lines for a grid this tall.
    pub fn lines(rows: u32) -> usize {
        ((rows as f32 / 3.6) as usize).clamp(14, 64)
    }

    /// Line `i` (0 front) of `n`: its depth, base row, centre column and half-width (cells).
    pub fn line(i: usize, n: usize, cols: f32, rows: f32) -> (f32, f32, f32, f32) {
        let z = 1.0 + (FAR - 1.0) * i as f32 / (n - 1).max(1) as f32;
        let k = (1.0 / z - 1.0 / FAR) / (1.0 - 1.0 / FAR);
        let base = rows * (0.24 + 0.66 * k);
        (z, base, cols * 0.5, cols * 0.4 / z.sqrt())
    }

    /// The swell (cells, up) at `u` across the line (-1..1), on line `i` at depth `z`, time `t`.
    pub fn lift(u: f32, i: usize, z: f32, t: f32, rows: f32) -> f32 {
        let envelope = (-(u / 0.34).powi(2)).exp();
        let ripple = noise(u * 3.2 + 11.0, i as f32 * 0.43 + t * 0.12) * 0.75 + noise(u * 7.9 - t * 0.07, i as f32 * 0.9 + 4.0) * 0.25;
        let swell = 0.5 + 0.5 * (u * 4.0 + t * 0.35 + i as f32 * 0.31).sin();
        rows * 0.13 / z * (0.08 + envelope * (0.35 + 0.65 * ripple) * (0.55 + 0.45 * swell))
    }

    pub fn draw(&self, grid: &mut Grid, t: f32, tones: &Tones) {
        backdrop(grid, t, tones, tones.dot, 0.0);
        let (cols, rows) = (grid.cols as f32, grid.rows as f32);
        let n = Self::lines(grid.rows);
        // The highest row drawn so far in each column: a point below it is behind the surface.
        let mut horizon = vec![f32::MAX; grid.cols as usize];
        for i in 0..n {
            let (z, base, cx, half) = Self::line(i, n, cols, rows);
            let near = 1.0 - i as f32 / (n - 1).max(1) as f32;
            let c = tones.fade(tones.ink, 0.12 + 0.6 * (1.0 - near));
            let size = 0.42 + 0.22 * near;
            let (x0, x1) = ((cx - half).max(0.0) as i32, (cx + half).min(cols - 1.0) as i32);
            let mut prev: Option<i32> = None;
            for x in x0..=x1 {
                let u = (x as f32 - cx) / half;
                let y = (base - Self::lift(u, i, z, t, rows)).round();
                let top = horizon[x as usize];
                if y < top {
                    // Joined to the last column, so steep flanks stay unbroken; only what shows.
                    let from = prev.map_or(y as i32, |p| p.clamp(y as i32, top.min(rows) as i32 - 1));
                    for r in (y as i32).min(from)..=(y as i32).max(from) {
                        if (r as f32) < top {
                            grid.put(x, r, c, size, Glyph::Dot);
                        }
                    }
                    horizon[x as usize] = y;
                }
                prev = Some(y as i32);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::heartbeat::Palette as Theme;

    #[test]
    fn lines_recede_and_stay_on_screen() {
        let (cols, rows) = (320.0, 180.0);
        let n = Wave::lines(180);
        let mut last = f32::MAX;
        for i in 0..n {
            let (z, base, _, half) = Wave::line(i, n, cols, rows);
            assert!(base < last, "farther lines sit higher");
            last = base;
            assert!(half <= cols * 0.4 + 1e-3);
            for k in 0..=40 {
                let u = k as f32 / 20.0 - 1.0;
                for t in [0.0, 30.0, 900.0] {
                    let top = base - Wave::lift(u, i, z, t, rows);
                    assert!(top > 0.0 && top < rows, "line {i} at {u}: {top}");
                }
            }
        }
    }

    #[test]
    fn the_surface_moves_slowly_and_draws_the_same_at_the_same_time() {
        let rows = 180.0;
        for i in [0usize, 10, 40] {
            for k in 0..20 {
                let u = k as f32 / 10.0 - 1.0;
                let d = (Wave::lift(u, i, 1.0, 5.0, rows) - Wave::lift(u, i, 1.0, 5.0 + 1.0 / 12.0, rows)).abs();
                assert!(d < 0.6, "{d} cells a frame");
            }
        }
        let tones = Tones::of(Theme::Graphite);
        let (mut a, mut b) = (Grid::new(960, 540, 6), Grid::new(960, 540, 6));
        Wave.draw(&mut a, 4.0, &tones);
        Wave.draw(&mut b, 4.0, &tones);
        assert_eq!(a, b);
    }
}
