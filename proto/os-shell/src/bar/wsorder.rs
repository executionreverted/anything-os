//! Reordering the cartridges by dragging them (bar/wstabs.rs). A press on a cartridge is a click until
//! the pointer has moved `THRESHOLD` px sideways; then it is a drag: the cartridge follows the pointer
//! along the row (clamped to it), the others ease aside into the gap it leaves, and letting go in the
//! row commits the new order through `os-ws order` (the Move left/right rows of the workspace menu run
//! the same command, wsmenu.rs). The bar shows the new order at once and the real numbers follow from
//! defs.json (workspaces.rs `bar_order`). Esc, or letting go off the row, cancels: the cartridges ease
//! back. No card opens and nothing switches while a drag lasts. The dragged cartridge has the hover fill
//! (the pressed one when it is the active workspace's), nothing else.
//!
//! The bar's surface keeps the pointer while the button is held (above or below its edge too), which
//! only window-level listeners see: they are registered only while a press lasts.
use crate::hyprws;
use crate::topbar::{Bar, BAR_H, KEY_GAP};
use gpui::{canvas, prelude::*, AnyElement, Context, MouseButton, MouseMoveEvent, MouseUpEvent, Window};
use os_ui::motion::{Animated, Clock, Preset, Spring};
use std::collections::HashMap;

/// How far the pointer moves sideways before a press is a drag (less is a click).
pub(crate) const THRESHOLD: f32 = 4.0;

/// A press on a cartridge, and the drag it may become.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Press {
    /// The cartridges' order (names) and seats (left, width; window x) when the press began.
    order: Vec<String>,
    seats: Vec<(f32, f32)>,
    /// The pressed one's place in `order`, its workspace number and whether it is the active one.
    from: usize,
    index: i64,
    active: bool,
    /// The pointer's x at the press and now.
    x0: f32,
    x: f32,
    dragging: bool,
}

impl Press {
    pub(crate) fn new(order: Vec<String>, seats: Vec<(f32, f32)>, from: usize, index: i64, active: bool, x: f32) -> Self {
        Self { order, seats, from, index, active, x0: x, x, dragging: false }
    }

    /// The pressed cartridge's name.
    pub(crate) fn name(&self) -> &str {
        &self.order[self.from]
    }

    /// The pointer moved to `x`. True when this move made the press a drag.
    pub(crate) fn moved(&mut self, x: f32) -> bool {
        self.x = x;
        let started = !self.dragging && is_drag(self.x0, x);
        self.dragging |= started;
        started
    }

    pub(crate) fn dragging(&self) -> bool {
        self.dragging
    }

    /// How far the dragged cartridge is drawn from its seat (clamped to the row).
    pub(crate) fn dx(&self) -> f32 {
        if self.dragging {
            clamp_dx(&self.seats, self.from, self.x - self.x0)
        } else {
            0.0
        }
    }

    /// The place it would take if let go now.
    pub(crate) fn to(&self) -> usize {
        slot_for(&self.seats, self.from, self.dx())
    }

    /// Where each other cartridge stands aside to now (by name).
    pub(crate) fn shifts(&self) -> Vec<(String, f32)> {
        let to = self.to();
        self.order.iter().enumerate().filter(|(i, _)| *i != self.from).map(|(i, n)| (n.clone(), shift_of(&self.seats, self.from, to, i))).collect()
    }

    /// Let go at `y` (window): the new order, or None (a click, off the row, or the same place).
    pub(crate) fn drop_at(&self, y: f32) -> Option<Vec<String>> {
        if !self.dragging || !(0.0..BAR_H).contains(&y) {
            return None;
        }
        let to = self.to();
        (to != self.from).then(|| reordered(&self.order, self.from, to))
    }

    /// Let go into the new order: how far the dragged cartridge is now from its new seat (it eases in
    /// from there).
    pub(crate) fn settle_from(&self) -> f32 {
        let to = self.to();
        let (left, w) = self.seats[self.from];
        let new_left = if to > self.from { self.seats[to].0 + self.seats[to].1 - w } else { self.seats[to].0 };
        left + self.dx() - new_left
    }
}

/// A sideways move of at least `THRESHOLD` px is a drag.
pub(crate) fn is_drag(x0: f32, x: f32) -> bool {
    (x - x0).abs() >= THRESHOLD
}

/// The drag `dx` kept inside the row: the cartridge's left edge no further left than the first seat's,
/// its right edge no further right than the last seat's.
pub(crate) fn clamp_dx(seats: &[(f32, f32)], from: usize, dx: f32) -> f32 {
    let (Some(first), Some(last), Some(&(left, w))) = (seats.first(), seats.last(), seats.get(from)) else { return 0.0 };
    let (lo, hi) = (first.0 - left, last.0 + last.1 - w - left);
    dx.clamp(lo.min(0.0), hi.max(0.0))
}

