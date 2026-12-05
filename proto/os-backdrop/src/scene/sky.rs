//! The night sky, in the tone's ink (light on the black ground, a printed star chart on the white
//! one). `Stars`: a deep field of fixed stars, the far ones small and faint, each twinkling softly at
//! its own rate (a slow sine, never a flicker), with a rare shooting star. `Constellations`: a sparse
//! field and a dozen figures whose faint dotted lines form, hold and fade one after another, the
//! whole sky drifting slowly sideways, the nearer figures faster (parallax). Units are cells and
//! seconds; stars sit on whole cells, so a held frame is the same in every draw.

use super::{backdrop, hash, smooth, Glyph, Grid, Rng, Tones};
use std::f32::consts::TAU;

/// Shooting stars: one may fall in each window of this many seconds (about every other one), and it
/// takes this long.
const SHOOT_WINDOW: f32 = 17.0;
const SHOOT_DUR: f32 = 1.2;
/// The constellations' cycle (s): their lines form over the first quarter, hold, fade, rest.
const CYCLE: f32 = 28.0;
/// Sideways drift of the nearest layer (cells per second).
pub const DRIFT: f32 = 0.12;

#[derive(Clone, Copy, Debug)]
struct Star {
    x: f32,
    y: f32,
    /// 0 near (large, bright) .. 1 far.
    depth: f32,
    rate: f32,
    phase: f32,
}

impl Star {
    fn random(rng: &mut Rng, cols: f32, rows: f32) -> Self {
        Star { x: rng.range(0.0, cols), y: rng.range(0.0, rows), depth: rng.next().powf(0.6), rate: rng.range(0.25, 1.1), phase: rng.range(0.0, TAU) }
    }

    /// 0..1: how lit it is at time `t` (a slow sine at its own rate).
    fn twinkle(&self, t: f32) -> f32 {
        0.5 + 0.5 * (t * self.rate + self.phase).sin()
    }
}

/// One star at cell (x, y): its size and ink by depth and twinkle; the nearest get four small points.
fn star(grid: &mut Grid, x: i32, y: i32, depth: f32, tw: f32, tones: &Tones) {
    let fade = (0.12 + 0.55 * depth + 0.3 * (1.0 - tw) * (0.4 + 0.6 * depth)).min(0.9);
    let size = (0.78 - 0.4 * depth) * (0.85 + 0.15 * tw);
    grid.put(x, y, tones.fade(tones.ink, fade), size, Glyph::Dot);
    if depth < 0.08 {
        let c = tones.fade(tones.ink, (fade + 0.45).min(0.9));
        for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
            grid.put(x + dx, y + dy, c, 0.34, Glyph::Dot);
        }
    }
}

/// The shooting star of the window `t` falls in, if one falls: a head and a fading trail.
fn shooting(grid: &mut Grid, t: f32, tones: &Tones) {
    let n = (t / SHOOT_WINDOW).floor();
    let w = n as i32;
    if hash(w, 1, 5) > 0.5 {
        return;
    }
    let p = (t - n * SHOOT_WINDOW - hash(w, 2, 5) * (SHOOT_WINDOW - SHOOT_DUR)) / SHOOT_DUR;
    if !(0.0..1.0).contains(&p) {
        return;
    }
    let (cols, rows) = (grid.cols as f32, grid.rows as f32);
    let (x0, y0) = (cols * (0.15 + 0.7 * hash(w, 3, 5)), rows * (0.05 + 0.4 * hash(w, 4, 5)));
    let angle = (0.35 + 0.35 * hash(w, 6, 5)) * if hash(w, 7, 5) < 0.5 { 1.0 } else { -1.0 };
    let (dx, dy) = (angle.sin(), angle.cos().abs() * 0.6);
    let len = dx.hypot(dy);
    let (dx, dy) = (dx / len, dy / len);
    let reach = cols * 0.3;
    let amp = smooth(0.0, 0.1, p) * (1.0 - smooth(0.7, 1.0, p));
    let (hx, hy) = (x0 + dx * reach * p, y0 + dy * reach * p);
    const TRAIL: i32 = 16;
    for i in (0..TRAIL).rev() {
        let k = 1.0 - i as f32 / TRAIL as f32;
        let (x, y) = (hx - dx * i as f32, hy - dy * i as f32);
        grid.put(x.round() as i32, y.round() as i32, tones.fade(tones.ink, 1.0 - amp * k * 0.95), 0.31 + 0.45 * k * amp, Glyph::Dot);
    }
}

