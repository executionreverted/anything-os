//! Pattern: the agent's illustration primitive. Deterministic grayscale dots or lines.
//!   {"type":"Pattern","props":{"kind":"halftone|hatch|dotfield|rings","seed":7,"density":0.5,
//!    "focus":[0.3,0.6],"reach":0.8}}
//! `focus` is where the pattern is strongest (0..1 of the box), `reach` how far it reaches (0..1 of
//! the diagonal). `rings` is static and concentric: a composition element, never animated. Its
//! rings stay whole: `reach` sizes the outer ring (0..1 of the largest that fits the box).
use crate::paint;
use crate::props;
use crate::render::Ren;
use crate::GenuiHost;
use gpui::{canvas, prelude::*, px, AnyElement};
use serde_json::Value;

/// Upper bound on marks per pattern, so a full-slide pattern stays cheap to paint on the CPU.
pub const MAX_MARKS: usize = 3000;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Halftone,
    Hatch,
    Dotfield,
    Rings,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Spec {
    pub kind: Kind,
    pub seed: u64,
    pub density: f32,
    pub focus: (f32, f32),
    pub span: f32,
}

impl Spec {
    pub fn from_el(el: &Value) -> Self {
        let kind = match props::s(el, "kind") {
            "hatch" => Kind::Hatch,
            "dotfield" => Kind::Dotfield,
            "rings" => Kind::Rings,
            _ => Kind::Halftone,
        };
        let focus = props::items(el, "focus");
        let f = |i: usize, d: f32| focus.get(i).and_then(props::as_num).map_or(d, |v| v as f32).clamp(0.0, 1.0);
        Self {
            kind,
            seed: props::num(el, "seed").map_or(1, |s| s as u64),
            density: props::num(el, "density").map_or(0.5, |d| d as f32).clamp(0.0, 1.0),
            focus: (f(0, 0.5), f(1, 0.5)),
            span: props::num(el, "reach").map_or(0.8, |s| s as f32).clamp(0.05, 2.0),
        }
    }
}

/// One drawn mark; `a` is its ink strength (0..1).
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mark {
    Dot { x: f32, y: f32, d: f32, a: f32 },
    Line { x1: f32, y1: f32, x2: f32, y2: f32, a: f32 },
    Ring { x: f32, y: f32, r: f32, a: f32 },
}

/// A small deterministic generator (xorshift64*), so the same seed draws the same picture.
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    fn next(&mut self) -> f32 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        (self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 40) as f32 / (1u64 << 24) as f32
    }
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// The marks of a pattern in a w × h box.
pub fn marks(p: &Spec, w: f32, h: f32) -> Vec<Mark> {
    if w < 1.0 || h < 1.0 {
        return Vec::new();
    }
    let diag = (w * w + h * h).sqrt();
    let (fx, fy) = (p.focus.0 * w, p.focus.1 * h);
    // Strength at a point: 1 at the focus, 0 at `span` of the diagonal away.
    let strength = |x: f32, y: f32| (1.0 - ((x - fx).powi(2) + (y - fy).powi(2)).sqrt() / (p.span * diag)).clamp(0.0, 1.0);
    let mut rng = Rng::new(p.seed);
    let mut out = Vec::new();
    match p.kind {
        Kind::Halftone => {
            let pitch = lerp(16.0, 7.0, p.density).max((w * h / MAX_MARKS as f32).sqrt());
            let (cols, rows) = ((w / pitch) as usize, (h / pitch) as usize);
            let (ox, oy) = ((w - cols as f32 * pitch) / 2.0 + pitch / 2.0, (h - rows as f32 * pitch) / 2.0 + pitch / 2.0);
            for j in 0..rows {
                for i in 0..cols {
                    let (x, y) = (ox + i as f32 * pitch, oy + j as f32 * pitch);
                    let jitter = 1.0 + 0.2 * (rng.next() - 0.5);
                    let d = pitch * 0.9 * strength(x, y).powf(0.8) * jitter;
                    if d >= 0.8 {
                        out.push(Mark::Dot { x, y, d: d.min(pitch * 0.95), a: 1.0 });
                    }
                }
            }
        }
        Kind::Dotfield => {
            let n = ((p.density * w * h / 60.0) as usize).min(MAX_MARKS);
            for _ in 0..n {
                let (x, y, keep, size) = (rng.next() * w, rng.next() * h, rng.next(), rng.next());
                let s = strength(x, y);
                if keep < 0.1 + 0.9 * s {
                    out.push(Mark::Dot { x, y, d: 1.0 + 1.5 * size, a: 0.35 + 0.65 * s });
                }
            }
        }
        Kind::Hatch => {
            // 45° lines, cut into short segments so the ink can fade with distance from the focus.
            let spacing = lerp(18.0, 5.0, p.density);
            let seg = 24.0;
            let mut c = -h + (rng.next() * spacing);
            while c < w && out.len() < MAX_MARKS {
                // The line x - y = c, clipped to the box.
                let (x0, y0) = if c >= 0.0 { (c, 0.0) } else { (0.0, -c) };
                let len = ((w - x0).min(h - y0)).max(0.0) * std::f32::consts::SQRT_2;
                let steps = (len / seg).ceil() as usize;
                for k in 0..steps {
                    let t0 = k as f32 * seg / std::f32::consts::SQRT_2;
                    let t1 = ((k + 1) as f32 * seg / std::f32::consts::SQRT_2).min(len / std::f32::consts::SQRT_2);
                    let a = strength(x0 + (t0 + t1) / 2.0, y0 + (t0 + t1) / 2.0);
                    if a >= 0.08 {
                        out.push(Mark::Line { x1: x0 + t0, y1: y0 + t0, x2: x0 + t1, y2: y0 + t1, a });
                    }
                }
                c += spacing;
            }
        }
        Kind::Rings => {
            // Whole rings around one centre: the outer ring fits the box (`reach` of the largest
            // radius that fits), and the centre moves in from the focus as far as that needs.
            let max_r = p.span.min(1.0) * (w.min(h) / 2.0 - 1.0);
            let (cx, cy) = (fx.clamp(max_r, w - max_r), fy.clamp(max_r, h - max_r));
            let spacing = (max_r / lerp(3.0, 12.0, p.density).round()).max(3.0);
            let mut r = spacing;
            while r <= max_r + 0.01 && out.len() < MAX_MARKS {
                // The seed leaves a few rings out, so different seeds compose differently.
                if rng.next() > 0.18 {
                    out.push(Mark::Ring { x: cx, y: cy, r, a: (1.0 - r / max_r).max(0.2) });
                }
                r += spacing;
            }
        }
    }
    out
}

