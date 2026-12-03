//! Motion core: named spring presets over `gpui::SpringConfig`, a spring that keeps its velocity
//! when retargeted, a five-spring rect, a frame clock and the `Animated` trait every moving
//! surface implements.
//!
//! GEOMETRY SPRINGS, CONTENT STEPS, INPUT IS INSTANT. Springs move rects, the island, detail,
//! menus and the plate; content steps; hover and press colour never animate.
//!
//! The integrator is gpui's analytic propagator, so a step is exact for any dt: 30 Hz and 60 Hz
//! land on the same curve, and an idle surface costs nothing because `step` reports rest.
//!
//! Hyprland: the `spring` curve in hyprland.lua (mass 1, stiffness 260, damping 26) is OPEN.
//! hyprutils advances spring curves analytically on the real frame dt (`advanceSpring` in
//! src/animation/Spring.cpp) and reads the animation's `speed` only for bezier curves
//! (`getPercent`), so `speed = 4` on windowsIn/windowsMove does not scale spring time and a
//! window opening and a tile opening share one trajectory. This was read from the hyprutils
//! source, not traced on the VM; windowsIn additionally maps the same value onto `popin 92%`.
//! Recommendation for W10: keep k 260 / c 26 in both places and leave `speed` as is.
use std::time::Instant;

use gpui::{point, px, size, Bounds, Pixels, SpringConfig, SpringState};

/// Settling tolerance for values in logical pixels.
pub const EPS_PX: f32 = 0.25;
/// Settling tolerance for 0..1 values (opacity, presence, progress).
pub const EPS_RATIO: f32 = 0.002;
/// Settling tolerance for angles in radians.
pub const EPS_ANGLE: f32 = 0.001;

/// The named springs (mass 1). `t95` is the time to stay within 5% of a step from rest.
///
/// | Preset | k    | c     | ζ    | t95    | Used for |
/// |--------|------|-------|------|--------|----------|
/// | SNAP   | 1400 | 2√k   | 1.00 | 127 ms | press, light intensity, content opacity |
/// | PRESS  | 900  | 37.2  | 0.62 | 172 ms | release/drop settle |
/// | SLAB   | 900  | 54.0  | 0.90 | 134 ms | menu highlight slab |
/// | POP    | 600  | 35.3  | 0.72 | 122 ms | menus, chips, ghost→tile |
/// | MORPH  | 380  | 32.0  | 0.82 | 180 ms | dock↔input, island segments |
/// | CLOSE  | 420  | 2√k   | 1.00 | 232 ms | anything collapsing |
/// | OPEN   | 260  | 26.0  | 0.81 | 212 ms | tile→detail, deck tile→stage (Full) |
/// | LAYOUT | 300  | 31.9  | 0.92 | 240 ms | grid reflow, `arrange`, scrim |
/// | DATA   | 500  | 2√k   | 1.00 | 212 ms | number roll, bars |
/// | SCROLL | 220  | 2√k   | 1.00 | 320 ms | wheel (`step_ramp`) |
/// | LEAN   | 120  | 2√k   | 1.00 | 433 ms | orb attention, cadence |
/// | BREATH | 900  | 21.0  | 0.35 | 263 ms | the submit kick only |
///
/// The ζ = 1.00 presets are exactly critical (c = 2√k), so they never overshoot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Preset {
    Snap,
    Press,
    Slab,
    Pop,
    Morph,
    Close,
    Open,
    Layout,
    Data,
    Scroll,
    Lean,
    Breath,
}

impl Preset {
    pub const ALL: [Preset; 12] = [
        Preset::Snap,
        Preset::Press,
        Preset::Slab,
        Preset::Pop,
        Preset::Morph,
        Preset::Close,
        Preset::Open,
        Preset::Layout,
        Preset::Data,
        Preset::Scroll,
        Preset::Lean,
        Preset::Breath,
    ];

    pub fn config(self) -> SpringConfig {
        let critical = |k: f32| SpringConfig::new(k, 2.0 * k.sqrt(), 1.0);
        match self {
            Preset::Snap => critical(1400.0),
            Preset::Press => SpringConfig::new(900.0, 37.2, 1.0),
            Preset::Slab => SpringConfig::new(900.0, 54.0, 1.0),
            Preset::Pop => SpringConfig::new(600.0, 35.3, 1.0),
            Preset::Morph => SpringConfig::new(380.0, 32.0, 1.0),
            Preset::Close => critical(420.0),
            Preset::Open => SpringConfig::new(260.0, 26.0, 1.0),
            Preset::Layout => SpringConfig::new(300.0, 31.9, 1.0),
            Preset::Data => critical(500.0),
            Preset::Scroll => critical(220.0),
            Preset::Lean => critical(120.0),
            Preset::Breath => SpringConfig::new(900.0, 21.0, 1.0),
        }
    }
}

