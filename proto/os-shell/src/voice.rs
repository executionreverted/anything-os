//! The agent's voice: this session's conversation on a G2 slab above the Island, the most important
//! text on screen. Agent replies, the user's messages and the current status read in one sans size
//! (15 px on 22 px lines, at most ~70 characters a line), left-aligned, with a speaker icon centered on
//! the first line. Older turns step down in opacity only; the current turn never changes tone.
//!
//! The panel's top stays put and text grows downward like writing: a new turn scrolls the user's
//! message to the top, the reply writes below it, and only once it overflows does the view follow
//! its end. The wheel scrolls through the session (SCROLL spring); scrolled up, a small arrow jumps
//! back to the latest. Soft fades at the edges show only where there is more to scroll.
//!
//! The panel stays while the agent works, while the reply is read (`reading_secs`, counted from its
//! end), while the input is open and while the pointer is on it. Only then does it leave, shredding
//! upwards: no effect ever touches a panel that is still up.
use crate::{i18n, style, AgentState, Role, Shell};
use gpui::{canvas, div, prelude::*, px, AnyElement, Context, MouseButton, ScrollEvent};
use os_ui::icons::{icon, tip, Icon};
use os_ui::look::look;
use os_ui::motion::{Animated, Clock, Preset, Spring};
use std::cell::Cell;
use std::rc::Rc;
use std::time::Instant;

/// Message text: size and line height (1.47).
const TEXT: f32 = 15.0;
const LINE: f32 = 22.0;
/// The text column's width: ~70 characters of Inter at 15 px.
const MEASURE: f32 = 520.0;
const ICON: f32 = 16.0;
const GUTTER: f32 = 12.0;
const PAD_X: f32 = 18.0;
const PAD_Y: f32 = 14.0;
const ROW_GAP: f32 = 12.0;
/// The visible text area: seven lines.
const VIEW_H: f32 = 7.0 * LINE;
/// The panel's height (fixed while it is up, so its top never moves).
pub(crate) const PANEL_H: f32 = VIEW_H + 2.0 * PAD_Y;
/// Air between the panel and the Island's top segment.
const GAP: f32 = 12.0;
/// The scroll affordance: how far the edge fades reach into the text.
const FADE: f32 = 26.0;
/// Opacity of earlier turns.
const OLDER: f32 = 0.5;
/// The panel leaving: strips drifting up while they fade.
const LEAVE_SECS: f32 = 0.45;
const SLICES: usize = 8;
/// Rows that are not messages (the current status, the wait for a reply).
const NO_KEY: usize = usize::MAX;

/// How long a reply stays up after it ends: ~200 ms a word, at least 3 s.
pub(crate) fn reading_secs(text: &str) -> f32 {
    (text.split_whitespace().count() as f32 * 0.2).max(3.0)
}

#[derive(Clone, Copy, PartialEq)]
enum Who {
    Agent,
    You,
    /// A notice from the OS (queued, allowed, an error) with its icon.
    Status(Icon),
    /// The agent has the prompt and has not written yet.
    Wait,
}

#[derive(Clone, PartialEq)]
struct Row {
    key: usize,
    who: Who,
    text: String,
    /// A short status word without a body ("ALLOWED"): set in mono like a label.
    label: bool,
    older: bool,
}

/// Read back from layout: the text column's top and height and the anchor row's top (window px).
#[derive(Clone, Copy, Default, PartialEq)]
struct Measure {
    top: f32,
    h: f32,
    anchor: f32,
}

struct Leaving {
    rows: Vec<Row>,
    x: f32,
    y: f32,
    w: f32,
    scroll: f32,
    start: Instant,
}

pub(crate) struct Voice {
    clock: Clock,
    scroll: Spring,
    /// Following the conversation's end (false once the user scrolled up).
    follow: bool,
    /// The message the current turn starts at (the user's last message).
    anchor: Option<usize>,
    measure: Rc<Cell<Measure>>,
    /// The scroll range as of the last frame.
    max: f32,
    /// Where the panel's top sits while it is up (it only ever moves up, never down).
    top: Option<f32>,
    shown: bool,
    /// Frames to place the scroll without animating (the panel just appeared, layout catching up).
    placing: u8,
    hover: bool,
    rows: Vec<Row>,
    rect: (f32, f32, f32),
    leaving: Option<Leaving>,
    moving: bool,
}

impl Voice {
    pub fn new() -> Self {
        Self {
            clock: Clock::new(),
            scroll: Spring::px(Preset::Scroll, 0.0),
            follow: true,
            anchor: None,
            measure: Rc::new(Cell::new(Measure::default())),
            max: 0.0,
            top: None,
            shown: false,
            placing: 0,
            hover: false,
            rows: Vec::new(),
            rect: (0.0, 0.0, 0.0),
            leaving: None,
            moving: false,
        }
    }

