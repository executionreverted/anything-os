//! The field model (design §3.2–3.5): four luminance pools on springs, the agent state map, the
//! light presets, the thinking/tool ripple, the reply ring and the crop marks on the shell's tile
//! grid (lit by the field, brightest around the tile the agent works on). Pure maths, no I/O;
//! `uniforms` packs it for the shader (still.rs evaluates the same field on the CPU).

use crate::edge::{Edge, Tone, LEAN_FPS};
use crate::ipc::{ClientMsg, Grid, Mode};
use crate::tier::Tier;

/// Grille pitch in logical px (D13).
pub const PITCH: f32 = 24.0;
/// The field texture is the output divided by this, in logical px (§3.3).
pub const CELL: f32 = 6.0;
/// Ripple wavelength (px) and frequency (Hz): fronts travel at 144 px/s.
const RIPPLE_WAVE: f32 = 180.0;
const RIPPLE_HZ: f32 = 0.8;
/// How far a ripple front is followed before it counts as gone (exp(-d/600) is ~0.35 there).
const RIPPLE_REACH: f32 = 640.0;
/// Duration of the reply ring.
const RING_S: f32 = 1.4;
/// Minimum spacing of tool-call rings.
const TOOL_RING_GAP_S: f32 = 1.0;
/// The return-to-idle glint (§3.5). Full eases P4 there and back on its alpha spring; Lean snaps,
/// so the glint is one frame at the raised alpha and one back at rest when it ends.
const GLINT_S: f32 = 0.6;
const GLINT_GAP_S: f32 = 60.0;
/// P4's home: centred, 60 px above the bottom edge.
const P4_LIFT: f32 = 60.0;
const P4_BOX: (f32, f32) = (420.0, 180.0);
const P4_THINK_W: f32 = 720.0;

/// A damped spring on one scalar (semi-implicit Euler, substepped so 4 fps stays stable).
#[derive(Clone, Copy)]
struct Spring {
    x: f32,
    v: f32,
    target: f32,
    k: f32,
    c: f32,
}

/// DRIFT moves positions and sizes, FIELD moves alphas, dim, flow and ice (§3.4).
const DRIFT: (f32, f32) = (12.0, 7.0);
const FIELD: (f32, f32) = (36.0, 12.0);

impl Spring {
    fn new((k, c): (f32, f32), x: f32) -> Self {
        Self { x, v: 0.0, target: x, k, c }
    }

    fn step(&mut self, dt: f32) {
        let n = (dt / (1.0 / 120.0)).ceil().max(1.0);
        let h = dt / n;
        for _ in 0..n as u32 {
            self.v += (self.k * (self.target - self.x) - self.c * self.v) * h;
            self.x += self.v * h;
        }
    }

    fn snap(&mut self) {
        self.x = self.target;
        self.v = 0.0;
    }
}

/// Where a pool rests, as fractions of the output (P4 is placed in px, see `Field::p4_home`).
struct Home {
    centre: (f32, f32),
    size: (f32, f32),
    drift: (f32, f32),
    periods: (f32, f32),
    alpha: f32,
}

const HOMES: [Home; 3] = [
    Home { centre: (0.22, 0.18), size: (0.55, 0.45), drift: (0.04, 0.03), periods: (83.0, 61.0), alpha: 0.09 },
    Home { centre: (0.80, 0.84), size: (0.50, 0.40), drift: (0.03, 0.04), periods: (71.0, 53.0), alpha: 0.045 },
    Home { centre: (0.55, 0.45), size: (0.35, 0.30), drift: (0.08, 0.06), periods: (47.0, 59.0), alpha: 0.035 },
];
const P4_ALPHA: f32 = 0.05;
/// While a tool call works on something (a tile, a window), the field leans toward it: every pool's
/// centre moves this share of the way there (P4, the agent's lamp, goes all the way).
const FOCUS_PULL: f32 = 0.08;

/// Parallax (Full only: a Lean frame costs ~33 ms of CPU at 1080p, too much at pointer rate): the light
/// layer moves up to `SHIFT_MAX` px against the pointer (at the screen's edge), the grille and crop
/// marks `SHIFT_MARKS` of that, on a soft spring; `SHIFT_REST_S` after the last move it settles back
/// to the centre.
const SHIFT_MAX: f32 = 8.0;
const SHIFT_MARKS: f32 = 0.4;
const SHIFT: (f32, f32) = (40.0, 12.6);
const SHIFT_REST_S: f32 = 2.0;
/// The longest step the parallax spring takes at once.
const SHIFT_MAX_DT: f32 = 0.05;
/// Lean steps grille ripples and rings at this rate, only while they are in flight.
const RING_LEAN_FPS: f32 = 4.0;

/// A light preset (D10): where P1 goes, as fractions of the output.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Preset {
    Rest,
    KeyLeft,
    Top,
    Right,
    Low,
    Center,
    Stage,
}

