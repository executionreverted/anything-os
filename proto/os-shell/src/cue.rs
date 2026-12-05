//! Attention cues: the prism (os-fx) played once over what asks for a look, then gone.
//!
//! One entry point: `Shell::cue(target, cue)` on the UI thread, `post(target, cue)` from any thread
//! (the state loop takes it at once). Every surface calls one of the two; nothing else draws the effect.
//!
//! | moment | cue | preset | colour |
//! |---|---|---|---|
//! | a window you navigate to (navigate.rs) | Focus | Focus | agent |
//! | the companion speaking (its bubble, or the dock) | Speaking | Speaking, looping while it speaks | agent |
//! | a tile's key failed, a tool failed, the model-error segment | Error | Error | needs (red) |
//! | a toast arrives, a Doorbell ring | Notify | Arrival | agent |
//! | a permission ask, choice chips, a suggestion | Attention | Focus, a longer edge | action |
//! | a new tile, workspace or window | Create | Arrival from the centre | agent |
//! | a tile removed, a toast dismissed | Remove | Focus, dissolved out | agent |
//!
//! **Where it is drawn.** Neither GPUI nor Hyprland lets the shell read the pixels under the effect
//! (GPUI has no custom shader or read-back on Linux; a window's pixels are its client's), so the shell
//! draws what the effect adds of its own (os-fx overlay.rs): the dither dots as quads and the channel
//! split as a red and a blue outline pulled apart along the element's edge. Over black it is the
//! reference exactly. A cue lives on one layer:
//! - `Desk`: the desktop surface, over a tile (or the whole desk for a new workspace), under windows;
//! - `Dock`: the dock surface, over an Island segment or the speech bubble;
//! - `Over`: an Overlay layer surface (`os-fx`, click-through, opened only while a cue plays and a few
//!   seconds after) for Hyprland windows: rings, dots and the split outline in a band along the window's
//!   border, never over its content.
//!
//! **Tiers.** Full: the whole effect. Lean (look.rs): one dotted ring, no split, under 300 ms (os-fx
//! `lean`). Reduce motion, turbo, or Settings › Appearance › Transition effects off: nothing.
//!
//! **Calm.** One-shots of 0.45 to 0.9 s; only Speaking loops, softly, and only while the companion
//! speaks (it fades out when the speech stops). Storms are cut: one cue per target (a newer one of the
//! same weight waits `RESTART`, a lighter one never cuts a heavier one short), at most `MAX_LIVE` at
//! once and `PER_SECOND` new ones a second.
//!
//! **Cost** (os-fx overlay `cost`, one core, release): a tile or a toast is tens of µs per frame and a
//! few hundred quads; a full-screen window's border band about the same, since only the band's cells are
//! visited. At rest: nothing (no surface, no frames, no timers).

use crate::desktop::Part;
use crate::island::{Placed, Slot, Top};
use crate::{style, Shell};
use gpui::{canvas, div, fill, outline, point, prelude::*, px, size, AnyElement, AnyWindowHandle, App, BorderStyle, Bounds, Context, Entity, Rgba, Window};
use os_fx::overlay::{self, Dot, Fringe, Motion, Overlay, Region};
use os_fx::prism::{Preset, Prism};
use serde_json::Value;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime};

/// The settings.json key of Settings › Appearance › Transition effects (on when absent).
pub(crate) const KEY: &str = "transition_fx";
/// Cues playing at once, at most.
const MAX_LIVE: usize = 4;
/// New cues in any one second, at most.
const PER_SECOND: usize = 6;
/// A cue on a target that already plays one of the same weight waits this long before it restarts.
const RESTART: Duration = Duration::from_millis(400);
/// The speaking loop keeps going this long after the last frame that said it speaks, then fades.
const SPEAK_GRACE: Duration = Duration::from_millis(200);
const SPEAK_FADE: Duration = Duration::from_millis(300);
/// A window's band (px inside its border) and the band of anything larger than `BIG`.
const WINDOW_BAND: f32 = 24.0;
const BIG: f32 = 600.0 * 400.0;
/// The overlay surface stays this long after its last cue (bursts reuse it).
const LINGER: Duration = Duration::from_secs(3);

/// What happened.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Cue {
    Focus,
    Speaking,
    Error,
    Notify,
    Attention,
    Create,
    Remove,
}

/// The cue's colour: one of three tokens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tone {
    /// `agent`: the machine did something or shows something.
    Agent,
    /// `action`: the user is asked to act.
    Action,
    /// `needs`: something failed.
    Alert,
}

impl Cue {
    pub(crate) const ALL: [Cue; 7] = [Cue::Focus, Cue::Speaking, Cue::Error, Cue::Notify, Cue::Attention, Cue::Create, Cue::Remove];

    pub(crate) fn preset(self) -> Preset {
        match self {
            Cue::Focus | Cue::Attention | Cue::Remove => Preset::Focus,
            Cue::Speaking => Preset::Speaking,
            Cue::Error => Preset::Error,
            Cue::Notify | Cue::Create => Preset::Arrival,
        }
    }

    pub(crate) fn tone(self) -> Tone {
        match self {
            Cue::Error => Tone::Alert,
            Cue::Attention => Tone::Action,
            _ => Tone::Agent,
        }
    }

    pub(crate) fn motion(self) -> Motion {
        if self == Cue::Remove { Motion::Dissolve } else { Motion::Forward }
    }

    /// A heavier cue replaces a lighter one on the same target; never the other way.
    fn weight(self) -> u8 {
        match self {
            Cue::Error => 3,
            Cue::Attention | Cue::Remove => 2,
            Cue::Speaking => 0,
            _ => 1,
        }
    }

    /// The effect at full strength in colour `rgb` (sRGB 0..1), in logical px.
    pub(crate) fn prism(self, rgb: [f32; 3]) -> Prism {
        let mut p = Prism { scale: 1.0, ..Prism::preset(self.preset()) };
        match self {
            // The arrival's ring, held to the calm length.
            Cue::Notify => (p.length, p.edge_hold, p.edge_decay) = (0.9, 0.4, 0.2),
            Cue::Create => (p.origin, p.length, p.edge_hold, p.edge_decay) = ([0.5, 0.5], 0.9, 0.4, 0.2),
            // The ring, then the outline stays a little longer: something waits.
            Cue::Attention => (p.length, p.edge_e, p.edge_hold, p.edge_decay) = (0.85, 0.5, 0.4, 0.25),
            Cue::Remove => p.length = 0.6,
            Cue::Focus | Cue::Speaking | Cue::Error => {}
        }
        p.palette = overlay::tint(rgb);
        p
    }
}

