//! Motion core: the OS's one vocabulary of movement. Every moving pixel in the shell and the apps
//! comes from a spring here; nothing animates on a duration or a linear ramp.
//!
//! # Spec (normative for every surface)
//!
//! **Physics.** A preset is a damped spring named by intent and given as `response` (the period of
//! the undamped oscillation, in seconds: how quickly it gets there) and `damping` (the damping
//! ratio ζ: 1.0 = critically damped, never overshoots; below 1 it overshoots once and settles).
//! Mass is 1, so `k = (2π / response)²` and `c = 4π·ζ / response`. The integrator is gpui's
//! analytic propagator: a step is exact for any `dt`, so 60, 30 and 12 fps sample the same curve
//! (tested). Retargeting (`to`, `to_with`, `to_after`) keeps position and velocity, so every
//! animation is interruptible mid-flight without a kink; `place` hands a thrown velocity (a drag
//! release) to the spring.
//!
//! **Presets** (`t95` = time to stay within 5% of a step from rest; overshoot of a step):
//!
//! | Preset   | response | ζ    | t95    | overshoot | Use it for |
//! |----------|----------|------|--------|-----------|------------|
//! | SNAP     | 0.17 s   | 1.00 | 128 ms | 0         | press, light intensity, content opacity, anything the hand feels |
//! | PRESS    | 0.21 s   | 0.62 | 172 ms | 8%        | release and drop settle (paired with `kick`) |
//! | SLAB     | 0.21 s   | 0.90 | 134 ms | 0.2%      | a highlight slab following the pointer or keys |
//! | POP      | 0.26 s   | 0.72 | 125 ms | 4%        | menus, chips, buds: small things appearing from a point |
//! | MORPH    | 0.32 s   | 0.82 | 179 ms | 1%        | one shape becoming another (dock↔input, island segments, dropdowns) |
//! | CLOSE    | 0.30 s   | 1.00 | 226 ms | 0         | anything collapsing or returning home (lands exactly, no bounce) |
//! | TUCK     | 0.22 s   | 1.00 | 166 ms | 0         | a dropdown, menu or segment folding back into what it grew from |
//! | SWIPE    | 0.345 s  | 1.00 | 260 ms | 0         | a workspace switch: windows (Hyprland), tiles and the tab pill slide as one |
//! | OPEN     | 0.39 s   | 0.81 | 213 ms | 1.3%      | a shared element growing into a view (tile→detail); Hyprland windows |
//! | LAYOUT   | 0.36 s   | 0.92 | 233 ms | 0.1%      | grid reflow, reorder, `arrange`, the scrim |
//! | DATA     | 0.28 s   | 1.00 | 212 ms | 0         | number roll, bars, gauges |
//! | SCROLL   | 0.42 s   | 1.00 | 318 ms | 0         | wheel and kinetic scrolling (`step_ramp`) |
//! | GLIDE    | 0.45 s   | 1.00 | 340 ms | 0         | large travel: panels and sheets sliding, recede |
//! | SETTLE   | 0.40 s   | 0.75 | 196 ms | 3%        | arrivals: content settling into place, cascade entrances, born tiles |
//! | DRIFT    | 0.57 s   | 1.00 | 432 ms | 0         | slow ambient state (orb attention, cadence) |
//! | EMPHASIS | 0.34 s   | 0.55 | 279 ms | 12%       | attention only, small amplitude (a nudge, a refused action) |
//! | BREATH   | 0.21 s   | 0.35 | 263 ms | 31%       | the submit kick only |
//!
//! Picking one: ask what the motion *means*. Growing into a view: OPEN. Going back: CLOSE (a close
//! must land on a live target without overshoot; a dropdown or menu folding into its key: TUCK). Things rearranging: LAYOUT. Something arriving:
//! SETTLE. A big panel sliding: GLIDE. Fading content: SNAP. Never invent a spring inline; add a
//! preset here (with a row above and a t95 test) if none fits. Hyprland's curves are the same
//! springs (`hl.curve("os-open", ...)` etc. in hyprland.lua; a test keeps them in sync).
//!
//! **Grammar.** Geometry springs (rects, presence, lift, scrim). Content steps or fades (print-in,
//! dot flashes, number rolls). Input is instant (hover colour, keycap press colour). Opacity is
//! never the only cue for something arriving or leaving: pair it with a few px of travel or a
//! size change. Text-bearing content is laid out at its final size and revealed (clip, opacity),
//! never scaled: gpui has no transforms, and a resized text box reflows. Depth is flat: lift and
//! recede are scale-by-padding (the paper grows, the content box does not) plus brightness; no
//! shadows on tiles.
//!
//! **Choreography.** One leader, then followers: the element the user touched moves first, the
//! rest follow with `Stagger` (12–20 ms per item, capped at 120 ms total) or `Cascade` (delay by
//! distance from the origin of the action). Closing is quicker than opening (CLOSE vs OPEN) and
//! its content leaves first. Entrances overlap: start the next stage at ~60% of the previous one's
//! travel, never after it settles.
//!
//! **Morphing containers** (top bar dropdowns, Island segments, context and text menus). One model:
//! the container's geometry springs first (MORPH, POP for a bud); its content is laid out at its
//! final size and fades in with `reveal` of the container's progress (from 40% of the travel,
//! travelling the last `REVEAL_SHIFT` px along the container's growth as it comes). A move to another container (one dropdown to the next) crossfades:
//! the old content leaves with `conceal` while the new one reveals. Closing starts the collapse at
//! once (TUCK) and the content is gone by a third of it (`conceal`); the empty shape melts into
//! what it grew from (`melt`), so nothing pops away at the end. `reveal.rs` packages this model as
//! one state machine (`Reveal`, `Revealed<T>`) that every triggered surface uses.
//!
//! **Lean (CPU rendering).** Same springs, fewer frames. A surface that is rendered on the CPU does
//! not request vsync frames; it draws at `Keyframes` instants, chosen where the spring's step
//! response crosses equal progress levels (so every drawn frame moves the same distance:
//! stop-motion that decelerates in time, never a stutter). Full-screen multi-element transitions
//! take 2–3 keys; a single-surface morph (tile→detail) takes up to 5 keys within 300 ms; the last
//! key settles every spring exactly. Hover and press are single frames. Soft gradients never step.
//!
//! **Reduce motion** (`"reduce_motion": true` in settings.json or `OS_MOTION=off`, read through
//! `look()`). Geometry snaps (no travel, no scale); opacity may still fade over SNAP so changes are
//! not abrupt; nothing bounces; `Keyframes` collapse to a single frame.
//!
//! **Cost.** Idle = no frames: a spring at rest returns false from `step`, and a surface requests
//! frames only while some `step` returned true. Springs are `Copy` with no heap; `Keyframes` is a
//! fixed array computed once per transition. Never allocate per frame for motion state.
use std::f32::consts::TAU;
use std::time::Instant;

