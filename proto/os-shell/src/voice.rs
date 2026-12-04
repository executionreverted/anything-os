//! The agent's voice: this session's conversation as the Island's topmost part, the most important
//! text on screen. Agent replies, the user's messages and the current status read in one sans size
//! (15 px on 22 px lines, at most ~70 characters a line), left-aligned, with a speaker icon centered on
//! the first line. Older turns step down in opacity only; the current turn never changes tone.
//!
//! The panel is one body with the Island: it stands on the Island's live top edge (or on the window
//! shelf while that is up) and the Island's silhouette draws its material, joined with the same
//! fillets and in the same G2 glass and agent cast (`body`, island.rs). It is as tall as the current
//! turn (the user's message and what came after it), at most seven lines, and grows with the reply
//! while the turn runs. Text grows downward like writing: a new turn scrolls the user's message to the
//! top, the reply writes below it, and only once it overflows does the view follow its end. The wheel scrolls
//! through the session (SCROLL spring); scrolled up, a small arrow jumps back to the latest. Soft fades
//! at the edges show only where there is more to scroll.
//!
//! The panel is up while the input is open, while the pointer is on it, during the user's own turn and
//! while a reply or notice is read (`reading_secs`, counted from its end). Background turns (the
//! heartbeat, the OS's own prompts) never hold it: their replies only show for their reading time.
//! Over an app window it never lingers: only the reading time of a new reply shows, compact (one
//! line, the latest), and hovering opens it in full. Esc, its close key or a click on the desktop
//! dismiss it until a new message arrives. Leaving, it shreds upwards: no effect ever touches a panel
//! that is still up.
use crate::island::{Placed, Slot, Top};
use crate::i18n::Upper;
use crate::{i18n, style, AgentState, PromptKind, Role, Shell};
use gpui::{canvas, div, prelude::*, px, AnyElement, Context, MouseButton, MouseDownEvent, ScrollEvent, Window};
use os_ui::icons::{icon, tip, Icon};
use os_ui::look::look;
use os_ui::motion::{Animated, Clock, Preset, Spring};
use os_ui::textmenu::CopyMenu;
use os_ui::turns;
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
/// The keys in the top-right corner (recent conversations, close), and the room kept for them right of the text.
const CLOSE: f32 = 22.0;
const KEY_GAP: f32 = 6.0;
const CLOSE_ROOM: f32 = 2.0 * CLOSE + KEY_GAP + 4.0;
/// The visible text area: seven lines.
const VIEW_H: f32 = 7.0 * LINE;
/// The panel's height in full at most (seven lines).
pub(crate) const PANEL_H: f32 = VIEW_H + 2.0 * PAD_Y;
/// The compact panel over app windows: one line.
const COMPACT_H: f32 = LINE + 2.0 * PAD_Y;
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