/// The token colour of a tone in the current theme (sRGB 0..1).
pub(crate) fn tone_rgb(t: Tone) -> [f32; 3] {
    let k = style::tokens();
    os_fx::color::hex(match t {
        Tone::Agent => k.agent,
        Tone::Action => k.action,
        Tone::Alert => k.needs,
    })
}

/// How much of the effect plays.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tier {
    Full,
    Lean,
    Off,
}

pub(crate) fn tier_of(look: &os_ui::look::Look, enabled: bool) -> Tier {
    if !enabled || look.turbo || look.reduce_motion {
        Tier::Off
    } else if look.tier == os_ui::look::Tier::Lean {
        Tier::Lean
    } else {
        Tier::Full
    }
}

/// The tier now (cheap: the cached look and one stat of settings.json).
pub(crate) fn tier() -> Tier {
    tier_of(&os_ui::look::look(), enabled())
}

/// The setting in a settings.json document (on when absent).
pub(crate) fn enabled_in(v: &Value) -> bool {
    v[KEY].as_bool().unwrap_or(true)
}

/// Settings › Appearance › Transition effects, read again only when settings.json changed.
pub(crate) fn enabled() -> bool {
    static CACHE: Mutex<Option<(Option<SystemTime>, bool)>> = Mutex::new(None);
    let path = std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config/os/settings.json"));
    let stamp = path.as_ref().and_then(|p| std::fs::metadata(p).and_then(|m| m.modified()).ok());
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((s, on)) = *cache {
        if s == stamp {
            return on;
        }
    }
    let v = path.and_then(|p| std::fs::read_to_string(p).ok()).and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
    let on = enabled_in(&v);
    *cache = Some((stamp, on));
    on
}

/// The surface a cue is drawn on (its rect is in that surface's px).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Layer {
    Desk,
    Dock,
    Over,
}

/// Where the cue sits: a fixed rect, or one looked up at every frame (it follows the element).
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Anchor {
    /// x, y, w, h.
    Rect([f32; 4]),
    /// A tile as last drawn.
    Tile(String),
    /// An Island segment as last placed (the dock's segment when it is gone).
    Slot(Slot),
    /// The whole surface.
    Screen,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Target {
    pub layer: Layer,
    pub anchor: Anchor,
    /// One cue per key at a time.
    pub key: String,
}

impl Target {
    pub(crate) fn tile(id: &str) -> Self {
        Target { layer: Layer::Desk, anchor: Anchor::Tile(id.to_string()), key: format!("tile:{id}") }
    }

    pub(crate) fn slot(slot: Slot) -> Self {
        Target { layer: Layer::Dock, anchor: Anchor::Slot(slot), key: format!("slot:{slot:?}") }
    }

    pub(crate) fn rect(layer: Layer, key: impl Into<String>, r: [f32; 4]) -> Self {
        Target { layer, anchor: Anchor::Rect(r), key: key.into() }
    }

    /// A Hyprland window, in the overlay surface's px.
    pub(crate) fn window(address: &str, r: [f32; 4]) -> Self {
        Self::rect(Layer::Over, format!("win:{}", address.trim_start_matches("0x")), r)
    }

    pub(crate) fn desk() -> Self {
        Target { layer: Layer::Desk, anchor: Anchor::Screen, key: "desk".into() }
    }
}

/// The cells a cue may draw on: a window's border band, a band along anything large, else all of it.
pub(crate) fn region(layer: Layer, w: f32, h: f32) -> Region {
    if layer == Layer::Over {
        Region::Edge(WINDOW_BAND)
    } else if w * h > BIG {
        Region::Edge(WINDOW_BAND * 1.5)
    } else {
        Region::Full
    }
}

struct Live {
    target: Target,
    cue: Cue,
    lean: bool,
    prism: Prism,
    start: Instant,
    /// Speaking: the last frame that said the companion speaks.
    held: Option<Instant>,
}

impl Live {
    fn t(&self, now: Instant) -> f32 {
        now.saturating_duration_since(self.start).as_secs_f32()
    }

    fn length(&self) -> f32 {
        if self.lean { overlay::LEAN_S } else { self.prism.length }
    }

    /// The speaking loop's strength: 1 while it speaks, then down to 0 over the fade.
    fn strength(&self, now: Instant) -> f32 {
        match self.held {
            None => 1.0,
            Some(h) => {
                let after = now.saturating_duration_since(h).saturating_sub(SPEAK_GRACE);
                (1.0 - after.as_secs_f32() / SPEAK_FADE.as_secs_f32()).clamp(0.0, 1.0)
            }
        }
    }

    fn over(&self, now: Instant) -> bool {
        match self.held {
            Some(_) => self.strength(now) <= 0.0,
            None => self.t(now) >= self.length(),
        }
    }

    /// Something is drawn (a held Lean speaking ring that already ran draws nothing).
    fn showing(&self, now: Instant) -> bool {
        !self.over(now) && (!self.lean || self.t(now) < overlay::LEAN_S)
    }

    fn overlay(&self, w: f32, h: f32, now: Instant) -> Overlay {
        let mut p = if self.lean { overlay::lean(&self.prism, w, h) } else { self.prism.clone() };
        p.intensity *= self.strength(now);
        Overlay::new(p, self.cue.motion(), region(self.target.layer, w, h))
    }
}

/// One cue's frame: where, its dots (relative to the rect) and its split outline.
pub(crate) struct Paint {
    pub rect: [f32; 4],
    pub dots: Vec<Dot>,
    pub fringe: Option<Fringe>,
}

/// The Island as the last dock frame had it (what changed since is a cue).
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct IslandSeen {
    pub placed: Vec<(Slot, [f32; 4])>,
    /// A toast is wanted, and its rect as last placed.
    pub toast: Option<[f32; 4]>,
    pub choices: bool,
    pub top: Option<Top>,
}

/// The cues a change of the Island brings: a toast arrives or goes, choice chips come up, the top
/// segment turns into a permission ask or the model-error segment.
pub(crate) fn island_cues(was: &IslandSeen, now: &IslandSeen) -> Vec<(Target, Cue)> {
    let mut out = Vec::new();
    match (was.toast, now.toast) {
        (None, Some(_)) => out.push((Target::slot(Slot::Toast), Cue::Notify)),
        (Some(r), None) => out.push((Target::rect(Layer::Dock, "slot:Toast", r), Cue::Remove)),
        _ => {}
    }
    if now.choices && !was.choices {
        out.push((Target::slot(Slot::Choices), Cue::Attention));
    }
    if now.top != was.top {
        match now.top {
            Some(Top::Permission) => out.push((Target::slot(Slot::Top), Cue::Attention)),
            Some(Top::ModelError) => out.push((Target::slot(Slot::Top), Cue::Error)),
            _ => {}
        }
    }
    out
}

/// What the Over surface is doing.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub(crate) enum Surface {
    #[default]
    Closed,
    Opening,
    Open(AnyWindowHandle),
}

