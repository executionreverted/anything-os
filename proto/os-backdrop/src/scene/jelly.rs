//! Jellyfish in night water, after the owner's example: a coarse grid of square dots over near-black
//! water, faint navy dots everywhere and light through the water drifting over them, specks of
//! marine snow. Each jelly is large: a domed bell with a bright rim two cells thick and a fill that
//! glows from its crown, the velum's row of small bright dots at its base, dotted oral arms under its
//! middle, and long tentacles of line glyphs (| / \) with a bead now and then. The bell pulses (a
//! quick contraction that narrows it, lifts it and brightens it, then a slow relax while it sinks a
//! little), sways sideways on a slow sine, and comes back in from below once it has left the top.
//! The tentacles trail with a wave that travels down them. Light from a bell spills on the water's
//! dots round it.
//!
//! Inks: the water is the named Abyss palette; each jelly is one of the named card palettes (Rose,
//! Ocean, Sunset), its paper the rim, its middle stops the fill and tentacles. In the light tone the
//! sea is pale: the Abyss read the other way (its spark the water, its blues the light drifting
//! through it), and each bell is outlined in its palette's deepest ink, its fill and tentacles a step
//! deeper so they print on the pale water. Units are cells and seconds; everything is fixed in grid
//! space or in the jelly's own space, so a still frame never shimmers.

use super::{hash, noise, smooth, Glyph, Grid, Rng};
use os_fx::color::{hex, named, Palette};
use std::f32::consts::TAU;

/// The scene's cell pitch (logical px): coarse, as in the example.
pub const PITCH: f32 = 12.0;
/// The upward push of one pulse and the fastest a bell moves, both per unit of size (cells/s), the
/// drag (1/s) and the sink (cells/s per unit of size).
pub const THRUST: f32 = 2.0;
pub const MAX_V: f32 = 2.5;
const DRAG: f32 = 1.4;
const SINK: f32 = 0.3;
/// The sideways sway: amplitude (cells) and rate (rad/s).
pub const SWAY: f32 = 3.0;
pub const SWAY_RATE: f32 = 0.08;
/// Size unit: a bell this many cells across its half-width moves at THRUST and MAX_V.
const UNIT: f32 = 14.0;

/// The water and the dots in it, per tone.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Water {
    pub ground: [f32; 3],
    /// The faint dot everywhere, the light drifting through the water, its brighter haze.
    faint: [f32; 3],
    lit: [f32; 3],
    haze: [f32; 3],
    /// Marine snow: small specks, large ones.
    snow: [[f32; 3]; 2],
}

impl Water {
    pub fn of(light: bool) -> Self {
        let a = named::ABYSS.map(hex);
        if light {
            // The pale sea: the abyss's spark is the water, its blues print the light through it.
            Self { ground: a[4], faint: mix(a[4], a[3], 0.55), lit: a[3], haze: a[2], snow: [a[2], a[1]] }
        } else {
            Self { ground: a[0], faint: a[1], lit: a[2], haze: a[3], snow: [a[3], a[4]] }
        }
    }
}

/// Where the jellies are at rest, as in the example: (x of the width, the bell's base of the height,
/// half-width of the height, palette, depth 0 near..1 far). The large rose one in the middle, the
/// flatter ocean one to its left, the sunset one above the top edge with only its tentacles in, a
/// small far one low on the right.
const LAYOUT: [(f32, f32, f32, usize, f32); 4] = [(0.52, 0.66, 0.22, 0, 0.0), (0.22, 0.60, 0.16, 1, 0.0), (0.82, 0.02, 0.18, 2, 0.15), (0.93, 0.86, 0.08, 1, 0.6)];
const PALETTES: [[u32; 5]; 3] = [named::ROSE, named::OCEAN, named::SUNSET];
/// The bell's height over its half-width, per palette (the ocean one flatter, as in the example).
const DOME: [f32; 3] = [0.95, 0.7, 0.9];

struct Tentacle {
    /// Root across the bell (-1..1 of its half-width), length (cells), phase, lean (cells per row).
    at: f32,
    len: f32,
    seed: f32,
    lean: f32,
}