/// How the panel shows: the conversation, or only the latest line (over app windows).
#[derive(Clone, Copy, PartialEq, Debug)]
enum Shape {
    Full,
    Compact,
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

/// Read back from layout: the text column's top, height and number of rows, and the anchor row's key
/// and top (window px).
#[derive(Clone, Copy, Default, PartialEq)]
struct Measure {
    top: f32,
    h: f32,
    rows: usize,
    key: usize,
    anchor: f32,
}

/// The full panel's height for a turn `turn_h` tall (its text from the user's message down): the
/// turn, at least one line and at most seven, in its padding.
fn fit_h(turn_h: f32) -> f32 {
    (turn_h.clamp(LINE, VIEW_H) + 2.0 * PAD_Y).round()
}

/// The full panel's height this frame. `turn_h` is the current turn's measured height (None until its
/// row has been laid out: the panel keeps `current`); `held` is the height the same turn already had,
/// which it never shrinks below, so the text never jumps down while the reply writes.
fn full_h(turn_h: Option<f32>, held: Option<f32>, current: f32) -> f32 {
    match turn_h {
        Some(t) => held.map_or(fit_h(t), |h| fit_h(t).max(h)),
        None => current,
    }
}

struct Leaving {
    rows: Vec<Row>,
    shape: Shape,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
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
    /// The panel's bottom edge (the Island's live top edge under it) and its height, which eases as
    /// the turn grows and the shape changes.
    bottom: f32,
    h: Spring,
    /// The turn whose text the panel's height holds (it only grows while that text writes).
    held: Option<Option<usize>>,
    /// How the panel shows this frame (None: it is not up).
    shape: Option<Shape>,
    /// Dismissed by the user at this conversation end (`Shell::conversation_end`): it stays away until
    /// a new message arrives.
    dismissed: Option<usize>,
    /// Frames to place the scroll without animating (the panel just appeared, layout catching up).
    placing: u8,
    hover: bool,
    rows: Vec<Row>,
    /// The panel's x and width as last drawn.
    rect: (f32, f32),
    leaving: Option<Leaving>,
    moving: bool,
    /// A message's right-click menu.
    menu: CopyMenu,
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
            bottom: 0.0,
            h: Spring::px(Preset::Morph, PANEL_H),
            held: None,
            shape: None,
            dismissed: None,
            placing: 0,
            hover: false,
            rows: Vec::new(),
            rect: (0.0, 0.0),
            leaving: None,
            moving: false,
            menu: CopyMenu::new(),
        }
    }

    /// The panel needs frames: it eases, scrolls, is leaving or its menu opens.
    pub fn moving(&self) -> bool {
        self.moving || self.menu.moving()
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

/// One row: the speaker's icon centered on the first line, the text wrapping in the column (or cut to
/// one line with an ellipsis).
fn row(r: &Row, one_line: bool) -> gpui::Div {
    let (glyph, ink) = match r.who {
        Who::Agent => (Icon::Sparkles, style::text()),
        Who::You => (Icon::User, style::muted()),
        Who::Status(i) => (i, style::text()),
        Who::Wait => (Icon::Sparkles, style::muted()),
    };
    let body = div().flex_1().min_w_0().line_height(px(LINE)).text_color(ink);
    let body = if r.label {
        body.font_family(style::mono()).text_size(px(11.0))
    } else {
        body.font_family(style::sans()).text_size(px(TEXT))
    };
    let body = if one_line { body.truncate().child(r.text.replace('\n', " ")) } else { body.child(r.text.clone()) };
    div()
        .relative()
        .flex()
        .items_start()
        .gap(px(GUTTER))
        .when(r.older, |d| d.opacity(OLDER))
        .child(div().flex_none().h(px(LINE)).flex().items_center().child(icon(glyph, ICON, style::muted())))
        .child(body)
}

/// Opens the right-click menu of a read-only text at the pointer: COPY, and "ask the agent about this",
/// which starts a message quoting it (`tile`: the tile it came from goes along as a reference).
pub(crate) fn open_copy_menu(menu: &mut CopyMenu, text: String, tile: Option<String>, e: &MouseDownEvent, window: &Window, cx: &mut Context<Shell>) {
    let shell = cx.entity().downgrade();
    menu.on_ask(i18n::t("m_ask_selection").upper(), move |text, _window, cx| {
        let _ = shell.update(cx, |shell, cx| {
            if let Some(id) = &tile {
                shell.refer(id);
            }
            shell.run_action(crate::menu::Action::Ask(format!("\"{}\" ", text.trim())), cx);
        });
    });
    menu.open(text, e.position, window.viewport_size());
    cx.stop_propagation();
    cx.notify();
}

/// The text column inside the panel, scrolled by `scroll`; `measure` reads its layout back. With `cx`
/// (the live panel, not a leaving one) a right click on a row opens its copy menu.
fn column(rows: &[Row], shape: Shape, anchor: Option<usize>, scroll: f32, measure: Option<Rc<Cell<Measure>>>, mut cx: Option<&mut Context<Shell>>) -> gpui::Div {
    let one_line = shape == Shape::Compact;
    let mut col = div()
        .absolute()
        .left(px(PAD_X))
        .right(px(PAD_X + CLOSE_ROOM))
        .top(px(PAD_Y - scroll.round()))
        .flex()
        .flex_col()
        .gap(px(ROW_GAP));
    for r in rows {
        let mut el = row(r, one_line);
        if let Some(cx) = cx.as_mut() {
            let text = r.text.clone();
            el = el.on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, e: &MouseDownEvent, window, cx| open_copy_menu(&mut this.island.voice.menu, text.clone(), None, e, window, cx)),
            );
        }
        if let (Some(m), true) = (measure.clone(), Some(r.key) == anchor) {
            let key = r.key;
            el = el.child(
                canvas(
                    move |b, _, _| {
                        let mut v = m.get();
                        v.key = key;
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
        let n = rows.len();
        col = col.child(
            canvas(
                move |b, window, _| {
                    let mut v = m.get();
                    v.top = f32::from(b.origin.y);
                    v.h = f32::from(b.size.height);
                    v.rows = n;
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

/// A leaving panel's slab: the Island's material (`Level::Panel`), fill and edge, in the panel's shape.
fn slab(w: f32, h: f32) -> gpui::Div {
    let g = style::surface(style::Level::Panel, look().tier);
    div().absolute().w(px(w)).h(px(h)).overflow_hidden().rounded(px(style::RADIUS_PANEL)).bg(g.fill).border_1().border_color(g.edge)
}

/// An edge fade over the text in the panel material's fill, at the top or the bottom edge.
fn fade(top: bool) -> gpui::Div {
    let fill = style::surface(style::Level::Panel, look().tier).fill;
    let clear = gpui::Rgba { a: 0.0, ..fill };
    let (from, to) = if top { (fill, clear) } else { (clear, fill) };
    let d = div().absolute().left_0().right_0().h(px(FADE + PAD_Y)).bg(gpui::linear_gradient(
        180.0,
        gpui::linear_color_stop(from, 0.0),
        gpui::linear_color_stop(to, 1.0),
    ));
    if top {
        d.top_0().rounded_t(px(style::RADIUS_PANEL))
    } else {
        d.bottom_0().rounded_b(px(style::RADIUS_PANEL))
    }
}

/// A small round key on the panel (close, jump to the latest).
fn round_key(id: &'static str, glyph: Icon, label: &'static str) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .absolute()
        .size(px(CLOSE))
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .bg(style::key())
        .border_1()
        .border_color(style::edge())
        .cursor_pointer()
        .hover(|s| s.border_color(style::edge_lit()))
        .tooltip(tip(i18n::t(label).to_string()))
        .child(icon(glyph, 12.0, style::text()))
}

impl Shell {
    /// The conversation as rows: the session's messages (the OS's own prompts left out), then the
    /// caption when it is a notice rather than a message.
    fn voice_rows(&self) -> Vec<Row> {
        let mut rows: Vec<Row> = self
            .messages
            .iter()
            .enumerate()
            .filter(|(_, (role, text))| !matches!(role, Role::System) && !text.trim().is_empty() && !turns::by_shell(text))
            .map(|(key, (role, text))| {
                // The user's own turns show only what they typed; the agent's replies in the plain style.
                let (who, text) = match role {
                    Role::User => (Who::You, turns::typed(text).to_string()),
                    _ => (Who::Agent, turns::plain(text)),
                };
                Row { key, who, text: clean(&text), label: false, older: false }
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

    /// One past the session's last message from the user or the agent: a new message moves it.
    fn conversation_end(&self) -> usize {
        self.messages.iter().rposition(|(role, text)| !matches!(role, Role::System) && !text.trim().is_empty()).map_or(0, |i| i + 1)
    }

    /// Esc, the close key or a click on the desktop: the panel leaves until a new message arrives.
    /// Returns true when it was up.
    pub(crate) fn dismiss_voice(&mut self) -> bool {
        if self.island.voice.shape.is_none() || self.desk.typing {
            return false;
        }
        self.island.voice.dismissed = Some(self.conversation_end());
        true
    }

    /// How the panel shows, if at all. Interaction (the open input, the pointer on it or on the dock
    /// under it) shows it in full. Otherwise: the user's own turn and a reply or notice being read (a caption with a reading
    /// time; an open-ended one belongs to a turn still running, the heartbeat's is background work),
    /// and over an app window only the reading, compact. A dismissal holds until a new message, and the
    /// launcher, settings and dock menus take the space above the Island.
    fn voice_shape(&self, over_windows: bool) -> Option<Shape> {
        let v = &self.island.voice;
        if self.desk.typing {
            return Some(Shape::Full);
        }
        if matches!(self.island.top(), Some(Top::Launcher | Top::Settings | Top::Menu | Top::Sessions | Top::Away)) || v.dismissed == Some(self.conversation_end()) {
            return None;
        }
        // The pointer on the panel, or on the dock while the panel is up (it never pops up on its own).
        if v.hover || (v.shape.is_some() && (self.desk.dock_hover || v.menu.is_open())) {
            return Some(Shape::Full);
        }
        let reading = self.caption.as_ref().map_or(false, |c| c.visible() && !c.progress && c.until.is_some() && c.label != i18n::t("heartbeat"));
        let own_turn = self.current_kind == PromptKind::User && matches!(self.state, AgentState::Thinking | AgentState::Permission);
        match (over_windows, reading, own_turn) {
            (true, true, _) => Some(Shape::Compact),
            (false, true, _) | (false, _, true) => Some(Shape::Full),
            _ => None,
        }
    }

    /// The voice panel standing on `top` (the Island's live top edge; `vh` is the dock surface's
    /// height, for the windows under it), and the strips of a panel leaving; with the panel's body for
    /// the Island's silhouette while it is up. Records the panel's rect in the input region.
    pub(crate) fn render_voice(&mut self, vw: f32, vh: f32, top: f32, cx: &mut Context<Self>) -> (Vec<AnyElement>, Option<Placed>) {
        let w = (MEASURE + ICON + GUTTER + 2.0 * PAD_X + CLOSE_ROOM).min(self.desk.dock_full_w).round();
        let x = ((vw - w) / 2.0).round();
        let bottom = top.round();
        let over = self.running.window_over((x, bottom - PANEL_H, w, PANEL_H), vh);
        let mut rows = match self.voice_shape(over) {
            Some(_) => self.voice_rows(),
            None => Vec::new(),
        };
        let shape = self.voice_shape(over).filter(|_| !rows.is_empty());
        if shape == Some(Shape::Compact) {
            rows = rows.pop().map(|r| Row { older: false, ..r }).into_iter().collect();
        }
        let reduce = look().reduce_motion;
        let v = &mut self.island.voice;
        let dt = v.clock.tick();
        // In full the panel fits the current turn up to seven lines; while its text writes it only grows
        // (its top only moves up), so the text never jumps down. A passing row under it (the wait, a
        // status) comes and goes with the panel; a new turn fits again: the earlier ones are scrolled
        // away above the user's message. The first frames place it at the measured height.
        let anchor = rows.iter().rev().find(|r| r.who == Who::You).map(|r| r.key);
        let m = v.measure.get();
        let turn_h = match anchor {
            _ if m.rows != rows.len() => None,
            Some(k) if m.key == k => Some(m.h - (m.anchor - m.top).max(0.0)),
            Some(_) => None,
            None => Some(m.h),
        };
        let writing = rows.last().map_or(false, |r| matches!(r.who, Who::Agent | Who::You));
        let held = (v.shape == Some(Shape::Full) && v.placing == 0 && v.held == Some(anchor)).then(|| v.h.target());
        let h = match shape {
            Some(Shape::Compact) => COMPACT_H,
            _ => full_h(turn_h, held, v.h.target()),
        };
        if shape == Some(Shape::Full) && turn_h.is_some() {
            v.held = writing.then_some(anchor);
        }
        match (v.shape, shape) {
            (Some(was), None) => {
                // Leaving: the last panel shreds away.
                let (lx, lw) = v.rect;
                let lh = v.h.get();
                v.leaving = Some(Leaving {
                    rows: std::mem::take(&mut v.rows),
                    shape: was,
                    x: lx,
                    y: v.bottom - lh,
                    w: lw,
                    h: lh,
                    scroll: v.scroll.get(),
                    start: Instant::now(),
                });
                v.hover = false;
            }
            (None, Some(_)) => {
                v.leaving = None;
                v.placing = 3;
                v.follow = true;
                v.h.snap(h);
            }
            (Some(_), Some(_)) => v.h.to(h),
            (None, None) => {}
        }
        v.shape = shape;
        v.bottom = bottom;
        let mut moving = v.h.step(dt, reduce);
        if shape == Some(Shape::Full) {
            // A new turn: back to following, the user's message scrolls to the top.
            let new_turn = anchor != v.anchor;
            if new_turn {
                v.anchor = anchor;
                v.follow = true;
            }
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
                v.h.snap(h);
            }
        }
        let (ph, y) = (v.h.get().round(), (v.bottom - v.h.get()).round());
        if shape.is_some() {
            v.rows = rows.clone();
            v.rect = (x, w);
            self.desk.hit.push((x, y, w, ph));
        }
        let v = &mut self.island.voice;
        moving |= v.scroll.step(dt, reduce);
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
        let mut out = Vec::new();
        let mut body = None;
        if let Some(shape) = shape {
            out.push(self.render_panel(&rows, shape, x, y, w, ph, cx));
            body = Some(Placed { slot: Slot::Voice, x, y, w, h: ph, r: style::RADIUS_PANEL, content_w: w, content_h: ph, alpha: 1.0 });
        }
        if let Some(l) = self.island.voice.leaving.as_ref() {
            out.push(render_leaving(l));
        }
        // The panel's menu: it closes with the panel, and while open it is part of the dock's input region.
        if shape.is_none() {
            self.island.voice.menu.close();
        }
        if let Some(menu) = self.island.voice.menu.render(cx.entity().downgrade(), |shell| Some(&mut shell.island.voice.menu)) {
            out.push(menu);
        }
        if let Some(b) = self.island.voice.menu.bounds() {
            self.desk.hit.push((f32::from(b.origin.x), f32::from(b.origin.y), f32::from(b.size.width), f32::from(b.size.height)));
        }
        (out, body)
    }

    #[allow(clippy::too_many_arguments)]
    fn render_panel(&self, rows: &[Row], shape: Shape, x: f32, y: f32, w: f32, h: f32, cx: &mut Context<Self>) -> AnyElement {
        let v = &self.island.voice;
        let full = shape == Shape::Full;
        let scroll = if full { v.scroll.get() } else { 0.0 };
        let m = v.measure.get();
        let above = full && scroll > 0.5;
        // Following the end, nothing waits below: no fade over the newest line.
        let below = full && !v.follow && m.h - scroll > h - 2.0 * PAD_Y + 0.5;
        let measure = full.then(|| v.measure.clone());
        // The Island's silhouette draws the panel's material: here only its content, clipped to its shape.
        let mut panel = div()
            .absolute()
            .w(px(w))
            .h(px(h))
            .overflow_hidden()
            .rounded(px(style::RADIUS_PANEL))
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
            .child(column(rows, shape, v.anchor, scroll, measure, Some(cx)))
            .when(above, |d| d.child(fade(true)))
            .when(below, |d| d.child(fade(false)))
            .child(round_key("voice-sessions", Icon::Clock, "m_sessions").top(px(PAD_Y)).right(px(10.0 + CLOSE + KEY_GAP)).on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _e, _w, cx| {
                    this.toggle_sessions();
                    cx.stop_propagation();
                    cx.notify();
                }),
            ))
            .child(round_key("voice-close", Icon::Close, "esc_close").top(px(PAD_Y)).right(px(10.0)).on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _e, _w, cx| {
                    this.dismiss_voice();
                    cx.stop_propagation();
                    cx.notify();
                }),
            ));
        if below {
            panel = panel.child(round_key("voice-latest", Icon::ArrowDown, "voice_latest").right(px(10.0)).bottom(px(10.0)).on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _e, _w, cx| {
                    this.island.voice.latest();
                    cx.stop_propagation();
                    cx.notify();
                }),
            ));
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
    let slices = if l.shape == Shape::Compact { 2 } else { SLICES };
    let slice_h = l.h / slices as f32;
    let anchor = l.rows.iter().rev().find(|r| r.who == Who::You).map(|r| r.key);
    let scroll = if l.shape == Shape::Full { l.scroll } else { 0.0 };
    let strips = (0..slices).map(|i| {
        // A stable pseudo-random jitter per strip.
        let seed = ((i as u64).wrapping_mul(2654435761).wrapping_add(40503) % 1000) as f32 / 500.0 - 1.0;
        let lift = (slices - i) as f32 * 6.0 + 10.0 + seed.abs() * 8.0;
        div()
            .absolute()
            .left(px(seed * ease * 14.0))
            .top(px(i as f32 * slice_h - ease * lift))
            .w(px(l.w))
            .h(px(slice_h))
            .overflow_hidden()
            .opacity(1.0 - p)
            .child(slab(l.w, l.h).left_0().top(px(-(i as f32) * slice_h)).child(column(&l.rows, l.shape, anchor, scroll, None, None)))
    });
    div().absolute().left(px(l.x)).top(px(l.y)).w(px(l.w)).h(px(l.h)).children(strips).into_any_element()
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
    fn the_panel_is_as_tall_as_the_current_turn() {
        // A one-line prompt after a long reply: one line in its padding, not the last turn's seven.
        assert_eq!(full_h(Some(LINE), None, PANEL_H), LINE + 2.0 * PAD_Y);
        // Three lines of a turn; a long turn stops at seven lines (it scrolls inside).
        assert_eq!(full_h(Some(3.0 * LINE + ROW_GAP), None, PANEL_H), 3.0 * LINE + ROW_GAP + 2.0 * PAD_Y);
        assert_eq!(full_h(Some(30.0 * LINE), None, COMPACT_H), PANEL_H);
        // Never under one line.
        assert_eq!(full_h(Some(0.0), None, PANEL_H), COMPACT_H);
    }

    #[test]
    fn a_running_turn_only_grows_and_an_unmeasured_one_keeps_the_height() {
        let tall = fit_h(4.0 * LINE);
        // A status row giving way to a shorter reply in the same turn: the panel holds.
        assert_eq!(full_h(Some(2.0 * LINE), Some(tall), tall), tall);
        // The reply growing past it: the panel grows.
        assert_eq!(full_h(Some(5.0 * LINE), Some(tall), tall), fit_h(5.0 * LINE));
        // The new turn's row not laid out yet: no jump either way.
        assert_eq!(full_h(None, None, tall), tall);
    }

    #[test]
    fn clean_keeps_paragraphs() {
        assert_eq!(clean("  **Hi**  there \n\n\n\nNext line  \nmore "), "Hi  there\n\nNext line\nmore");
    }
}
