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
//! line, the latest), and hovering opens it in full. The reply of the user's own turn shows there
//! compact while it writes, its newest words on the line (unless the Plan Strip shows it). Esc, its close key or a click on the desktop
//! dismiss it until a new message arrives.
//!
//! It comes and goes as the launcher does (a morphing Island container): it buds out of the middle of
//! the Island's top edge as a pill and grows outwards to the input's full width, its content revealed
//! over the last part of the growth; leaving, it walks the same path back (`grown`). It is drawn inside
//! the Island's silhouette the whole way, so the seam with the input never opens, and the corners of
//! the segment under it ease from round to flat as it merges (`seam_r`).
use crate::island::{Panel, Placed, Slot, Top, BUD_W};
use crate::i18n::Sentence;
use crate::{i18n, style, AgentState, PromptKind, Role, Shell};
use gpui::{canvas, div, prelude::*, px, AnyElement, Context, MouseButton, MouseDownEvent, ScrollEvent, Window};
use os_ui::icons::{icon, tip, Icon};
use os_ui::look::look;
use os_ui::motion::{reveal, Animated, Clock, Preset, Spring, REVEAL_SHIFT};
use os_ui::textmenu::CopyMenu;
use os_ui::turns;
use std::cell::Cell;
use std::rc::Rc;

/// Message text: size and line height (1.47).
const TEXT: f32 = 15.0;
const LINE: f32 = 22.0;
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
/// The panel's corner radius: the one every panel above the dock takes (island.rs `standard`), so it
/// rounds like the dock and the panels it morphs with instead of reading square beside them.
const PANEL_R: f32 = style::RADIUS_STACK;
/// The scroll affordance: how far the edge fades reach into the text.
const FADE: f32 = 26.0;
/// Opacity of earlier turns.
const OLDER: f32 = 0.5;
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

/// The panel's drawn size at presence `p` (0: gone, 1: up) for a full size of `w` x `h`: a pill
/// `BUD_W` wide (at most `w`) with no height at 0, growing in both axes to the full size at 1. Opening
/// and closing walk the same path, so the close is the open backwards.
pub(crate) fn grown(p: f32, w: f32, h: f32) -> (f32, f32) {
    let p = p.clamp(0.0, 1.0);
    let bud = BUD_W.min(w);
    (bud + (w - bud) * p, h * p)
}

/// The top corners' radius of the segment the panel stands on, at the panel's presence `p`: its own
/// radius `r` with no panel, flat once the panel sits on it in full (one silhouette, no notch).
pub(crate) fn seam_r(p: f32, r: f32) -> f32 {
    r * (1.0 - p.clamp(0.0, 1.0))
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
    /// The panel's bottom edge (the Island's live top edge under it) and its full height, which eases
    /// as the turn grows and the shape changes.
    bottom: f32,
    h: Spring,
    /// Presence: 0 gone, 1 up (MORPH in, as the input it stands on; CLOSE out). The drawn size is
    /// `grown` of it.
    grow: Spring,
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
    /// The rows as last shown (a leaving panel keeps showing them).
    rows: Vec<Row>,
    /// Leaving: the shape it had while it was up.
    leaving: Option<Shape>,
    moving: bool,
    /// A message's right-click menu.
    menu: CopyMenu,
    /// An app window was under the panel's place last frame (it shows compact then).
    over: bool,
}

