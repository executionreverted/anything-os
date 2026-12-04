//! Desktop motion (design §6, W12): every tile rides springs from os-ui's motion core.
//!
//! - **Layout.** Each tile's grid rect is a `RectSpring` (LAYOUT); reorder, resize, `arrange` and
//!   reflow retarget it and keep its velocity. Neighbours of a tile that just left wait a beat and
//!   follow in a short stagger, so the hole visibly closes behind the leaver.
//! - **Arrival.** On startup tiles cascade in from the grid's top-left corner (SETTLE): the paper
//!   grows from 10 px inside its rect and rises 12 px while it fades in.
//! - **Workspace switch.** One motion, in step with Hyprland's workspace slide (`os-swipe` in
//!   hyprland.lua is the SWIPE preset): workspaces sit on a line in tab order, so the outgoing set slides
//!   a screen width toward the lower number's side and the incoming set slides in from the other side,
//!   content drawn all the way, no fades. A tile on both workspaces stays (and moves to its new slot on
//!   the same spring if it has one); the desktop seam in the workspace's hue slides with its scene. The
//!   springs start as far in as Hyprland's event is old. Lean and reduce-motion swap the scenes in one
//!   frame. A tile the agent just made prints in instead (tile.rs): the frame appears
//!   (SNAP), then a print head sweeps down the body (GLIDE) and the content settles up behind it.
//!   A tile the agent built in front of the user (live.rs) needs neither: the ghost that held its
//!   place becomes the tile where it stands and its content resolves over the skeleton (GLIDE).
//! - **Docking.** A workspace's first tiled window docks its tiles in the tile column, its last one spreads
//!   them out again: one wave in the same beat as the window's open or close animation. Each tile glides
//!   (GLIDE) to its new rect, the farthest from where it is going first, a few ms apart; a tile that
//!   becomes a card (or stops being one) crossfades on the way: its content fades out over the first
//!   half, the card's line fades in over the second.
//! - **Leaving.** A removed tile keeps its rect while its paper shrinks and fades (CLOSE).
//! - **Edit drag.** The held tile follows the pointer 1:1 and lifts (POP): its paper grows 6 px
//!   and brightens, the rest dims a little. Released, it is thrown into its slot with the pointer's
//!   velocity (SETTLE). No tilt, no shadow.
//! - **Press (Full).** Down sinks the tile 2 px (SNAP); release springs back with a PRESS kick.
//! - **Detail.** expanded.rs: a shared-element morph from the tile's live rect; the rest of the
//!   grid recedes (paper shrinks 5 px) under the scrim.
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
/// Docking: the wave's speed (px/s) and its longest delay.
const DOCK_WAVE_SPEED: f32 = 9000.0;
const DOCK_WAVE_MAX: f32 = 0.09;

/// One tile's springs. Rects are in content coordinates (y before scroll).
pub(crate) struct TileMotion {
    pub rect: RectSpring,
    /// 0 → 1 while arriving, 1 → 0 while leaving.
    pub presence: Spring,
    /// Print-in progress, 0 → 1 (None when the tile did not print in).
    pub reveal: Option<Spring>,
    /// Live generation: the content resolving over the skeleton, 0 → 1.
    pub resolve: Option<Spring>,
    /// Drawn as a card (docked, os_bento::Form::Card): 0 its content, 1 the card.
    card: Spring,
    /// Live generation: the skeleton stays until the tile's data arrives (`resolve`).
    held: bool,
    pub lift: Spring,
    /// Press depth in px.
    pub press: Spring,
    /// Released from a drag: the next retarget settles with the thrown velocity.
    thrown: bool,
    /// For the leaving frame.
    pub title: SharedString,
    pub inverse: bool,
    /// Its plate: a leaving tile keeps its colour.
    pub plate: Option<os_ui::style::Plate>,
    /// Leaving in a workspace switch: the tile still exists, so its content is drawn as it slides out.
    scene_id: Option<String>,
}

/// A workspace switch: the direction of travel (+1 toward a higher number: the new scene comes in
/// from the right) and when Hyprland reported it.
#[derive(Clone, Copy, Debug)]
struct Switch {
    dir: f32,
    at: Option<Instant>,
}

