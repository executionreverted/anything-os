//! The dithered gradient, printed the way the owner's reference cards print (gr8r color lab, measured
//! from the cards; compose.rs holds their compositions):
//! - Ocean, and the theme's own inks: Bayer 4 × 4 ordered dither between two neighbouring stops, one
//!   ink per cell, a square 5/6 of the 6 px cell on the paper;
//! - Rose: open rings on an 8 px lattice turned 15° (its diagonal at 30°), amplitude-modulated: the
//!   ring widens, thickens and deepens with the tone;
//! - Sunset: diamonds on an 8 px lattice, amplitude-modulated: they meet a little past a third of
//!   the tone scale and keep small paper holes at full tone.
//!
//! A halftone cell's ink is the palette at its tone (OKLab) and its size is the card's own response
//! (compose.rs: fitted so a printed cell has the lightness of the card's tone scale).
//!
//! At rest it prints its card's composition (turned a quarter on a landscape screen, so the portrait
//! card keeps its proportions). In motion the composition flows like a slow liquid: its domain is
//! warped by two octaves of noise drifting along the bands, measured from the rest frame, so time 0
//! is the card and the bands only ever meander a little way from it. The tone is evaluated on a
//! lattice of every fourth cell and interpolated in between (the field is smooth), so a frame costs
//! a few thousand noise lookups.

use super::{compose, noise, pack, Glyph, Grid, Inks, Shape, Tones};
use os_fx::color::{bayer4, srgb, Palette};

/// Cells between the tone lattice's points.
const STEP: u32 = 4;
/// The ordered print's square, of the cell: 5 px of 6 on the Ocean card (its 1 px gutter shows as a
/// half-blended line in the card's 2× reduction).
pub const SQUARE: f32 = 5.0 / 6.0;
/// The cards' art, height over width.
const ASPECT: f32 = 1215.0 / 520.0;
/// The Rose lattice's turn: its axes at -15.3° on the card.
pub const ROSE_ANGLE: f32 = -15.3 * std::f32::consts::PI / 180.0;
/// How far the flow moves the composition (of the art's width, at motion 50), and how fast its
/// noise drifts (noise cells per second).
const FLOW: f32 = 0.22;
const DRIFT: f32 = 0.07;
/// Halftone colours along the ramp.
const RAMP: usize = 64;

/// A card's composition.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Comp {
    Ocean,
    Rose,
    Sunset,
}

impl Comp {
    fn rows(self) -> &'static [&'static str; compose::H] {
        match self {
            Comp::Ocean => &compose::OCEAN,
            Comp::Rose => &compose::ROSE,
            Comp::Sunset => &compose::SUNSET,
        }
    }

    /// The composition's tones, row by row (`compose::W` × `compose::H`).
    pub fn map(self) -> Vec<f32> {
        let mut out = Vec::with_capacity(compose::W * compose::H);
        for row in self.rows() {
            let b = row.as_bytes();
            for i in 0..compose::W {
                let hex = std::str::from_utf8(&b[2 * i..2 * i + 2]).unwrap_or("00");
                out.push(u8::from_str_radix(hex, 16).unwrap_or(0) as f32 / 255.0);
            }
        }
        out
    }
}

/// How a palette prints: each named palette as its card does; the theme's inks as Ocean.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Print {
    pub shape: Shape,
    /// Cell pitch in logical px.
    pub pitch: f32,
    pub angle: f32,
    /// Ordered dither between stops (else amplitude-modulated halftone along the ramp).
    pub ordered: bool,
    pub comp: Comp,
}

impl Print {
    pub fn of(inks: Inks) -> Self {
        match inks {
            Inks::Theme | Inks::Ocean => Print { shape: Shape::Square, pitch: 6.0, angle: 0.0, ordered: true, comp: Comp::Ocean },
            Inks::Rose => Print { shape: Shape::Ring, pitch: 8.0, angle: ROSE_ANGLE, ordered: false, comp: Comp::Rose },
            Inks::Sunset => Print { shape: Shape::Diamond, pitch: 8.0, angle: 0.0, ordered: false, comp: Comp::Sunset },
        }
    }
}

