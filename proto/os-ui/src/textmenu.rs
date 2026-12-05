//! The right-click menu of the shared text input: a Popover-glass mini-island that grows from a bud at
//! the pointer (POP; two steps on Lean), its rows sharing one highlight slab that slides to the hovered
//! row (SLAB), each row with a line icon, a mono label and its shortcut keycap. Unavailable commands
//! stay in place, dimmed. The model lives here; `input.rs` owns it and wires the commands.
//!
//! [`CopyMenu`] is the same menu for text that can't be edited (messages, notes): COPY takes the whole
//! text, and a host may add "ask the agent about this".
use std::rc::Rc;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use gpui::{
    anchored, deferred, div, point, prelude::*, px, size, AnyElement, App, Bounds, ClipboardItem, MouseButton, Pixels, Point, SharedString, Size, WeakEntity,
    Window,
};

use crate::icons::{icon, Icon};
use crate::look::{look, Tier};
use crate::motion::{conceal, melt, reveal, Animated, Clock, Preset, RectSpring, Spring, REVEAL_SHIFT};
use crate::style;

const MENU_W: f32 = 236.0;
const ITEM_H: f32 = 30.0;
const SEP_H: f32 = 9.0;
const PAD: f32 = 6.0;
/// Kept between the menu and the window's edges.
const MARGIN: f32 = 8.0;
/// The menu grows out of a pill this size at the pointer.
const BUD: f32 = 24.0;
/// On Lean the menu opens in two steps: half grown, then whole after this long.
const LEAN_STEP: Duration = Duration::from_millis(40);

/// What a row does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Command {
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    Delete,
    SelectAll,
    /// The host's "ask the agent about the selection" (shell only).
    Ask,
}

impl Command {
    fn icon(self) -> Icon {
        match self {
            Command::Undo => Icon::Undo,
            Command::Redo => Icon::Redo,
            Command::Cut => Icon::Cut,
            Command::Copy => Icon::Copy,
            Command::Paste => Icon::Paste,
            Command::Delete => Icon::Erase,
            Command::SelectAll => Icon::SelectAll,
            Command::Ask => Icon::Sparkles,
        }
    }

    /// The label, in sentence case (Turkish and English written out).
    fn label(self) -> &'static str {
        let (en, tr) = match self {
            Command::Undo => ("Undo", "Geri al"),
            Command::Redo => ("Redo", "Yinele"),
            Command::Cut => ("Cut", "Kes"),
            Command::Copy => ("Copy", "Kopyala"),
            Command::Paste => ("Paste", "Yapıştır"),
            Command::Delete => ("Delete", "Sil"),
            Command::SelectAll => ("Select all", "Tümünü seç"),
            Command::Ask => ("", ""),
        };
        if turkish() {
            tr
        } else {
            en
        }
    }

    fn keys(self) -> &'static str {
        match self {
            Command::Undo => "CTRL Z",
            Command::Redo => "CTRL SHIFT Z",
            Command::Cut => "CTRL X",
            Command::Copy => "CTRL C",
            Command::Paste => "CTRL V",
            Command::Delete => "DEL",
            Command::SelectAll => "CTRL A",
            Command::Ask => "",
        }
    }
}

/// The UI language, as every app reads it: `OS_LANG`, else `~/.config/os/settings.json` `lang`.
fn turkish() -> bool {
    static TR: OnceLock<bool> = OnceLock::new();
    *TR.get_or_init(|| {
        let from_file = || {
            let path = std::path::Path::new(&std::env::var_os("HOME")?).join(".config/os/settings.json");
            let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()?;
            v["lang"].as_str().map(str::to_string)
        };
        std::env::var("OS_LANG").ok().filter(|l| !l.is_empty()).or_else(from_file).is_some_and(|l| l.starts_with("tr"))
    })
}

/// A row: a command and whether it can run now. `None` draws a separator.
pub(crate) type Row = Option<(Command, bool)>;

