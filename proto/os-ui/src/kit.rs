//! The app kit: the parts every app window is built from, so no app hand-rolls its toolbar again.
//! The reference is os-files (the owner's pick): its header, its tone ladder and its keys, here once
//! so every app reproduces them exactly.
//!
//! **The tone ladder** (all `style::` tokens, nothing hardcoded): the window body
//! (`chrome::window_fill`, L1) carries the header, the status bar and flat side columns; the working
//! content sits on a raised pane (`pane`: `style::card`, a 1 px seam, `style::RADIUS`); sunken things
//! (a picture, a text field being edited, a readout, a well of keys) are the desk (`style::bg`). A
//! latched key is a key cap (`style::key`) with the lit seam (`style::edge_lit`), the os-files header's
//! selected key. Colour is functional only: action orange for the one primary act, agent blue for the
//! agent, red for alarm and armed destruction; dot matrix only for live readouts.
//!
//! - **Title strip** (`title_strip`, `doc_name`, `app_name`, `quiet`, `window_keys`): os-files' header:
//!   the window focus dot, the document, a quiet status, then the caller's keys and the window keys.
//! - **Keys and clusters** (`Key`, `well`, `well_col`, `divider`, `text_key`): icon keys with their
//!   words and shortcut in the tooltip; momentary, latched, disabled, destructive and agent keys;
//!   wells group them in a row (a strip) or a column (a rail).
//! - **Inspector** (`panel_section`, `row`, `choice`, `stepper`, `meter`, `switch`, `swatches`): a
//!   side panel of sections divided by seams, each row a label column and a control.
//! - **Transport and status** (`status_bar`, `lcd`, `hint`, `zoom`): readouts in dot matrix on a
//!   sunken window, quiet key hints.
//! - **States** (`empty`, `loading`, `failed`): a dot glyph, a line, a hint and at most one action.
//! - **Sheets** (`sheet`, `keymap`): a focused surface over a scrim; the `?` key map.
//!
//! Every size comes from `m` (copied from os-files first: its 48 px header with 12 px padding and
//! 6 px gaps, 30 px keys at radius 9, 32 px crumb field at radius 10, 12 px body padding, 30 px status
//! bar; then Settings' segmented strip and 46×26 switch).
use std::cell::RefCell;
use std::rc::Rc;

use gpui::{
    canvas, div, fill, point, prelude::*, px, size, AnyElement, App, Bounds, ClickEvent, Div, ElementId, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Rgba, SharedString,
    Stateful, Window,
};

use crate::icons::{icon, tip_keys, Icon};
use crate::{chrome, dotmatrix, look, style};

/// The kit's measures. Each names the sibling it was taken from.
pub mod m {
    /// The title strip (os-monitor, os-view, os-cut and os-snap headers).
    pub const HEADER_H: f32 = 48.0;
    /// The status bar (the same apps' status line).
    pub const STATUS_H: f32 = 30.0;
    /// A loose key (the top bar's `KEY_H`, os-monitor's header key).
    pub const KEY: f32 = 30.0;
    /// A key inside a well (Settings' segment: `KEY_H - 4`).
    pub const WELL_KEY: f32 = 28.0;
    /// A small key (status bar, rows, chips).
    pub const KEY_SMALL: f32 = 24.0;
    /// The icon inside a key and inside a small key.
    pub const ICON: f32 = 16.0;
    pub const ICON_SMALL: f32 = 14.0;
    /// Between keys (the top bar's `KEY_GAP`); a well's inner padding (Settings' segmented strip).
    pub const KEY_GAP: f32 = 4.0;
    pub const WELL_PAD: f32 = 4.0;
    /// Corners: a loose key (os-monitor 9), a key in a well (Settings' segment 8), the well itself
    /// (8 + its padding: the corners stay concentric).
    pub const KEY_R: f32 = 9.0;
    pub const WELL_KEY_R: f32 = 8.0;
    pub const WELL_R: f32 = WELL_KEY_R + WELL_PAD;
    /// Between clusters on a strip.
    pub const CLUSTER_GAP: f32 = 12.0;
    /// A well's outer height (two pads, a key, the 1 px seam above and below).
    pub const WELL_H: f32 = WELL_KEY + WELL_PAD * 2.0 + 2.0;
    /// os-files' header: side padding (its `pad`), the gap between its items, the window focus dot.
    pub const STRIP_PX: f32 = 12.0;
    pub const STRIP_GAP: f32 = 6.0;
    pub const FOCUS_DOT: f32 = 6.0;
    /// os-files' crumb field (the document name in the strip): height and corner.
    pub const FIELD_H: f32 = 32.0;
    pub const FIELD_R: f32 = 10.0;
    /// os-files' body: padding around the panes and between them.
    pub const BODY_PAD: f32 = 12.0;
    /// os-files' status bar side padding (`pad + 4`) and gap.
    pub const STATUS_PX: f32 = 16.0;
    pub const STATUS_GAP: f32 = 14.0;
    /// Inspector: a section's padding (os-monitor's module), the row height (Settings' `KEY_H`), the
    /// label column.
    pub const SECTION_PAD: f32 = 14.0;
    pub const ROW_H: f32 = 32.0;
    pub const LABEL_W: f32 = 64.0;
    /// Settings' switch.
    pub const SWITCH_W: f32 = 46.0;
    pub const SWITCH_H: f32 = 26.0;
    /// A colour swatch.
    pub const SWATCH: f32 = 22.0;
    /// The sunken readout window's dot size (the timecode) and the small one (status readouts).
    pub const LCD_DOT: f32 = 2.0;
    pub const LCD_DOT_SMALL: f32 = 1.5;
}