impl Preset {
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "rest" => Self::Rest,
            "key_left" => Self::KeyLeft,
            "top" => Self::Top,
            "right" => Self::Right,
            "low" => Self::Low,
            "center" => Self::Center,
            "stage" => Self::Stage,
            _ => return None,
        })
    }

    /// (centre, box) in fractions of the output.
    fn place(self) -> ((f32, f32), (f32, f32)) {
        match self {
            Self::Rest => (HOMES[0].centre, HOMES[0].size),
            Self::KeyLeft => ((0.10, 0.40), (0.45, 0.75)),
            Self::Top => ((0.50, 0.04), (0.85, 0.35)),
            Self::Right => ((0.88, 0.45), (0.45, 0.75)),
            Self::Low => ((0.50, 0.96), (0.95, 0.35)),
            Self::Center => ((0.50, 0.45), (0.55, 0.50)),
            Self::Stage => ((0.50, 0.28), (0.60, 0.45)),
        }
    }
}

#[derive(Clone, Copy)]
struct Light {
    preset: Preset,
    intensity: f32,
    /// Field clock second at which it falls back to rest.
    until: Option<f32>,
}

const REST: Light = Light { preset: Preset::Rest, intensity: 1.0, until: None };

#[derive(Clone, Copy)]
struct Pool {
    cx: Spring,
    cy: Spring,
    sx: Spring,
    sy: Spring,
    a: Spring,
}

impl Pool {
    fn new(c: (f32, f32), s: (f32, f32), a: f32) -> Self {
        Self {
            cx: Spring::new(DRIFT, c.0),
            cy: Spring::new(DRIFT, c.1),
            sx: Spring::new(DRIFT, s.0),
            sy: Spring::new(DRIFT, s.1),
            a: Spring::new(FIELD, a),
        }
    }

    fn springs(&mut self) -> [&mut Spring; 5] {
        [&mut self.cx, &mut self.cy, &mut self.sx, &mut self.sy, &mut self.a]
    }

    fn aim(&mut self, c: (f32, f32), s: (f32, f32), a: f32) {
        self.cx.target = c.0;
        self.cy.target = c.1;
        self.sx.target = s.0;
        self.sy.target = s.1;
        self.a.target = a;
    }
}

/// A wave train from `origin`: fronts are emitted for `window` seconds from `start`.
#[derive(Clone, Copy)]
struct Ripple {
    origin: (f32, f32),
    start: f32,
    window: f32,
}

impl Ripple {
    fn end(&self) -> f32 {
        self.start + self.window + RIPPLE_REACH / (RIPPLE_WAVE * RIPPLE_HZ)
    }
}

#[derive(Clone, Copy)]
struct Ring {
    origin: (f32, f32),
    start: f32,
}

/// What a message changed, so the caller can pace frames.
#[derive(Default, Debug, PartialEq)]
pub struct Change {
    /// The look changed: re-render (Lean draws once, Full boosts to 60 fps).
    pub redraw: bool,
}

/// The tile the agent works on: centre and size as fractions of the output.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Focus {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

/// The light field. Times are seconds on the backdrop's own clock.
pub struct Field {
    w: f32,
    h: f32,
    mode: Mode,
    light: Light,
    focus: Option<Focus>,
    grid: Grid,
    /// 0..1: how much the crop marks around the focus tile are lit (agent thinking or in a tool).
    glow: Spring,
    floor_y: Option<f32>,
    pools: [Pool; 4],
    dim: Spring,
    flow: Spring,
    ice: Spring,
    grille: f32,
    /// Integrated `time · flow`, so a flow change never jumps the pattern.
    phase: f32,
    ripple: Option<Ripple>,
    last_tool_ring: f32,
    ring: Option<Ring>,
    glint_until: f32,
    last_glint: Option<f32>,
    /// Full drifts pools and advances the laminar term; Lean holds them.
    full: bool,
    /// No window covers the output (the return-to-idle glint shows only then).
    pub in_front: bool,
    edge: Edge,
    /// Parallax offset of the light layer (x, y px), and when the pointer last moved (field clock).
    shift: [Spring; 2],
    last_pointer: f32,
    /// The still tier draws only on changes: no parallax, and the edge light as it holds.
    still: bool,
    /// The light theme (os-ui Paper): the field is printed on paper instead of lit in a dark room.
    pub paper: bool,
    /// The edge light is not drawn (the agent pulse mode shows the agent's state itself).
    pub quiet_edge: bool,
}

impl Field {
    pub fn new(tier: Tier) -> Self {
        let full = tier == Tier::Gpu;
        let mut f = Self {
            w: 1920.0,
            h: 1080.0,
            mode: Mode::Idle,
            light: REST,
            focus: None,
            grid: Grid::default(),
            glow: Spring::new(FIELD, 0.0),
            floor_y: None,
            pools: [Pool::new((0.0, 0.0), (1.0, 1.0), 0.0); 4],
            dim: Spring::new(FIELD, 1.0),
            flow: Spring::new(FIELD, 1.0),
            ice: Spring::new(FIELD, 0.0),
            grille: 1.0,
            phase: 0.0,
            ripple: None,
            last_tool_ring: f32::NEG_INFINITY,
            ring: None,
            glint_until: f32::NEG_INFINITY,
            last_glint: None,
            full,
            in_front: true,
            edge: Edge::new(full),
            shift: [Spring::new(SHIFT, 0.0); 2],
            last_pointer: f32::NEG_INFINITY,
            still: tier == Tier::Still,
            paper: false,
            quiet_edge: false,
        };
        f.retarget(0.0);
        f.snap();
        f
    }

