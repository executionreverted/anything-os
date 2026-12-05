//! Two marks in the dot grid. `Logo`: the dotOS mark (one solid round dot) as a halftone sphere, a
//! slow light travelling round it and one small agent-coloured dot in orbit. `Penguin`: a dot-matrix
//! Tux, breathing (a one-cell bob) and blinking now and then.

use super::{backdrop, smooth, Glyph, Grid, Tones};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Logo,
    Penguin,
}

pub struct Mark {
    kind: Kind,
}

/// Tux, 20 × 24: k black, w white, o orange, e eye (white with a pupil), p pupil.
const TUX: [&str; 24] = [
    "......kkkkkkk.......",
    ".....kkkkkkkkk......",
    "....kkkkkkkkkkk.....",
    "....kkwwkkkwwkk.....",
    "....kwepwkwpewk.....",
    "....kkwwkkkwwkk.....",
    "....kkkooooookk.....",
    "....kkooooooook.....",
    "...kkkkooooookkk....",
    "...kkwwwkkkwwwkk....",
    "..kkwwwwwwwwwwwkk...",
    "..kkwwwwwwwwwwwkk...",
    ".kkwwwwwwwwwwwwwkk..",
    ".kkwwwwwwwwwwwwwkk..",
    "kkkwwwwwwwwwwwwwkkk.",
    "kkkwwwwwwwwwwwwwkkk.",
    "kkkwwwwwwwwwwwwwkkk.",
    ".kkwwwwwwwwwwwwwkk..",
    ".kkkwwwwwwwwwwwkkk..",
    "..okkwwwwwwwwwkko...",
    ".oooookkkkkkkooooo..",
    "oooooooo...oooooooo.",
    ".oooooo.....oooooo..",
    "....................",
];

impl Mark {
    pub fn new(kind: Kind) -> Self {
        Self { kind }
    }

    pub fn draw(&self, grid: &mut Grid, t: f32, tones: &Tones) {
        backdrop(grid, t, tones, tones.dot, 0.0);
        match self.kind {
            Kind::Logo => logo(grid, t, tones),
            Kind::Penguin => penguin(grid, t, tones),
        }
    }
}

fn logo(grid: &mut Grid, t: f32, tones: &Tones) {
    let (cols, rows) = (grid.cols as f32, grid.rows as f32);
    let (cx, cy) = (cols * 0.5, rows * 0.5);
    let r = rows * 0.2 * (1.0 + 0.015 * (t * 0.6).sin());
    // The light circles the sphere slowly, a little above it.
    let (lx, ly, lz) = ((t * 0.15).cos() * 0.6, -0.45, 0.66);
    let ink = tones.fade(tones.ink, 0.12);
    for y in (cy - r - 1.0) as i32..=(cy + r + 1.0) as i32 {
        for x in (cx - r - 1.0) as i32..=(cx + r + 1.0) as i32 {
            let (nx, ny) = ((x as f32 - cx) / r, (y as f32 - cy) / r);
            let d = nx * nx + ny * ny;
            if d > 1.0 {
                continue;
            }
            let nz = (1.0 - d).sqrt();
            let lit = (nx * lx + ny * ly + nz * lz).max(0.0);
            grid.put(x, y, tones.fade(ink, 0.35 * (1.0 - lit)), 0.35 + 0.6 * lit, Glyph::Dot);
        }
    }
    // The orbit: a tilted ellipse; the moon hides behind the mark on the far side.
    let a = t * 0.35;
    let (ox, oy, front) = (cx + a.cos() * r * 1.8, cy + a.sin() * r * 0.45, a.sin() > 0.0);
    let inside = ((ox - cx) / r).powi(2) + ((oy - cy) / r).powi(2) < 1.0;
    if front || !inside {
        for dy in -1..=1 {
            for dx in -1..=1 {
                let edge = dx != 0 && dy != 0;
                grid.put(ox.round() as i32 + dx, oy.round() as i32 + dy, tones.agent, if edge { 0.55 } else { 0.95 }, Glyph::Dot);
            }
        }
    }
}

fn penguin(grid: &mut Grid, t: f32, tones: &Tones) {
    let (cols, rows) = (grid.cols as f32, grid.rows as f32);
    let s = ((rows * 0.45 / TUX.len() as f32).floor() as i32).max(1);
    let (w, h) = (TUX[0].len() as i32 * s, TUX.len() as i32 * s);
    let bob = ((t * 0.9).sin() * 0.5 + 0.5).round() as i32;
    let (x0, y0) = (((cols as i32) - w) / 2, ((rows as i32) - h) / 2 - bob);
    // A blink: eyes shut for 0.15 s every ~4.5 s.
    let blink = (t % 4.5) < 0.15;
    // On the dark desks Tux's black is a raised grey, so his outline still reads.
    let black = if tones.paper { tones.fade(tones.ink, 0.1) } else { [0, 1, 2].map(|i| tones.dot[i] + (tones.ink[i] - tones.dot[i]) * 0.22) };
    let white = if tones.paper { tones.fade(tones.ink, 0.72) } else { tones.fade(tones.ink, 0.1) };
    let orange = tones.tint(0xF5A524);
    for (row, line) in TUX.iter().enumerate() {
        for (col, ch) in line.chars().enumerate() {
            let (c, size) = match ch {
                'k' => (black, 0.85),
                'w' => (white, 0.8),
                'o' => (orange, 0.85),
                'e' => (if blink { black } else { white }, 0.8),
                'p' => (if blink { black } else { tones.desk }, 0.9),
                _ => continue,
            };
            for dy in 0..s {
                for dx in 0..s {
                    // Bigger blocks are shaded a touch at their lower right, like the halftone sphere.
                    let k = if s > 1 { smooth(0.0, 2.0 * s as f32, (dx + dy) as f32) * 0.1 } else { 0.0 };
                    grid.put(x0 + col as i32 * s + dx, y0 + row as i32 * s + dy, tones.fade(c, k), size, Glyph::Dot);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tux_rows_are_even() {
        assert!(TUX.iter().all(|r| r.len() == TUX[0].len()));
    }
}