/// Colours drawn onto a picture (a video frame, a screenshot), not onto the chrome: they mean what
/// the exported file will show, so they stay the same in every theme. Named here, once, so no app
/// hardcodes them.
pub mod picture {
    use gpui::Rgba;
    /// What a fade goes to.
    pub fn fade() -> Rgba {
        gpui::rgb(0x000000)
    }
    /// A burned-in title's ink.
    pub fn title() -> Rgba {
        gpui::rgb(0xffffff)
    }
    /// A framing guide over the picture (rule of thirds).
    pub fn guide() -> Rgba {
        gpui::rgba(0xffffff59)
    }
}

/// A theme's raised pane (`style::card`) as one opaque colour over the window body: what apps that
/// cannot draw glass (GTK, through os-theme's `raised` key) use for os-files' main pane.
pub fn solid_card(theme: look::Theme) -> u32 {
    let t = style::tokens_of(theme);
    if theme == look::Theme::Paper {
        return t.raised;
    }
    // The dark themes lift the panel with a thin white (`card`'s 0x08 alpha); blend it once.
    let a = 8.0 / 255.0;
    let ch = |shift: u32| {
        let v = ((t.panel >> shift) & 0xff) as f32;
        ((v + (255.0 - v) * a).round() as u32) << shift
    };
    ch(16) | ch(8) | ch(0)
}

/// Width of a well holding `n` keys in a row (or height of a rail holding `n`).
pub fn well_len(n: usize) -> f32 {
    if n == 0 {
        return 0.0;
    }
    n as f32 * m::WELL_KEY + (n - 1) as f32 * m::KEY_GAP + m::WELL_PAD * 2.0 + 2.0
}

/// Mono label at the label size (sentence case is the caller's text).
pub fn label(text: impl Into<SharedString>, color: Rgba) -> Div {
    div().font_family(style::mono()).text_size(px(style::size::LABEL)).text_color(color).child(text.into())
}

// ------------------------------------------------------------------ title strip

/// The title strip, os-files' header: the window's focus dot (ink while the window is active, faint
/// otherwise: a real state), then the caller's `doc_name` (or `app_name`), `quiet`, a `spacer`, its
/// keys and `window_keys`.
pub fn title_strip(focused: bool) -> Div {
    div()
        .h(px(m::HEADER_H))
        .flex_none()
        .px(px(m::STRIP_PX))
        .flex()
        .items_center()
        .gap(px(m::STRIP_GAP))
        .border_b_1()
        .border_color(style::edge())
        .child(focus_dot(focused))
}

/// os-files' focus dot.
pub fn focus_dot(focused: bool) -> Div {
    div().flex_none().size(px(m::FOCUS_DOT)).mr(px(4.0)).rounded_full().bg(if focused { style::text() } else { style::faint() })
}

/// The document's name in the title strip, set like os-files' crumbs: sans 13 in ink on the crumb
/// field's measures (the field shows the desk while hovered), an icon before it.
pub fn doc_name(ic: Icon, text: impl Into<SharedString>) -> Div {
    div()
        .min_w_0()
        .h(px(m::FIELD_H))
        .px(px(8.0))
        .flex()
        .items_center()
        .gap(px(8.0))
        .rounded(px(m::FIELD_R))
        .child(icon(ic, m::ICON_SMALL, style::muted()))
        .child(div().min_w_0().truncate().font_family(style::sans()).text_size(px(13.0)).text_color(style::text()).child(text.into()))
}

/// The app's name in the strip when there is no document yet (muted: it is not the content).
pub fn app_name(text: impl Into<SharedString>) -> Div {
    div().flex_none().px(px(8.0)).font_family(style::sans()).text_size(px(13.0)).text_color(style::muted()).child(text.into())
}

/// The raised pane that holds an app's working content (os-files' main pane).
pub fn pane() -> Div {
    div().relative().rounded(px(style::RADIUS)).bg(style::card()).border_1().border_color(style::edge())
}

/// A sunken field on the desk (a picture, a readout, a text being edited): os-files' editing crumb.
pub fn sunken() -> Div {
    div().relative().rounded(px(style::RADIUS)).bg(style::bg()).border_1().border_color(style::edge())
}

/// A quiet status beside the name (dimensions, a count, "edited").
pub fn quiet(text: impl Into<SharedString>) -> Div {
    label(text, style::faint()).flex_none().font_features(style::tabular())
}

pub fn spacer() -> Div {
    div().flex_1().min_w_0()
}

/// The window keys at the end of the strip.
pub fn window_keys() -> Div {
    div().flex_none().ml(px(m::STRIP_GAP)).child(chrome::window_controls())
}

// ------------------------------------------------------------------ keys

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    /// Ink.
    Plain,
    /// Destructive: red only while hovered (the red ledger).
    Danger,
    /// The agent's key: its glyph in the agent blue.
    Agent,
}