#[derive(Default)]
pub(crate) struct Cues {
    live: Vec<Live>,
    /// When the recent cues started (the per-second budget).
    starts: VecDeque<Instant>,
    pub island: IslandSeen,
    /// The speech bubble's rect, when it was drawn this dock frame.
    pub bubble: Option<[f32; 4]>,
    /// The workspace indices last seen (None until the definitions were read once).
    pub workspaces: Option<Vec<i64>>,
    /// The desktop surface's size.
    pub view: (f32, f32),
    pub surface: Surface,
    /// The window switcher's glow on the highlighted window (bloom.rs), drawn on the Over surface.
    pub glow: crate::bloom::Glow,
}

impl Cues {
    /// Starts `cue` on `target` unless the tier, the target's own cue or the budget says no. True when
    /// it started.
    pub(crate) fn play(&mut self, target: Target, cue: Cue, tier: Tier, rgb: [f32; 3], now: Instant) -> bool {
        if tier == Tier::Off {
            return false;
        }
        self.live.retain(|l| !l.over(now));
        if let Some(i) = self.live.iter().position(|l| l.target.key == target.key) {
            let l = &mut self.live[i];
            if cue == Cue::Speaking && l.cue == Cue::Speaking {
                l.held = Some(now);
                l.target = target;
                return false;
            }
            let young = now.saturating_duration_since(l.start) < RESTART;
            if cue.weight() < l.cue.weight() || (young && cue.weight() == l.cue.weight()) {
                return false;
            }
            self.live.remove(i);
        }
        while self.starts.front().is_some_and(|s| now.saturating_duration_since(*s) >= Duration::from_secs(1)) {
            self.starts.pop_front();
        }
        if self.starts.len() >= PER_SECOND {
            return false;
        }
        if self.live.len() >= MAX_LIVE {
            // An error still gets through: the oldest lighter cue makes room.
            match self.live.iter().position(|l| l.cue.weight() < Cue::Error.weight()).filter(|_| cue == Cue::Error) {
                Some(i) => {
                    self.live.remove(i);
                }
                None => return false,
            }
        }
        let held = (cue == Cue::Speaking).then_some(now);
        self.live.push(Live { target, cue, lean: tier == Tier::Lean, prism: cue.prism(rgb), start: now, held });
        self.starts.push_back(now);
        true
    }

    /// A cue is drawn on `layer` (ended ones are dropped): that surface wants frames.
    pub(crate) fn animating(&mut self, layer: Layer, now: Instant) -> bool {
        self.live.retain(|l| !l.over(now));
        self.live.iter().any(|l| l.target.layer == layer && l.showing(now))
    }

    /// Any cue lives on `layer`.
    pub(crate) fn live_on(&self, layer: Layer) -> bool {
        self.live.iter().any(|l| l.target.layer == layer)
    }

    /// The frame of every cue on `layer` whose anchor resolves.
    pub(crate) fn frame(&self, layer: Layer, now: Instant, resolve: impl Fn(&Anchor) -> Option<[f32; 4]>) -> Vec<Paint> {
        let mut out = Vec::new();
        for l in self.live.iter().filter(|l| l.target.layer == layer && l.showing(now)) {
            let Some(rect) = resolve(&l.target.anchor).filter(|r| r[2] >= 1.0 && r[3] >= 1.0) else { continue };
            let o = l.overlay(rect[2], rect[3], now);
            let t = l.t(now);
            let mut dots = Vec::new();
            o.dots(rect[2], rect[3], t, &mut dots);
            let fringe = o.fringe(t);
            if !dots.is_empty() || fringe.is_some() {
                out.push(Paint { rect, dots, fringe });
            }
        }
        out
    }
}

/// Cues from other threads, taken by the state loop.
static POSTED: Mutex<Vec<(Target, Cue)>> = Mutex::new(Vec::new());

/// Plays `cue` on `target` from any thread: the state loop takes it at once.
pub(crate) fn post(target: Target, cue: Cue) {
    if tier() == Tier::Off {
        return;
    }
    POSTED.lock().unwrap_or_else(|e| e.into_inner()).push((target, cue));
    crate::wake::poke();
}

/// The window at `address` takes `cue` on the overlay surface, its rect read from Hyprland now (worker
/// threads only: it blocks on the socket). Windows on a workspace that is not shown are left alone.
pub(crate) fn window(address: &str, cue: Cue) {
    if tier() == Tier::Off {
        return;
    }
    if let Some((address, r)) = window_on_screen(address) {
        post(Target::window(&address, r), cue);
    }
}

/// The window at `address` and its rect on the overlay surface, read from Hyprland now (worker threads
/// only). None for a window on a workspace that is not shown.
fn window_on_screen(address: &str) -> Option<(String, [f32; 4])> {
    let w = crate::hyprws::read_windows()?.into_iter().find(|w| same(&w.address, address))?;
    let monitors = crate::hyprws::read_monitors().unwrap_or_default();
    let m = monitors.iter().find(|m| m.id == w.monitor);
    if m.is_some_and(|m| m.active_ws != w.ws) {
        return None;
    }
    let (mx, my) = m.map_or((0.0, 0.0), |m| (m.rect.0, m.rect.1));
    let (x, y, ww, wh) = w.rect;
    Some((w.address, [x - mx, y - my, ww, wh]))
}

