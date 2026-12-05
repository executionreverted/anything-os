//! The intent workspaces as cartridges on the left of the top bar (bar/cartridge.rs): each one a bar
//! key (`topbar::key_frame`, the modules' height, radius, padding and text) with the workspace's logo
//! and its label; with more than `ROOMY` workspaces the inactive ones show the logo only, the label as
//! a tooltip. The active one has the pressed-key fill and its logo in its plate hue (the action colour
//! without one). A small dot marks a workspace the composer is preparing (its tooltip says so). A click
//! switches to it (Hyprland, which also sends the event the cartridges follow); a click on the active
//! one opens the overview; dragged sideways, the cartridges reorder (bar/wsorder.rs, `os-ws order`); a
//! right click opens the workspace's settings menu under it (wsmenu.rs). The
//! `+` key after them opens the shelf of saved and suggested cartridges (bar/cartridge.rs).
//!
//! Each cartridge carries one dot per window on its workspace (at most five, then a plus) along its
//! bottom, the one focused there last lit, a window that asks for attention red. They follow
//! Hyprland's events (hyprws.rs `View`): the bar is woken when the windows change, never polled.
//!
//! Resting the pointer on another workspace's cartridge for a moment pulls it down into its card (the
//! bar's dropdown morph, `Module::Peek`, in the cartridge's notched outline): the sticker, the window
//! and tile counts and icon keys (switch to, edit: the right-click menu, duplicate); its intent (the
//! definition's brief) in plain sans; its rules beside the picture (rules that switch to it, what runs
//! on entry, Do Not Disturb, from os-rules read off the UI thread when a card opens), its apps and
//! pinned tiles; and the picture: a small mini bento of that workspace over its plate hue's tint, its
//! tiles as mini cards (title on their plate) where the desktop flows them, its windows at their real
//! places and sizes as the picture last taken of them (bar/wsthumbs.rs) with their app's glyph on a
//! corner, or, without a picture (Lean, never seen yet), a card with the glyph and title. A click on a
//! window goes there. Moving to another tab morphs the peek across; leaving the tab and the peek
//! tucks it away.
//!
//! A tab's logo (`Logo`) is, in this order: the workspace's own SVG (`icon = "custom"` and a clean file
//! in ~/.local/share/os/workspaces/logos, os-wsfiles logo.rs), the solid round dot (`dot`, Home's), a
//! glyph of the bar's dot-matrix set, a line icon of the OS set, a glyph for a built-in workspace's
//! name, its number.
use super::cartridge::{self as cart, CardKey, ROOMY};
use super::panels::{Rows as PanelRows, HEAD, ROW};
use super::ui::{count_chips, dim, glyph, icon_key, label, line, value, Rows, BRIEFCASE, DIGITS, GAMEPAD, GLYPH, SPARKLE, TARGET};
use crate::hyprws::{self, Dots, View, Win};
use crate::i18n::Sentence;
use crate::topbar::{key_frame, key_text, short, Bar, Module, Snap, KEY_GAP, KEY_H, PAD};
use crate::wsui::WsTab;
use crate::{i18n, style};
use gpui::{canvas, deferred, div, fill, img, point, prelude::*, px, size, svg, AnyElement, Bounds, Context, MouseButton, ObjectFit, RenderImage, Rgba, StyledImage, Window};
use os_ui::icons::{icon, tip, Icon};
use os_ui::style::Plate;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Window dots: at most this many, then a plus.
const MAX_DOTS: usize = 5;
/// The glyphs' dot and pitch (bar/ui.rs), so the window dots sit on the same grid.
const DOT: f32 = 2.0;
const STEP: f32 = 3.0;
/// How long the pointer rests on a tab before its peek grows, and how long the peek waits after the
/// pointer left the tab and the peek (crossing the gap between them).
const HOVER_DELAY: Duration = Duration::from_millis(750);
const LEAVE_GRACE: Duration = Duration::from_millis(160);
/// The card's width, its picture's, and its rules column's (inside the panel padding, the row inset and
/// the gap between them).
pub(crate) const PEEK_W: f32 = 520.0;
pub(crate) const PLAN_W: f32 = 300.0;
const FACTS_W: f32 = PEEK_W - 2.0 * PAD - 20.0 - PLAN_W - BODY_GAP;
/// The gap between the picture and the rules (a `line` row's).
const BODY_GAP: f32 = 12.0;
/// The intent's row.
const BRIEF_H: f32 = 44.0;
/// Rules read for a card are read again after this long.
const RULES_FRESH: Duration = Duration::from_secs(20);
/// Tiles drawn at most.
const MAX_TILES: usize = 16;

/// The cartridges' state: each one's seat, where each was laid out (window x and width), and the hover
/// that opens a card.
pub(crate) struct Tabs {
    tabs: Rc<RefCell<HashMap<i64, (f32, f32)>>>,
    /// A window dragged over the tabs (bar/wsdrop.rs).
    pub(crate) drag: super::wsdrop::Drag,
    /// The bar follows Hyprland's window view (started at the first frame).
    watching: bool,
    /// The inactive tab under the pointer, and whether the pointer is over the open peek.
    pub(super) hover: Option<i64>,
    over_peek: bool,
    /// Bumped on every hover change: a pending open or close acts only if nothing changed since.
    pub(super) hover_gen: u64,
    /// The cartridges as last drawn, in order: (name, workspace number).
    pub(super) shown: Vec<(String, i64)>,
    /// A press on a cartridge and the drag that reorders them (bar/wsorder.rs).
    pub(crate) reorder: super::wsorder::Reorder,
    /// The peek's window under the pointer (its address).
    peek_window: Option<String>,
    /// The windows' pictures (bar/wsthumbs.rs).
    pub(crate) thumbs: super::wsthumbs::Thumbs,
    /// The automation rules for the cards, and when they were read.
    rules: Arc<Vec<os_rules::Rule>>,
    rules_at: Option<Instant>,
    /// The agent's pending proposals for the shelf (bar/cartridge.rs).
    pub(crate) proposals: Vec<os_wsfiles::Proposed>,
    /// The active cartridge changing hands (`TabSwitch`).
    pub(crate) switch: TabSwitch,
}

/// The active cartridge moving from one tab to another: the plate's fill passes from the old one to
/// the new one, the new one's glyph dots light up in a sweep in the direction of travel
/// (os_ui::dotmatrix::sweep) and a label that only the active one shows opens out of it while the old
/// one's closes, so the widths glide too. One MORPH spring (about 180 ms), no glow; on Lean its frames
/// are paced (os_ui::reveal::paced, four or more steps), with reduce motion it lands at once.
pub(crate) struct TabSwitch {
    /// The tab it left, the tab it is on (workspace numbers), and the direction: +1 to the right.
    pub from: Option<i64>,
    pub to: Option<i64>,
    pub dir: f32,
    p: os_ui::motion::Spring,
    clock: os_ui::motion::Clock,
}

impl TabSwitch {
    pub fn new() -> Self {
        Self { from: None, to: None, dir: 1.0, p: os_ui::motion::Spring::ratio(os_ui::motion::Preset::Morph, 1.0), clock: os_ui::motion::Clock::new() }
    }

    /// The active tab now (`order`: the tabs left to right). A change starts a switch; the first one
    /// seen just is.
    pub fn track(&mut self, active: Option<i64>, order: &[i64]) {
        if active == self.to {
            return;
        }
        let from = std::mem::replace(&mut self.to, active);
        let at = |ws: Option<i64>| ws.and_then(|w| order.iter().position(|o| *o == w));
        match (at(from), at(active)) {
            (Some(a), Some(b)) => {
                self.from = from;
                self.dir = if b < a { -1.0 } else { 1.0 };
                self.p.snap(0.0);
                self.p.to(1.0);
            }
            _ => {
                self.from = None;
                self.p.snap(1.0);
            }
        }
    }