/// An icon key. Its words and shortcut are the tooltip. Build with `Key::new(..)`, set what applies,
/// then `.el()` and attach the handler.
pub struct Key {
    id: ElementId,
    icon: Icon,
    words: SharedString,
    keys: SharedString,
    enabled: bool,
    on: bool,
    tone: Tone,
    small: bool,
    in_well: bool,
}

/// What a key looks like in a state. `None` fill: the surface shows through; `edge`: its 1 px seam.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct KeyLook {
    pub fill: Option<Rgba>,
    pub edge: Option<Rgba>,
    pub ink: Rgba,
    pub pointer: bool,
}

/// The look of a key at rest, from its state: os-files' header key. Latched (the selected tool, a
/// toggle that is on) is a key cap with the lit seam and an ink glyph; inside a well the cap goes
/// without the seam (the well already has one). Disabled keys keep only a faint glyph.
pub fn key_look(enabled: bool, on: bool, tone: Tone, in_well: bool) -> KeyLook {
    if !enabled {
        return KeyLook { fill: None, edge: None, ink: style::faint(), pointer: false };
    }
    if on {
        let ink = if tone == Tone::Agent { style::agent() } else { style::text() };
        return KeyLook { fill: Some(style::key()), edge: (!in_well).then(style::edge_lit), ink, pointer: true };
    }
    let ink = match tone {
        Tone::Agent => style::agent(),
        _ => style::muted(),
    };
    KeyLook { fill: None, edge: None, ink, pointer: true }
}

impl Key {
    pub fn new(id: impl Into<ElementId>, icon: Icon, words: impl Into<SharedString>) -> Self {
        Key { id: id.into(), icon, words: words.into(), keys: SharedString::default(), enabled: true, on: false, tone: Tone::Plain, small: false, in_well: false }
    }
    /// The shortcut shown beside the words ("CTRL Z").
    pub fn keys(mut self, keys: impl Into<SharedString>) -> Self {
        self.keys = keys.into();
        self
    }
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }
    /// Latched: the selected tool, a toggle that is on.
    pub fn on(mut self, on: bool) -> Self {
        self.on = on;
        self
    }
    pub fn danger(mut self) -> Self {
        self.tone = Tone::Danger;
        self
    }
    pub fn agent(mut self) -> Self {
        self.tone = Tone::Agent;
        self
    }
    pub fn small(mut self) -> Self {
        self.small = true;
        self
    }
    /// Sized for a well (`well`, `well_col`).
    pub fn in_well(mut self) -> Self {
        self.in_well = true;
        self
    }

    pub fn el(self) -> Stateful<Div> {
        let (side, r, glyph) = if self.small {
            (m::KEY_SMALL, m::WELL_KEY_R - 2.0, m::ICON_SMALL)
        } else if self.in_well {
            (m::WELL_KEY, m::WELL_KEY_R, m::ICON)
        } else {
            (m::KEY, m::KEY_R, m::ICON)
        };
        let look = key_look(self.enabled, self.on, self.tone, self.in_well);
        let group: SharedString = SharedString::from(format!("kit-key-{:?}", self.id));
        let danger = self.tone == Tone::Danger && self.enabled && !self.on;
        let mut glyph_el = icon(self.icon, glyph, look.ink);
        if danger {
            glyph_el = glyph_el.group_hover(group.clone(), |s| s.text_color(style::red())); // red: DESTRUCTIVE, only while hovered
        }
        div()
            .id(self.id)
            .group(group)
            .flex_none()
            .size(px(side))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(r))
            .when_some(look.fill, |d, f| d.bg(f))
            .when_some(look.edge, |d, e| d.border_1().border_color(e))
            .when(look.pointer, |d| d.cursor_pointer().hover(|s| s.bg(style::key_hover())))
            .tooltip(tip_keys(self.words, self.keys))
            .child(glyph_el)
    }
}

/// A well: a recessed strip that holds a row of keys (`Key::in_well`) or segments.
pub fn well() -> Div {
    div()
        .flex_none()
        .flex()
        .items_center()
        .gap(px(m::KEY_GAP))
        .p(px(m::WELL_PAD))
        .rounded(px(m::WELL_R))
        .bg(style::bg())
        .border_1()
        .border_color(style::edge())
}

/// A well standing up: the tool rail.
pub fn well_col() -> Div {
    well().flex_col()
}

/// A seam between loose clusters on a strip.
pub fn divider() -> Div {
    div().flex_none().w(px(1.0)).h(px(18.0)).mx(px(m::KEY_GAP)).bg(style::edge())
}

/// A row of loose keys (momentary actions: undo, redo, share).
pub fn cluster() -> Div {
    div().flex_none().flex().items_center().gap(px(m::KEY_GAP))
}

/// A key with words: `primary` takes the action fill (the one main act of a surface: Export, Open).
pub fn text_key(id: impl Into<ElementId>, ic: Option<Icon>, text: impl Into<SharedString>, primary: bool) -> Stateful<Div> {
    let ink = if primary { style::accent_ink() } else { style::text() };
    div()
        .id(id.into())
        .flex_none()
        .h(px(m::KEY))
        .px(px(12.0))
        .flex()
        .items_center()
        .gap(px(8.0))
        .rounded(px(m::KEY_R))
        .cursor_pointer()
        .font_family(style::sans())
        .text_size(px(style::size::SMALL + 1.0))
        .text_color(ink)
        .when(primary, |d| d.bg(style::accent()).font_weight(gpui::FontWeight::MEDIUM))
        .when(!primary, |d| d.bg(style::key()).hover(|s| s.bg(style::key_hover())))
        .children(ic.map(|i| icon(i, m::ICON_SMALL, ink)))
        .child(text.into())
}