    /// The panel needs frames: the scroll eases or the panel is leaving.
    pub fn moving(&self) -> bool {
        self.moving
    }

    fn wheel(&mut self, dy: f32) {
        let target = (self.scroll.target() - dy).clamp(0.0, self.max);
        self.scroll.to(target);
        self.follow = target >= self.max - 1.0;
        self.moving = true;
    }

    fn latest(&mut self) {
        self.follow = true;
        self.scroll.to(self.max);
        self.moving = true;
    }
}

/// Markdown emphasis out, line ends trimmed, at most one blank line between paragraphs.
fn clean(text: &str) -> String {
    let text = text.replace("**", "");
    let mut out = String::new();
    let mut blank = false;
    for line in text.trim().lines().map(str::trim_end) {
        if line.trim().is_empty() {
            if !blank {
                out.push('\n');
            }
            blank = true;
            continue;
        }
        blank = false;
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(line);
    }
    out
}

/// The icon of a status caption, from its label.
fn status_icon(label: &str, alert: bool) -> Icon {
    let is = |k: &'static str| label == i18n::t(k);
    if alert {
        Icon::Alert
    } else if is("queued") {
        Icon::Clock
    } else if is("allowed") || is("auto_allowed") {
        Icon::Check
    } else if is("approvals_reset") {
        Icon::Restore
    } else if is("new_session") {
        Icon::Plus
    } else if is("heartbeat") {
        Icon::Refresh
    } else {
        Icon::Info
    }
}

/// One row: the speaker's icon centered on the first line, the text wrapping in the column.
fn row(r: &Row) -> gpui::Div {
    let (glyph, ink) = match r.who {
        Who::Agent => (Icon::Sparkles, style::text()),
        Who::You => (Icon::User, style::muted()),
        Who::Status(i) => (i, style::text()),
        Who::Wait => (Icon::Sparkles, style::muted()),
    };
    let body = div().flex_1().min_w_0().line_height(px(LINE)).text_color(ink);
    let body = if r.label {
        body.font_family(style::mono()).text_size(px(11.0)).child(r.text.clone())
    } else {
        body.font_family(style::sans()).text_size(px(TEXT)).child(r.text.clone())
    };
    div()
        .relative()
        .flex()
        .items_start()
        .gap(px(GUTTER))
        .when(r.older, |d| d.opacity(OLDER))
        .child(div().flex_none().h(px(LINE)).flex().items_center().child(icon(glyph, ICON, style::muted())))
        .child(body)
}