/// Anything that moves on its own. `step` advances by `dt` seconds and returns true while it
/// needs another frame; with `reduce` set it jumps to its end state and returns false.
pub trait Animated {
    fn step(&mut self, dt: f32, reduce: bool) -> bool;
}

/// One spring-driven value. Retargeting keeps the current velocity.
#[derive(Clone, Copy, Debug)]
pub struct Spring {
    s: SpringState,
    target: f32,
    p: Preset,
    eps: f32,
}

impl Spring {
    /// A value at rest at `v`, settling within `eps`.
    pub fn new(p: Preset, v: f32, eps: f32) -> Self {
        Spring { s: SpringState { position: v, velocity: 0.0 }, target: v, p, eps }
    }

    /// A spring in logical pixels.
    pub fn px(p: Preset, v: f32) -> Self {
        Self::new(p, v, EPS_PX)
    }

    /// A spring over 0..1 (opacity, presence, progress).
    pub fn ratio(p: Preset, v: f32) -> Self {
        Self::new(p, v, EPS_RATIO)
    }

    /// A spring in radians.
    pub fn angle(p: Preset, v: f32) -> Self {
        Self::new(p, v, EPS_ANGLE)
    }

    /// Moves the target; the value keeps its position and velocity.
    pub fn to(&mut self, target: f32) {
        self.target = target;
    }

    /// Moves the target and switches the preset (for example MORPH out, CLOSE in).
    pub fn to_with(&mut self, target: f32, p: Preset) {
        self.target = target;
        self.p = p;
    }

    /// Jumps to `v` at rest.
    pub fn snap(&mut self, v: f32) {
        self.target = v;
        self.s = SpringState { position: v, velocity: 0.0 };
    }

    /// Adds `velocity` (units per second), as from an impulse.
    pub fn kick(&mut self, velocity: f32) {
        self.s.velocity += velocity;
    }

    pub fn get(&self) -> f32 {
        self.s.position
    }

    pub fn velocity(&self) -> f32 {
        self.s.velocity
    }

    pub fn target(&self) -> f32 {
        self.target
    }

    pub fn preset(&self) -> Preset {
        self.p
    }

    /// At the target with no velocity left.
    pub fn at_rest(&self) -> bool {
        self.s.position == self.target && self.s.velocity == 0.0
    }

    /// Advances toward a target moving at `target_velocity` units per second (the wheel). The
    /// target itself moves by `target_velocity * dt`.
    pub fn step_ramp(&mut self, dt: f32, target_velocity: f32, reduce: bool) -> bool {
        if target_velocity == 0.0 {
            return self.step(dt, reduce);
        }
        if reduce {
            self.target += target_velocity * dt;
            self.snap(self.target);
            return false;
        }
        self.s = self.p.config().step_ramp(self.s, self.target, target_velocity, dt);
        self.target += target_velocity * dt;
        true
    }

    fn settle(&mut self) {
        self.s = SpringState { position: self.target, velocity: 0.0 };
    }
}

impl Animated for Spring {
    fn step(&mut self, dt: f32, reduce: bool) -> bool {
        if self.at_rest() {
            return false;
        }
        if reduce {
            self.settle();
            return false;
        }
        let config = self.p.config();
        self.s = config.step(self.s, self.target, dt);
        if config.is_settled(self.s, self.target, self.eps) {
            self.settle();
            return false;
        }
        true
    }
}

/// A rounded rect whose origin, size and radius each ride their own spring.
#[derive(Clone, Copy, Debug)]
pub struct RectSpring {
    pub x: Spring,
    pub y: Spring,
    pub w: Spring,
    pub h: Spring,
    pub r: Spring,
}

impl RectSpring {
    pub fn new(p: Preset, b: Bounds<Pixels>, r: f32) -> Self {
        let (x, y, w, h) = parts(b);
        RectSpring { x: Spring::px(p, x), y: Spring::px(p, y), w: Spring::px(p, w), h: Spring::px(p, h), r: Spring::px(p, r) }
    }

    pub fn to(&mut self, b: Bounds<Pixels>, r: f32) {
        let (x, y, w, h) = parts(b);
        self.x.to(x);
        self.y.to(y);
        self.w.to(w);
        self.h.to(h);
        self.r.to(r);
    }

    pub fn to_with(&mut self, b: Bounds<Pixels>, r: f32, p: Preset) {
        let (x, y, w, h) = parts(b);
        self.x.to_with(x, p);
        self.y.to_with(y, p);
        self.w.to_with(w, p);
        self.h.to_with(h, p);
        self.r.to_with(r, p);
    }