// ------------------------------------------------------------------ inspector

/// A side panel (an inspector): a raised pane holding a column of sections divided by seams.
pub fn side_panel(id: impl Into<ElementId>, w: f32) -> Stateful<Div> {
    pane().id(id.into()).flex_none().w(px(w)).h_full().overflow_y_scroll().flex().flex_col()
}

/// A section of a panel: its head (icon, title, a value or keys on the right), then its rows. `lit`:
/// the section the current tool works in (its title in ink, the others muted).
pub fn panel_section(ic: Icon, title: impl Into<SharedString>, right: Option<AnyElement>, lit: bool) -> Div {
    let ink = if lit { style::text() } else { style::muted() };
    div()
        .flex_none()
        .px(px(m::SECTION_PAD))
        .pt(px(m::SECTION_PAD - 2.0))
        .pb(px(m::SECTION_PAD))
        .flex()
        .flex_col()
        .gap(px(8.0))
        .border_b_1()
        .border_color(style::edge())
        .child(
            div()
                .h(px(m::KEY_SMALL))
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(icon(ic, m::ICON_SMALL, ink))
                .child(div().flex_1().min_w_0().truncate().font_family(style::sans()).text_size(px(style::size::SMALL + 1.0)).text_color(ink).child(title.into()))
                .children(right),
        )
}

/// A value at the right of a section head: tabular mono.
pub fn head_value(text: impl Into<SharedString>) -> AnyElement {
    label(text, style::text()).font_features(style::tabular()).into_any_element()
}

/// A labelled row: the label column, then the control filling the rest.
pub fn row(text: impl Into<SharedString>, control: impl IntoElement) -> Div {
    div()
        .min_h(px(m::ROW_H))
        .flex()
        .items_center()
        .gap(px(10.0))
        .child(label(text, style::faint()).w(px(m::LABEL_W)).flex_none())
        .child(div().flex_1().min_w_0().flex().items_center().child(control))
}

/// One segment of a `choice`: words, or an icon with its words as the tooltip.
#[derive(Clone)]
pub enum Seg {
    Text(SharedString),
    Icon(Icon, SharedString),
}