    /// Steps by `dt` in mode `m`; true while it still moves (the bar wants a frame).
    pub fn step_with(&mut self, dt: f32, m: os_ui::motion::Mode) -> bool {
        use os_ui::motion::Animated;
        let moving = self.p.step(os_ui::reveal::paced(dt, m), m.reduce);
        if !moving {
            self.from = None;
        }
        moving
    }

    /// Steps on its own clock in the current motion mode.
    pub fn step(&mut self) -> bool {
        let dt = self.clock.tick();
        let moving = self.step_with(dt, os_ui::motion::mode());
        if !moving {
            self.clock.rest();
        }
        moving
    }

    /// 0 at the switch, 1 when it has landed (clamped: MORPH's hair of overshoot never shows).
    pub fn progress(&self) -> f32 {
        self.p.get().clamp(0.0, 1.0)
    }

    /// How much tab `ws` is the active one now: 1 or 0 at rest, between while it changes hands.
    pub fn share(&self, ws: i64, active: bool) -> f32 {
        let p = self.progress();
        if self.to == Some(ws) && self.from.is_some() {
            p
        } else if self.from == Some(ws) {
            1.0 - p
        } else if active {
            1.0
        } else {
            0.0
        }
    }
}

impl Tabs {
    /// Each tab's laid-out left edge and width (window coordinates).
    pub(crate) fn tab_rects(&self) -> HashMap<i64, (f32, f32)> {
        self.tabs.borrow().clone()
    }

    /// `seats`: where the seats are kept, shared with the desktop (a tile dragged up onto a cartridge,
    /// tilews.rs).
    pub fn new(seats: crate::tilews::TabRects) -> Self {
        Self {
            tabs: seats,
            drag: Default::default(),
            watching: false,
            hover: None,
            over_peek: false,
            hover_gen: 0,
            shown: Vec::new(),
            reorder: Default::default(),
            peek_window: None,
            thumbs: super::wsthumbs::Thumbs::new(),
            rules: Arc::default(),
            rules_at: None,
            proposals: Vec::new(),
            switch: TabSwitch::new(),
        }
    }
}

/// The round dot as a 7×7 glyph, for the dot-matrix places (the switch hint, the overview).
///
/// . . # # # . .
/// . # # # # # .
/// # # # # # # #
/// # # # # # # #
/// # # # # # # #
/// . # # # # # .
/// . . # # # . .
pub(crate) const DISC: Rows = [0b0011100, 0b0111110, 0b1111111, 0b1111111, 0b1111111, 0b0111110, 0b0011100];
/// A house: a roof, the walls and a door.
///
/// . . . # . . .
/// . . # . # . .
/// . # . . . # .
/// # # # # # # #
/// . # . . . # .
/// . # . # . # .
/// . # # # # # .
pub(crate) const HOUSE: Rows = [0b0001000, 0b0010100, 0b0100010, 0b1111111, 0b0100010, 0b0101010, 0b0111110];

/// A workspace's logo as the tabs draw it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Logo {
    /// Its own SVG (sanitised), drawn as a mask in the tab's ink.
    Custom(Arc<[u8]>),
    /// The solid round dot.
    Dot,
    /// A glyph of the bar's dot-matrix set (a digit for a workspace without a logo).
    Glyph(Rows),
    /// A line icon of the OS set.
    Line(Icon),
    /// Its number as text (no digit glyph past 9).
    Number(i64),
}

/// A Lucide name of the OS icon set (older definitions say "target", "sparkle", "gamepad", "home").
pub(crate) fn line_icon(name: &str) -> Option<Icon> {
    let name = match name {
        "target" => "crosshair",
        "sparkle" => "sparkles",
        "gamepad" => "gamepad-2",
        "home" => "house",
        n => n,
    };
    Icon::ALL.iter().copied().find(|i| i.name() == name && *i != Icon::Dot)
}

/// The bar's own dot-matrix glyph for an icon name.
fn dot_glyph(icon: &str) -> Option<Rows> {
    Some(match icon {
        "briefcase" => BRIEFCASE,
        "target" | "crosshair" => TARGET,
        "sparkle" | "sparkles" => SPARKLE,
        "gamepad" | "gamepad-2" => GAMEPAD,
        "house" | "home" => HOUSE,
        _ => return None,
    })
}

/// The dot glyph of a logo name: the bar's own (`dot_glyph`), else the line icon's (hand-drawn or
/// rasterised, bar/dotlogo.rs); the disc for the dot.
pub(crate) fn logo_rows(icon: &str) -> Option<Rows> {
    if icon == os_wsfiles::logo::DOT {
        return Some(DISC);
    }
    dot_glyph(icon).or_else(|| line_icon(icon).and_then(super::dotlogo::of_icon))
}

/// The logo of a workspace (`custom`: its own SVG, read only when the definition asks for it). The order
/// is the module's: own SVG, dot, dot glyph, line icon, a built-in's glyph by name, its number. Every
/// logo is a dot glyph (an SVG rasterised into the grid, bar/dotlogo.rs); the SVG or the line icon
/// themselves only when that fails.
pub(crate) fn resolve(icon: &str, name: &str, index: i64, custom: impl FnOnce() -> Option<Arc<[u8]>>) -> Logo {
    if icon == os_wsfiles::logo::CUSTOM {
        if let Some(bytes) = custom() {
            return super::dotlogo::cached(&bytes).map_or(Logo::Custom(bytes), Logo::Glyph);
        }
    } else if icon == os_wsfiles::logo::DOT {
        return Logo::Dot;
    } else if let Some(rows) = dot_glyph(icon) {
        return Logo::Glyph(rows);
    } else if let Some(i) = line_icon(icon) {
        return super::dotlogo::of_icon(i).map_or(Logo::Line(i), Logo::Glyph);
    }
    match name {
        // Home keeps the internal name of workspace 1 (image/rootfs/etc/os/workspaces/work.toml).
        "work" => Logo::Dot,
        "focus" => Logo::Glyph(TARGET),
        "fun" => Logo::Glyph(GAMEPAD),
        _ => match usize::try_from(index).ok().filter(|i| (1..=9).contains(i)) {
            Some(i) => Logo::Glyph(DIGITS[i - 1]),
            None => Logo::Number(index),
        },
    }
}

thread_local! {
    /// Custom logos by workspace: the file's modification time when read, and its sanitised bytes.
    static CUSTOM: std::cell::RefCell<HashMap<String, (Option<std::time::SystemTime>, Option<Arc<[u8]>>)>> = Default::default();
}

/// Workspace `name`'s own SVG, read again only when the file changed.
pub(crate) fn custom_logo(name: &str) -> Option<Arc<[u8]>> {
    let mtime = std::fs::metadata(os_wsfiles::logo::logo_path(name)).and_then(|m| m.modified()).ok();
    CUSTOM.with(|c| {
        let mut c = c.borrow_mut();
        if let Some((_, bytes)) = c.get(name).filter(|(t, _)| *t == mtime) {
            return bytes.clone();
        }
        let bytes: Option<Arc<[u8]>> = mtime.and_then(|_| os_wsfiles::logo::read_logo(name)).map(|s| Arc::from(s.into_bytes()));
        c.insert(name.to_string(), (mtime, bytes.clone()));
        bytes
    })
}

/// A workspace's dot glyph for the dot-matrix places (the switch hint, the overview): its logo's glyph,
/// the disc for the dot, else its number as a dot digit (1 to 9); None: it shows its number as text.
pub(crate) fn mark_of(icon: &str, name: &str, index: i64) -> Option<Rows> {
    match resolve(icon, name, index, || custom_logo(name)) {
        Logo::Glyph(rows) => Some(rows),
        Logo::Dot => Some(DISC),
        _ => usize::try_from(index).ok().filter(|i| (1..=9).contains(i)).map(|i| DIGITS[i - 1]),
    }
}