pub struct Gradient {
    print: Print,
    /// The palette's stops (ordered) as sRGB.
    inks: Vec<[f32; 3]>,
    map: Vec<f32>,
    /// The highest tone printed: the whole card on its paper; less of a palette's deep end where it
    /// would be loud (the theme's own inks, a named palette on a dark desk).
    top: f32,
    /// The packed cells a print writes: one per stop (ordered), or one per tone level (halftone,
    /// `RAMP` colours with the response's size).
    cells: Vec<[u8; 4]>,
    /// The tone lattice, each of its points' place on the card and the rest frame's warp there
    /// (kept per grid geometry).
    lattice: Vec<f32>,
    uv: Vec<(f32, f32)>,
    rest: Vec<(f32, f32)>,
    shape_of: (u32, u32, u32, u32),
}

impl Gradient {
    pub fn new(print: Print, tones: &Tones, inks: Inks) -> Self {
        let p: Palette = tones.inks(inks);
        let top = match (inks, tones.paper) {
            (Inks::Theme, _) => 0.7,
            (_, true) => 1.0,
            // Thin rings cover little of the cell: on the dark ground they print a step further along.
            (Inks::Rose, false) => 0.55,
            (_, false) => 0.42,
        };
        let ramp: Vec<[f32; 3]> = (0..RAMP).map(|k| p.at(k as f32 / (RAMP - 1) as f32)).collect();
        let inks: Vec<[f32; 3]> = p.stops.iter().map(|s| srgb(*s)).collect();
        let cells = if print.ordered {
            inks.iter().map(|c| pack(*c, SQUARE, Glyph::Dot)).collect()
        } else {
            (0..RAMP).map(|k| pack(ramp[k], halftone(print.comp, k as f32 / (RAMP - 1) as f32), Glyph::Dot)).collect()
        };
        Self { print, inks, map: print.comp.map(), top, cells, lattice: Vec::new(), uv: Vec::new(), rest: Vec::new(), shape_of: (0, 0, 0, 0) }
    }

    /// The composition's tone at map point (u, v) (0..1 over the card's art, portrait), Catmull-Rom
    /// between its samples, the edges held.
    fn sample(&self, u: f32, v: f32) -> f32 {
        let (w, h) = (compose::W as i32, compose::H as i32);
        let (x, y) = (u * w as f32 - 0.5, v * h as f32 - 0.5);
        let (ix, iy) = (x.floor() as i32, y.floor() as i32);
        let (fx, fy) = (x - ix as f32, y - iy as f32);
        let at = |i: i32, j: i32| self.map[(j.clamp(0, h - 1) * w + i.clamp(0, w - 1)) as usize];
        let cr = |a: f32, b: f32, c: f32, d: f32, t: f32| b + 0.5 * t * (c - a + t * (2.0 * a - 5.0 * b + 4.0 * c - d + t * (3.0 * (b - c) + d - a)));
        let row = |j: i32| cr(at(ix - 1, j), at(ix, j), at(ix + 1, j), at(ix + 2, j), fx);
        cr(row(iy - 1), row(iy), row(iy + 1), row(iy + 2), fy).clamp(0.0, 1.0)
    }

    /// The flow's warp at art point (x, y) (x across the art's width, y down it in the same units)
    /// at time `s`: two octaves of noise drifting along the bands, and a slow sway of the whole.
    fn warp(x: f32, y: f32, s: f32) -> (f32, f32) {
        let d = s * DRIFT;
        let (ax, ay) = (x * 1.3 + d * 0.8, y * 1.3 - d * 0.6);
        let (bx, by) = (x * 2.9 - d * 1.3, y * 2.9 + d);
        let wx = noise(ax, ay) - 0.5 + 0.5 * (noise(bx + 5.2, by + 1.3) - 0.5);
        let wy = noise(ax + 9.7, ay + 3.1) - 0.5 + 0.5 * (noise(bx + 2.4, by + 7.9) - 0.5);
        (wx + 0.12 * (s * 0.031).sin(), wy + 0.1 * (s * 0.023 + 1.0).sin())
    }

    /// The map point under device position (px, py) on a `sw` × `sh` screen: the card upright on a
    /// portrait screen, turned a quarter (its top to the left) on a landscape one.
    fn to_map(px: f32, py: f32, sw: f32, sh: f32) -> (f32, f32) {
        let (sx, sy) = (px / sw, py / sh);
        if sw > sh { (1.0 - sy, sx) } else { (sx, sy) }
    }