/// The place (in the order) of the cartridge at `from` drawn `dx` from its seat: past every cartridge
/// whose centre its leading edge has crossed (its right edge going right, its left edge going left), so
/// a wide cartridge reaches either end of the row too.
pub(crate) fn slot_for(seats: &[(f32, f32)], from: usize, dx: f32) -> usize {
    let Some(&(left, w)) = seats.get(from) else { return from };
    let (l, r) = (left + dx, left + dx + w);
    let centre = |i: usize| seats[i].0 + seats[i].1 / 2.0;
    let right = (from + 1..seats.len()).filter(|i| r > centre(*i)).count();
    let left = (0..from).filter(|i| l < centre(*i)).count();
    from + right - left
}

/// How far the cartridge at `i` stands aside while the one at `from` is over place `to`: the dragged
/// one's width and a gap, towards the place it left.
pub(crate) fn shift_of(seats: &[(f32, f32)], from: usize, to: usize, i: usize) -> f32 {
    let step = seats.get(from).map_or(0.0, |s| s.1) + KEY_GAP;
    if from < to && i > from && i <= to {
        -step
    } else if to < from && i >= to && i < from {
        step
    } else {
        0.0
    }
}

/// `order` with the item at `from` moved to `to`.
pub(crate) fn reordered(order: &[String], from: usize, to: usize) -> Vec<String> {
    let mut out = order.to_vec();
    if from < out.len() {
        let n = out.remove(from);
        out.insert(to.min(out.len()), n);
    }
    out
}

/// The press and the cartridges' easing offsets.
#[derive(Default)]
pub(crate) struct Reorder {
    pub(crate) press: Option<Press>,
    /// Each cartridge's offset from its seat (by name), easing to where it stands.
    springs: HashMap<String, Spring>,
    clock: Clock,
}

impl Reorder {
    pub(crate) fn dragging(&self) -> bool {
        self.press.as_ref().is_some_and(Press::dragging)
    }

    /// Each cartridge's offset now (by name), stepping the springs; true while one still moves.
    pub(crate) fn offsets(&mut self) -> (HashMap<String, f32>, bool) {
        let dt = self.clock.tick();
        let reduce = os_ui::look::look().reduce_motion;
        let mut moving = false;
        let mut out = HashMap::new();
        for (n, s) in self.springs.iter_mut() {
            moving |= s.step(dt, reduce);
            out.insert(n.clone(), s.get());
        }
        self.springs.retain(|_, s| !(s.at_rest() && s.get() == 0.0));
        // The dragged one follows the pointer itself.
        if let Some(p) = self.press.as_ref().filter(|p| p.dragging) {
            out.insert(p.name().to_string(), p.dx());
        }
        (out, moving)
    }

    /// A new ease after a rest starts its clock afresh (no long first step).
    fn wake(&mut self) {
        if self.springs.values().all(Spring::at_rest) {
            self.clock = Clock::new();
        }
    }

    /// The others head for where the drag puts them.
    fn retarget(&mut self) {
        self.wake();
        let Some(p) = &self.press else { return };
        for (n, to) in p.shifts() {
            self.springs.entry(n).or_insert_with(|| Spring::px(Preset::Slab, 0.0)).to(to);
        }
    }

    /// Everything eases back to its seat; the dragged one from where it was drawn.
    fn ease_back(&mut self, dragged: Option<(&str, f32)>) {
        self.wake();
        for s in self.springs.values_mut() {
            s.to(0.0);
        }
        if let Some((n, at)) = dragged {
            let mut s = Spring::px(Preset::Slab, at);
            s.to(0.0);
            self.springs.insert(n.to_string(), s);
        }
    }
}

impl Bar {
    /// A left press on the cartridge `name` (workspace `index`) at window x `x`.
    pub(crate) fn order_press(&mut self, name: &str, index: i64, active: bool, x: f32, window: &mut Window, cx: &mut Context<Self>) {
        let rects = self.ws_tabs.tab_rects();
        let shown = self.ws_tabs.shown.clone();
        let seats: Option<Vec<(f32, f32)>> = shown.iter().map(|(_, i)| rects.get(i).copied()).collect();
        let order: Vec<String> = shown.iter().map(|(n, _)| n.clone()).collect();
        let (Some(seats), Some(from)) = (seats, order.iter().position(|n| n == name)) else {
            // Not laid out yet: a plain click.
            return self.tab_click(index, active, cx);
        };
        self.ws_tabs.reorder.press = Some(Press::new(order, seats, from, index, active, x));
        // Esc reaches the bar while the button is held.
        self.focus_bar(window, cx);
        cx.notify();
    }