impl Voice {
    /// The panel is up (or coming).
    pub(crate) fn up(&self) -> bool {
        self.shape.is_some()
    }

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
            grow: Spring::ratio(Preset::Morph, 0.0),
            held: None,
            shape: None,
            dismissed: None,
            placing: 0,
            hover: false,
            rows: Vec::new(),
            leaving: None,
            moving: false,
            menu: CopyMenu::new(),
            over: false,
        }
    }

    /// The panel needs frames: it eases, scrolls, is leaving or its menu opens.
    pub fn moving(&self) -> bool {
        self.moving || self.menu.moving()
    }

    /// How far the panel is up (0..1), coming or going.
    pub fn presence(&self) -> f32 {
        self.grow.get().clamp(0.0, 1.0)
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

/// About how many characters the compact panel's one line holds (15 px sans in the input's width).
const COMPACT_CHARS: usize = 64;

/// The newest words of `text` on one line of about `max` characters: its last line, cut at a word
/// with an ellipsis in front when longer.
fn tail_line(text: &str, max: usize) -> String {
    let last = text.lines().rev().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
    let n = last.chars().count();
    if n <= max {
        return last.to_string();
    }
    let cut: String = last.chars().skip(n - (max - 1)).collect();
    let cut = match cut.find(' ') {
        Some(i) if i + 1 < cut.len() => &cut[i + 1..],
        _ => cut.as_str(),
    };
    format!("…{cut}")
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
    menu.on_ask(i18n::t("m_ask_selection").sentence(), move |text, _window, cx| {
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
        d.top_0().rounded_t(px(PANEL_R))
    } else {
        d.bottom_0().rounded_b(px(PANEL_R))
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
        if matches!(self.island.top(), Some(Top::Launcher | Top::Settings | Top::Menu | Top::Sessions | Top::Away | Top::Queue | Top::Artifacts)) || v.dismissed == Some(self.conversation_end()) {
            return None;
        }
        // The pointer on the panel, or on the dock while the panel is up (it never pops up on its own).
        if v.hover || (v.shape.is_some() && (self.desk.dock_hover || v.menu.is_open())) {
            return Some(Shape::Full);
        }
        // With the speech bubble on, the reply of the user's turn and the wait for it are the bubble's
        // and the companion's (companion.rs); notices still show here.
        let bubble = self.bubble_owns_reply();
        let reading = self.caption.as_ref().map_or(false, |c| c.visible() && !c.progress && c.until.is_some() && c.label != i18n::t("heartbeat") && !(bubble && c.label == i18n::t("agent")));
        let own_turn = self.current_kind == PromptKind::User && matches!(self.state, AgentState::Thinking | AgentState::Permission) && !bubble;
        // Over a window the user's own turn shows once the reply writes, compact, following its newest
        // words, unless the Plan Strip shows it (plan.rs).
        let writing = own_turn && self.streaming.is_some() && !self.plan_up();
        match (over_windows, reading, own_turn) {
            (true, true, _) => Some(Shape::Compact),
            (true, _, true) if writing => Some(Shape::Compact),
            (false, true, _) | (false, _, true) => Some(Shape::Full),
            _ => None,
        }
    }

    /// The conversation wants the place above the dock this frame (as of the last frame's window
    /// cover), for the one-panel stage.
    pub(crate) fn voice_wanted(&self) -> bool {
        self.voice_shape(self.island.voice.over).is_some() && !self.voice_rows().is_empty()
    }

    /// The voice panel standing on `top` (the Island's live top edge; `vh` is the dock surface's
    /// height, for the windows under it), with the panel's body for the Island's silhouette while it
    /// is up, coming or going. Records the panel's rect in the input region while it is up.
    pub(crate) fn render_voice(&mut self, vw: f32, vh: f32, top: f32, cx: &mut Context<Self>) -> (Vec<AnyElement>, Option<Placed>) {
        let (x, w) = panel_span(vw, self.desk.dock_full_w);
        let bottom = top;
        let over = self.running.window_over((x, bottom - PANEL_H, w, PANEL_H), vh);
        self.island.voice.over = over;
        // Another panel holds the place above the dock (island.rs `Stage`): the conversation stands
        // down until it goes, and comes back then if it is still being read.
        let yields = self.island.stage.winner().is_some_and(|p| p != Panel::Voice);
        let mut rows = match self.voice_shape(over).filter(|_| !yields) {
            Some(_) => self.voice_rows(),
            None => Vec::new(),
        };
        let shape = self.voice_shape(over).filter(|_| !rows.is_empty() && !yields);
        if shape == Some(Shape::Compact) {
            // A reply still writing shows its newest words; a finished one its start.
            let writing = self.streaming.is_some() && matches!(self.state, AgentState::Thinking | AgentState::Permission);
            rows = rows
                .pop()
                .map(|r| Row { older: false, text: if writing && r.who == Who::Agent { tail_line(&r.text, COMPACT_CHARS) } else { r.text.clone() }, ..r })
                .into_iter()
                .collect();
        }
        let reduce = look().reduce_motion;
        let typing = self.desk.typing;
        let dock_w = self.desk.dock_w;
        let v = &mut self.island.voice;
        let dt = os_ui::reveal::paced(v.clock.tick(), os_ui::motion::mode());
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
                // Leaving: the panel folds back into the Island the way it came, with its last rows.
                v.leaving = Some(was);
                v.grow.to_with(0.0, Preset::Close);
                v.hover = false;
            }
            (None, Some(_)) => {
                // Coming (or back while still leaving: it grows on from where it is).
                v.leaving = None;
                v.placing = 3;
                v.follow = true;
                v.h.snap(h);
                v.grow.to_with(1.0, Preset::Morph);
            }
            (Some(_), Some(_)) => v.h.to(h),
            (None, None) => {}
        }
        v.shape = shape;
        v.bottom = bottom;
        let mut moving = v.h.step(dt, reduce);
        moving |= v.grow.step(dt, reduce);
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
        if shape.is_some() {
            v.rows = rows.clone();
        } else if v.leaving.is_some() && v.grow.at_rest() {
            // Folded away.
            v.leaving = None;
            v.rows.clear();
        }
        moving |= v.scroll.step(dt, reduce);
        v.moving = moving || v.placing > 0;
        if !v.moving {
            v.clock.rest();
        }
        // The full rect, and the drawn one: grown out of the middle of the edge it stands on. While the
        // input is open the panel never overhangs it (the dock's spring may trail by a pixel).
        let full_h = v.h.get().round();
        let p = v.presence();
        let (dw, dh) = grown(p, w, full_h);
        let dw = if typing && dock_w > 0.0 { dw.min(dock_w) } else { dw };
        let (dx, dy) = (vw / 2.0 - dw / 2.0, bottom - dh);
        let drawn = match (shape, v.leaving) {
            (Some(s), _) => Some((s, rows)),
            (None, Some(s)) => Some((s, v.rows.clone())),
            (None, None) => None,
        };
        let live = shape.is_some();
        if live {
            // The full rect: a click lands while it is still growing.
            self.desk.hit.push((x, bottom - full_h, w, full_h));
        }
        let mut out = Vec::new();
        let mut body = None;
        if let Some((s, rows)) = drawn.filter(|_| dw >= 0.5 && dh >= 0.5) {
            let content_y = (bottom - full_h).round() - dy;
            out.push(self.render_panel(&rows, s, (dx, dy, dw, dh), (x - dx, content_y, w, full_h), reveal(p), live, cx));
            body = Some(body_of((dx, dy, dw, dh), w, full_h));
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

    /// The panel's content, laid out at its full size (`content`: left and top inside the drawn rect,
    /// width, height) and clipped to the rect drawn this frame (`clip`), at `alpha`, rising the last
    /// few px into place as it is revealed. `live`: the panel is up and takes the pointer (a leaving
    /// one only shows its last rows).
    #[allow(clippy::too_many_arguments)]
    fn render_panel(&self, rows: &[Row], shape: Shape, clip: (f32, f32, f32, f32), content: (f32, f32, f32, f32), alpha: f32, live: bool, cx: &mut Context<Self>) -> AnyElement {
        let v = &self.island.voice;
        let (cx0, cy0, w, h) = content;
        let full = shape == Shape::Full;
        let scroll = if full { v.scroll.get() } else { 0.0 };
        let m = v.measure.get();
        let above = full && scroll > 0.5;
        // Following the end, nothing waits below: no fade over the newest line.
        let below = live && full && !v.follow && m.h - scroll > h - 2.0 * PAD_Y + 0.5;
        let measure = (live && full).then(|| v.measure.clone());
        let col = if live { column(rows, shape, v.anchor, scroll, measure, Some(cx)) } else { column(rows, shape, v.anchor, scroll, None, None) };
        let mut inner = div()
            .absolute()
            .left(px(cx0))
            .top(px(cy0 + (1.0 - alpha) * REVEAL_SHIFT))
            .w(px(w))
            .h(px(h))
            .opacity(alpha)
            .child(col)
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
            inner = inner.child(round_key("voice-latest", Icon::ArrowDown, "voice_latest").right(px(10.0)).bottom(px(10.0)).on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _e, _w, cx| {
                    this.island.voice.latest();
                    cx.stop_propagation();
                    cx.notify();
                }),
            ));
        }
        // The Island's silhouette draws the panel's material: here only its content, clipped to its shape.
        let (x, y, cw, ch) = clip;
        let panel = div()
            .absolute()
            .left(px(x))
            .top(px(y))
            .w(px(cw))
            .h(px(ch))
            .overflow_hidden()
            .rounded_t(px(PANEL_R.min(ch / 2.0)))
            .id("voice")
            .child(inner);
        if !live {
            return panel.into_any_element();
        }
        panel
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
            .into_any_element()
    }
}

