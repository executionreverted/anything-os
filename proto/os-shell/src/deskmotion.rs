//! Desktop motion (design §6, W12): every tile rides springs from os-ui's motion core.
//!
//! - **Layout.** Each tile's grid rect is a `RectSpring` (LAYOUT); reorder, resize, `arrange` and
//!   reflow retarget it and keep its velocity. Neighbours of a tile that just left wait a beat and
//!   follow in a short stagger, so the hole visibly closes behind the leaver.
//! - **Arrival.** On startup tiles cascade in from the grid's top-left corner (SETTLE): the paper
//!   grows from 10 px inside its rect and rises 12 px while it fades in.
//! - **Workspace switch.** A calm crossfade in step with Hyprland's (`workspaces` in hyprland.lua: the
//!   os-calm curve for `SWITCH_SECS`, a 1% drift): the outgoing tiles fade out drifting `SWITCH_DRIFT` px
//!   toward the lower number's side while the incoming ones fade in from the other side, content drawn
//!   all the way, no stagger. A tile on both workspaces stays (and glides to its new slot, TUCK, if it
//!   has one); the desktop seam in the workspace's hue crossfades with its scene. The fade starts as far
//!   in as Hyprland's event is old. Lean draws two frames of it (the first, then the end at
//!   `SWITCH_SECS_LEAN`); reduce-motion swaps the scenes in one frame.
//! - **Arrival of a new tile.** A tile the agent just made prints in (tile.rs): the frame appears
//!   (SNAP), then a print head sweeps down the body (GLIDE) and the content settles up behind it.
//!   A tile the agent built in front of the user (live.rs) needs neither: the ghost that held its
//!   place becomes the tile where it stands and its content resolves over the skeleton (GLIDE).
//! - **Leaving.** A removed tile keeps its rect while its paper shrinks and fades (CLOSE).
//! - **Edit drag.** The held tile follows the pointer 1:1 and lifts (POP): its paper grows 6 px
//!   and brightens, the rest dims a little; resized from its grip, its frame follows the pointer the
//!   same way. The cell rect it will land on shows under it, and the tiles it would push glide to
//!   where they would go (LAYOUT). Released, it is thrown into its cell with the pointer's velocity
//!   (SETTLE; on Lean in 3 keys, cut with reduced motion). No tilt, no shadow.
//! - **Press (Full).** Down sinks the tile 2 px (SNAP); release springs back with a PRESS kick.
//! - **Detail.** expanded.rs: a shared-element morph from the tile's live rect; the rest of the
//!   grid recedes (paper shrinks 5 px) under the scrim.
//! - **Many tiles (virtualised).** Every tile is laid out, but only those in the band (the viewport
//!   plus one screen above and below, `band`) have springs; the others are parked (`park`): no
//!   springs, no element, no ticks. A parked tile that scrolls back into the band starts at rest in
//!   its cell, with no arrival cascade.
//! - **Gravity rail.** gravity.rs, rail.rs: while a window has focus the tiles leave the grid for the
//!   right-hand rail. Those in the rail glide to their rail rects on a short critically damped spring
//!   (TUCK, ~240 ms) and glide back to their cells when the bento returns; the others are parked, so
//!   they cost nothing and come back at rest. A re-rank on a focus change moves them the same way.
//! - **Scroll morph.** A tile crossing the top or bottom edge of the viewport eases in (or out) with a
//!   small paper inset, a few px of lag and a fade (`scroll_morph`). It is a function of where the
//!   tile is on screen, so it rides the SCROLL spring: no springs of its own and no frames when the
//!   scroll rests. Reduce-motion (turbo forces it) draws tiles as they are.
//!
//! Frames: a step happens at the top of each desktop frame; Full asks for vsync frames while
//! anything moves, Lean draws at `Keyframes` instants on a timer that refreshes only the desktop
//! surface. Idle: no springs move, no frames.
use crate::Shell;
use gpui::{AnyWindowHandle, Context, SharedString};
use os_ui::motion::{self, ramp, Animated, Beat, Cascade, Clock, Keyframes, Mode, Preset, RectSpring, Spring, Stagger};
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// Paper inset at the start of an arrival, and the rise.
const ARRIVE_INSET: f32 = 10.0;
const ARRIVE_RISE: f32 = 12.0;
/// Paper inset at the end of a leave.
const LEAVE_INSET: f32 = 14.0;
/// Paper growth of a held tile.
const LIFT_GROW: f32 = 6.0;
/// Paper inset of the receded grid behind the detail view.
const RECEDE_INSET: f32 = 5.0;
/// Press travel in px.
const PRESS_PX: f32 = 2.0;
/// Release kick (px/s, upward).
const PRESS_KICK: f32 = -40.0;
/// Content rises this far behind the print head.
pub(crate) const PRINT_RISE: f32 = 8.0;
/// Lean frame interval for open-ended motion (scroll, drag).
const LEAN_FRAME: f32 = 1.0 / 30.0;
/// The same under turbo (os_ui perf.rs): 20 frames a second for scroll and drag.
const TURBO_FRAME: f32 = 1.0 / 20.0;

/// The frame interval Lean draws open-ended motion at.
pub(crate) fn lean_frame(turbo: bool) -> f32 {
    if turbo {
        TURBO_FRAME
    } else {
        LEAN_FRAME
    }
}
/// Screens of margin above and below the viewport whose tiles keep their springs and data (`band`).
pub(crate) const BAND_SCREENS: f32 = 1.0;
/// Height of the zone at the viewport's top and bottom edge where a tile eases in or out (px).
const MORPH_EDGE: f32 = 96.0;
/// At the very edge: paper inset (px), lag (px) and opacity of a tile easing in or out.
const MORPH_INSET: f32 = 8.0;
const MORPH_LAG: f32 = 14.0;
const MORPH_ALPHA: f32 = 0.3;

/// The band of content y (before scroll) whose tiles are live: the viewport plus `BAND_SCREENS` of
/// margin above and below.
pub(crate) fn band(scroll: f32, view_h: f32) -> (f32, f32) {
    let m = view_h.max(0.0) * BAND_SCREENS;
    (scroll - m, scroll + view_h + m)
}

