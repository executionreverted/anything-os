//! The prism as an overlay: what the effect adds over an element when its pixels are out of reach.
//!
//! A GPUI surface cannot read back what it drew, and a Hyprland window's pixels belong to its client.
//! So the shell draws only the part of the effect that is light of its own: the dither dots of the
//! ring, the charge and the edge outline (as quads), and the channel split as a red and a blue outline
//! pulled apart along the element's edge. Over black this is exactly the reference: a dot here is the
//! colour `render` gives the centre of that cell on a black input (a test holds the two together).
//!
//! - `Region::Edge(band)` keeps the dots within `band` px of the element's edge: a window's content
//!   stays readable, only its border shimmers. Only the cells in the band are visited, so a full-screen
//!   window costs its perimeter, not its area.
//! - `Motion::Dissolve` plays the effect backwards over a field of dots that thins out in the dither's
//!   order: the element seems to come apart into dots that go out. It ends fully transparent.
//! - `lean` is the Lean tier's cut: one ring of dots, no split, no outline, over in `LEAN_S`.

use crate::color::bayer4;
use crate::prism::{palette, Frame, Prism};

/// The Lean tier's whole effect, in seconds.
pub const LEAN_S: f32 = 0.28;
/// A dissolve's field of dots at its start (dither energy).
const DISSOLVE_FILL: f32 = 0.9;

/// One dot: its square in element px (top left, side), its colour (sRGB 0..1) and its opacity.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Dot {
    pub x: f32,
    pub y: f32,
    pub size: f32,
    pub rgb: [f32; 3],
    pub a: f32,
}

/// Which cells may carry dots.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Region {
    /// The whole element.
    Full,
    /// Cells whose centre lies within this many px of the element's edge.
    Edge(f32),
}

/// Which way the effect runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Motion {
    Forward,
    /// Backwards, over a field of dots that thins out to nothing.
    Dissolve,
}

/// The channel split along the element's edge: red pulled `split` px outward, blue as far inward,
/// both at opacity `a`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fringe {
    pub split: f32,
    pub a: f32,
}

/// One cue's effect as the shell plays it.
#[derive(Clone, Debug, PartialEq)]
pub struct Overlay {
    pub prism: Prism,
    pub motion: Motion,
    pub region: Region,
}