/// Line strengths are quantised to this many levels, one path per level.
const LINE_LEVELS: usize = 4;

impl<H: GenuiHost> Ren<'_, H> {
    pub(crate) fn pattern(&self, el: &Value) -> AnyElement {
        let spec = Spec::from_el(el);
        let ink = self.pal().fg;
        canvas(
            |_, _, _| (),
            move |b, (), window, _| {
                let (w, h) = (paint::width(&b), paint::height(&b));
                let marks = marks(&spec, w, h);
                let mut levels: Vec<Vec<Vec<(f32, f32)>>> = vec![Vec::new(); LINE_LEVELS];
                for m in &marks {
                    match *m {
                        Mark::Dot { x, y, d, a } => paint::dot(window, &b, x, y, d, paint::alpha(ink, a)),
                        Mark::Line { x1, y1, x2, y2, a } => {
                            let level = ((a * LINE_LEVELS as f32).ceil() as usize).clamp(1, LINE_LEVELS) - 1;
                            levels[level].push(vec![(x1, y1), (x2, y2)]);
                        }
                        Mark::Ring { x, y, r, a } => paint::arc(window, &b, (x, y), r, 0.0, 360.0, 1.0, paint::alpha(ink, a)),
                    }
                }
                for (i, lines) in levels.iter().enumerate() {
                    let a = (i + 1) as f32 / LINE_LEVELS as f32;
                    paint::polylines(window, &b, lines, 1.0, paint::alpha(ink, a));
                }
            },
        )
        .w_full()
        .h(px(self.visual_h(el, 200.0)))
        .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn spec(kind: &str) -> Spec {
        Spec::from_el(&json!({ "type": "Pattern", "props": { "kind": kind, "seed": 7, "density": 0.6, "focus": [0.3, 0.6] } }))
    }

    #[test]
    fn deterministic_per_seed() {
        for k in ["halftone", "hatch", "dotfield", "rings"] {
            let a = marks(&spec(k), 400.0, 200.0);
            assert_eq!(a, marks(&spec(k), 400.0, 200.0), "{k}");
            assert!(!a.is_empty(), "{k}");
        }
        let mut other = spec("dotfield");
        other.seed = 8;
        assert_ne!(marks(&spec("dotfield"), 400.0, 200.0), marks(&other, 400.0, 200.0));
    }

    #[test]
    fn bounded_on_a_full_slide() {
        for k in ["halftone", "hatch", "dotfield", "rings"] {
            let mut s = spec(k);
            s.density = 1.0;
            assert!(marks(&s, 1440.0, 810.0).len() <= MAX_MARKS + 64, "{k}");
        }
    }

    #[test]
    fn marks_stay_in_the_box() {
        for m in marks(&spec("hatch"), 300.0, 120.0) {
            if let Mark::Line { x1, y1, x2, y2, .. } = m {
                assert!((-0.01..=300.01).contains(&x1) && (-0.01..=300.01).contains(&x2));
                assert!((-0.01..=120.01).contains(&y1) && (-0.01..=120.01).contains(&y2));
            }
        }
    }

    #[test]
    fn rings_are_whole_and_concentric() {
        // A short, wide tile body with the focus near a corner and a reach past the box.
        let mut s = spec("rings");
        s.focus = (0.05, 0.9);
        s.span = 2.0;
        for (w, h) in [(250.0, 76.0), (554.0, 76.0), (250.0, 258.0)] {
            let rings: Vec<(f32, f32, f32)> =
                marks(&s, w, h).into_iter().filter_map(|m| if let Mark::Ring { x, y, r, .. } = m { Some((x, y, r)) } else { None }).collect();
            assert!(rings.len() >= 3, "{w}x{h}: {}", rings.len());
            let (cx, cy, _) = rings[0];
            for (x, y, r) in rings {
                assert_eq!((x, y), (cx, cy), "{w}x{h}: one centre");
                assert!(x - r >= 0.0 && x + r <= w && y - r >= 0.0 && y + r <= h, "{w}x{h}: ring {r} at ({x}, {y}) leaves the box");
            }
        }
    }
}