/// A rect `y`..`y + h` meets the band.
pub(crate) fn in_band(y: f32, h: f32, band: (f32, f32)) -> bool {
    y + h > band.0 && y < band.1
}

/// How a tile is eased at the viewport's edges: paper inset (px), y offset (px) and opacity factor.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ScrollMorph {
    pub inset: f32,
    pub dy: f32,
    pub alpha: f32,
}

impl ScrollMorph {
    pub const NONE: ScrollMorph = ScrollMorph { inset: 0.0, dy: 0.0, alpha: 1.0 };
}

/// The scroll morph of a tile drawn at screen `y`..`y + h` in a viewport `view_h` tall: whole when
/// it is more than `MORPH_EDGE` px inside both edges; toward an edge it insets, lags behind (lower
/// at the bottom, higher at the top) and fades, on a smoothstep. Reduce-motion: none.
pub(crate) fn scroll_morph(y: f32, h: f32, view_h: f32, mode: Mode) -> ScrollMorph {
    if mode.reduce || view_h <= 0.0 {
        return ScrollMorph::NONE;
    }
    // How far in from each edge the tile reaches, in edge zones (1 = all the way in).
    let from_bottom = ((view_h - y) / MORPH_EDGE).clamp(0.0, 1.0);
    let from_top = ((y + h) / MORPH_EDGE).clamp(0.0, 1.0);
    let (t, dir) = if from_bottom <= from_top { (from_bottom, 1.0) } else { (from_top, -1.0) };
    if t >= 1.0 {
        return ScrollMorph::NONE;
    }
    let e = t * t * (3.0 - 2.0 * t);
    let out = 1.0 - e;
    ScrollMorph { inset: MORPH_INSET * out, dy: dir * MORPH_LAG * out, alpha: motion::mix(MORPH_ALPHA, 1.0, e) }
}

/// A workspace switch's crossfade: Hyprland's `workspaces` animation (speed 2.0 / 1.4 on os-calm).
pub(crate) const SWITCH_SECS: f32 = 0.2;
pub(crate) const SWITCH_SECS_LEAN: f32 = 0.14;
/// How far the scenes drift in the switch's direction while they fade (px).
const SWITCH_DRIFT: f32 = 10.0;

/// One tile's springs. Rects are in content coordinates (y before scroll).
pub(crate) struct TileMotion {
    pub rect: RectSpring,
    /// 0 → 1 while arriving, 1 → 0 while leaving.
    pub presence: Spring,
    /// Print-in progress, 0 → 1 (None when the tile did not print in).
    pub reveal: Option<Spring>,
    /// Live generation: the content resolving over the skeleton, 0 → 1.
    pub resolve: Option<Spring>,
    /// Live generation: the skeleton stays until the tile's data arrives (`resolve`).
    held: bool,
    pub lift: Spring,
    /// Press depth in px.
    pub press: Spring,
    /// Released from a drag: the next retarget settles with the thrown velocity.
    thrown: bool,
    /// For the leaving frame.
    pub title: SharedString,
    /// Its plate: a leaving tile keeps its hue chip.
    pub plate: Option<os_ui::style::Plate>,
    /// Leaving in a workspace switch: the tile still exists, so its content is drawn as it fades out.
    scene_id: Option<String>,
    /// Part of a workspace switch's crossfade: its opacity and x drift from the start to the end.
    fade: Option<SceneFade>,
}

/// A workspace switch: the direction of travel (+1 toward a higher number: the new scene comes in
/// from the right) and when Hyprland reported it.
#[derive(Clone, Copy, Debug)]
struct Switch {
    dir: f32,
    at: Option<Instant>,
}

/// A workspace switch's crossfade in progress: `t` of `secs` seconds on the calm curve.
#[derive(Clone, Copy, Debug)]
struct Fade {
    dir: f32,
    t: f32,
    secs: f32,
}

impl Fade {
    fn progress(&self) -> f32 {
        motion::calm(self.t / self.secs)
    }
}

/// One tile's part in a crossfade: opacity and x drift (px) at its start and end.
#[derive(Clone, Copy, Debug)]
struct SceneFade {
    alpha: (f32, f32),
    dx: (f32, f32),
}

impl SceneFade {
    fn at(&self, p: f32) -> (f32, f32) {
        (motion::mix(self.alpha.0, self.alpha.1, p), motion::mix(self.dx.0, self.dx.1, p))
    }
}

/// The desktop seam: a thin rule in the active workspace's plate hue under the top bar. On a switch the
/// old seam fades out with its scene and the new one in.
pub(crate) struct Seam {
    pub from: Option<os_ui::style::Plate>,
    pub to: Option<os_ui::style::Plate>,
}

impl TileMotion {
    fn new(rect: (f32, f32, f32, f32), presence: f32) -> Self {
        TileMotion {
            rect: RectSpring::at(Preset::Layout, rect, os_ui::style::RADIUS),
            presence: Spring::ratio(Preset::Settle, presence),
            reveal: None,
            resolve: None,
            held: false,
            lift: Spring::ratio(Preset::Pop, 0.0),
            press: Spring::px(Preset::Snap, 0.0),
            thrown: false,
            title: SharedString::default(),
            plate: None,
            scene_id: None,
            fade: None,
        }
    }

    /// Steps every spring (non-short-circuit). `snap_input`: lift and press are single frames.
    fn step(&mut self, dt: f32, m: Mode) -> bool {
        let input = m.reduce || m.lean;
        let mut moving = self.rect.step(dt, m.reduce) | self.presence.step(dt, m.reduce && m.lean);
        moving |= self.lift.step(dt, input) | self.press.step(dt, input);
        for slot in [&mut self.reveal, &mut self.resolve] {
            if let Some(r) = slot.as_mut() {
                moving |= r.step(dt, m.reduce);
                if r.at_rest() {
                    *slot = None;
                }
            }
        }
        moving
    }

    fn settle(&mut self) {
        self.rect.settle();
        self.presence.settle();
        self.lift.settle();
        self.press.settle();
        self.reveal = None;
        self.resolve = None;
    }
}

