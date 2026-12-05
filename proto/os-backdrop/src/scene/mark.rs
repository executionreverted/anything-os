//! Two marks in the dot grid. `Logo`: the dotOS mark (one solid round dot) as the shell's
//! dot-matrix glyph of it, large, a slow light passing over it now and then. `Penguin`: a
//! dot-matrix Tux, breathing (a one-cell bob) and blinking now and then.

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

/// The dotOS mark, one solid round dot, as the shell draws it in its dot-matrix places (os-shell
/// bar/wstabs.rs `DISC`): seven rows of seven dots, the disc lit.
pub const DISC: [u8; 7] = [0b0011100, 0b0111110, 0b1111111, 0b1111111, 0b1111111, 0b0111110, 0b0011100];

/// The mark's dot at glyph row `r`, column `c` is lit.
pub fn lit(r: usize, c: usize) -> bool {
    DISC[r] & (1 << (6 - c)) != 0
}

/// The light's pass over the mark, every this many seconds.
const PASS: f32 = 12.0;

/// The mark, large: each of the glyph's 37 lit dots is itself a round dot of grid dots in the theme's
/// ink, its rim softened by smaller dots. A slow light passes over it diagonally every `PASS`
/// seconds: the dots it crosses swell a little and take the full ink, then settle. Nothing orbits.
fn logo(grid: &mut Grid, t: f32, tones: &Tones) {
    let (cols, rows) = (grid.cols as i32, grid.rows as i32);
    // Glyph dot spacing in cells: the mark stands about half the screen's height.
    let s = ((rows as f32 * 0.52 / 7.0).floor() as i32).max(3);
    let (x0, y0) = ((cols - 7 * s) / 2, (rows - 7 * s) / 2);
    let radius = 0.37 * s as f32;
    let rest = tones.fade(tones.ink, 0.16);
    // The light's front along the diagonal (0 top left, 1 bottom right), off the mark between passes.
    let front = (t / PASS).fract() * 2.2 - 0.6;
    for r in 0..7 {
        for c in 0..7 {
            if !lit(r, c) {
                continue;
            }
            let along = (r + c) as f32 / 12.0;
            let pass = smooth(0.0, 1.0, 1.0 - ((along - front) / 0.18).abs());
            let colour = [0, 1, 2].map(|i| rest[i] + (tones.ink[i] - rest[i]) * pass);
            let (cx, cy) = (x0 as f32 + (c as f32 + 0.5) * s as f32, y0 as f32 + (r as f32 + 0.5) * s as f32);
            let reach = radius.ceil() as i32 + 1;
            for y in cy as i32 - reach..=cy as i32 + reach {
                for x in cx as i32 - reach..=cx as i32 + reach {
                    let d = ((x as f32 + 0.5 - cx).powi(2) + (y as f32 + 0.5 - cy).powi(2)).sqrt();
                    let cover = 1.0 - smooth(radius - 0.5, radius + 0.5, d);
                    if cover <= 0.0 {
                        continue;
                    }
                    grid.put(x, y, colour, (0.34 + 0.56 * cover) * (1.0 + 0.08 * pass), Glyph::Dot);
                }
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

    #[test]
    fn the_logo_is_the_marks_glyph() {
        use crate::heartbeat::Palette as Theme;
        // Our mark: the shell's disc glyph, 37 lit dots, symmetric.
        assert_eq!(DISC, [0b0011100, 0b0111110, 0b1111111, 0b1111111, 0b1111111, 0b0111110, 0b0011100]);
        assert_eq!((0..49).filter(|i| lit(i / 7, i % 7)).count(), 37);
        // Drawn: inked cells only inside the mark's square, centred, and none at its empty corners.
        let tones = Tones::of(Theme::Paper);
        let mut g = Grid::new(960, 540, 6);
        Mark::new(Kind::Logo).draw(&mut g, 3.0, &tones);
        let ink = tones.fade(tones.ink, 0.16).map(|v| (v * 255.0).round() as u8);
        let inked: Vec<(u32, u32)> = (0..g.rows).flat_map(|y| (0..g.cols).map(move |x| (x, y))).filter(|&(x, y)| g.get(x, y)[0..3] == ink).collect();
        assert!(inked.len() > 37 * 8, "{} inked cells", inked.len());
        let (minx, maxx) = (inked.iter().map(|p| p.0).min().unwrap(), inked.iter().map(|p| p.0).max().unwrap());
        let (miny, maxy) = (inked.iter().map(|p| p.1).min().unwrap(), inked.iter().map(|p| p.1).max().unwrap());
        assert!(((minx + maxx) as i32 - g.cols as i32).abs() <= 2 && ((miny + maxy) as i32 - g.rows as i32).abs() <= 2, "centred");
        let s = (g.rows as f32 * 0.52 / 7.0).floor() as u32;
        let corner = ((g.cols - 7 * s) / 2 + s / 2, (g.rows - 7 * s) / 2 + s / 2);
        assert!(!inked.contains(&corner), "the glyph's empty corner stays empty");
        // The same time draws the same cells.
        let mut h = Grid::new(960, 540, 6);
        Mark::new(Kind::Logo).draw(&mut h, 3.0, &tones);
        assert_eq!(g, h);
    }
}
