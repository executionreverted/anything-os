//! The still tier (design §3.1): no wgpu. The field is evaluated on the CPU at screen/6,
//! upscaled bilinearly into a wl_shm XRGB8888 buffer, and the grille dots, crop marks and the edge
//! light are drawn on top. It is recomputed only when the state changes; rings, the edge light's
//! breathing and flashes, and parallax are not shown.

use crate::params::{Uniforms, CELL, PITCH};

const TOP: [f32; 3] = [30.0, 30.0, 28.0];
const BOTTOM: [f32; 3] = [20.0, 20.0, 19.0];
const POOL: f32 = 180.0;
/// Paper (the light theme), as in field.wgsl.
const PAPER_TOP: [f32; 3] = [230.0, 228.0, 222.0];
const PAPER_BOTTOM: [f32; 3] = [222.0, 219.0, 212.0];
const PAPER_LIGHT: [f32; 3] = [244.0, 242.0, 237.0];
const PAPER_INK: [f32; 3] = [21.0, 21.0, 19.0];
/// How much stronger a printed grille dot is than the light it stands for (field.wgsl): tuned so the
/// light tone's grille reads as plainly as the dark tone's lit one.
pub const PAPER_DOT_INK: f32 = 3.2;
const PAPER_AGENT: [f32; 3] = [47.0, 91.0, 255.0];
const ICE: [f32; 3] = [148.0, 158.0, 168.0];
/// Crop marks, as in field.wgsl.
const MARK_REST: f32 = 0.098;
const MARK_EDIT: f32 = 0.19;
const MARK_ARM: i64 = 3;
/// The edge light, as in field.wgsl.
const EDGE_CORE: f32 = 22.0;
const EDGE_HALO: f32 = 90.0;
const EDGE_REACH: f32 = 360.0;
const BAYER: [f32; 16] = [0.0, 8.0, 2.0, 10.0, 12.0, 4.0, 14.0, 6.0, 3.0, 11.0, 1.0, 9.0, 15.0, 7.0, 13.0, 5.0];

/// The field at logical/6: (L, P4 share) per cell.
struct Grid {
    w: usize,
    h: usize,
    cells: Vec<(f32, f32)>,
}

impl Grid {
    fn new(u: &Uniforms) -> Self {
        let w = (u.res[0] / CELL).ceil().max(1.0) as usize;
        let h = (u.res[1] / CELL).ceil().max(1.0) as usize;
        let mut cells = Vec::with_capacity(w * h);
        for y in 0..h {
            for x in 0..w {
                let (l, s) = light_at(u, (x as f32 + 0.5) * CELL, (y as f32 + 0.5) * CELL);
                cells.push((l.min(L_MAX), s));
            }
        }
        Self { w, h, cells }
    }