    /// Draws as the still tier does (turbo, or the still tier itself): no parallax, the edge light as
    /// it holds.
    pub fn set_still(&mut self, still: bool) {
        self.still = still;
        if still {
            self.last_pointer = f32::NEG_INFINITY;
            self.shift.iter_mut().for_each(|s| {
                s.target = 0.0;
                s.x = 0.0;
                s.v = 0.0;
            });
        }
    }

    /// The agent state the shell last sent.
    pub fn mode(&self) -> Mode {
        self.mode
    }

    /// The field printed on paper (the light theme) or lit in the dark.
    pub fn with_paper(mut self, paper: bool) -> Self {
        self.paper = paper;
        self
    }

    /// Sets the output size in logical px; pools are re-placed without animation.
    pub fn resize(&mut self, w: f32, h: f32) {
        if (w, h) != (self.w, self.h) {
            self.w = w.max(1.0);
            self.h = h.max(1.0);
            self.retarget(0.0);
            self.snap();
        }
    }

    fn p4_home(&self) -> (f32, f32) {
        (0.5 * self.w, self.h - P4_LIFT)
    }

    fn agent_active(&self) -> bool {
        matches!(self.mode, Mode::Listening | Mode::Thinking | Mode::Tool)
    }

    /// Applies one client message at field time `now`.
    pub fn apply(&mut self, msg: &ClientMsg, now: f32) -> Change {
        match msg {
            ClientMsg::State { mode } => self.set_mode(*mode, now),
            ClientMsg::Focus { x, y, w, h } => {
                let focus = x.zip(*y).map(|(x, y)| Focus {
                    x: x.clamp(0.0, 1.0),
                    y: y.clamp(0.0, 1.0),
                    w: w.unwrap_or(0.0).clamp(0.0, 1.0),
                    h: h.unwrap_or(0.0).clamp(0.0, 1.0),
                });
                if focus == self.focus {
                    return Change::default();
                }
                self.focus = focus;
            }
            ClientMsg::Grid(grid) => {
                let grid = Grid { cols: if grid.dx > 0.0 && grid.dy > 0.0 { grid.cols } else { 0 }, ..*grid };
                if grid == self.grid {
                    return Change::default();
                }
                self.grid = grid;
            }
            ClientMsg::Ring { x, y } => {
                let origin = (x.clamp(0.0, 1.0) * self.w, y.clamp(0.0, 1.0) * self.h);
                self.ring = Some(Ring { origin, start: now });
            }
            ClientMsg::Light { preset, intensity, ttl_s } => {
                let Some(preset) = Preset::parse(preset) else {
                    log::warn!("light: unknown preset {preset:?}");
                    return Change::default();
                };
                let ttl = ttl_s.unwrap_or(0.0).clamp(0.0, 600.0);
                self.light = Light {
                    preset,
                    intensity: intensity.unwrap_or(0.6).clamp(0.3, 1.0),
                    until: (ttl > 0.0).then_some(now + ttl),
                };
            }
            ClientMsg::Stage { on, floor_y } => {
                self.floor_y = on.then(|| floor_y.unwrap_or(0.86).clamp(0.0, 1.0));
                if *on {
                    self.mode = Mode::Stage;
                } else if self.mode == Mode::Stage {
                    self.mode = Mode::Idle;
                }
                self.edge.set(Tone::of(self.mode), now);
            }
            ClientMsg::Edge { flash } => {
                let Some(tone) = Tone::flash(flash) else {
                    log::warn!("edge: unknown flash {flash:?}");
                    return Change::default();
                };
                self.edge.flash(tone, now);
            }
            ClientMsg::Pointer { x, y } => {
                // The spring carries it from here: Lean draws while it moves (`lean_fps`), Full anyway.
                if self.full && !self.still {
                    let to = |v: Option<f32>| (0.5 - v.unwrap_or(0.5).clamp(0.0, 1.0)) * 2.0 * SHIFT_MAX;
                    self.shift[0].target = to(*x);
                    self.shift[1].target = to(*y);
                    self.last_pointer = now;
                }
                return Change::default();
            }
            ClientMsg::Lock { .. } | ClientMsg::Ping { .. } | ClientMsg::Heartbeat { .. } => return Change::default(),
        }
        self.retarget(now);
        Change { redraw: true }
    }

    fn set_mode(&mut self, mode: Mode, now: f32) {
        let was = self.mode;
        if mode == Mode::Tool && now - self.last_tool_ring >= TOOL_RING_GAP_S {
            // One ring per tool call, from wherever the agent's lamp is heading.
            self.last_tool_ring = now;
            let origin = self.p4_target();
            self.ripple = Some(Ripple { origin, start: now, window: 1.0 / RIPPLE_HZ });
        }
        if mode == was {
            return;
        }
        self.mode = mode;
        self.edge.set(Tone::of(mode), now);
        match mode {
            Mode::Thinking if was != Mode::Tool => {
                // Three fronts, then steady until a tool call.
                let origin = self.p4_home();
                self.ripple = Some(Ripple { origin, start: now, window: 3.0 / RIPPLE_HZ });
            }
            Mode::Alert | Mode::Offline | Mode::Stage => {
                self.ripple = None;
                self.ring = None;
            }
            Mode::Idle if self.glint_allowed(now) => {
                self.glint_until = now + GLINT_S;
                self.last_glint = Some(now);
            }
            _ => {}
        }
        if mode != Mode::Stage {
            self.floor_y = None;
        } else if self.floor_y.is_none() {
            self.floor_y = Some(0.86);
        }
    }

