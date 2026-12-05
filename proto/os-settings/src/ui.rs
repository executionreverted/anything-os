//! Building blocks in the OS look: modules (tiles with a lit top bevel), TE keys, segmented controls,
//! switches, mono labels and dot-matrix values. Hover/press states are instant (no transitions).
//! Red follows the ledger (design §0.1): errors (NEEDS-YOU) and armed destructive keys only.
use crate::i18n::Sentence;
use gpui::{div, prelude::*, px, AnyElement, Div, SharedString, Stateful};
use os_ui::{dotmatrix, style};
use os_ui::icons::{icon, tip, Icon};

pub const KEY_H: f32 = 32.0;

/// Mono sentence-case label (LABEL size).
pub fn label(text: impl AsRef<str>) -> Div {
    div().font_family(style::mono()).text_size(px(style::size::LABEL + 1.0)).text_color(style::muted()).child(text.as_ref().sentence())
}

/// Mono value text (BODY size).
pub fn mono(text: impl Into<SharedString>) -> Div {
    div().font_family(style::mono()).text_size(px(12.0)).text_color(style::text()).child(text.into())
}

/// Sans body text, muted (notes / explanations).
pub fn note(text: impl Into<SharedString>) -> Div {
    div().font_family(style::sans()).text_size(px(13.0)).line_height(px(19.0)).text_color(style::muted()).child(text.into())
}

/// Inline error: red mono.
pub fn error(text: impl AsRef<str>) -> Div {
    div().font_family(style::mono()).text_size(px(11.0)).text_color(style::red()).child(text.as_ref().sentence()) // red: NEEDS-YOU
}

/// Inline status (success / progress): muted mono.
pub fn status(text: impl AsRef<str>) -> Div {
    div().font_family(style::mono()).text_size(px(11.0)).text_color(style::muted()).child(text.as_ref().sentence())
}

/// Status line: Ok = muted, Err = red.
pub fn message(m: &Option<Result<String, String>>) -> Option<Div> {
    match m {
        Some(Ok(s)) => Some(status(s)),
        Some(Err(s)) => Some(error(s)),
        None => None,
    }
}