/// The host's "ask the agent about this": its menu label (in the UI's language and case) and what it
/// does with the text.
pub(crate) type Ask = (SharedString, Rc<dyn Fn(String, &mut Window, &mut App)>);

/// The open menu.
pub(crate) struct TextMenu {
    rows: Vec<Row>,
    /// The host's words for `Command::Ask`.
    ask_label: Option<SharedString>,
    /// Rows show their shortcut keycaps (not where the keys don't apply).
    legend: bool,
    /// Where it ends up (window coordinates) and the pill it grows from.
    target: Bounds<Pixels>,
    bud: Bounds<Pixels>,
    /// It opens downwards from the pointer (or upwards when there is no room below).
    down: bool,
    rect: Option<RectSpring>,
    hover: Option<usize>,
    slab: Spring,
    slab_row: Option<usize>,
    clock: Clock,
    opened: Instant,
    moving: bool,
    /// Closing (os_ui::reveal's close): the rect it had and its content's opacity when it began. It
    /// tucks into its bud, the rows gone by a third of the way, the glass melting at the end; it takes
    /// no input meanwhile.
    leaving: Option<(Bounds<Pixels>, f32)>,
    alpha: f32,
}

impl TextMenu {
    pub(crate) fn new(rows: Vec<Row>, ask_label: Option<SharedString>, pointer: Point<Pixels>, viewport: Size<Pixels>) -> Self {
        let h = height(&rows);
        let (vw, vh) = (f32::from(viewport.width), f32::from(viewport.height));
        let (px_, py) = (f32::from(pointer.x), f32::from(pointer.y));
        let x = px_.min(vw - MENU_W - MARGIN).max(MARGIN);
        let down = py + h + MARGIN < vh;
        let y = if down { py } else { (py - h).max(MARGIN) };
        let bud_x = px_.clamp(x, x + MENU_W - BUD);
        Self {
            rows,
            ask_label,
            legend: true,
            target: Bounds::new(point(px(x), px(y)), size(px(MENU_W), px(h))),
            bud: Bounds::new(point(px(bud_x), px(if down { py } else { py - BUD / 2.0 })), size(px(BUD), px(BUD / 2.0))),
            down,
            rect: None,
            hover: None,
            slab: Spring::px(Preset::Slab, 0.0),
            slab_row: None,
            clock: Clock::new(),
            opened: Instant::now(),
            moving: true,
            leaving: None,
            alpha: 0.0,
        }
    }

    /// Starts closing: it tucks back into the bud it grew from (TUCK) and is gone once `gone`.
    pub(crate) fn leave(&mut self) {
        if self.leaving.is_some() {
            return;
        }
        let (bud, target) = (self.bud, self.target);
        let rect = self.rect.get_or_insert_with(|| RectSpring::new(Preset::Pop, target, style::RADIUS));
        let from = rect.bounds();
        rect.to_with(bud, style::RADIUS, Preset::Tuck);
        self.leaving = Some((from, self.alpha));
        self.hover = None;
        self.moving = true;
    }

    /// Closed and folded away: the host drops it.
    pub(crate) fn gone(&self) -> bool {
        self.leaving.is_some() && !self.moving
    }

    /// The rows without their shortcut keycaps.
    fn without_legend(mut self) -> Self {
        self.legend = false;
        self
    }

    /// Where the menu is drawn once grown (a layer surface adds it to its input region).
    pub(crate) fn bounds(&self) -> Bounds<Pixels> {
        self.target
    }

    /// The menu still grows or its slab slides: the window wants another frame.
    pub(crate) fn moving(&self) -> bool {
        self.moving
    }