pub struct Stars {
    stars: Vec<Star>,
}

impl Stars {
    pub fn new(cols: f32, rows: f32) -> Self {
        let mut rng = Rng::new(0x57a2_5eed);
        let n = ((cols * rows / 40.0) as usize).clamp(40, 3200);
        Self { stars: (0..n).map(|_| Star::random(&mut rng, cols, rows)).collect() }
    }

    pub fn draw(&self, grid: &mut Grid, t: f32, tones: &Tones) {
        backdrop(grid, t, tones, tones.dot, 0.0);
        for s in &self.stars {
            star(grid, s.x as i32, s.y as i32, s.depth, s.twinkle(t), tones);
        }
        shooting(grid, t, tones);
    }
}

struct Figure {
    stars: Vec<(f32, f32)>,
    edges: Vec<(usize, usize)>,
    /// Offset in the cycle (0..1) and the layer's depth (parallax).
    phase: f32,
    depth: f32,
    /// Half its extent, for the wrap.
    reach: f32,
}

pub struct Constellations {
    field: Vec<Star>,
    figures: Vec<Figure>,
}

/// How far a layer of depth `depth` has drifted at time `t` (cells).
pub fn drift(depth: f32, t: f32) -> f32 {
    t * DRIFT * (1.0 - 0.6 * depth)
}

/// `x` drifted by `d` and wrapped onto `-pad..cols + pad`.
fn wrap(x: f32, d: f32, cols: f32, pad: f32) -> f32 {
    (x - d + pad).rem_euclid(cols + 2.0 * pad) - pad
}

impl Constellations {
    pub fn new(cols: f32, rows: f32) -> Self {
        let mut rng = Rng::new(0xc0_57e1);
        let field = (0..((cols * rows / 140.0) as usize).clamp(30, 900))
            .map(|_| {
                let mut s = Star::random(&mut rng, cols, rows);
                s.depth = 0.5 + 0.5 * s.depth;
                s
            })
            .collect();
        // Figures on a jittered lattice, so they spread over the sky without crowding.
        let k = ((cols * rows / 2600.0) as usize).clamp(5, 18);
        let across = ((k as f32 * cols / rows).sqrt().round() as usize).max(1);
        let down = k.div_ceil(across);
        let (cw, ch) = (cols / across as f32, rows / down as f32);
        let mut figures = Vec::new();
        for j in 0..down {
            for i in 0..across {
                let reach = (cw.min(ch) * 0.36).max(4.0);
                let (cx, cy) = ((i as f32 + rng.range(0.35, 0.65)) * cw, (j as f32 + rng.range(0.35, 0.65)) * ch);
                let n = rng.range(4.0, 7.99) as usize;
                let stars: Vec<(f32, f32)> = (0..n).map(|_| (cx + rng.range(-reach, reach), cy + rng.range(-reach, reach) * 0.8)).collect();
                // Each star joins its nearest earlier one: a tree, as figures are drawn.
                let edges = (1..n)
                    .map(|b| {
                        let a = (0..b).min_by(|&p, &q| dist(stars[p], stars[b]).total_cmp(&dist(stars[q], stars[b]))).unwrap_or(0);
                        (a, b)
                    })
                    .collect();
                figures.push(Figure { stars, edges, phase: rng.next(), depth: rng.range(0.1, 0.45), reach });
            }
        }
        Self { field, figures }
    }