    fn glint_allowed(&self, now: f32) -> bool {
        self.in_front && self.last_glint.is_none_or(|t| now - t >= GLINT_GAP_S)
    }

    /// The light falls back to rest (D10: a window covering the output does this too).
    pub fn rest_light(&mut self, now: f32) -> bool {
        if self.light.preset == Preset::Rest {
            // A ttl on the rest light itself ends without a change, but must not stay due.
            self.light.until = None;
            return false;
        }
        self.light = REST;
        self.retarget(now);
        true
    }

    /// Drops rings in flight, so the frame drawn before going dark carries none.
    pub fn clear_rings(&mut self) {
        self.ripple = None;
        self.ring = None;
    }

    fn p4_target(&self) -> (f32, f32) {
        match (self.mode, self.focus) {
            (Mode::Tool, Some(f)) => (f.x * self.w, f.y * self.h),
            _ => self.p4_home(),
        }
    }

    /// Recomputes every spring target from mode, light and focus.
    fn retarget(&mut self, now: f32) {
        let (w, h) = (self.w, self.h);
        let toward = self.focus.filter(|_| self.mode == Mode::Tool).map(|f| (f.x * w, f.y * h));
        let lean = |c: (f32, f32)| toward.map_or(c, |t| (c.0 + (t.0 - c.0) * FOCUS_PULL, c.1 + (t.1 - c.1) * FOCUS_PULL));
        let scale = match self.mode {
            Mode::Thinking | Mode::Tool => 0.7,
            Mode::Alert => 0.6,
            Mode::Stage => 0.3,
            _ => 1.0,
        };
        for (i, home) in HOMES.iter().enumerate() {
            let c = lean((home.centre.0 * w, home.centre.1 * h));
            let s = (0.5 * home.size.0 * w, 0.5 * home.size.1 * h);
            self.pools[i].aim(c, s, home.alpha * scale);
        }
        // P1 follows the light preset while one is set.
        let light = self.light;
        let preset = match (self.mode, light.preset) {
            (Mode::Stage, Preset::Rest) => Preset::Stage,
            (_, p) => p,
        };
        if preset != Preset::Rest {
            let (c, s) = preset.place();
            let a = if self.mode == Mode::Stage && light.preset == Preset::Rest {
                0.6 * 0.18
            } else {
                light.intensity * 0.18
            };
            let a = if self.mode == Mode::Stage { a } else { a * scale };
            self.pools[0].aim(lean((c.0 * w, c.1 * h)), (0.5 * s.0 * w, 0.5 * s.1 * h), a);
        }
        let p4_alpha = match self.mode {
            Mode::Listening => 0.09,
            Mode::Thinking | Mode::Tool => 0.11,
            Mode::Alert => P4_ALPHA * 0.6,
            Mode::Stage => P4_ALPHA * 0.3,
            _ if now < self.glint_until => 0.07,
            _ => P4_ALPHA,
        };
        let p4_w = if self.mode == Mode::Thinking { P4_THINK_W } else { P4_BOX.0 };
        let c = self.p4_target();
        self.pools[3].aim(c, (0.5 * p4_w, 0.5 * P4_BOX.1), p4_alpha);

        self.ice.target = if self.agent_active() { 1.0 } else { 0.0 };
        let working = matches!(self.mode, Mode::Thinking | Mode::Tool);
        self.glow.target = if working && self.focus.is_some() { 1.0 } else { 0.0 };
        self.dim.target = if self.mode == Mode::Offline { 0.4 } else { 1.0 };
        self.flow.target = match self.mode {
            Mode::Alert | Mode::Offline => 0.0,
            Mode::Thinking | Mode::Tool => 2.0,
            _ => 1.0,
        };
        self.grille = if self.mode == Mode::Alert { 0.0 } else { 1.0 };
    }

    fn springs(&mut self) -> impl Iterator<Item = &mut Spring> {
        let [a, b, c, d] = &mut self.pools;
        [a, b, c, d]
            .into_iter()
            .flat_map(|p| p.springs())
            .chain([&mut self.dim, &mut self.flow, &mut self.ice, &mut self.glow])
    }

    /// Jumps every spring to its target (Lean: soft gradients never animate).
    pub fn snap(&mut self) {
        self.springs().for_each(Spring::snap);
    }

    /// Advances the springs and the laminar phase by `dt` (Full only).
    pub fn step(&mut self, dt: f32) {
        let dt = dt.clamp(0.0, 0.25);
        self.springs().for_each(|s| s.step(dt));
        self.step_shift(dt);
        self.phase += dt * self.flow.x.max(0.0);
    }

    /// Advances the parallax spring; the first step after a pause starts from where it was.
    fn step_shift(&mut self, dt: f32) {
        let dt = dt.min(SHIFT_MAX_DT);
        self.shift.iter_mut().for_each(|s| s.step(dt));
    }