    pub fn snap(&mut self, b: Bounds<Pixels>, r: f32) {
        let (x, y, w, h) = parts(b);
        self.x.snap(x);
        self.y.snap(y);
        self.w.snap(w);
        self.h.snap(h);
        self.r.snap(r);
    }

    /// The current rect (size never negative, even mid-overshoot).
    pub fn bounds(&self) -> Bounds<Pixels> {
        Bounds::new(point(px(self.x.get()), px(self.y.get())), size(px(self.w.get().max(0.0)), px(self.h.get().max(0.0))))
    }

    pub fn target_bounds(&self) -> Bounds<Pixels> {
        Bounds::new(point(px(self.x.target()), px(self.y.target())), size(px(self.w.target()), px(self.h.target())))
    }

    /// The corner radius for the current size: `min(r, w/2, h/2)`, so a bud is a pill.
    pub fn radius(&self) -> f32 {
        let b = self.bounds();
        self.r.get().min(b.size.width.as_f32() / 2.0).min(b.size.height.as_f32() / 2.0).max(0.0)
    }

    pub fn at_rest(&self) -> bool {
        self.x.at_rest() && self.y.at_rest() && self.w.at_rest() && self.h.at_rest() && self.r.at_rest()
    }
}

impl Animated for RectSpring {
    /// Every spring steps every frame: a non-short-circuit OR.
    fn step(&mut self, dt: f32, reduce: bool) -> bool {
        self.x.step(dt, reduce)
            | self.y.step(dt, reduce)
            | self.w.step(dt, reduce)
            | self.h.step(dt, reduce)
            | self.r.step(dt, reduce)
    }
}

fn parts(b: Bounds<Pixels>) -> (f32, f32, f32, f32) {
    (b.origin.x.as_f32(), b.origin.y.as_f32(), b.size.width.as_f32(), b.size.height.as_f32())
}

/// Frame clock for a surface's springs. A long gap (a stall, a hidden surface) is clamped to
/// `MAX_DT`; the first frame after `rest()` uses `FIRST_DT`, so an animation starting from idle
/// does not jump by the idle time.
#[derive(Clone, Copy, Debug, Default)]
pub struct Clock {
    last: Option<Instant>,
}

impl Clock {
    pub const MAX_DT: f32 = 0.1;
    pub const FIRST_DT: f32 = 1.0 / 60.0;

    pub fn new() -> Self {
        Self::default()
    }

    /// Seconds since the previous tick.
    pub fn tick(&mut self) -> f32 {
        self.tick_at(Instant::now())
    }

    pub fn tick_at(&mut self, now: Instant) -> f32 {
        let dt = match self.last {
            Some(last) => now.saturating_duration_since(last).as_secs_f32().min(Self::MAX_DT),
            None => Self::FIRST_DT,
        };
        self.last = Some(now);
        dt
    }