thread_local! {
    /// The window is a quarter of a screen or less (set once per frame by the root view).
    static NARROW: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Sets the narrow flag for this frame's helpers (module padding, key/value columns).
pub fn set_narrow(narrow: bool) {
    NARROW.with(|n| n.set(narrow));
}

pub fn narrow() -> bool {
    NARROW.with(|n| n.get())
}

/// A module: a card one level up from the window, 1 px seam (a lit top bevel on the dark themes).
pub fn module() -> Div {
    div()
        .relative()
        .flex()
        .flex_col()
        .gap(px(14.0))
        .p(px(if narrow() { 14.0 } else { 20.0 }))
        .rounded(px(style::RADIUS))
        .bg(style::card())
        .border_1()
        .border_color(style::edge())
        .child(div().absolute().top_0().left(px(style::RADIUS)).right(px(style::RADIUS)).h(px(1.0)).bg(style::bevel()))
}

/// TE-style key. `on` = latched / selected (inverted). Press flashes inverted too.
pub fn key(id: impl Into<SharedString>, text: impl AsRef<str>, on: bool) -> Stateful<Div> {
    let id: SharedString = id.into();
    div()
        .id(id)
        .h(px(KEY_H))
        .px(px(14.0))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded(px(9.0))
        .border_1()
        .font_family(style::mono())
        .text_size(px(11.0))
        .cursor_pointer()
        .when(on, |d| d.bg(style::text()).border_color(style::text()).text_color(style::bg()))
        .when(!on, |d| {
            d.bg(style::key())
                .border_color(style::cap())
                .text_color(style::text())
                .hover(|s| s.bg(style::key_hover()).border_color(style::edge_lit()))
                .active(|s| s.bg(style::text()).text_color(style::bg()))
        })
        .child(text.as_ref().sentence())
}

/// Disabled-looking key (no handler expected).
pub fn key_off(id: impl Into<SharedString>, text: impl AsRef<str>) -> Stateful<Div> {
    let id: SharedString = id.into();
    div()
        .id(id)
        .h(px(KEY_H))
        .px(px(14.0))
        .flex()
        .flex_none()
        .items_center()
        .rounded(px(9.0))
        .border_1()
        .border_color(style::edge())
        .font_family(style::mono())
        .text_size(px(11.0))
        .text_color(style::faint())
        .child(text.as_ref().sentence())
}

/// Segmented control container: keys sit flush in a recessed strip.
pub fn segmented() -> Div {
    div().flex().flex_wrap().gap(px(4.0)).p(px(4.0)).rounded(px(12.0)).bg(style::bg()).border_1().border_color(style::edge())
}

/// Segment of a segmented control.
pub fn segment(id: impl Into<SharedString>, text: impl AsRef<str>, on: bool) -> Stateful<Div> {
    let id: SharedString = id.into();
    div()
        .id(id)
        .h(px(KEY_H - 4.0))
        .px(px(12.0))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded(px(8.0))
        .font_family(style::mono())
        .text_size(px(11.0))
        .cursor_pointer()
        .when(on, |d| d.bg(style::text()).text_color(style::bg()))
        .when(!on, |d| {
            d.text_color(style::muted())
                .hover(|s| s.bg(style::key()).text_color(style::text()))
                .active(|s| s.bg(style::text()).text_color(style::bg()))
        })
        .child(text.as_ref().sentence())
}

/// An on/off switch: a recessed track with a square-ish knob; on = lit track, knob right.
pub fn switch(id: impl Into<SharedString>, on: bool) -> Stateful<Div> {
    let id: SharedString = id.into();
    div()
        .id(id)
        .w(px(46.0))
        .h(px(26.0))
        .flex_none()
        .flex()
        .items_center()
        .px(px(3.0))
        .rounded(px(9.0))
        .border_1()
        .cursor_pointer()
        // On is the action colour (an active control), its knob in the ink that reads on it.
        .when(on, |d| d.bg(style::accent()).border_color(style::accent()).justify_end())
        .when(!on, |d| d.bg(style::bg()).border_color(style::cap()).justify_start().hover(|s| s.border_color(style::edge_lit())))
        .child(div().w(px(18.0)).h(px(18.0)).rounded(px(4.0)).bg(if on { style::accent_ink() } else { style::key_hover() }))
}

/// Dot-matrix value with a regular-text fallback for unsupported characters.
pub fn dots(text: &str, dot: f32) -> AnyElement {
    if dotmatrix::supports(text) {
        dotmatrix::dot_text(text, dot, style::text(), style::dot_off_tile())
    } else {
        div().font_family(style::mono()).text_size(px(dot * 6.0)).text_color(style::text()).child(text.to_string()).into_any_element()
    }
}

/// Key/value row for info lists.
pub fn kv(k: &str, v: impl Into<SharedString>) -> Div {
    div()
        .flex()
        .items_start()
        .gap(px(16.0))
        .py(px(9.0))
        .border_t_1()
        .border_color(style::edge())
        .child(div().w(px(if narrow() { 96.0 } else { 140.0 })).flex_none().child(label(k)))
        .child(div().flex_1().min_w_0().font_family(style::mono()).text_size(px(12.0)).text_color(style::text()).child(v.into()))
}

/// Small status dot: lit = active (connected, default, in use), gray = off.
pub fn dot(on: bool) -> Div {
    div().size(px(6.0)).flex_none().rounded_full().bg(if on { style::text() } else { style::faint() })
}

/// Module header: a sentence-case label on the left, room for keys on the right.
pub fn head(text: &str) -> Div {
    div().flex().items_center().justify_between().gap(px(12.0)).min_w_0().child(label(text).flex_none())
}

/// A square key showing a line icon; its words appear as a tooltip.
pub fn icon_key(id: impl Into<SharedString>, glyph: Icon, words: &str) -> Stateful<Div> {
    let id: SharedString = id.into();
    div()
        .id(id)
        .size(px(KEY_H))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded(px(9.0))
        .border_1()
        .bg(style::key())
        .border_color(style::cap())
        .cursor_pointer()
        .hover(|s| s.bg(style::key_hover()).border_color(style::edge_lit()))
        .tooltip(tip(words.sentence()))
        .child(icon(glyph, 15.0, style::text()))
}