/// A logo in a glyph-sized box, in `ink`.
pub(crate) fn logo_el(logo: &Logo, ink: Rgba) -> AnyElement {
    let boxed = |child: AnyElement| div().flex_none().size(px(GLYPH)).flex().items_center().justify_center().child(child).into_any_element();
    match logo {
        Logo::Custom(bytes) => boxed(svg().data(bytes).flex_none().size(px(15.0)).text_color(ink).into_any_element()),
        // The dotOS mark: one solid round dot.
        Logo::Dot => boxed(div().flex_none().size(px(10.0)).rounded_full().bg(ink).into_any_element()),
        Logo::Glyph(rows) => glyph(*rows, *rows, ink, dim()).into_any_element(),
        Logo::Line(i) => boxed(icon(*i, 15.0, ink).into_any_element()),
        Logo::Number(n) => div().font_family(style::mono()).text_size(px(11.0)).text_color(ink).child(n.to_string()).into_any_element(),
    }
}

/// A logo by its name in a pick list (setup, the tab menu): its dot glyph.
pub(crate) fn pick_el(name: &str, ink: Rgba) -> AnyElement {
    match logo_rows(name) {
        Some(rows) => glyph(rows, rows, ink, dim()).into_any_element(),
        None => div().flex_none().size(px(GLYPH)).into_any_element(),
    }
}

fn mark(t: &WsTab, ink: Rgba) -> AnyElement {
    logo_el(&resolve(&t.icon, &t.name, t.index, || custom_logo(&t.name)), ink)
}

/// The logo of the cartridge becoming active at `share` of the switch: a dot glyph's dots light column
/// by column in the direction of travel `dir` (the rest stay the grid's dim dots); other logos take
/// the ink as it passes to the hue.
fn swept_mark(t: &WsTab, ink: Rgba, share: f32, dir: f32) -> AnyElement {
    match resolve(&t.icon, &t.name, t.index, || custom_logo(&t.name)) {
        Logo::Glyph(rows) => glyph(os_ui::dotmatrix::sweep_rows(rows, 7, share, dir), rows, ink, dim()).into_any_element(),
        logo => logo_el(&logo, ink),
    }
}

/// A label opening (`share` 0 → 1) or closing out of its cartridge: it is clipped to that share of its
/// width, from the side of travel, and the gap before it opens with it, so the cartridge's width glides.
fn opening_label(label: String, ink: Rgba, share: f32, dir: f32) -> AnyElement {
    let w = label.chars().count() as f32 * crate::osd::MONO_11;
    div()
        .flex_none()
        .flex()
        .overflow_hidden()
        .when(dir < 0.0, |d| d.justify_end())
        .w(px(w * share))
        .ml(px(-crate::topbar::KEY_INNER_GAP * (1.0 - share)))
        .child(key_text(label, ink).flex_none().whitespace_nowrap())
        .into_any_element()
}

/// The workspace's glyph on a small key of its plate hue (peek, Island hint); plain ink without a hue.
pub(crate) fn hue_mark(t: &WsTab) -> AnyElement {
    match t.hue {
        Some(p) => div().flex_none().p(px(4.0)).rounded(px(style::RADIUS_KEY)).bg(p.fill()).child(mark(t, p.ink())).into_any_element(),
        None => mark(t, style::text()),
    }
}

/// A tab's tooltip while its workspace is being prepared.
fn tooltip(t: &WsTab) -> String {
    format!("{} {}", t.label, i18n::t("workspace_composing"))
}

/// A workspace's counts as chips (bar/ui.rs `count_chip`): its windows, its tiles; only those above 0.
pub(crate) fn counts(windows: usize, tiles: usize) -> Vec<(Icon, usize)> {
    [(Icon::AppWindow, windows), (Icon::Grid, tiles)].into_iter().filter(|(_, n)| *n > 0).collect()
}

/// The card's counts: windows, tiles and pinned tiles (a pin), each a chip.
pub(crate) fn card_counts(windows: usize, tiles: usize, pinned: usize) -> Vec<(Icon, usize)> {
    let mut c = counts(windows, tiles);
    if pinned > 0 {
        c.push((Icon::Pin, pinned));
    }
    c
}

/// The counts' chips, or EMPTY (one short word) without any.
pub(crate) fn counts_el(c: &[(Icon, usize)], ink: Rgba) -> AnyElement {
    if c.is_empty() {
        label(i18n::t("ws_empty"), ink).into_any_element()
    } else {
        count_chips(c, ink).into_any_element()
    }
}

/// What each window dot is: lit (focused there last), urgent, or a plain window; and whether a plus
/// follows (more windows than dots; it is urgent when a window past the dots is).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Dot {
    Window,
    Lit,
    Urgent,
}

fn dot_row(d: &Dots) -> (Vec<Dot>, Option<bool>) {
    let shown = d.n.min(MAX_DOTS);
    // A lit window past the last dot lights the last one.
    let lit = d.lit.map(|i| i.min(shown.saturating_sub(1)));
    let dots = (0..shown)
        .map(|i| match (d.urgent.get(i) == Some(&true), lit == Some(i)) {
            (true, _) => Dot::Urgent,
            (_, true) => Dot::Lit,
            _ => Dot::Window,
        })
        .collect();
    let more = (d.n > MAX_DOTS).then(|| d.urgent.iter().skip(MAX_DOTS).any(|u| *u));
    (dots, more)
}

/// The small dot of a workspace the composer is preparing (or of the `+` key with a pending proposal),
/// in the key's corner.
pub(crate) fn busy_dot(ink: Rgba) -> AnyElement {
    div().absolute().top(px(3.0)).right(px(3.0)).size(px(4.0)).rounded_full().bg(ink).into_any_element()
}

/// The window dots: a short row centred along the cartridge's bottom, in one canvas (whole pixels, like
/// the glyphs). Not after its name: on the name's baseline one dot read as a full stop ("FOCUS.").
/// `pill`: the ink of a fill the dots sit on (None: the cartridge's body).
fn window_dots(d: &Dots, pill: Option<Rgba>) -> Option<AnyElement> {
    let (dots, more) = dot_row(d);
    if dots.is_empty() {
        return None;
    }
    let (plain, lit) = match pill {
        Some(ink) => (Rgba { a: 0.45, ..ink }, ink),
        None => (style::faint(), style::text()),
    };
    let urgent = style::red(); // red: NEEDS-YOU (a window asks for attention)
    let color = move |d: Dot| match d {
        Dot::Window => plain,
        Dot::Lit => lit,
        Dot::Urgent => urgent,
    };
    let w = dots.len() as f32 * STEP - (STEP - DOT) + more.map_or(0.0, |_| STEP + 3.0 * STEP - (STEP - DOT));
    let row = canvas(
            |_, _, _| {},
            move |b: Bounds<gpui::Pixels>, _, window, _| {
                let s = window.scale_factor();
                let snap = |v: gpui::Pixels| px((f32::from(v) * s).round() / s);
                let (x0, y0) = (snap(b.origin.x), snap(b.origin.y));
                let dot = |window: &mut Window, col: f32, row: f32, c: Rgba| {
                    let o = point(x0 + px(col * STEP), y0 + px(row * STEP));
                    window.paint_quad(fill(Bounds::new(o, size(px(DOT), px(DOT))), c).corner_radii(px(DOT / 2.0)));
                };
                for (i, d) in dots.iter().enumerate() {
                    dot(window, i as f32, 1.0, color(*d));
                }
                if let Some(urgent_more) = more {
                    let c = if urgent_more { urgent } else { plain };
                    let x = dots.len() as f32 + 1.0;
                    for (col, row) in [(1.0, 0.0), (0.0, 1.0), (1.0, 1.0), (2.0, 1.0), (1.0, 2.0)] {
                        dot(window, x + col, row, c);
                    }
                }
            },
        )
        .flex_none()
        .w(px(w))
        .h(px(3.0 * STEP));
    Some(div().absolute().left_0().right_0().bottom(px(1.0)).flex().justify_center().child(row).into_any_element())
}