    /// Call when nothing animates any more.
    pub fn rest(&mut self) {
        self.last = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    /// Documented t95 in ms, in `Preset::ALL` order.
    const T95_MS: [f32; 12] = [127.0, 172.0, 134.0, 122.0, 180.0, 232.0, 212.0, 240.0, 212.0, 320.0, 433.0, 263.0];

    /// Steps a 0 → 1 move at `hz` until rest; returns the trajectory sampled per frame.
    fn run(p: Preset, hz: f32) -> Vec<f32> {
        let mut s = Spring::ratio(p, 0.0);
        s.to(1.0);
        let mut out = vec![];
        while s.step(1.0 / hz, false) {
            out.push(s.get());
            assert!(out.len() < 10_000, "{p:?} never settled");
        }
        out.push(s.get());
        out
    }

    #[test]
    fn t95_matches_the_table_within_15_percent() {
        let hz = 1000.0;
        for (p, want) in Preset::ALL.into_iter().zip(T95_MS) {
            let path = run(p, hz);
            let last_out = path.iter().rposition(|v| (v - 1.0).abs() > 0.05).map_or(0, |i| i + 1);
            let t95 = last_out as f32 / hz * 1000.0;
            assert!((t95 - want).abs() <= want * 0.15, "{p:?}: t95 {t95} ms, table {want} ms");
        }
    }

    #[test]
    fn settles_exactly_on_target_within_gpui_settle_time() {
        for p in Preset::ALL {
            let path = run(p, 60.0);
            assert_eq!(*path.last().unwrap(), 1.0, "{p:?}");
            let bound = p.config().settle_time(SpringState::default(), 1.0, EPS_RATIO);
            let frames = (bound.as_secs_f32() * 60.0).ceil() as usize + 1;
            assert!(path.len() <= frames, "{p:?}: {} frames, settle_time allows {frames}", path.len());
        }
    }

    #[test]
    fn critical_presets_never_overshoot() {
        for p in [Preset::Snap, Preset::Close, Preset::Data, Preset::Scroll, Preset::Lean] {
            let (_, zeta) = p.config().canonical();
            assert!((zeta - 1.0).abs() < 1e-4, "{p:?} ζ {zeta}");
            for hz in [12.0, 30.0, 60.0, 144.0] {
                let max = run(p, hz).into_iter().fold(f32::MIN, f32::max);
                assert!(max <= 1.0 + 1e-5, "{p:?} at {hz} Hz overshoots to {max}");
            }
        }
    }

    #[test]
    fn frame_rate_independent_at_0_3_s() {
        for p in Preset::ALL {
            let at = |hz: u32| {
                let mut s = Spring::px(p, 0.0);
                s.to(400.0);
                for _ in 0..(hz * 3 / 10) {
                    s.step(1.0 / hz as f32, false);
                }
                s.get()
            };
            let (a, b) = (at(60), at(30));
            assert!((a - b).abs() <= 0.5, "{p:?}: 60 Hz {a} vs 30 Hz {b}");
        }
    }

    #[test]
    fn retarget_keeps_velocity() {
        let mut s = Spring::px(Preset::Morph, 0.0);
        s.to(300.0);
        for _ in 0..5 {
            s.step(1.0 / 60.0, false);
        }
        let (pos, vel) = (s.get(), s.velocity());
        assert!(vel > 0.0);
        s.to_with(-100.0, Preset::Close);
        assert_eq!((s.get(), s.velocity()), (pos, vel));
        s.step(1.0 / 240.0, false);
        assert!(s.get() > pos, "still carried forward by its velocity");
    }

    #[test]
    fn kick_from_rest_returns_to_rest() {
        let mut s = Spring::px(Preset::Breath, 0.0);
        assert!(!s.step(1.0 / 60.0, false), "idle costs nothing");
        s.kick(120.0);
        assert!(s.step(1.0 / 60.0, false));
        let mut frames = 1;
        while s.step(1.0 / 60.0, false) {
            frames += 1;
        }
        assert!(s.at_rest() && frames < 120);
    }

    #[test]
    fn reduce_motion_snaps() {
        let mut s = Spring::px(Preset::Open, 0.0);
        s.to(200.0);
        assert!(!s.step(1.0 / 60.0, true));
        assert_eq!(s.get(), 200.0);
    }

    #[test]
    fn ramp_follows_a_moving_target_and_rests_when_it_stops() {
        let mut s = Spring::px(Preset::Scroll, 0.0);
        for _ in 0..60 {
            assert!(s.step_ramp(1.0 / 60.0, 600.0, false));
        }
        assert!((s.target() - 600.0).abs() < 1e-2);
        let (omega, zeta) = Preset::Scroll.config().canonical();
        let lag = 2.0 * zeta * 600.0 / omega;
        assert!((s.target() - lag - s.get()).abs() < 1.0, "trails by the steady-state lag");
        let mut frames = 0;
        while s.step_ramp(1.0 / 60.0, 0.0, false) {
            frames += 1;
            assert!(frames < 120);
        }
        assert_eq!(s.get(), s.target());
    }

    #[test]
    fn rect_steps_every_spring_and_clamps_radius() {
        let from = Bounds::new(point(px(0.0), px(0.0)), size(px(44.0), px(44.0)));
        let to = Bounds::new(point(px(100.0), px(50.0)), size(px(400.0), px(20.0)));
        let mut r = RectSpring::new(Preset::Morph, from, 24.0);
        r.to(to, 24.0);
        assert!(r.step(1.0 / 60.0, false));
        assert!(r.x.get() > 0.0 && r.y.get() > 0.0 && r.w.get() > 44.0 && r.h.get() < 44.0);
        while r.step(1.0 / 60.0, false) {}
        assert_eq!(r.bounds(), to);
        assert_eq!(r.radius(), 10.0, "a 20 px tall bar is a pill");
    }

    #[test]
    fn clock_starts_at_one_frame_and_clamps_stalls() {
        let t0 = Instant::now();
        let mut c = Clock::new();
        assert_eq!(c.tick_at(t0), Clock::FIRST_DT);
        assert!((c.tick_at(t0 + Duration::from_millis(33)) - 0.033).abs() < 1e-4);
        assert_eq!(c.tick_at(t0 + Duration::from_secs(5)), Clock::MAX_DT);
        c.rest();
        assert_eq!(c.tick_at(t0 + Duration::from_secs(60)), Clock::FIRST_DT);
    }
}
