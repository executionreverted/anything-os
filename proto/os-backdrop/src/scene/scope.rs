//! The oscilloscope: a dot trace across a faint graticule. While sound plays (audio.rs taps the
//! default output's monitor) the trace is the waveform, held still by a rising-edge trigger and
//! scaled to the level. Idle it is a calm, nearly flat line breathing with a little noise, and now
//! and then it gives way to a Lissajous figure that turns slowly and folds back into the line.

use super::{backdrop, mix, noise, pack, smooth, Glyph, Grid, Tones};
use std::f32::consts::TAU;

/// Graticule divisions (cells).
const DIV: i32 = 12;
/// The idle cycle (s) and the part of it a Lissajous figure shows.
const LISSAJOUS_CYCLE: f32 = 40.0;
const LISSAJOUS_SHOW: (f32, f32) = (0.55, 0.8);
const RATIOS: [(f32, f32); 5] = [(1.0, 2.0), (2.0, 3.0), (3.0, 4.0), (3.0, 2.0), (1.0, 3.0)];

/// What the tap heard last: the level (RMS, 0..1) and one window of the waveform (-1..1), from a
/// rising zero crossing.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sound {
    pub level: f32,
    pub wave: Vec<f32>,
}

pub struct Scope;

impl Scope {
    /// The trace's row at each column: the sound when there is some, else the idle line.
    pub fn trace(cols: u32, rows: u32, t: f32, sound: Option<&Sound>) -> Vec<f32> {
        let mid = rows as f32 * 0.5;
        match sound.filter(|s| s.wave.len() > 1) {
            Some(s) => {
                let peak = s.wave.iter().fold(0.0f32, |m, v| m.max(v.abs())).max(0.15);
                let gain = rows as f32 * 0.32 / peak;
                let n = s.wave.len() as f32 - 1.0;
                (0..cols)
                    .map(|x| {
                        let p = x as f32 / (cols.max(2) - 1) as f32 * n;
                        let i = p.floor() as usize;
                        let v = s.wave[i] + (s.wave[(i + 1).min(s.wave.len() - 1)] - s.wave[i]) * (p - i as f32);
                        (mid - v * gain).clamp(0.0, rows as f32 - 1.0)
                    })
                    .collect()
            }
            None => (0..cols)
                .map(|x| {
                    let n = noise(x as f32 * 0.06 + t * 0.5, 3.7) - 0.5 + 0.4 * (noise(x as f32 * 0.21 - t * 0.9, 9.1) - 0.5);
                    mid + n * 2.4
                })
                .collect(),
        }
    }

    /// How much of the idle Lissajous figure shows at time `t` (0..1).
    pub fn lissajous(t: f32) -> f32 {
        let c = (t / LISSAJOUS_CYCLE).fract();
        smooth(LISSAJOUS_SHOW.0, LISSAJOUS_SHOW.0 + 0.05, c) * (1.0 - smooth(LISSAJOUS_SHOW.1 - 0.05, LISSAJOUS_SHOW.1, c))
    }

    pub fn draw(&self, grid: &mut Grid, t: f32, tones: &Tones, sound: Option<&Sound>) {
        backdrop(grid, t, tones, tones.dot, 0.0);
        let (cols, rows) = (grid.cols, grid.rows);
        let (cx, cy) = (cols as i32 / 2, rows as i32 / 2);
        // The graticule: a dot a little stronger on every division, the axes' ticks between.
        let line = pack(mix(tones.dot, tones.ink, 0.22), 0.36, Glyph::Dot);
        let tick = pack(mix(tones.dot, tones.ink, 0.16), 0.33, Glyph::Dot);
        for y in 0..rows as i32 {
            for x in 0..cols as i32 {
                let (gx, gy) = ((x - cx).rem_euclid(DIV) == 0, (y - cy).rem_euclid(DIV) == 0);
                if gx && gy {
                    grid.set(x as u32, y as u32, line);
                } else if (x == cx && (y - cy).rem_euclid(3) == 0) || (y == cy && (x - cx).rem_euclid(3) == 0) {
                    grid.set(x as u32, y as u32, tick);
                }
            }
        }
        let live = sound.is_some_and(|s| s.wave.len() > 1);
        let fig = if live { 0.0 } else { Self::lissajous(t) };
        // The trace: each column joined to the last, so it never breaks; a soft glow either side.
        let ys = Self::trace(cols, rows, t, sound);
        let ink = tones.fade(tones.ink, 0.06 + 0.9 * fig);
        let glow = tones.fade(tones.ink, 0.62 + 0.35 * fig);
        let mut prev = ys[0].round() as i32;
        for (x, &y) in ys.iter().enumerate() {
            let y = y.round() as i32;
            let (lo, hi) = (prev.min(y), prev.max(y));
            for r in lo..=hi {
                grid.put(x as i32, r - 1, glow, 0.4, Glyph::Dot);
                grid.put(x as i32, r + 1, glow, 0.4, Glyph::Dot);
            }
            for r in lo..=hi {
                grid.put(x as i32, r, ink, 0.62, Glyph::Dot);
            }
            prev = y;
        }
        if fig > 0.0 {
            let k = (t / LISSAJOUS_CYCLE).floor() as usize;
            let (a, b) = RATIOS[k % RATIOS.len()];
            let (rx, ry) = (rows as f32 * 0.34, rows as f32 * 0.34);
            let c = tones.fade(tones.ink, 1.0 - 0.94 * fig);
            let delta = t * 0.25;
            let n = 1400;
            for i in 0..n {
                let u = i as f32 / n as f32 * TAU;
                let x = cx as f32 + rx * fig * (a * u + delta).sin();
                let y = cy as f32 + ry * (b * u).sin() * fig;
                grid.put(x.round() as i32, y.round() as i32, c, 0.58, Glyph::Dot);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::heartbeat::Palette as Theme;

    #[test]
    fn the_idle_line_is_calm_and_the_trace_stays_on_screen() {
        let (cols, rows) = (160, 90);
        for i in 0..300 {
            let t = i as f32 / 20.0;
            let ys = Scope::trace(cols, rows, t, None);
            assert!(ys.iter().all(|y| (y - 45.0).abs() < 2.5), "idle is nearly flat");
        }
        // Loud sound is scaled to fit, quiet sound is not blown up past a third of the height.
        for (amp, max) in [(1.0, 0.33), (0.05, 0.12)] {
            let wave: Vec<f32> = (0..256).map(|i| amp * (i as f32 * 0.2).sin()).collect();
            let s = Sound { level: amp * 0.7, wave };
            let ys = Scope::trace(cols, rows, 0.0, Some(&s));
            assert!(ys.iter().all(|y| (0.0..rows as f32).contains(y)));
            let span = ys.iter().map(|y| (y - 45.0).abs()).fold(0.0, f32::max) / rows as f32;
            assert!(span <= max + 0.01, "{amp}: {span}");
        }
    }

    #[test]
    fn a_lissajous_figure_comes_now_and_then() {
        let shown = (0..4000).filter(|i| Scope::lissajous(*i as f32 / 10.0) > 0.5).count();
        assert!(shown > 400 && shown < 1600, "{shown} of 4000");
        assert_eq!(Scope::lissajous(0.0), 0.0, "the line first");
        let tones = Tones::of(Theme::Graphite);
        let (mut a, mut b) = (Grid::new(960, 540, 6), Grid::new(960, 540, 6));
        Scope.draw(&mut a, 25.0, &tones, None);
        Scope.draw(&mut b, 25.0, &tones, None);
        assert_eq!(a, b);
    }
}