/// The switcher's highlighted window and its rect, read off the UI thread.
static GLOW_POSTED: Mutex<Option<(String, [f32; 4])>> = Mutex::new(None);

/// Paints the switcher's glows: the focus bloom's soft agent-blue light around each window, outside its
/// border only (never over its content): a blurred shadow of the window's rounded rect, seen through
/// four strips around it.
fn paint_glows(glows: Vec<([f32; 4], f32)>) -> AnyElement {
    use crate::bloom::{GLOW_RANGE, WINDOW_R};
    let blue = style::agent();
    let mut root = div().absolute().top_0().left_0().size_full();
    for ([x, y, w, h], a) in glows {
        let r = GLOW_RANGE;
        // (strip x, y, w, h) around the window.
        for [sx, sy, sw, sh] in [[x - r, y - r, w + 2.0 * r, r], [x - r, y + h, w + 2.0 * r, r], [x - r, y, r, h], [x + w, y, r, h]] {
            let light = div()
                .absolute()
                .left(px(x - sx))
                .top(px(y - sy))
                .w(px(w))
                .h(px(h))
                .rounded(px(WINDOW_R))
                .shadow(vec![gpui::BoxShadow { color: Rgba { a, ..blue }.into(), offset: point(px(0.0), px(0.0)), blur_radius: px(r / 2.0), spread_radius: px(0.0), inset: false }]);
            root = root.child(div().absolute().left(px(sx)).top(px(sy)).w(px(sw)).h(px(sh)).overflow_hidden().child(light));
        }
    }
    root.into_any_element()
}

fn same(a: &str, b: &str) -> bool {
    a.trim_start_matches("0x").eq_ignore_ascii_case(b.trim_start_matches("0x"))
}

/// Hyprland's `openwindow>>ADDRESS,...`: the new window takes Create once it is laid out.
pub(crate) fn window_opened(event: &str) {
    let Some(addr) = event.strip_prefix("openwindow>>").and_then(|r| r.split(',').next()).map(str::to_string) else { return };
    if tier() == Tier::Off {
        return;
    }
    let _ = std::thread::Builder::new().name("cue-window".into()).spawn(move || {
        // The layout places a new window a frame or two after the event.
        std::thread::sleep(Duration::from_millis(120));
        window(&addr, Cue::Create);
    });
}