/// A segmented choice in a well: segments share the width, the picked one is latched.
pub fn choice(id: &str, segs: Vec<Seg>, picked: Option<usize>, enabled: bool, on_pick: impl Fn(&usize, &mut Window, &mut App) + 'static) -> Div {
    let on_pick = Rc::new(on_pick);
    well().w_full().children(segs.into_iter().enumerate().map(|(i, seg)| {
        let on = picked == Some(i);
        let look = key_look(enabled, on, Tone::Plain, true);
        let pick = on_pick.clone();
        let el = div()
            .id(SharedString::from(format!("{id}-{i}")))
            .flex_1()
            .min_w_0()
            .h(px(m::WELL_KEY))
            .px(px(4.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(m::WELL_KEY_R))
            .font_family(style::mono())
            .text_size(px(11.0))
            .text_color(look.ink)
            .when_some(look.fill, |d, f| d.bg(f))
            .when(enabled && !on, |d| d.cursor_pointer().text_color(style::muted()).hover(|s| s.bg(style::key()).text_color(style::text())))
            .when(enabled, |d| d.on_click(move |_e: &ClickEvent, w, cx| pick(&i, w, cx)));
        match seg {
            Seg::Text(t) => el.child(div().truncate().child(t)).into_any_element(),
            Seg::Icon(ic, words) => el.tooltip(tip_keys(words, "")).child(icon(ic, m::ICON_SMALL, look.ink)).into_any_element(),
        }
    }))
}

/// A stepper: − value +, in a well. `on_step` gets −1 or +1.
pub fn stepper(id: &str, value: impl Into<SharedString>, can_dec: bool, can_inc: bool, on_step: impl Fn(&i32, &mut Window, &mut App) + 'static) -> Div {
    let on_step = Rc::new(on_step);
    let (a, b) = (on_step.clone(), on_step);
    well()
        .w_full()
        .child(
            Key::new(SharedString::from(format!("{id}-dec")), Icon::Minus, "−")
                .in_well()
                .enabled(can_dec)
                .el()
                .when(can_dec, |d| d.on_click(move |_e: &ClickEvent, w, cx| a(&-1, w, cx))),
        )
        .child(div().flex_1().min_w_0().flex().justify_center().child(label(value, style::text()).text_size(px(12.0)).font_features(style::tabular())))
        .child(
            Key::new(SharedString::from(format!("{id}-inc")), Icon::Plus, "+")
                .in_well()
                .enabled(can_inc)
                .el()
                .when(can_inc, |d| d.on_click(move |_e: &ClickEvent, w, cx| b(&1, w, cx))),
        )
}

thread_local! {
    /// The meter being dragged (its id), so a drag that leaves it keeps steering it.
    static METER_DRAG: RefCell<Option<SharedString>> = const { RefCell::new(None) };
}

/// The step a pointer at `x` (0..w) picks on a meter of `steps` steps (0..=steps-1).
pub fn meter_step(x: f32, w: f32, steps: usize) -> usize {
    if steps < 2 || w <= 0.0 {
        return 0;
    }
    let f = (x / w).clamp(0.0, 1.0);
    ((f * (steps - 1) as f32).round() as usize).min(steps - 1)
}

/// A meter slider: a bank of `steps` bars lit up to the value, the value's bar in the action colour
/// (the thing being set), its readout at the right. Click or drag anywhere on it; `on_change` gets the
/// step (0..steps). Drawn on a well so it reads as a control, not a chart.
pub fn meter(id: &str, step: usize, steps: usize, readout: impl Into<SharedString>, enabled: bool, on_change: impl Fn(&usize, &mut Window, &mut App) + 'static) -> Div {
    let id: SharedString = SharedString::from(id.to_string());
    let bounds: Rc<RefCell<Bounds<Pixels>>> = Rc::new(RefCell::new(Bounds::default()));
    let on_change = Rc::new(on_change);
    let steps = steps.max(2);
    let step = step.min(steps - 1);
    let (lit, off, hot) = (if enabled { style::muted() } else { style::faint() }, style::dot_off(), if enabled { style::accent() } else { style::faint() });
    let seen = bounds.clone();
    let (id_down, id_paint) = (id.clone(), id.clone());
    let (b_down, b_paint) = (bounds.clone(), bounds.clone());
    let (ch_down, ch_paint) = (on_change.clone(), on_change.clone());
    let track = canvas(
        move |b, _, _| *seen.borrow_mut() = b,
        move |b, (), window, _| {
            let w = f32::from(b.size.width);
            let h = f32::from(b.size.height);
            let pitch = w / steps as f32;
            let bar = (pitch * 0.42).clamp(2.0, 4.0);
            for k in 0..steps {
                let x = f32::from(b.origin.x) + pitch * k as f32 + (pitch - bar) / 2.0;
                let (ink, bh) = if k == step { (hot, h) } else if k < step { (lit, h * 0.62) } else { (off, h * 0.62) };
                let y = f32::from(b.origin.y) + (h - bh) / 2.0;
                window.paint_quad(fill(Bounds::new(point(px(x), px(y)), size(px(bar), px(bh))), ink).corner_radii(px(1.0)));
            }
            if enabled {
                // While this meter is held, the pointer steers it anywhere in the window.
                let (id_m, b_m, ch_m) = (id_paint.clone(), b_paint.clone(), ch_paint.clone());
                window.on_mouse_event(move |e: &MouseMoveEvent, phase, window, cx| {
                    if phase != gpui::DispatchPhase::Bubble || e.pressed_button != Some(MouseButton::Left) {
                        return;
                    }
                    if METER_DRAG.with(|d| d.borrow().as_ref() == Some(&id_m)) {
                        let b = *b_m.borrow();
                        let k = meter_step(f32::from(e.position.x - b.origin.x), f32::from(b.size.width), steps);
                        ch_m(&k, window, cx);
                    }
                });
                window.on_mouse_event(move |_e: &MouseUpEvent, _phase, _w, _cx| {
                    METER_DRAG.with(|d| d.borrow_mut().take());
                });
            }
        },
    )
    .flex_1()
    .h(px(14.0));
    div()
        .w_full()
        .flex()
        .items_center()
        .gap(px(10.0))
        .child(
            div()
                .id(SharedString::from(format!("{id}-meter")))
                .flex_1()
                .min_w_0()
                .h(px(m::WELL_KEY))
                .px(px(8.0))
                .flex()
                .items_center()
                .rounded(px(m::WELL_KEY_R))
                .bg(style::bg())
                .border_1()
                .border_color(style::edge())
                .when(enabled, |d| d.cursor_pointer())
                .child(track)
                .when(enabled, |d| {
                    d.on_mouse_down(MouseButton::Left, move |e: &MouseDownEvent, window, cx| {
                        METER_DRAG.with(|d| *d.borrow_mut() = Some(id_down.clone()));
                        let b = *b_down.borrow();
                        let k = meter_step(f32::from(e.position.x - b.origin.x), f32::from(b.size.width), steps);
                        ch_down(&k, window, cx);
                    })
                }),
        )
        .child(label(readout, if enabled { style::text() } else { style::faint() }).w(px(44.0)).flex_none().flex().justify_end().font_features(style::tabular()))
}

/// Settings' switch: a recessed track and a square knob; on is the action colour.
pub fn switch(id: impl Into<ElementId>, on: bool) -> Stateful<Div> {
    div()
        .id(id.into())
        .w(px(m::SWITCH_W))
        .h(px(m::SWITCH_H))
        .flex_none()
        .flex()
        .items_center()
        .px(px(3.0))
        .rounded(px(9.0))
        .border_1()
        .cursor_pointer()
        .when(on, |d| d.bg(style::accent()).border_color(style::accent()).justify_end())
        .when(!on, |d| d.bg(style::bg()).border_color(style::cap()).justify_start().hover(|s| s.border_color(style::edge_lit())))
        .child(div().w(px(18.0)).h(px(18.0)).rounded(px(4.0)).bg(if on { style::accent_ink() } else { style::key_hover() }))
}

/// Colour swatches (the functional palette an app offers: ink, action, agent, alert). The picked one
/// sits on a key cap; `on_pick` gets its index.
/// A loose colour key (a rail's ink): the colour as its glyph, latched like a `Key`.
pub fn swatch_key(id: impl Into<ElementId>, color: Rgba, words: impl Into<SharedString>, keys: impl Into<SharedString>, on: bool) -> Stateful<Div> {
    let look = key_look(true, on, Tone::Plain, false);
    div()
        .id(id.into())
        .flex_none()
        .size(px(m::KEY))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(m::KEY_R))
        .cursor_pointer()
        .when_some(look.fill, |d, f| d.bg(f))
        .when_some(look.edge, |d, e| d.border_1().border_color(e))
        .hover(|s| s.bg(style::key_hover()))
        .tooltip(tip_keys(words.into(), keys.into()))
        .child(div().size(px(if on { 14.0 } else { 12.0 })).rounded(px(if on { 4.0 } else { 3.0 })).bg(color))
}