fn smooth(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

impl Overlay {
    pub fn new(prism: Prism, motion: Motion, region: Region) -> Self {
        Self { prism, motion, region }
    }

    /// The effect has run its course at `t` (never for a loop).
    pub fn done(&self, t: f32) -> bool {
        self.prism.done(t)
    }

    /// The prism's time for wall time `t`, the dissolve's field of dots and the envelope everything is
    /// multiplied by (a dissolve falls to 0 at its end).
    fn clock(&self, t: f32) -> (f32, f32, f32) {
        match self.motion {
            Motion::Forward => (t, 0.0, 1.0),
            Motion::Dissolve => {
                let len = self.prism.length.max(1e-3);
                let u = (t / len).clamp(0.0, 1.0);
                ((len - t).max(0.0), DISSOLVE_FILL * (1.0 - u) * (1.0 - u), 1.0 - u)
            }
        }
    }

    /// The dots of frame `t` on a `w` × `h` element, appended to `out` (cleared first).
    pub fn dots(&self, w: f32, h: f32, t: f32, out: &mut Vec<Dot>) {
        out.clear();
        let p = &self.prism;
        if self.done(t) || w < 1.0 || h < 1.0 || p.intensity <= 0.0 {
            return;
        }
        let (pt, fill, env) = self.clock(t);
        if env <= 0.0 {
            return;
        }
        let f = Frame::new(p, pt, w, h);
        let s = p.scale;
        let cell = (p.cell * s).max(1.0);
        let side = (2.0 * p.dot * cell).max(1.0);
        let (nx, ny) = ((w / cell).floor() as i64, (h / cell).floor() as i64);
        // The band in whole cells (every cell when the band covers the element).
        let k = match self.region {
            Region::Full => i64::MAX,
            Region::Edge(b) => (b / cell).ceil().max(1.0) as i64,
        };
        let mut cell_at = |cx: i64, cy: i64| {
            let (pcx, pcy) = ((cx as f32 + 0.5) * cell, (cy as f32 + 0.5) * cell);
            let (e, behind) = f.energy(pcx, pcy);
            let e = (e + fill) * env;
            if e <= 0.0 {
                return;
            }
            let q = (((e * p.levels + bayer4(cx, cy)).floor()) / p.levels).clamp(0.0, 1.0);
            if q <= 0.0 {
                return;
            }
            let u = p.pal_depth * (behind.max(0.0) / (2.0 * p.band * s)).clamp(0.0, 1.0) + p.pal_x * pcx / w;
            let col = palette(&p.palette, u);
            let peak = col[0].max(col[1]).max(col[2]).max(1e-3);
            let a = q * smooth(0.0, p.mix_e, e);
            if a > 0.0 {
                out.push(Dot { x: pcx - side / 2.0, y: pcy - side / 2.0, size: side, rgb: col.map(|c| c / peak), a });
            }
        };
        for cy in 0..ny {
            if cy < k || cy >= ny - k || 2 * k >= nx {
                for cx in 0..nx {
                    cell_at(cx, cy);
                }
            } else {
                for cx in (0..k).chain(nx - k..nx) {
                    cell_at(cx, cy);
                }
            }
        }
    }

    /// The split outline at `t`, None when it does not show.
    pub fn fringe(&self, t: f32) -> Option<Fringe> {
        let p = &self.prism;
        if self.done(t) || p.chroma <= 0.0 || p.edge_e <= 0.0 {
            return None;
        }
        let (pt, _, env) = self.clock(t);
        let pt = p.local_t(pt);
        let shown = smooth(p.edge_at, p.edge_at + 0.3, pt) * (-(pt - p.edge_hold).max(0.0) / p.edge_decay.max(1e-4)).exp();
        let a = (p.edge_e * shown * p.intensity * env).min(1.0);
        let split = (1.5 * p.ripple + p.curves(pt).pull.abs()) * p.chroma * p.scale * p.intensity;
        (a >= 0.02 && split >= 0.5).then_some(Fringe { split, a })
    }
}

/// The Lean tier's cut of `p` on a `w` × `h` element: one ring of dots from the same origin that
/// reaches the farthest corner, no split, no outline, no swap, over within `LEAN_S`.
pub fn lean(p: &Prism, w: f32, h: f32) -> Prism {
    let o = [p.origin[0] * w, p.origin[1] * h];
    let far = [(0.0, 0.0), (w, 0.0), (0.0, h), (w, h)].iter().map(|(x, y)| (x - o[0]).hypot(y - o[1])).fold(0.0f32, f32::max);
    Prism {
        period: 0.0,
        length: LEAN_S,
        intensity: p.intensity.min(1.0),
        release: 0.0,
        charge_r: 0.0,
        charge_e: 0.0,
        pull: 0.0,
        ripple: 0.0,
        chroma: 0.0,
        ring_v: far / (LEAN_S * 0.8) / p.scale.max(1e-3),
        ring_acc: 0.0,
        band: p.band.min(30.0),
        hole: 0.0,
        swap_lag: 0.0,
        swap_w: 0.0,
        reveal: 0.0,
        tail_at: LEAN_S * 0.5,
        tail: LEAN_S * 0.2,
        edge_e: 0.0,
        levels: 1.0,
        ..p.clone()
    }
}

/// Five palette stops from one token colour (sRGB 0..1): two tints toward white, the colour, two
/// shades toward black. The cue's whole palette is its token's.
pub fn tint(base: [f32; 3]) -> [[f32; 3]; 5] {
    let mix = |to: f32, k: f32| base.map(|c| c + (to - c) * k);
    [mix(1.0, 0.55), mix(1.0, 0.28), base, mix(0.0, 0.2), mix(0.0, 0.42)]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prism::{render, Image, Preset};

    fn at_scale_one(p: Preset) -> Prism {
        Prism { scale: 1.0, ..Prism::preset(p) }
    }

    fn count(o: &Overlay, w: f32, h: f32, t: f32) -> usize {
        let mut v = Vec::new();
        o.dots(w, h, t, &mut v);
        v.len()
    }

    #[test]
    fn over_black_the_dots_are_the_reference() {
        // A dot is the colour the CPU reference gives its cell's centre on a black input, and a cell
        // without a dot stays black there.
        let (w, h) = (160u32, 96u32);
        let black = Image::filled(w, h, [0, 0, 0, 255]);
        for preset in [Preset::Focus, Preset::Error, Preset::Arrival, Preset::Speaking] {
            let p = at_scale_one(preset);
            let o = Overlay::new(p.clone(), Motion::Forward, Region::Full);
            for t in [0.05, 0.15, 0.3, 0.5] {
                let frame = render(&p, &black, &black, t);
                let mut dots = Vec::new();
                o.dots(w as f32, h as f32, t, &mut dots);
                let cell = p.cell as u32;
                for cy in 0..h / cell {
                    for cx in 0..w / cell {
                        let (x, y) = (cx * cell + cell / 2, cy * cell + cell / 2);
                        let px = frame.px[(y * w + x) as usize];
                        let dot = dots.iter().find(|d| (d.x + d.size / 2.0 - x as f32).abs() < 0.01 && (d.y + d.size / 2.0 - y as f32).abs() < 0.01);
                        let want = dot.map_or([0.0; 3], |d| d.rgb.map(|c| c * d.a));
                        for k in 0..3 {
                            let diff = (px[k] as f32 / 255.0 - want[k]).abs();
                            assert!(diff < 2.5 / 255.0, "{preset:?} t {t} cell ({cx},{cy}) ch {k}: ref {px:?} dot {dot:?}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_dissolve_ends_fully_transparent() {
        let o = Overlay::new(at_scale_one(Preset::Focus), Motion::Dissolve, Region::Full);
        let len = o.prism.length;
        // It starts as a dense field of dots and thins out to none.
        let n: Vec<usize> = [0.0, 0.25, 0.5, 0.75, 0.95].iter().map(|u| count(&o, 240.0, 160.0, u * len)).collect();
        assert!(n[0] > 500, "dense at the start: {n:?}");
        assert!(n.windows(2).all(|p| p[1] <= p[0]), "thinning: {n:?}");
        for t in [len * 0.999, len, len + 0.5] {
            let mut dots = Vec::new();
            o.dots(240.0, 160.0, t, &mut dots);
            assert!(dots.iter().all(|d| d.a == 0.0), "transparent at {t}: {}", dots.len());
            assert!(dots.is_empty());
        }
        assert!(o.fringe(len).is_none());
        // Even a dissolve of a split preset has no split left at the end.
        let e = Overlay::new(at_scale_one(Preset::Error), Motion::Dissolve, Region::Full);
        assert!(e.fringe(e.prism.length).is_none());
        assert_eq!(count(&e, 240.0, 160.0, e.prism.length), 0);
    }

    #[test]
    fn the_edge_band_keeps_the_middle_clear_and_matches_the_full_region_there() {
        let p = at_scale_one(Preset::Focus);
        let full = Overlay::new(p.clone(), Motion::Forward, Region::Full);
        let edge = Overlay::new(p, Motion::Forward, Region::Edge(16.0));
        let (w, h) = (800.0, 500.0);
        for t in [0.1, 0.3, 0.5] {
            let (mut a, mut b) = (Vec::new(), Vec::new());
            full.dots(w, h, t, &mut a);
            edge.dots(w, h, t, &mut b);
            for d in &b {
                let (cx, cy) = (d.x + d.size / 2.0, d.y + d.size / 2.0);
                assert!(cx.min(cy).min(w - cx).min(h - cy) <= 16.0 + 4.0, "{d:?}");
            }
            let banded: Vec<&Dot> = a.iter().filter(|d| {
                let (cx, cy) = (d.x + d.size / 2.0, d.y + d.size / 2.0);
                cx.min(cy).min(w - cx).min(h - cy) <= 16.0
            }).collect();
            assert_eq!(banded.len(), b.len(), "t {t}");
        }
    }

    #[test]
    fn lean_is_one_short_ring() {
        for preset in Preset::ALL {
            let p = at_scale_one(preset);
            let l = lean(&p, 400.0, 240.0);
            assert!(l.length < 0.3 && l.period == 0.0, "{preset:?}");
            let o = Overlay::new(l, Motion::Forward, Region::Full);
            assert!(o.fringe(0.1).is_none(), "{preset:?}: no split on Lean");
            assert!(o.done(LEAN_S) && count(&o, 400.0, 240.0, LEAN_S) == 0, "{preset:?}");
            // The ring gets across the element before the end.
            let front = o.prism.curves(LEAN_S * 0.8).front.unwrap();
            let far = (400.0f32).hypot(240.0);
            assert!(front >= far * 0.5, "{preset:?}: {front}");
            assert!(count(&o, 400.0, 240.0, 0.1) > 0, "{preset:?}: it shows");
        }
    }

    #[test]
    fn split_presets_fringe_and_calm_ones_do_not() {
        let e = Overlay::new(at_scale_one(Preset::Error), Motion::Forward, Region::Full);
        let f = (0..45).filter_map(|i| e.fringe(i as f32 * 0.01)).map(|f| f.split).fold(0.0f32, f32::max);
        assert!(f > 4.0, "the error splits hard: {f}");
        let s = Overlay::new(at_scale_one(Preset::Speaking), Motion::Forward, Region::Full);
        assert!((0..40).all(|i| s.fringe(i as f32 * 0.04).is_none()), "speaking has no outline");
    }

    #[test]
    fn tints_keep_the_token() {
        let t = tint([0.36, 0.51, 1.0]);
        assert_eq!(t[2], [0.36, 0.51, 1.0]);
        assert!(t[0].iter().zip(t[2]).all(|(a, b)| *a >= b) && t[4].iter().zip(t[2]).all(|(a, b)| *a <= b));
    }

    /// Cost per frame on this machine (one core): `cargo test --release -- --ignored --nocapture cost`.
    #[test]
    #[ignore]
    fn cost() {
        use std::time::Instant;
        let cases: [(&str, Preset, f32, f32, Region); 6] = [
            ("tile 360x240 full", Preset::Arrival, 360.0, 240.0, Region::Full),
            ("toast 520x64 full", Preset::Arrival, 520.0, 64.0, Region::Full),
            ("bubble 300x80 speaking", Preset::Speaking, 300.0, 80.0, Region::Full),
            ("window 1200x800 edge 24", Preset::Focus, 1200.0, 800.0, Region::Edge(24.0)),
            ("window 1920x1080 edge 24", Preset::Focus, 1920.0, 1080.0, Region::Edge(24.0)),
            ("desktop 1920x1080 full", Preset::Arrival, 1920.0, 1080.0, Region::Full),
        ];
        for (name, preset, w, h, region) in cases {
            for (tier, p) in [("full", at_scale_one(preset)), ("lean", lean(&at_scale_one(preset), w, h))] {
                let o = Overlay::new(p, Motion::Forward, region);
                let len = if o.prism.length.is_finite() { o.prism.length } else { 1.6 };
                let frames = 60;
                let mut v = Vec::with_capacity(4096);
                let (mut most, mut sum) = (0usize, 0usize);
                let t0 = Instant::now();
                for i in 0..frames {
                    o.dots(w, h, len * i as f32 / frames as f32, &mut v);
                    most = most.max(v.len());
                    sum += v.len();
                }
                let per = t0.elapsed().as_secs_f64() * 1e6 / frames as f64;
                println!("{name:28} {tier}: {per:8.1} us/frame, dots mean {:6} max {:6}", sum / frames, most);
            }
        }
    }
}