/// The text column inside the panel, scrolled by `scroll`; `measure` reads its layout back.
fn column(rows: &[Row], anchor: Option<usize>, scroll: f32, measure: Option<Rc<Cell<Measure>>>) -> gpui::Div {
    let mut col = div().absolute().left(px(PAD_X)).right(px(PAD_X)).top(px(PAD_Y - scroll.round())).flex().flex_col().gap(px(ROW_GAP));
    for r in rows {
        let mut el = row(r);
        if let (Some(m), true) = (measure.clone(), Some(r.key) == anchor) {
            el = el.child(
                canvas(
                    move |b, _, _| {
                        let mut v = m.get();
                        v.anchor = f32::from(b.origin.y);
                        m.set(v);
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            );
        }
        col = col.child(el);
    }
    if let Some(m) = measure {
        // Runs after the rows' canvases (later sibling): a changed layout asks for one more frame.
        let before = m.get();
        col = col.child(
            canvas(
                move |b, window, _| {
                    let mut v = m.get();
                    v.top = f32::from(b.origin.y);
                    v.h = f32::from(b.size.height);
                    m.set(v);
                    if v != before {
                        window.request_animation_frame();
                    }
                },
                |_, _, _, _| {},
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full(),
        );
    }
    col
}

/// The slab: prose reads on SOLID (design §4.2), fill and edge only (no light effect of its own).
fn slab(w: f32) -> gpui::Div {
    let g = style::solid_glass();
    div().absolute().w(px(w)).h(px(PANEL_H)).overflow_hidden().rounded(px(style::RADIUS)).bg(g.fill).border_1().border_color(g.edge)
}

/// An edge fade over the text in the slab's own fill, at the top or the bottom edge.
fn fade(top: bool) -> gpui::Div {
    let fill = style::solid_glass().fill;
    let clear = gpui::Rgba { a: 0.0, ..fill };
    let (from, to) = if top { (fill, clear) } else { (clear, fill) };
    let d = div().absolute().left_0().right_0().h(px(FADE + PAD_Y)).bg(gpui::linear_gradient(
        180.0,
        gpui::linear_color_stop(from, 0.0),
        gpui::linear_color_stop(to, 1.0),
    ));
    if top {
        d.top_0().rounded_t(px(style::RADIUS))
    } else {
        d.bottom_0().rounded_b(px(style::RADIUS))
    }
}

impl Shell {
    /// The conversation as rows: the session's messages (the OS's own prompts left out), then the
    /// caption when it is a notice rather than a message.
    fn voice_rows(&self) -> Vec<Row> {
        let mut rows: Vec<Row> = self
            .messages
            .iter()
            .enumerate()
            .filter(|(_, (role, text))| !matches!(role, Role::System) && !text.trim().is_empty() && !text.trim_start().starts_with("[OS"))
            .map(|(key, (role, text))| {
                // The user's own turns carry only what they typed (references are appended after a blank line).
                let text = text.split("\n\n[").next().unwrap_or(text);
                let who = if matches!(role, Role::User) { Who::You } else { Who::Agent };
                Row { key, who, text: clean(text), label: false, older: false }
            })
            .collect();
        let turn = rows.iter().rev().find(|r| r.who == Who::You).map(|r| r.key);
        if let Some(turn) = turn {
            for r in rows.iter_mut().filter(|r| r.key < turn) {
                r.older = true;
            }
        }
        let caption = self.caption.as_ref().filter(|c| c.visible() && !c.progress && !(c.alert && self.permission.is_some()));
        if let Some(c) = caption {
            let speaker = [i18n::t("agent"), i18n::t("heartbeat"), i18n::t("you")].contains(&c.label.as_str());
            if c.text == "…" {
                rows.push(Row { key: NO_KEY, who: Who::Wait, text: "…".into(), label: false, older: false });
            } else if !speaker || c.text == i18n::t("heartbeat_reviewing") {
                let label = c.text.trim().is_empty();
                let text = if label { c.label.clone() } else { clean(&c.text) };
                rows.push(Row { key: NO_KEY, who: Who::Status(status_icon(&c.label, c.alert)), text, label, older: false });
            }
        }
        rows
    }

    /// The panel stays while the input is open, the agent works on a turn, the caption (a reply being
    /// read, a notice) is up, or the pointer is on it.
    fn voice_wanted(&self) -> bool {
        let caption = self.caption.as_ref().map_or(false, |c| c.visible() && !c.progress);
        self.desk.typing || self.island.voice.hover || caption || matches!(self.state, AgentState::Thinking | AgentState::Permission)
    }

    /// The voice panel, its bottom `GAP` above `top` (the Island's top edge) with room kept for the
    /// caption tab over `dock_top`, and the strips of a panel leaving. While it is up the panel only
    /// moves up (a segment growing under it), so its text never jumps down. Records the panel's rect
    /// in the input region while it is up.
    pub(crate) fn render_voice(&mut self, vw: f32, top: f32, dock_top: f32, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let rows = if self.voice_wanted() { self.voice_rows() } else { Vec::new() };
        let w = (MEASURE + ICON + GUTTER + 2.0 * PAD_X).min(self.desk.dock_full_w).round();
        let reduce = look().reduce_motion;
        let v = &mut self.island.voice;
        let y = (top.min(dock_top - crate::segments::TAB_H) - GAP - PANEL_H).round();
        let y = v.top.filter(|_| v.shown).map_or(y, |t| t.min(y));
        let x = ((vw - w) / 2.0).round();
        let dt = v.clock.tick();
        let up = !rows.is_empty();
        if !up && v.shown {
            // Leaving: the last panel shreds away.
            v.leaving = Some(Leaving { rows: std::mem::take(&mut v.rows), x: v.rect.0, y: v.rect.1, w: v.rect.2, scroll: v.scroll.get(), start: Instant::now() });
            v.hover = false;
        }
        if up && !v.shown {
            v.leaving = None;
            v.placing = 3;
            v.follow = true;
        }
        v.shown = up;
        let mut out = Vec::new();
        if up {
            // A new turn: back to following, the user's message scrolls to the top.
            let anchor = rows.iter().rev().find(|r| r.who == Who::You).map(|r| r.key);
            let new_turn = anchor != v.anchor;
            if new_turn {
                v.anchor = anchor;
                v.follow = true;
            }
            let m = v.measure.get();
            let anchor_y = if anchor.is_some() { (m.anchor - m.top).max(0.0) } else { 0.0 };
            v.max = (m.h - VIEW_H).max(anchor_y).max(0.0);
            if v.follow && !new_turn && v.scroll.at_rest() {
                // Following a reply as it writes: the newest line is never under a fade or an easing.
                v.scroll.snap(v.max);
            } else if v.follow || v.scroll.target() > v.max {
                v.scroll.to(v.max);
            }
            if v.placing > 0 {
                v.placing -= 1;
                let t = v.scroll.target();
                v.scroll.snap(t);
            }
            v.rows = rows.clone();
            v.rect = (x, y, w);
            v.top = Some(y);
            self.desk.hit.push((x, y, w, PANEL_H));
        }
        let v = &mut self.island.voice;
        let mut moving = v.scroll.step(dt, reduce);
        if let Some(l) = v.leaving.as_ref() {
            if reduce || l.start.elapsed().as_secs_f32() >= LEAVE_SECS {
                v.leaving = None;
            } else {
                moving = true;
            }
        }
        v.moving = moving || v.placing > 0;
        if !v.moving {
            v.clock.rest();
        }
        if up {
            out.push(self.render_panel(&rows, x, y, w, cx));
        }
        if let Some(l) = self.island.voice.leaving.as_ref() {
            out.push(render_leaving(l));
        }
        out
    }

    fn render_panel(&self, rows: &[Row], x: f32, y: f32, w: f32, cx: &mut Context<Self>) -> AnyElement {
        let v = &self.island.voice;
        let scroll = v.scroll.get();
        let m = v.measure.get();
        let above = scroll > 0.5;
        // Following the end, nothing waits below: no fade over the newest line.
        let below = !v.follow && m.h - scroll > VIEW_H + 0.5;
        let mut panel = slab(w)
            .id("voice")
            .left(px(x))
            .top(px(y))
            .on_hover(cx.listener(|this, hovered: &bool, _w, cx| {
                this.island.voice.hover = *hovered;
                cx.notify();
            }))
            .on_scroll(cx.listener(|this, ev: &ScrollEvent, _w, cx| {
                let dy = f32::from(ev.delta.pixel_delta(px(LINE)).y);
                this.island.voice.wheel(dy);
                cx.stop_propagation();
                cx.notify();
            }))
            .child(column(rows, v.anchor, scroll, Some(v.measure.clone())))
            .when(above, |d| d.child(fade(true)))
            .when(below, |d| d.child(fade(false)));
        if below {
            panel = panel.child(
                div()
                    .id("voice-latest")
                    .absolute()
                    .right(px(10.0))
                    .bottom(px(10.0))
                    .size(px(26.0))
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(style::key())
                    .border_1()
                    .border_color(style::edge())
                    .cursor_pointer()
                    .hover(|s| s.border_color(style::edge_lit()))
                    .tooltip(tip(i18n::t("voice_latest").to_string()))
                    .child(icon(Icon::ArrowDown, 14.0, style::text()))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _e, _w, cx| {
                            this.island.voice.latest();
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    ),
            );
        }
        panel.into_any_element()
    }
}

/// A leaving panel cut into horizontal strips: each strip is a clipped window onto the same panel,
/// drifting up at its own speed with a little sideways jitter while it fades. Upper strips fly
/// faster, so it tears from the top. Pure layout (clipping + offsets), no shader.
fn render_leaving(l: &Leaving) -> AnyElement {
    let p = (l.start.elapsed().as_secs_f32() / LEAVE_SECS).clamp(0.0, 1.0);
    let ease = 1.0 - (1.0 - p) * (1.0 - p);
    let slice_h = PANEL_H / SLICES as f32;
    let anchor = l.rows.iter().rev().find(|r| r.who == Who::You).map(|r| r.key);
    let strips = (0..SLICES).map(|i| {
        // A stable pseudo-random jitter per strip.
        let seed = ((i as u64).wrapping_mul(2654435761).wrapping_add(40503) % 1000) as f32 / 500.0 - 1.0;
        let lift = (SLICES - i) as f32 * 6.0 + 10.0 + seed.abs() * 8.0;
        div()
            .absolute()
            .left(px(seed * ease * 14.0))
            .top(px(i as f32 * slice_h - ease * lift))
            .w(px(l.w))
            .h(px(slice_h))
            .overflow_hidden()
            .opacity(1.0 - p)
            .child(slab(l.w).left_0().top(px(-(i as f32) * slice_h)).child(column(&l.rows, anchor, l.scroll, None)))
    });
    div().absolute().left(px(l.x)).top(px(l.y)).w(px(l.w)).h(px(PANEL_H)).children(strips).into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reading_time_grows_with_words() {
        assert_eq!(reading_secs("Done."), 3.0);
        let long = "word ".repeat(40);
        assert!((reading_secs(&long) - 8.0).abs() < 0.01);
    }

    #[test]
    fn clean_keeps_paragraphs() {
        assert_eq!(clean("  **Hi**  there \n\n\n\nNext line  \nmore "), "Hi  there\n\nNext line\nmore");
    }
}
