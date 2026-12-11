//! The workspace overview, the workspace list (Alt+W like Windows' Win+Tab, Super+`, `os-ctl overview`,
//! or the active workspace tab in the top bar): one card per workspace, the intent workspaces with their
//! dot glyph and the plain numbered ones in use (temporary workspaces, dashed as in the bar), the current one lit. A card shows a blueprint of its
//! workspace: its windows as outlined rects with the app's glyph and title, where Hyprland put them, over
//! its tiles as faint blocks. No screenshots: the overview costs a few rects, also on Lean.
//!
//! - A digit 1-9 goes to that workspace and closes the list. The arrows move the highlight (left / right
//!   through every window, a workspace without windows as its card; up / down to the previous / next
//!   card); Enter goes to the highlighted window or workspace; Esc closes.
//! - While it is open Hyprland is in the `os-wslist` submap (binds.lua), entered by Alt+W itself or by
//!   the shell when the list opened another way: the digits, arrows, Enter and Esc reach the list at once
//!   (`os-ctl overview go N | key K | close`), even before its surface has the keyboard, and the os-esc
//!   submap (escape.rs) stays out of the way. Describing a new workspace leaves the submap (the keys type).
//! - A click on a window focuses it; a click on a card goes to that workspace; dragging a window onto
//!   another card moves it there (it stays where you are); a right click opens its menu (pin to every
//!   workspace, close). Dragging a tile's block onto another card moves the tile to that workspace
//!   (tilews.rs, with its notice and its Undo); a click on a block goes to its workspace.
//! - The last card, "New workspace", asks its type first (newws.rs): the agent builds it from a sentence
//!   (proposed with `workspace_create`, accepted in the shell as usual), an empty one from a name, or one
//!   from a template (a saved cartridge or a pending proposal) when there is one.
//!
//! It is its own layer surface (`os-overview`, Overlay layer, exclusive keyboard), opened only while the
//! overview is shown and removed when it has folded away, so it costs nothing at rest. Motion follows the
//! morphing-container model (os_ui::motion) as a zoom: opening, the panel closes in from the screen's
//! edges (MORPH) while the current workspace's card shrinks from the whole screen into its place (its
//! blueprint starts over the real windows and becomes opaque as it lands): the scene zooms out into its
//! card. Closing zooms back in: the chosen card (the current one after Esc) grows to the screen on the
//! workspace switch's spring (SWIPE) and clears as it gets there, while the panel opens out and fades.
//! Content is laid out at its final size and revealed from 40% of the travel, gone by a third of it on
//! the way out. Lean grows the panel out of a pill under the bar (no zoom) at `Keyframes` instants;
//! reduce-motion snaps. Each card carries its workspace's plate hue on its head. Hyprland is read off the UI thread (`hyprctl -j clients / monitors`)
//! when it opens, every second while it is open, and after each move; dispatches go through
//! `hyprctl dispatch` with the Lua `hl.dsp` API, off the UI thread.
use crate::apps::APPS;
use crate::bar::ui::{dim, glyph, Rows, DIGITS};
use crate::desktop::{pixels, COLS, GAP as GAP_DESK, ROW_H, TOP as DESK_TOP};
use crate::i18n::{self, Sentence};
use crate::workspaces::visible;
use crate::{style, Shell};
use gpui::{
    div, prelude::*, px, AnyElement, AnyWindowHandle, App, Context, Entity, FocusHandle, KeyDownEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Rgba, Window,
};
use os_ui::look::look;
use os_ui::motion::{self, conceal, melt, reveal, Animated, Beat, Clock, Keyframes, Preset, RectSpring, REVEAL_SHIFT};
use os_ui::reveal::{RevealExt, Side};
use serde_json::Value;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// A rect `(x, y, w, h)` in logical px.
pub(crate) type Rect = (f32, f32, f32, f32);

/// Free space around the panel, its padding and the gap between cards.
const MARGIN: f32 = 56.0;
const PAD: f32 = 20.0;
const GAP: f32 = 16.0;
/// The key hints under the cards.
const FOOT: f32 = 30.0;
/// The new-workspace card: its type keys (the gap between them), its text field, its template rows and
/// how many of those it lists.
const NEW_KEY_H: f32 = 64.0;
const NEW_KEY_GAP: f32 = 8.0;
const NEW_FIELD_H: f32 = 36.0;
/// The text field's row (os-ui TextInput's line height) and its padding above and below the text.
const NEW_LINE_H: f32 = 22.0;
const NEW_FIELD_PAD_Y: f32 = (NEW_FIELD_H - NEW_LINE_H) / 2.0;
/// The most lines the sentence for the agent grows to before it scrolls.
const NEW_FIELD_ROWS: usize = 4;
/// The Write step's caption and key hint lines, and the gaps between them and the field.
const NEW_CAPTION_H: f32 = 16.0;
const NEW_HINT_H: f32 = 14.0;
const NEW_STEP_GAP: f32 = 10.0;

/// How many lines the new workspace's text field grows to on a card `card_h` tall (inside its 16 px
/// padding, under the caption and over the hint): up to `NEW_FIELD_ROWS`, never fewer than one.
fn new_field_rows(card_h: f32) -> usize {
    let room = card_h - 2.0 * 16.0 - NEW_CAPTION_H - NEW_HINT_H - 2.0 * NEW_STEP_GAP - 2.0 * NEW_FIELD_PAD_Y;
    ((room / NEW_LINE_H).floor().max(1.0) as usize).min(NEW_FIELD_ROWS)
}

/// The field's height showing `rows` lines.
fn new_field_h(rows: usize) -> f32 {
    rows.max(1) as f32 * NEW_LINE_H + 2.0 * NEW_FIELD_PAD_Y
}
const NEW_ROW_H: f32 = 28.0;
const NEW_TEMPLATES: usize = 4;
/// A card's head (glyph, name, number), the inset of its blueprint and its widest size. The glyph's key
/// (a 20 px glyph in 3 px padding) keeps the menus' 6 px above and below it (menu.rs `PAD`).
const MARK: f32 = crate::bar::ui::GLYPH + 6.0;
const MARK_PAD: f32 = 6.0;
const HEAD: f32 = MARK + 2.0 * MARK_PAD;
const INSET: f32 = 8.0;
const CARD_MAX: f32 = 400.0;
/// The pill under the bar the panel grows out of.
const SEED: (f32, f32) = (132.0, 30.0);
const SEED_TOP: f32 = 6.0;
/// A press that travels this far is a drag.
const DRAG_PX: f32 = 6.0;
/// Hyprland is read again this often while the overview is open.
const REREAD: Duration = Duration::from_secs(1);
/// Lean: keyframes for opening and closing, within this time.
const LEAN_CAP: f32 = 0.3;

/// One window as the overview draws it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Win {
    pub address: String,
    pub class: String,
    pub title: String,
    /// Its workspace's id (normal workspaces only; special ones are left out).
    pub ws: i64,
    /// Where it is on its monitor, in logical px.
    pub rect: Rect,
    pub floating: bool,
    pub pinned: bool,
    /// Hyprland's focus history: 0 is the focused window.
    pub focus: i64,
}

/// What Hyprland reported: the windows of normal workspaces and the monitor size they are drawn against.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Snap {
    pub wins: Vec<Win>,
    pub screen: (f32, f32),
}

impl Default for Snap {
    fn default() -> Self {
        Self { wins: Vec::new(), screen: (1920.0, 1080.0) }
    }
}

/// Reads `hyprctl -j clients` and `-j monitors`: mapped, visible windows on normal workspaces (special
/// ones such as the scratchpad and the minimized shelf are left out), relative to their monitor, in
/// workspace order, top to bottom, left to right.
pub(crate) fn parse(clients: &Value, monitors: &Value) -> Snap {
    let f = |v: &Value| v.as_f64().unwrap_or(0.0) as f32;
    let monitors = monitors.as_array().map(Vec::as_slice).unwrap_or(&[]);
    let origin = |id: Option<i64>| monitors.iter().find(|m| m["id"].as_i64() == id).map_or((0.0, 0.0), |m| (f(&m["x"]), f(&m["y"])));
    let main = monitors.iter().find(|m| m["focused"].as_bool() == Some(true)).or(monitors.first());
    let screen = main.map_or(Snap::default().screen, |m| {
        let scale = f(&m["scale"]).max(0.1);
        (f(&m["width"]) / scale, f(&m["height"]) / scale)
    });
    let mut wins: Vec<Win> = clients
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or(&[])
        .iter()
        .filter(|c| c["mapped"].as_bool() != Some(false) && c["hidden"].as_bool() != Some(true))
        .filter_map(|c| {
            let ws = c["workspace"]["id"].as_i64().filter(|id| *id >= 1)?;
            let (ox, oy) = origin(c["monitor"].as_i64());
            let s = |v: &Value| v.as_str().unwrap_or_default().to_string();
            Some(Win {
                address: s(&c["address"]),
                class: s(&c["class"]),
                title: s(&c["title"]),
                ws,
                rect: (f(&c["at"][0]) - ox, f(&c["at"][1]) - oy, f(&c["size"][0]), f(&c["size"][1])),
                floating: c["floating"].as_bool() == Some(true),
                pinned: c["pinned"].as_bool() == Some(true),
                focus: c["focusHistoryID"].as_i64().unwrap_or(i64::MAX),
            })
        })
        .collect();
    wins.sort_by(|a, b| (a.ws, a.rect.1 as i64, a.rect.0 as i64).cmp(&(b.ws, b.rect.1 as i64, b.rect.0 as i64)));
    Snap { wins, screen }
}

/// The workspaces that get a card: every intent workspace, every workspace with a window and the active
/// one, by id.
pub(crate) fn card_ids(defined: &[i64], snap: &Snap, active: Option<i64>) -> Vec<i64> {
    let mut ids: Vec<i64> = defined.iter().copied().chain(snap.wins.iter().map(|w| w.ws)).chain(active).filter(|id| *id >= 1).collect();
    ids.sort_unstable();
    ids.dedup();
    ids
}

/// The workspace a key names: the digits 1-9 (the top row or the keypad).
pub(crate) fn workspace_digit(key: &str) -> Option<i64> {
    let d = key.strip_prefix("kp_").unwrap_or(key);
    d.parse::<i64>().ok().filter(|n| (1..=9).contains(n) && d.len() == 1)
}

/// What the keyboard can highlight, in order: each card's windows (a card without windows is itself),
/// then the new-workspace card.
pub(crate) fn sel_items(ids: &[i64], wins: &[&Win]) -> Vec<Sel> {
    let mut items = Vec::new();
    for id in ids {
        let mine: Vec<Sel> = wins.iter().filter(|w| w.ws == *id).map(|w| Sel::Win(w.address.clone())).collect();
        if mine.is_empty() {
            items.push(Sel::Card(*id));
        } else {
            items.extend(mine);
        }
    }
    items.push(Sel::New);
    items
}

/// A Hyprland window address as it may go into a dispatch string: `0x` and hex digits only.
pub(crate) fn address_ok(a: &str) -> bool {
    a.len() > 2 && a.len() <= 20 && a.starts_with("0x") && a[2..].bytes().all(|b| b.is_ascii_hexdigit())
}

