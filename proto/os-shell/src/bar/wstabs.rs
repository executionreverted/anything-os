//! The intent workspaces as cartridges in a bay on the left of the top bar (bar/cartridge.rs draws them):
//! 1 px lines, a notched corner, a spine in the workspace's plate hue, a sticker `01 HOME` with its logo
//! (only the number on an inactive one when the bay is crowded), three grip ridges. The active one sits
//! seated, `SEAT` px lower (a short TUCK spring; placed at once with reduced motion), its sticker filled
//! with its plate (the action colour without one). A small dot marks a workspace the composer is
//! preparing (its tooltip says so). A click switches to it (Hyprland, which also sends the event the
//! cartridges follow); a click on the active one opens the overview; a right click opens the workspace's
//! settings menu under it (wsmenu.rs). The `+` slot after them opens the shelf of saved and suggested
//! cartridges (bar/cartridge.rs).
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
use super::cartridge::{self as cart, CardKey, Look, BAY_H, BAY_PAD, CART_H, NOTCH, RIDGES_W, ROOMY, SEAT, SPINE};
use super::panels::{Rows as PanelRows, HEAD, ROW};
use super::ui::{dim, glyph, label, line, value, Rows, BRIEFCASE, DIGITS, GAMEPAD, GLYPH, SPARKLE, TARGET};
use crate::hyprws::{self, Dots, View, Win};
use crate::i18n::Upper;
use crate::topbar::{short, Bar, Module, Snap, PAD};
use crate::wsui::WsTab;
use crate::{i18n, style};
use gpui::{canvas, div, fill, img, point, prelude::*, px, size, svg, AnyElement, Bounds, Context, MouseButton, ObjectFit, RenderImage, Rgba, StyledImage, Window};
use os_ui::icons::{icon, tip, Icon};
use os_ui::look::look;
use os_ui::style::Plate;
use os_ui::motion::{Animated, Clock, Preset, Spring};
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
const HOVER_DELAY: Duration = Duration::from_millis(250);
const LEAVE_GRACE: Duration = Duration::from_millis(160);
/// The card's width, its picture's, and its rules column's (inside the panel padding, the row inset and
/// the gap between them).
pub(crate) const PEEK_W: f32 = 520.0;
pub(crate) const PLAN_W: f32 = 300.0;
const FACTS_W: f32 = PEEK_W - 2.0 * PAD - 20.0 - PLAN_W - 14.0;
/// The intent's row, and the picture's height when there is none.
const BRIEF_H: f32 = 44.0;
const NO_PLAN_H: f32 = 140.0;
/// Rules read for a card are read again after this long.
const RULES_FRESH: Duration = Duration::from_secs(20);
/// Tiles drawn at most.
const MAX_TILES: usize = 16;

/// The cartridges' state: each one's seat, where each was laid out (window x and width), and the hover
/// that opens a card.
pub(crate) struct Tabs {
    clock: Clock,
    /// Each cartridge's seat: 0 out, `SEAT` seated (the active one).
    seats: HashMap<i64, Spring>,
    tabs: Rc<RefCell<HashMap<i64, (f32, f32)>>>,
    /// A window dragged over the tabs (bar/wsdrop.rs).
    pub(crate) drag: super::wsdrop::Drag,
    /// The bar follows Hyprland's window view (started at the first frame).
    watching: bool,
    /// The inactive tab under the pointer, and whether the pointer is over the open peek.
    hover: Option<i64>,
    over_peek: bool,
    /// Bumped on every hover change: a pending open or close acts only if nothing changed since.
    hover_gen: u64,
    /// The peek's window under the pointer (its address).
    peek_window: Option<String>,
    /// The windows' pictures (bar/wsthumbs.rs).
    pub(crate) thumbs: super::wsthumbs::Thumbs,
    /// The automation rules for the cards, and when they were read.
    rules: Arc<Vec<os_rules::Rule>>,
    rules_at: Option<Instant>,
    /// The agent's pending proposals for the shelf (bar/cartridge.rs).
    pub(crate) proposals: Vec<os_wsfiles::Proposed>,
}

impl Tabs {
    /// Each tab's laid-out left edge and width (window coordinates).
    pub(crate) fn tab_rects(&self) -> HashMap<i64, (f32, f32)> {
        self.tabs.borrow().clone()
    }