/// How a tile is drawn this frame (screen coordinates; the paper grows by `grow` on each side
/// while the content box keeps its size).
#[derive(Clone, Copy, Debug)]
pub(crate) struct TileDraw {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub grow: f32,
    pub opacity: f32,
    /// Print-in progress while printing.
    pub reveal: Option<f32>,
    /// Live generation: how far the content has resolved over the skeleton.
    pub resolve: Option<f32>,
    pub lift: f32,
}

/// The desktop surface's motion state.
pub(crate) struct DeskMotion {
    pub tiles: HashMap<String, TileMotion>,
    /// Tiles laid out outside the band (`band`): no springs until they come back into it.
    parked: std::collections::HashSet<String>,
    /// Removed tiles on their way out.
    pub leaving: Vec<TileMotion>,
    pub scroll: Spring,
    /// Edit mode's chrome (resize grips, size and delete keys): 0 hidden, 1 shown.
    pub edit: Spring,
    clock: Clock,
    keys: Option<Keyframes>,
    tick_pending: bool,
    /// A one-off Lean redraw this many seconds from now (a dot flash ending), when nothing moves.
    wake: Option<f32>,
    /// The desktop window (Lean frames refresh only it).
    pub surface: Option<AnyWindowHandle>,
    /// The tile under a pointer press (Full press physics).
    pub pressed: Option<String>,
    /// Pointer velocity while dragging (px/s), for the throw on release.
    ptr: Option<(f32, f32, Instant)>,
    pub ptr_vel: (f32, f32),
    pub mode: Mode,
    /// A tile left this frame: the others follow after a beat.
    left_now: bool,
    reflow_i: usize,
    cascade: Option<Cascade>,
    /// A workspace switch waiting for the next desktop frame.
    scene: Option<Switch>,
    /// This frame swaps scenes.
    swap: bool,
    /// The crossfade of the last switch, while it runs.
    fade: Option<Fade>,
    pub seam: Seam,
    /// The Gravity rail is drawn (rail.rs): retargets glide on TUCK.
    pub rail: bool,
}

impl DeskMotion {
    pub fn new() -> Self {
        DeskMotion {
            tiles: HashMap::new(),
            parked: Default::default(),
            leaving: Vec::new(),
            scroll: Spring::px(Preset::Scroll, 0.0),
            edit: Spring::ratio(Preset::Snap, 0.0),
            clock: Clock::new(),
            keys: None,
            tick_pending: false,
            wake: None,
            surface: None,
            pressed: None,
            ptr: None,
            ptr_vel: (0.0, 0.0),
            mode: Mode { lean: false, reduce: false },
            left_now: false,
            reflow_i: 0,
            cascade: None,
            scene: None,
            swap: false,
            fade: None,
            seam: Seam { from: None, to: None },
            rail: false,
        }
    }

    /// A rail frame (rail.rs): a pending workspace switch has nothing to crossfade (the rail is ranked
    /// around the window, not the workspace), and the tiles that are not in the rail are parked.
    pub fn rail_frame(&mut self, keep: &[&str]) {
        self.scene = None;
        if self.fade.is_some() {
            self.end_fade();
        }
        self.swap = false;
        let gone: Vec<String> = self.tiles.keys().filter(|id| !keep.contains(&id.as_str())).cloned().collect();
        for id in gone {
            self.park(&id);
        }
    }

    /// The active workspace changed from `from` to `to` (Hyprland reported it `at`; `hues`: the two
    /// workspaces' plates): the next desktop frame swaps the tile sets.
    pub fn scene_change(&mut self, from: Option<i64>, to: Option<i64>, at: Option<Instant>, hues: (Option<os_ui::style::Plate>, Option<os_ui::style::Plate>)) {
        let dir = if to < from { -1.0 } else { 1.0 };
        self.scene = Some(Switch { dir, at });
        self.seam.from = hues.0;
        self.seam.to = hues.1;
    }

    /// The crossfade's progress (1 at rest).
    fn fade_progress(&self) -> f32 {
        self.fade.map_or(1.0, |f| f.progress())
    }

    /// A switch is crossfading.
    pub fn switching(&self) -> bool {
        self.fade.is_some()
    }

    /// The seams to draw: (hue, x drift in px, opacity).
    pub fn seam_parts(&self) -> Vec<(os_ui::style::Plate, f32, f32)> {
        let Some(f) = self.fade else { return self.seam.to.map(|h| (h, 0.0, 1.0)).into_iter().collect() };
        let p = f.progress();
        let mut out: Vec<_> = self.seam.from.map(|h| (h, -f.dir * SWITCH_DRIFT * p, 1.0 - p)).into_iter().collect();
        out.extend(self.seam.to.map(|h| (h, f.dir * SWITCH_DRIFT * (1.0 - p), p)));
        out
    }

    /// The crossfade is over: the incoming tiles are simply there and the outgoing ones gone.
    fn end_fade(&mut self) {
        self.fade = None;
        self.tiles.values_mut().for_each(|t| t.fade = None);
        self.leaving.retain(|l| l.scene_id.is_none());
    }