    /// The pointer moved to `position` (window coordinates): the row under it takes the highlight;
    /// separators, rows that cannot run and the outside take none. True when the highlight changed.
    pub(crate) fn hover_at(&mut self, position: Point<Pixels>) -> bool {
        let y = f32::from(position.y - self.target.origin.y);
        let inside = self.target.contains(&position);
        let row = self.tops().into_iter().zip(&self.rows).position(|(top, row)| inside && row.is_some() && y >= top && y < top + ITEM_H);
        let hover = row.filter(|&i| enabled(&self.rows, i));
        let changed = hover != self.hover;
        self.hover = hover;
        changed
    }

    /// Moves the keyboard selection to the next (or previous) row that can run.
    pub(crate) fn move_hover(&mut self, delta: isize) {
        let live: Vec<usize> = (0..self.rows.len()).filter(|&i| enabled(&self.rows, i)).collect();
        if live.is_empty() {
            return;
        }
        let at = self.hover.and_then(|h| live.iter().position(|&r| r == h));
        let next = match at {
            Some(p) => (p as isize + delta).rem_euclid(live.len() as isize) as usize,
            None if delta < 0 => live.len() - 1,
            None => 0,
        };
        self.hover = Some(live[next]);
    }

    pub(crate) fn hovered(&self) -> Option<Command> {
        self.hover.and_then(|h| self.rows.get(h).copied().flatten()).map(|(c, _)| c)
    }

    /// Top of each row inside the menu.
    fn tops(&self) -> Vec<f32> {
        let mut y = PAD;
        self.rows
            .iter()
            .map(|r| {
                let top = y;
                y += if r.is_some() { ITEM_H } else { SEP_H };
                top
            })
            .collect()
    }

    /// Advances one frame: the slab toward the hovered row and the rect from its bud toward the
    /// target. Returns the rect as drawn, its radius and how far it has grown (0..1).
    fn step(&mut self) -> (Bounds<Pixels>, f32, f32) {
        let reduce = look().reduce_motion;
        let full = look().tier == Tier::Full;
        let dt = self.clock.tick();
        if let Some((from, _)) = self.leaving {
            // Tucking away (paced on Lean, at once with reduce motion).
            let rect = self.rect.get_or_insert_with(|| RectSpring::new(Preset::Tuck, from, style::RADIUS));
            self.moving = rect.step(crate::reveal::paced(dt, crate::motion::mode()), reduce);
            let cur = rect.bounds();
            let total = spread(from, self.bud);
            let done = if total < 1.0 { 1.0 } else { 1.0 - spread(cur, self.bud) / total };
            if !self.moving {
                self.clock.rest();
            }
            return (cur, rect.radius(), done);
        }
        let slab_y = self.hover.and_then(|h| self.tops().get(h).copied()).unwrap_or(0.0);
        // A slab appearing jumps to its row; moving between rows it slides (Lean always jumps).
        if self.hover.is_some() && self.slab_row.is_some() && full {
            self.slab.to(slab_y);
        } else {
            self.slab.snap(slab_y);
        }
        self.slab_row = self.hover;
        let mut moving = self.slab.step(dt, reduce);
        let (bud, target) = (self.bud, self.target);
        let rect = self.rect.get_or_insert_with(|| RectSpring::new(Preset::Pop, bud, style::RADIUS));
        let drawn = if !full && !reduce {
            rect.snap(target, style::RADIUS);
            let half = self.opened.elapsed() < LEAN_STEP;
            moving |= half;
            if half {
                let b = mix(bud, target, 0.5);
                (b, style::RADIUS.min(f32::from(b.size.height) / 2.0), 0.0)
            } else {
                (target, style::RADIUS, 1.0)
            }
        } else {
            moving |= rect.step(dt, reduce);
            let cur = rect.bounds();
            let total = spread(bud, target);
            let travel = if total < 1.0 { 1.0 } else { 1.0 - spread(cur, target) / total };
            (cur, rect.radius(), travel)
        };
        self.moving = moving;
        if !moving {
            self.clock.rest();
        }
        drawn
    }