impl Bar {
    /// Wakes the bar whenever Hyprland's window view changes (the dots and the peek follow it).
    fn watch_windows(&mut self, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.ws_tabs.watching, true) {
            return;
        }
        let rx = self.shell.read(cx).ws.active.watch();
        cx.spawn(async move |this, cx| {
            while rx.recv().await.is_ok() {
                let woke = this.update(cx, |bar, cx| {
                    bar.thumbs_woken(cx);
                    cx.notify();
                });
                if woke.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    /// Runs `f` after `delay` unless the hover changed meanwhile.
    fn after_hover(&mut self, delay: Duration, cx: &mut Context<Self>, f: impl FnOnce(&mut Bar, &mut Context<Bar>) + 'static) {
        let gen = self.ws_tabs.hover_gen;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(delay).await;
            let _ = this.update(cx, |bar, cx| {
                if bar.ws_tabs.hover_gen == gen {
                    f(bar, cx);
                }
            });
        })
        .detach();
    }

    /// Opens (or morphs the open peek across to) a workspace's peek; its windows are read again, as
    /// one resized by hand sends no event.
    fn peek(&mut self, ws: i64, cx: &mut Context<Self>) {
        self.ws_tabs.peek_window = None;
        self.rules_load(cx);
        // A picture pass in flight stops before the peek is in it.
        self.ws_tabs.thumbs.hold.store(true, std::sync::atomic::Ordering::Release);
        self.shell.read(cx).ws.active.refresh();
        self.open(Module::Peek(ws), cx);
    }

    /// Reads the automation rules for the cards off the UI thread (again once they are `RULES_FRESH`
    /// old).
    fn rules_load(&mut self, cx: &mut Context<Self>) {
        let t = &mut self.ws_tabs;
        if t.rules_at.is_some_and(|a| a.elapsed() < RULES_FRESH) {
            return;
        }
        t.rules_at = Some(Instant::now());
        let read = cx.background_executor().spawn(async { os_rules::store::load(&crate::home_dir()).rules });
        cx.spawn(async move |this, cx| {
            let rules = read.await;
            let _ = this.update(cx, |bar, cx| {
                bar.ws_tabs.rules = Arc::new(rules);
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn peeking(&self) -> bool {
        matches!(self.open_module(), Some(Module::Peek(_)))
    }

    /// The pointer entered or left a tab.
    fn hover_tab(&mut self, ws: i64, entered: bool, active: bool, cx: &mut Context<Self>) {
        // A press held on a cartridge (a click or a drag to reorder): no card.
        if self.ws_tabs.reorder.press.is_some() {
            return;
        }
        let t = &mut self.ws_tabs;
        if entered {
            t.hover = (!active).then_some(ws);
        } else if t.hover == Some(ws) {
            t.hover = None;
        }
        t.hover_gen += 1;
        if entered {
            // The pointer on the tabs: the workspace on screen is pictured as it is now (a switch may
            // follow), and so is a peeked one shown on another monitor.
            self.thumbs_now(true, cx);
        }
        match self.ws_tabs.hover {
            // From one peek to the next at once.
            Some(ws) if self.peeking() => self.peek(ws, cx),
            // Another dropdown is open: hovering a tab leaves it.
            Some(_) if self.open_module().is_some() => {}
            // A context menu is open (the workspace's right-click menu or any other): no card over it.
            Some(_) if self.shell.read(cx).desk.menu.is_some() => {}
            Some(ws) => self.after_hover(HOVER_DELAY, cx, move |bar, cx| {
                if bar.open_module().is_none() && bar.shell.read(cx).desk.menu.is_none() && bar.ws_tabs.reorder.press.is_none() {
                    bar.peek(ws, cx);
                }
            }),
            None if self.peeking() => self.after_hover(LEAVE_GRACE, cx, |bar, cx| bar.peek_left(cx)),
            None => {}
        }
    }

    /// The pointer entered or left the open dropdown (only a peek cares).
    pub(crate) fn hover_panel(&mut self, over: bool, cx: &mut Context<Self>) {
        if !self.peeking() {
            return;
        }
        self.ws_tabs.over_peek = over;
        self.ws_tabs.hover_gen += 1;
        if !over {
            self.after_hover(LEAVE_GRACE, cx, |bar, cx| bar.peek_left(cx));
        }
    }

    /// Tucks the peek away once the pointer is on neither a tab nor the peek.
    fn peek_left(&mut self, cx: &mut Context<Self>) {
        if self.peeking() && self.ws_tabs.hover.is_none() && !self.ws_tabs.over_peek {
            self.close(cx);
        }
    }

    /// The bay of cartridges and the `+` slot, or None without intent workspaces.
    pub(crate) fn render_ws_tabs(&mut self, tabs: &[WsTab], window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if tabs.is_empty() {
            return None;
        }
        self.watch_windows(cx);
        self.ws_tabs.thumbs.dpr = window.scale_factor();
        self.ws_tabs.thumbs.hold.store(self.dropdown_shown(), std::sync::atomic::Ordering::Release);
        let view = self.shell.read(cx).ws.active.view();
        let peeked = match self.open_module() {
            Some(Module::Peek(ws)) => Some(ws),
            _ => None,
        };
        // The bar's order as the shell has it this moment: a reorder just dropped shows at once.
        let order = self.shell.read(cx).ws.tab_order();
        let mut tabs: Vec<&WsTab> = tabs.iter().collect();
        tabs.sort_by_key(|t| order.iter().position(|n| *n == t.name).unwrap_or(usize::MAX));
        self.ws_tabs.shown = tabs.iter().map(|t| (t.name.clone(), t.index)).collect();
        let (offsets, easing) = self.ws_tabs.reorder.offsets();
        if easing {
            window.request_animation_frame();
        }
        // The active cartridge changing hands animates its plate, glyph and label (`TabSwitch`).
        let seats: Vec<i64> = tabs.iter().map(|t| t.index).collect();
        self.ws_tabs.switch.track(tabs.iter().find(|t| t.active).map(|t| t.index), &seats);
        if self.ws_tabs.switch.step() {
            window.request_animation_frame();
        }
        let dragged = self.ws_tabs.reorder.press.as_ref().filter(|p| p.dragging()).map(|p| p.name().to_string());
        let p = &self.ws_tabs;
        let (switching, sweep_dir) = (p.switch.from.is_some(), p.switch.dir);
        // A window (bar/wsdrop.rs) or a tile (tilews.rs) dragged over a cartridge lands there when let go.
        let (drop, hover) = (p.drag.target.or(self.shell.read(cx).desk.ws_drop), p.hover);
        let measured = p.tabs.clone();
        let modules = self.rects.clone();
        let compact = tabs.len() > ROOMY;
        let items: Vec<AnyElement> = tabs
            .iter()
            .map(|t| {
                let (index, active, rects, modules) = (t.index, t.active, measured.clone(), modules.clone());
                let name = t.name.clone();
                let held = dragged.as_deref() == Some(t.name.as_str());
                let lit = active || held || hover == Some(index) || peeked == Some(index) || drop == Some(index);
                // How much this one is the active one (between 0 and 1 while it changes hands).
                let share = p.switch.share(index, active);
                let changing = switching && share > 0.0 && share < 1.0;
                let ink = if lit { style::text() } else { style::muted() };
                // The logo carries the hue on the active one (the action colour without a hue).
                let hue = t.hue.map_or(style::accent(), |p| p.fill());
                // A temporary workspace stays neutral: its number in the label's ink.
                let logo_ink = if t.temporary { ink } else if changing { style::blend(ink, hue, share) } else if active { hue } else { ink };
                // A compact bar shows only the active one's label: it opens out of the cartridge
                // taking it and closes in the one leaving, so the widths glide.
                let label = cart::sticker(&t.label, compact && !active && !changing);
                let label_share = if compact && changing { Some(share) } else { None };
                let shift = offsets.get(&t.name).copied().unwrap_or(0.0);
                let logo = if changing && active { swept_mark(t, logo_ink, share, sweep_dir) } else { mark(t, logo_ink) };
                let plate = changing.then(|| div().absolute().top_0().left_0().size_full().rounded(px(crate::topbar::MODULE_R)).bg(style::key()).opacity(share));
                let tab = key_frame(("ws-tab", t.index as usize).into(), active && !changing)
                    .children(plate)
                    .when(active, |d| d.cursor_default())
                    // Reordering (bar/wsorder.rs): drawn aside from its seat; the dragged one has the
                    // hover fill (the active one keeps its pressed fill).
                    .when(shift != 0.0, |d| d.left(px(shift)))
                    .when(held && !active, |d| d.bg(style::key_hover()))
                    // A window dragged over it lands here when let go (bar/wsdrop.rs).
                    .when(drop == Some(index), |d| d.bg(style::key_hover()))
                    .when(t.busy, |d| d.tooltip(tip(tooltip(t))))
                    .when(!t.busy && label.is_none(), |d| d.tooltip(tip(t.label.clone())))
                    // A temporary workspace (no definition): a hollow, dashed plate; it goes with its last window.
                    .when(t.temporary, |d| d.border_1().border_dashed().border_color(style::edge()))
                    .when(t.temporary && label.is_some(), |d| d.tooltip(tip(i18n::t("ws_temp_tip").to_string())))
                    .child(logo)
                    .children(label.map(|l| match label_share {
                        Some(s) => opening_label(l, ink, s, sweep_dir),
                        None => key_text(l, ink).into_any_element(),
                    }))
                    .children(window_dots(&view.dots(t.index), None))
                    .when(t.busy, |d| d.child(busy_dot(style::text())))
                    .child(
                        canvas(
                            move |b, window, _| {
                                // The card grows out of the cartridge it belongs to.
                                modules.borrow_mut().insert(Module::Peek(index), b);
                                modules.borrow_mut().insert(Module::History(index), b);
                                modules.borrow_mut().insert(Module::WsMenu(index), b);
                                // Its seat: where the row lays it out, without a reorder's offset.
                                let r = (f32::from(b.origin.x) - shift, f32::from(b.size.width));
                                if rects.borrow_mut().insert(index, r) != Some(r) {
                                    window.request_animation_frame();
                                }
                            },
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full(),
                    )
                    .on_hover(cx.listener(move |bar, entered: &bool, _, cx| bar.hover_tab(index, *entered, active, cx)))
                    // A press: a click when let go where it began (switch, or the overview on the
                    // active one), a drag to reorder once it moves (bar/wsorder.rs).
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener({
                            let name = name.clone();
                            move |bar, e: &gpui::MouseDownEvent, window, cx| {
                                cx.stop_propagation();
                                bar.order_press(&name, index, active, f32::from(e.position.x), window, cx);
                            }
                        }),
                    )
                    // A quick click can end before the window-level listeners are in place.
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|bar, e: &gpui::MouseUpEvent, _, cx| bar.order_release(f32::from(e.position.x), f32::from(e.position.y), cx)),
                    )
                    // Right click: the workspace's settings menu, under the cartridge (wsmenu.rs).
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |bar, e: &gpui::MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            if bar.peeking() {
                                bar.close(cx);
                            }
                            let x = f32::from(e.position.x);
                            bar.shell.update(cx, |shell, cx| {
                                shell.ws_tab_menu(&name, x);
                                cx.notify();
                            });
                        }),
                    );
                // The dragged one is drawn over its neighbours.
                if held {
                    deferred(tab).with_priority(1).into_any_element()
                } else {
                    tab.into_any_element()
                }
            })
            .collect();
        let slot = self.shelf_slot(cx);
        let listeners = self.order_listeners(cx);
        // One row of bar keys, spaced as the right-side modules.
        Some(div().flex_none().h(px(KEY_H)).flex().items_center().gap(px(KEY_GAP)).children(items).child(slot).children(listeners).into_any_element())
    }

    /// Edit on a card: the right-click menu, under the workspace's cartridge.
    fn card_edit(&mut self, ws: i64, name: &str, cx: &mut Context<Self>) {
        self.close(cx);
        let x = self.ws_tabs.tabs.borrow().get(&ws).map_or(0.0, |(x, w)| x + w / 2.0);
        self.shell.update(cx, |shell, cx| {
            shell.ws_tab_menu(name, x);
            cx.notify();
        });
    }

    /// The card's rows: the sticker, counts and icon keys; the intent; the picture beside the rules,
    /// apps and pinned tiles; the window under the pointer (or how to use the picture). None when the
    /// workspace is gone.
    pub(super) fn peek_panel(&mut self, ws: i64, shell: &Snap, cx: &mut Context<Self>) -> Option<PanelRows> {
        let tab = shell.workspaces.iter().find(|t| t.index == ws)?;
        let rules = self.ws_tabs.rules.clone();
        let (view, tiles, card, setup) = {
            let s = self.shell.read(cx);
            let tiles: Vec<MiniTile> = s
                .shown_on(&s.canvas.order, Some(ws))
                .iter()
                .filter_map(|id| s.canvas.views.get(id))
                .map(|v| MiniTile { title: v.title.clone(), size: v.size, plate: v.plate })
                .collect();
            let view = s.ws.active.view();
            let def = s.ws.by_name(&tab.name)?.clone();
            let wr = cart::ws_rules(&rules, &def.name, cart::rules_lang(), &|n| s.ws.by_name(n).map(|d| d.label().to_string()));
            let used: Vec<i64> = s.ws.defs.iter().map(|d| d.index).chain(s.ws.saved.iter().map(|d| d.index)).collect();
            let busy: Vec<i64> = view.windows.iter().map(|w| w.ws).collect();
            let card = cart::card(&def, &tab.label, &wr, tab.active, cart::free_slot(&used, &busy));
            // What it is set up to hold, for a workspace never opened (no picture of it yet).
            let composed = (def.policy == "agent" && def.compose_hint > 0).then_some(def.compose_hint);
            (view, tiles, card, Setup { apps: def.apps.clone(), composed })
        };
        let windows = view.on(ws);
        let mut r = PanelRows::new();
        let keys: Vec<AnyElement> = card
            .keys
            .iter()
            .map(|k| {
                let name = tab.name.clone();
                let (id, i, tipk) = match k {
                    CardKey::Switch => ("card-switch", Icon::ArrowRight, "card_switch"),
                    CardKey::Edit => ("card-edit", Icon::Rename, "card_edit"),
                    CardKey::Duplicate => ("card-dup", Icon::Copy, "card_duplicate"),
                };
                let k = *k;
                icon_key(id, i, tipk, true)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |bar, _, _, cx| {
                            cx.stop_propagation();
                            match k {
                                CardKey::Switch => {
                                    hyprws::focus(ws);
                                    bar.close(cx);
                                }
                                CardKey::Edit => bar.card_edit(ws, &name, cx),
                                CardKey::Duplicate => bar.duplicate_ws(&name, cx),
                            }
                        }),
                    )
                    .into_any_element()
            })
            .collect();
        let title = div()
            .flex()
            .items_center()
            .gap(px(10.0))
            .child(hue_mark(tab))
            .child(value(card.title.clone(), style::text()))
            .child(counts_el(&card_counts(windows.len(), tiles.len(), card.pinned), style::muted()));
        // The keys keep clear of the notch.
        r.add(HEAD, line(title, div().flex().items_center().gap(px(6.0)).children(keys)));
        // The brief, only when written: no explanation in its place.
        if let Some(b) = &card.brief {
            r.add(BRIEF_H, div().size_full().px(px(10.0)).pt(px(4.0)).overflow_hidden().font_family(style::sans()).text_size(px(13.0)).line_height(px(18.0)).text_color(style::text()).child(short(b, 150)));
        }
        let facts = div().flex_none().w(px(FACTS_W)).h_full().overflow_hidden().flex().flex_col().gap(px(8.0)).children(card.facts.iter().map(|(k, v)| {
            div()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .child(label(i18n::t(k), style::faint()))
                .children(v.lines().map(|l| div().overflow_hidden().whitespace_nowrap().text_ellipsis().font_family(style::sans()).text_size(px(12.0)).text_color(style::text()).child(l.to_string())))
        }));
        let Some(plan) = Plan::new(&view, ws) else {
            // Never opened, so there is no picture: a row for each thing it is set up to hold, at the
            // height they take; holding nothing, one line that says how to fill it.
            let rows = setup_rows(&setup, &tiles, &card.facts);
            let held = !rows.is_empty() || card.brief.is_some();
            for (k, v) in rows {
                let right = match v {
                    SetupValue::Apps => app_marks(&setup.apps).into_any_element(),
                    SetupValue::Text(t) => value(t, style::text()).into_any_element(),
                };
                r.add(ROW, line(label(i18n::t(k), style::muted()), right));
            }
            if !held {
                r.add(ROW, line(value(i18n::t("ws_peek_empty"), style::muted()), div()));
            }
            return Some(r);
        };
        let hovered = self.ws_tabs.peek_window.clone();
        let footer = match windows.iter().find(|w| Some(&w.address) == hovered.as_ref()) {
            Some(w) => line(value(short(&w.title, 40), style::text()), label(short(&w.class, 16).sentence(), style::muted())),
            None => line(div(), div()),
        };
        let lit = windows.iter().min_by_key(|w| w.focus).map(|w| w.address.clone());
        // Painted bottom to top: tiled windows under floating ones, the one focused last on top.
        let mut stack = windows.clone();
        stack.sort_by_key(|w| (w.floating, std::cmp::Reverse(w.focus)));
        let wins: Vec<AnyElement> = stack
            .into_iter()
            .map(|w| {
                let thumb = self.thumb(&w.address);
                self.peek_window(&plan, w, lit.as_deref() == Some(w.address.as_str()), view.is_urgent(w), thumb, tab.hue, cx)
            })
            .collect();
        let sizes: Vec<(u32, u32)> = tiles.iter().map(|t| t.size).collect();
        let minis = plan.tiles(&sizes).into_iter().zip(&tiles).map(|(rect, t)| mini_tile(rect, t));
        // The desktop under it all, tinted with the workspace's plate.
        let desk = match tab.hue {
            Some(p) => style::blend(style::bg(), p.fill(), 0.16),
            None => style::bg(),
        };
        let board = div()
            .relative()
            .flex_none()
            .w(px(PLAN_W))
            .h(px(plan.h))
            .overflow_hidden()
            .bg(desk)
            .border_1()
            .border_color(style::edge())
            .children(minis)
            .children(wins);
        r.add(plan.h + 8.0, div().size_full().px(px(10.0)).pt(px(4.0)).flex().gap(px(BODY_GAP)).child(board).child(facts));
        r.add(ROW, footer);
        Some(r)
    }

    /// One window of the peek at its place: its picture with its app's glyph on a key in the corner, or
    /// without one a card in the workspace's tint with the glyph (or initial) and its title. The window
    /// focused there last has a lit edge, the one under the pointer an ink edge. A click goes to it.
    #[allow(clippy::too_many_arguments)]
    fn peek_window(&self, plan: &Plan, w: &Win, lit: bool, urgent: bool, thumb: Option<Arc<RenderImage>>, hue: Option<Plate>, cx: &mut Context<Self>) -> AnyElement {
        let (x, y, ww, hh) = plan.place(w.rect);
        let app = crate::apps::APPS.iter().find(|a| !a.class.is_empty() && w.class.to_lowercase().contains(a.class));
        let hovered = self.ws_tabs.peek_window.as_deref() == Some(w.address.as_str());
        let mark = |ink: Rgba| -> Option<AnyElement> {
            match app {
                Some(a) if ww >= GLYPH + 6.0 && hh >= GLYPH + 6.0 => Some(glyph(a.rows(), a.rows(), ink, dim()).into_any_element()),
                _ if ww >= 10.0 && hh >= 12.0 => Some(
                    div()
                        .font_family(style::mono())
                        .text_size(px(10.0))
                        .text_color(ink)
                        .child(w.class.chars().next().map(|c| c.to_string().sentence()).unwrap_or_default())
                        .into_any_element(),
                ),
                _ => None,
            }
        };
        let inner = match thumb {
            // The picture, the app's key in its corner.
            Some(image) => div()
                .size_full()
                .relative()
                .child(img(image).size_full().object_fit(ObjectFit::Cover))
                .when(ww >= 40.0 && hh >= 30.0, |d| {
                    d.children(mark(style::text()).map(|m| div().absolute().left(px(3.0)).bottom(px(3.0)).p(px(2.0)).rounded(px(3.0)).bg(style::tile()).child(m)))
                })
                .into_any_element(),
            // A card: the glyph and, when there is room, the title.
            None => {
                let ink = if hovered || lit { style::text() } else { style::muted() };
                let title = if w.title.trim().is_empty() { w.class.clone() } else { w.title.clone() };
                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(3.0))
                    .px(px(4.0))
                    .children(mark(ink))
                    .when(ww >= 48.0 && hh >= 34.0, |d| {
                        d.child(
                            div()
                                .max_w_full()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .font_family(style::mono())
                                .text_size(px(8.0))
                                .text_color(ink)
                                .child(title.sentence()),
                        )
                    })
                    .into_any_element()
            }
        };
        let card = match hue {
            Some(p) => style::blend(style::tile(), p.fill(), 0.22),
            None => style::tile(),
        };
        let edge = if urgent {
            style::red() // red: NEEDS-YOU (the window asks for attention)
        } else if hovered {
            style::text()
        } else if lit {
            style::edge_lit()
        } else {
            style::edge()
        };
        let (addr, win) = (w.address.clone(), w.clone());
        div()
            .id(gpui::ElementId::Name(format!("peek-{}", w.address).into()))
            .absolute()
            .left(px(x))
            .top(px(y))
            .w(px(ww))
            .h(px(hh))
            .rounded(px(3.0))
            .border_1()
            .border_color(edge)
            .bg(card)
            .cursor_pointer()
            .overflow_hidden()
            .child(inner)
            .on_hover(cx.listener(move |bar, over: &bool, _, cx| {
                let t = &mut bar.ws_tabs;
                if *over {
                    t.peek_window = Some(addr.clone());
                } else if t.peek_window.as_deref() == Some(addr.as_str()) {
                    t.peek_window = None;
                }
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |bar, _, _, cx| {
                    cx.stop_propagation();
                    // The card gives its input region back first (navigate.rs SETTLE): the window
                    // under the still pointer must not take the focus after the switch.
                    bar.close(cx);
                    hyprws::focus_window(&win);
                }),
            )
            .into_any_element()
    }
}