    /// Takes a switch waiting for this frame: the crossfade starts as far in as Hyprland's event is old
    /// (Lean: its last key at the end; reduce-motion: none, the scenes swap at once). A tile already in a
    /// crossfade carries on from where it is. Then the tiles that are not `targets` leave: those of the
    /// old scene fade out, a removed one shrinks and fades (CLOSE). True when something left.
    fn prune(&mut self, targets: &[(&str, (f32, f32, f32, f32))]) -> bool {
        self.swap = false;
        if let Some(s) = self.scene.take() {
            let p = self.fade_progress();
            for t in self.tiles.values_mut() {
                if let Some(f) = t.fade.as_mut() {
                    let (a, x) = f.at(p);
                    *f = SceneFade { alpha: (a, 1.0), dx: (x, 0.0) };
                }
            }
            for l in self.leaving.iter_mut() {
                if let Some(f) = l.fade.as_mut() {
                    let (a, x) = f.at(p);
                    *f = SceneFade { alpha: (a, 0.0), dx: (x, x) };
                }
            }
            let secs = if self.mode.reduce { 0.0 } else if self.mode.lean { SWITCH_SECS_LEAN } else { SWITCH_SECS };
            self.swap = true;
            if secs > 0.0 {
                let late = s.at.map_or(0.0, |at| at.elapsed().as_secs_f32()).min(secs * 0.5);
                self.fade = Some(Fade { dir: s.dir, t: late, secs });
                // Lean: this frame, then the end.
                self.begin(Preset::Tuck, 1, (secs - late).max(0.02));
            } else {
                self.end_fade();
            }
            // Back again: a tile still fading out of the last switch that is on this one fades back in.
            let mut i = 0;
            while i < self.leaving.len() {
                match self.leaving[i].scene_id.clone().filter(|id| targets.iter().any(|t| t.0 == id.as_str()) && !self.tiles.contains_key(id)) {
                    Some(id) => {
                        let mut m = self.leaving.remove(i);
                        m.scene_id = None;
                        m.fade = m.fade.map(|f| SceneFade { alpha: (f.alpha.0, 1.0), dx: (f.dx.0, 0.0) });
                        self.tiles.insert(id, m);
                    }
                    None => i += 1,
                }
            }
        }
        let fade = self.fade.filter(|_| self.swap);
        let p = self.fade_progress();
        self.parked.retain(|id| targets.iter().any(|t| t.0 == id.as_str()));
        let gone: Vec<String> = self.tiles.keys().filter(|id| !targets.iter().any(|t| t.0 == id.as_str())).cloned().collect();
        let mut out = false;
        for id in gone {
            let Some(mut m) = self.tiles.remove(&id) else { continue };
            if (id.starts_with('~') && id != crate::desktop::GHOST) || m.presence.get() < 0.05 {
                continue;
            }
            m.reveal = None;
            m.resolve = None;
            m.lift.snap(0.0);
            match fade {
                // One-frame swap: it is simply not drawn any more.
                None if self.swap => continue,
                Some(f) => {
                    let (a, x) = m.fade.map_or((1.0, 0.0), |s| s.at(p));
                    m.fade = Some(SceneFade { alpha: (a, 0.0), dx: (x, x - f.dir * SWITCH_DRIFT) });
                    m.scene_id = Some(id);
                }
                None => {
                    m.fade = None;
                    m.presence.to_with(0.0, Preset::Close);
                }
            }
            self.leaving.push(m);
            out = true;
        }
        out
    }

    /// Tile `id` is laid out outside the band: its springs go (it does not leave, it is just not
    /// live) until it comes back.
    pub fn park(&mut self, id: &str) {
        self.tiles.remove(id);
        if !self.parked.contains(id) {
            self.parked.insert(id.to_string());
        }
    }

    /// A tile that appears in this frame's switch: there at once, fading in from the side the scene
    /// comes from. False when this frame swaps no scenes.
    fn enter(&self, m: &mut TileMotion) -> bool {
        if !self.swap {
            return false;
        }
        m.presence.snap(1.0);
        if let Some(f) = self.fade {
            m.fade = Some(SceneFade { alpha: (0.0, 1.0), dx: (f.dir * SWITCH_DRIFT, 0.0) });
        }
        true
    }

    /// A tile's crossfade now: (opacity, x drift).
    fn scene_draw(&self, m: &TileMotion) -> (f32, f32) {
        m.fade.map_or((1.0, 0.0), |f| f.at(self.fade_progress()))
    }

    /// A transition starts: on Lean it is drawn at `keys` keyframes of `p` within `cap` seconds.
    /// A transition already running that ends later keeps its schedule.
    pub fn begin(&mut self, p: Preset, keys: usize, cap: f32) {
        if !self.mode.lean {
            return;
        }
        let k = Keyframes::new(p, keys, self.mode.reduce).capped(cap);
        if self.keys.as_ref().map_or(true, |cur| cur.done() || cur.remaining() < k.remaining()) {
            self.keys = Some(k);
        }
    }

    /// Lean: draw once more `secs` from now (a changed number's single dot-off step ends), without
    /// any frames in between.
    pub fn wake_in(&mut self, secs: f32) {
        self.wake = Some(self.wake.map_or(secs, |w| w.min(secs)));
    }

    /// Records a pointer sample during a drag (velocity for the throw).
    pub fn pointer(&mut self, x: f32, y: f32) {
        let now = Instant::now();
        if let Some((px, py, at)) = self.ptr {
            let dt = now.saturating_duration_since(at).as_secs_f32();
            if dt > 0.0005 {
                let v = (((x - px) / dt).clamp(-4000.0, 4000.0), ((y - py) / dt).clamp(-4000.0, 4000.0));
                self.ptr_vel = (self.ptr_vel.0 * 0.4 + v.0 * 0.6, self.ptr_vel.1 * 0.4 + v.1 * 0.6);
            }
        }
        self.ptr = Some((x, y, now));
    }

    /// The held tile was released: it keeps the pointer's velocity into its slot. A pointer that
    /// stopped before release (last sample older than 80 ms) throws nothing.
    pub fn throw(&mut self, id: &str) {
        let still = self.ptr.map_or(true, |(_, _, at)| at.elapsed().as_secs_f32() > 0.08);
        let (vx, vy) = if still { (0.0, 0.0) } else { self.ptr_vel };
        self.ptr = None;
        self.ptr_vel = (0.0, 0.0);
        if let Some(m) = self.tiles.get_mut(id) {
            m.rect.x.place(m.rect.x.get(), vx);
            m.rect.y.place(m.rect.y.get(), vy);
            m.thrown = true;
            m.lift.to_with(0.0, Preset::Settle);
        }
        self.begin(Preset::Settle, 3, 0.3);
    }

    /// The ghost that held the place of a tile being built becomes tile `id` where it stands, and the
    /// tile's content resolves over the skeleton; with `hold` the skeleton stays until `resolve`.
    /// False when the ghost was never drawn.
    pub fn adopt(&mut self, ghost: &str, id: &str, hold: bool) -> bool {
        let Some(m) = self.tiles.remove(ghost) else { return false };
        self.tiles.insert(id.to_string(), m);
        if hold {
            self.tiles.get_mut(id).expect("inserted").held = true;
        } else {
            self.resolve(id);
        }
        true
    }