    /// The tone (0..1, before `top`) at device position (px, py), time `t`, flow amount `amp`.
    #[cfg(test)]
    pub fn tone_at(&self, px: f32, py: f32, sw: f32, sh: f32, t: f32, amp: f32) -> f32 {
        let (u, v) = Self::to_map(px, py, sw, sh);
        let rest = Self::warp(u, v * ASPECT, 0.0);
        self.toned(u, v, rest, t, amp)
    }

    fn toned(&self, u: f32, v: f32, rest: (f32, f32), t: f32, amp: f32) -> f32 {
        if t == 0.0 {
            return self.sample(u, v);
        }
        let (wx, wy) = Self::warp(u, v * ASPECT, t);
        let k = FLOW * amp;
        self.sample(u + (wx - rest.0) * k, v + (wy - rest.1) * k / ASPECT)
    }

    pub fn draw(&mut self, grid: &mut Grid, t: f32, amp: f32) {
        let (lw, lh) = (grid.cols / STEP + 2, grid.rows / STEP + 2);
        let key = (grid.cols, grid.rows, grid.screen.0, grid.screen.1);
        if self.shape_of != key {
            // Per geometry: each lattice point's place on the card and the rest frame's warp there.
            self.shape_of = key;
            let (sw, sh) = (grid.screen.0.max(1) as f32, grid.screen.1.max(1) as f32);
            self.uv = (0..lh)
                .flat_map(|j| (0..lw).map(move |i| (i, j)))
                .map(|(i, j)| {
                    let (px, py) = grid.centre((i * STEP) as f32, (j * STEP) as f32);
                    Self::to_map(px, py, sw, sh)
                })
                .collect();
            self.rest = self.uv.iter().map(|&(u, v)| Self::warp(u, v * ASPECT, 0.0)).collect();
            self.lattice = vec![0.0; (lw * lh) as usize];
        }
        for k in 0..self.lattice.len() {
            let (u, v) = self.uv[k];
            self.lattice[k] = self.toned(u, v, self.rest[k], t, amp) * self.top;
        }
        let n = self.inks.len();
        let last = (self.cells.len() - 1) as f32;
        for y in 0..grid.rows {
            let (j, fy) = (y / STEP, (y % STEP) as f32 / STEP as f32);
            let (r0, r1) = (&self.lattice[(j * lw) as usize..], &self.lattice[((j + 1) * lw) as usize..]);
            for x in 0..grid.cols {
                let (i, fx) = ((x / STEP) as usize, (x % STEP) as f32 / STEP as f32);
                let top = r0[i] + (r0[i + 1] - r0[i]) * fx;
                let bottom = r1[i] + (r1[i + 1] - r1[i]) * fx;
                let v = (top + (bottom - top) * fy).clamp(0.0, 1.0);
                let cell = if self.print.ordered {
                    self.cells[dithered(n, v, bayer4(x as i64, y as i64))]
                } else {
                    self.cells[(v * last).round() as usize]
                };
                grid.set(x, y, cell);
            }
        }
    }
}