pub fn swatches(id: &str, colors: Vec<(Rgba, SharedString, SharedString)>, picked: usize, on_pick: impl Fn(&usize, &mut Window, &mut App) + 'static) -> Div {
    let on_pick = Rc::new(on_pick);
    well().children(colors.into_iter().enumerate().map(|(i, (c, words, keys))| {
        let on = i == picked;
        let pick = on_pick.clone();
        div()
            .id(SharedString::from(format!("{id}-{i}")))
            .flex_none()
            .size(px(m::WELL_KEY))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(m::WELL_KEY_R))
            .cursor_pointer()
            .when(on, |d| d.bg(style::key()))
            .when(!on, |d| d.hover(|s| s.bg(style::key_hover())))
            .tooltip(tip_keys(words, keys))
            .child(div().size(px(if on { 16.0 } else { 12.0 })).rounded(px(if on { 4.0 } else { 3.0 })).bg(c))
            .on_click(move |_e: &ClickEvent, w, cx| pick(&i, w, cx))
    }))
}

// ------------------------------------------------------------------ transport and status

/// The status bar along the window's foot.
pub fn status_bar() -> Div {
    div().h(px(m::STATUS_H)).flex_none().px(px(m::STATUS_PX)).flex().items_center().gap(px(m::STATUS_GAP)).overflow_hidden().border_t_1().border_color(style::edge())
}

/// A live readout on a sunken window (the timecode): dot matrix when it can be, tabular mono else.
pub fn lcd(text: &str, dot: f32, live: bool) -> Div {
    let ink = if live { style::text() } else { style::faint() };
    let body: AnyElement = if dotmatrix::supports(text) {
        dotmatrix::dot_text(text, dot, ink, style::dot_off())
    } else {
        div().font_family(style::mono()).text_size(px(dot * 7.0)).text_color(ink).font_features(style::tabular()).child(text.to_string()).into_any_element()
    };
    div().flex_none().h(px(m::WELL_H)).px(px(12.0)).flex().items_center().rounded(px(m::WELL_R)).bg(style::bg()).border_1().border_color(style::edge()).child(body)
}

/// A key hint: a small keycap and its words, both quiet.
pub fn hint(keys: impl Into<SharedString>, words: impl Into<SharedString>) -> Div {
    div().flex_none().flex().items_center().gap(px(6.0)).child(keycap(keys)).child(label(words, style::faint()))
}