    /// A held skeleton starts resolving.
    pub fn resolve(&mut self, id: &str) {
        let Some(m) = self.tiles.get_mut(id) else { return };
        m.held = false;
        let mut r = Spring::ratio(Preset::Glide, 0.0);
        r.to_after(1.0, 0.0);
        m.resolve = Some(r);
        self.begin(Preset::Glide, 6, 0.6);
    }

    /// Pointer down on a tile (outside edit mode).
    pub fn press(&mut self, id: &str) {
        if self.mode.lean {
            return; // a single frame: the tile's :active style
        }
        if let Some(m) = self.tiles.get_mut(id) {
            m.press.to_with(PRESS_PX, Preset::Snap);
            self.pressed = Some(id.to_string());
        }
    }

    /// Pointer up anywhere: the pressed tile springs back. True when one was pressed.
    pub fn release(&mut self) -> bool {
        let Some(id) = self.pressed.take() else { return false };
        if let Some(m) = self.tiles.get_mut(&id) {
            m.press.to_with(0.0, Preset::Press);
            m.press.kick(PRESS_KICK);
        }
        true
    }

    /// Steps every spring by this frame's dt (top of the frame). True while something moves.
    fn step(&mut self, dt: f32) -> bool {
        let m = self.mode;
        let mut moving = self.scroll.step(dt, m.reduce) | self.edit.step(dt, m.reduce);
        if let Some(f) = self.fade.as_mut() {
            f.t += dt;
            if f.t >= f.secs {
                self.end_fade();
            } else {
                moving = true;
            }
        }
        for t in self.tiles.values_mut() {
            moving |= t.step(dt, m);
        }
        for l in self.leaving.iter_mut() {
            moving |= l.step(dt, m);
        }
        // A tile fading out of a switch goes when the crossfade ends (`end_fade`); the others when they have faded.
        self.leaving.retain(|l| l.scene_id.is_some() || !l.presence.at_rest());
        moving
    }

    fn settle(&mut self) {
        self.scroll.settle();
        self.edit.settle();
        self.end_fade();
        self.tiles.values_mut().for_each(TileMotion::settle);
        self.leaving.clear();
    }
}

impl Shell {
    /// Top of a desktop frame: reads the motion mode and steps every spring.
    pub(crate) fn motion_begin_frame(&mut self) {
        let dm = &mut self.desk.motion;
        dm.mode = motion::mode();
        let dt = dm.clock.tick();
        let mut moving = dm.step(dt);
        if let Some(ex) = self.desk.expanded.as_mut() {
            moving |= ex.step(dt, dm.mode);
        }
        if let Some(k) = dm.keys.as_mut() {
            if k.advance(dt) == Beat::Last {
                // The last key of a stepped transition: everything lands exactly.
                dm.keys = None;
                dm.settle();
                if let Some(ex) = self.desk.expanded.as_mut() {
                    ex.settle();
                }
                moving = false;
            }
        }
        // Closed and faded (also when the last Lean key landed it): the scrim stops catching clicks.
        if self.desk.expanded.as_ref().is_some_and(|e| e.done()) {
            self.desk.expanded = None;
        }
        dm.left_now = false;
        dm.reflow_i = 0;
        dm.cascade = None;
        dm.swap = false;
        self.desk.moving = moving;
    }

    /// Tiles that are no longer placed start leaving (real tiles and the ghost of a tile that was not
    /// built; the empty placeholders just go), and a workspace switch starts its crossfade (`DeskMotion::prune`).
    /// `targets`: this frame's tiles and their grid rects (content coordinates). Call before the tiles of this
    /// frame are placed.
    pub(crate) fn motion_prune(&mut self, targets: &[(&str, (f32, f32, f32, f32))]) {
        let dm = &mut self.desk.motion;
        let out = dm.prune(targets);
        if dm.switching() {
            self.desk.moving = true;
        } else if out {
            dm.left_now = true;
            dm.begin(Preset::Close, 3, 0.3);
            self.desk.moving = true;
        }
    }