/// The frame that swaps the scenes of a switch.
#[derive(Clone, Copy, Debug)]
struct Swap {
    dir: f32,
    /// Seconds Hyprland's slide is already in.
    late: f32,
    /// The slide's travel (the desktop's width); 0: one-frame swap (Lean, reduce-motion).
    span: f32,
}

/// The desktop seam: a thin rule in the active workspace's plate hue under the top bar. On a switch the
/// old seam slides out with its scene and the new one in.
pub(crate) struct Seam {
    pub from: Option<os_ui::style::Plate>,
    pub to: Option<os_ui::style::Plate>,
    pub dir: f32,
    /// 0 → 1 over the switch (SWIPE).
    pub progress: Spring,
}

impl Seam {
    /// The seams to draw: (hue, x offset as a fraction of the slide's span).
    pub fn parts(&self) -> Vec<(os_ui::style::Plate, f32)> {
        let p = self.progress.get();
        let mut out = Vec::new();
        if p < 1.0 {
            out.extend(self.from.map(|h| (h, -self.dir * p)));
        }
        out.extend(self.to.map(|h| (h, self.dir * (1.0 - p))));
        out
    }
}

impl TileMotion {
    fn new(rect: (f32, f32, f32, f32), presence: f32) -> Self {
        TileMotion {
            rect: RectSpring::at(Preset::Layout, rect, os_ui::style::RADIUS),
            presence: Spring::ratio(Preset::Settle, presence),
            reveal: None,
            resolve: None,
            card: Spring::ratio(Preset::Glide, 0.0),
            held: false,
            lift: Spring::ratio(Preset::Pop, 0.0),
            press: Spring::px(Preset::Snap, 0.0),
            thrown: false,
            title: SharedString::default(),
            inverse: false,
            plate: None,
            scene_id: None,
        }
    }

    /// Steps every spring (non-short-circuit). `snap_input`: lift and press are single frames.
    fn step(&mut self, dt: f32, m: Mode) -> bool {
        let input = m.reduce || m.lean;
        let mut moving = self.rect.step(dt, m.reduce) | self.presence.step(dt, m.reduce && m.lean);
        moving |= self.lift.step(dt, input) | self.press.step(dt, input) | self.card.step(dt, m.reduce);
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
        self.card.settle();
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
    /// 0 the tile's content, 1 its card (the crossfade in between).
    pub card: f32,
}

/// The desktop surface's motion state.
pub(crate) struct DeskMotion {
    pub tiles: HashMap<String, TileMotion>,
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
    swap: Option<Swap>,
    pub seam: Seam,
    /// This frame docks the tiles or spreads them out: the wave the tiles start moving in.
    dock_wave: Option<Cascade>,
}

impl DeskMotion {
    pub fn new() -> Self {
        DeskMotion {
            tiles: HashMap::new(),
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
            swap: None,
            seam: Seam { from: None, to: None, dir: 1.0, progress: Spring::ratio(Preset::Swipe, 1.0) },
            dock_wave: None,
        }
    }

    /// The tiles dock in the tile column (or spread out from it) this frame. The wave starts at `origin`:
    /// the window's side when docking, the column when spreading out.
    pub fn dock_change(&mut self, origin: (f32, f32)) {
        self.dock_wave = Some(Cascade::new(origin, DOCK_WAVE_SPEED, DOCK_WAVE_MAX));
        self.begin(Preset::Glide, 6, 0.6);
    }

    /// The active workspace changed from `from` to `to` (Hyprland reported it `at`; `hues`: the two
    /// workspaces' plates): the next desktop frame swaps the tile sets.
    pub fn scene_change(&mut self, from: Option<i64>, to: Option<i64>, at: Option<Instant>, hues: (Option<os_ui::style::Plate>, Option<os_ui::style::Plate>)) {
        let dir = if to < from { -1.0 } else { 1.0 };
        self.scene = Some(Switch { dir, at });
        self.seam.from = hues.0;
        self.seam.to = hues.1;
        self.seam.dir = dir;
        self.seam.progress.snap(0.0);
        self.seam.progress.to(1.0);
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
        // Lean and reduce-motion swap scenes in one frame: the seam too.
        moving |= self.seam.progress.step(dt, m.reduce || m.lean);
        for t in self.tiles.values_mut() {
            moving |= t.step(dt, m);
        }
        for l in self.leaving.iter_mut() {
            moving |= l.step(dt, m);
        }
        // A tile sliding out of a switch goes when it is off screen; the others when they have faded.
        self.leaving.retain(|l| if l.scene_id.is_some() { !l.rect.at_rest() } else { !l.presence.at_rest() });
        moving
    }