/// The panel's body in the Island's silhouette: the rect drawn this frame (`drawn`: x, y, w, h) with
/// the panels' radius, its content laid out `w` x `full_h`.
fn body_of(drawn: (f32, f32, f32, f32), w: f32, full_h: f32) -> Placed {
    let (x, y, dw, dh) = drawn;
    Placed { slot: Slot::Voice, x, y, w: dw, h: dh, r: PANEL_R, top_r: PANEL_R, content_w: w, content_h: full_h, alpha: 1.0 }
}

/// The panel's left edge and width on a screen `vw` wide over a column `column_w` wide (dock.rs
/// `column`): exactly the column, as wide as the open input and the Plan Strip it stands on, one
/// silhouette with no ledge at the seam. The column is the base the panels above the dock stand on, so
/// the panel is not snapped to the panel size scale: a step wider than the input laid its content out
/// wider than the input clamps the drawn panel to, shifting it left and cutting its right keys.
fn panel_span(vw: f32, column_w: f32) -> (f32, f32) {
    let w = column_w.round();
    (vw / 2.0 - w / 2.0, w)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_panel_is_as_wide_as_the_input_it_stands_on() {
        for vw in [1920.0, 1600.0, 1366.0, 1280.0, 1024.0, 800.0] {
            for slots in [4, 6, 8, 10] {
                let c = crate::dock::column(vw, slots, None);
                let (x, w) = panel_span(vw, c.w);
                // Laid out at the input's width (which clamps the drawn panel while typing): its content
                // keeps its padding and keys inside, centred like the input.
                assert_eq!(w, c.input.round(), "{vw} / {slots}: {w} vs the input's {}", c.input);
                assert_eq!(x, (vw - w) / 2.0);
            }
            // Widened for the Plan Strip: as wide as the strip under it.
            let c = crate::dock::column(vw, 6, Some(12));
            assert_eq!(panel_span(vw, c.w).1, c.w.round());
        }
    }

    #[test]
    fn the_panel_rounds_its_top_corners_like_the_dock() {
        // At 1920x1080 an 8 px panel corner over the dock's 24 px read as square.
        for vw in [1920.0, 1366.0, 800.0] {
            let c = crate::dock::column(vw, 6, None);
            let (x, w) = panel_span(vw, c.w);
            let body = body_of((x, 600.0, w, PANEL_H), w, PANEL_H);
            assert_eq!(body.top_r, style::RADIUS_STACK);
            let dock = Placed { slot: Slot::Dock, x, y: 600.0 + PANEL_H, w, h: 64.0, r: style::RADIUS_BODY, top_r: 0.0, content_w: w, content_h: 64.0, alpha: 1.0 };
            let contour = crate::island::contour_for_test(&[dock, body]);
            // Walked clockwise from the top-left: the first two corners are the panel's top.
            assert_eq!(contour[0].2, style::RADIUS_STACK, "{vw}: top-left");
            assert_eq!(contour[1].2, style::RADIUS_STACK, "{vw}: top-right");
        }
        // The compact panel is still rounded on both top corners, never past half its height.
        let body = body_of((0.0, 0.0, 600.0, COMPACT_H), 600.0, COMPACT_H);
        let contour = crate::island::contour_for_test(&[body]);
        assert!(contour[0].2 > 0.0 && contour[0].2 <= COMPACT_H / 2.0);
    }

    #[test]
    fn the_panel_follows_the_reply_stops_on_a_wheel_up_and_resumes_at_the_end() {
        let mut v = Voice::new();
        v.max = 200.0;
        v.latest();
        assert!(v.follow);
        // A wheel up: the reader stays where they are while the reply grows.
        v.wheel(60.0);
        assert!(!v.follow);
        assert_eq!(v.scroll.target(), 140.0);
        // Back down to the end: following again.
        v.wheel(-80.0);
        assert!(v.follow);
        assert_eq!(v.scroll.target(), 200.0);
    }

    #[test]
    fn the_compact_line_shows_the_newest_words_of_a_writing_reply() {
        assert_eq!(tail_line("Short reply.", 64), "Short reply.");
        assert_eq!(tail_line("First paragraph.\n\nSecond one is here.", 64), "Second one is here.");
        let long = "one two three four five six seven eight nine ten eleven twelve thirteen fourteen";
        let t = tail_line(long, 30);
        assert!(t.starts_with('…') && long.ends_with(&t[3..]), "{t}");
        assert!(t.chars().count() <= 30);
        // Cut at a word: never half a word after the ellipsis.
        assert!(long.split(' ').any(|w| t[3..].starts_with(w)));
    }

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
    fn the_panel_buds_from_the_middle_and_grows_to_the_input_width() {
        let (w, h) = (640.0, 120.0);
        assert_eq!(grown(0.0, w, h), (BUD_W, 0.0));
        assert_eq!(grown(1.0, w, h), (w, h));
        // A spring's overshoot or undershoot never takes it past either end.
        assert_eq!(grown(1.04, w, h), (w, h));
        assert_eq!(grown(-0.02, w, h), (BUD_W, 0.0));
        // Both axes grow together and only grow.
        let mut last = (0.0, -1.0);
        for i in 0..=20 {
            let (gw, gh) = grown(i as f32 / 20.0, w, h);
            assert!(gw >= last.0 && gh > last.1, "{i}: {gw}x{gh} after {last:?}");
            last = (gw, gh);
        }
        // A panel narrower than a bud is a bud of its own width.
        assert_eq!(grown(0.0, 60.0, h).0, 60.0);
    }

    #[test]
    fn closing_walks_the_opening_path_backwards() {
        // The shape is a function of presence only: whatever drives it down passes through the same
        // sizes it grew through, so no part slides against another.
        for i in 0..=50 {
            let p = i as f32 / 50.0;
            let up = grown(p, 640.0, 154.0);
            let down = grown(1.0 - (1.0 - p), 640.0, 154.0);
            assert!((up.0 - down.0).abs() < 1e-3 && (up.1 - down.1).abs() < 1e-3);
        }
    }

    #[test]
    fn the_panel_never_overhangs_the_input_while_both_open_or_close() {
        // The input (closed width to full width) and the panel (bud to full width) on the same preset:
        // the panel starts narrower and covers its longer travel in the same normalized time.
        let (closed, full) = (520.0, 640.0);
        for preset in [Preset::Morph, Preset::Close] {
            for i in 0..=60 {
                let q = preset.response_at(i as f32 / 100.0);
                let dock = closed + (full - closed) * q;
                let (panel, _) = grown(q, full, 100.0);
                assert!(panel <= dock + 1e-3, "{preset:?} at {i}: panel {panel} over dock {dock}");
            }
        }
    }

    #[test]
    fn the_seam_eases_from_round_to_flat() {
        let r = style::RADIUS_BODY;
        assert_eq!(seam_r(0.0, r), r);
        assert_eq!(seam_r(1.0, r), 0.0);
        assert_eq!(seam_r(1.2, r), 0.0);
        assert_eq!(seam_r(-0.1, r), r);
        // No step anywhere: neighbouring presences give neighbouring radii.
        for i in 0..100 {
            let (a, b) = (seam_r(i as f32 / 100.0, r), seam_r((i + 1) as f32 / 100.0, r));
            assert!(b <= a && a - b <= r / 100.0 + 1e-4, "{i}: {a} -> {b}");
        }
    }

    #[test]
    fn clean_keeps_paragraphs() {
        assert_eq!(clean("  **Hi**  there \n\n\n\nNext line  \nmore "), "Hi  there\n\nNext line\nmore");
    }
}