use gpui::{point, px, size, Bounds, Pixels, SpringConfig, SpringState};

/// Settling tolerance for values in logical pixels.
pub const EPS_PX: f32 = 0.25;
/// Settling tolerance for 0..1 values (opacity, presence, progress).
pub const EPS_RATIO: f32 = 0.002;
/// Settling tolerance for angles in radians.
pub const EPS_ANGLE: f32 = 0.001;

/// The named springs (mass 1), specified by response and damping ratio. See the module doc.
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
    Glide,
    Settle,
    Drift,
    Emphasis,
    Breath,
    Tuck,
    Swipe,
}

impl Preset {
    pub const ALL: [Preset; 17] = [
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
        Preset::Glide,
        Preset::Settle,
        Preset::Drift,
        Preset::Emphasis,
        Preset::Breath,
        Preset::Tuck,
        Preset::Swipe,
    ];

    /// `(response in seconds, damping ratio)`.
    pub const fn spec(self) -> (f32, f32) {
        match self {
            Preset::Snap => (0.17, 1.0),
            Preset::Press => (0.21, 0.62),
            Preset::Slab => (0.21, 0.90),
            Preset::Pop => (0.26, 0.72),
            Preset::Morph => (0.32, 0.82),
            Preset::Close => (0.30, 1.0),
            Preset::Open => (0.39, 0.81),
            Preset::Layout => (0.36, 0.92),
            Preset::Data => (0.28, 1.0),
            Preset::Scroll => (0.42, 1.0),
            Preset::Glide => (0.45, 1.0),
            Preset::Settle => (0.40, 0.75),
            Preset::Drift => (0.57, 1.0),
            Preset::Emphasis => (0.34, 0.55),
            Preset::Breath => (0.21, 0.35),
            Preset::Tuck => (0.22, 1.0),
            Preset::Swipe => (0.345, 1.0),
        }
    }

    /// Stiffness and damping for mass 1 (what Hyprland's `hl.curve` takes).
    pub fn stiffness_damping(self) -> (f32, f32) {
        let (response, zeta) = self.spec();
        let omega = TAU / response;
        (omega * omega, 2.0 * zeta * omega)
    }

    pub fn config(self) -> SpringConfig {
        let (k, c) = self.stiffness_damping();
        SpringConfig::new(k, c, 1.0)
    }

    /// Unit step response at `t` seconds (0 → 1 from rest).
    pub fn response_at(self, t: f32) -> f32 {
        self.config().step(SpringState::default(), 1.0, t).position
    }