    /// The rate Lean draws at for what is in flight (rings, the edge light's changes); 0 for none.
    pub fn lean_fps(&self, now: f32) -> f32 {
        let rings = if self.rings_active() { RING_LEAN_FPS } else { 0.0 };
        let edge = if self.edge.animating(now) { LEAN_FPS } else { 0.0 };
        rings.max(edge)
    }

    /// Housekeeping at time `now`: expires rings, the glint and a light's ttl.
    /// Returns true when the look changed and a frame is needed.
    pub fn tick(&mut self, now: f32) -> bool {
        let mut changed = false;
        if self.ripple.is_some_and(|r| now >= r.end()) {
            self.ripple = None;
            changed = true;
        }
        if self.ring.is_some_and(|r| now - r.start >= RING_S) {
            self.ring = None;
            changed = true;
        }
        if self.light.until.is_some_and(|t| now >= t) {
            changed |= self.rest_light(now);
        }
        if self.edge.settles_at().is_some_and(|t| now >= t) {
            changed |= self.edge.expire(now);
        }
        if now - self.last_pointer >= SHIFT_REST_S {
            self.last_pointer = f32::NEG_INFINITY;
            self.shift.iter_mut().for_each(|s| s.target = 0.0);
        }
        if self.glint_until.is_finite() && now >= self.glint_until {
            self.glint_until = f32::NEG_INFINITY;
            self.retarget(now);
            changed = true;
        }
        changed
    }

    /// A ripple or ring is in flight (Lean steps these at 4 fps).
    pub fn rings_active(&self) -> bool {
        self.ripple.is_some() || self.ring.is_some()
    }

    /// Seconds until the glint, a light ttl, the edge light's settling or the parallax's return to
    /// the centre needs attention, if any.
    pub fn next_deadline(&self, now: f32) -> Option<f32> {
        let glint = self.glint_until.is_finite().then_some(self.glint_until);
        let rest = self.last_pointer.is_finite().then_some(self.last_pointer + SHIFT_REST_S);
        [glint, self.light.until, self.edge.settles_at(), rest].into_iter().flatten().map(|t| (t - now).max(0.0)).reduce(f32::min)
    }

    /// Pool centre including the Full-tier drift at time `now`.
    fn pool_centre(&self, i: usize, now: f32) -> (f32, f32) {
        let p = &self.pools[i];
        let (mut x, mut y) = (p.cx.x, p.cy.x);
        if self.full && i < 3 && !matches!(self.mode, Mode::Offline | Mode::Stage) {
            let home = &HOMES[i];
            let tau = std::f32::consts::TAU;
            x += home.drift.0 * self.w * (tau * now / home.periods.0).sin();
            y += home.drift.1 * self.h * (tau * now / home.periods.1).sin();
        }
        (x, y)
    }

    /// The uniform block for the shader at time `now` (layout mirrors `U` in field.wgsl).
    pub fn uniforms(&self, now: f32, scale: f32) -> Uniforms {
        let floor = self.floor_y.map_or(-1.0, |f| f * self.h);
        let mut u = Uniforms {
            res: [self.w, self.h, scale, self.grille],
            misc: [self.phase, self.dim.x, self.ice.x.clamp(0.0, 1.0), floor],
            ..Uniforms::default()
        };
        let g = self.grid;
        u.grid = [g.x, g.y, g.dx, g.dy];
        u.marks = [g.cols as f32, g.top, if g.edit { 1.0 } else { 0.0 }, self.glow.x.clamp(0.0, 1.0)];
        let [r, gr, b] = if self.quiet_edge {
            [0.0; 3]
        } else if self.still {
            self.edge.held()
        } else {
            self.edge.light(now)
        };
        u.edge = [r, gr, b, if self.paper { 1.0 } else { 0.0 }];
        let (sx, sy) = (self.shift[0].x, self.shift[1].x);
        u.shift = [sx, sy, sx * SHIFT_MARKS, sy * SHIFT_MARKS];
        if let Some(f) = self.focus {
            let (cx, cy, hw, hh) = (f.x * self.w, f.y * self.h, 0.5 * f.w * self.w, 0.5 * f.h * self.h);
            u.focus = [cx - hw, cy - hh, cx + hw, cy + hh];
        }
        if let Some(r) = self.ripple {
            u.ripple = [r.origin.0, r.origin.1, now - r.start, r.window];
        }
        if let Some(r) = self.ring {
            u.ring = [r.origin.0, r.origin.1, ((now - r.start) / RING_S).clamp(0.0, 1.0), 1.0];
        }
        for i in 0..4 {
            let (cx, cy) = self.pool_centre(i, now);
            let p = &self.pools[i];
            u.pools[i] = [cx, cy, p.sx.x.max(1.0), p.sy.x.max(1.0)];
            u.alpha[i] = p.a.x.max(0.0);
        }
        u
    }
}