    fn settle(&mut self) {
        self.scroll.settle();
        self.edit.settle();
        self.seam.progress.settle();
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
        dm.swap = None;
        dm.dock_wave = None;
        self.desk.moving = moving;
    }

    /// Tiles that are no longer placed start leaving (real tiles and the ghost of a tile that was not
    /// built; the empty placeholders just go). `targets`: this frame's tiles and their grid rects (content
    /// coordinates); `span`: the desktop's width (a switch's slide travel). On a workspace switch the tiles
    /// that are not on the new workspace slide out, and one still sliding out of the last switch that is on
    /// it comes back from where it is. Call before the tiles of this frame are placed.
    pub(crate) fn motion_prune(&mut self, targets: &[(&str, (f32, f32, f32, f32))], span: f32) {
        let dm = &mut self.desk.motion;
        let swap = dm.scene.take().map(|s| Swap {
            dir: s.dir,
            late: s.at.map_or(0.0, |at| at.elapsed().as_secs_f32().min(0.2)),
            span: if dm.mode.lean || dm.mode.reduce { 0.0 } else { span },
        });
        dm.swap = swap;
        let sliding = swap.is_some_and(|s| s.span > 0.0);
        if sliding {
            // Back the other way: a scene tile again, retargeted on the swipe in `motion_place`.
            let mut i = 0;
            while i < dm.leaving.len() {
                match dm.leaving[i].scene_id.clone().filter(|id| targets.iter().any(|t| t.0 == id.as_str()) && !dm.tiles.contains_key(id)) {
                    Some(id) => {
                        let mut m = dm.leaving.remove(i);
                        m.scene_id = None;
                        dm.tiles.insert(id, m);
                    }
                    None => i += 1,
                }
            }
        }
        let gone: Vec<String> = dm.tiles.keys().filter(|id| !targets.iter().any(|t| t.0 == id.as_str())).cloned().collect();
        let mut out = false;
        for id in gone {
            let Some(mut m) = dm.tiles.remove(&id) else { continue };
            if (id.starts_with('~') && id != crate::desktop::GHOST) || m.presence.get() < 0.05 {
                continue;
            }
            m.reveal = None;
            m.resolve = None;
            m.lift.snap(0.0);
            match swap {
                // One-frame swap: it is simply not drawn any more.
                Some(s) if s.span <= 0.0 => continue,
                Some(s) => {
                    let (x, y, w, h) = m.rect.rect();
                    m.rect.to_rect((x - s.dir * s.span, y, w, h), os_ui::style::RADIUS, Preset::Swipe);
                    m.rect.step(s.late, false);
                    m.scene_id = Some(id);
                }
                None => m.presence.to_with(0.0, Preset::Close),
            }
            dm.leaving.push(m);
            out = true;
        }
        if sliding {
            self.desk.moving = true;
        } else if out {
            dm.left_now = true;
            dm.begin(Preset::Close, 3, 0.3);
            self.desk.moving = true;
        }
    }