struct Jelly {
    x: f32,
    /// The bell's base (cells); the dome rises above it.
    y: f32,
    vy: f32,
    r: f32,
    h: f32,
    period: f32,
    phase: f32,
    sway: f32,
    home: f32,
    depth: f32,
    /// Rim, velum, the fill's ramp (crown bright to edge deep), tentacle root and tip.
    rim: [f32; 3],
    velum: [f32; 3],
    fill: Vec<[f32; 3]>,
    root: [f32; 3],
    tip: [f32; 3],
    tentacles: Vec<Tentacle>,
    /// Oral arms: offset (cells from the middle), length, phase.
    arms: Vec<(f32, f32, f32)>,
}

pub struct Jellies {
    water: Water,
    list: Vec<Jelly>,
    /// Marine snow: x, y, speed.
    snow: Vec<(f32, f32, f32)>,
}

/// `a` moved `k` of the way to `b`.
fn mix(a: [f32; 3], b: [f32; 3], k: f32) -> [f32; 3] {
    [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * k.clamp(0.0, 1.0))
}

impl Jellies {
    pub fn new(cols: f32, rows: f32, light: bool) -> Self {
        let mut rng = Rng::new(0x1e11_7f15);
        let water = Water::of(light);
        let wet = water.ground;
        // Where along its palette each part takes its ink: the rim, the velum, the fill (crown to
        // edge), the tentacles' root and tip. Night water lights the bells from their paper; the
        // pale sea draws them from their deep end.
        let (rim, velum, fill_at, root, tip) = if light { (1.0, 0.86, (0.3, 0.48), 0.62, 0.85) } else { (0.0, 0.12, (0.22, 0.5), 0.5, 0.7) };
        let list = LAYOUT
            .iter()
            .map(|&(fx, fy, fr, pal, depth)| {
                let p = Palette::from_hex(&PALETTES[pal]);
                let r = (fr * rows).max(4.0);
                let h = r * DOME[pal];
                let far = |c: [f32; 3]| mix(c, wet, depth * 0.55);
                let fill = (0..32).map(|k| far(p.at(fill_at.0 + fill_at.1 * k as f32 / 31.0))).collect();
                let n = ((0.9 * r).round() as usize).clamp(6, 20);
                let tentacles = (0..n)
                    .map(|k| {
                        let at = (-0.92 + 1.84 * k as f32 / (n - 1) as f32 + rng.range(-0.05, 0.05)).clamp(-0.95, 0.95);
                        // Some lean out, some cross back in, as in the example.
                        let lean = at * 0.2 + rng.range(-0.18, 0.18);
                        Tentacle { at, len: h * rng.range(1.9, 3.3), seed: rng.range(0.0, TAU), lean }
                    })
                    .collect();
                let na = ((r / 4.0).round() as usize).clamp(2, 6);
                let arms = (0..na).map(|k| ((k as f32 - (na - 1) as f32 / 2.0) * (0.7 * r / na as f32).max(1.5), h * rng.range(0.55, 1.0), rng.range(0.0, TAU))).collect();
                let home = fx * cols;
                Jelly {
                    x: home,
                    y: fy * rows,
                    vy: 0.0,
                    r,
                    h,
                    period: rng.range(3.0, 4.2),
                    phase: rng.range(0.3, 0.9),
                    sway: 0.0,
                    home,
                    depth,
                    rim: far(p.at(rim)),
                    velum: far(p.at(velum)),
                    fill,
                    root: far(p.at(root)),
                    tip: mix(p.at(tip), wet, 0.2 + depth * 0.4),
                    tentacles,
                    arms,
                }
            })
            .collect();
        let snow = (0..((cols * rows / 260.0) as usize).clamp(12, 90)).map(|_| (rng.range(0.0, cols), rng.range(0.0, rows), rng.range(0.08, 0.3))).collect();
        Self { water, list, snow }
    }

    /// How contracted a bell is (0 relaxed, 1 fully in) at its pulse phase.
    fn squeeze(phase: f32) -> f32 {
        let p = phase.fract();
        if p < 0.25 { smooth(0.0, 0.25, p) } else { 1.0 - smooth(0.25, 1.0, p) }
    }

    /// How far below its base a jelly reaches (its longest tentacle).
    fn reach(j: &Jelly) -> f32 {
        j.tentacles.iter().map(|t| t.len).fold(j.h, f32::max)
    }

