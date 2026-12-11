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

/// A module: os-files' raised pane (`kit::pane`: a card one level up from the window, 1 px seam).
pub fn module() -> Div {
    os_ui::kit::pane().flex().flex_col().gap(px(14.0)).p(px(if narrow() { 14.0 } else { 20.0 }))
}

/// A worded key. `on` = latched / selected: os-files' latched key, a key cap with the lit seam.
pub fn key(id: impl Into<SharedString>, text: impl AsRef<str>, on: bool) -> Stateful<Div> {
    key_with(id, None, text, on)
}

/// A key that acts (a row's action, a sheet's Save): its icon first, then its words.
pub fn text_key(id: impl Into<SharedString>, glyph: Icon, text: impl AsRef<str>) -> Stateful<Div> {
    key_with(id, Some(glyph), text, false)
}

fn key_with(id: impl Into<SharedString>, glyph: Option<Icon>, text: impl AsRef<str>, on: bool) -> Stateful<Div> {
    let id: SharedString = id.into();
    div()
        .id(id)
        .h(px(KEY_H))
        .pl(px(if glyph.is_some() { 10.0 } else { 14.0 }))
        .pr(px(14.0))
        .gap(px(8.0))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded(px(9.0))
        .border_1()
        .font_family(style::mono())
        .text_size(px(11.0))
        .cursor_pointer()
        // These keys rest as caps already, so the latched one is the pressed cap with the lit seam.
        .when(on, |d| d.bg(style::key_hover()).border_color(style::edge_lit()).text_color(style::text()))
        .when(!on, |d| {
            d.bg(style::key())
                .border_color(style::cap())
                .text_color(style::text())
                .hover(|s| s.bg(style::key_hover()).border_color(style::edge_lit()))
                .active(|s| s.bg(style::key_hover()).border_color(style::edge_lit()))
        })
        .children(glyph.map(|g| icon(g, 14.0, style::text())))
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

/// Segmented control container: keys sit flush in a recessed strip (the kit's well, wrapping).
pub fn segmented() -> Div {
    os_ui::kit::well().flex_wrap()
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
        // The picked segment is latched like the kit's keys in a well: a key cap, ink words.
        .when(on, |d| d.bg(style::key()).text_color(style::text()))
        .when(!on, |d| {
            d.text_color(style::muted())
                .hover(|s| s.bg(style::key_hover()).text_color(style::text()))
                .active(|s| s.bg(style::key()).text_color(style::text()))
        })
        .child(text.as_ref().sentence())
}

/// An on/off switch: the kit's (a recessed track, a square knob; on is the action colour).
pub fn switch(id: impl Into<SharedString>, on: bool) -> Stateful<Div> {
    let id: SharedString = id.into();
    os_ui::kit::switch(id, on)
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