/// The shader's uniform block: 16 vec4s.
#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Uniforms {
    /// logical w, logical h, physical px per logical px, grille on (1) / off (0)
    pub res: [f32; 4],
    /// laminar phase, dim, ice, floor row y in px (< 0: whole grille)
    pub misc: [f32; 4],
    /// ripple origin x, y, seconds since start, emission window (0: none)
    pub ripple: [f32; 4],
    /// ring origin x, y, ring_t 0..1, on
    pub ring: [f32; 4],
    /// per pool: centre x, y, half-size x, y
    pub pools: [[f32; 4]; 4],
    pub alpha: [f32; 4],
    /// crop marks: first mark x, y, column step, row step (logical px)
    pub grid: [f32; 4],
    /// crop marks: columns (0: none), top limit y, edit mode (1/0), focus glow 0..1
    pub marks: [f32; 4],
    /// the focus tile's rect: x0, y0, x1, y1 (logical px)
    pub focus: [f32; 4],
    /// the edge light: colour × strength (premultiplied, 0..1); w: 1 on paper (the light theme)
    pub edge: [f32; 4],
    /// parallax: light layer x, y, then grille and marks x, y (logical px)
    pub shift: [f32; 4],
    /// a dot mode (scene/mod.rs): cell pitch in device px, on (1) / off (0), the cell shape
    /// (`Shape::index`), the grid's angle (radians; 0: anchored at the top left)
    pub scene: [f32; 4],
    /// the dot mode's own ground (sRGB 0..1) under its cells, w 1; w 0: the desk
    pub ground: [f32; 4],
}

impl Uniforms {
    pub const SIZE: usize = std::mem::size_of::<Self>();