    pub fn draw(&self, grid: &mut Grid, t: f32, tones: &Tones) {
        backdrop(grid, t, tones, tones.dot, 0.0);
        let (cols, rows) = (grid.cols as f32, grid.rows as f32);
        for s in &self.field {
            let x = wrap(s.x, drift(s.depth, t), cols, 1.0);
            star(grid, x as i32, s.y as i32, s.depth, s.twinkle(t), tones);
        }
        for f in &self.figures {
            let d = drift(f.depth, t);
            // The figure wraps as a whole: its first star decides, the others follow it.
            let shift = wrap(f.stars[0].0, d, cols, f.reach * 2.0) - f.stars[0].0;
            let at = |k: usize| (f.stars[k].0 + shift, f.stars[k].1);
            let c = (t / CYCLE + f.phase).fract();
            let alpha = 1.0 - smooth(0.7, 0.9, c);
            let grown = smooth(0.0, 0.25, c) * f.edges.len() as f32;
            if alpha > 0.0 {
                for (e, &(a, b)) in f.edges.iter().enumerate() {
                    let part = (grown - e as f32).clamp(0.0, 1.0);
                    if part > 0.0 {
                        dotted(grid, at(a), at(b), part, tones.fade(tones.ink, 1.0 - 0.45 * alpha));
                    }
                }
            }
            for k in 0..f.stars.len() {
                let (x, y) = at(k);
                if x >= -1.0 && x < cols + 1.0 && y < rows + 1.0 {
                    star(grid, x as i32, y as i32, 0.1 + f.depth * 0.3, 0.75 + 0.25 * alpha, tones);
                }
            }
        }
    }
}

fn dist(a: (f32, f32), b: (f32, f32)) -> f32 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

/// A dotted line from `a` toward `b`, `part` of the way: a small dot every other cell, the ends
/// left clear so the stars stand apart.
fn dotted(grid: &mut Grid, a: (f32, f32), b: (f32, f32), part: f32, c: [f32; 3]) {
    let len = dist(a, b);
    let steps = (len * part / 2.0) as i32;
    for s in 1..steps {
        let k = s as f32 * 2.0 / len;
        if k * len > len - 1.5 {
            break;
        }
        let (x, y) = (a.0 + (b.0 - a.0) * k, a.1 + (b.1 - a.1) * k);
        grid.put(x.round() as i32, y.round() as i32, c, 0.36, Glyph::Dot);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::heartbeat::Palette as Theme;

    #[test]
    fn stars_twinkle_slowly_and_stay_on_the_grid() {
        let s = Stars::new(160.0, 90.0);
        assert!(s.stars.iter().all(|s| (0.0..160.0).contains(&s.x) && (0.0..90.0).contains(&s.y)));
        // A twinkle changes by a few percent a frame at 10 fps: soft, never a blink.
        for star in &s.stars {
            for i in 0..100 {
                let t = i as f32 / 10.0;
                assert!((star.twinkle(t + 0.1) - star.twinkle(t)).abs() <= 0.06);
            }
        }
    }

    #[test]
    fn shooting_stars_are_rare_and_short() {
        let tones = Tones::of(Theme::Graphite);
        let quiet = {
            let mut g = Grid::new(960, 540, 6);
            Stars::new(160.0, 90.0).draw(&mut g, 0.0, &tones);
            g
        };
        let mut falling = 0;
        let n = 6000;
        for i in 0..n {
            let t = i as f32 / 10.0;
            let mut g = Grid::new(960, 540, 6);
            shooting(&mut g, t, &tones);
            if g.cells.iter().any(|c| c[3] & 63 > 0) {
                falling += 1;
            }
        }
        // Ten minutes: a star falls for a few percent of the time, never most of it.
        let share = falling as f32 / n as f32;
        assert!(share > 0.005 && share < 0.06, "{share}");
        assert!(quiet.cells.iter().all(|c| c[3] & 63 > 0));
    }

    #[test]
    fn constellations_drift_slowly_and_wrap_whole() {
        let (cols, rows) = (160.0, 90.0);
        let c = Constellations::new(cols, rows);
        assert!(c.figures.len() >= 5 && c.figures.iter().all(|f| f.edges.len() + 1 == f.stars.len()));
        // The nearest layer moves well under a cell a frame.
        assert!(drift(0.0, 0.1) < 0.05);
        for x in [0.0, 50.0, 159.0] {
            for t in [0.0, 100.0, 4000.0] {
                let w = wrap(x, drift(0.2, t), cols, 8.0);
                assert!((-8.0..cols + 8.0).contains(&w), "{w}");
            }
        }
        let tones = Tones::of(Theme::Paper);
        let (mut a, mut b) = (Grid::new(960, 540, 6), Grid::new(960, 540, 6));
        c.draw(&mut a, 7.0, &tones);
        c.draw(&mut b, 7.0, &tones);
        assert_eq!(a, b);
    }
}