/// Where everything goes: the panel, each card (the new-workspace card last) and each card's blueprint.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Layout {
    pub panel: Rect,
    pub cards: Vec<Rect>,
    pub minis: Vec<Rect>,
}

/// Lays out `n` cards (the new-workspace card included) whose blueprints have the monitor's `aspect`
/// (height / width): up to 5 in one row, 4 per row up to 8 cards, 5 past that, as wide as fits, centred.
pub(crate) fn layout(vw: f32, vh: f32, n: usize, aspect: f32) -> Layout {
    let n = n.max(1);
    let cols = if n <= 5 { n } else if n <= 8 { 4 } else { 5 };
    let rows = n.div_ceil(cols);
    let (cf, rf) = (cols as f32, rows as f32);
    let avail_w = (vw - 2.0 * MARGIN - 2.0 * PAD).max(120.0);
    let avail_h = (vh - 2.0 * MARGIN - 2.0 * PAD - FOOT).max(120.0);
    let by_w = ((avail_w - GAP * (cf - 1.0)) / cf).min(CARD_MAX);
    // The card height for a width, and the widest card whose rows still fit the height.
    let card_h = |w: f32| HEAD + (w - 2.0 * INSET) * aspect + INSET;
    let by_h = ((avail_h - GAP * (rf - 1.0)) / rf - HEAD - INSET) / aspect + 2.0 * INSET;
    let cw = by_w.min(by_h).max(2.0 * INSET + 40.0);
    let ch = card_h(cw);
    let pw = cf * cw + (cf - 1.0) * GAP + 2.0 * PAD;
    let ph = rf * ch + (rf - 1.0) * GAP + FOOT + 2.0 * PAD;
    let (px0, py0) = ((vw - pw) / 2.0, ((vh - ph) / 2.0).max(MARGIN / 2.0));
    let mut cards = Vec::with_capacity(n);
    let mut minis = Vec::with_capacity(n);
    for i in 0..n {
        let (c, r) = ((i % cols) as f32, (i / cols) as f32);
        // A last row with fewer cards is centred.
        let in_row = if i / cols == rows - 1 { n - (rows - 1) * cols } else { cols } as f32;
        let row_x = px0 + PAD + (cf - in_row) * (cw + GAP) / 2.0;
        let x = row_x + c * (cw + GAP);
        let y = py0 + PAD + r * (ch + GAP);
        cards.push((x, y, cw, ch));
        minis.push((x + INSET, y + HEAD, cw - 2.0 * INSET, ch - HEAD - INSET));
    }
    Layout { panel: (px0, py0, pw, ph), cards, minis }
}

/// Where a window of a `screen`-sized monitor lands in a blueprint (at least a few px each way).
pub(crate) fn scale_rect((x, y, w, h): Rect, screen: (f32, f32), (mx, my, mw, mh): Rect) -> Rect {
    let (sx, sy) = (mw / screen.0.max(1.0), mh / screen.1.max(1.0));
    let (rx, ry) = ((x * sx).clamp(0.0, mw - 6.0), (y * sy).clamp(0.0, mh - 6.0));
    (mx + rx, my + ry, (w * sx).max(6.0).min(mw - rx), (h * sy).max(6.0).min(mh - ry))
}

/// The faint blocks for tiles of these sizes (grid units) on a `screen`-sized monitor (desktop px): the
/// desktop's flow, row by row over its grid, as far as one screen reaches.
pub(crate) fn tile_blocks(sizes: &[(u32, u32)], screen: (f32, f32)) -> Vec<Rect> {
    let (ax, ay, aw, ah) = desktop_area(screen);
    let cell = (aw + GAP_DESK) / COLS as f32;
    let (mut col, mut y, mut row_h) = (0, ay, 0.0f32);
    let mut out = Vec::new();
    for &(w, h) in sizes {
        let w = w.clamp(1, COLS);
        if col + w > COLS {
            col = 0;
            y += row_h + GAP_DESK;
            row_h = 0.0;
        }
        let bh = h.max(1) as f32 * (ROW_H + GAP_DESK) - GAP_DESK;
        if y + bh > ay + ah + 0.5 {
            break;
        }
        out.push((ax + col as f32 * cell, y, w as f32 * cell - GAP_DESK, bh));
        col += w;
        row_h = row_h.max(bh);
    }
    out
}

/// The desktop's tile grid on a `screen`-sized monitor (desktop.rs).
fn desktop_area(screen: (f32, f32)) -> Rect {
    let w = (screen.0 - 96.0).min(1320.0).max(600.0);
    ((screen.0 - w) / 2.0, DESK_TOP, w, screen.1 - crate::desktop::bottom_reserve() - DESK_TOP)
}

/// A workspace's dot glyph (the tabs' logo in the dot-matrix set, bar/wstabs.rs); None: its number.
fn mark_rows(icon: &str, name: &str) -> Option<Rows> {
    crate::bar::wstabs::mark_of(icon, name, 0)
}

/// What the keyboard highlights.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Sel {
    None,
    Win(String),
    /// A workspace without windows.
    Card(i64),
    New,
}

/// A window or a tile being dragged: its address (a tile's id) and workspace, where the press was, where
/// the pointer is, and its blueprint rect when the press began.
struct Drag {
    address: String,
    from: i64,
    start: (f32, f32),
    at: (f32, f32),
    moved: bool,
    rect: Rect,
    /// A tile's block, not a window.
    tile: bool,
}

/// Where the overview is drawn: its own layer surface, or inside the single dev window (no layer-shell).
#[derive(Clone, Copy, PartialEq)]
enum Surface {
    Closed,
    Opening,
    Open(AnyWindowHandle),
    Inline,
}

pub(crate) struct Overview {
    /// Wanted shown (the panel grows or tucks toward it).
    pub open: bool,
    /// `/overview` asked to toggle it (handled on the next tick, which can open windows).
    requested: bool,
    surface: Surface,
    snap: Snap,
    read: Arc<Mutex<Option<Snap>>>,
    last_read: Instant,
    sel: Sel,
    /// Hyprland is in the `os-wslist` submap for the list.
    submap: bool,
    /// A new workspace: its type, then its text or template (newws.rs); the types offered, the templates,
    /// and when the text field took the keyboard (its focus cue's clock).
    new_ws: Option<crate::newws::Step>,
    new_kinds: Vec<crate::newws::Kind>,
    templates: Vec<crate::bar::cartridge::ShelfCart>,
    cue_since: Instant,
    /// The text field of the Write step: os-ui's TextInput (wraps, grows to `rows`, then scrolls), made
    /// when the step arrives and dropped when it goes, with the type it was made for.
    new_input: Option<(crate::newws::Kind, Entity<os_ui::input::TextInput>)>,
    new_rows: usize,
    /// A window's menu: its address and where it opened. It opens and closes on the shared reveal
    /// (os_ui::reveal); `menu_phase` is this frame's.
    menu: os_ui::reveal::Revealed<(String, f32, f32)>,
    menu_phase: os_ui::reveal::Phase,
    /// The new-workspace card's step (newws.rs) arriving: each step's content is revealed in place.
    new_step: os_ui::reveal::Reveal,
    new_step_was: Option<std::mem::Discriminant<crate::newws::Step>>,
    new_phase: os_ui::reveal::Phase,
    drag: Option<Drag>,
    panel: RectSpring,
    /// Zooming: the panel opens from and closes to the whole screen, a card zooms with it.
    zooming: bool,
    zoom: Option<Zoom>,
    clock: Clock,
    keys: Option<Keyframes>,
    /// The surface's size at the last frame.
    view: (f32, f32),
}

/// A card zooming between its place and the whole screen. `rect` starts unset (None) until the first
/// frame knows the layout.
struct Zoom {
    id: i64,
    /// Toward the screen (closing) or toward the card (opening).
    to_screen: bool,
    rect: Option<RectSpring>,
}

/// A zooming card at `z` whose place is `card` on a `screen`: how far it is toward the screen (0 at its
/// place, 1 full screen) and its blueprint, which fills the whole rect at full screen (so the windows'
/// outlines lie over the real windows) and sits under the head and inside the inset at its place.
pub(crate) fn zoom_frame(z: Rect, card: Rect, screen: (f32, f32)) -> (f32, Rect) {
    let span = screen.0 - card.2;
    let t = if span.abs() < 1.0 { 1.0 } else { ((z.2 - card.2) / span).clamp(0.0, 1.0) };
    let k = 1.0 - t;
    (t, (z.0 + INSET * k, z.1 + HEAD * k, z.2 - 2.0 * INSET * k, z.3 - (HEAD + INSET) * k))
}

/// What the overview's surface does after a frame.
pub(crate) enum Frame {
    Idle,
    /// Another frame at vsync (Full).
    Now,
    /// The next Lean keyframe, this many seconds from now.
    In(f32),
    /// It has folded away: remove the surface.
    Done,
}

impl Overview {
    pub fn new() -> Self {
        Self {
            open: false,
            requested: false,
            surface: Surface::Closed,
            snap: Snap::default(),
            read: Arc::default(),
            last_read: Instant::now(),
            sel: Sel::None,
            submap: false,
            new_ws: None,
            new_kinds: Vec::new(),
            templates: Vec::new(),
            cue_since: Instant::now(),
            new_input: None,
            new_rows: 1,
            menu: os_ui::reveal::Revealed::with(Preset::Pop),
            menu_phase: os_ui::reveal::Phase::GONE,
            new_step: os_ui::reveal::Reveal::shown(),
            new_step_was: None,
            new_phase: os_ui::reveal::Phase::SHOWN,
            drag: None,
            panel: RectSpring::at(Preset::Morph, (0.0, 0.0, 0.0, 0.0), style::RADIUS_PANEL),
            zooming: false,
            zoom: None,
            clock: Clock::new(),
            keys: None,
            view: (0.0, 0.0),
        }
    }

    /// `/overview`: open it or close it on the next tick.
    pub fn request(&mut self) {
        self.requested = true;
    }

    /// Where the panel opens from and closes to: the whole screen when zooming, else a pill under the bar.
    fn seed(&self) -> Rect {
        if self.zooming {
            (0.0, 0.0, self.view.0, self.view.1)
        } else {
            ((self.view.0 - SEED.0) / 2.0, SEED_TOP, SEED.0, SEED.1)
        }
    }

    fn seed_radius(&self) -> f32 {
        if self.zooming {
            0.0
        } else {
            SEED.1 / 2.0
        }
    }

    /// How far the panel has come from the seed toward `full`: 0 at the seed, 1 at its full size.
    fn progress(&self, full: Rect) -> f32 {
        let from = self.seed().2;
        let span = full.2 - from;
        if span.abs() < 1.0 {
            return 1.0;
        }
        ((self.panel.w.get() - from) / span).clamp(0.0, 1.0)
    }

    fn aspect(&self) -> f32 {
        (self.snap.screen.1 / self.snap.screen.0.max(1.0)).clamp(0.3, 2.0)
    }

    /// Where everything goes for `ids` workspace cards (the new-workspace card is added).
    fn layout(&self, ids: usize) -> Layout {
        layout(self.view.0, self.view.1, ids + 1, self.aspect())
    }