    /// The pointer moved with a press held.
    fn order_move(&mut self, x: f32, held: bool, cx: &mut Context<Self>) {
        if !held {
            // The release went elsewhere: nothing is dropped.
            self.order_cancel(cx);
            return;
        }
        let Some(p) = self.ws_tabs.reorder.press.as_mut() else { return };
        let started = p.moved(x);
        if started {
            // No card during a drag; an open one tucks away.
            self.ws_tabs.hover = None;
            self.ws_tabs.hover_gen += 1;
            if self.open_module().is_some() {
                self.close(cx);
            }
        }
        if self.ws_tabs.reorder.dragging() {
            self.ws_tabs.reorder.retarget();
            cx.notify();
        }
    }

    /// The button let go at (x, y): a click, a drop into a new order, or a drag that changes nothing.
    pub(crate) fn order_release(&mut self, x: f32, y: f32, cx: &mut Context<Self>) {
        let Some(mut p) = self.ws_tabs.reorder.press.take() else { return };
        p.moved(x);
        if !p.dragging() {
            return self.tab_click(p.index, p.active, cx);
        }
        match p.drop_at(y) {
            Some(order) => {
                // The new order shows at once; the others are at their new seats already.
                let r = &mut self.ws_tabs.reorder;
                r.springs.clear();
                r.ease_back(Some((p.name(), p.settle_from())));
                self.shell.update(cx, |shell, cx| {
                    shell.ws_reorder(order);
                    cx.notify();
                });
            }
            None => self.ws_tabs.reorder.ease_back(Some((p.name(), p.dx()))),
        }
        cx.notify();
    }

    /// Esc or a lost release: the drag ends where it began. True when there was one.
    pub(crate) fn order_cancel(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(p) = self.ws_tabs.reorder.press.take() else { return false };
        self.ws_tabs.reorder.ease_back(p.dragging().then(|| (p.name(), p.dx())));
        cx.notify();
        true
    }

    /// A click on a cartridge: switch to its workspace; on the active one, the overview.
    fn tab_click(&mut self, index: i64, active: bool, cx: &mut Context<Self>) {
        if self.peeking() {
            self.close(cx);
        }
        if !active {
            hyprws::focus(index);
        } else {
            // The active cartridge opens the workspace overview (overview.rs).
            self.shell.update(cx, |shell, cx| shell.toggle_overview(cx));
        }
    }