    /// The menu at this frame, placed in window coordinates and deferred above everything else.
    /// `on_move` gets the pointer's moves over the menu, `on_pick` a command that can run, `on_dismiss` a press
    /// anywhere outside.
    pub(crate) fn render(
        &mut self,
        on_move: Rc<dyn Fn(Point<Pixels>, &mut Window, &mut App)>,
        on_pick: Rc<dyn Fn(Command, &mut Window, &mut App)>,
        on_dismiss: Rc<dyn Fn(&mut Window, &mut App)>,
    ) -> AnyElement {
        let (cur, radius, travel) = self.step();
        let leaving = self.leaving;
        // Opening: the rows come in from 40% of the growth. Closing: they are gone by a third of the
        // tuck and the glass melts into the bud.
        let (alpha, glass_alpha) = match leaving {
            Some((_, from)) => (from * conceal(travel), melt(travel)),
            None => (reveal(travel), 1.0),
        };
        self.alpha = alpha;
        let leaving = leaving.is_some();
        let tier = look().tier;
        let glass = style::surface(style::Level::Popover, tier);
        let slab_y = self.slab.get();
        let hover = self.hover;
        let ask = self.ask_label.clone().unwrap_or_default();
        let legend = self.legend;
        let rows: Vec<AnyElement> = self
            .rows
            .iter()
            .enumerate()
            .map(|(i, row)| {
                let Some((command, live)) = *row else {
                    return div().h(px(SEP_H)).flex().items_center().px(px(10.0)).child(div().h(px(1.0)).w_full().bg(style::edge())).into_any_element();
                };
                let hot = live && hover == Some(i);
                let ink = if live { style::text() } else { style::faint() };
                let label: SharedString = if command == Command::Ask { ask.clone() } else { command.label().into() };
                let on_pick = on_pick.clone();
                div()
                    .h(px(ITEM_H))
                    .px(px(10.0))
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .text_color(ink)
                    .when(live, |d| d.cursor_pointer())
                    .child(icon(command.icon(), 14.0, if hot { style::text() } else if live { style::muted() } else { style::faint() }))
                    .child(div().flex_1().min_w_0().truncate().font_family(style::mono()).text_size(px(11.0)).child(label))
                    .when(legend && !command.keys().is_empty(), |d| d.child(keycap(command.keys(), live)))
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        cx.stop_propagation();
                        if live && !leaving {
                            on_pick(command, window, cx);
                        }
                    })
                    .into_any_element()
            })
            .collect();
        let content = div()
            .relative()
            .w(px(MENU_W))
            .h(self.target.size.height)
            .p(px(PAD))
            .flex()
            .flex_col()
            .when(hover.is_some(), |d| {
                d.child(div().absolute().left(px(PAD)).right(px(PAD)).top(px(slab_y)).h(px(ITEM_H)).rounded(px(10.0)).bg(style::key_hover()))
            })
            .children(rows);
        let menu = div()
            .id("os-text-menu")
            .occlude()
            .w(cur.size.width)
            .h(cur.size.height)
            .rounded(px(radius))
            .overflow_hidden()
            .bg(glass.fill)
            .border_1()
            .border_color(glass.edge)
            .when(glass_alpha < 1.0, |d| d.opacity(glass_alpha))
            .when_some(style::shadow_island(tier), |d, s| {
                d.shadow(vec![gpui::BoxShadow {
                    color: style::shadow_color(s.alpha),
                    offset: point(px(s.x), px(s.y)),
                    blur_radius: px(s.blur),
                    spread_radius: px(0.0),
                    inset: false,
                }])
            })
            .when(!leaving, |d| d.on_mouse_down_out(move |_, window, cx| on_dismiss(window, cx)))
            .on_mouse_move(move |event, window, cx| on_move(event.position, window, cx))
            // Presses on the menu itself go nowhere else (not to the input, not to a surface below).
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left(px(radius))
                    .right(px(radius))
                    .h(px(1.0))
                    .bg(gpui::linear_gradient(90.0, gpui::linear_color_stop(glass.bevel_l, 0.0), gpui::linear_color_stop(glass.bevel_r, 1.0))),
            )
            // Laid out at its final size, anchored to the corner it grows from (motion.rs "Morphing
            // containers": revealed from 40% of the travel).
            .child(
                div()
                    .absolute()
                    .left(self.target.origin.x - cur.origin.x)
                    .when(self.down, |d| d.top(px(-(1.0 - alpha) * REVEAL_SHIFT)))
                    .when(!self.down, |d| d.bottom(px(-(1.0 - alpha) * REVEAL_SHIFT)))
                    .opacity(alpha)
                    .child(content),
            );
        // Priority 1: the shell's one deferred element (surfaces.rs "Stacking"); it draws over every
        // other element of its surface, tooltips excepted.
        deferred(anchored().position(cur.origin).child(menu)).with_priority(1).into_any_element()
    }
}