    pub fn new() -> Self {
        Self {
            clock: Clock::new(),
            seats: HashMap::new(),
            tabs: Rc::default(),
            drag: Default::default(),
            watching: false,
            hover: None,
            over_peek: false,
            hover_gen: 0,
            peek_window: None,
            thumbs: super::wsthumbs::Thumbs::new(),
            rules: Arc::default(),
            rules_at: None,
            proposals: Vec::new(),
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

/// The logo of a workspace (`custom`: its own SVG, read only when the definition asks for it). The order
/// is the module's: own SVG, dot, dot glyph, line icon, a built-in's glyph by name, its number.
pub(crate) fn resolve(icon: &str, name: &str, index: i64, custom: impl FnOnce() -> Option<Arc<[u8]>>) -> Logo {
    if icon == os_wsfiles::logo::CUSTOM {
        if let Some(bytes) = custom() {
            return Logo::Custom(bytes);
        }
    } else if icon == os_wsfiles::logo::DOT {
        return Logo::Dot;
    } else if let Some(rows) = dot_glyph(icon) {
        return Logo::Glyph(rows);
    } else if let Some(i) = line_icon(icon) {
        return Logo::Line(i);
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
    match resolve(icon, name, index, || None) {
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

/// A logo by its name in a pick list (setup, the tab menu): the dot, else the line icon.
pub(crate) fn pick_el(name: &str, size: f32, ink: Rgba) -> AnyElement {
    match line_icon(name) {
        _ if name == os_wsfiles::logo::DOT => div().flex_none().size(px(size * 0.62)).rounded_full().bg(ink).into_any_element(),
        Some(i) => icon(i, size, ink).into_any_element(),
        None => div().flex_none().size(px(size)).into_any_element(),
    }
}

fn mark(t: &WsTab, ink: Rgba) -> AnyElement {
    logo_el(&resolve(&t.icon, &t.name, t.index, || custom_logo(&t.name)), ink)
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

/// "3 WINDOWS · 2 TILES", "1 WINDOW", "EMPTY".
pub(crate) fn counts(windows: usize, tiles: usize) -> String {
    let n = |n: usize, one: &'static str, many: &'static str| match n {
        0 => None,
        1 => Some(i18n::t(one).to_string()),
        n => Some(i18n::tf(many, n)),
    };
    let parts: Vec<String> = [n(windows, "ws_one_window", "ws_n_windows"), n(tiles, "ws_one_tile", "ws_n_tiles")].into_iter().flatten().collect();
    if parts.is_empty() {
        i18n::t("ws_empty").to_string()
    } else {
        parts.join(" · ")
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

/// The active sticker's fill and ink: the workspace's plate, else the action colour.
fn pill_colors(hue: Option<Plate>) -> (Rgba, Rgba) {
    match hue {
        Some(p) => (p.fill(), p.ink()),
        None => (style::accent(), style::accent_ink()),
    }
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
    Some(div().absolute().left(px(1.0 + SPINE)).right(px(RIDGES_W)).bottom(px(0.0)).flex().justify_center().child(row).into_any_element())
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

    fn peeking(&self) -> bool {
        matches!(self.open_module(), Some(Module::Peek(_)))
    }

    /// The pointer entered or left a tab.
    fn hover_tab(&mut self, ws: i64, entered: bool, active: bool, cx: &mut Context<Self>) {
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
            Some(ws) => self.after_hover(HOVER_DELAY, cx, move |bar, cx| {
                if bar.open_module().is_none() {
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
            self.ws_tabs.seats.clear();
            return None;
        }
        self.watch_windows(cx);
        self.ws_tabs.thumbs.dpr = window.scale_factor();
        self.ws_tabs.thumbs.hold.store(self.dropdown_shown(), std::sync::atomic::Ordering::Release);
        let view = self.shell.read(cx).ws.active.view();
        let reduce = look().reduce_motion;
        let peeked = match self.open_module() {
            Some(Module::Peek(ws)) => Some(ws),
            _ => None,
        };
        let p = &mut self.ws_tabs;
        let dt = p.clock.tick();
        // Each cartridge sinks into its seat when it becomes the active one and rises out of it after.
        p.seats.retain(|k, _| tabs.iter().any(|t| t.index == *k));
        let mut moving = false;
        for t in tabs {
            let to = if t.active { SEAT } else { 0.0 };
            let s = p.seats.entry(t.index).or_insert_with(|| Spring::px(Preset::Tuck, to));
            s.to(to);
            moving |= s.step(dt, reduce);
        }
        if moving {
            window.request_animation_frame();
        } else {
            p.clock.rest();
        }
        let seats: HashMap<i64, f32> = p.seats.iter().map(|(k, s)| (*k, s.get())).collect();
        let (drop, hover) = (p.drag.target, p.hover);
        let measured = p.tabs.clone();
        let modules = self.rects.clone();
        let compact = tabs.len() > ROOMY;
        let items: Vec<AnyElement> = tabs
            .iter()
            .map(|t| {
                let (index, active, rects, modules) = (t.index, t.active, measured.clone(), modules.clone());
                let name = t.name.clone();
                let lit = active || hover == Some(index) || peeked == Some(index) || drop == Some(index);
                let (plate, plate_ink) = pill_colors(t.hue);
                let look = Look {
                    fill: Some(if active { style::tile() } else { style::bg() }),
                    edge: if lit { style::text() } else { style::edge_lit() },
                    spine: Some(t.hue.map_or(style::faint(), |p| p.fill())),
                    ridges: Some(if lit { style::muted() } else { style::edge_lit() }),
                    dashed: false,
                    notch: NOTCH,
                };
                let text = cart::sticker(t.index, &t.label, compact && !active);
                // The sticker: filled with the plate on the active one, a 1 px frame on the others.
                let sticker = div()
                    .flex_none()
                    .h(px(16.0))
                    .px(px(4.0))
                    .flex()
                    .items_center()
                    .border_1()
                    .border_color(if active { plate } else if lit { style::muted() } else { style::edge() })
                    .when(active, |d| d.bg(plate))
                    .font_family(style::mono())
                    .text_size(px(10.0))
                    .text_color(if active { plate_ink } else if lit { style::text() } else { style::muted() })
                    .child(text);
                div()
                    .id(("ws-tab", t.index as usize))
                    .relative()
                    .flex_none()
                    .top(px(seats.get(&index).copied().unwrap_or(0.0)))
                    .h(px(CART_H))
                    .pl(px(1.0 + SPINE + 4.0))
                    .pr(px(RIDGES_W))
                    .pt(px(2.0))
                    .flex()
                    .items_start()
                    .gap(px(4.0))
                    .when(!active, |d| d.cursor_pointer())
                    .child(cart::shape(look))
                    // A window dragged over it lands here when let go (bar/wsdrop.rs).
                    .when(drop == Some(index), |d| d.child(div().absolute().top(px(2.0)).left(px(2.0)).right(px(2.0)).bottom(px(2.0)).bg(style::key_hover())))
                    .when(t.busy, |d| d.tooltip(tip(tooltip(t))))
                    .child(mark(t, if active || lit { style::text() } else { style::muted() }))
                    .child(div().h(px(GLYPH)).flex().items_center().child(sticker))
                    .children(window_dots(&view.dots(t.index), None))
                    .when(t.busy, |d| d.child(div().absolute().top(px(3.0)).right(px(RIDGES_W)).size(px(4.0)).rounded_full().bg(style::text())))
                    .child(
                        canvas(
                            move |b, window, _| {
                                // The card grows out of the cartridge it belongs to.
                                modules.borrow_mut().insert(Module::Peek(index), b);
                                modules.borrow_mut().insert(Module::History(index), b);
                                let r = (f32::from(b.origin.x), f32::from(b.size.width));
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
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |bar, _, _, cx| {
                            cx.stop_propagation();
                            if bar.peeking() {
                                bar.close(cx);
                            }
                            if !active {
                                hyprws::focus(index);
                            } else {
                                // The active cartridge opens the workspace overview (overview.rs).
                                bar.shell.update(cx, |shell, cx| shell.toggle_overview(cx));
                            }
                        }),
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
                    )
                    .into_any_element()
            })
            .collect();
        let slot = self.shelf_slot(cx);
        // The bay: a 1 px frame the cartridges hang in, `BAY_PAD` under its top.
        Some(
            div()
                .flex_none()
                .h(px(BAY_H))
                .pt(px(BAY_PAD - 1.0))
                .px(px(4.0))
                .flex()
                .items_start()
                .gap(px(4.0))
                .border_1()
                .border_color(style::edge())
                .children(items)
                .child(slot)
                .into_any_element(),
        )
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
        let (view, tiles, card) = {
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
            (view, tiles, card)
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
                cart::icon_key(id, i, tipk)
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
        let title = div().flex().items_center().gap(px(10.0)).child(hue_mark(tab)).child(value(card.title.clone(), style::text())).child(label(counts(windows.len(), tiles.len()), style::muted()));
        // The keys keep clear of the notch.
        r.add(HEAD, div().size_full().flex().items_center().justify_between().pl(px(10.0)).pr(px(cart::CARD_NOTCH + 2.0)).child(title).child(div().flex().gap(px(4.0)).children(keys)));
        let (brief, ink) = match &card.brief {
            Some(b) => (short(b, 150), style::text()),
            None => (i18n::t("card_no_brief").to_string(), style::faint()),
        };
        r.add(BRIEF_H, div().size_full().px(px(10.0)).pt(px(4.0)).overflow_hidden().font_family(style::sans()).text_size(px(13.0)).line_height(px(18.0)).text_color(ink).child(brief));
        let facts = div().flex_none().w(px(FACTS_W)).h_full().overflow_hidden().flex().flex_col().gap(px(8.0)).children(card.facts.iter().map(|(k, v)| {
            div()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .child(label(i18n::t(k), style::faint()))
                .children(v.lines().map(|l| div().overflow_hidden().whitespace_nowrap().text_ellipsis().font_family(style::sans()).text_size(px(12.0)).text_color(style::text()).child(l.to_string())))
        }));
        let Some(plan) = Plan::new(&view, ws) else {
            let board = div().flex_none().w(px(PLAN_W)).h(px(NO_PLAN_H)).flex().items_center().justify_center().border_1().border_color(style::edge()).child(value(i18n::t("ws_empty"), style::faint()));
            r.add(NO_PLAN_H + 8.0, div().size_full().px(px(10.0)).pt(px(4.0)).flex().gap(px(14.0)).child(board).child(facts));
            return Some(r);
        };
        let hovered = self.ws_tabs.peek_window.clone();
        let footer = match windows.iter().find(|w| Some(&w.address) == hovered.as_ref()) {
            Some(w) => line(value(short(&w.title, 40), style::text()), label(short(&w.class, 16).upper(), style::muted())),
            None => line(label(i18n::t("ws_peek_hint"), style::faint()), div()),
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
        r.add(plan.h + 8.0, div().size_full().px(px(10.0)).pt(px(4.0)).flex().gap(px(14.0)).child(board).child(facts));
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
                Some(a) if ww >= GLYPH + 6.0 && hh >= GLYPH + 6.0 => Some(glyph(a.icon, a.icon, ink, dim()).into_any_element()),
                _ if ww >= 10.0 && hh >= 12.0 => Some(
                    div()
                        .font_family(style::mono())
                        .text_size(px(10.0))
                        .text_color(ink)
                        .child(w.class.chars().next().map(|c| c.to_string().upper()).unwrap_or_default())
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
                                .child(title.upper()),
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
                    hyprws::focus_window(&win);
                    bar.close(cx);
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
                    .child(t.title.upper()),
            )
        })
        .into_any_element()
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
        assert_eq!(mark_of("code", "dev", 5), Some(DIGITS[4]), "a line icon has no glyph: the number");
    }

    #[test]
    fn logo_resolution_order() {
        let bytes: Arc<[u8]> = Arc::from(b"<svg/>".to_vec());
        let some = || Some(bytes.clone());
        // 1. Its own SVG, only when the definition asks for it and the file is there.
        assert_eq!(resolve("custom", "x", 4, some), Logo::Custom(bytes.clone()));
        assert_eq!(resolve("dot", "x", 4, some), Logo::Dot, "a file alone does not win over the icon");
        assert_eq!(resolve("custom", "x", 4, || None), Logo::Glyph(DIGITS[3]), "custom without a file: its number");
        assert_eq!(resolve("custom", "work", 1, || None), Logo::Dot, "custom without a file: Home's dot");
        // 2. The dot; 3. the bar's dot glyphs (old names too); 4. line icons.
        assert_eq!(resolve("dot", "fun", 3, || None), Logo::Dot);
        assert_eq!(resolve("target", "x", 4, || None), Logo::Glyph(TARGET));
        assert_eq!(resolve("house", "x", 4, || None), Logo::Glyph(HOUSE));
        assert_eq!(resolve("code", "x", 4, || None), Logo::Line(Icon::Code));
        assert_eq!(resolve("scroll-text", "x", 4, || None), Logo::Line(Icon::ScrollText));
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
    fn counts_read_naturally() {
        assert_eq!(counts(3, 2), "3 WINDOWS · 2 TILES");
        assert_eq!(counts(1, 0), "1 WINDOW");
        assert_eq!(counts(0, 1), "1 TILE");
        assert_eq!(counts(0, 0), "EMPTY");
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
}