    /// Places a tile at its grid `target` (content coordinates) and returns how to draw it.
    /// `held`: its on-screen rect while it is being dragged (it follows the pointer). `origin`: the grid's
    /// top-left corner (where an arrival cascade starts).
    pub(crate) fn motion_place(&mut self, id: &str, target: (f32, f32, f32, f32), held: Option<(f32, f32, f32, f32)>, origin: (f32, f32)) -> TileDraw {
        let scroll = self.desk.scroll;
        let born = self.desk.born.contains_key(id);
        let (title, plate) = self.canvas.views.get(id).map_or((None, None), |v| (Some(v.title.as_str()), v.plate));
        let expanded = self.desk.expanded.as_ref().filter(|e| e.id == id).map(|e| e.panel_alpha());
        let dm = &mut self.desk.motion;
        let mut fresh = false;
        let mut unparked = false;
        if !dm.tiles.contains_key(id) {
            fresh = true;
            let mut m = TileMotion::new(target, 0.0);
            m.title = title.map(|t| SharedString::from(t.to_string())).unwrap_or_default();
            if born {
                // Print-in: the frame materialises, then the head sweeps the body.
                m.presence.to_with(1.0, Preset::Snap);
                let mut r = Spring::ratio(Preset::Glide, 0.0);
                r.to_after(1.0, if dm.mode.lean { 0.0 } else { 0.06 });
                m.reveal = Some(r);
            } else if id.starts_with('~') {
                m.presence.snap(1.0);
            } else if dm.parked.remove(id) {
                // Scrolled back into the band: there, at rest (the scroll morph eases it in).
                m.presence.snap(1.0);
                unparked = true;
            } else if dm.enter(&mut m) {
                // The incoming set of a workspace switch fades in (or is simply there: one-frame swap).
            } else {
                let c = *dm.cascade.get_or_insert(Cascade::new(origin, 2600.0, 0.22));
                m.presence.to_after(1.0, c.delay((target.0, target.1)));
            }
            dm.tiles.insert(id.to_string(), m);
            if born {
                dm.begin(Preset::Glide, 6, 0.5);
            } else if unparked {
                // Nothing moves.
            } else if dm.swap {
                // Fades on vsync (Full) or on the switch's keys (Lean).
            } else if !id.starts_with('~') {
                dm.begin(Preset::Settle, 3, 0.36);
            }
            self.desk.moving |= !id.starts_with('~') && !unparked;
        }
        let (left_now, reflow_i, dm_reduce, swap, fading, fade_p) = (dm.left_now, dm.reflow_i, dm.mode.reduce, dm.swap, dm.switching(), dm.fade_progress());
        let dm_rail = dm.rail;
        let m = dm.tiles.get_mut(id).expect("placed above");
        if let Some(t) = title {
            if m.title != t {
                m.title = SharedString::from(t.to_string());
            }
        }
        m.plate = plate;
        let mut retarget = false;
        if let Some((hx, hy, hw, hh)) = held {
            // Follows the pointer 1:1; the cell rect drawn under it is where it will land.
            m.rect.snap_rect((hx, hy + scroll, hw, hh), os_ui::style::RADIUS);
            if m.lift.target() < 1.0 {
                m.lift.to_with(1.0, Preset::Pop);
            }
        } else if !fresh && m.rect.target_rect() != target {
            retarget = true;
            if swap {
                // On both workspaces in another slot: a short glide with the crossfade.
                if fading {
                    m.rect.to_rect(target, os_ui::style::RADIUS, Preset::Tuck);
                } else {
                    m.rect.snap_rect(target, os_ui::style::RADIUS);
                }
            } else if m.thrown {
                m.thrown = false;
                m.rect.to_rect(target, os_ui::style::RADIUS, Preset::Settle);
            } else if left_now {
                // Close the hole behind a leaver: a beat, then a short stagger.
                m.rect.to_rect(m.rect.target_rect(), os_ui::style::RADIUS, Preset::Layout);
                m.rect.to_rect_after(target, 0.05 + Stagger::REFLOW.nth(reflow_i));
            } else if dm_rail {
                m.rect.to_rect(target, os_ui::style::RADIUS, Preset::Tuck);
            } else {
                m.rect.to_rect(target, os_ui::style::RADIUS, Preset::Layout);
            }
        }
        let (x, y, w, h) = m.rect.rect();
        let p = m.presence.get();
        let arriving = m.reveal.is_none() && p < 1.0;
        let (scene_alpha, drift) = m.fade.map_or((1.0, 0.0), |f| f.at(fade_p));
        let mut grow = LIFT_GROW * m.lift.get() - m.press.get() * 0.5;
        let mut rise = m.press.get();
        if arriving && !dm_reduce {
            grow -= ARRIVE_INSET * (1.0 - p);
            rise += ARRIVE_RISE * (1.0 - p);
        }
        let mut opacity = scene_alpha * if arriving { ramp(p, 0.0, 0.7) } else { 1.0 };
        if let Some(a) = expanded {
            // The panel took over this tile: it crossfades out as the panel crossfades in.
            opacity *= 1.0 - a;
        }
        let draw = TileDraw {
            x: x + drift,
            y: y - scroll + rise,
            w,
            h,
            grow,
            opacity,
            reveal: m.reveal.map(|r| r.get()),
            resolve: if m.held { Some(0.0) } else { m.resolve.map(|r| r.get()) },
            lift: m.lift.get(),
        };
        if retarget && dm_rail {
            dm.begin(Preset::Tuck, 3, 0.24);
            self.desk.moving = true;
        } else if retarget {
            dm.reflow_i += 1;
            dm.begin(Preset::Layout, 3, 0.36);
            self.desk.moving = true;
        }
        draw
    }

    /// How far the grid recedes behind the detail view (0..1).
    pub(crate) fn recede_amount(&self) -> f32 {
        self.desk.expanded.as_ref().map_or(0.0, |e| e.presence())
    }

    /// Applies the grid's recede and the drag dimming to a tile that is not the held one. The tile
    /// open in the detail view does not recede: the panel lands exactly on it.
    pub(crate) fn motion_ambient(&self, id: &str, d: &mut TileDraw, held_lift: f32) {
        if self.desk.expanded.as_ref().map_or(true, |e| e.id != id) {
            d.grow -= RECEDE_INSET * self.recede_amount();
        }
        d.opacity *= 1.0 - 0.22 * held_lift;
    }