/// A tile as the peek draws it.
struct MiniTile {
    title: String,
    /// Grid units.
    size: (u32, u32),
    plate: Option<Plate>,
}

/// A tile in miniature: a card on its plate (the tile colour without one) with its title when it fits.
fn mini_tile((x, y, w, h): (f32, f32, f32, f32), t: &MiniTile) -> AnyElement {
    let (bg, ink) = match t.plate {
        Some(p) => (p.fill(), p.ink2()),
        None => (style::tile(), style::muted()),
    };
    div()
        .absolute()
        .left(px(x))
        .top(px(y))
        .w(px(w))
        .h(px(h))
        .rounded(px(2.0))
        .bg(bg)
        .overflow_hidden()
        .when(w >= 22.0 && h >= 12.0 && !t.title.trim().is_empty(), |d| {
            d.child(
                div()
                    .pt(px(2.0))
                    .px(px(3.0))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .font_family(style::mono())
                    .text_size(px(7.0))
                    .line_height(px(8.0))
                    .text_color(ink)
                    .child(t.title.sentence()),
            )
        })
        .into_any_element()
}

/// What a workspace's definition says it holds: its apps, and whether the agent sets up its tiles.
struct Setup {
    apps: Vec<String>,
    composed: Option<i64>,
}

/// The right side of a never-opened workspace's row.
#[derive(Debug, PartialEq)]
enum SetupValue {
    /// The apps' glyphs and names.
    Apps,
    Text(String),
}