    /// Seconds until a 0 → 1 step from rest settles within `eps`.
    pub fn settle_secs(self, eps: f32) -> f32 {
        self.config().settle_time(SpringState::default(), 1.0, eps).as_secs_f32()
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
    /// A retarget waiting for its turn (`to_after`): seconds left and the target to take then.
    delay: f32,
    pending: f32,
}

impl Spring {
    /// A value at rest at `v`, settling within `eps`.
    pub fn new(p: Preset, v: f32, eps: f32) -> Self {
        Spring { s: SpringState { position: v, velocity: 0.0 }, target: v, p, eps, delay: 0.0, pending: v }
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

    /// Moves the target; the value keeps its position and velocity. Cancels a pending `to_after`.
    pub fn to(&mut self, target: f32) {
        self.target = target;
        self.delay = 0.0;
    }

    /// Moves the target and switches the preset (for example MORPH out, CLOSE in).
    pub fn to_with(&mut self, target: f32, p: Preset) {
        self.to(target);
        self.p = p;
    }

    /// Moves the target after `delay` seconds (choreography). Until then the value keeps heading
    /// for its current target. A delay of 0 is `to`.
    pub fn to_after(&mut self, target: f32, delay: f32) {
        if delay <= 0.0 {
            self.to(target);
        } else {
            self.delay = delay;
            self.pending = target;
        }
    }

    /// Jumps to `v` at rest.
    pub fn snap(&mut self, v: f32) {
        self.target = v;
        self.delay = 0.0;
        self.s = SpringState { position: v, velocity: 0.0 };
    }

    /// Puts the value at `v` moving at `velocity` (units per second) and lets it spring to its
    /// target from there: how a dragged or thrown thing is released.
    pub fn place(&mut self, v: f32, velocity: f32) {
        self.s = SpringState { position: v, velocity };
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

    /// Where it is heading (a pending `to_after` target once it is due).
    pub fn target(&self) -> f32 {
        if self.delay > 0.0 {
            self.pending
        } else {
            self.target
        }
    }

    pub fn preset(&self) -> Preset {
        self.p
    }

    /// At the target with no velocity and nothing pending.
    pub fn at_rest(&self) -> bool {
        self.delay <= 0.0 && self.s.position == self.target && self.s.velocity == 0.0
    }

    /// Advances toward a target moving at `target_velocity` units per second (the wheel). The
    /// target itself moves by `target_velocity * dt`.
    pub fn step_ramp(&mut self, dt: f32, target_velocity: f32, reduce: bool) -> bool {
        if target_velocity == 0.0 {
            return self.step(dt, reduce);
        }
        self.delay = 0.0;
        if reduce {
            self.target += target_velocity * dt;
            self.snap(self.target);
            return false;
        }
        self.s = self.p.config().step_ramp(self.s, self.target, target_velocity, dt);
        self.target += target_velocity * dt;
        true
    }

    /// Lands on the target (and takes a pending target first).
    pub fn settle(&mut self) {
        if self.delay > 0.0 {
            self.delay = 0.0;
            self.target = self.pending;
        }
        self.s = SpringState { position: self.target, velocity: 0.0 };
    }
}

impl Animated for Spring {
    fn step(&mut self, mut dt: f32, reduce: bool) -> bool {
        if self.at_rest() {
            return false;
        }
        if reduce {
            self.settle();
            return false;
        }
        let config = self.p.config();
        if self.delay > 0.0 {
            if dt < self.delay {
                self.delay -= dt;
                self.s = config.step(self.s, self.target, dt);
                return true;
            }
            // The delay runs out inside this step: travel to the old target for the first part,
            // then head for the new one with whatever velocity it has.
            self.s = config.step(self.s, self.target, self.delay);
            dt -= self.delay;
            self.delay = 0.0;
            self.target = self.pending;
        }
        self.s = config.step(self.s, self.target, dt);
        if config.is_settled(self.s, self.target, self.eps) {
            self.settle();
            return false;
        }
        true
    }
}

/// A point riding two springs (an offset, a pointer-following badge).
#[derive(Clone, Copy, Debug)]
pub struct Spring2 {
    pub x: Spring,
    pub y: Spring,
}

impl Spring2 {
    pub fn px(p: Preset, x: f32, y: f32) -> Self {
        Spring2 { x: Spring::px(p, x), y: Spring::px(p, y) }
    }

    pub fn to(&mut self, x: f32, y: f32) {
        self.x.to(x);
        self.y.to(y);
    }

    pub fn snap(&mut self, x: f32, y: f32) {
        self.x.snap(x);
        self.y.snap(y);
    }

    pub fn get(&self) -> (f32, f32) {
        (self.x.get(), self.y.get())
    }

    pub fn at_rest(&self) -> bool {
        self.x.at_rest() && self.y.at_rest()
    }
}

impl Animated for Spring2 {
    fn step(&mut self, dt: f32, reduce: bool) -> bool {
        self.x.step(dt, reduce) | self.y.step(dt, reduce)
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

    /// The same from plain `(x, y, w, h)`.
    pub fn at(p: Preset, (x, y, w, h): (f32, f32, f32, f32), r: f32) -> Self {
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

    /// Retargets to plain `(x, y, w, h)` with a preset, keeping every velocity.
    pub fn to_rect(&mut self, (x, y, w, h): (f32, f32, f32, f32), r: f32, p: Preset) {
        self.x.to_with(x, p);
        self.y.to_with(y, p);
        self.w.to_with(w, p);
        self.h.to_with(h, p);
        self.r.to_with(r, p);
    }

    /// Retargets after `delay` seconds (a follower in a stagger).
    pub fn to_rect_after(&mut self, (x, y, w, h): (f32, f32, f32, f32), delay: f32) {
        self.x.to_after(x, delay);
        self.y.to_after(y, delay);
        self.w.to_after(w, delay);
        self.h.to_after(h, delay);
    }

    pub fn snap(&mut self, b: Bounds<Pixels>, r: f32) {
        let (x, y, w, h) = parts(b);
        self.snap_rect((x, y, w, h), r);
    }

    pub fn snap_rect(&mut self, (x, y, w, h): (f32, f32, f32, f32), r: f32) {
        self.x.snap(x);
        self.y.snap(y);
        self.w.snap(w);
        self.h.snap(h);
        self.r.snap(r);
    }

    /// The current rect (size never negative, even mid-overshoot).
    pub fn bounds(&self) -> Bounds<Pixels> {
        let (x, y, w, h) = self.rect();
        Bounds::new(point(px(x), px(y)), size(px(w), px(h)))
    }

    /// The current rect as `(x, y, w, h)`.
    pub fn rect(&self) -> (f32, f32, f32, f32) {
        (self.x.get(), self.y.get(), self.w.get().max(0.0), self.h.get().max(0.0))
    }

    pub fn target_bounds(&self) -> Bounds<Pixels> {
        Bounds::new(point(px(self.x.target()), px(self.y.target())), size(px(self.w.target()), px(self.h.target())))
    }

    pub fn target_rect(&self) -> (f32, f32, f32, f32) {
        (self.x.target(), self.y.target(), self.w.target(), self.h.target())
    }

    /// The corner radius for the current size: `min(r, w/2, h/2)`, so a bud is a pill.
    pub fn radius(&self) -> f32 {
        let (_, _, w, h) = self.rect();
        self.r.get().min(w / 2.0).min(h / 2.0).max(0.0)
    }

    pub fn at_rest(&self) -> bool {
        self.x.at_rest() && self.y.at_rest() && self.w.at_rest() && self.h.at_rest() && self.r.at_rest()
    }

    /// Lands every spring on its target.
    pub fn settle(&mut self) {
        self.x.settle();
        self.y.settle();
        self.w.settle();
        self.h.settle();
        self.r.settle();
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

/// Index stagger: item `i` starts `i · step` seconds after the leader, never later than `max`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stagger {
    pub step: f32,
    pub max: f32,
}

impl Stagger {
    /// Followers of a list or a grid (keys fading in, rows appearing).
    pub const LIST: Stagger = Stagger { step: 0.016, max: 0.12 };
    /// Neighbours making room after a removal or a drop.
    pub const REFLOW: Stagger = Stagger { step: 0.012, max: 0.08 };

    pub fn nth(&self, i: usize) -> f32 {
        (i as f32 * self.step).min(self.max)
    }
}

/// Spatial cascade: an item at distance `d` from the origin of the action starts `d / speed`
/// seconds later, never later than `max`. Reads as a wave travelling from where it happened.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cascade {
    pub origin: (f32, f32),
    /// Pixels per second the wave front travels.
    pub speed: f32,
    pub max: f32,
}

impl Cascade {
    pub fn new(origin: (f32, f32), speed: f32, max: f32) -> Self {
        Cascade { origin, speed, max }
    }

    pub fn delay(&self, (x, y): (f32, f32)) -> f32 {
        let (dx, dy) = (x - self.origin.0, y - self.origin.1);
        ((dx * dx + dy * dy).sqrt() / self.speed).min(self.max)
    }
}

/// The current motion mode, from `look()`: the tier decides vsync frames vs `Keyframes`, and
/// reduce-motion snaps geometry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mode {
    /// Rendered on the CPU: draw at keyframes, not at vsync.
    pub lean: bool,
    pub reduce: bool,
}

pub fn mode() -> Mode {
    let look = crate::look::look();
    Mode { lean: look.tier == crate::look::Tier::Lean, reduce: look.reduce_motion }
}

/// How many keyframes a stepped transition may have (fixed array, no heap).
pub const MAX_KEYS: usize = 6;

/// The frames a Lean surface draws for one transition: the instants where `preset`'s step response
/// crosses `1/n, 2/n, …`, the last one where it has settled to 1% (every spring is then settled
/// exactly). Each drawn frame thus moves the same distance. `capped` squeezes the schedule into a
/// time budget (tile→detail ≤ 300 ms).
#[derive(Clone, Copy, Debug)]
pub struct Keyframes {
    times: [f32; MAX_KEYS],
    n: usize,
    next: usize,
    t: f32,
}

/// What a Lean surface does after drawing a frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Beat {
    /// Draw again in this many seconds.
    In(f32),
    /// This frame was the last key: settle every spring now and stop drawing.
    Last,
}

impl Keyframes {
    /// `keys` frames (1..=MAX_KEYS) after the first one. With reduce-motion there is one: the last.
    pub fn new(p: Preset, keys: usize, reduce: bool) -> Self {
        let n = if reduce { 1 } else { keys.clamp(1, MAX_KEYS) };
        let mut times = [0.0; MAX_KEYS];
        let end = p.settle_secs(0.01);
        for (k, slot) in times.iter_mut().enumerate().take(n - 1) {
            *slot = first_crossing(p, (k + 1) as f32 / n as f32, end);
        }
        times[n - 1] = if reduce { 0.0 } else { end };
        Keyframes { times, n, next: 0, t: 0.0 }
    }

    /// Scales the schedule so its last key falls at most `secs` after the start.
    pub fn capped(mut self, secs: f32) -> Self {
        let end = self.times[self.n - 1];
        if end > secs && end > 0.0 {
            let f = secs / end;
            self.times.iter_mut().for_each(|t| *t *= f);
        }
        self
    }

    /// The key instants (seconds from the start).
    pub fn times(&self) -> &[f32] {
        &self.times[..self.n]
    }

    /// Call once per drawn frame with the frame's dt. Returns when to draw next.
    pub fn advance(&mut self, dt: f32) -> Beat {
        self.t += dt;
        // Skip keys whose time has come (a slow frame may cover several).
        while self.next < self.n && self.times[self.next] <= self.t + 0.004 {
            self.next += 1;
        }
        if self.next >= self.n {
            Beat::Last
        } else {
            Beat::In(self.times[self.next] - self.t)
        }
    }

    pub fn done(&self) -> bool {
        self.next >= self.n
    }

    /// Seconds until the last key.
    pub fn remaining(&self) -> f32 {
        (self.times[self.n - 1] - self.t).max(0.0)
    }
}

/// First time the step response of `p` reaches `level` (< 1), within `[0, end]`.
fn first_crossing(p: Preset, level: f32, end: f32) -> f32 {
    // March in 2 ms steps to the first crossing (the response rises monotonically up to its first
    // peak), then bisect. Runs once per transition, never per frame.
    let mut lo = 0.0;
    let mut hi = end;
    let mut t = 0.0;
    while t < end {
        let next = t + 0.002;
        if p.response_at(next) >= level {
            lo = t;
            hi = next;
            break;
        }
        t = next;
    }
    for _ in 0..12 {
        let mid = (lo + hi) / 2.0;
        if p.response_at(mid) >= level {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    hi
}

/// Frame clock for a surface's springs. A long gap (a stall, a hidden surface) is clamped to
/// `MAX_DT`; the first frame after `rest()` uses `FIRST_DT`, so an animation starting from idle
/// does not jump by the idle time. `MAX_DT` is longer than the slowest Lean key interval, so
/// stepped frames land on the true curve.
#[derive(Clone, Copy, Debug, Default)]
pub struct Clock {
    last: Option<Instant>,
}

impl Clock {
    pub const MAX_DT: f32 = 0.25;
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

    /// The clock is running (a frame was ticked since the last `rest`).
    pub fn running(&self) -> bool {
        self.last.is_some()
    }
}

/// Whether a toggled thing (a panel, a card, a row of chips) is there: 0 gone, 1 shown, sprung
/// between on its own clock. It opens with the preset it is given and closes with CLOSE (lands
/// without a bounce). Step it in the frame that draws it; at rest it asks for no frames.
#[derive(Clone, Copy, Debug)]
pub struct Presence {
    v: Spring,
    open: Preset,
    clock: Clock,
    moving: bool,
}

impl Presence {
    /// Gone, at rest.
    pub fn new(open: Preset) -> Self {
        Presence { v: Spring::ratio(open, 0.0), open, clock: Clock::new(), moving: false }
    }

    /// Heads for shown or gone, steps by the time since its last step and returns the value
    /// (an overshooting preset passes 1 briefly).
    pub fn step(&mut self, shown: bool, reduce: bool) -> f32 {
        let target = if shown { 1.0 } else { 0.0 };
        if self.v.target() != target {
            self.v.to_with(target, if shown { self.open } else { Preset::Close });
        }
        let dt = self.clock.tick();
        self.moving = self.v.step(dt, reduce);
        if !self.moving {
            self.clock.rest();
        }
        self.v.get()
    }

    pub fn get(&self) -> f32 {
        self.v.get()
    }

    /// Still to be drawn: shown, or on its way out.
    pub fn visible(&self) -> bool {
        self.v.get() > 0.0 || self.v.target() > 0.0
    }

    /// It moved in its last step (the surface wants another frame).
    pub fn moving(&self) -> bool {
        self.moving
    }
}

/// Smoothstep of `t` between `a` and `b` (0 before, 1 after): for opacity derived from a
/// geometry spring's progress ("content appears at 60% of the travel").
pub fn ramp(t: f32, a: f32, b: f32) -> f32 {
    let x = ((t - a) / (b - a)).clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// Where a morphing container's content starts to appear (fraction of the container's travel).
pub const REVEAL_FROM: f32 = 0.4;
/// Where a collapsing container's content is gone (fraction of the collapse).
pub const CONCEAL_BY: f32 = 0.33;
/// How far (px) revealed content travels into place, along the way its container grows.
pub const REVEAL_SHIFT: f32 = 6.0;

/// Opacity of a morphing container's content at `progress` (0 at the start of the container's
/// travel, 1 at its target): 0 until `REVEAL_FROM`, then a smoothstep to 1.
pub fn reveal(progress: f32) -> f32 {
    ramp(progress, REVEAL_FROM, 1.0)
}

/// Opacity of a collapsing (or replaced) container's content at `progress` of the collapse: gone
/// by `CONCEAL_BY`.
pub fn conceal(progress: f32) -> f32 {
    1.0 - ramp(progress, 0.0, CONCEAL_BY)
}

/// Opacity of the empty shape itself over the end of its collapse: it melts into the key it
/// folds into instead of vanishing in one frame.
pub fn melt(progress: f32) -> f32 {
    1.0 - ramp(progress, 0.6, 1.0)
}

/// Linear blend.
pub fn mix(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// The calm curve's control points: a soft ease-out (`hl.curve("os-calm", ...)` in hyprland.lua, which a
/// test keeps equal). A workspace switch crossfades on it, the windows in Hyprland and the tiles here.
pub const CALM: [f32; 4] = [0.22, 1.0, 0.36, 1.0];

/// The calm curve at `t` (0..1 of its duration): CSS `cubic-bezier(CALM)`.
pub fn calm(t: f32) -> f32 {
    let [x1, y1, x2, y2] = CALM;
    if t <= 0.0 || t >= 1.0 {
        return t.clamp(0.0, 1.0);
    }
    let bez = |a: f32, b: f32, s: f32| 3.0 * a * s * (1.0 - s) * (1.0 - s) + 3.0 * b * s * s * (1.0 - s) + s * s * s;
    // x(s) rises monotonically: bisect for the s where x(s) = t.
    let (mut lo, mut hi) = (0.0f32, 1.0f32);
    for _ in 0..24 {
        let mid = (lo + hi) / 2.0;
        if bez(x1, x2, mid) < t {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    bez(y1, y2, (lo + hi) / 2.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    /// Documented t95 in ms, in `Preset::ALL` order.
    const T95_MS: [f32; 17] = [128.0, 172.0, 134.0, 125.0, 179.0, 226.0, 213.0, 233.0, 212.0, 318.0, 340.0, 196.0, 432.0, 279.0, 263.0, 166.0, 260.0];
    /// Documented overshoot of a step, in `Preset::ALL` order.
    const OVERSHOOT: [f32; 17] = [0.0, 0.08, 0.002, 0.04, 0.01, 0.0, 0.013, 0.001, 0.0, 0.0, 0.0, 0.03, 0.0, 0.12, 0.31, 0.0, 0.0];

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
    fn t95_matches_the_table_within_10_percent() {
        let hz = 1000.0;
        for (p, want) in Preset::ALL.into_iter().zip(T95_MS) {
            let path = run(p, hz);
            let last_out = path.iter().rposition(|v| (v - 1.0).abs() > 0.05).map_or(0, |i| i + 1);
            let t95 = last_out as f32 / hz * 1000.0;
            assert!((t95 - want).abs() <= want * 0.10, "{p:?}: t95 {t95} ms, table {want} ms");
        }
    }

    #[test]
    fn overshoot_matches_the_table() {
        for (p, want) in Preset::ALL.into_iter().zip(OVERSHOOT) {
            let peak = run(p, 1000.0).into_iter().fold(f32::MIN, f32::max) - 1.0;
            assert!((peak.max(0.0) - want).abs() <= 0.006 + want * 0.15, "{p:?}: overshoot {peak}, table {want}");
        }
    }

    #[test]
    fn spec_round_trips_through_stiffness_and_damping() {
        for p in Preset::ALL {
            let (response, zeta) = p.spec();
            let (omega, z) = p.config().canonical();
            assert!((omega - TAU / response).abs() < 1e-3, "{p:?}");
            assert!((z - zeta).abs() < 1e-4, "{p:?}");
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
        for p in Preset::ALL.into_iter().filter(|p| p.spec().1 >= 1.0) {
            for hz in [12.0, 30.0, 60.0, 144.0] {
                let max = run(p, hz).into_iter().fold(f32::MIN, f32::max);
                assert!(max <= 1.0 + 1e-5, "{p:?} at {hz} Hz overshoots to {max}");
            }
        }
    }

    /// The same trajectory at 60, 30 and 12 fps: sampled at common instants the values agree.
    #[test]
    fn frame_rate_independent_at_60_30_12() {
        for p in Preset::ALL {
            let sample = |hz: u32| -> Vec<f32> {
                let mut s = Spring::px(p, 0.0);
                s.to(400.0);
                let mut out = vec![];
                for i in 1..=hz {
                    s.step(1.0 / hz as f32, false);
                    // Common instants: every 1/6 s.
                    if i % (hz / 6) == 0 {
                        out.push(s.get());
                    }
                }
                out
            };
            let (a, b, c) = (sample(60), sample(30), sample(12));
            for i in 0..a.len() {
                assert!((a[i] - b[i]).abs() <= 0.5 && (a[i] - c[i]).abs() <= 0.5, "{p:?} @{i}: {} / {} / {}", a[i], b[i], c[i]);
            }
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
    fn to_after_waits_then_moves_with_exact_timing() {
        let mut a = Spring::px(Preset::Layout, 0.0);
        a.to_after(100.0, 0.05);
        assert!(!a.at_rest());
        assert_eq!(a.target(), 100.0);
        // 3 frames of 1/60 = 0.05 s: nothing moves yet.
        for _ in 0..3 {
            assert!(a.step(1.0 / 60.0, false));
        }
        assert!(a.get().abs() < 1e-3);
        // A delayed spring equals an undelayed one started 0.05 s later, at any frame rate.
        let mut b = Spring::px(Preset::Layout, 0.0);
        b.to(100.0);
        for _ in 0..6 {
            a.step(1.0 / 60.0, false);
            b.step(1.0 / 60.0, false);
        }
        assert!((a.get() - b.get()).abs() < 1e-3);
        // At 24 fps the delay ends inside the second frame; the remainder of that frame still moves.
        let mut c = Spring::px(Preset::Layout, 0.0);
        c.to_after(100.0, 0.05);
        for _ in 0..3 {
            c.step(1.0 / 24.0, false);
        }
        let mut d = Spring::px(Preset::Layout, 0.0);
        d.to(100.0);
        d.step(3.0 / 24.0 - 0.05, false);
        assert!((c.get() - d.get()).abs() < 1e-2, "{} vs {}", c.get(), d.get());
    }

    #[test]
    fn place_throws_with_velocity() {
        let mut s = Spring::px(Preset::Press, 0.0);
        s.place(-40.0, 900.0);
        assert!(s.step(1.0 / 60.0, false));
        assert!(s.get() > -40.0 + 900.0 / 60.0 * 0.7, "the throw carries it");
        while s.step(1.0 / 60.0, false) {}
        assert_eq!(s.get(), 0.0);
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
    fn reduce_motion_snaps_including_pending() {
        let mut s = Spring::px(Preset::Open, 0.0);
        s.to(200.0);
        assert!(!s.step(1.0 / 60.0, true));
        assert_eq!(s.get(), 200.0);
        s.to_after(50.0, 0.3);
        assert!(!s.step(1.0 / 60.0, true));
        assert_eq!(s.get(), 50.0);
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
    fn spring2_moves_both_axes() {
        let mut p = Spring2::px(Preset::Slab, 0.0, 0.0);
        p.to(30.0, -10.0);
        while p.step(1.0 / 60.0, false) {}
        assert_eq!(p.get(), (30.0, -10.0));
    }

    #[test]
    fn stagger_and_cascade_cap() {
        assert_eq!(Stagger::LIST.nth(0), 0.0);
        assert!((Stagger::LIST.nth(3) - 0.048).abs() < 1e-6);
        assert_eq!(Stagger::LIST.nth(100), Stagger::LIST.max);
        let c = Cascade::new((0.0, 0.0), 2000.0, 0.15);
        assert!((c.delay((300.0, 400.0)) - 0.25f32.min(0.15)).abs() < 1e-6);
        assert!((c.delay((60.0, 80.0)) - 0.05).abs() < 1e-6);
    }

    #[test]
    fn keyframes_sample_equal_progress_and_end_settled() {
        for p in [Preset::Open, Preset::Layout, Preset::Glide, Preset::Close] {
            let k = Keyframes::new(p, 4, false);
            let t = k.times();
            assert_eq!(t.len(), 4);
            for (i, at) in t.iter().take(3).enumerate() {
                let want = (i + 1) as f32 / 4.0;
                assert!((p.response_at(*at) - want).abs() < 0.01, "{p:?} key {i}: {} at {at}", p.response_at(*at));
            }
            assert!(t.windows(2).all(|w| w[1] > w[0]), "{p:?} increasing: {t:?}");
            // Equal progress means the gaps grow: the spring decelerates.
            assert!(t[2] - t[1] > t[1] - t[0], "{p:?}: {t:?}");
            assert!((p.response_at(t[3]) - 1.0).abs() <= 0.011);
        }
    }

    #[test]
    fn keyframes_cap_reduce_and_advance() {
        let k = Keyframes::new(Preset::Open, 5, false).capped(0.3);
        assert!(*k.times().last().unwrap() <= 0.3 + 1e-6);
        let mut k = Keyframes::new(Preset::Layout, 2, false);
        let first = k.times()[0];
        match k.advance(1.0 / 60.0) {
            Beat::In(s) => assert!((s - (first - 1.0 / 60.0)).abs() < 1e-5),
            Beat::Last => panic!("too early"),
        }
        // A slow frame covers both keys.
        assert_eq!(k.advance(1.0), Beat::Last);
        assert!(k.done());
        let mut r = Keyframes::new(Preset::Open, 5, true);
        assert_eq!(r.times().len(), 1);
        assert_eq!(r.advance(1.0 / 60.0), Beat::Last);
    }

    #[test]
    fn hyprland_curves_are_the_same_springs() {
        // Every `hl.curve("os-<preset>", { type = "spring", ... })` must equal the preset.
        let lua = include_str!("../../../image/rootfs/etc/os/hypr/hyprland.lua");
        let mut seen = 0;
        for line in lua.lines().filter(|l| l.contains("hl.curve(\"os-") && l.contains("spring")) {
            let name = line.split("\"os-").nth(1).and_then(|s| s.split('"').next()).unwrap();
            let num = |key: &str| -> f32 {
                let rest = line.split(&format!("{key} = ")).nth(1).unwrap();
                rest.split(|c: char| c == ',' || c == ' ' || c == '}').next().unwrap().parse().unwrap()
            };
            let p = Preset::ALL.into_iter().find(|p| format!("{p:?}").eq_ignore_ascii_case(name)).unwrap_or_else(|| panic!("no preset {name}"));
            let (k, c) = p.stiffness_damping();
            assert_eq!(num("mass"), 1.0, "{name}");
            assert!((num("stiffness") - k).abs() <= k * 0.005, "{name}: stiffness {} vs {k}", num("stiffness"));
            assert!((num("damping") - c).abs() <= c * 0.005, "{name}: damping {} vs {c}", num("damping"));
            seen += 1;
        }
        assert!(seen >= 2, "hyprland.lua names its springs after presets");
    }

    #[test]
    fn the_calm_curve_is_hyprlands_and_eases_out() {
        let lua = include_str!("../../../image/rootfs/etc/os/hypr/hyprland.lua");
        let line = lua.lines().find(|l| l.contains("hl.curve(\"os-calm\"")).expect("os-calm in hyprland.lua");
        let nums: Vec<f32> = line.split(|c: char| !(c.is_ascii_digit() || c == '.')).filter_map(|s| s.parse().ok()).collect();
        assert_eq!(nums, CALM.to_vec(), "{line}");
        assert_eq!(calm(0.0), 0.0);
        assert_eq!(calm(1.0), 1.0);
        let mut last = 0.0;
        for i in 1..=20 {
            let v = calm(i as f32 / 20.0);
            assert!(v >= last - 1e-5, "monotone");
            last = v;
        }
        // Most of the change early, a long soft landing.
        assert!(calm(0.25) > 0.6 && calm(0.75) > 0.97, "{} {}", calm(0.25), calm(0.75));
    }

    #[test]
    fn clock_starts_at_one_frame_and_clamps_stalls() {
        let t0 = Instant::now();
        let mut c = Clock::new();
        assert!(!c.running());
        assert_eq!(c.tick_at(t0), Clock::FIRST_DT);
        assert!((c.tick_at(t0 + Duration::from_millis(83)) - 0.083).abs() < 1e-4, "a 12 fps frame is real time");
        assert_eq!(c.tick_at(t0 + Duration::from_secs(5)), Clock::MAX_DT);
        c.rest();
        assert_eq!(c.tick_at(t0 + Duration::from_secs(60)), Clock::FIRST_DT);
    }

    #[test]
    fn presence_opens_closes_and_rests() {
        let mut p = Presence::new(Preset::Pop);
        assert!(!p.visible());
        let v = p.step(true, false);
        assert!(v > 0.0 && v < 1.0 && p.moving() && p.visible(), "the first frame moves a little: {v}");
        assert_eq!(p.step(true, true), 1.0, "reduce motion lands at once");
        assert!(!p.moving());
        assert_eq!(p.step(false, true), 0.0);
        assert!(!p.visible() && !p.moving());
    }

    #[test]
    fn ramp_is_a_smoothstep() {
        assert_eq!(ramp(0.2, 0.6, 1.0), 0.0);
        assert_eq!(ramp(1.0, 0.6, 1.0), 1.0);
        assert!((ramp(0.8, 0.6, 1.0) - 0.5).abs() < 1e-6);
    }
}
