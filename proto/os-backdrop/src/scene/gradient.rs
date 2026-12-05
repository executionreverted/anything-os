//! The dithered gradient: a slow multi-stop OKLab field, folded by drifting noise (each point moves
//! along the noise's flow, so the shapes travel and melt instead of blinking), printed with the
//! Bayer 4 × 4 in squares, one palette ink per cell ("Ocean Dither": 5 stops, Bayer 4 × 4).

use super::{noise, pack, Glyph, Grid};
use os_fx::color::{bayer4, srgb, Palette};

pub struct Gradient {
    inks: Vec<[f32; 3]>,
    /// The highest tone printed (amp 1), so the deepest inks stay rare.
    top: f32,
}

impl Gradient {
    pub fn new(p: Palette, top: f32) -> Self {
        Self { inks: p.stops.iter().map(|s| srgb(*s)).collect(), top }
    }

    /// The tone (0..1) at cell (x, y), scene time `t`: two warped noise layers over a diagonal ramp.
    pub fn tone(x: f32, y: f32, cols: f32, rows: f32, t: f32) -> f32 {
        let s = 1.0 / cols.max(rows);
        let (u, v) = (x * s, y * s);
        // The flow: the sample point is moved by a slower noise field, both drifting.
        let wx = noise(u * 2.2 + t * 0.011, v * 2.2 + 3.1) - 0.5;
        let wy = noise(u * 2.2 + 7.7, v * 2.2 - t * 0.009) - 0.5;
        let (pu, pv) = (u + wx * 0.55, v + wy * 0.55);
        let n = 0.65 * noise(pu * 3.0 - t * 0.017, pv * 3.0 + t * 0.006) + 0.35 * noise(pu * 6.1 + 11.0, pv * 6.1 - t * 0.012);
        let ramp = 0.55 * (u * 0.6 + v * 0.8);
        (n * 0.9 + ramp - 0.25).clamp(0.0, 1.0)
    }

    pub fn draw(&self, grid: &mut Grid, t: f32, amp: f32) {
        let n = self.inks.len();
        let top = (self.top * (0.8 + 0.4 * (amp - 0.5))).clamp(0.2, 0.85);
        let (cols, rows) = (grid.cols as f32, grid.rows as f32);
        for y in 0..grid.rows {
            for x in 0..grid.cols {
                let v = Self::tone(x as f32, y as f32, cols, rows, t) * top;
                let th = bayer4(x as i64, y as i64);
                let i = dithered(n, v, th);
                // Paper cells keep a small dot of their own tone (it reads as the desk).
                let size = if i == 0 { 0.3 } else { 0.84 };
                grid.set(x, y, pack(self.inks[i], size, Glyph::Dot));
            }
        }
    }
}

/// As `Palette::dithered`, for `n` stops.
fn dithered(n: usize, v: f32, th: f32) -> usize {
    let x = v.clamp(0.0, 1.0) * (n - 1) as f32;
    let i = (x.floor() as usize).min(n - 2);
    if x - i as f32 > th { i + 1 } else { i }
}

#[cfg(test)]
mod tests {
    use super::*;
    use os_fx::color::named;

    #[test]
    fn a_still_field_prints_the_same_cells() {
        // No shimmer: the thresholds are fixed per cell, so the same time gives the same print and
        // a tiny time step changes only a few cells (the flow, never a reshuffle).
        let g = Gradient::new(Palette::from_hex(&named::OCEAN), 0.55);
        let (mut a, mut b) = (Grid::new(480, 270, 6), Grid::new(480, 270, 6));
        g.draw(&mut a, 12.0, 1.0);
        g.draw(&mut b, 12.0, 1.0);
        assert_eq!(a, b);
        g.draw(&mut b, 12.0 + 1.0 / 10.0, 1.0);
        let changed = a.cells.iter().zip(&b.cells).filter(|(p, q)| p != q).count();
        assert!(changed * 50 < a.cells.len(), "{changed} of {} cells changed in one frame", a.cells.len());
    }

    #[test]
    fn the_print_uses_only_palette_inks() {
        let p = Palette::from_hex(&named::SUNSET);
        let inks: Vec<[u8; 3]> = p.rgb8();
        let g = Gradient::new(p, 0.9);
        let mut grid = Grid::new(300, 200, 6);
        g.draw(&mut grid, 3.0, 1.0);
        assert!(grid.cells.iter().all(|c| inks.iter().any(|i| (0..3).all(|k| (i[k] as i32 - c[k] as i32).abs() <= 1))));
        // More than one ink shows.
        let mut seen = grid.cells.iter().map(|c| [c[0], c[1], c[2]]).collect::<Vec<_>>();
        seen.sort();
        seen.dedup();
        assert!(seen.len() >= 3, "{seen:?}");
    }
}