    pub fn step(&mut self, dt: f32, cols: f32, rows: f32) {
        if dt <= 0.0 {
            return;
        }
        for j in &mut self.list {
            let size = j.r / UNIT;
            let before = j.phase.fract();
            j.phase += dt / j.period;
            // The push comes while the bell contracts.
            if j.phase.fract() < 0.25 && before < 0.25 {
                j.vy -= THRUST * size * 4.0 * dt;
            }
            j.vy += (SINK * size - j.vy) * (1.0 - (-DRAG * dt).exp());
            j.vy = j.vy.clamp(-MAX_V * size, MAX_V * size);
            j.y += j.vy * dt;
            j.sway += dt * SWAY_RATE;
            j.x = (j.home + j.sway.sin() * SWAY).clamp(j.r + 1.0, (cols - j.r - 1.0).max(j.r + 1.0));
            let reach = Self::reach(j);
            if j.y < -reach - 1.0 {
                j.y = rows + j.h + 1.0;
                j.vy = 0.0;
            }
            j.y = j.y.min(rows + j.h + 1.0);
        }
        for s in &mut self.snow {
            s.1 -= s.2 * dt;
            s.0 += (s.1 * 0.05 + s.2 * 20.0).sin() * 0.05 * dt;
            if s.1 < -1.0 {
                s.1 += rows + 2.0;
            }
            s.0 = s.0.rem_euclid(cols.max(1.0));
        }
    }

    #[cfg(test)]
    fn positions(&self) -> Vec<(f32, f32)> {
        self.list.iter().map(|j| (j.x, j.y)).collect()
    }

    /// `light`: the time of the light drifting through the water (held on Lean, scene/mod.rs).
    /// `lean`: the light a bell spills lies in three bands, so a moving jelly changes their edges,
    /// not every cell around it.
    pub fn draw(&self, grid: &mut Grid, t: f32, light: f32, lean: bool) {
        let w = self.water;
        let (cols, rows) = (grid.cols as f32, grid.rows as f32);
        // The water: faint dots everywhere, light drifting through them, more of it toward the top.
        for y in 0..grid.rows {
            let above = 1.0 - y as f32 / rows;
            for x in 0..grid.cols {
                let (fx, fy) = (x as f32, y as f32);
                let n = noise(fx * 0.035 + light * 0.012, fy * 0.05 - light * 0.008) * 0.7 + noise(fx * 0.09 - light * 0.02, fy * 0.07 + 3.0) * 0.3;
                let k = smooth(0.48, 0.85, n) * (0.35 + 0.75 * above);
                let c = if k < 0.6 { mix(w.faint, w.lit, k / 0.6) } else { mix(w.lit, w.haze, (k - 0.6) / 0.4 * 0.5) };
                grid.set(x, y, super::pack(c, 0.16 + 0.12 * k, Glyph::Dot));
            }
        }
        // Light spilling from each bell onto the water's dots.
        for j in &self.list {
            let reach = j.r * 2.2;
            let cy = j.y - j.h * 0.5;
            let glow = mix(j.root, w.faint, 0.35);
            for y in (cy - reach).max(0.0) as u32..((cy + reach).min(rows - 1.0).max(0.0) as u32 + 1) {
                for x in (j.x - reach).max(0.0) as u32..((j.x + reach).min(cols - 1.0).max(0.0) as u32 + 1) {
                    let d = (((x as f32 - j.x) / reach).powi(2) + ((y as f32 - cy) / (reach * 0.8)).powi(2)).sqrt();
                    if d >= 1.0 {
                        continue;
                    }
                    let near = (1.0 - d).powi(2);
                    let near = if lean { (near * 3.0).round() / 3.0 } else { near };
                    if near <= 0.0 {
                        continue;
                    }
                    let k = near * 0.6 * (1.0 - j.depth);
                    let (size, _) = super::unpack(grid.get(x, y));
                    let old = grid.get(x, y);
                    let c = mix([old[0], old[1], old[2]].map(|v| v as f32 / 255.0), glow, k);
                    grid.set(x, y, super::pack(c, size + 0.1 * k, Glyph::Dot));
                }
            }
        }
        for &(x, y, s) in &self.snow {
            let c = w.snow[usize::from(s > 0.24)];
            grid.put(x.round() as i32, y.round() as i32, mix(c, w.ground, 0.35), 0.3, Glyph::Dot);
        }
        // Far jellies first, so the near ones cover them.
        let mut order: Vec<&Jelly> = self.list.iter().collect();
        order.sort_by(|a, b| b.depth.total_cmp(&a.depth));
        for j in order {
            draw_jelly(grid, j, t);
        }
    }
}