/// A small keycap legend (the Island's).
pub fn keycap(keys: impl Into<SharedString>) -> Div {
    div()
        .flex_none()
        .h(px(18.0))
        .min_w(px(20.0))
        .px(px(5.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(style::RADIUS_KEY_SMALL))
        .bg(style::key())
        .border_1()
        .border_color(style::edge())
        .font_family(style::mono())
        .text_size(px(9.0))
        .text_color(style::muted())
        .child(keys.into())
}

/// A zoom control for a strip or status bar: − level +, small keys; `on_step` gets −1, +1, or 0 for
/// the level itself (fit). `words`: the tooltips of zoom out, fit and zoom in (the app's language).
pub fn zoom(id: &str, level: impl Into<SharedString>, can_out: bool, can_in: bool, words: [&'static str; 3], on_step: impl Fn(&i32, &mut Window, &mut App) + 'static) -> Div {
    let on_step = Rc::new(on_step);
    let [w_out, w_fit, w_in] = words;
    let (a, b, c) = (on_step.clone(), on_step.clone(), on_step);
    cluster()
        .gap(px(2.0))
        .child(Key::new(SharedString::from(format!("{id}-out")), Icon::ZoomOut, w_out).keys("−").small().enabled(can_out).el().when(can_out, |d| d.on_click(move |_e: &ClickEvent, w, cx| a(&-1, w, cx))))
        .child(
            div()
                .id(SharedString::from(format!("{id}-fit")))
                .h(px(m::KEY_SMALL))
                .min_w(px(40.0))
                .px(px(4.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(m::WELL_KEY_R - 2.0))
                .cursor_pointer()
                .hover(|s| s.bg(style::key_hover()))
                .tooltip(tip_keys(w_fit, "0"))
                .child(label(level, style::muted()).font_features(style::tabular()))
                .on_click(move |_e: &ClickEvent, w, cx| c(&0, w, cx)),
        )
        .child(Key::new(SharedString::from(format!("{id}-in")), Icon::ZoomIn, w_in).keys("+").small().enabled(can_in).el().when(can_in, |d| d.on_click(move |_e: &ClickEvent, w, cx| b(&1, w, cx))))
}

/// A progress meter: a row of dots lit up to `p` (0..1), live in the action colour.
pub fn progress_dots(p: f32, n: usize) -> Div {
    let lit = progress_lit(p, n);
    div().flex().items_center().gap(px(3.0)).children((0..n).map(move |i| div().size(px(4.0)).rounded_full().bg(if i < lit { style::accent() } else { style::dot_off() })))
}

/// How many of `n` progress dots are lit at `p`.
pub fn progress_lit(p: f32, n: usize) -> usize {
    ((p.clamp(0.0, 1.0) * n as f32).floor() as usize).min(n)
}

// ------------------------------------------------------------------ states

/// A dot glyph that marks a state: the app's glyph for empty, the alert for failed.
pub const ALERT: [u16; 9] = [0b000111000, 0b001111100, 0b001111100, 0b001111100, 0b000111000, 0b000111000, 0b000000000, 0b000111000, 0b000111000];

/// The empty state: the glyph, one line, a hint, at most one action (the caller's key).
pub fn empty(glyph: [u16; 9], title: impl Into<SharedString>, hint_text: impl Into<SharedString>, action: Option<AnyElement>) -> Div {
    state_block(dotmatrix::dot_icon(glyph, 5.0, style::muted(), style::dot_off()), title.into(), hint_text.into(), style::text(), action)
}

/// The failed state: the alert glyph in red (it needs you), what went wrong, one way out.
pub fn failed(title: impl Into<SharedString>, detail: impl Into<SharedString>, action: Option<AnyElement>) -> Div {
    state_block(dotmatrix::dot_icon(ALERT, 4.0, style::red(), style::dot_off()), title.into(), detail.into(), style::text(), action) // red: NEEDS-YOU
}

/// Lit dot of the loading row at time `t` seconds (0..n).
pub fn loading_phase(t: f32, n: usize) -> usize {
    ((t * 6.0).floor() as usize) % n.max(1)
}

/// The loading state: a row of dots, one lit walking along (still on reduce motion and on Lean, which
/// draw no frames for it), and a line.
pub fn loading(title: impl Into<SharedString>, window: &mut Window) -> Div {
    let mode = crate::motion::mode();
    let n = 7;
    let lit = if mode.reduce || mode.lean {
        n / 2
    } else {
        window.request_animation_frame();
        loading_phase(start().elapsed().as_secs_f32(), n)
    };
    let row = div().flex().items_center().gap(px(5.0)).children((0..n).map(move |i| div().size(px(5.0)).rounded_full().bg(if i == lit { style::text() } else { style::dot_off() })));
    state_block(row.into_any_element(), title.into(), SharedString::default(), style::muted(), None)
}

fn start() -> std::time::Instant {
    static T: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    *T.get_or_init(std::time::Instant::now)
}

fn state_block(glyph: AnyElement, title: SharedString, hint_text: SharedString, ink: Rgba, action: Option<AnyElement>) -> Div {
    div()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(12.0))
        .child(glyph)
        .child(div().mt(px(6.0)).font_family(style::sans()).text_size(px(style::size::BODY + 1.0)).text_color(ink).child(title))
        .when(!hint_text.is_empty(), |d| d.child(div().max_w(px(420.0)).text_center().font_family(style::sans()).text_size(px(style::size::SMALL)).text_color(style::muted()).child(hint_text)))
        .children(action.map(|a| div().mt(px(8.0)).child(a)))
}

// ------------------------------------------------------------------ sheets

/// A focused sheet over a scrim: the scrim fades with `p` (0..1, a Presence) and the sheet rises a
/// few px into place. The caller fills it and closes it on the scrim's click.
pub fn sheet(id: impl Into<ElementId>, w: f32, p: f32) -> (Stateful<Div>, Div) {
    let g = style::surface(style::Level::Popover, look::look().tier);
    let p = p.clamp(0.0, 1.2);
    let scrim = div().id(id.into()).absolute().inset_0().flex().items_center().justify_center().bg(style::scrim_at(p.min(1.0))).occlude();
    let body = div()
        .w(px(w))
        .mt(px((1.0 - p.min(1.0)) * 12.0))
        .opacity(p.min(1.0))
        .flex()
        .flex_col()
        .rounded(px(style::RADIUS_PANEL))
        .bg(g.fill)
        .border_1()
        .border_color(g.edge_lit)
        .when_some(style::shadow_island(look::look().tier), |d, s| d.shadow(vec![gpui::BoxShadow { color: style::shadow_color(s.alpha), offset: point(px(s.x), px(s.y)), blur_radius: px(s.blur), spread_radius: px(0.0), inset: false }]))
        .on_mouse_down(MouseButton::Left, |_e, _w, cx| cx.stop_propagation());
    (scrim, body)
}

/// A sheet's head: the title, and a close key.
pub fn sheet_head(title: impl Into<SharedString>, close_words: impl Into<SharedString>, close: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Div {
    div()
        .h(px(m::HEADER_H))
        .flex_none()
        .pl(px(m::SECTION_PAD + 4.0))
        .pr(px(m::SECTION_PAD - 4.0))
        .flex()
        .items_center()
        .border_b_1()
        .border_color(style::edge())
        .child(div().flex_1().font_family(style::sans()).text_size(px(style::size::BODY)).font_weight(gpui::FontWeight::MEDIUM).text_color(style::text()).child(title.into()))
        .child(Key::new("sheet-close", Icon::Close, close_words).keys("ESC").el().on_click(close))
}

/// The key map (the `?` sheet's body): groups of (keys, words) in two columns.
pub fn keymap(groups: &[(&str, &[(&str, &str)])]) -> Div {
    let col = |gs: &[(&str, &[(&str, &str)])]| {
        div().flex_1().min_w_0().flex().flex_col().gap(px(18.0)).children(gs.iter().map(|(title, rows)| {
            div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(div().pb(px(2.0)).font_family(style::sans()).text_size(px(style::size::SMALL)).text_color(style::muted()).child(SharedString::from(title.to_string())))
                .children(rows.iter().map(|(k, w)| {
                    div()
                        .h(px(22.0))
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .child(div().w(px(96.0)).flex_none().flex().gap(px(3.0)).children(k.split(' ').map(|part| keycap(part.to_string()))))
                        .child(div().min_w_0().truncate().font_family(style::sans()).text_size(px(style::size::SMALL)).text_color(style::text()).child(SharedString::from(w.to_string())))
                }))
        }))
    };
    let half = groups.len().div_ceil(2);
    div().p(px(m::SECTION_PAD + 4.0)).flex().gap(px(24.0)).child(col(&groups[..half])).child(col(&groups[half..]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wells_are_concentric_and_fit_the_strip() {
        assert_eq!(m::WELL_R, m::WELL_KEY_R + m::WELL_PAD);
        assert!(m::WELL_H < m::HEADER_H, "a well fits the title strip");
        assert_eq!(m::WELL_H, 38.0);
        assert_eq!(well_len(0), 0.0);
        assert_eq!(well_len(1), 38.0);
        // Seven tools: 7 keys, 6 gaps, the pads and the seams.
        assert_eq!(well_len(7), 7.0 * 28.0 + 6.0 * 4.0 + 10.0);
    }

    #[test]
    fn meter_steps_from_the_pointer() {
        assert_eq!(meter_step(0.0, 100.0, 11), 0);
        assert_eq!(meter_step(100.0, 100.0, 11), 10);
        assert_eq!(meter_step(50.0, 100.0, 11), 5);
        assert_eq!(meter_step(-20.0, 100.0, 11), 0);
        assert_eq!(meter_step(500.0, 100.0, 11), 10);
        assert_eq!(meter_step(44.0, 100.0, 11), 4);
        assert_eq!(meter_step(10.0, 0.0, 11), 0);
        assert_eq!(meter_step(10.0, 100.0, 1), 0);
    }

    #[test]
    fn progress_and_loading() {
        assert_eq!(progress_lit(0.0, 20), 0);
        assert_eq!(progress_lit(0.5, 20), 10);
        assert_eq!(progress_lit(1.0, 20), 20);
        assert_eq!(progress_lit(3.0, 20), 20);
        assert_eq!(progress_lit(-1.0, 20), 0);
        assert_eq!(loading_phase(0.0, 7), 0);
        assert_eq!(loading_phase(0.5, 7), 3);
        assert_eq!(loading_phase(10.0, 7), 60 % 7);
        assert_eq!(loading_phase(1.0, 0), 0);
    }

    #[test]
    fn latched_keys_are_os_files_caps_and_disabled_keys_go_quiet() {
        let rest = key_look(true, false, Tone::Plain, false);
        assert_eq!((rest.fill, rest.edge), (None, None));
        assert_eq!(rest.ink, style::muted());
        // os-files' selected header key: a cap with the lit seam, ink glyph.
        let on = key_look(true, true, Tone::Plain, false);
        assert_eq!((on.fill, on.edge, on.ink), (Some(style::key()), Some(style::edge_lit()), style::text()));
        // In a well the cap drops its seam (no border in a border).
        assert_eq!(key_look(true, true, Tone::Plain, true).edge, None);
        let off = key_look(false, true, Tone::Plain, false);
        assert_eq!((off.fill, off.ink, off.pointer), (None, style::faint(), false));
        assert_eq!(key_look(true, false, Tone::Agent, false).ink, style::agent());
        // Danger is red only on hover: at rest it is ink like the others.
        assert_eq!(key_look(true, false, Tone::Danger, false).ink, style::muted());
    }

    #[test]
    fn solid_cards_sit_between_the_window_and_the_keys() {
        assert_eq!(solid_card(look::Theme::Paper), style::PAPER.raised);
        // Graphite: the panel lifted by 8/255 of white, still darker than a key cap.
        let g = solid_card(look::Theme::Graphite);
        assert_eq!(g, 0x262624);
        assert!(g > style::GRAPHITE.panel && g < style::GRAPHITE.well);
    }

    #[test]
    fn the_strip_matches_os_files() {
        assert_eq!((m::HEADER_H, m::STRIP_PX, m::STRIP_GAP, m::KEY, m::KEY_R), (48.0, 12.0, 6.0, 30.0, 9.0));
        assert_eq!((m::STATUS_H, m::STATUS_PX, m::STATUS_GAP, m::BODY_PAD), (30.0, 16.0, 14.0, 12.0));
        assert_eq!((m::FIELD_H, m::FIELD_R), (32.0, 10.0));
    }

    #[test]
    fn the_alert_glyph_fits_nine_columns() {
        for row in ALERT {
            assert!(row < 1 << 9);
        }
    }
}