    /// Places a tile at its grid `target` (content coordinates) and returns how to draw it.
    /// `held`: the pointer-relative grab offset while it is being dragged. `origin`: the grid's
    /// top-left corner (where an arrival cascade starts). `card`: drawn as a card (docked).
    pub(crate) fn motion_place(&mut self, id: &str, target: (f32, f32, f32, f32), held: Option<(f32, f32)>, origin: (f32, f32), card: bool) -> TileDraw {
        let scroll = self.desk.scroll;
        let pointer = self.desk.pointer;
        let born = self.desk.born.contains_key(id);
        let (title, inverse, plate) = self.canvas.views.get(id).map_or((None, false, None), |v| (Some(v.title.as_str()), v.inverse, v.plate));
        let expanded = self.desk.expanded.as_ref().filter(|e| e.id == id).map(|e| e.panel_alpha());
        let dm = &mut self.desk.motion;
        let mut fresh = false;
        if !dm.tiles.contains_key(id) {
            fresh = true;
            let mut m = TileMotion::new(target, 0.0);
            m.card.snap(if card { 1.0 } else { 0.0 });
            m.inverse = inverse;
            m.title = title.map(|t| SharedString::from(t.to_string())).unwrap_or_default();
            if born {
                // Print-in: the frame materialises, then the head sweeps the body.
                m.presence.to_with(1.0, Preset::Snap);
                let mut r = Spring::ratio(Preset::Glide, 0.0);
                r.to_after(1.0, if dm.mode.lean { 0.0 } else { 0.06 });
                m.reveal = Some(r);
            } else if id.starts_with('~') {
                m.presence.snap(1.0);
            } else if let Some(s) = dm.swap {
                // The incoming set of a workspace switch slides in from the side it is coming from (or
                // is simply there: one-frame swap).
                m.presence.snap(1.0);
                if s.span > 0.0 {
                    m.rect.snap_rect((target.0 + s.dir * s.span, target.1, target.2, target.3), os_ui::style::RADIUS);
                    m.rect.to_rect(target, os_ui::style::RADIUS, Preset::Swipe);
                    m.rect.step(s.late, false);
                }
            } else {
                let c = *dm.cascade.get_or_insert(Cascade::new(origin, 2600.0, 0.22));
                m.presence.to_after(1.0, c.delay((target.0, target.1)));
            }
            dm.tiles.insert(id.to_string(), m);
            if born {
                dm.begin(Preset::Glide, 6, 0.5);
            } else if dm.swap.is_some() {
                // Slides on vsync (Full) or is already in place (Lean): no keyframes.
            } else if !id.starts_with('~') {
                dm.begin(Preset::Settle, 3, 0.36);
            }
            self.desk.moving |= !id.starts_with('~');
        }
        let (left_now, reflow_i, dm_reduce, wave, swap) = (dm.left_now, dm.reflow_i, dm.mode.reduce, dm.dock_wave, dm.swap);
        let m = dm.tiles.get_mut(id).expect("placed above");
        if let Some(t) = title {
            if m.title != t {
                m.title = SharedString::from(t.to_string());
            }
        }
        m.inverse = inverse;
        m.plate = plate;
        // Docking: this tile's place in the wave, from where it is now.
        let wave_delay = wave.map(|c| {
            let (x, y, w, h) = m.rect.rect();
            c.delay((x + w / 2.0, y + h / 2.0))
        });
        let mut retarget = false;
        let card_to = if card { 1.0 } else { 0.0 };
        if m.card.target() != card_to {
            retarget = true;
            m.card.to_with(m.card.target(), Preset::Glide);
            m.card.to_after(card_to, wave_delay.unwrap_or(0.0));
        }
        if let Some(grab) = held {
            // Follows the pointer 1:1; the slot is where it will land.
            m.rect.snap_rect((pointer.0 - grab.0, pointer.1 - grab.1 + scroll, target.2, target.3), os_ui::style::RADIUS);
            if m.lift.target() < 1.0 {
                m.lift.to_with(1.0, Preset::Pop);
            }
        } else if !fresh && m.rect.target_rect() != target {
            retarget = true;
            if let Some(s) = swap {
                // On both workspaces in another slot (or coming back mid-slide): one move with the switch.
                if s.span > 0.0 {
                    m.rect.to_rect(target, os_ui::style::RADIUS, Preset::Swipe);
                } else {
                    m.rect.snap_rect(target, os_ui::style::RADIUS);
                }
            } else if m.thrown {
                m.thrown = false;
                m.rect.to_rect(target, os_ui::style::RADIUS, Preset::Settle);
            } else if let Some(delay) = wave_delay {
                m.rect.to_rect(m.rect.target_rect(), os_ui::style::RADIUS, Preset::Glide);
                m.rect.to_rect_after(target, delay);
            } else if left_now {
                // Close the hole behind a leaver: a beat, then a short stagger.
                m.rect.to_rect(m.rect.target_rect(), os_ui::style::RADIUS, Preset::Layout);
                m.rect.to_rect_after(target, 0.05 + Stagger::REFLOW.nth(reflow_i));
            } else {
                m.rect.to_rect(target, os_ui::style::RADIUS, Preset::Layout);
            }
        }
        let (x, y, w, h) = m.rect.rect();
        let p = m.presence.get();
        let arriving = m.reveal.is_none() && p < 1.0;
        let mut grow = LIFT_GROW * m.lift.get() - m.press.get() * 0.5;
        let mut rise = m.press.get();
        if arriving && !dm_reduce {
            grow -= ARRIVE_INSET * (1.0 - p);
            rise += ARRIVE_RISE * (1.0 - p);
        }
        let mut opacity = if arriving { ramp(p, 0.0, 0.7) } else { 1.0 };
        if let Some(a) = expanded {
            // The panel took over this tile: it crossfades out as the panel crossfades in.
            opacity *= 1.0 - a;
        }
        let draw = TileDraw {
            x,
            y: y - scroll + rise,
            w,
            h,
            grow,
            opacity,
            reveal: m.reveal.map(|r| r.get()),
            resolve: if m.held { Some(0.0) } else { m.resolve.map(|r| r.get()) },
            lift: m.lift.get(),
            card: m.card.get().clamp(0.0, 1.0),
        };
        if retarget {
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
                None => LEAN_FRAME,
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

    /// The leaving tiles, shrinking and fading where they were (or sliding out of a switch): their paper,
    /// and the id of a tile whose content is drawn too (left in a workspace switch and still exists).
    pub(crate) fn motion_leaving(&self) -> Vec<(TileDraw, SharedString, os_genui::Palette, Option<String>)> {
        let scroll = self.desk.scroll;
        let dm = &self.desk.motion;
        dm.leaving
            .iter()
            .map(|l| {
                let (x, y, w, h) = l.rect.rect();
                let p = l.presence.get();
                // Sliding out of a switch: whole, as it was.
                let (grow, opacity) = if l.scene_id.is_some() { (0.0, 1.0) } else { (-LEAVE_INSET * (1.0 - p), ramp(p, 0.1, 0.8)) };
                let d = TileDraw { x, y: y - scroll, w, h, grow, opacity, reveal: None, resolve: None, lift: 0.0, card: l.card.get().clamp(0.0, 1.0) };
                let live = l
                    .scene_id
                    .clone()
                    .filter(|id| self.canvas.views.contains_key(id) && dm.tiles.get(id).map_or(true, |m| m.presence.get() <= 0.0));
                (d, l.title.clone(), os_genui::Palette::for_view(l.inverse, l.plate), live)
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use os_ui::style::Plate;

    #[test]
    fn a_switch_slides_the_seams_toward_the_lower_number() {
        let mut dm = DeskMotion::new();
        dm.scene_change(Some(1), Some(3), None, (Some(Plate::Sky), Some(Plate::Yellow)));
        assert_eq!(dm.scene.map(|s| s.dir), Some(1.0), "to a higher number: the new scene comes from the right");
        // At the start the old seam is in place and the new one a whole span to the right.
        assert_eq!(dm.seam.parts(), vec![(Plate::Sky, 0.0), (Plate::Yellow, 1.0)]);
        while dm.seam.progress.step(1.0 / 60.0, false) {}
        assert_eq!(dm.seam.parts(), vec![(Plate::Yellow, 0.0)], "landed: only the new seam");
        dm.scene_change(Some(3), Some(2), None, (Some(Plate::Yellow), None));
        assert_eq!(dm.scene.map(|s| s.dir), Some(-1.0));
        dm.seam.progress.step(0.05, false);
        let parts = dm.seam.parts();
        assert_eq!(parts.len(), 1, "a neutral workspace has no seam");
        assert!(parts[0].1 > 0.0 && parts[0].1 < 1.0, "the old seam slides right, toward the higher number");
    }

    #[test]
    fn the_slide_takes_about_as_long_as_hyprlands() {
        // os-swipe in hyprland.lua is this preset (motion.rs checks the numbers).
        let mut s = Spring::ratio(Preset::Swipe, 0.0);
        s.to(1.0);
        let mut t = 0.0;
        while (s.get() - 1.0).abs() > 0.05 {
            s.step(0.001, false);
            t += 0.001;
        }
        assert!((0.23..0.29).contains(&t), "{t}");
    }
}