    /// Starts a stepped (Lean) transition of `p`.
    fn begin(&mut self, p: Preset, keys: usize) {
        let m = motion::mode();
        if m.lean {
            self.keys = Some(Keyframes::new(p, keys, m.reduce).capped(LEAN_CAP));
        }
    }

    /// Reads Hyprland on a worker thread; `dispatch` runs first (a move), so the read sees its result.
    fn reread(&mut self, dispatch: Vec<String>) {
        self.last_read = Instant::now();
        let slot = self.read.clone();
        std::thread::spawn(move || {
            for d in &dispatch {
                hyprctl(&["dispatch", d]);
            }
            let read = |what: &str| {
                Command::new("hyprctl")
                    .args(["-j", what])
                    .stdin(Stdio::null())
                    .stderr(Stdio::null())
                    .output()
                    .ok()
                    .and_then(|o| serde_json::from_slice::<Value>(&o.stdout).ok())
            };
            if let (Some(clients), Some(monitors)) = (read("clients"), read("monitors")) {
                *slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(parse(&clients, &monitors));
                crate::wake::poke();
            }
        });
    }
}

/// Runs hyprctl and waits for it (worker threads only).
fn hyprctl(args: &[&str]) {
    let _ = Command::new("hyprctl").args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
}

/// One dispatch off the UI thread.
fn dispatch(expr: String) {
    std::thread::spawn(move || hyprctl(&["dispatch", &expr]));
}

/// The dispatch that enters the list's submap (binds.lua) or leaves it.
pub(crate) fn submap_dispatch(on: bool) -> &'static str {
    if on {
        "hl.dsp.submap(\"os-wslist\")"
    } else {
        "hl.dsp.submap(\"reset\")"
    }
}

/// Enters or leaves the submap, off the UI thread.
fn list_submap(on: bool) {
    let d = submap_dispatch(on);
    std::thread::spawn(move || {
        if crate::hyprws::request(&format!("dispatch {d}")).map(|r| r.trim() == "ok") != Some(true) {
            log::warn!("[overview] {d} failed");
        }
    });
}

fn focus_workspace(id: i64) -> String {
    format!("hl.dsp.focus({{ workspace = {id} }})")
}

fn move_window(address: &str, ws: i64) -> Option<String> {
    address_ok(address).then(|| format!("hl.dsp.window.move({{ window = \"address:{address}\", workspace = {ws}, follow = false }})"))
}

/// Pinning needs a floating window: a tiled one floats first (where it is, at its size).
fn pin_window(address: &str, floating: bool) -> Vec<String> {
    if !address_ok(address) {
        return Vec::new();
    }
    let mut out = Vec::new();
    if !floating {
        out.push(format!("hl.dsp.window.float({{ window = \"address:{address}\", action = \"set\" }})"));
    }
    out.push(format!("hl.dsp.window.pin({{ window = \"address:{address}\", action = \"toggle\" }})"));
    out
}

fn close_window(address: &str) -> Option<String> {
    address_ok(address).then(|| format!("hl.dsp.window.close({{ window = \"address:{address}\" }})"))
}

/// The overview's surface: it draws the shell's overview and gives it the keyboard.
pub(crate) struct OverviewView {
    shell: Entity<Shell>,
    focus: FocusHandle,
    wake: Option<Instant>,
}

impl Render for OverviewView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The surface keeps the keyboard; the new workspace's text field inside it may hold it.
        if !self.focus.contains_focused(window, cx) {
            window.focus(&self.focus, cx);
        }
        let vp = window.viewport_size();
        let (vw, vh) = (pixels(vp.width), pixels(vp.height));
        let (root, frame) = self.shell.update(cx, |shell, cx| {
            let frame = shell.overview_step(vw, vh);
            (shell.render_overview(cx), frame)
        });
        match frame {
            Frame::Idle => {}
            Frame::Now => window.request_animation_frame(),
            Frame::In(secs) => {
                let at = Instant::now() + Duration::from_secs_f32(secs.max(0.0));
                self.wake = Some(at);
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(at.saturating_duration_since(Instant::now())).await;
                    let _ = this.update(cx, |view, cx| {
                        if view.wake == Some(at) {
                            view.wake = None;
                            cx.notify();
                        }
                    });
                })
                .detach();
            }
            Frame::Done => window.remove_window(),
        }
        div()
            .id("os-overview")
            .size_full()
            .track_focus(&self.focus)
            .font_family(style::sans())
            .text_color(style::text())
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _w, cx| {
                // The new workspace's text field takes its own keys (its bindings and typed text).
                if this.shell.read(cx).overview_typing() {
                    return;
                }
                this.shell.update(cx, |shell, cx| {
                    if shell.overview_key(ev) {
                        cx.notify();
                    }
                });
                cx.stop_propagation();
            }))
            .child(root)
    }
}

/// Opens the overview's layer surface (deferred by the caller: it draws at once, which reads the shell).
fn open_surface(cx: &mut App, shell: Entity<Shell>) {
    #[cfg(target_os = "linux")]
    {
        use gpui::layer_shell::{Anchor, KeyboardInteractivity, Layer, LayerShellOptions};
        use gpui::{point, Bounds, WindowBackgroundAppearance, WindowBounds, WindowKind, WindowOptions};
        let screen = crate::surfaces::screen_size(cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(point(px(0.0), px(0.0)), screen))),
            kind: WindowKind::LayerShell(LayerShellOptions {
                namespace: "os-overview".into(),
                layer: Layer::Overlay,
                anchor: Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT,
                exclusive_zone: Some(px(-1.0)),
                keyboard_interactivity: KeyboardInteractivity::Exclusive,
                ..Default::default()
            }),
            window_background: WindowBackgroundAppearance::Transparent,
            ..Default::default()
        };
        let s = shell.clone();
        let opened = cx.open_window(options, move |_, cx| cx.new(|cx| OverviewView { shell: s, focus: cx.focus_handle(), wake: None }));
        shell.update(cx, |shell, _| match opened {
            Ok(handle) => shell.overview.surface = Surface::Open(handle.into()),
            Err(e) => {
                log::warn!("[overview] no surface: {e}");
                shell.overview.surface = Surface::Closed;
                shell.overview.open = false;
            }
        });
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (cx, shell);
    }
}

impl Shell {
    /// The shelf's "new workspace" (bar/cartridge.rs): the overview opens on its "describe a new
    /// workspace" card.
    pub(crate) fn describe_new_workspace(&mut self, cx: &mut Context<Self>) {
        if !self.overview.open {
            self.toggle_overview(cx);
        }
        self.overview.sel = Sel::New;
        self.overview_describe();
    }

    /// The new-workspace card asks the type first (newws.rs): the keys go to it (out of the list's
    /// submap). The templates are the shelf's, read now.
    fn overview_describe(&mut self) {
        if self.overview.new_ws.is_none() {
            let shelf = crate::bar::cartridge::shelf(&self.ws.defs, &self.ws.saved, &os_wsfiles::proposals());
            let o = &mut self.overview;
            o.templates = crate::newws::templates(shelf);
            o.templates.truncate(NEW_TEMPLATES);
            o.new_kinds = crate::newws::kinds(!o.templates.is_empty());
            o.new_ws = Some(crate::newws::Step::Pick { at: 0 });
        }
        let o = &mut self.overview;
        if std::mem::take(&mut o.submap) {
            list_submap(false);
        }
    }

    /// The new workspace's text field is up: it takes the keys itself.
    fn overview_typing(&self) -> bool {
        matches!(self.overview.new_ws, Some(crate::newws::Step::Write { .. })) && self.overview.new_input.is_some()
    }

    /// The same, for the overview inside the single dev window (keys.rs lets the keys through).
    pub(crate) fn overview_inline_typing(&self) -> bool {
        self.overview.surface == Surface::Inline && self.overview.open && self.overview_typing()
    }

    /// The Write step's text field follows the step: made (taking the keyboard) when the step arrives,
    /// dropped when it goes. A sentence for the agent wraps and grows up to `rows` lines, then scrolls;
    /// a name is one line. Enter submits, Shift+Enter breaks the line, Esc goes back to the types.
    fn sync_new_input(&mut self, rows: usize, cx: &mut Context<Self>) {
        use crate::newws::{Kind, Step};
        use os_ui::input::{TextInput, TextInputEvent};
        let kind = match &self.overview.new_ws {
            Some(Step::Write { kind, .. }) => *kind,
            _ => {
                self.overview.new_input = None;
                return;
            }
        };
        let rows = if kind == Kind::Agent { rows.clamp(1, NEW_FIELD_ROWS) } else { 1 };
        if self.overview.new_input.as_ref().map(|(k, _)| *k) != Some(kind) {
            let placeholder = if kind == Kind::Agent { i18n::t("overview_new_example") } else { "" };
            let input = cx.new(|cx| {
                let mut i = TextInput::new(cx, placeholder);
                if kind == Kind::Agent {
                    i.set_max_rows(rows, cx);
                } else {
                    i.set_single_line(cx);
                }
                i.request_focus(true, cx);
                i
            });
            cx.subscribe(&input, move |this: &mut Shell, input, ev: &TextInputEvent, cx| {
                // Only the field of the step that is up (a dropped one says nothing more).
                if this.overview.new_input.as_ref().map_or(true, |(_, i)| i != &input) {
                    return;
                }
                let step = |text: String| Step::Write { kind, text };
                match ev {
                    TextInputEvent::Changed => {
                        let text = input.read(cx).text().to_string();
                        this.overview.new_ws = Some(step(text));
                    }
                    TextInputEvent::Submit(text) => {
                        // A name keeps to the definitions' label rule.
                        let text = if kind == Kind::Agent { text.clone() } else { text.chars().take(crate::newws::NAME_MAX).collect() };
                        this.new_ws_key(step(text), "enter", None);
                    }
                    TextInputEvent::Cancel => {
                        let text = input.read(cx).text().to_string();
                        this.new_ws_key(step(text), "escape", None);
                    }
                    TextInputEvent::Mention(_) => return,
                }
                // The step moved on: its field goes with it.
                if !matches!(this.overview.new_ws, Some(Step::Write { .. })) {
                    this.overview.new_input = None;
                }
                cx.notify();
            })
            .detach();
            self.overview.new_input = Some((kind, input));
            self.overview.new_rows = rows;
        } else if self.overview.new_rows != rows {
            self.overview.new_rows = rows;
            if let Some((_, input)) = &self.overview.new_input {
                input.update(cx, |i, cx| i.set_max_rows(rows, cx));
            }
        }
    }