    /// While a press lasts: window-level listeners for the pointer and the button (see the module doc).
    pub(crate) fn order_listeners(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.ws_tabs.reorder.press.as_ref()?;
        let bar = cx.entity().downgrade();
        Some(
            canvas(
                |_, _, _| {},
                move |_, _, window, _| {
                    let b = bar.clone();
                    window.on_mouse_event(move |e: &MouseMoveEvent, phase, _w, cx| {
                        if phase != gpui::DispatchPhase::Bubble {
                            return;
                        }
                        let (x, held) = (f32::from(e.position.x), e.pressed_button == Some(MouseButton::Left));
                        let _ = b.update(cx, |bar, cx| bar.order_move(x, held, cx));
                    });
                    let b = bar.clone();
                    window.on_mouse_event(move |e: &MouseUpEvent, phase, _w, cx| {
                        if phase != gpui::DispatchPhase::Bubble || e.button != MouseButton::Left {
                            return;
                        }
                        let (x, y) = (f32::from(e.position.x), f32::from(e.position.y));
                        let _ = b.update(cx, |bar, cx| bar.order_release(x, y, cx));
                    });
                },
            )
            .absolute()
            .size_0()
            .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Four cartridges 40, 70, 40, 40 px wide, `KEY_GAP` apart, from x = 100.
    fn seats() -> Vec<(f32, f32)> {
        let mut x = 100.0;
        [40.0, 70.0, 40.0, 40.0]
            .into_iter()
            .map(|w| {
                let s = (x, w);
                x += w + KEY_GAP;
                s
            })
            .collect()
    }

    fn names() -> Vec<String> {
        ["work", "focus", "fun", "daily"].iter().map(|s| s.to_string()).collect()
    }

    fn press(from: usize) -> Press {
        let s = seats();
        let x = s[from].0 + s[from].1 / 2.0;
        Press::new(names(), s, from, from as i64 + 1, false, x)
    }

    #[test]
    fn a_small_move_is_still_a_click() {
        assert!(!is_drag(200.0, 203.9));
        assert!(!is_drag(200.0, 196.1));
        assert!(is_drag(200.0, 204.0));
        assert!(is_drag(200.0, 196.0));
        let mut p = press(1);
        let x0 = p.x0;
        assert!(!p.moved(x0 + 3.0) && !p.dragging());
        assert_eq!(p.dx(), 0.0, "below the threshold the cartridge stays put");
        assert_eq!(p.drop_at(20.0), None, "a click: nothing to reorder");
        assert!(p.moved(x0 + 5.0) && p.dragging());
        assert!(!p.moved(x0 + 1.0) && p.dragging(), "once a drag, always a drag (back near the start too)");
    }

    #[test]
    fn the_place_follows_the_pointer_past_each_centre() {
        let s = seats();
        // The second cartridge: 144..214; the centres are 120, 179, 238 and 282.
        assert_eq!(slot_for(&s, 1, 0.0), 1);
        assert_eq!(slot_for(&s, 1, 20.0), 1, "its right edge (234) not yet past the third's centre");
        assert_eq!(slot_for(&s, 1, 30.0), 2);
        assert_eq!(slot_for(&s, 1, 80.0), 3);
        assert_eq!(slot_for(&s, 1, -20.0), 1);
        assert_eq!(slot_for(&s, 1, -30.0), 0, "its left edge (114) past the first's centre");
        // Every place is reachable from every place, the wide one included, even clamped to the row.
        for from in 0..4 {
            for to in 0..4 {
                let c = s[to].0 + s[to].1 / 2.0;
                let dx = if to > from {
                    c + 1.0 - (s[from].0 + s[from].1)
                } else if to < from {
                    c - 1.0 - s[from].0
                } else {
                    0.0
                };
                assert_eq!(slot_for(&s, from, clamp_dx(&s, from, dx)), to, "{from} -> {to}");
                assert_eq!(slot_for(&s, from, clamp_dx(&s, from, if to > from { 9999.0 } else { -9999.0 })), if to > from { 3 } else { 0 });
            }
        }
    }

    #[test]
    fn the_drag_stays_in_the_row() {
        let s = seats();
        let right_end = s[3].0 + s[3].1;
        assert_eq!(clamp_dx(&s, 0, -50.0), 0.0, "the first cannot go further left");
        assert_eq!(s[0].0 + clamp_dx(&s, 0, 999.0) + s[0].1, right_end, "nor past the last's right edge");
        assert_eq!(s[1].0 + clamp_dx(&s, 1, -999.0), s[0].0);
        let mut p = press(2);
        p.moved(p.x0 + 5000.0);
        assert_eq!(p.to(), 3);
        assert_eq!(p.drop_at(BAR_H / 2.0), Some(["work", "focus", "daily", "fun"].iter().map(|s| s.to_string()).collect()));
    }

    #[test]
    fn the_others_stand_aside_into_the_gap() {
        let s = seats();
        let step = s[1].1 + KEY_GAP;
        // The second dragged over the fourth: the third and fourth move left by its width and a gap.
        assert_eq!((0..4).map(|i| shift_of(&s, 1, 3, i)).collect::<Vec<_>>(), vec![0.0, 0.0, -step, -step]);
        // Dragged over the first: the first moves right.
        assert_eq!((0..4).map(|i| shift_of(&s, 1, 0, i)).collect::<Vec<_>>(), vec![step, 0.0, 0.0, 0.0]);
        assert!((0..4).all(|i| shift_of(&s, 2, 2, i) == 0.0), "over its own place: nothing moves");
        let mut p = press(1);
        p.moved(p.x0 + 200.0);
        assert_eq!(p.shifts(), vec![("work".to_string(), 0.0), ("fun".to_string(), -step), ("daily".to_string(), -step)]);
        // Let go there: it eases into its new seat from where it was drawn.
        let new_left = s[3].0 + s[3].1 - s[1].1;
        assert_eq!(p.settle_from(), s[1].0 + p.dx() - new_left);
    }

    #[test]
    fn off_the_row_or_back_in_place_cancels() {
        let mut p = press(0);
        p.moved(p.x0 + 100.0);
        assert!(p.drop_at(BAR_H / 2.0).is_some());
        assert_eq!(p.drop_at(BAR_H + 30.0), None, "let go below the bar");
        assert_eq!(p.drop_at(-1.0), None, "or above it");
        p.moved(p.x0 - 3.0);
        assert!(p.dragging());
        assert_eq!(p.drop_at(BAR_H / 2.0), None, "back over its own place: the same order");
    }

    #[test]
    fn reordering_moves_one_name() {
        let n = names();
        assert_eq!(reordered(&n, 0, 3), vec!["focus", "fun", "daily", "work"]);
        assert_eq!(reordered(&n, 3, 0), vec!["daily", "work", "focus", "fun"]);
        assert_eq!(reordered(&n, 1, 1), n);
    }
}