/// A never-opened workspace's rows: its apps, its tiles (or the agent's, made on entry) and its real
/// rules ("Rules: none" says nothing here).
fn setup_rows(s: &Setup, tiles: &[MiniTile], facts: &[(&'static str, String)]) -> Vec<(&'static str, SetupValue)> {
    let mut rows = Vec::new();
    if !s.apps.is_empty() {
        rows.push(("card_apps", SetupValue::Apps));
    }
    if !tiles.is_empty() {
        let names: Vec<String> = tiles.iter().map(|t| t.title.sentence()).collect();
        rows.push(("wst_tiles", SetupValue::Text(short(&names.join(", "), 48))));
    } else if let Some(n) = s.composed {
        rows.push(("wst_tiles", SetupValue::Text(i18n::t("ws_peek_composed").replace("{}", &n.to_string()))));
    }
    for (k, v) in facts.iter().filter(|(k, _)| !matches!(*k, "card_rules" | "card_apps")) {
        rows.push((*k, SetupValue::Text(short(&v.lines().collect::<Vec<_>>().join(", "), 48))));
    }
    rows
}

/// A workspace's apps as the dock draws them: each one's dot glyph and name (at most four).
fn app_marks(apps: &[String]) -> gpui::Div {
    div().flex().items_center().gap(px(12.0)).children(apps.iter().take(4).map(|name| {
        let app = crate::apps::APPS.iter().find(|a| a.id == name.as_str() || a.cmd == name.as_str() || (!a.class.is_empty() && a.class == name.as_str()));
        let rows = app.map(|a| a.rows()).or_else(|| crate::apps::glyph_rows(name));
        let text = app.map_or_else(|| name.sentence(), |a| i18n::t(a.label_key).to_string());
        div().flex().items_center().gap(px(6.0)).children(rows.map(|r| glyph(r, r, style::text(), dim()))).child(value(text, style::text()))
    }))
}

/// The peek's picture: a workspace's monitor scaled to `PLAN_W` wide.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Plan {
    /// The monitor in layout coordinates, the scale and the picture's height.
    mon: (f32, f32, f32, f32),
    k: f32,
    h: f32,
}

impl Plan {
    fn new(view: &View, ws: i64) -> Option<Self> {
        let m = view.monitor_of(ws)?;
        let (_, _, w, h) = m.rect;
        if w < 1.0 || h < 1.0 {
            return None;
        }
        let k = PLAN_W / w;
        Some(Self { mon: m.rect, k, h: (h * k).round() })
    }

    /// A window's rect in the picture, inset 1 px so neighbours keep a gap, clamped inside it.
    fn place(&self, (x, y, w, h): (f32, f32, f32, f32)) -> (f32, f32, f32, f32) {
        let (mx, my, _, _) = self.mon;
        let x0 = ((x - mx) * self.k).round().clamp(0.0, PLAN_W - 4.0);
        let y0 = ((y - my) * self.k).round().clamp(0.0, self.h - 4.0);
        let x1 = ((x - mx + w) * self.k).round().clamp(x0 + 4.0, PLAN_W);
        let y1 = ((y - my + h) * self.k).round().clamp(y0 + 4.0, self.h);
        (x0 + 1.0, y0 + 1.0, x1 - x0 - 2.0, y1 - y0 - 2.0)
    }

    /// Tiles of these sizes (grid units) where the desktop flows them on this monitor (overview.rs
    /// `tile_blocks`), scaled into the picture; as many as fit one screen, at most `MAX_TILES`.
    fn tiles(&self, sizes: &[(u32, u32)]) -> Vec<(f32, f32, f32, f32)> {
        let (_, _, mw, mh) = self.mon;
        crate::overview::tile_blocks(&sizes[..sizes.len().min(MAX_TILES)], (mw, mh))
            .into_iter()
            .map(|(x, y, w, h)| ((x * self.k).round(), (y * self.k).round(), (w * self.k).round().max(2.0), (h * self.k).round().max(2.0)))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FULL: os_ui::motion::Mode = os_ui::motion::Mode { lean: false, reduce: false };

    #[test]
    fn the_active_cartridge_changes_hands_with_a_glide() {
        let order = [1, 2, 3];
        let mut s = TabSwitch::new();
        s.track(Some(2), &order);
        assert_eq!((s.from, s.share(2, true)), (None, 1.0), "the first active one just is");
        // To the right: from 2 to 3.
        s.track(Some(3), &order);
        assert_eq!((s.from, s.to, s.dir), (Some(2), Some(3), 1.0));
        assert_eq!((s.share(3, true), s.share(2, false)), (0.0, 1.0));
        assert!(s.step_with(1.0 / 60.0, FULL));
        let (a, b) = (s.share(3, true), s.share(2, false));
        assert!(a > 0.0 && a < 1.0 && (a + b - 1.0).abs() < 1e-6, "the plate passes across: {a} {b}");
        let (mut frames, mut landed) = (1, None);
        while s.step_with(1.0 / 60.0, FULL) {
            frames += 1;
            if landed.is_none() && s.progress() >= 0.95 {
                landed = Some(frames);
            }
            assert!(frames < 90, "it comes to rest");
        }
        // There in about 180 ms (MORPH's t95), at rest a little later.
        let landed = landed.unwrap_or(frames);
        assert!((8..=16).contains(&landed), "{landed} frames to 95%");
        assert_eq!((s.from, s.share(3, true), s.share(2, false)), (None, 1.0, 0.0));
        // To the left.
        s.track(Some(1), &order);
        assert_eq!(s.dir, -1.0);
    }

    #[test]
    fn the_switch_lands_at_once_with_reduce_motion_and_steps_on_lean() {
        let order = [1, 2];
        let mut s = TabSwitch::new();
        s.track(Some(1), &order);
        s.track(Some(2), &order);
        assert!(!s.step_with(1.0 / 60.0, os_ui::motion::Mode { lean: false, reduce: true }));
        assert_eq!((s.from, s.share(2, true)), (None, 1.0));
        // Lean, slow frames: at least three drawn steps between.
        s.track(Some(1), &order);
        let mut between = 0;
        while s.step_with(0.25, os_ui::motion::Mode { lean: true, reduce: false }) {
            between += 1;
        }
        assert!(between >= 3, "{between}");
    }
    use crate::hyprws::Monitor;

    #[test]
    fn dots_cap_at_five_and_keep_the_lit_and_urgent_ones() {
        let d = |n: usize, lit: Option<usize>, urgent: &[usize]| Dots { n, lit, urgent: (0..n).map(|i| urgent.contains(&i)).collect() };
        assert_eq!(dot_row(&d(0, None, &[])), (vec![], None));
        assert_eq!(dot_row(&d(3, Some(1), &[])), (vec![Dot::Window, Dot::Lit, Dot::Window], None));
        assert_eq!(dot_row(&d(2, Some(0), &[0])), (vec![Dot::Urgent, Dot::Window], None), "attention wins over focus");
        let (dots, more) = dot_row(&d(7, Some(6), &[]));
        assert_eq!(dots.len(), 5);
        assert_eq!(dots[4], Dot::Lit, "a lit window past the dots lights the last one");
        assert_eq!(more, Some(false));
        assert_eq!(dot_row(&d(7, None, &[6])).1, Some(true), "the plus turns red for an urgent window past the dots");
    }

    #[test]
    fn marks() {
        assert_eq!(mark_of("briefcase", "x", 4), Some(BRIEFCASE));
        assert_eq!(mark_of("", "fun", 3), Some(GAMEPAD));
        assert_eq!(mark_of("", "notes", 4), Some(DIGITS[3]));
        assert_eq!(mark_of("", "notes", 12), None);
        assert_eq!(mark_of("dot", "work", 1), Some(DISC), "Home's dot in the dot-matrix places");
        assert_eq!(mark_of("code", "dev", 5), crate::bar::dotlogo::hand("code"), "a line icon's glyph");
    }

    #[test]
    fn logo_resolution_order() {
        let bytes: Arc<[u8]> = Arc::from(b"<svg/>".to_vec());
        let some = || Some(bytes.clone());
        // 1. Its own SVG, only when the definition asks for it and the file is there.
        assert_eq!(resolve("custom", "x", 4, some), Logo::Custom(bytes.clone()), "nothing painted: the SVG itself");
        let drawn: Arc<[u8]> = Arc::from(br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 7 7"><rect width="7" height="7"/></svg>"#.to_vec());
        assert_eq!(resolve("custom", "x", 4, || Some(drawn.clone())), Logo::Glyph([0b1111111; 7]), "an own SVG in the dot grid");
        assert_eq!(resolve("dot", "x", 4, some), Logo::Dot, "a file alone does not win over the icon");
        assert_eq!(resolve("custom", "x", 4, || None), Logo::Glyph(DIGITS[3]), "custom without a file: its number");
        assert_eq!(resolve("custom", "work", 1, || None), Logo::Dot, "custom without a file: Home's dot");
        // 2. The dot; 3. the bar's dot glyphs (old names too); 4. line icons.
        assert_eq!(resolve("dot", "fun", 3, || None), Logo::Dot);
        assert_eq!(resolve("target", "x", 4, || None), Logo::Glyph(TARGET));
        assert_eq!(resolve("house", "x", 4, || None), Logo::Glyph(HOUSE));
        assert_eq!(resolve("code", "x", 4, || None), Logo::Glyph(crate::bar::dotlogo::hand("code").unwrap()), "hand-drawn");
        assert_eq!(resolve("film", "x", 4, || None), Logo::Glyph(crate::bar::dotlogo::cached(Icon::Film.source().as_bytes()).unwrap()), "rasterised");
        // 5. A built-in by name (no icon, or one this build does not know); 6. its number.
        assert_eq!(resolve("", "work", 1, || None), Logo::Dot, "workspace 1 is Home");
        assert_eq!(resolve("no-such-icon", "focus", 2, || None), Logo::Glyph(TARGET));
        assert_eq!(resolve("", "notes", 7, || None), Logo::Glyph(DIGITS[6]));
        assert_eq!(resolve("", "notes", 12, || None), Logo::Number(12));
        // The custom file is read only for a custom icon.
        let read = std::cell::Cell::new(false);
        resolve("code", "x", 4, || {
            read.set(true);
            None
        });
        assert!(!read.get());
    }

    #[test]
    fn every_curated_logo_draws() {
        for name in os_wsfiles::logo::LOGOS {
            let l = resolve(name, "x", 4, || None);
            assert!(matches!(l, Logo::Dot | Logo::Glyph(_) | Logo::Line(_)), "{name}: {l:?}");
            assert!(*name == "dot" || line_icon(name).is_some(), "{name} is in the OS icon set");
        }
    }

    #[test]
    fn counts_are_chips_not_words() {
        assert_eq!(card_counts(2, 3, 1), vec![(Icon::AppWindow, 2), (Icon::Grid, 3), (Icon::Pin, 1)]);
        assert_eq!(card_counts(0, 0, 0), vec![]);
        // Chips, not words: the window and the grid icon, each with its bare number.
        assert_eq!(counts(3, 2), vec![(Icon::AppWindow, 3), (Icon::Grid, 2)]);
        assert_eq!(counts(1, 0), vec![(Icon::AppWindow, 1)]);
        assert_eq!(counts(0, 1), vec![(Icon::Grid, 1)]);
        assert!(counts(0, 0).is_empty(), "EMPTY, one word");
    }

    #[test]
    fn plan_keeps_proportions() {
        let view = View {
            monitors: vec![Monitor { id: 0, rect: (0.0, 0.0, 1920.0, 1080.0), reserved: [0.0, 56.0, 0.0, 112.0], focused: true, active_ws: 1 }],
            ..View::default()
        };
        let plan = Plan::new(&view, 2).expect("plan");
        assert_eq!(plan.h, (1080.0 * PLAN_W / 1920.0).round());
        // The right half of the screen below the bar.
        let (x, y, w, h) = plan.place((960.0, 56.0, 960.0, 1024.0));
        assert!((x - PLAN_W / 2.0 - 1.0).abs() <= 1.0 && (w - PLAN_W / 2.0 + 2.0).abs() <= 1.0, "{x} {w}");
        assert!(y > 0.0 && y + h <= plan.h);
        // A window off the monitor is clamped inside the blueprint.
        let (x, _, w, _) = plan.place((5000.0, 0.0, 800.0, 600.0));
        assert!(x + w <= PLAN_W);
        // Tiles land where the desktop flows them, scaled with the screen.
        let tiles = plan.tiles(&[(2, 1), (1, 1), (4, 2)]);
        assert_eq!(tiles.len(), 3);
        assert!(tiles.iter().all(|&(x, y, w, h)| x >= 0.0 && y >= 0.0 && x + w <= PLAN_W && y + h <= plan.h), "{tiles:?}");
        let full = crate::overview::tile_blocks(&[(2, 1)], (1920.0, 1080.0))[0];
        assert!((tiles[0].0 - full.0 * plan.k).abs() <= 0.5 && (tiles[0].2 - full.2 * plan.k).abs() <= 0.5, "{:?} {full:?}", tiles[0]);
        assert!(tiles[1].0 > tiles[0].0, "the second tile follows the first on its row");
        assert!(plan.tiles(&[(1, 1); 40]).len() <= MAX_TILES);
    }

    #[test]
    fn a_workspace_never_opened_shows_what_it_is_set_up_to_hold() {
        let tiles = [MiniTile { title: "clock".into(), size: (2, 1), plate: None }];
        let facts = [("card_rules", "None".to_string()), ("card_apps", "firefox".to_string())];
        let rows = setup_rows(&Setup { apps: vec!["firefox".into()], composed: None }, &tiles, &facts);
        assert_eq!(rows, vec![("card_apps", SetupValue::Apps), ("wst_tiles", SetupValue::Text("Clock".into()))]);
        assert!(setup_rows(&Setup { apps: Vec::new(), composed: None }, &[], &facts[..1]).is_empty(), "no rules is no row");
        let agent = setup_rows(&Setup { apps: Vec::new(), composed: Some(3) }, &[], &[("card_dnd", "On when you switch here".to_string())]);
        assert!(matches!(&agent[0], ("wst_tiles", SetupValue::Text(t)) if t.contains('3')), "{agent:?}");
        assert_eq!(agent[1].0, "card_dnd");
    }
}