/// Where tentacle `tn` is `d` rows below the bell (half-width `w`) at time `t`: its root, its lean,
/// a wave travelling down it that grows to a cap (so it never steps more than a column a row), and
/// a trail behind the bell's motion.
fn tentacle_x(j: &Jelly, tn: &Tentacle, w: f32, d: f32, t: f32) -> f32 {
    let wave = (t + tn.seed - d * 0.2).sin() * d.min(24.0) * 0.09 + j.vy * d * 0.015;
    j.x + tn.at * w + tn.lean * d + wave
}

fn draw_jelly(grid: &mut Grid, j: &Jelly, t: f32) {
    let sq = Jellies::squeeze(j.phase);
    let w = j.r * (1.0 - 0.12 * sq);
    let h = j.h * (1.0 + 0.12 * sq);
    let shrink = 1.0 - 0.3 * j.depth;
    // Tentacles first, so the bell covers their roots.
    for (k, tn) in j.tentacles.iter().enumerate() {
        let mut prev = tentacle_x(j, tn, w, 0.0, t).round() as i32;
        for s in 1..tn.len as i32 {
            let d = s as f32;
            let f = d / tn.len;
            let xi = tentacle_x(j, tn, w, d, t).round() as i32;
            let glyph = match xi.cmp(&prev) {
                std::cmp::Ordering::Greater => Glyph::Backslash,
                std::cmp::Ordering::Less => Glyph::Slash,
                std::cmp::Ordering::Equal => Glyph::Bar,
            };
            let c = mix(j.root, j.tip, f);
            let y = (j.y + d).round() as i32;
            // A bead now and then, fixed along the tentacle.
            if glyph == Glyph::Bar && hash(k as i32, s, 7) < 0.12 {
                grid.put(xi, y, c, 0.3 * shrink, Glyph::Dot);
            } else {
                grid.put(xi, y, c, (0.95 - 0.35 * f) * shrink, glyph);
            }
            prev = xi;
        }
    }
    // Oral arms: dotted columns under the middle, swaying less.
    for (k, &(off, len, seed)) in j.arms.iter().enumerate() {
        for s in 1..len as i32 {
            let d = s as f32;
            if hash(k as i32, s, 11) < 0.22 {
                continue;
            }
            let x = j.x + off * (1.0 - 0.12 * sq) + (t * 0.9 + seed - d * 0.3).sin() * d * 0.04;
            let c = mix(j.fill[12], j.tip, d / len * 0.8);
            grid.put(x.round() as i32, (j.y + d).round() as i32, c, (0.36 - 0.12 * d / len) * shrink, Glyph::Dot);
        }
    }
    // The bell: a dome over its base; inside() in cells relative to the base's middle.
    let inside = |x: i32, y: i32| {
        let (dx, dy) = ((x as f32 - j.x) / w, (j.y - y as f32) / h);
        // A superellipse: the crown flatter and wider than a half disc, as in the example.
        (0.0..=1.0).contains(&dy) && dx.abs().powf(2.5) + dy.powf(2.4) <= 1.0
    };
    let base = j.y.round() as i32;
    let (x0, x1) = ((j.x - w - 2.0) as i32, (j.x + w + 2.0) as i32);
    let (y0, y1) = ((j.y - h - 2.0) as i32, base);
    let (bx, by) = (j.x.round() as i32, base);
    for y in y0..=y1 {
        for x in x0..=x1 {
            if !inside(x, y) {
                continue;
            }
            let (dx, dy) = ((x as f32 - j.x) / w, (j.y - y as f32) / h);
            let outer = [(1, 0), (-1, 0), (0, 1), (0, -1)].iter().any(|&(a, b)| !inside(x + a, y + b));
            let second = [(2, 0), (-2, 0), (0, -2), (1, -1), (-1, -1)].iter().any(|&(a, b)| !inside(x + a, y + b));
            let (c, size) = if y == base {
                (j.velum, 0.34)
            } else if outer {
                (j.rim, 0.52)
            } else if second && dy > 0.12 {
                (mix(j.rim, j.fill[0], 0.15), 0.5)
            } else {
                // The fill glows from the crown, a little more as it contracts; a fixed texture
                // in the bell's own cells.
                let g = 1.0 - ((dx * dx + ((dy - 0.55) * 1.2).powi(2)).sqrt() / 0.95).min(1.0);
                let g = (g + 0.15 * sq + (hash(x - bx, y - by, 3) - 0.5) * 0.22).clamp(0.0, 1.0);
                (j.fill[((1.0 - g) * 31.0).round() as usize], 0.34 + 0.14 * g)
            };
            if x >= 0 && y >= 0 && x < grid.cols as i32 && y < grid.rows as i32 {
                grid.set(x as u32, y as u32, super::pack(c, size * shrink, Glyph::Dot));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bells_move_smoothly_and_stay_in_their_lane() {
        let (cols, rows) = (160.0, 90.0);
        let mut j = Jellies::new(cols, rows, false);
        let dt = 1.0 / 15.0;
        let mut last = j.positions();
        for _ in 0..(15 * 600) {
            j.step(dt, cols, rows);
            for (k, ((x, y), (lx, ly))) in j.positions().into_iter().zip(&last).enumerate() {
                let jl = &j.list[k];
                let size = jl.r / UNIT;
                assert!(x >= jl.r && x <= cols - jl.r, "x {x}");
                assert!(y >= -Jellies::reach(jl) - 1.0 - MAX_V * size * dt && y <= rows + jl.h + 1.0, "y {y}");
                // Sideways drift is slow; vertical moves are bounded except the wrap from the top.
                assert!((x - lx).abs() <= SWAY * SWAY_RATE * dt + 1e-3, "x jumped {}", (x - lx).abs());
                assert!((y - ly).abs() <= MAX_V * size * dt + 1e-3 || y > rows, "y jumped {}", (y - ly).abs());
                assert!(jl.vy.abs() <= MAX_V * size + 1e-6);
            }
            last = j.positions();
        }
    }

    #[test]
    fn the_jellies_are_large() {
        // The example's bells span about a third of the frame's width: the near ones here are at
        // least a sixth of the screen's height across their half-width.
        let j = Jellies::new(160.0, 90.0, false);
        assert!(j.list.iter().filter(|j| j.depth < 0.5).all(|j| j.r >= 90.0 * 0.15));
        assert!(j.list.iter().all(|j| j.tentacles.len() >= 6 && j.tentacles.iter().all(|t| t.len > j.h * 1.5)));
    }

    #[test]
    fn tentacles_are_unbroken_lines() {
        // A tentacle moves at most one column per row (its glyph turns / or \ there), so it never
        // breaks into gaps, at any phase of its wave.
        let mut j = Jellies::new(160.0, 90.0, false);
        for step in 0..120 {
            j.step(1.0 / 15.0, 160.0, 90.0);
            let t = step as f32 / 15.0;
            for jl in &j.list {
                let w = jl.r * (1.0 - 0.12 * Jellies::squeeze(jl.phase));
                for tn in &jl.tentacles {
                    let mut prev = tentacle_x(jl, tn, w, 0.0, t).round() as i32;
                    for s in 1..tn.len as i32 {
                        let xi = tentacle_x(jl, tn, w, s as f32, t).round() as i32;
                        assert!((xi - prev).abs() <= 1, "a tentacle broke at row {s}");
                        prev = xi;
                    }
                }
            }
        }
    }

    #[test]
    fn a_held_frame_does_not_shimmer_and_stays_in_the_water() {
        let (cols, rows) = (160u32, 90u32);
        let mut j = Jellies::new(cols as f32, rows as f32, false);
        let mut a = Grid::new(cols * 12, rows * 12, 12);
        let mut b = a.clone();
        j.step(1.0 / 15.0, cols as f32, rows as f32);
        j.draw(&mut a, 4.0, 4.0, false);
        j.draw(&mut b, 4.0, 4.0, false);
        assert_eq!(a, b, "the same time draws the same cells");
        // One frame on, the water and most of the jellies hold: the change is the motion only.
        j.step(1.0 / 15.0, cols as f32, rows as f32);
        j.draw(&mut b, 4.0 + 1.0 / 15.0, 4.0 + 1.0 / 15.0, false);
        let changed = a.cells.iter().zip(&b.cells).filter(|(p, q)| p != q).count();
        assert!(changed * 8 < a.cells.len(), "{changed} of {} cells changed in one frame", a.cells.len());
        // Every cell carries a dot or a line; the bright rim is the palette's paper.
        assert!(a.cells.iter().all(|c| c[3] & 63 > 0));
        let rim = named::ROSE[0];
        let rim8 = [(rim >> 16) as u8, (rim >> 8) as u8, rim as u8];
        let near = |c: &&[u8; 4]| (0..3).all(|k| (c[k] as i32 - rim8[k] as i32).abs() <= 1);
        assert!(a.cells.iter().filter(near).count() > 40, "the rose bell's rim shows");
    }
}