    /// Bilinear sample at logical point (x, y), clamped to the edge like the GPU sampler.
    fn sample(&self, x: f32, y: f32) -> (f32, f32) {
        let fx = (x / CELL - 0.5).clamp(0.0, (self.w - 1) as f32);
        let fy = (y / CELL - 0.5).clamp(0.0, (self.h - 1) as f32);
        let (x0, y0) = (fx as usize, fy as usize);
        let (x1, y1) = ((x0 + 1).min(self.w - 1), (y0 + 1).min(self.h - 1));
        let (tx, ty) = (fx - x0 as f32, fy - y0 as f32);
        let at = |x: usize, y: usize| self.cells[y * self.w + x];
        let lerp = |a: (f32, f32), b: (f32, f32), t: f32| (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
        lerp(lerp(at(x0, y0), at(x1, y0), tx), lerp(at(x0, y1), at(x1, y1), tx), ty)
    }
}

/// Renders the field into `canvas` (XRGB8888, little endian, `w`×`h` px at scale 1), with the
/// backdrop photo printed over the base when there is one, or a dot mode's cells in its place
/// (`scene`, when `u.scene` says one is on).
pub fn paint(u: &Uniforms, photo: Option<&crate::photo::Print>, scene: Option<&crate::scene::Grid>, canvas: &mut [u8], w: usize, h: usize) {
    let scene = scene.filter(|_| u.scene[1] > 0.5);
    let grid = Grid::new(u);
    let (dim, ice) = (u.misc[1], u.misc[2]);
    let paper = paper(u);
    // Colour in 0..255 floats per pixel, before dithering.
    let mut rgb = vec![[0f32; 3]; w * h];
    for y in 0..h {
        let t = ((y as f32 + 0.5) / h as f32).clamp(0.0, 1.0);
        for x in 0..w {
            let (l, share) = grid.sample(x as f32 + 0.5, y as f32 + 0.5);
            let px = &mut rgb[y * w + x];
            for c in 0..3 {
                if paper {
                    let base = PAPER_TOP[c] + (PAPER_BOTTOM[c] - PAPER_TOP[c]) * t;
                    let lit = base + (PAPER_LIGHT[c] - base) * (dim * l * 2.2).clamp(0.0, 1.0);
                    px[c] = lit + (PAPER_AGENT[c] - lit) * (share * l * ice * 0.5).clamp(0.0, 1.0);
                } else {
                    let base = TOP[c] + (BOTTOM[c] - TOP[c]) * t;
                    px[c] = base + dim * (l * POOL + share * l * ice * (ICE[c] - POOL));
                }
            }
            // The photo, as in field.wgsl: ink on paper, the light dot tone in the dark.
            let ink = crate::photo::ink_at(photo, x as f32 + 0.5, y as f32 + 0.5);
            if ink > 0.0 {
                let (to, k) = if paper { (PAPER_INK, crate::photo::INK[0]) } else { ([POOL; 3], crate::photo::INK[1]) };
                for c in 0..3 {
                    px[c] += (to[c] - px[c]) * ink * k;
                }
            }
            if let Some(g) = scene {
                let desk: [f32; 3] = std::array::from_fn(|c| {
                    let (top, bottom) = if paper { (PAPER_TOP[c], PAPER_BOTTOM[c]) } else { (TOP[c], BOTTOM[c]) };
                    (top + (bottom - top) * t) / 255.0
                });
                *px = scene_px(g, x as f32 + 0.5, y as f32 + 0.5, desk).map(|v| v * 255.0);
            }
        }
    }
    if scene.is_none() {
        dots(u, &grid, &mut rgb, w, h);
    }
    marks(u, &grid, &mut rgb, w, h);
    edge(u, &mut rgb, w, h);
    for (i, (px, out)) in rgb.iter().zip(canvas.as_chunks_mut::<4>().0).enumerate() {
        let d = (BAYER[(i / w % 4) * 4 + i % w % 4] + 0.5) / 16.0 - 0.5;
        let q = |v: f32| (v + d).round().clamp(0.0, 255.0) as u8;
        *out = [q(px[2]), q(px[1]), q(px[0]), 0xff];
    }
}

/// A dot mode's cell at device pixel (x, y) over `desk` (0..1) or the mode's own ground, as
/// field.wgsl `scene_dot`.
pub fn scene_px(g: &crate::scene::Grid, x: f32, y: f32, desk: [f32; 3]) -> [f32; 3] {
    use crate::scene::{Glyph, Shape, RING_R, RING_W};
    let desk = g.ground.unwrap_or(desk);
    let pitch = g.pitch as f32;
    let (qx, qy) = g.to_grid(x, y);
    let (cx, cy) = ((qx / pitch).floor(), (qy / pitch).floor());
    if cx < 0.0 || cy < 0.0 || cx >= g.cols as f32 || cy >= g.rows as f32 {
        return desk;
    }
    let cell = g.get(cx as u32, cy as u32);
    let (size, glyph) = crate::scene::unpack(cell);
    let (lx, ly) = (qx - (cx + 0.5) * pitch, qy - (cy + 0.5) * pitch);
    let cover = match glyph {
        Glyph::Dot => match g.shape {
            Shape::Square => {
                let r = 0.5 * pitch * size;
                1.0 - smoothstep(r - 0.5, r + 0.5, lx.abs().max(ly.abs()))
            }
            Shape::Ring => {
                let d = (lx * lx + ly * ly).sqrt();
                let outer = pitch * (RING_R[0] + RING_R[1] * size);
                let inner = outer - pitch * (RING_W[0] + RING_W[1] * size);
                (1.0 - smoothstep(outer - 0.5, outer + 0.5, d)) * smoothstep(inner - 0.5, inner + 0.5, d)
            }
            Shape::Diamond => {
                let r = pitch * size;
                1.0 - smoothstep(r - 0.7, r + 0.7, lx.abs() + ly.abs())
            }
            Shape::Round => {
                let r = 0.5 * pitch * size;
                1.0 - smoothstep(r - 0.6, r + 0.6, (lx * lx + ly * ly).sqrt())
            }
        },
        g => {
            const D: f32 = std::f32::consts::FRAC_1_SQRT_2;
            let (dir, half) = match g {
                Glyph::Slash => ((D, -D), D * pitch),
                Glyph::Backslash => ((D, D), D * pitch),
                _ => ((0.0, 1.0), 0.5 * pitch),
            };
            let along = (lx * dir.0 + ly * dir.1).abs();
            let across = (lx * dir.1 - ly * dir.0).abs();
            let w = (0.06 * pitch).max(0.5);
            (1.0 - smoothstep(w - 0.5, w + 0.5, across)) * (1.0 - smoothstep(half - 0.5, half + 0.5, along)) * size
        }
    };
    std::array::from_fn(|k| desk[k] + (cell[k] as f32 / 255.0 - desk[k]) * cover)
}

/// Grille dots over the composite: diameter 1.5 + √L, alpha 0.035 + 0.10·L, 0.75 px edge.
fn dots(u: &Uniforms, grid: &Grid, rgb: &mut [[f32; 3]], w: usize, h: usize) {
    if u.res[3] <= 0.0 {
        return;
    }
    let floor_row = (u.misc[3] >= 0.0).then(|| (u.misc[3] / PITCH).floor() as i64);
    let rows = (h as f32 / PITCH).ceil() as i64;
    let cols = (w as f32 / PITCH).ceil() as i64;
    for row in 0..rows {
        if floor_row.is_some_and(|r| r != row) {
            continue;
        }
        for col in 0..cols {
            let c = ((col as f32 + 0.5) * PITCH, (row as f32 + 0.5) * PITCH);
            let (l, _) = grid.sample(c.0, c.1);
            let r = 0.5 * (1.5 + l.sqrt());
            let a = ((0.035 + 0.10 * l) * u.misc[1]).clamp(0.0, 1.0);
            let (x0, x1) = ((c.0 - r - 1.0).max(0.0) as usize, ((c.0 + r + 1.0) as usize).min(w - 1));
            let (y0, y1) = ((c.1 - r - 1.0).max(0.0) as usize, ((c.1 + r + 1.0) as usize).min(h - 1));
            for y in y0..=y1 {
                for x in x0..=x1 {
                    let d = ((x as f32 + 0.5 - c.0).powi(2) + (y as f32 + 0.5 - c.1).powi(2)).sqrt();
                    let cover = 1.0 - smoothstep(r - 0.375, r + 0.375, d);
                    if cover > 0.0 {
                        print(&mut rgb[y * w + x], paper(u), a * cover, PAPER_DOT_INK);
                    }
                }
            }
        }
    }
}

/// Crop marks over the composite: a 1 px `+` with 3 px arms on every gutter crossing of the
/// shell's grid, lit by the field at its centre and by the focus glow.
fn marks(u: &Uniforms, grid: &Grid, rgb: &mut [[f32; 3]], w: usize, h: usize) {
    let [x0, y0, dx, dy] = u.grid;
    let [cols, top, edit, glow] = u.marks;
    if cols <= 0.0 || u.misc[3] >= 0.0 {
        return;
    }
    let rest = if edit > 0.5 { MARK_EDIT } else { MARK_REST };
    let rows = ((h as f32 - y0) / dy).ceil().max(0.0) as i64;
    for row in 0..=rows {
        let cy = (y0 + row as f32 * dy + 0.5).floor();
        if cy < top || cy >= h as f32 {
            continue;
        }
        for col in 0..=cols as i64 {
            let cx = (x0 + col as f32 * dx + 0.5).floor();
            let (l, _) = grid.sample(cx + 0.5, cy + 0.5);
            let lit = glow * focus_near(u, cx + 0.5, cy + 0.5);
            let arm = MARK_ARM + i64::from(lit > 0.5);
            let a = ((rest + 0.45 * l + 0.22 * lit).min(0.6) * u.misc[1]).clamp(0.0, 1.0);
            let (cx, cy) = (cx as i64, cy as i64);
            let horizontal = (-arm..=arm).map(|d| (cx + d, cy));
            let vertical = (-arm..=arm).filter(|d| *d != 0).map(|d| (cx, cy + d));
            for (x, y) in horizontal.chain(vertical) {
                if (0..w as i64).contains(&x) && (0..h as i64).contains(&y) {
                    print(&mut rgb[y as usize * w + x as usize], paper(u), a, 0.9);
                }
            }
        }
    }
}

/// The edge light over everything: a core and a halo per screen edge, summed (field.wgsl `edge_glow`).
fn edge(u: &Uniforms, rgb: &mut [[f32; 3]], w: usize, h: usize) {
    let light = [u.edge[0], u.edge[1], u.edge[2]];
    if light.iter().all(|c| *c <= 0.0) {
        return;
    }
    let glow = |d: f32| 0.55 * (-d / EDGE_CORE).exp() + 0.45 * (-d / EDGE_HALO).exp();
    // Per column and per row once; a pixel sums its two.
    let gx: Vec<f32> = (0..w).map(|x| glow(x as f32 + 0.5) + glow(w as f32 - x as f32 - 0.5)).collect();
    let gy: Vec<f32> = (0..h).map(|y| glow(y as f32 + 0.5) + glow(h as f32 - y as f32 - 0.5)).collect();
    let near = |i: usize, n: usize| (i as f32 + 0.5).min(n as f32 - i as f32 - 0.5) <= EDGE_REACH;
    for y in 0..h {
        let row_near = near(y, h);
        for x in 0..w {
            if !row_near && !near(x, w) {
                continue;
            }
            let g = gx[x] + gy[y];
            if paper(u) {
                // Ink on paper: multiply toward the light's hue.
                let s = light.iter().copied().fold(0.0, f32::max);
                for (v, c) in rgb[y * w + x].iter_mut().zip(light) {
                    *v *= 1.0 - (g * (s - c) * 1.4).clamp(0.0, 0.6);
                }
            } else {
                for (v, c) in rgb[y * w + x].iter_mut().zip(light) {
                    *v += 255.0 * c * g;
                }
            }
        }
    }
}

/// The light theme (Uniforms.edge[3], as in field.wgsl).
fn paper(u: &Uniforms) -> bool {
    u.edge[3] > 0.5
}

/// One dot or mark pixel at strength `a`: light added on the dark field, ink printed on paper (`ink`
/// scales it there, as in field.wgsl).
fn print(px: &mut [f32; 3], paper: bool, a: f32, ink: f32) {
    if paper {
        let k = (a * ink).clamp(0.0, 1.0);
        for (v, i) in px.iter_mut().zip(PAPER_INK) {
            *v += (i - *v) * k;
        }
    } else {
        for v in px.iter_mut() {
            *v += (255.0 - *v) * a;
        }
    }
}

fn focus_near(u: &Uniforms, x: f32, y: f32) -> f32 {
    let [x0, y0, x1, y1] = u.focus;
    let q = ((x0 - x).max(x - x1).max(0.0), (y0 - y).max(y - y1).max(0.0));
    1.0 - smoothstep(8.0, 40.0, (q.0 * q.0 + q.1 * q.1).sqrt())
}

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

// ---- The field on the CPU; mirrors field.wgsl -------------------------------------------

/// Upper bound on summed pool light, so the composite peak stays ≤ 0.25 (§3.4).
const L_MAX: f32 = 0.28;

fn hash(x: f32, y: f32) -> f32 {
    let s = (x * 127.1 + y * 311.7).sin() * 43758.547;
    s - s.floor()
}

fn noise(x: f32, y: f32) -> f32 {
    let (ix, iy) = (x.floor(), y.floor());
    let (fx, fy) = (x - ix, y - iy);
    let (ux, uy) = (fx * fx * (3.0 - 2.0 * fx), fy * fy * (3.0 - 2.0 * fy));
    let a = hash(ix, iy);
    let b = hash(ix + 1.0, iy);
    let c = hash(ix, iy + 1.0);
    let d = hash(ix + 1.0, iy + 1.0);
    a + (b - a) * ux + (c - a) * uy + (a - b - c + d) * ux * uy
}

fn fbm2(x: f32, y: f32) -> f32 {
    0.65 * noise(x, y) + 0.35 * noise(x * 2.03 + 7.1, y * 2.03 + 3.4)
}

/// (L, P4 share of L) at logical point (x, y), from packed uniforms.
fn light_at(u: &Uniforms, x: f32, y: f32) -> (f32, f32) {
    let mut l = 0.0;
    let mut p4 = 0.0;
    for i in 0..4 {
        let [cx, cy, sx, sy] = u.pools[i];
        let (dx, dy) = ((x - cx) / sx, (y - cy) / sy);
        let g = u.alpha[i] * (-(dx * dx + dy * dy)).exp();
        l += g;
        if i == 3 {
            p4 = g;
        }
    }
    let t = u.misc[0];
    let (ux, uy) = (x / u.res[1], y / u.res[1]);
    let wx = 0.6 * (noise(ux * 0.7 + t * 0.013, uy * 0.7) - 0.5);
    let wy = 0.6 * (noise(ux * 0.7 + 5.2, uy * 0.7 + t * 0.011) - 0.5);
    let m = 1.0 + 0.12 * (fbm2(ux * 1.1 + wx + t * 0.007, uy * 1.1 + wy) - 0.5);
    let share = if l > 1e-5 { p4 / l } else { 0.0 };
    (l * m, share)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::params::Field;
    use crate::tier::Tier;

    #[test]
    fn idle_peak_light_stays_under_the_cap() {
        let mut f = Field::new(Tier::Still);
        f.resize(1920.0, 1080.0);
        let u = f.uniforms(0.0, 1.0);
        let mut peak: f32 = 0.0;
        for y in (0..1080).step_by(12) {
            for x in (0..1920).step_by(12) {
                peak = peak.max(light_at(&u, x as f32, y as f32).0);
            }
        }
        assert!(peak < L_MAX, "peak {peak}");
    }

    #[test]
    fn still_frame_is_achromatic_at_idle() {
        let mut f = Field::new(Tier::Still);
        f.resize(480.0, 270.0);
        let u = f.uniforms(0.0, 1.0);
        let mut canvas = vec![0u8; 480 * 270 * 4];
        paint(&u, None, None, &mut canvas, 480, 270);
        let worst = canvas
            .chunks_exact(4)
            .map(|px| (px[2] as i32 - px[1] as i32).abs().max((px[1] as i32 - px[0] as i32).abs()))
            .max();
        assert!(worst.unwrap() <= 2, "channel spread {worst:?}");
    }

    #[test]
    fn the_photo_prints_in_ink_on_its_dots_only() {
        let mut f = Field::new(Tier::Still).with_paper(true);
        f.resize(480.0, 270.0);
        let u = f.uniforms(0.0, 1.0);
        // Black left half, white right half.
        let lum: Vec<u8> = (0..480 * 270).map(|i| if i % 480 < 240 { 0 } else { 255 }).collect();
        let (dw, dh) = crate::photo::dots((480.0, 270.0));
        let print = crate::photo::print(&lum, 480, 270, dw, dh, false);
        let (mut bare, mut printed) = (vec![0u8; 480 * 270 * 4], vec![0u8; 480 * 270 * 4]);
        paint(&u, None, None, &mut bare, 480, 270);
        paint(&u, Some(&print), None, &mut printed, 480, 270);
        let g = |c: &[u8], x: usize, y: usize| c[(y * 480 + x) * 4 + 1] as i32;
        // Away from the grille dots: darker on the black half, untouched on the white one.
        assert!(g(&printed, 100, 101) < g(&bare, 100, 101) - 20, "{} vs {}", g(&printed, 100, 101), g(&bare, 100, 101));
        assert_eq!(g(&printed, 400, 101), g(&bare, 400, 101));
    }

    #[test]
    fn marks_sit_on_the_shells_pixels() {
        use crate::ipc::{ClientMsg, Grid};
        let mut f = Field::new(Tier::Still);
        f.resize(480.0, 270.0);
        let grid = Grid { x: 20.6, y: 49.4, dx: 100.0, dy: 90.0, cols: 4, top: 60.0, edit: false };
        f.apply(&ClientMsg::Grid(grid), 0.0);
        let mut canvas = vec![0u8; 480 * 270 * 4];
        paint(&f.uniforms(0.0, 1.0), None, None, &mut canvas, 480, 270);
        let g = |x: usize, y: usize| canvas[(y * 480 + x) * 4 + 1];
        // Row 0 (y 49) is above the top limit; row 1 is at y 139, the first column at x 21.
        assert!(g(21, 139) > g(21, 134) + 10, "centre {} vs off {}", g(21, 139), g(21, 134));
        assert!(g(24, 139) > g(26, 139) + 10, "arm end {} vs past it {}", g(24, 139), g(26, 139));
        assert!(g(21, 49) < g(21, 139), "no mark above the top limit");
        assert!(g(521 - 100, 139) > g(421, 134) + 10, "column 4 exists");
    }
}