    /// A key in the new-workspace flow.
    fn new_ws_key(&mut self, step: crate::newws::Step, key: &str, typed: Option<&str>) -> bool {
        use crate::newws::{Out, Step};
        let o = &mut self.overview;
        match crate::newws::key(&step, key, typed, &o.new_kinds, o.templates.len()) {
            Out::Ignored => return false,
            Out::Leave => o.new_ws = None,
            Out::Stay(next) => {
                // The text field takes the keyboard: its cue starts over.
                if matches!(next, Step::Write { .. }) && !matches!(step, Step::Write { .. }) {
                    o.cue_since = Instant::now();
                }
                o.new_ws = Some(next);
            }
            Out::Describe(text) => {
                o.new_ws = None;
                self.describe_workspace(&text);
                self.close_overview();
            }
            Out::Empty(label) => {
                if self.create_empty_workspace(&label) {
                    self.overview.new_ws = None;
                }
            }
            Out::Template(i) => {
                let Some(c) = o.templates.get(i).cloned() else { return false };
                o.new_ws = None;
                self.start_from_template(c);
                self.close_overview();
            }
        }
        true
    }

    /// Empty: a plain definition on the lowest free number, synced by os-ws, then the list goes there.
    /// False (with a caption) when the name is not usable or no number is free.
    fn create_empty_workspace(&mut self, label: &str) -> bool {
        let Some((name, slot, text)) = self.plan_empty_workspace(label) else { return false };
        let tx = self.ws.done_tx.clone();
        std::thread::spawn(move || match os_wsfiles::write_definition(&name, &text, "a new empty workspace") {
            Ok(()) => {
                crate::workspaces::os_ws(&["sync"]);
                hyprctl(&["dispatch", &focus_workspace(slot)]);
            }
            Err(e) => {
                log::warn!("[overview] new workspace {name}: {e}");
                let _ = tx.send(crate::workspaces::Done::Failed);
            }
        });
        self.show_caption(i18n::t("nw_created"), label.trim(), false, 2.5);
        crate::hyprws::mark_click(slot);
        self.close_overview();
        true
    }

    /// An empty workspace's name, number and definition (newws.rs), not written yet; None (with a
    /// caption) when the name is not usable or no number is free. The catalog's "New workspace" uses it too.
    pub(crate) fn plan_empty_workspace(&mut self, label: &str) -> Option<(String, i64, String)> {
        let names: Vec<String> = self.ws.defs.iter().map(|d| d.name.clone()).chain(self.ws.saved.iter().map(|d| d.name.clone())).collect();
        let used: Vec<i64> = self.ws.defs.iter().map(|d| d.index).chain(self.ws.saved.iter().map(|d| d.index)).collect();
        let busy: Vec<i64> = self.overview.snap.wins.iter().map(|w| w.ws).collect();
        let Some(name) = crate::newws::slug(label, |n| names.iter().any(|x| x == n)) else {
            self.show_caption(i18n::t("nw_name_bad"), "", true, 2.5);
            return None;
        };
        let Some(slot) = crate::bar::cartridge::free_slot(&used, &busy) else {
            self.show_caption(i18n::t("card_no_slot"), "", true, 3.0);
            return None;
        };
        let text = crate::newws::empty_definition(&name, slot, label.trim());
        Some((name, slot, text))
    }

    /// From a template: a saved cartridge goes back in the bar, an agent's proposal is accepted.
    fn start_from_template(&mut self, c: crate::bar::cartridge::ShelfCart) {
        use crate::bar::cartridge::Origin;
        match c.origin {
            Origin::Saved => self.ws_run(crate::wsmenu::WsAct::Set { ws: c.name.clone(), key: "enabled", value: "true".into() }),
            Origin::Proposed => {
                let (name, tx) = (c.name.clone(), self.ws.done_tx.clone());
                std::thread::spawn(move || match os_wsfiles::accept_proposal(&name) {
                    Ok(()) => {
                        crate::workspaces::os_ws(&["sync"]);
                    }
                    Err(e) => {
                        log::warn!("[overview] template {name}: {e}");
                        let _ = tx.send(crate::workspaces::Done::Failed);
                    }
                });
            }
        }
        self.show_caption(i18n::t("nw_created"), &c.label, false, 2.5);
    }

    /// `/overview list | go N | key K | close` (Alt+W and the os-wslist submap, binds.lua). Plain
    /// `/overview` toggles it (inbox.rs).
    pub(crate) fn overview_command(&mut self, arg: &str) {
        let mut words = arg.split_whitespace();
        match (words.next(), words.next()) {
            (Some("list"), None) if !self.overview.open => self.overview.request(),
            (Some("list"), None) => {}
            (Some("close"), None) => self.close_overview(),
            (Some("go"), Some(n)) => match workspace_digit(n) {
                Some(id) => self.overview_go(id),
                None => log::warn!("[inbox] /overview go: not a workspace digit: {n:?}"),
            },
            (Some("key"), Some(k)) => {
                self.overview_press(k, false, None);
            }
            _ => log::warn!("[inbox] /overview: unknown {arg:?}"),
        }
    }

    /// Goes to workspace `id` and closes the list, zooming into its card.
    fn overview_go(&mut self, id: i64) {
        if !self.overview.open {
            return;
        }
        // The list named it: no Island hint for this switch.
        crate::hyprws::mark_click(id);
        dispatch(focus_workspace(id));
        self.close_overview_into(Some(id));
    }

    /// Opens or closes the overview (the bar's active workspace tab, the inbox through the ticker).
    pub(crate) fn toggle_overview(&mut self, cx: &mut Context<Self>) {
        if self.overview.open {
            self.close_overview();
        } else {
            self.open_overview(cx);
        }
    }

    fn open_overview(&mut self, cx: &mut Context<Self>) {
        let o = &mut self.overview;
        o.open = true;
        o.new_ws = None;
        // The digits, arrows, Enter and Esc reach the list through Hyprland's submap (Alt+W entered it
        // already; opened another way, the shell enters it). Only with layer-shell surfaces.
        if self.dock_window.is_some() && !o.submap {
            o.submap = true;
            list_submap(true);
        }
        o.menu.clear();
        o.drag = None;
        // The focused window is highlighted (from the last read until the fresh one lands).
        o.sel = o.snap.wins.iter().find(|w| w.focus == 0).map_or(Sel::None, |w| Sel::Win(w.address.clone()));
        o.reread(Vec::new());
        o.begin(Preset::Morph, 3);
        // The current scene zooms out into its card (not on Lean or with reduced motion). A panel still
        // folding away keeps the way it opened.
        let m = motion::mode();
        if o.surface == Surface::Closed {
            o.zooming = !m.lean && !m.reduce;
        }
        o.zoom = match (o.zooming, self.ws.active.id) {
            (true, Some(id)) => Some(Zoom { id, to_screen: false, rect: None }),
            _ => None,
        };
        self.island.switcher.open = false;
        self.island.keysheet.open = false;
        self.close_launcher();
        self.desk.menu = None;
        if self.overview.surface == Surface::Closed {
            if self.dock_window.is_none() {
                self.overview.surface = Surface::Inline;
            } else {
                self.overview.surface = Surface::Opening;
                let shell = cx.entity();
                cx.defer(move |cx| open_surface(cx, shell));
            }
        }
    }

    /// Closes it, zooming back into the current workspace.
    pub(crate) fn close_overview(&mut self) {
        self.close_overview_into(self.ws.active.id);
    }

    /// Closes it, zooming into workspace `ws` (its card grows to the screen as Hyprland slides there).
    fn close_overview_into(&mut self, ws: Option<i64>) {
        let o = &mut self.overview;
        if !o.open {
            return;
        }
        o.open = false;
        o.menu.clear();
        o.drag = None;
        if std::mem::take(&mut o.submap) {
            list_submap(false);
        }
        o.begin(Preset::Tuck, 2);
        // From where it is drawn now (mid-zoom included); the first frame places it at its card otherwise.
        let from = o.zoom.take().filter(|z| Some(z.id) == ws).and_then(|z| z.rect);
        o.zoom = match (o.zooming, ws) {
            (true, Some(id)) => Some(Zoom { id, to_screen: true, rect: from }),
            _ => None,
        };
    }

    /// The shared ticker: a toggle asked through the inbox, and Hyprland's answers while it is open.
    /// True when something it shows changed.
    pub(crate) fn sync_overview(&mut self, cx: &mut Context<Self>) -> bool {
        if std::mem::take(&mut self.overview.requested) {
            self.toggle_overview(cx);
        }
        let o = &mut self.overview;
        if !o.open {
            return false;
        }
        let landed = o.read.lock().unwrap_or_else(|e| e.into_inner()).take();
        if o.last_read.elapsed() >= REREAD {
            o.reread(Vec::new());
        }
        let Some(snap) = landed.filter(|s| *s != o.snap) else { return false };
        // Nothing highlighted (just opened): the focused window.
        if o.sel == Sel::None {
            if let Some(w) = snap.wins.iter().find(|w| w.focus == 0) {
                o.sel = Sel::Win(w.address.clone());
            }
        }
        o.snap = snap;
        true
    }

    /// While it is open, Hyprland is read again every `REREAD` (a deadline of the state loop).
    pub(crate) fn overview_wake(&self) -> Option<Instant> {
        self.overview.open.then(|| self.overview.last_read + REREAD)
    }

    /// Steps the panel (and a zooming card) at the top of a frame; says when to draw next.
    fn overview_step(&mut self, vw: f32, vh: f32) -> Frame {
        let m = motion::mode();
        let ids = self.overview_order().0;
        let cards = ids.len();
        let o = &mut self.overview;
        let first = o.view == (0.0, 0.0);
        o.view = (vw, vh);
        if first {
            let seed = o.seed();
            o.panel.snap_rect(seed, o.seed_radius());
        }
        // Zooming closed: the panel opens out to the screen on the switch's spring.
        let (target, r, close) = (o.layout(cards), o.seed_radius(), if o.zooming { Preset::Swipe } else { Preset::Tuck });
        let (to, r) = if o.open { (target.panel, style::RADIUS_PANEL) } else { (o.seed(), r) };
        if o.panel.target_rect() != to {
            o.panel.to_rect(to, r, if o.open { Preset::Morph } else { close });
        }
        let screen = (0.0, 0.0, vw, vh);
        if let Some(z) = o.zoom.as_mut() {
            match ids.iter().position(|id| *id == z.id).map(|i| target.cards[i]) {
                Some(card) => {
                    let (from, to, p) = if z.to_screen { (card, screen, Preset::Swipe) } else { (screen, card, Preset::Morph) };
                    let rect = z.rect.get_or_insert_with(|| RectSpring::at(p, from, 14.0));
                    if rect.target_rect() != to {
                        rect.to_rect(to, if z.to_screen { 0.0 } else { 14.0 }, p);
                    }
                }
                // Its card is gone (no such workspace any more): nothing zooms.
                None => o.zoom = None,
            }
        }
        let dt = o.clock.tick();
        let mut moving = o.panel.step(dt, m.reduce);
        // The window menu and the new-workspace card's steps (os_ui::reveal): they ask for frames on
        // Lean too (their steps are paced there).
        o.menu_phase = o.menu.step_with(dt, m);
        let step_now = o.new_ws.as_ref().map(std::mem::discriminant);
        if step_now != o.new_step_was {
            // A new step (the plus, pick, write, templates) is revealed where the last one was.
            o.new_step.snap(false);
            o.new_step.open();
            o.new_step_was = step_now;
        }
        o.new_phase = o.new_step.step_with(dt, m);
        let revealing = o.menu_phase.moving || o.new_phase.moving;
        if let Some(z) = o.zoom.as_mut() {
            let zooming = z.rect.as_mut().is_some_and(|r| r.step(dt, m.reduce));
            moving |= zooming;
            // Landed in its place: the card is drawn in the panel again.
            if !zooming && !z.to_screen {
                o.zoom = None;
            }
        }
        let frame = if let Some(keys) = o.keys.as_mut() {
            match keys.advance(dt) {
                Beat::In(secs) => Frame::In(secs),
                Beat::Last => {
                    o.keys = None;
                    o.panel.settle();
                    o.zoom = None;
                    Frame::Idle
                }
            }
        } else if (moving && !m.lean) || revealing {
            Frame::Now
        } else {
            if moving {
                o.panel.settle();
            }
            o.zoom = None;
            Frame::Idle
        };
        // The new workspace's text field shimmers while it has the keyboard (Full only, newws.rs).
        let shimmer = o.open
            && matches!(o.new_ws, Some(crate::newws::Step::Write { .. }))
            && crate::newws::cue(look().tier, look().reduce_motion) == crate::newws::Cue::Shimmer;
        let frame = match frame {
            Frame::Idle if shimmer => Frame::In(crate::newws::SHIMMER_TICK),
            f => f,
        };
        if matches!(frame, Frame::Idle) {
            o.clock.rest();
            if !o.open {
                o.surface = Surface::Closed;
                o.view = (0.0, 0.0);
                o.zoom = None;
                return Frame::Done;
            }
        }
        frame
    }