    /// End of a desktop frame: Full asks for vsync frames while something moves; Lean schedules
    /// the next keyframe on a timer that refreshes only the desktop surface.
    pub(crate) fn motion_end_frame(&mut self, cx: &mut Context<Self>) {
        let dm = &mut self.desk.motion;
        let wake = dm.wake.take();
        let wait = if !self.desk.moving {
            dm.clock.rest();
            dm.keys = None;
            match wake {
                Some(w) => w,
                None => return,
            }
        } else if !dm.mode.lean {
            self.desk.busy = true;
            return;
        } else {
            let next = match dm.keys.as_mut() {
                Some(k) => match k.advance(0.0) {
                    Beat::In(s) => s,
                    Beat::Last => 0.0,
                },
                None => lean_frame(os_ui::look::look().turbo),
            };
            wake.map_or(next, |w| w.min(next))
        };
        if dm.tick_pending {
            return;
        }
        dm.tick_pending = true;
        let surface = dm.surface;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs_f32(wait.max(0.004))).await;
            let _ = this.update(cx, |shell, _| shell.desk.motion.tick_pending = false);
            match surface {
                Some(h) => {
                    let _ = h.update(cx, |_, window, _| window.refresh());
                }
                None => {
                    let _ = this.update(cx, |_, cx| cx.notify());
                }
            }
        })
        .detach();
    }

    /// The leaving tiles, shrinking and fading where they were (or sliding out of a switch): their title
    /// and hue, and the id of a tile whose content is drawn too (left in a workspace switch and still exists).
    pub(crate) fn motion_leaving(&self) -> Vec<(TileDraw, SharedString, Option<os_ui::style::Plate>, Option<String>)> {
        let scroll = self.desk.scroll;
        let dm = &self.desk.motion;
        dm.leaving
            .iter()
            .map(|l| {
                let (x, y, w, h) = l.rect.rect();
                let p = l.presence.get();
                // Fading out of a switch: whole, as it was, drifting a little.
                let (alpha, drift) = dm.scene_draw(l);
                let (grow, opacity) = if l.scene_id.is_some() { (0.0, alpha) } else { (-LEAVE_INSET * (1.0 - p), ramp(p, 0.1, 0.8)) };
                let d = TileDraw { x: x + drift, y: y - scroll, w, h, grow, opacity, reveal: None, resolve: None, lift: 0.0 };
                let live = l
                    .scene_id
                    .clone()
                    .filter(|id| self.canvas.views.contains_key(id) && dm.tiles.get(id).map_or(true, |m| m.presence.get() <= 0.0));
                (d, l.title.clone(), l.plate, live)
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use os_ui::style::Plate;

    const SLOT_A: (f32, f32, f32, f32) = (100.0, 76.0, 400.0, 168.0);
    const SLOT_B: (f32, f32, f32, f32) = (528.0, 76.0, 400.0, 168.0);

    /// A desk showing tile "a", switched to a workspace that shows "b" instead (in Full mode).
    fn switched(mode: Mode) -> DeskMotion {
        let mut dm = DeskMotion::new();
        dm.mode = mode;
        let mut a = TileMotion::new(SLOT_A, 1.0);
        a.presence.settle();
        dm.tiles.insert("a".into(), a);
        dm.scene_change(Some(1), Some(3), None, (Some(Plate::Sky), Some(Plate::Yellow)));
        dm.prune(&[("b", SLOT_B)]);
        let mut b = TileMotion::new(SLOT_B, 0.0);
        assert!(dm.enter(&mut b), "the switch frame takes the incoming tile");
        dm.tiles.insert("b".into(), b);
        dm
    }

    fn alpha_drift(dm: &DeskMotion) -> ((f32, f32), (f32, f32)) {
        (dm.scene_draw(&dm.leaving[0]), dm.scene_draw(&dm.tiles["b"]))
    }

    #[test]
    fn a_switch_crossfades_with_a_small_drift_and_no_slide() {
        let mut dm = switched(Mode { lean: false, reduce: false });
        // The first frame: the old scene whole, the new one invisible a few px toward where it comes from.
        let ((out_a, out_x), (in_a, in_x)) = alpha_drift(&dm);
        assert_eq!((out_a, out_x, in_a), (1.0, 0.0, 0.0));
        assert!(in_x > 0.0 && in_x <= 12.0, "a higher number comes from the right, a few px: {in_x}");
        // Neither moves its rect: only opacity and a small drift.
        assert_eq!(dm.leaving[0].rect.target_rect(), SLOT_A);
        assert_eq!(dm.tiles["b"].rect.target_rect(), SLOT_B);
        let mut t = 0.0;
        while dm.step(1.0 / 60.0) {
            t += 1.0 / 60.0;
            if !dm.leaving.is_empty() {
                let ((oa, ox), (ia, ix)) = alpha_drift(&dm);
                assert!((oa + ia - 1.0).abs() < 1e-4, "a crossfade");
                assert!(ox <= 0.0 && ox >= -12.0 && ix >= 0.0 && ix <= 12.0);
            }
        }
        assert!((t - SWITCH_SECS).abs() < 0.03, "as long as Hyprland's: {t}");
        assert!(dm.leaving.is_empty(), "the old scene is gone");
        assert_eq!(dm.scene_draw(&dm.tiles["b"]), (1.0, 0.0), "the new one whole and in place");
        assert_eq!(dm.seam_parts(), vec![(Plate::Yellow, 0.0, 1.0)], "landed: only the new seam");
    }

    #[test]
    fn the_seams_crossfade_with_their_scenes() {
        let mut dm = switched(Mode { lean: false, reduce: false });
        dm.step(0.05);
        let parts = dm.seam_parts();
        assert_eq!(parts.len(), 2);
        assert_eq!((parts[0].0, parts[1].0), (Plate::Sky, Plate::Yellow));
        assert!((parts[0].2 + parts[1].2 - 1.0).abs() < 1e-4);
        assert!(parts[0].1 < 0.0 && parts[1].1 > 0.0, "the old seam drifts left, the new one in from the right");
        // Back to a lower number with no hue: the old seam fades the other way, no new one.
        dm.step(1.0);
        dm.scene_change(Some(3), Some(2), None, (Some(Plate::Yellow), None));
        dm.prune(&[]);
        dm.step(0.05);
        let parts = dm.seam_parts();
        assert_eq!(parts.len(), 1, "a neutral workspace has no seam");
        assert!(parts[0].1 > 0.0 && parts[0].2 < 1.0);
    }

    const FULL: Mode = Mode { lean: false, reduce: false };

    #[test]
    fn the_band_is_the_viewport_and_a_screen_each_way() {
        let b = band(1000.0, 800.0);
        assert_eq!(b, (200.0, 2600.0));
        assert!(in_band(1000.0, 168.0, b), "on screen");
        assert!(in_band(150.0, 100.0, b), "reaches into the margin above");
        assert!(!in_band(0.0, 168.0, b), "more than a screen above");
        assert!(in_band(2500.0, 168.0, b), "within a screen below");
        assert!(!in_band(2600.0, 168.0, b), "starts where the band ends");
        // At the top the band starts above the content: nothing is lost there.
        assert_eq!(band(0.0, 800.0).0, -800.0);
        // A thousand tiles in 4 columns, rows 182 px apart: about a band's worth are live, not all.
        let b = band(20_000.0, 900.0);
        let live = (0..1000).filter(|i| in_band(76.0 + (i / 4) as f32 * 182.0, 168.0, b)).count();
        assert!(live > 0 && live <= 4 * 17, "{live}");
    }

    #[test]
    fn tiles_ease_in_and_out_at_the_edges_only() {
        let vh = 900.0;
        // Well inside: drawn as they are.
        assert_eq!(scroll_morph(300.0, 168.0, vh, FULL), ScrollMorph::NONE);
        // Just peeking in at the bottom: inset, lower and faint.
        let enter = scroll_morph(vh - 10.0, 168.0, vh, FULL);
        assert!(enter.inset > 6.0 && enter.dy > 10.0 && enter.alpha < 0.4, "{enter:?}");
        // Leaving at the top: the lag points up.
        let leave = scroll_morph(-160.0, 168.0, vh, FULL);
        assert!(leave.dy < -10.0 && leave.alpha < 0.4, "{leave:?}");
        // Halfway into the zone: halfway eased, and the ease is monotonic.
        let mut last = 0.0;
        for k in 0..=20 {
            let y = vh - MORPH_EDGE * k as f32 / 20.0;
            let m = scroll_morph(y, 168.0, vh, FULL);
            assert!(m.alpha >= last, "monotonic");
            last = m.alpha;
        }
        assert_eq!(last, 1.0);
        // Reduce-motion (turbo forces it): never eased.
        assert_eq!(scroll_morph(vh - 10.0, 168.0, vh, Mode { lean: false, reduce: true }), ScrollMorph::NONE);
        // Lean: the same function (no frames of its own; it moves only with the scroll).
        assert_eq!(scroll_morph(vh - 10.0, 168.0, vh, Mode { lean: true, reduce: false }), enter);
    }

    #[test]
    fn a_parked_tile_does_not_leave_and_comes_back_at_rest() {
        let mut dm = DeskMotion::new();
        let mut a = TileMotion::new(SLOT_A, 1.0);
        a.presence.settle();
        dm.tiles.insert("a".into(), a);
        dm.park("a");
        assert!(dm.tiles.is_empty(), "no springs while out of the band");
        assert!(!dm.prune(&[("a", SLOT_A)]) && dm.leaving.is_empty(), "still laid out: it does not leave");
        assert!(!dm.step(1.0 / 60.0), "nothing moves");
        assert!(dm.parked.contains("a"));
        // Removed while parked: forgotten.
        dm.prune(&[]);
        assert!(!dm.parked.contains("a") && dm.leaving.is_empty());
    }

    #[test]
    fn the_rail_parks_what_it_does_not_show_and_drops_a_pending_switch() {
        let mut dm = DeskMotion::new();
        for id in ["a", "b"] {
            let mut m = TileMotion::new(SLOT_A, 1.0);
            m.presence.settle();
            dm.tiles.insert(id.into(), m);
        }
        dm.scene_change(Some(1), Some(2), None, (None, None));
        dm.rail_frame(&["a"]);
        assert!(dm.tiles.contains_key("a") && !dm.tiles.contains_key("b"));
        assert!(dm.parked.contains("b"), "parked, not leaving: it comes back at rest with the bento");
        assert!(dm.leaving.is_empty() && dm.scene.is_none() && !dm.switching());
        // In the rail a retarget glides on TUCK: about a quarter second, critically damped.
        let mut m = TileMotion::new(SLOT_A, 1.0);
        m.rect.to_rect(SLOT_B, os_ui::style::RADIUS, Preset::Tuck);
        let mut t = 0.0;
        while m.step(1.0 / 60.0, Mode { lean: false, reduce: false }) && t < 2.0 {
            t += 1.0 / 60.0;
        }
        assert!(t < 0.5, "the rail glide settles fast: {t}");
    }

    #[test]
    fn turbo_lowers_the_lean_frame_cap() {
        assert!(lean_frame(true) > lean_frame(false));
        assert!(1.0 / lean_frame(true) <= 20.5, "turbo: at most 20 fps for scroll and drag");
    }

    #[test]
    fn reduce_motion_swaps_at_once_and_lean_in_two_frames() {
        let dm = switched(Mode { lean: false, reduce: true });
        assert!(dm.leaving.is_empty() && !dm.switching(), "reduce-motion: the old scene is not drawn any more");
        assert_eq!(dm.scene_draw(&dm.tiles["b"]), (1.0, 0.0));
        let mut dm = switched(Mode { lean: true, reduce: false });
        assert!(dm.switching());
        // Lean's schedule: this frame, then one key at the end of its shorter fade.
        let keys = dm.keys.expect("a key for the end");
        assert_eq!(keys.times().len(), 1);
        assert!((keys.times()[0] - SWITCH_SECS_LEAN).abs() < 1e-3);
        dm.settle();
        assert!(dm.leaving.is_empty() && !dm.switching());
        assert_eq!(dm.scene_draw(&dm.tiles["b"]), (1.0, 0.0));
    }

    #[test]
    fn a_switch_back_mid_fade_carries_on_from_where_the_tiles_are() {
        let mut dm = switched(Mode { lean: false, reduce: false });
        dm.step(0.04);
        let ((a_was, _), (b_was, _)) = alpha_drift(&dm);
        dm.scene_change(Some(3), Some(1), None, (Some(Plate::Yellow), Some(Plate::Sky)));
        dm.prune(&[("a", SLOT_A)]);
        // "a" comes back from its leaving copy, "b" fades out: no jump in either.
        assert!(dm.tiles.contains_key("a") && dm.leaving.len() == 1);
        assert!((dm.scene_draw(&dm.tiles["a"]).0 - a_was).abs() < 1e-4);
        assert!((dm.scene_draw(&dm.leaving[0]).0 - b_was).abs() < 1e-4);
        while dm.step(1.0 / 60.0) {}
        assert_eq!(dm.scene_draw(&dm.tiles["a"]), (1.0, 0.0));
        assert!(dm.leaving.is_empty());
    }

    #[test]
    fn hyprland_switches_workspaces_once_per_tier_on_the_same_fade() {
        // One `workspaces` animation, the same duration and curve as the tiles' crossfade.
        let lua = include_str!("../../../image/rootfs/etc/os/hypr/hyprland.lua");
        let lines: Vec<&str> = lua.lines().filter(|l| l.contains("leaf = \"workspaces\"")).collect();
        assert_eq!(lines.len(), 1, "{lines:?}");
        let line = lines[0];
        assert!(line.contains("bezier = \"os-calm\""), "{line}");
        let speeds = format!("speed = lean and {:.1} or {:.1}", SWITCH_SECS_LEAN * 10.0, SWITCH_SECS * 10.0);
        assert!(line.contains(&speeds), "{line} vs {speeds}");
        let drift = line.split("slidefade ").nth(1).and_then(|s| s.split('%').next()).and_then(|s| s.parse::<f32>().ok());
        assert!(drift.is_some_and(|d| d <= 4.0), "a small drift: {line}");
    }
}