/// Paints the frames of a layer, `paints` in the element's own px.
fn paint_layer(paints: Vec<Paint>) -> AnyElement {
    let (red, blue) = (style::red(), style::agent());
    canvas(
        |_, _, _| {},
        move |bounds: Bounds<gpui::Pixels>, _, window: &mut Window, _| {
            let (ox, oy) = (f32::from(bounds.origin.x), f32::from(bounds.origin.y));
            for p in &paints {
                let [x, y, w, h] = p.rect;
                for d in &p.dots {
                    let b = Bounds::new(point(px(ox + x + d.x), px(oy + y + d.y)), size(px(d.size), px(d.size)));
                    window.paint_quad(fill(b, Rgba { r: d.rgb[0], g: d.rgb[1], b: d.rgb[2], a: d.a }));
                }
                if let Some(f) = p.fringe {
                    let s = f.split;
                    let outer = Bounds::new(point(px(ox + x - s), px(oy + y - s)), size(px(w + 2.0 * s), px(h + 2.0 * s)));
                    window.paint_quad(outline(outer, Rgba { a: f.a, ..red }, BorderStyle::Solid));
                    if w > 2.0 * s + 2.0 && h > 2.0 * s + 2.0 {
                        let inner = Bounds::new(point(px(ox + x + s), px(oy + y + s)), size(px(w - 2.0 * s), px(h - 2.0 * s)));
                        window.paint_quad(outline(inner, Rgba { a: f.a, ..blue }, BorderStyle::Solid));
                    }
                }
            }
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
    .into_any_element()
}

impl Shell {
    /// Plays `cue` on `target` (the one way every surface asks for a cue). True when it started.
    pub(crate) fn cue(&mut self, target: Target, cue: Cue) -> bool {
        let played = self.desk.cues.play(target, cue, tier(), tone_rgb(cue.tone()), Instant::now());
        if played {
            crate::wake::poke();
        }
        played
    }

    /// Takes the cues other threads posted. True when one started.
    pub(crate) fn drain_cues(&mut self) -> bool {
        let posted = std::mem::take(&mut *POSTED.lock().unwrap_or_else(|e| e.into_inner()));
        let mut any = posted.into_iter().fold(false, |any, (t, c)| self.cue(t, c) | any);
        if let Some((address, r)) = GLOW_POSTED.lock().unwrap_or_else(|e| e.into_inner()).take() {
            let glow = &mut self.desk.cues.glow;
            if self.island.switcher.open && glow.want.as_deref().is_some_and(|w| same(w, &address)) {
                glow.show(&address, r, Instant::now(), crate::bloom::glow_off());
                any = true;
            }
        }
        any
    }

    /// The switcher's highlight is on `address` (None: on nothing, or the switcher closed): the glow
    /// follows it. The window's rect is read off the UI thread; a window not on screen does not glow.
    pub(crate) fn glow_switch(&mut self, address: Option<&str>) {
        let glow = &mut self.desk.cues.glow;
        if glow.want.as_deref() == address {
            return;
        }
        glow.want = address.map(str::to_string);
        glow.leave(Instant::now());
        let Some(address) = address.map(str::to_string) else { return };
        if crate::bloom::glow_off() {
            return;
        }
        std::thread::spawn(move || {
            if let Some(found) = window_on_screen(&address) {
                *GLOW_POSTED.lock().unwrap_or_else(|e| e.into_inner()) = Some(found);
                crate::wake::poke();
            }
        });
    }

    /// A tile is about to go: it dissolves where it was drawn.
    pub(crate) fn cue_tile_gone(&mut self, id: &str) {
        if let Some((_, x, y, w, h)) = self.desk.rects.iter().find(|r| r.0 == id).cloned() {
            self.cue(Target::rect(Layer::Desk, format!("tile:{id}"), [x, y, w, h]), Cue::Remove);
        }
    }

    /// The workspace definitions were read again: a new index is a new workspace (the desk takes Create).
    pub(crate) fn cue_workspaces(&mut self) {
        let now: Vec<i64> = self.ws.defs.iter().map(|d| d.index).collect();
        let new = self.desk.cues.workspaces.as_ref().is_some_and(|before| now.iter().any(|i| !before.contains(i)));
        self.desk.cues.workspaces = Some(now);
        if new {
            self.cue(Target::desk(), Cue::Create);
        }
    }

    /// The dock's frame is laid out: the Island's changes become cues, and the companion's speech holds
    /// its loop (on the bubble when it is drawn, else on the dock).
    pub(crate) fn cue_dock(&mut self, placed: &[Placed], toast: bool, choices: bool, top: Option<Top>) {
        let rects: Vec<(Slot, [f32; 4])> = placed.iter().map(|p| (p.slot, [p.x, p.y, p.w, p.h])).collect();
        let toast_rect = rects.iter().find(|(s, _)| *s == Slot::Toast).map(|(_, r)| *r);
        let was = std::mem::take(&mut self.desk.cues.island);
        let seen = IslandSeen { toast: toast.then(|| toast_rect.or(was.toast).unwrap_or_default()), choices, top, placed: rects };
        let cues = island_cues(&was, &seen);
        self.desk.cues.island = seen;
        for (t, c) in cues {
            self.cue(t, c);
        }
        let bubble = self.desk.cues.bubble.take();
        if self.companion.speaking(Instant::now()) {
            let target = match bubble {
                Some(r) => Target::rect(Layer::Dock, "speaking", r),
                None => Target { key: "speaking".into(), ..Target::slot(Slot::Dock) },
            };
            self.cue(target, Cue::Speaking);
        }
    }

    /// Where an anchor is now, in its layer's px.
    fn cue_rect(&self, a: &Anchor) -> Option<[f32; 4]> {
        match a {
            Anchor::Rect(r) => Some(*r),
            Anchor::Tile(id) => self.desk.rects.iter().find(|r| &r.0 == id).map(|r| [r.1, r.2, r.3, r.4]),
            Anchor::Slot(s) => {
                let placed = &self.desk.cues.island.placed;
                placed.iter().find(|(p, _)| p == s).or_else(|| placed.iter().find(|(p, _)| *p == Slot::Dock)).map(|(_, r)| *r)
            }
            Anchor::Screen => Some([0.0, 0.0, self.desk.cues.view.0, self.desk.cues.view.1]),
        }
    }

    /// The cues of a surface's part, over everything else on it.
    pub(crate) fn render_cues(&mut self, part: Part, vw: f32, vh: f32) -> Option<AnyElement> {
        let layers: &[Layer] = match part {
            Part::Desktop => &[Layer::Desk],
            Part::Dock => &[Layer::Dock],
            Part::All => &[Layer::Desk, Layer::Dock, Layer::Over],
        };
        if part != Part::Dock {
            self.desk.cues.view = (vw, vh);
        }
        let now = Instant::now();
        let paints: Vec<Paint> = layers.iter().flat_map(|l| self.desk.cues.frame(*l, now, |a| self.cue_rect(a))).collect();
        (!paints.is_empty()).then(|| paint_layer(paints))
    }

    /// The desktop or the dock surface wants frames for its cues (the single window draws all three).
    pub(crate) fn cues_animating(&mut self, part: Part) -> bool {
        let now = Instant::now();
        let c = &mut self.desk.cues;
        match part {
            Part::Desktop => c.animating(Layer::Desk, now),
            Part::Dock => c.animating(Layer::Dock, now),
            Part::All => c.animating(Layer::Desk, now) | c.animating(Layer::Dock, now) | c.animating(Layer::Over, now),
        }
    }

    /// The shared ticker: opens the overlay surface while a window cue plays (it removes itself).
    pub(crate) fn sync_cue_layer(&mut self, cx: &mut Context<Self>) {
        if !self.island.switcher.open && self.desk.cues.glow.want.is_some() {
            self.glow_switch(None);
        }
        let glows = self.desk.cues.glow.live();
        if self.dock_window.is_none() || self.desk.cues.surface != Surface::Closed || !(self.desk.cues.live_on(Layer::Over) || glows) {
            return;
        }
        self.desk.cues.surface = Surface::Opening;
        let shell = cx.entity();
        cx.defer(move |cx| open_surface(cx, shell));
    }
}

struct CueView {
    shell: Entity<Shell>,
    /// Since when nothing played (the surface goes after `LINGER`).
    idle: Option<Instant>,
    /// A redraw is set for the end of the linger.
    armed: bool,
    region: bool,
}

impl Render for CueView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.region {
            // Click-through: the surface takes no input at all.
            window.set_input_region(Some(&[]));
            self.region = true;
        }
        let now = Instant::now();
        let (paints, glows, busy) = self.shell.update(cx, |s, _| {
            let busy = s.desk.cues.animating(Layer::Over, now) | s.desk.cues.glow.animating(now);
            (s.desk.cues.frame(Layer::Over, now, |a| s.cue_rect(a)), s.desk.cues.glow.frame(now), busy)
        });
        if busy {
            self.idle = None;
            window.request_animation_frame();
        } else {
            let since = *self.idle.get_or_insert(now);
            if now.saturating_duration_since(since) >= LINGER {
                self.shell.update(cx, |s, _| s.desk.cues.surface = Surface::Closed);
                window.remove_window();
                return div().into_any_element();
            }
            if !self.armed {
                self.armed = true;
                let at = since + LINGER;
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(at.saturating_duration_since(Instant::now()) + Duration::from_millis(5)).await;
                    let _ = this.update(cx, |v, cx| {
                        v.armed = false;
                        cx.notify();
                    });
                })
                .detach();
            }
        }
        let mut root = div().size_full().relative();
        if !glows.is_empty() {
            root = root.child(paint_glows(glows));
        }
        if !paints.is_empty() {
            root = root.child(paint_layer(paints));
        }
        root.into_any_element()
    }
}