    /// The overview inside the single dev window: the top layer, or nothing. Its motion asks that window
    /// for frames (surfaces.rs).
    pub(crate) fn render_overview_inline(&mut self, vw: f32, vh: f32, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.overview.surface != Surface::Inline {
            return None;
        }
        match self.overview_step(vw, vh) {
            Frame::Done => return None,
            Frame::Now => self.pacing.inline_frame = true,
            Frame::In(secs) => self.pacing.inline_at = Some(Instant::now() + Duration::from_secs_f32(secs.max(0.0))),
            Frame::Idle => {}
        }
        Some(self.render_overview(cx))
    }

    /// In the single dev window the overview has the keyboard while it is open. True when it took the key.
    pub(crate) fn overview_inline_key(&mut self, ev: &KeyDownEvent) -> bool {
        if self.overview.surface != Surface::Inline || !self.overview.open {
            return false;
        }
        // The new workspace's text field has the keys; the caller lets them through to it.
        if self.overview_typing() {
            return false;
        }
        self.overview_key(ev);
        true
    }

    /// The app's name for a window: the launcher's entry, else the class's last part.
    fn overview_app(&self, class: &str) -> String {
        self.island.launcher.app_for_class(class).map_or_else(|| class.rsplit('.').next().unwrap_or(class).to_string(), |e| e.name.clone())
    }

    /// The cards' workspace ids and their windows, in keyboard order.
    fn overview_order(&self) -> (Vec<i64>, Vec<&Win>) {
        let o = &self.overview;
        let defined: Vec<i64> = self.ws.defs.iter().map(|d| d.index).collect();
        let ids = card_ids(&defined, &o.snap, self.ws.active.id);
        let shown = ids.iter().flat_map(|id| o.snap.wins.iter().filter(move |w| w.ws == *id)).collect();
        (ids, shown)
    }

    /// A key on the overview's surface. True when something changed.
    fn overview_key(&mut self, ev: &KeyDownEvent) -> bool {
        let ks = &ev.keystroke;
        let m = &ks.modifiers;
        let typed = ks.key_char.clone().filter(|c| !(m.control || m.platform || m.alt) && !c.chars().all(char::is_control));
        self.overview_press(&ks.key, m.shift, typed)
    }

    /// A key for the list, from its surface or from the submap (`/overview key K`, no typed text).
    fn overview_press(&mut self, key: &str, shift: bool, typed: Option<String>) -> bool {
        if !self.overview.open {
            return false;
        }
        if self.overview.menu.close() && key == "escape" {
            return true;
        }
        if let Some(step) = self.overview.new_ws.clone() {
            // The text field takes its own keys (os-ui TextInput: Enter, Esc, editing, paste).
            if self.overview_typing() {
                return false;
            }
            return self.new_ws_key(step, key, typed.as_deref());
        }
        match key {
            "escape" => self.close_overview(),
            "enter" | "return" | "kp_enter" => self.overview_enter(),
            "left" | "right" | "tab" => {
                let back = key == "left" || (key == "tab" && shift);
                self.overview_step_sel(if back { -1 } else { 1 });
            }
            "up" | "down" => self.overview_card_sel(if key == "up" { -1 } else { 1 }),
            _ => match workspace_digit(key) {
                Some(id) => self.overview_go(id),
                None => return false,
            },
        }
        true
    }

    /// Moves the highlight through the windows (a workspace without any as its card) and the
    /// new-workspace card, wrapping.
    fn overview_step_sel(&mut self, by: isize) {
        let (ids, shown) = self.overview_order();
        let mut items = sel_items(&ids, &shown);
        let n = items.len() as isize;
        let cur = items.iter().position(|s| *s == self.overview.sel).map_or(if by > 0 { -1 } else { n }, |i| i as isize);
        self.overview.sel = items.swap_remove((cur + by).rem_euclid(n) as usize);
    }

    /// Moves the highlight to the previous / next card: its first window, or the card itself (the
    /// new-workspace card is the last).
    fn overview_card_sel(&mut self, by: isize) {
        let (ids, shown) = self.overview_order();
        let card_of = |s: &Sel| match s {
            Sel::Win(a) => shown.iter().find(|w| w.address == *a).and_then(|w| ids.iter().position(|id| *id == w.ws)),
            Sel::Card(id) => ids.iter().position(|i| i == id),
            Sel::New => Some(ids.len()),
            Sel::None => None,
        };
        let c = card_of(&self.overview.sel).map_or(-1, |c| c as isize) + by;
        let next = match c {
            c if c < 0 || c > ids.len() as isize => None,
            c if c == ids.len() as isize => Some(Sel::New),
            c => {
                let id = ids[c as usize];
                Some(shown.iter().find(|w| w.ws == id).map_or(Sel::Card(id), |w| Sel::Win(w.address.clone())))
            }
        };
        if let Some(s) = next {
            self.overview.sel = s;
        }
    }

    /// Enter: focus the highlighted window, go to the highlighted workspace, or start describing a new one.
    fn overview_enter(&mut self) {
        match self.overview.sel.clone() {
            Sel::Win(a) => {
                self.close_overview();
                crate::navigate::go(&a);
            }
            Sel::Card(id) => self.overview_go(id),
            Sel::New => self.overview_describe(),
            Sel::None => {}
        }
    }

    /// Hands the sentence to the agent: it asks what it cannot infer, then proposes the complete
    /// workspace (the user accepts it in the shell).
    fn describe_workspace(&mut self, text: &str) {
        self.user_prompt(crate::newws::agent_prompt(i18n::t("overview_new_prefix"), text));
    }

    /// The press on a window ends: a drag drops it on the card under the pointer, a click focuses it.
    fn overview_release(&mut self) -> bool {
        let Some(d) = self.overview.drag.take() else { return false };
        if !d.moved && d.tile {
            self.overview_go(d.from);
            return true;
        }
        if !d.moved {
            self.close_overview();
            crate::navigate::go(&d.address);
            return true;
        }
        let o = &self.overview;
        let defined: Vec<i64> = self.ws.defs.iter().map(|d| d.index).collect();
        let ids = card_ids(&defined, &o.snap, self.ws.active.id);
        let lay = o.layout(ids.len());
        let hit = crate::tilews::card_at(&lay.cards, &ids, d.at, d.from);
        if d.tile {
            // A tile's block onto another card: the tile becomes that workspace's (tilews.rs).
            if let Some(to) = hit {
                let key = self.cells_key(d.from);
                self.move_tile_from(&d.address, Some(d.from), key, to);
            }
            return true;
        }
        if let Some(to) = hit {
            if let Some(e) = move_window(&d.address, to) {
                let o = &mut self.overview;
                // Moved here at once; the read after the dispatch puts it where Hyprland laid it out.
                if let Some(w) = o.snap.wins.iter_mut().find(|w| w.address == d.address) {
                    w.ws = to;
                }
                o.reread(vec![e]);
            }
        }
        true
    }

