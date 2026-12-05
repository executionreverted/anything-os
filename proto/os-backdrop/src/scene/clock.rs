//! The clock: the local time, HH:MM in 24 hours as the shell's bar shows it, set large in the
//! shell's 5 × 7 dot-matrix digits (os-ui dotmatrix.rs), each digit dot itself a round dot of grid
//! dots, as the mark is drawn. When the minute turns, the digits that change come apart, each grid
//! dot flying off its own way and fading, and the new ones gather from the scatter.
//!
//! It reads wall time, not scene time: the engine passes it in, so tests can hold it.

use super::{hash, smooth, Glyph, Grid, Tones};

/// The turn of a minute: the old digits scatter over the first half, the new gather over the rest.
pub const TURN: f32 = 1.6;

/// The digits and the colon, body rows of os-ui dotmatrix.rs (bit 4 the left column).
const DIGITS: [[u8; 7]; 10] = [
    [0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110],
    [0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
    [0b01110, 0b10001, 0b00001, 0b00010, 0b00100, 0b01000, 0b11111],
    [0b11111, 0b00010, 0b00100, 0b00010, 0b00001, 0b10001, 0b01110],
    [0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010],
    [0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110],
    [0b00110, 0b01000, 0b10000, 0b11110, 0b10001, 0b10001, 0b01110],
    [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000],
    [0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110],
    [0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00010, 0b01100],
];
const COLON: [u8; 7] = [0b00000, 0b01100, 0b01100, 0b00000, 0b01100, 0b01100, 0b00000];
/// Font dots across "HH:MM": five glyphs of five, one dot between them.
const SPAN: f32 = 29.0;

extern "C" {
    /// libc: reads TZ and /etc/localtime for localtime_r.
    fn tzset();
}

/// Local hours and minutes at Unix second `secs`.
pub fn local(secs: i64) -> (u32, u32) {
    // SAFETY: tzset reads TZ and /etc/localtime; localtime_r writes only into `tm`.
    unsafe {
        tzset();
        let mut tm: libc::tm = std::mem::zeroed();
        let t = secs as libc::time_t;
        if libc::localtime_r(&t, &mut tm).is_null() {
            return (((secs / 3600) % 24) as u32, ((secs / 60) % 60) as u32);
        }
        (tm.tm_hour as u32, tm.tm_min as u32)
    }
}

/// The five glyphs of "HH:MM".
pub fn glyphs(h: u32, m: u32) -> [[u8; 7]; 5] {
    let d = |v: u32| DIGITS[(v % 10) as usize];
    [d(h / 10), d(h % 10), COLON, d(m / 10), d(m % 10)]
}

pub struct Clock;

impl Clock {
    /// Grid cells per font dot for a grid this size.
    pub fn scale(cols: u32, rows: u32) -> u32 {
        ((cols as f32 * 0.78 / SPAN).min(rows as f32 * 0.4 / 7.0).floor() as u32).max(2)
    }

    /// Draws the time at Unix time `wall` (seconds, with its fraction).
    pub fn draw(&self, grid: &mut Grid, wall: f64, tones: &Tones) {
        super::backdrop(grid, 0.0, tones, tones.dot, 0.0);
        let secs = wall.floor() as i64;
        let into = (wall - (secs - secs.rem_euclid(60)) as f64) as f32;
        let (h, m) = local(secs);
        let now = glyphs(h, m);
        let turning = into < TURN;
        let was = if turning { let (h, m) = local(secs - 60); glyphs(h, m) } else { now };
        let s = Self::scale(grid.cols, grid.rows) as i32;
        let (x0, y0) = ((grid.cols as i32 - SPAN as i32 * s) / 2, (grid.rows as i32 - 7 * s) / 2);
        let ink = tones.fade(tones.ink, 0.08);
        let r = s as f32 * 0.42;
        let scatter = grid.rows as f32 * 0.4;
        for (g, (glyph, old)) in now.iter().zip(&was).enumerate() {
            let gx = x0 + g as i32 * 6 * s;
            // A changing digit: the old one scatters, then the new one gathers.
            let (rows, k) = if glyph == old || !turning {
                (glyph, 0.0)
            } else if into < TURN * 0.5 {
                (old, smooth(0.0, TURN * 0.5, into))
            } else {
                (glyph, 1.0 - smooth(TURN * 0.5, TURN, into))
            };
            for (row, bits) in rows.iter().enumerate() {
                for col in 0..5 {
                    if bits >> (4 - col) & 1 == 0 {
                        continue;
                    }
                    let (cx, cy) = ((gx + col * s) as f32 + s as f32 * 0.5, (y0 + row as i32 * s) as f32 + s as f32 * 0.5);
                    let reach = r.ceil() as i32;
                    for dy in -reach..=reach {
                        for dx in -reach..=reach {
                            let d = ((dx * dx + dy * dy) as f32).sqrt();
                            if d > r + 0.3 {
                                continue;
                            }
                            let (px, py) = ((cx + dx as f32).floor() as i32, (cy + dy as f32).floor() as i32);
                            let rim = d > r - 0.7;
                            let size = if rim { 0.5 } else { 0.68 };
                            if k <= 0.0 {
                                grid.put(px, py, ink, size, Glyph::Dot);
                            } else {
                                // Each grid dot its own way, the far ones fading out.
                                let seed = (g as i32 * 7 + col) * 31 + row as i32;
                                let a = hash(seed, dx * 13 + dy, 3) * std::f32::consts::TAU;
                                let dist = scatter * k * (0.35 + 0.65 * hash(seed, dx + dy * 17, 4));
                                let (qx, qy) = (px as f32 + a.cos() * dist, py as f32 + a.sin() * dist);
                                grid.put(qx.round() as i32, qy.round() as i32, tones.fade(ink, k * 0.85), size * (1.0 - 0.4 * k), Glyph::Dot);
                            }
                        }
                    }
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
    fn the_digits_are_the_shells() {
        assert_eq!(glyphs(9, 41)[0], DIGITS[0]);
        assert_eq!(glyphs(9, 41)[2], COLON);
        assert_eq!(glyphs(23, 5)[4], DIGITS[5]);
        assert!(DIGITS.iter().all(|d| d.iter().all(|r| *r < 32)));
    }

    #[test]
    fn the_time_fits_and_holds_between_turns() {
        let tones = Tones::of(Theme::Paper);
        for (w, h) in [(1920, 1080), (960, 540), (1080, 1920), (640, 360)] {
            let g = Grid::new(w, h, 6);
            let s = Clock::scale(g.cols, g.rows);
            assert!(s * SPAN as u32 <= g.cols && s * 7 <= g.rows, "{w}x{h}");
        }
        // Mid-minute two draws a second apart are the same: nothing moves until the minute turns.
        let wall = 1_800_000_030.0;
        let (mut a, mut b) = (Grid::new(960, 540, 6), Grid::new(960, 540, 6));
        Clock.draw(&mut a, wall, &tones);
        Clock.draw(&mut b, wall + 1.0, &tones);
        assert_eq!(a, b);
        // As the minute turns the changing digits scatter, then the new time stands.
        let turn = 1_800_000_000.0 - (1_800_000_000i64.rem_euclid(60)) as f64 + 60.0;
        let mut c = Grid::new(960, 540, 6);
        Clock.draw(&mut c, turn + TURN as f64 * 0.4, &tones);
        assert_ne!(c, a);
        let (mut d, mut e) = (Grid::new(960, 540, 6), Grid::new(960, 540, 6));
        Clock.draw(&mut d, turn + TURN as f64 + 0.1, &tones);
        Clock.draw(&mut e, turn + 30.0, &tones);
        assert_eq!(d, e);
        assert!(d.cells.iter().all(|c| c[3] & 63 > 0));
    }
}