fn open_surface(cx: &mut App, shell: Entity<Shell>) {
    #[cfg(target_os = "linux")]
    {
        use gpui::layer_shell::{Anchor as Edge, KeyboardInteractivity, Layer as Stack, LayerShellOptions};
        use gpui::{WindowBackgroundAppearance, WindowBounds, WindowKind, WindowOptions};
        let screen = cx.primary_display().map(|d| d.bounds().size).unwrap_or(size(px(1920.0), px(1080.0)));
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(point(px(0.0), px(0.0)), screen))),
            kind: WindowKind::LayerShell(LayerShellOptions {
                namespace: "os-fx".into(),
                layer: Stack::Overlay,
                anchor: Edge::TOP | Edge::BOTTOM | Edge::LEFT | Edge::RIGHT,
                exclusive_zone: Some(px(-1.0)),
                keyboard_interactivity: KeyboardInteractivity::None,
                ..Default::default()
            }),
            window_background: WindowBackgroundAppearance::Transparent,
            focus: false,
            ..Default::default()
        };
        let s = shell.clone();
        let opened = cx.open_window(options, move |_, cx| {
            cx.new(|cx| {
                cx.observe(&s, |_, _, cx| cx.notify()).detach();
                CueView { shell: s, idle: None, armed: false, region: false }
            })
        });
        shell.update(cx, |shell, _| {
            shell.desk.cues.surface = match opened {
                Ok(h) => Surface::Open(h.into()),
                Err(e) => {
                    log::warn!("[cue] no overlay surface: {e}");
                    Surface::Closed
                }
            }
        });
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (cx, shell);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use os_ui::look::{Backdrop, Look, Theme, Tier as LookTier};

    const BLUE: [f32; 3] = [0.36, 0.51, 1.0];

    fn look(tier: LookTier, reduce_motion: bool, turbo: bool) -> Look {
        Look { tier, reduce_motion, backdrop: Backdrop::Gpu, window_opacity: 80, panel_opacity: 100, theme: Theme::Paper, turbo }
    }

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn the_tier_follows_the_look_and_the_setting() {
        assert_eq!(tier_of(&look(LookTier::Full, false, false), true), Tier::Full);
        assert_eq!(tier_of(&look(LookTier::Lean, false, false), true), Tier::Lean);
        // Reduce motion, turbo (which is Lean with reduce motion) and the setting off: nothing.
        assert_eq!(tier_of(&look(LookTier::Full, true, false), true), Tier::Off);
        assert_eq!(tier_of(&look(LookTier::Lean, true, true), true), Tier::Off);
        assert_eq!(tier_of(&look(LookTier::Full, false, true), true), Tier::Off);
        assert_eq!(tier_of(&look(LookTier::Full, false, false), false), Tier::Off);
        // On unless settings.json says otherwise.
        assert!(enabled_in(&serde_json::json!({})));
        assert!(!enabled_in(&serde_json::json!({ KEY: false })));
        assert!(enabled_in(&serde_json::json!({ KEY: true, "reduce_motion": true })));
    }

    #[test]
    fn no_effect_under_reduce_motion() {
        let mut c = Cues::default();
        let t0 = Instant::now();
        let off = tier_of(&look(LookTier::Full, true, false), true);
        for cue in Cue::ALL {
            assert!(!c.play(Target::tile("a"), cue, off, BLUE, t0), "{cue:?}");
        }
        for layer in [Layer::Desk, Layer::Dock, Layer::Over] {
            assert!(!c.animating(layer, t0) && !c.live_on(layer));
            assert!(c.frame(layer, t0 + ms(100), |_| Some([0.0, 0.0, 300.0, 200.0])).is_empty());
        }
    }

    #[test]
    fn tiers_gate_the_whole_effect_and_lean_is_one_short_ring() {
        let rect = |_: &Anchor| Some([10.0, 10.0, 320.0, 200.0]);
        let t0 = Instant::now();
        let mut full = Cues::default();
        assert!(full.play(Target::tile("a"), Cue::Error, Tier::Full, BLUE, t0));
        let mut lean = Cues::default();
        assert!(lean.play(Target::tile("a"), Cue::Error, Tier::Lean, BLUE, t0));
        // Full splits the channels; Lean draws dots only and is over before 300 ms.
        let split = (0..45).any(|i| full.frame(Layer::Desk, t0 + ms(i * 10), rect).iter().any(|p| p.fringe.is_some()));
        assert!(split, "full has the split outline");
        for i in 0..30 {
            assert!(lean.frame(Layer::Desk, t0 + ms(i * 10), rect).iter().all(|p| p.fringe.is_none()));
        }
        assert!(!lean.frame(Layer::Desk, t0 + ms(80), rect).is_empty(), "lean shows its ring");
        assert!(!lean.animating(Layer::Desk, t0 + ms(300)), "lean is done under 300 ms");
        assert!(full.animating(Layer::Desk, t0 + ms(300)), "full still runs");
        assert!(!full.animating(Layer::Desk, t0 + ms(1000)));
        // A cue on one layer never asks another for frames.
        assert!(!full.animating(Layer::Dock, t0 + ms(100)) && !full.animating(Layer::Over, t0 + ms(100)));
    }

    #[test]
    fn the_rate_limit_cuts_storms() {
        let t0 = Instant::now();
        let mut c = Cues::default();
        // The same cue on the same target again at once: ignored; after `RESTART`: restarts.
        assert!(c.play(Target::tile("a"), Cue::Notify, Tier::Full, BLUE, t0));
        assert!(!c.play(Target::tile("a"), Cue::Notify, Tier::Full, BLUE, t0 + ms(50)));
        assert!(!c.play(Target::tile("a"), Cue::Create, Tier::Full, BLUE, t0 + ms(100)), "same weight, too soon");
        assert!(c.play(Target::tile("a"), Cue::Notify, Tier::Full, BLUE, t0 + RESTART + ms(1)));
        // A heavier cue cuts in at once; a lighter one never cuts it short.
        assert!(c.play(Target::tile("a"), Cue::Error, Tier::Full, BLUE, t0 + RESTART + ms(2)));
        assert!(!c.play(Target::tile("a"), Cue::Notify, Tier::Full, BLUE, t0 + RESTART + ms(300)));
        assert_eq!(c.live.len(), 1, "one cue per target");

        // At most MAX_LIVE at once.
        let t1 = t0 + ms(5000);
        let mut c = Cues::default();
        for i in 0..MAX_LIVE {
            assert!(c.play(Target::tile(&format!("t{i}")), Cue::Create, Tier::Full, BLUE, t1));
        }
        assert!(!c.play(Target::tile("more"), Cue::Create, Tier::Full, BLUE, t1));
        // An error still gets in, in place of the oldest lighter cue.
        assert!(c.play(Target::tile("bad"), Cue::Error, Tier::Full, BLUE, t1));
        assert_eq!(c.live.len(), MAX_LIVE);

        // At most PER_SECOND new cues a second, even as they end.
        let mut c = Cues::default();
        let started = (0..20).filter(|i| c.play(Target::tile(&format!("s{i}")), Cue::Error, Tier::Full, BLUE, t1 + ms(i * 50))).count();
        assert_eq!(started, PER_SECOND);
        assert!(c.play(Target::tile("later"), Cue::Error, Tier::Full, BLUE, t1 + ms(2100)));
    }

    #[test]
    fn speaking_loops_only_while_held() {
        let t0 = Instant::now();
        let mut c = Cues::default();
        let target = || Target::rect(Layer::Dock, "speaking", [0.0, 0.0, 300.0, 80.0]);
        assert!(c.play(target(), Cue::Speaking, Tier::Full, BLUE, t0));
        // Held every frame for 3 s: one cue, still running (longer than any one-shot).
        for i in 1..=180 {
            assert!(!c.play(target(), Cue::Speaking, Tier::Full, BLUE, t0 + ms(i * 16)));
        }
        let last = t0 + ms(180 * 16);
        assert!(c.animating(Layer::Dock, last));
        assert_eq!(c.live.len(), 1);
        // The speech stops: it fades and is gone.
        assert!(c.animating(Layer::Dock, last + SPEAK_GRACE + ms(100)));
        assert!(!c.animating(Layer::Dock, last + SPEAK_GRACE + SPEAK_FADE + ms(1)));
        assert!(c.live.is_empty());
        // Lean: one short ring when the speech starts, nothing while it goes on, no new ring each frame.
        let mut c = Cues::default();
        assert!(c.play(target(), Cue::Speaking, Tier::Lean, BLUE, t0));
        for i in 1..60 {
            c.play(target(), Cue::Speaking, Tier::Lean, BLUE, t0 + ms(i * 16));
        }
        assert!(!c.animating(Layer::Dock, t0 + ms(59 * 16)), "no frames after the one ring");
    }

    #[test]
    fn each_event_has_its_preset_and_colour() {
        let want = [
            (Cue::Focus, Preset::Focus, Tone::Agent, Motion::Forward),
            (Cue::Speaking, Preset::Speaking, Tone::Agent, Motion::Forward),
            (Cue::Error, Preset::Error, Tone::Alert, Motion::Forward),
            (Cue::Notify, Preset::Arrival, Tone::Agent, Motion::Forward),
            (Cue::Attention, Preset::Focus, Tone::Action, Motion::Forward),
            (Cue::Create, Preset::Arrival, Tone::Agent, Motion::Forward),
            (Cue::Remove, Preset::Focus, Tone::Agent, Motion::Dissolve),
        ];
        for (cue, preset, tone, motion) in want {
            assert_eq!((cue.preset(), cue.tone(), cue.motion()), (preset, tone, motion), "{cue:?}");
            let p = cue.prism(BLUE);
            assert_eq!(p.palette[2], BLUE, "{cue:?}: the token is the palette's middle stop");
            // Calm: one-shots between 0.4 and 0.9 s; only speaking loops.
            if cue == Cue::Speaking {
                assert!(p.period > 0.0 && p.intensity < 0.7);
            } else {
                assert!(p.period == 0.0 && (0.4..=0.9).contains(&p.length), "{cue:?}: {}", p.length);
            }
        }
        // The Island's moments.
        let none = IslandSeen::default();
        let toast = IslandSeen { toast: Some([10.0, 20.0, 500.0, 60.0]), ..Default::default() };
        let cues = |a: &IslandSeen, b: &IslandSeen| island_cues(a, b).into_iter().map(|(t, c)| (t.anchor, c)).collect::<Vec<_>>();
        assert_eq!(cues(&none, &toast), vec![(Anchor::Slot(Slot::Toast), Cue::Notify)]);
        assert_eq!(cues(&toast, &toast), vec![]);
        assert_eq!(cues(&toast, &none), vec![(Anchor::Rect([10.0, 20.0, 500.0, 60.0]), Cue::Remove)]);
        let ask = IslandSeen { top: Some(Top::Permission), ..Default::default() };
        assert_eq!(cues(&none, &ask), vec![(Anchor::Slot(Slot::Top), Cue::Attention)]);
        let err = IslandSeen { top: Some(Top::ModelError), ..Default::default() };
        assert_eq!(cues(&ask, &err), vec![(Anchor::Slot(Slot::Top), Cue::Error)]);
        let menu = IslandSeen { top: Some(Top::Menu), ..Default::default() };
        assert_eq!(cues(&none, &menu), vec![], "menus are not attention");
        let chips = IslandSeen { choices: true, ..Default::default() };
        assert_eq!(cues(&none, &chips), vec![(Anchor::Slot(Slot::Choices), Cue::Attention)]);
    }

    #[test]
    fn a_removed_target_dissolves_to_nothing() {
        let t0 = Instant::now();
        let mut c = Cues::default();
        assert!(c.play(Target::rect(Layer::Desk, "tile:x", [0.0, 0.0, 360.0, 240.0]), Cue::Remove, Tier::Full, BLUE, t0));
        let rect = |a: &Anchor| match a {
            Anchor::Rect(r) => Some(*r),
            _ => None,
        };
        let n = |ms_: u64| c.frame(Layer::Desk, t0 + ms(ms_), rect).iter().map(|p| p.dots.len()).sum::<usize>();
        assert!(n(0) > 1000, "it starts as a field of dots");
        assert!(n(300) < n(0));
        assert_eq!(n(599), 0, "nothing left at the end");
        assert!(!c.animating(Layer::Desk, t0 + ms(600)));
    }

    /// Every cue's frames over a mock desk, as the shell paints them, into `OS_CUE_FRAMES`/<cue>-<tier>-<theme>/
    /// (PNG, 30 fps): `OS_CUE_FRAMES=dir cargo test --release -- --ignored cue_frames`.
    #[test]
    #[ignore]
    fn cue_frames() {
        let Some(dir) = std::env::var_os("OS_CUE_FRAMES") else { return };
        let (cw, ch) = (480usize, 300usize);
        for theme in [Theme::Paper, Theme::Graphite] {
            let k = os_ui::style::tokens_of(theme);
            let px = |c: u32| [(c >> 16) as u8, (c >> 8) as u8, c as u8];
            // The desk, one tile with a seam and a few ink bars.
            let mut bg = vec![px(k.desk); cw * ch];
            let tile = [60.0f32, 50.0, 360.0, 200.0];
            for y in 0..ch {
                for x in 0..cw {
                    let (fx, fy) = (x as f32, y as f32);
                    let inside = fx >= tile[0] && fx < tile[0] + tile[2] && fy >= tile[1] && fy < tile[1] + tile[3];
                    if inside {
                        let edge = fx < tile[0] + 1.0 || fx >= tile[0] + tile[2] - 1.0 || fy < tile[1] + 1.0 || fy >= tile[1] + tile[3] - 1.0;
                        let bar = ((fy - tile[1] - 30.0) as i32).rem_euclid(34) < 8 && fy > tile[1] + 20.0 && fx > tile[0] + 24.0 && fx < tile[0] + 24.0 + (tile[2] - 48.0) * (1.0 - ((fy - tile[1]) / tile[3]) * 0.5);
                        bg[y * cw + x] = px(if edge { k.seam } else if bar { k.ink3 } else { k.panel });
                    }
                }
            }
            let (agent, action, needs, red, blue) = (os_fx::color::hex(k.agent), os_fx::color::hex(k.action), os_fx::color::hex(k.needs), px(k.needs), px(k.agent));
            for cue in Cue::ALL {
                let rgb = match cue.tone() {
                    Tone::Agent => agent,
                    Tone::Action => action,
                    Tone::Alert => needs,
                };
                for (tier_name, tier) in [("full", Tier::Full), ("lean", Tier::Lean)] {
                    let out = std::path::Path::new(&dir).join(format!("{}-{tier_name}-{}", format!("{cue:?}").to_lowercase(), theme.key()));
                    std::fs::create_dir_all(&out).unwrap();
                    let mut c = Cues::default();
                    let t0 = Instant::now();
                    let target = Target::rect(Layer::Desk, "mock", tile);
                    assert!(c.play(target.clone(), cue, tier, rgb, t0));
                    let secs = if cue == Cue::Speaking { 2.2 } else { cue.prism(rgb).length + 0.25 };
                    let frames = (secs * 30.0) as u64;
                    for f in 0..frames {
                        let now = t0 + Duration::from_millis(f * 1000 / 30);
                        // Speaking is held for the first 1.6 s, then fades.
                        if cue == Cue::Speaking && f * 1000 / 30 < 1600 {
                            c.play(target.clone(), cue, tier, rgb, now);
                        }
                        let mut img: Vec<[f32; 3]> = bg.iter().map(|p| p.map(|v| v as f32 / 255.0)).collect();
                        for p in c.frame(Layer::Desk, now, |a| match a {
                            Anchor::Rect(r) => Some(*r),
                            _ => None,
                        }) {
                            let [x0, y0, w, h] = p.rect;
                            for d in &p.dots {
                                let (ax, ay) = ((x0 + d.x).round() as i64, (y0 + d.y).round() as i64);
                                let s = d.size.round().max(1.0) as i64;
                                for y in ay..ay + s {
                                    for x in ax..ax + s {
                                        if x >= 0 && y >= 0 && (x as usize) < cw && (y as usize) < ch {
                                            let q = &mut img[y as usize * cw + x as usize];
                                            for i in 0..3 {
                                                q[i] = q[i] * (1.0 - d.a) + d.rgb[i] * d.a;
                                            }
                                        }
                                    }
                                }
                            }
                            if let Some(fr) = p.fringe {
                                let mut line = |rx: f32, ry: f32, rw: f32, rh: f32, col: [u8; 3]| {
                                    let (l, t, r, b) = (rx.round() as i64, ry.round() as i64, (rx + rw).round() as i64 - 1, (ry + rh).round() as i64 - 1);
                                    let mut put = |x: i64, y: i64| {
                                        if x >= 0 && y >= 0 && (x as usize) < cw && (y as usize) < ch {
                                            let q = &mut img[y as usize * cw + x as usize];
                                            for i in 0..3 {
                                                q[i] = q[i] * (1.0 - fr.a) + col[i] as f32 / 255.0 * fr.a;
                                            }
                                        }
                                    };
                                    for x in l..=r {
                                        put(x, t);
                                        put(x, b);
                                    }
                                    for y in t + 1..b {
                                        put(l, y);
                                        put(r, y);
                                    }
                                };
                                line(x0 - fr.split, y0 - fr.split, w + 2.0 * fr.split, h + 2.0 * fr.split, red);
                                line(x0 + fr.split, y0 + fr.split, w - 2.0 * fr.split, h - 2.0 * fr.split, blue);
                            }
                        }
                        let bytes: Vec<u8> = img.iter().flat_map(|p| p.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8)).collect();
                        image::save_buffer(out.join(format!("f{f:03}.png")), &bytes, cw as u32, ch as u32, image::ExtendedColorType::Rgb8).unwrap();
                    }
                }
            }
        }
    }

    #[test]
    fn windows_only_get_their_border() {
        assert_eq!(region(Layer::Over, 300.0, 200.0), Region::Edge(WINDOW_BAND));
        assert_eq!(region(Layer::Desk, 300.0, 200.0), Region::Full);
        assert!(matches!(region(Layer::Desk, 1920.0, 1080.0), Region::Edge(_)));
        assert_eq!(Target::window("0xAB", [0.0; 4]).key, Target::window("AB", [0.0; 4]).key);
    }
}