    /// The overview: the dimmed screen, the panel growing from under the bar, the cards and the key
    /// hints; a dragged window and a window's menu on top.
    fn render_overview(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let ids = self.overview_order().0;
        let o = &self.overview;
        let lay = o.layout(ids.len());
        let p = o.progress(lay.panel);
        // Opening: the content appears from 40% of the growth; closing: gone by a third of the collapse.
        let alpha = if self.overview.open { reveal(p) } else { conceal(1.0 - p) };
        // Zooming out, the panel closes in from the screen's edges as it appears; otherwise it grows solid.
        let shape = match (self.overview.open, self.overview.zooming) {
            (true, true) => motion::ramp(p, 0.0, 0.6),
            (true, false) => 1.0,
            // Zooming back in, it clears early so the scene shows through as the card grows.
            (false, true) => motion::ramp(p, 0.4, 1.0),
            (false, false) => melt(1.0 - p),
        };
        let shift = (1.0 - alpha) * REVEAL_SHIFT;
        let (x, y, w, h) = self.overview.panel.rect();
        let (tx, ty, _, _) = lay.panel;
        let glass = style::surface(style::Level::Panel, look().tier);

        let mut content = div().absolute().left(px(tx - x)).top(px(ty - y + shift)).size_full().opacity(alpha);
        // The zooming card is drawn over the panel, at its zoom rect.
        let zoom = self.overview.zoom.as_ref().and_then(|z| Some((z.id, z.rect.as_ref()?.rect())));
        let mut zoomed = None;
        for (i, id) in ids.iter().enumerate() {
            match zoom.filter(|z| z.0 == *id) {
                Some((_, r)) => zoomed = Some((*id, r, lay.cards[i])),
                None => content = content.child(self.overview_card(*id, lay.cards[i], lay.minis[i], lay.panel, cx)),
            }
        }
        if let Some(&card) = lay.cards.last() {
            self.sync_new_input(new_field_rows(card.3), cx);
            content = content.child(self.overview_new_card(rel(card, lay.panel), cx));
        }
        content = content.child(
            div()
                .absolute()
                .left(px(PAD))
                .right(px(PAD))
                .bottom(px(PAD - 6.0))
                .h(px(FOOT - 6.0))
                .flex()
                .items_center()
                .justify_center()
                .child(mono(10.0, style::faint(), i18n::t("overview_hint").sentence())),
        );

        let panel = div()
            .id("ov-panel")
            .absolute()
            .left(px(x))
            .top(px(y))
            .w(px(w))
            .h(px(h))
            .rounded(px(self.overview.panel.radius()))
            .bg(glass.fill_dense)
            .border_1()
            .border_color(glass.edge)
            .overflow_hidden()
            .opacity(shape)
            .child(div().absolute().top_0().left(px(16.0)).right(px(16.0)).h(px(1.0)).bg(glass.bevel_l))
            .when(alpha > 0.0, |d| d.child(content))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _e: &MouseDownEvent, _w, cx| {
                cx.stop_propagation();
                if this.overview.menu.close() {
                    cx.notify();
                }
            }));

        let scrim = div()
            .id("ov-scrim")
            .absolute()
            .size_full()
            .bg(with_alpha(style::scrim(), p))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _e: &MouseDownEvent, _w, cx| {
                cx.stop_propagation();
                this.close_overview();
                cx.notify();
            }))
            .on_mouse_down(MouseButton::Right, cx.listener(|this, _e: &MouseDownEvent, _w, cx| {
                cx.stop_propagation();
                this.close_overview();
                cx.notify();
            }));

        let mut root = div()
            .size_full()
            .relative()
            .child(scrim)
            .child(panel)
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _w, cx| {
                let (x, y) = (pixels(e.position.x), pixels(e.position.y));
                let Some(d) = this.overview.drag.as_mut() else { return };
                if e.pressed_button != Some(MouseButton::Left) {
                    if this.overview_release() {
                        cx.notify();
                    }
                    return;
                }
                d.at = (x, y);
                d.moved |= (x - d.start.0).hypot(y - d.start.1) >= DRAG_PX;
                if d.moved {
                    cx.notify();
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _e: &MouseUpEvent, _w, cx| {
                if this.overview_release() {
                    cx.notify();
                }
            }));
        if let Some((id, r, card)) = zoomed {
            // Clear at the screen (the scene itself shows through), opaque at its place.
            let (t, mini) = zoom_frame(r, card, self.overview.view);
            let screen = (0.0, 0.0, self.overview.view.0, self.overview.view.1);
            root = root.child(div().absolute().size_full().opacity(1.0 - t).child(self.overview_card(id, r, mini, screen, cx)));
        }
        if let Some(ghost) = self.overview_ghost() {
            root = root.child(ghost);
        }
        if let Some(menu) = self.overview_menu(cx) {
            root = root.child(menu);
        }
        root.into_any_element()
    }

    /// A workspace's card: its glyph, name and number over the blueprint of its tiles and windows.
    /// `card` and `mini` are on the surface; the card is drawn inside the panel at `panel`.
    fn overview_card(&self, id: i64, card: Rect, mini: Rect, panel: Rect, cx: &mut Context<Self>) -> AnyElement {
        let o = &self.overview;
        let def = self.ws.defs.iter().find(|d| d.index == id);
        let active = self.ws.active.id == Some(id);
        let selected = o.sel == Sel::Card(id);
        let wins: Vec<&Win> = o.snap.wins.iter().filter(|w| w.ws == id).collect();
        let ink = if active || selected { style::text() } else { style::muted() };
        // The glyph on a key of the workspace's plate hue (plain ink on a neutral one).
        let hue = def.and_then(|d| d.hue);
        let mark_ink = hue.map_or(ink, |p| p.ink());
        let mark = match (def.and_then(|d| mark_rows(&d.icon, &d.name)), usize::try_from(id).ok().filter(|i| (1..=9).contains(i))) {
            (Some(rows), _) => glyph(rows, rows, mark_ink, dim()).into_any_element(),
            (None, Some(n)) => glyph(DIGITS[n - 1], DIGITS[n - 1], mark_ink, dim()).into_any_element(),
            (None, None) => mono(11.0, mark_ink, id.to_string()).into_any_element(),
        };
        let mark = div().flex_none().size(px(MARK)).flex().items_center().justify_center().rounded(px(style::RADIUS_KEY)).when_some(hue, |d, p| d.bg(p.fill())).child(mark);
        let label = def.map_or_else(|| i18n::tf("overview_ws", id), |d| d.label().to_string());
        let (mx, my, mw, mh) = (mini.0 - card.0, mini.1 - card.1, mini.2, mini.3);
        let (cx0, cy0, cw, ch) = rel(card, panel);

        let mut body = div().absolute().left(px(mx)).top(px(my)).w(px(mw)).h(px(mh)).rounded(px(8.0)).bg(style::bg()).overflow_hidden();
        // The workspace's tiles as faint blocks where they sit on the desktop.
        let order: Vec<String> = self.canvas.order.iter().filter(|t| self.canvas.views.contains_key(*t)).cloned().collect();
        let tiles: Vec<(String, (u32, u32))> =
            visible(&order, |t| self.tile_ws(t), Some(id), &self.ws.defs).iter().filter_map(|t| self.canvas.views.get(*t).map(|v| ((*t).clone(), v.size))).collect();
        let sizes: Vec<(u32, u32)> = tiles.iter().map(|t| t.1).collect();
        // Nothing on it: one quiet line in the blueprint, not a blank slab.
        if sizes.is_empty() && wins.is_empty() {
            body = body.flex().items_center().justify_center().child(mono(10.0, style::faint(), i18n::t("overview_empty").to_string()));
        }
        let screen = o.snap.screen;
        for ((tile, _), b) in tiles.into_iter().zip(tile_blocks(&sizes, screen)) {
            let (bx, by, bw, bh) = scale_rect(b, screen, (0.0, 0.0, mw, mh));
            let dragging = o.drag.as_ref().is_some_and(|d| d.moved && d.tile && d.address == tile);
            let abs = (mini.0 + bx, mini.1 + by, bw, bh);
            body = body.child(
                div()
                    .id(gpui::SharedString::from(format!("ov-tile-{id}-{tile}")))
                    .absolute()
                    .left(px(bx))
                    .top(px(by))
                    .w(px(bw))
                    .h(px(bh))
                    .rounded(px(2.0))
                    .bg(style::tile())
                    .border_1()
                    .border_color(style::edge())
                    .when(dragging, |d| d.opacity(0.3))
                    // A press may drag the block to another card (overview_release); a click goes to the workspace.
                    .on_mouse_down(MouseButton::Left, cx.listener(move |this, e: &MouseDownEvent, _w, cx| {
                        cx.stop_propagation();
                        if this.overview.menu.close() {
                            cx.notify();
                            return;
                        }
                        let at = (pixels(e.position.x), pixels(e.position.y));
                        this.overview.drag = Some(Drag { address: tile.clone(), from: id, start: at, at, moved: false, rect: abs, tile: true });
                        cx.notify();
                    })),
            );
        }
        for w in &wins {
            let r = scale_rect(w.rect, screen, (0.0, 0.0, mw, mh));
            let dragging = o.drag.as_ref().is_some_and(|d| d.moved && !d.tile && d.address == w.address);
            body = body.child(self.overview_window(w, r, (mini.0, mini.1), dragging, cx));
        }

        div()
            .id(("ov-card", id as usize))
            .absolute()
            .left(px(cx0))
            .top(px(cy0))
            .w(px(cw))
            .h(px(ch))
            .rounded(px(14.0))
            .border_1()
            // A temporary workspace (no definition, as its bar cartridge): dashed.
            .when(def.is_none() && !self.ws.defs.is_empty(), |d| d.border_dashed())
            .border_color(if active || selected { style::text() } else { style::edge_lit() })
            .bg(if selected { style::card_hover() } else { style::card() })
            .hover(|s| s.bg(style::card_hover()))
            .cursor_pointer()
            .child(
                div()
                    .absolute()
                    .left(px(12.0))
                    .right(px(12.0))
                    .top_0()
                    .h(px(HEAD))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(mark)
                    .child(div().flex_1().min_w_0().truncate().child(mono(11.0, ink, label.sentence())))
                    .child(crate::bar::ui::count_chips(&[(os_ui::icons::Icon::AppWindow, wins.len())], style::faint())),
            )
            .child(body)
            .on_mouse_down(MouseButton::Left, cx.listener(move |this, _e: &MouseDownEvent, _w, cx| {
                cx.stop_propagation();
                if !this.overview.menu.close() {
                    this.overview_go(id);
                }
                cx.notify();
            }))
            .into_any_element()
    }
}

/// `r` relative to the panel's origin.
fn rel((x, y, w, h): Rect, (px0, py0, _, _): Rect) -> Rect {
    (x - px0, y - py0, w, h)
}

fn mono(size: f32, color: Rgba, text: String) -> gpui::Div {
    div().flex_none().whitespace_nowrap().font_family(style::mono()).text_size(px(size)).text_color(color).child(text)
}

fn with_alpha(c: Rgba, f: f32) -> Rgba {
    Rgba { a: c.a * f.clamp(0.0, 1.0), ..c }
}

/// A dock app's 7×7 dot icon at blueprint size (2 px dots).
fn mini_icon(bits: [u8; 7], on: Rgba) -> gpui::Div {
    div().flex_none().flex().flex_col().gap(px(1.0)).children(bits.into_iter().map(move |row| {
        div().flex().gap(px(1.0)).children((0..7).rev().map(move |b| div().size(px(2.0)).rounded_full().when(row & (1 << b) != 0, |d| d.bg(on))))
    }))
}

impl Shell {
    /// A window in a blueprint at `r` (inside the blueprint whose surface origin is `origin`): an outlined
    /// rect with the app's glyph and its title when there is room, and a 4-dot corner mark when pinned.
    fn overview_window(&self, w: &Win, r: Rect, origin: (f32, f32), dragging: bool, cx: &mut Context<Self>) -> AnyElement {
        let selected = self.overview.sel == Sel::Win(w.address.clone());
        let ink = if selected { style::text() } else { style::muted() };
        let (x, y, rw, rh) = r;
        let app = self.overview_app(&w.class);
        let icon = match APPS.iter().find(|a| !a.class.is_empty() && w.class.to_lowercase().contains(a.class)) {
            Some(a) => mini_icon(a.rows(), ink).into_any_element(),
            None => mono(9.0, ink, app.chars().next().map(|c| c.to_string()).unwrap_or_default().sentence()).into_any_element(),
        };
        let title = if w.title.trim().is_empty() { app } else { w.title.clone() };
        let pin_mark = div()
            .absolute()
            .top(px(4.0))
            .right(px(4.0))
            .w(px(5.0))
            .flex()
            .flex_wrap()
            .gap(px(1.0))
            .children((0..4).map(|_| div().size(px(2.0)).rounded_full().bg(style::text())));
        let (address, from) = (w.address.clone(), w.ws);
        let abs = (origin.0 + x, origin.1 + y, rw, rh);
        div()
            .id(gpui::SharedString::from(format!("ov-win-{}", w.address)))
            .absolute()
            .left(px(x))
            .top(px(y))
            .w(px(rw))
            .h(px(rh))
            .rounded(px(4.0))
            .border_1()
            .border_color(if selected { style::text() } else { with_alpha(style::muted(), 0.55) })
            .bg(if selected { style::key_hover() } else { style::key() })
            .hover(|s| s.bg(style::key_hover()))
            .overflow_hidden()
            .when(dragging, |d| d.opacity(0.3))
            .when(rw >= 26.0 && rh >= 18.0, |d| {
                d.child(
                    div()
                        .absolute()
                        .left(px(5.0))
                        .top(px(5.0))
                        .right(px(5.0))
                        .flex()
                        .items_center()
                        .gap(px(5.0))
                        .child(icon)
                        .when(rw >= 64.0, |d| d.child(div().flex_1().min_w_0().truncate().text_size(px(10.0)).text_color(ink).child(title))),
                )
            })
            .when(w.pinned, |d| d.child(pin_mark))
            .on_mouse_down(MouseButton::Left, cx.listener(move |this, e: &MouseDownEvent, _w, cx| {
                cx.stop_propagation();
                if this.overview.menu.close() {
                    cx.notify();
                    return;
                }
                let at = (pixels(e.position.x), pixels(e.position.y));
                this.overview.drag = Some(Drag { address: address.clone(), from, start: at, at, moved: false, rect: abs, tile: false });
                this.overview.sel = Sel::Win(address.clone());
                cx.notify();
            }))
            .on_mouse_down(MouseButton::Right, {
                let address = w.address.clone();
                cx.listener(move |this, e: &MouseDownEvent, _w, cx| {
                    cx.stop_propagation();
                    this.overview.menu.open((address.clone(), pixels(e.position.x), pixels(e.position.y)));
                    this.overview.sel = Sel::Win(address.clone());
                    cx.notify();
                })
            })
            .into_any_element()
    }