    pub fn bytes(&self) -> [u8; Self::SIZE] {
        let mut out = [0u8; Self::SIZE];
        let floats = self.res.iter().chain(&self.misc).chain(&self.ripple).chain(&self.ring);
        let floats = floats.chain(self.pools.iter().flatten()).chain(&self.alpha);
        let floats = floats.chain(&self.grid).chain(&self.marks).chain(&self.focus);
        let floats = floats.chain(&self.edge).chain(&self.shift).chain(&self.scene).chain(&self.ground);
        for (chunk, f) in out.as_chunks_mut::<4>().0.iter_mut().zip(floats) {
            *chunk = f.to_ne_bytes();
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn idle() -> Field {
        let mut f = Field::new(Tier::Cpu);
        f.resize(1920.0, 1080.0);
        f
    }

    #[test]
    fn parallax_follows_the_pointer_then_settles_to_the_centre() {
        let mut f = Field::new(Tier::Gpu);
        f.resize(1920.0, 1080.0);
        // Pointer at the right edge, top: the light moves left and down.
        f.apply(&ClientMsg::Pointer { x: Some(1.0), y: Some(0.0) }, 0.0);
        assert_eq!((f.shift[0].target, f.shift[1].target), (-SHIFT_MAX, SHIFT_MAX));
        for _ in 0..60 {
            f.step(1.0 / 30.0);
        }
        let u = f.uniforms(2.0, 1.0);
        assert!((u.shift[0] + SHIFT_MAX).abs() < 0.1 && (u.shift[2] + SHIFT_MAX * SHIFT_MARKS).abs() < 0.1, "{:?}", u.shift);
        assert_eq!(f.next_deadline(1.0), Some(SHIFT_REST_S - 1.0));
        assert!(!f.tick(SHIFT_REST_S));
        assert_eq!(f.shift[0].target, 0.0, "back to the centre after a still pointer");
        assert_eq!(f.next_deadline(SHIFT_REST_S), None);

        // Lean and still frames cost too much at pointer rate: no parallax there.
        for tier in [Tier::Cpu, Tier::Still] {
            let mut f = Field::new(tier);
            f.apply(&ClientMsg::Pointer { x: Some(1.0), y: Some(1.0) }, 0.0);
            assert_eq!((f.shift[0].target, f.lean_fps(0.0)), (0.0, 0.0), "{tier:?}");
        }
        // Turbo on the GPU tier draws as the still tier does.
        let mut turbo = Field::new(Tier::Gpu);
        turbo.apply(&ClientMsg::Pointer { x: Some(1.0), y: Some(0.0) }, 0.0);
        turbo.set_still(true);
        assert_eq!(turbo.shift[0].target, 0.0, "turbo drops the parallax at once");
        turbo.apply(&ClientMsg::Pointer { x: Some(1.0), y: Some(0.0) }, 1.0);
        assert_eq!(turbo.shift[0].target, 0.0, "and takes no more");
        let mut still = Field::new(Tier::Still);
        still.apply(&ClientMsg::State { mode: Mode::Alert }, 0.0);
        assert!(still.uniforms(0.0, 1.0).edge[0] > 0.1, "the still tier draws the tone as it holds");
    }

    #[test]
    fn the_edge_light_follows_the_agent_state() {
        let mut f = idle();
        f.apply(&ClientMsg::State { mode: Mode::Thinking }, 0.0);
        let u = f.uniforms(1.0, 1.0);
        assert!(u.edge[0] > u.edge[2] && u.edge[2] > 0.0, "amber {:?}", u.edge);
        assert_eq!(f.lean_fps(0.3), LEAN_FPS, "the fade-in in keyframes");
        assert_eq!(f.uniforms(1.0, 1.0).edge, f.uniforms(4.0, 1.0).edge, "Lean holds it without breathing");
        f.apply(&ClientMsg::State { mode: Mode::Idle }, 10.0);
        assert!(f.lean_fps(10.2) > 0.0 && f.next_deadline(10.0).is_some());
        assert!(f.tick(11.0), "the frame that shows it dark");
        assert_eq!(f.uniforms(11.0, 1.0).edge, [0.0; 4]);
        f.apply(&ClientMsg::Edge { flash: "done".into() }, 20.0);
        assert!(f.uniforms(20.1, 1.0).edge[2] > 0.1);
        assert!(f.tick(22.0) && f.lean_fps(22.0) == 0.0);
    }

    #[test]
    fn the_agent_pulse_mode_keeps_the_edge_dark() {
        let mut f = idle();
        f.quiet_edge = true;
        f.apply(&ClientMsg::State { mode: Mode::Thinking }, 0.0);
        assert_eq!(&f.uniforms(1.0, 1.0).edge[..3], &[0.0; 3]);
        f.quiet_edge = false;
        assert!(f.uniforms(1.0, 1.0).edge[0] > 0.0, "the other modes keep it");
    }

    #[test]
    fn uniform_block_is_sixteen_vec4s() {
        assert_eq!(Uniforms::SIZE, 16 * 16);
    }

    #[test]
    fn idle_alphas_match_the_pool_table() {
        let u = idle().uniforms(0.0, 1.0);
        assert_eq!(u.alpha, [0.09, 0.045, 0.035, 0.05]);
        assert_eq!(u.misc[2], 0.0, "no ice at idle");
    }

    #[test]
    fn lean_pools_do_not_drift() {
        let f = idle();
        assert_eq!(f.uniforms(0.0, 1.0).pools, f.uniforms(30.0, 1.0).pools);
    }

    #[test]
    fn thinking_emits_three_fronts_then_holds() {
        let mut f = idle();
        f.apply(&ClientMsg::State { mode: Mode::Thinking }, 0.0);
        f.snap();
        let u = f.uniforms(0.0, 1.0);
        assert_eq!(u.alpha[3], 0.11);
        assert!((u.pools[3][2] - 360.0).abs() < 1e-3);
        assert!((u.ripple[3] - 3.75).abs() < 1e-4);
        assert!(f.rings_active());
        assert!(f.tick(1.0), "the edge light has risen: one frame shows it");
        assert!(!f.tick(5.0));
        assert!(f.tick(9.0), "ripple ends once its fronts have travelled");
        assert!(!f.rings_active());
    }

    #[test]
    fn lean_glint_is_one_raised_frame_on_return_to_idle() {
        let mut f = idle();
        f.apply(&ClientMsg::State { mode: Mode::Thinking }, 0.0);
        f.apply(&ClientMsg::State { mode: Mode::Idle }, 1.0);
        f.snap();
        assert_eq!(f.uniforms(1.0, 1.0).alpha[3], 0.07);
        // The edge light's fade-out may end first; the glint's end is a deadline either way.
        assert!(f.next_deadline(1.0).is_some_and(|d| d <= GLINT_S));
        f.tick(1.0 + GLINT_S - 0.01);
        assert!(f.tick(1.0 + GLINT_S), "the glint's end is a frame of its own");
        f.snap();
        assert_eq!(f.uniforms(2.0, 1.0).alpha[3], P4_ALPHA);
        f.apply(&ClientMsg::State { mode: Mode::Thinking }, 2.0);
        f.apply(&ClientMsg::State { mode: Mode::Idle }, 3.0);
        f.snap();
        assert_eq!(f.uniforms(3.0, 1.0).alpha[3], P4_ALPHA, "at most once per 60 s");
    }

    #[test]
    fn tool_rings_are_rate_limited() {
        let mut f = idle();
        f.apply(&ClientMsg::State { mode: Mode::Tool }, 0.0);
        f.apply(&ClientMsg::State { mode: Mode::Tool }, 0.5);
        assert_eq!(f.ripple.unwrap().start, 0.0);
        f.apply(&ClientMsg::State { mode: Mode::Tool }, 1.2);
        assert_eq!(f.ripple.unwrap().start, 1.2);
    }

    #[test]
    fn tool_moves_p4_to_focus() {
        let mut f = idle();
        f.apply(&ClientMsg::Focus { x: Some(0.25), y: Some(0.5), w: None, h: None }, 0.0);
        f.apply(&ClientMsg::State { mode: Mode::Tool }, 0.0);
        for _ in 0..60 {
            f.step(1.0 / 30.0);
        }
        let u = f.uniforms(2.0, 1.0);
        assert!((u.pools[3][0] - 480.0).abs() < 8.0 && (u.pools[3][1] - 540.0).abs() < 8.0);
    }

    #[test]
    fn the_field_leans_toward_the_focus_only_while_a_tool_runs() {
        let mut f = idle();
        let home = f.pools[0].cx.target;
        f.apply(&ClientMsg::Focus { x: Some(0.9), y: Some(0.5), w: Some(0.1), h: Some(0.1) }, 0.0);
        f.apply(&ClientMsg::State { mode: Mode::Thinking }, 0.0);
        assert_eq!(f.pools[0].cx.target, home, "thinking: the field stays where it is");
        f.apply(&ClientMsg::State { mode: Mode::Tool }, 0.0);
        let leaned = home + (0.9 * 1920.0 - home) * FOCUS_PULL;
        assert!((f.pools[0].cx.target - leaned).abs() < 1e-3, "{} vs {leaned}", f.pools[0].cx.target);
        f.apply(&ClientMsg::Focus { x: None, y: None, w: None, h: None }, 0.0);
        assert_eq!(f.pools[0].cx.target, home, "the call ended: back home");
    }

    #[test]
    fn alert_hides_the_grille_and_offline_dims() {
        let mut f = idle();
        f.apply(&ClientMsg::State { mode: Mode::Alert }, 0.0);
        f.snap();
        let u = f.uniforms(0.0, 1.0);
        assert_eq!(u.res[3], 0.0);
        assert!((u.alpha[0] - 0.054).abs() < 1e-6);
        f.apply(&ClientMsg::State { mode: Mode::Offline }, 1.0);
        f.snap();
        assert_eq!(f.uniforms(1.0, 1.0).misc[1], 0.4);
    }

    #[test]
    fn light_ttl_falls_back_to_rest() {
        let mut f = idle();
        let msg = ClientMsg::Light { preset: "center".into(), intensity: Some(1.0), ttl_s: Some(10.0) };
        f.apply(&msg, 0.0);
        f.snap();
        assert!((f.uniforms(0.0, 1.0).pools[0][0] - 960.0).abs() < 1e-3);
        assert!(f.tick(10.0));
        f.snap();
        assert_eq!(f.uniforms(10.0, 1.0).alpha[0], 0.09);
        assert_eq!(f.next_deadline(10.0), None);
        // A ttl on the rest light ends without a frame and leaves nothing due.
        f.apply(&ClientMsg::Light { preset: "rest".into(), intensity: None, ttl_s: Some(5.0) }, 20.0);
        assert!(!f.tick(25.0));
        assert_eq!(f.next_deadline(25.0), None);
    }

    #[test]
    fn stage_shows_only_the_floor_row() {
        let mut f = idle();
        f.apply(&ClientMsg::Stage { on: true, floor_y: Some(0.86) }, 0.0);
        let u = f.uniforms(0.0, 1.0);
        assert!((u.misc[3] - 0.86 * 1080.0).abs() < 1e-3);
        f.apply(&ClientMsg::Stage { on: false, floor_y: None }, 1.0);
        assert_eq!(f.uniforms(1.0, 1.0).misc[3], -1.0);
    }

    #[test]
    fn springs_settle_on_both_constants() {
        let mut s = Spring::new(DRIFT, 0.0);
        s.target = 1.0;
        for _ in 0..(3 * 30) {
            s.step(1.0 / 30.0);
        }
        assert!((s.x - 1.0).abs() < 0.01 && s.v.abs() < 0.04);
        let mut s = Spring::new(FIELD, 0.0);
        s.target = 1.0;
        for _ in 0..6 {
            s.step(0.25);
        }
        assert!((s.x - 1.0).abs() < 0.01, "stable at 4 fps steps");
    }

    fn grid() -> Grid {
        Grid { x: 93.0, y: 69.0, dx: 222.0, dy: 182.0, cols: 6, top: 60.0, edit: false }
    }

    #[test]
    fn grid_reaches_the_uniforms_and_repeats_are_free() {
        let mut f = idle();
        assert_eq!(f.uniforms(0.0, 1.0).marks[0], 0.0, "no marks before the shell sends its grid");
        assert!(f.apply(&ClientMsg::Grid(grid()), 0.0).redraw);
        assert!(!f.apply(&ClientMsg::Grid(grid()), 0.1).redraw, "an unchanged grid costs no frame");
        let u = f.uniforms(0.0, 1.0);
        assert_eq!(u.grid, [93.0, 69.0, 222.0, 182.0]);
        assert_eq!(u.marks, [6.0, 60.0, 0.0, 0.0]);
        let bad = Grid { dx: 0.0, ..grid() };
        f.apply(&ClientMsg::Grid(bad), 0.2);
        assert_eq!(f.uniforms(0.2, 1.0).marks[0], 0.0, "a degenerate grid hides the marks");
    }

    #[test]
    fn focus_glow_follows_the_working_agent() {
        let mut f = idle();
        let focus = ClientMsg::Focus { x: Some(0.25), y: Some(0.5), w: Some(0.1), h: Some(0.2) };
        f.apply(&focus, 0.0);
        f.snap();
        let u = f.uniforms(0.0, 1.0);
        assert_eq!(u.marks[3], 0.0, "idle: the focus tile is not lit");
        assert!((u.focus[0] - 384.0).abs() < 1e-3 && (u.focus[3] - 648.0).abs() < 1e-3);
        f.apply(&ClientMsg::State { mode: Mode::Thinking }, 1.0);
        f.snap();
        assert_eq!(f.uniforms(1.0, 1.0).marks[3], 1.0);
        f.apply(&ClientMsg::State { mode: Mode::Idle }, 2.0);
        f.snap();
        assert_eq!(f.uniforms(2.0, 1.0).marks[3], 0.0);
    }
}