/// A right-click menu for read-only text, kept by its host view: [`CopyMenu::open`] on a right click,
/// [`CopyMenu::render`] among the view's children each frame (it draws above everything), and while
/// [`CopyMenu::moving`] the view wants frames. COPY puts the whole text on the clipboard.
#[derive(Default)]
pub struct CopyMenu {
    open: Option<(TextMenu, String)>,
    /// A closed menu tucking away (`TextMenu::leave`).
    leaving: Option<TextMenu>,
    ask: Option<Ask>,
}

impl CopyMenu {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds "ask the agent about this" under `label` (already in the UI's language and case); `ask`
    /// gets the text.
    pub fn on_ask(&mut self, label: impl Into<SharedString>, ask: impl Fn(String, &mut Window, &mut App) + 'static) {
        self.ask = Some((label.into(), Rc::new(ask)));
    }

    /// Opens the menu at `pointer` (window coordinates) for `text`, replacing an open one.
    pub fn open(&mut self, text: impl Into<String>, pointer: Point<Pixels>, viewport: Size<Pixels>) {
        self.close();
        let text = text.into();
        let mut rows: Vec<Row> = vec![Some((Command::Copy, !text.is_empty()))];
        if self.ask.is_some() {
            rows.push(None);
            rows.push(Some((Command::Ask, !text.trim().is_empty())));
        }
        let label = self.ask.as_ref().map(|(label, _)| label.clone());
        self.open = Some((TextMenu::new(rows, label, pointer, viewport).without_legend(), text));
    }

    /// Closes the menu (it tucks away, taking no input); true when it was open.
    pub fn close(&mut self) -> bool {
        let Some((mut menu, _)) = self.open.take() else { return false };
        menu.leave();
        self.leaving = Some(menu);
        true
    }

    pub fn is_open(&self) -> bool {
        self.open.is_some()
    }

    /// The open menu's bounds (a layer surface that limits its input region must add them).
    pub fn bounds(&self) -> Option<Bounds<Pixels>> {
        self.open.as_ref().map(|(menu, _)| menu.bounds())
    }

    /// The menu grows, tucks away or its highlight slides: the host wants another frame.
    pub fn moving(&self) -> bool {
        self.open.as_ref().is_some_and(|(menu, _)| menu.moving()) || self.leaving.as_ref().is_some_and(|m| !m.gone())
    }

    /// The open menu as an element. `owner` is the view that keeps it and `menu` finds it there (None:
    /// it has gone with what it was opened on).
    pub fn render<T: 'static>(&mut self, owner: WeakEntity<T>, menu: fn(&mut T) -> Option<&mut CopyMenu>) -> Option<AnyElement> {
        let leaving = self.leaving.as_mut().map(|m| m.render(Rc::new(|_, _, _| {}), Rc::new(|_, _, _| {}), Rc::new(|_, _| {})));
        if self.leaving.as_ref().is_some_and(TextMenu::gone) {
            self.leaving = None;
        }
        let Some((open, _)) = self.open.as_mut() else { return leaving };
        let (hover, pick) = (owner.clone(), owner.clone());
        let el = open.render(
            Rc::new(move |position, _window, cx| {
                let _ = hover.update(cx, |view, cx| {
                    if menu(view).and_then(|m| m.open.as_mut()).is_some_and(|(m, _)| m.hover_at(position)) {
                        cx.notify();
                    }
                });
            }),
            Rc::new(move |command, window, cx| {
                let taken = pick
                    .update(cx, |view, cx| {
                        cx.notify();
                        let m = menu(view)?;
                        // The picked menu tucks away like a dismissed one.
                        let (mut gone, text) = m.open.take()?;
                        gone.leave();
                        m.leaving = Some(gone);
                        Some((text, m.ask.as_ref().map(|(_, ask)| ask.clone())))
                    })
                    .ok()
                    .flatten();
                let Some((text, ask)) = taken else { return };
                match command {
                    Command::Copy => cx.write_to_clipboard(ClipboardItem::new_string(text)),
                    // Outside the owner's update: the host's ask may update the owner itself.
                    Command::Ask => {
                        if let Some(ask) = ask {
                            ask(text, window, cx);
                        }
                    }
                    _ => {}
                }
            }),
            Rc::new(move |_window, cx| {
                let _ = owner.update(cx, |view, cx| {
                    if menu(view).is_some_and(CopyMenu::close) {
                        cx.notify();
                    }
                });
            }),
        );
        Some(match leaving {
            Some(l) => div().child(l).child(el).into_any_element(),
            None => el,
        })
    }
}