    /// The last card: a new workspace. Its type first (icon keys), then a sentence for the agent, a name
    /// for an empty one, or a template (newws.rs).
    fn overview_new_card(&self, (x, y, w, h): Rect, cx: &mut Context<Self>) -> AnyElement {
        use crate::newws::{Kind, Step};
        let o = &self.overview;
        let selected = o.sel == Sel::New || o.new_ws.is_some();
        let ink = if selected { style::text() } else { style::muted() };
        let plus: Rows = [0b0001000, 0b0001000, 0b0001000, 0b1111111, 0b0001000, 0b0001000, 0b0001000];
        let inner_w = (w - 32.0).max(0.0);
        let hint = |key: &'static str| mono(10.0, style::faint(), i18n::t(key).sentence());
        let body = match &o.new_ws {
            Some(Step::Pick { at }) => {
                let n = o.new_kinds.len().max(1) as f32;
                let key_w = ((inner_w - NEW_KEY_GAP * (n - 1.0)) / n).floor();
                let mut keys = div().flex().gap(px(NEW_KEY_GAP));
                for (i, k) in o.new_kinds.iter().copied().enumerate() {
                    let on = i == *at;
                    let rows = k.glyph();
                    keys = keys.child(
                        div()
                            .id(("nw-kind", i))
                            .w(px(key_w))
                            .h(px(NEW_KEY_H))
                            .flex_none()
                            .flex()
                            .flex_col()
                            .items_center()
                            .justify_center()
                            .gap(px(8.0))
                            .rounded(px(style::RADIUS_KEY))
                            .bg(if on { style::key_hover() } else { style::key() })
                            .hover(|s| s.bg(style::key_hover()))
                            .child(glyph(rows, rows, if on { style::text() } else { style::muted() }, dim()))
                            .child(div().max_w(px(key_w - 8.0)).truncate().text_size(px(12.0)).text_color(if on { style::text() } else { style::muted() }).child(i18n::t(k.label_key())))
                            .on_mouse_down(MouseButton::Left, cx.listener(move |this, _e: &MouseDownEvent, _w, cx| {
                                cx.stop_propagation();
                                this.overview.new_ws = Some(Step::Pick { at: i });
                                this.new_ws_key(Step::Pick { at: i }, "enter", None);
                                cx.notify();
                            })),
                    );
                }
                div().flex().flex_col().gap(px(10.0)).w_full().child(keys).child(hint("nw_pick_keys"))
            }
            Some(Step::Write { kind, .. }) => {
                let cue = crate::newws::cue(look().tier, look().reduce_motion);
                let tint = if *kind == Kind::Agent { style::agent() } else { style::text() };
                // os-ui's TextInput (sync_new_input): it wraps, grows a line at a time up to its rows and
                // then scrolls with the caret in view; the field grows with it.
                let input = o.new_input.as_ref().map(|(_, i)| i.clone());
                let field_h = new_field_h(input.as_ref().map_or(1, |i| i.read(cx).rows()));
                let field = div()
                    .relative()
                    .w(px(inner_w))
                    // As tall as the input's lines (it measures itself) and its padding.
                    .min_h(px(NEW_FIELD_H))
                    .px(px(12.0))
                    .py(px(NEW_FIELD_PAD_Y))
                    .overflow_hidden()
                    .rounded(px(style::RADIUS_KEY))
                    .bg(style::key())
                    .text_color(style::text())
                    .children(crate::newws::cue_layer(cue, o.cue_since, inner_w, field_h, tint, style::RADIUS_KEY))
                    .children(input)
                    // A click in the field stays in it (the card's own click would restart the flow).
                    .on_mouse_down(MouseButton::Left, |_e: &MouseDownEvent, _w, cx| cx.stop_propagation());
                div()
                    .flex()
                    .flex_col()
                    .gap(px(NEW_STEP_GAP))
                    .w_full()
                    .child(div().text_size(px(12.0)).text_color(style::muted()).child(i18n::t(kind.caption_key())))
                    .child(field)
                    .child(hint(if *kind == Kind::Agent { "overview_new_keys" } else { "nw_write_keys" }))
            }
            Some(Step::Templates { at }) => {
                let mut list = div().flex().flex_col().w_full();
                for (i, c) in o.templates.iter().enumerate().take(NEW_TEMPLATES) {
                    let on = i == *at;
                    let rows = crate::apps::glyph_rows(&c.icon).unwrap_or([0, 0, 0, 0b0001000, 0, 0, 0]);
                    let from = if c.origin == crate::bar::cartridge::Origin::Saved { "nw_saved" } else { "nw_suggested" };
                    list = list.child(
                        div()
                            .id(("nw-tpl", i))
                            .h(px(NEW_ROW_H))
                            .px(px(8.0))
                            .flex()
                            .items_center()
                            .gap(px(10.0))
                            .rounded(px(style::RADIUS_KEY))
                            .when(on, |d| d.bg(style::key_hover()))
                            .hover(|s| s.bg(style::key_hover()))
                            .child(glyph(rows, rows, if on { style::text() } else { style::muted() }, dim()))
                            .child(div().flex_1().min_w_0().truncate().text_size(px(13.0)).text_color(style::text()).child(c.label.clone()))
                            .child(div().flex_none().text_size(px(11.0)).text_color(style::faint()).child(i18n::t(from)))
                            .on_mouse_down(MouseButton::Left, cx.listener(move |this, _e: &MouseDownEvent, _w, cx| {
                                cx.stop_propagation();
                                this.new_ws_key(Step::Templates { at: i }, "enter", None);
                                cx.notify();
                            })),
                    );
                }
                div().flex().flex_col().gap(px(10.0)).w_full().child(div().text_size(px(12.0)).text_color(style::muted()).child(i18n::t("nw_template"))).child(list).child(hint("nw_tpl_keys"))
            }
            None => div()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(12.0))
                .child(glyph(plus, plus, ink, dim()))
                .child(div().text_size(px(13.0)).text_color(ink).child(i18n::t("overview_new"))),
        };
        div()
            .id("ov-new")
            .absolute()
            .left(px(x))
            .top(px(y))
            .w(px(w))
            .h(px(h))
            .p(px(16.0))
            .rounded(px(14.0))
            .border_1()
            .border_dashed()
            .border_color(if selected { style::text() } else { style::edge_lit() })
            .hover(|s| s.bg(style::card()))
            .cursor_pointer()
            .flex()
            .items_center()
            .justify_center()
            .child(body.revealed(&o.new_phase, Side::Bottom))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _e: &MouseDownEvent, _w, cx| {
                cx.stop_propagation();
                this.overview.menu.close();
                this.overview.sel = Sel::New;
                this.overview_describe();
                cx.notify();
            }))
            .into_any_element()
    }

    /// The window being dragged, under the pointer.
    fn overview_ghost(&self) -> Option<AnyElement> {
        let d = self.overview.drag.as_ref().filter(|d| d.moved)?;
        let (x, y, w, h) = d.rect;
        let (gx, gy) = (x + d.at.0 - d.start.0, y + d.at.1 - d.start.1);
        Some(div().absolute().left(px(gx)).top(px(gy)).w(px(w)).h(px(h)).rounded(px(4.0)).border_1().border_color(style::text()).bg(style::key_hover()).into_any_element())
    }

    /// A window's menu: pin it to every workspace (or unpin it), close it.
    fn overview_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (address, x, y) = self.overview.menu.get().cloned()?;
        let ph = self.overview.menu_phase;
        let w = self.overview.snap.wins.iter().find(|w| w.address == address)?;
        let (pinned, floating) = (w.pinned, w.floating);
        let glass = style::surface(style::Level::Popover, look().tier);
        let row = |id: &'static str, label: &'static str| {
            div().id(id).h(px(30.0)).px(px(12.0)).flex().items_center().rounded(px(8.0)).text_size(px(13.0)).cursor_pointer().hover(|s| s.bg(style::key_hover())).child(label)
        };
        let (a1, a2) = (address.clone(), address);
        let (vw, vh) = self.overview.view;
        let (mw, mh) = (240.0, 76.0);
        Some(
            div()
                .id("ov-menu")
                .absolute()
                .left(px(x.min(vw - mw - 8.0)))
                .top(px(y.min(vh - mh - 8.0)))
                // It grows from the pointer and tucks back there (os_ui::reveal).
                .revealed(&ph, Side::Top)
                .w(px(mw))
                .p(px(4.0))
                .flex()
                .flex_col()
                .rounded(px(12.0))
                .bg(glass.fill_dense)
                .border_1()
                .border_color(glass.edge)
                .child(row("ov-pin", i18n::t(if pinned { "overview_unpin" } else { "overview_pin" })).on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _e: &MouseDownEvent, _w, cx| {
                        cx.stop_propagation();
                        this.overview.menu.close();
                        if let Some(w) = this.overview.snap.wins.iter_mut().find(|w| w.address == a1) {
                            w.pinned = !w.pinned;
                        }
                        let d = pin_window(&a1, floating);
                        this.overview.reread(d);
                        cx.notify();
                    }),
                ))
                .child(row("ov-close", i18n::t("overview_close_window")).on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _e: &MouseDownEvent, _w, cx| {
                        cx.stop_propagation();
                        this.overview.menu.close();
                        if let Some(d) = close_window(&a2) {
                            this.overview.reread(vec![d]);
                        }
                        cx.notify();
                    }),
                ))
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_new_workspace_field_grows_a_few_lines_inside_its_card() {
        // One line is the field's old height: the step does not jump when it arrives.
        assert_eq!(new_field_h(1), NEW_FIELD_H);
        assert_eq!(new_field_h(0), NEW_FIELD_H);
        assert_eq!(new_field_h(3) - new_field_h(2), NEW_LINE_H);
        // The cards of a 1920x1080 overview hold the most lines; a small card one, never none.
        let lay = layout(1920.0, 1080.0, 4, 9.0 / 16.0);
        let card_h = lay.cards.last().unwrap().3;
        assert_eq!(new_field_rows(card_h), NEW_FIELD_ROWS);
        assert_eq!(new_field_rows(40.0), 1);
        // The caption, the grown field and the hint fit in every card that offers more than one line.
        for h in (60..400).step_by(7).map(|h| h as f32) {
            let rows = new_field_rows(h);
            if rows > 1 {
                let used = NEW_CAPTION_H + new_field_h(rows) + NEW_HINT_H + 2.0 * NEW_STEP_GAP + 32.0;
                assert!(used <= h, "{h}: {rows} rows need {used}");
            }
        }
    }

    fn win(address: &str, ws: i64, title: &str) -> Win {
        Win { address: address.into(), class: "os-terminal".into(), title: title.into(), ws, rect: (0.0, 0.0, 100.0, 100.0), floating: false, pinned: false, focus: 1 }
    }

    #[test]
    fn reads_windows_of_normal_workspaces_relative_to_their_monitor() {
        let monitors = json!([
            { "id": 0, "x": 0, "y": 0, "width": 1920, "height": 1080, "scale": 1.0, "focused": true },
            { "id": 1, "x": 1920, "y": 0, "width": 2560, "height": 1440, "scale": 2.0 }]);
        let clients = json!([
            { "address": "0xb", "class": "firefox", "title": "Docs", "workspace": { "id": 2 }, "monitor": 0, "at": [500, 80], "size": [900, 800], "floating": true, "pinned": true, "focusHistoryID": 0 },
            { "address": "0xa", "class": "os-terminal", "title": "sh", "workspace": { "id": 1 }, "monitor": 1, "at": [1940, 60], "size": [600, 400] },
            { "address": "0xc", "class": "os-scratch", "title": "sh", "workspace": { "id": -98, "name": "special:scratch" }, "monitor": 0, "at": [0, 0], "size": [1, 1] },
            { "address": "0xd", "class": "x", "title": "", "workspace": { "id": 1 }, "monitor": 0, "at": [0, 0], "size": [1, 1], "hidden": true },
            { "address": "0xe", "class": "x", "title": "", "workspace": { "id": 3 }, "monitor": 0, "at": [0, 0], "size": [1, 1], "mapped": false }]);
        let snap = parse(&clients, &monitors);
        assert_eq!(snap.screen, (1920.0, 1080.0));
        let addrs: Vec<&str> = snap.wins.iter().map(|w| w.address.as_str()).collect();
        assert_eq!(addrs, ["0xa", "0xb"], "special, hidden and unmapped windows are left out; by workspace");
        assert_eq!(snap.wins[0].rect, (20.0, 60.0, 600.0, 400.0), "relative to its own monitor");
        assert!(snap.wins[1].floating && snap.wins[1].pinned && snap.wins[1].focus == 0);
        assert_eq!(parse(&json!([]), &json!([])), Snap::default());
    }

    #[test]
    fn cards_are_intent_workspaces_and_those_in_use() {
        let snap = Snap { wins: vec![win("0x1", 5, "a"), win("0x2", 1, "b"), win("0x3", 5, "c")], ..Snap::default() };
        assert_eq!(card_ids(&[1, 2, 3], &snap, Some(7)), vec![1, 2, 3, 5, 7]);
        assert_eq!(card_ids(&[], &Snap::default(), None), Vec::<i64>::new());
    }

    #[test]
    fn digits_name_workspaces_one_to_nine() {
        for n in 1..=9 {
            assert_eq!(workspace_digit(&n.to_string()), Some(n));
            assert_eq!(workspace_digit(&format!("kp_{n}")), Some(n));
        }
        for k in ["0", "10", "a", "", "f1", "-1", "kp_0"] {
            assert_eq!(workspace_digit(k), None, "{k:?}");
        }
        assert_eq!(submap_dispatch(true), "hl.dsp.submap(\"os-wslist\")");
        assert_eq!(submap_dispatch(false), "hl.dsp.submap(\"reset\")");
    }

    #[test]
    fn the_list_has_no_filter_and_every_workspace_is_reachable_by_the_arrows() {
        // Workspace 2 has no window: the arrows stop on its card instead of skipping it.
        let (a, b, c) = (win("0xa", 1, "a"), win("0xb", 1, "b"), win("0xc", 3, "c"));
        let items = sel_items(&[1, 2, 3], &[&a, &b, &c]);
        assert_eq!(items, vec![Sel::Win("0xa".into()), Sel::Win("0xb".into()), Sel::Card(2), Sel::Win("0xc".into()), Sel::New]);
        assert_eq!(sel_items(&[], &[]), vec![Sel::New]);
        // No filter: typing is not the list's (a letter is no key of it), and its head is gone.
        let ov = Overview::new();
        assert!(!ov.open && !ov.submap);
        let src = include_str!("overview.rs");
        assert!(!src.contains(&["overview", "_filter"].concat()), "no filter line");
    }

    #[test]
    fn a_card_head_keeps_the_menus_padding_around_its_glyph() {
        assert_eq!(HEAD - MARK, 2.0 * MARK_PAD);
        assert!(MARK_PAD >= 6.0);
    }

    #[test]
    fn alt_w_opens_the_list_in_its_submap() {
        let binds = include_str!("../../../image/rootfs/etc/os/hypr/binds.lua");
        assert!(binds.contains("id = \"workspace.list\", keys = { \"ALT + W\" }"));
        assert!(binds.contains("hl.define_submap(\"os-wslist\""));
        assert!(binds.contains("list_end(\"go \" .. k)"));
        let ctl = include_str!("../../../image/rootfs/usr/bin/os-ctl");
        assert!(ctl.contains("/overview $2"));
    }

    #[test]
    fn only_plain_addresses_go_into_dispatches() {
        assert!(address_ok("0x55d0a1b2c3d4"));
        assert!(!address_ok("0x"));
        assert!(!address_ok("55d0"));
        assert!(!address_ok("0x55\" }) hl.exec_cmd(\"rm"));
        assert_eq!(move_window("0x1f", 4).as_deref(), Some("hl.dsp.window.move({ window = \"address:0x1f\", workspace = 4, follow = false })"));
        assert_eq!(move_window("bad", 4), None);
        assert_eq!(pin_window("0x1f", true).len(), 1, "a floating window pins at once");
        assert!(pin_window("0x1f", false)[0].contains("window.float"), "a tiled one floats first");
        assert!(pin_window("0x\"", false).is_empty());
    }

    #[test]
    fn layout_fits_the_screen_and_keeps_the_monitor_aspect() {
        for (vw, vh, n) in [(1920.0, 1080.0, 4), (1280.0, 800.0, 7), (3840.0, 2160.0, 2), (1024.0, 600.0, 12), (1920.0, 1080.0, 1)] {
            let l = layout(vw, vh, n, 1080.0 / 1920.0);
            assert_eq!((l.cards.len(), l.minis.len()), (n, n));
            let (px0, py0, pw, ph) = l.panel;
            assert!(px0 >= 0.0 && py0 >= 0.0 && px0 + pw <= vw + 0.5 && py0 + ph <= vh + 0.5, "{vw}x{vh} n={n}: panel {:?}", l.panel);
            for (c, m) in l.cards.iter().zip(&l.minis) {
                assert!(c.0 >= px0 && c.0 + c.2 <= px0 + pw + 0.5 && c.1 + c.3 <= py0 + ph + 0.5, "card inside the panel");
                assert!(c.2 <= CARD_MAX + 0.01);
                assert!((m.3 / m.2 - 1080.0 / 1920.0).abs() < 0.01, "blueprint keeps the monitor's shape");
            }
            for (a, b) in l.cards.iter().zip(l.cards.iter().skip(1)) {
                let apart = a.0 + a.2 <= b.0 + 0.01 || a.1 + a.3 <= b.1 + 0.01 || b.1 + b.3 <= a.1 + 0.01;
                assert!(apart, "cards never overlap");
            }
        }
        // Five cards share one row; six make rows of four and two, the short one centred.
        let l = layout(1920.0, 1080.0, 5, 0.5625);
        assert!(l.cards.iter().all(|c| c.1 == l.cards[0].1));
        let l = layout(1920.0, 1080.0, 6, 0.5625);
        assert!(l.cards[..4].iter().all(|c| c.1 == l.cards[0].1));
        assert!(l.cards[4].1 > l.cards[0].1 && l.cards[4].1 == l.cards[5].1);
        let mid = (l.cards[4].0 + l.cards[5].0 + l.cards[5].2) / 2.0;
        assert!((mid - (l.panel.0 + l.panel.2 / 2.0)).abs() < 0.5);
    }

    #[test]
    fn windows_and_tiles_scale_into_the_blueprint() {
        let mini = (100.0, 50.0, 192.0, 108.0);
        assert_eq!(scale_rect((960.0, 540.0, 960.0, 540.0), (1920.0, 1080.0), mini), (196.0, 104.0, 96.0, 54.0));
        // Tiny or off-screen windows stay visible inside the blueprint.
        let r = scale_rect((5000.0, -40.0, 1.0, 1.0), (1920.0, 1080.0), mini);
        assert!(r.0 + r.2 <= 292.01 && r.1 >= 50.0 && r.2 >= 6.0 && r.3 >= 6.0);
        // The desktop's grid: a 2x1 and two 1x1 tiles share the first row, a 4x2 tile starts the next.
        let screen = (1920.0, 1080.0);
        let (ax, ay, aw, ah) = desktop_area(screen);
        assert!(ax > 0.0 && ax + aw <= 1920.0 && ay + ah <= 1080.0);
        let blocks = tile_blocks(&[(2, 1), (1, 1), (1, 1), (4, 2)], screen);
        assert_eq!(blocks.len(), 4);
        assert_eq!((blocks[0].0, blocks[0].1, blocks[0].3), (ax, ay, ROW_H));
        assert!(blocks[1].1 == ay && blocks[2].1 == ay && blocks[2].0 > blocks[1].0);
        assert_eq!(blocks[3].1, ay + ROW_H + GAP_DESK);
        assert!(blocks.iter().all(|b| b.0 >= ax && b.0 + b.2 <= ax + aw + 0.01 && b.1 + b.3 <= ay + ah + 0.01));
        assert!(tile_blocks(&[(1, 1); 200], screen).len() < 200, "blocks past one screen are left out");
    }

    #[test]
    fn a_zooming_card_fills_the_screen_with_its_blueprint() {
        let card = (100.0, 200.0, 400.0, 260.0);
        let (t, mini) = zoom_frame(card, card, (1920.0, 1080.0));
        assert_eq!(t, 0.0);
        assert_eq!(mini, (100.0 + INSET, 200.0 + HEAD, 400.0 - 2.0 * INSET, 260.0 - HEAD - INSET), "at its place: as laid out");
        let screen = (0.0, 0.0, 1920.0, 1080.0);
        let (t, mini) = zoom_frame(screen, card, (1920.0, 1080.0));
        assert_eq!(t, 1.0);
        assert_eq!(mini, screen, "full screen: the blueprint lies over the real windows");
        let (t, _) = zoom_frame((50.0, 100.0, 1160.0, 670.0), card, (1920.0, 1080.0));
        assert!((t - 0.5).abs() < 1e-3);
    }
}