/// The size byte (0..1) for tone `v` in an amplitude-modulated print: the card's own response
/// (compose.rs), interpolated.
pub fn halftone(comp: Comp, v: f32) -> f32 {
    let table = match comp {
        Comp::Sunset => &compose::SUNSET_SIZE,
        _ => &compose::ROSE_SIZE,
    };
    let x = v.clamp(0.0, 1.0) * (compose::N - 1) as f32;
    let i = (x.floor() as usize).min(compose::N - 2);
    let s = table[i] + (table[i + 1] - table[i]) * (x - i as f32);
    s.max(1.0 / 63.0)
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
    use crate::heartbeat::Palette as Theme;

    fn gradient(inks: Inks, theme: Theme) -> (Gradient, Grid) {
        let print = Print::of(inks);
        let tones = Tones::of(theme);
        let mut grid = Grid::turned(960, 540, print.pitch as u32, print.angle);
        grid.shape = print.shape;
        (Gradient::new(print, &tones, inks), grid)
    }

    #[test]
    fn a_still_field_prints_the_same_cells() {
        // No shimmer: the thresholds are fixed per cell, so the same time gives the same print and
        // one frame's step changes only a few cells (the flow, never a reshuffle).
        // Ordered: few cells flip to the neighbouring ink. Halftone: a cell's dot only grows or
        // shrinks by a step or two of its 63 sizes, never jumps.
        for inks in Inks::ALL {
            let (mut g, mut a) = gradient(inks, Theme::Paper);
            let mut b = a.clone();
            g.draw(&mut a, 12.0, 1.5);
            g.draw(&mut b, 12.0, 1.5);
            assert_eq!(a, b, "{inks:?}");
            g.draw(&mut b, 12.0 + 1.0 / 10.0, 1.5);
            if Print::of(inks).ordered {
                let changed = a.cells.iter().zip(&b.cells).filter(|(p, q)| p != q).count();
                assert!(changed * 50 < a.cells.len(), "{inks:?}: {changed} of {} cells changed in one frame", a.cells.len());
            } else {
                let step = a.cells.iter().zip(&b.cells).map(|(p, q)| ((p[3] & 63) as i32 - (q[3] & 63) as i32).abs()).max().unwrap();
                assert!(step <= 2, "{inks:?}: a dot jumped {step} sizes in one frame");
            }
        }
    }

    #[test]
    fn the_rest_frame_is_the_card() {
        // Time 0 prints the composition itself, at any motion setting; later frames stay near it.
        let (mut g, mut a) = gradient(Inks::Ocean, Theme::Paper);
        let mut b = a.clone();
        g.draw(&mut a, 0.0, 0.5);
        g.draw(&mut b, 0.0, 1.5);
        assert_eq!(a, b);
        let (sw, sh) = (960.0, 540.0);
        // A landscape screen shows the card turned: its top (paper) at the left, its dark core right
        // of the centre (the core sits low on the card).
        let left = g.tone_at(10.0, 270.0, sw, sh, 0.0, 1.0);
        let core = (0..20).map(|i| g.tone_at(480.0 + i as f32 * 20.0, 270.0, sw, sh, 0.0, 1.0)).fold(0.0, f32::max);
        assert!(left < 0.1 && core > 0.9, "left {left}, core {core}");
        for t in [5.0, 60.0, 600.0] {
            let drift = (0..40)
                .map(|i| {
                    let (x, y) = (i as f32 * 24.0, (i * 37 % 540) as f32);
                    (g.tone_at(x, y, sw, sh, t, 1.0) - g.tone_at(x, y, sw, sh, 0.0, 1.0)).abs()
                })
                .sum::<f32>()
                / 40.0;
            assert!(drift < 0.2, "t {t}: the flow wandered {drift} from the card");
        }
    }

    #[test]
    fn the_print_uses_only_palette_inks() {
        // Ordered: every cell is one of the stops. Halftone: every colour lies on the ramp.
        let (mut g, mut grid) = gradient(Inks::Ocean, Theme::Paper);
        g.draw(&mut grid, 3.0, 1.0);
        let stops: Vec<[u8; 3]> = Palette::from_hex(&os_fx::color::named::OCEAN).rgb8();
        assert!(grid.cells.iter().all(|c| stops.iter().any(|i| (0..3).all(|k| (i[k] as i32 - c[k] as i32).abs() <= 1))));
        let mut seen = grid.cells.iter().map(|c| [c[0], c[1], c[2]]).collect::<Vec<_>>();
        seen.sort();
        seen.dedup();
        assert_eq!(seen.len(), 5, "the card's five inks all print");
        // Neighbouring stops, as on the card: on a real screen nearly every 4 × 4 tile holds at most
        // two inks, adjacent in the palette (a tile only spans three where a stop's edge crosses it),
        // and none ever more.
        let (mut g, mut grid) = (Gradient::new(Print::of(Inks::Ocean), &Tones::of(Theme::Paper), Inks::Ocean), Grid::new(1920, 1080, 6));
        g.draw(&mut grid, 3.0, 1.0);
        let index = |c: [u8; 4]| stops.iter().position(|s| (0..3).all(|k| (s[k] as i32 - c[k] as i32).abs() <= 1)).unwrap();
        let (mut tiles, mut two) = (0, 0);
        for ty in 0..grid.rows / 4 {
            for tx in 0..grid.cols / 4 {
                let ids: Vec<usize> = (0..16).map(|k| index(grid.get(tx * 4 + k % 4, ty * 4 + k / 4))).collect();
                let (lo, hi) = (ids.iter().min().unwrap(), ids.iter().max().unwrap());
                assert!(hi - lo <= 2, "tile {tx},{ty}: {ids:?}");
                tiles += 1;
                two += usize::from(hi - lo <= 1);
            }
        }
        assert!(two * 100 >= tiles * 97, "{two} of {tiles} tiles hold neighbouring inks");
        for inks in [Inks::Rose, Inks::Sunset] {
            let (mut g, mut grid) = gradient(inks, Theme::Paper);
            g.draw(&mut grid, 3.0, 1.0);
            let p = Palette::from_hex(&inks.stops().unwrap());
            let ramp: Vec<[u8; 3]> = (0..RAMP).map(|k| p.at(k as f32 / (RAMP - 1) as f32).map(|v| (v * 255.0).round() as u8)).collect();
            assert!(grid.cells.iter().all(|c| ramp.iter().any(|r| (0..3).all(|k| (r[k] as i32 - c[k] as i32).abs() <= 1))), "{inks:?}");
        }
    }

    #[test]
    fn each_palette_prints_as_its_card() {
        assert_eq!((Print::of(Inks::Ocean).shape, Print::of(Inks::Ocean).pitch), (Shape::Square, 6.0));
        assert_eq!((Print::of(Inks::Rose).shape, Print::of(Inks::Rose).pitch), (Shape::Ring, 8.0));
        assert!((Print::of(Inks::Rose).angle.to_degrees() + 15.3).abs() < 0.01);
        assert_eq!((Print::of(Inks::Sunset).shape, Print::of(Inks::Sunset).angle), (Shape::Diamond, 0.0));
        // The fitted responses: diamonds grow with the tone and meet (radius half the pitch) a little
        // past a third, keeping paper holes at full tone as the card does; rings stay inside the cell.
        let mut last = 0.0;
        for k in 0..=40 {
            let s = halftone(Comp::Sunset, k as f32 / 40.0);
            assert!(s >= last - 5e-3, "monotone");
            last = s;
        }
        assert!(halftone(Comp::Sunset, 1.0) < 0.8, "holes stay open");
        assert!(halftone(Comp::Sunset, 0.3) < 0.5 && halftone(Comp::Sunset, 0.5) > 0.5);
        assert!((0..=40).all(|k| crate::scene::RING_R[0] + crate::scene::RING_R[1] * halftone(Comp::Rose, k as f32 / 40.0) <= 0.5));
        // In the light tone a named palette brings its own paper; otherwise the tone's ground shows.
        assert_eq!(Tones::of(Theme::Paper).ground(Inks::Rose), os_fx::color::hex(0xFDF1F2));
        assert_eq!(Tones::of(Theme::Graphite).ground(Inks::Rose), os_fx::color::hex(crate::scene::DARK_GROUND));
        assert_eq!(Tones::of(Theme::Paper).ground(Inks::Theme), os_fx::color::hex(crate::scene::LIGHT_GROUND));
    }

    #[test]
    fn a_turned_grid_covers_the_screen() {
        // Bounds: every pixel of the screen falls on a cell of the Rose lattice, and the cell centres
        // map back to where they came from.
        let (mut g, mut grid) = gradient(Inks::Rose, Theme::Paper);
        g.draw(&mut grid, 1.0, 1.0);
        let p = grid.pitch as f32;
        for &(x, y) in &[(0.0, 0.0), (959.0, 0.0), (0.0, 539.0), (959.0, 539.0), (480.0, 270.0)] {
            let (qx, qy) = grid.to_grid(x, y);
            assert!(qx >= 0.0 && qy >= 0.0 && qx < grid.cols as f32 * p && qy < grid.rows as f32 * p, "({x}, {y}) off the grid at ({qx}, {qy})");
        }
        let (cx, cy) = grid.centre(7.0, 11.0);
        let (qx, qy) = grid.to_grid(cx, cy);
        assert!((qx - 7.5 * p).abs() < 1e-3 && (qy - 11.5 * p).abs() < 1e-3);
    }
}