fn enabled(rows: &[Row], i: usize) -> bool {
    matches!(rows.get(i), Some(Some((_, true))))
}

fn height(rows: &[Row]) -> f32 {
    PAD * 2.0 + rows.iter().map(|r| if r.is_some() { ITEM_H } else { SEP_H }).sum::<f32>()
}

/// A shortcut legend: a small keycap, fainter than the label.
fn keycap(keys: &'static str, live: bool) -> gpui::Div {
    div()
        .flex_none()
        .h(px(18.0))
        .px(px(5.0))
        .flex()
        .items_center()
        .rounded(px(style::RADIUS_KEY_SMALL))
        .bg(style::keycap().fill)
        .border_1()
        .border_color(style::keycap().edge)
        .font_family(style::mono())
        .text_size(px(9.0))
        .text_color(if live { style::muted() } else { style::faint() })
        .child(keys)
}

/// The largest coordinate difference between two rects.
fn spread(a: Bounds<Pixels>, b: Bounds<Pixels>) -> f32 {
    let d = |p: Pixels, q: Pixels| f32::from(p - q).abs();
    d(a.origin.x, b.origin.x).max(d(a.origin.y, b.origin.y)).max(d(a.size.width, b.size.width)).max(d(a.size.height, b.size.height))
}

fn mix(a: Bounds<Pixels>, b: Bounds<Pixels>, t: f32) -> Bounds<Pixels> {
    let l = |p: Pixels, q: Pixels| p + (q - p) * t;
    Bounds::new(point(l(a.origin.x, b.origin.x), l(a.origin.y, b.origin.y)), size(l(a.size.width, b.size.width), l(a.size.height, b.size.height)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows() -> Vec<Row> {
        vec![Some((Command::Undo, false)), None, Some((Command::Cut, true)), Some((Command::Copy, false)), Some((Command::Paste, true))]
    }

    #[test]
    fn keyboard_hover_skips_separators_and_disabled_rows() {
        let mut m = TextMenu::new(rows(), None, point(px(100.0), px(100.0)), size(px(800.0), px(600.0)));
        m.move_hover(1);
        assert_eq!(m.hovered(), Some(Command::Cut));
        m.move_hover(1);
        assert_eq!(m.hovered(), Some(Command::Paste));
        m.move_hover(1);
        assert_eq!(m.hovered(), Some(Command::Cut));
        m.move_hover(-1);
        assert_eq!(m.hovered(), Some(Command::Paste));
        // Rows from the top: undo 6..36 (disabled), separator 36..45, cut 45..75, copy, paste.
        let at = |y: f32| point(px(150.0), px(100.0 + y));
        assert!(m.hover_at(at(50.0)));
        assert_eq!(m.hovered(), Some(Command::Cut));
        assert!(!m.hover_at(at(60.0)));
        m.hover_at(at(10.0));
        assert_eq!(m.hovered(), None);
        m.hover_at(at(110.0));
        assert_eq!(m.hovered(), Some(Command::Paste));
        m.hover_at(at(40.0));
        assert_eq!(m.hovered(), None);
        m.hover_at(point(px(20.0), px(150.0)));
        assert_eq!(m.hovered(), None);
    }

    #[test]
    fn the_copy_menu_offers_copy_and_the_hosts_ask() {
        let view = size(px(800.0), px(600.0));
        let mut menu = CopyMenu::new();
        menu.open("hello", point(px(100.0), px(100.0)), view);
        let (m, text) = menu.open.as_mut().unwrap();
        assert_eq!(text, "hello");
        assert!(!m.legend);
        m.move_hover(1);
        assert_eq!(m.hovered(), Some(Command::Copy));
        m.move_hover(1);
        assert_eq!(m.hovered(), Some(Command::Copy));
        menu.on_ask("ASK", |_, _, _| {});
        menu.open("  ", point(px(100.0), px(100.0)), view);
        let (m, _) = menu.open.as_mut().unwrap();
        assert_eq!(m.rows, vec![Some((Command::Copy, true)), None, Some((Command::Ask, false))]);
        assert!(menu.close());
        assert!(!menu.is_open());
        assert!(!menu.close());
    }

    #[test]
    fn a_closed_menu_tucks_into_its_bud_then_is_gone() {
        let mut m = TextMenu::new(rows(), None, point(px(100.0), px(100.0)), size(px(800.0), px(600.0)));
        m.move_hover(1);
        m.leave();
        assert_eq!(m.hovered(), None, "no input on its way out");
        assert!(!m.gone() && m.moving());
        let start = Instant::now();
        let mut last = f32::MAX;
        while !m.gone() {
            assert!(start.elapsed() < Duration::from_secs(2), "never folded");
            std::thread::sleep(Duration::from_millis(4));
            let (cur, _, done) = m.step();
            let area = f32::from(cur.size.width) * f32::from(cur.size.height);
            assert!(area <= last + 1.0, "it only shrinks");
            assert!((0.0..=1.0).contains(&done));
            last = area;
        }
        assert!(last <= BUD * BUD / 2.0 + 1.0, "it ends as the bud");
        // A copy menu closed while another opens keeps both until the old one has folded.
        let mut c = CopyMenu::new();
        c.open("a", point(px(10.0), px(10.0)), size(px(800.0), px(600.0)));
        c.open("b", point(px(10.0), px(10.0)), size(px(800.0), px(600.0)));
        assert!(c.leaving.is_some() && c.is_open() && c.moving());
    }

    #[test]
    fn the_menu_stays_inside_the_window() {
        let view = size(px(800.0), px(600.0));
        let m = TextMenu::new(rows(), None, point(px(790.0), px(590.0)), view);
        let b = m.bounds();
        assert!(f32::from(b.right()) <= 800.0 - MARGIN + 0.01);
        assert!(f32::from(b.bottom()) <= 590.0 + 0.01);
        assert!(!m.down);
        let m = TextMenu::new(rows(), None, point(px(10.0), px(20.0)), view);
        assert!(m.down);
        assert_eq!(m.bounds().origin, point(px(10.0), px(20.0)));
    }
}
