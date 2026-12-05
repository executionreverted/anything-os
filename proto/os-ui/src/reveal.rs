//! Reveal: the one open/close motion for every triggered surface (dropdowns, popovers, context
//! menus, cards, sheets, pickers). It is the top bar's dropdown morph (motion.rs "Morphing
//! containers") as a reusable state machine, so the shell, Settings and the apps open things the same
//! way:
//!
//! - **Open**: the shape grows from its trigger on MORPH (POP for a menu from a point); the content is
//!   laid out at its final size and fades in from 40% of the travel (`motion::reveal`), coming the
//!   last `REVEAL_SHIFT` px along the way it grows.
//! - **Close**: the collapse starts at once on TUCK (no bounce, quicker than the open); the content
//!   is gone by a third of it (`motion::conceal`) and the empty shape melts into the trigger
//!   (`motion::melt`). The surface stays drawn until then, so nothing pops away; the host drops it
//!   when [`Phase::visible`] turns false ([`Revealed`] does that by itself).
//! - **Re-open during a close** grows back from where it is, keeping its velocity.
//! - **Input** is never delayed: an opening surface takes clicks from its first frame (it is laid
//!   out at its final place), and [`Reveal::is_open`] turns false the moment a close starts, so a
//!   host stops routing keys and clicks to a surface on its way out.
//! - **Reduce motion** (and turbo, which implies it) lands at once: open is whole on its first frame,
//!   close removes it on the next.
//! - **Lean** (CPU rendering) runs the same springs, but no frame advances them more than
//!   [`LEAN_DT`]: a slow compositor frame still shows the move in steps (at least four for an
//!   open) instead of one jump.
//! - **Cost**: a surface at rest asks for no frames; [`Phase::moving`] is true only while it moves.
//!
//! Hosts with a geometry (an absolutely placed panel with a trigger rect) draw the glass at
//! [`Phase::rect`] and the content at [`Phase::content_at`]. Hosts that only wrap an element (a
//! flow-laid sheet, a deferred popover) use [`RevealExt::revealed`]: opacity plus a few px of travel
//! from the side it grows from.
use gpui::{point, px, size, Bounds, Pixels, Styled};

use crate::motion::{self, conceal, melt, ramp, reveal, Animated, Clock, Mode, Preset, Spring, REVEAL_SHIFT};

/// On Lean no frame advances a reveal (or a Lean-paced spring) more than this: a 4-frame minimum
/// for a MORPH open however slow the frames come.
pub const LEAN_DT: f32 = 0.05;

/// `dt` as a Lean surface should step its springs: capped at `LEAN_DT` so a slow frame shows a step
/// of the move, not its end. Unchanged on Full.
pub fn paced(dt: f32, m: Mode) -> f32 {
    if m.lean && !m.reduce {
        dt.min(LEAN_DT)
    } else {
        dt
    }
}

/// The side a surface grows from (where its trigger is): its content travels in from there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum From {
    /// Hangs under its trigger (a dropdown, a menu opening down).
    Top,
    /// Stands on its trigger (a menu opening up, an Island segment).
    Bottom,
    Left,
    Right,
    /// No side: a dialog in the middle of a surface.
    Center,
}

impl From {
    /// The offset (dx, dy) of content `shift` px short of its place.
    fn offset(self, shift: f32) -> (f32, f32) {
        match self {
            From::Top => (0.0, -shift),
            From::Bottom => (0.0, shift),
            From::Left => (-shift, 0.0),
            From::Right => (shift, 0.0),
            From::Center => (0.0, shift / 2.0),
        }
    }
}

/// One frame of a reveal: everything a host needs to draw it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Phase {
    /// The shape's progress from its trigger (0) to its place (1); MORPH may pass 1 by a hair.
    pub progress: f32,
    /// The content's opacity.
    pub content: f32,
    /// The shape's own opacity (it melts into the trigger at the end of a close).
    pub glass: f32,
    /// Still to be drawn (open, or on its way out).
    pub visible: bool,
    /// It moved this frame: the host wants another one.
    pub moving: bool,
    /// Taking input (not closing).
    pub open: bool,
}

impl Phase {
    /// A surface not on screen.
    pub const GONE: Phase = Phase { progress: 0.0, content: 0.0, glass: 0.0, visible: false, moving: false, open: false };
    /// A surface fully shown and still.
    pub const SHOWN: Phase = Phase { progress: 1.0, content: 1.0, glass: 1.0, visible: true, moving: false, open: true };

    /// The shape's rect now, between its trigger `from` and its place `to`.
    pub fn rect(&self, from: Bounds<Pixels>, to: Bounds<Pixels>) -> Bounds<Pixels> {
        let t = self.progress.max(0.0);
        let l = |a: Pixels, b: Pixels| f32::from(a) + (f32::from(b) - f32::from(a)) * t;
        Bounds::new(point(px(l(from.origin.x, to.origin.x)), px(l(from.origin.y, to.origin.y))), size(px(l(from.size.width, to.size.width).max(0.0)), px(l(from.size.height, to.size.height).max(0.0))))
    }

    /// Where content laid out at `to` sits inside the shape drawn at `cur` (relative to `cur`'s
    /// origin), including its travel along `from`.
    pub fn content_at(&self, cur: Bounds<Pixels>, to: Bounds<Pixels>, side: From) -> (f32, f32) {
        let (dx, dy) = self.offset(side);
        (f32::from(to.origin.x - cur.origin.x) + dx, f32::from(to.origin.y - cur.origin.y) + dy)
    }

    /// The content's travel now: `REVEAL_SHIFT` px short of its place at 0 opacity, home at 1.
    pub fn offset(&self, side: From) -> (f32, f32) {
        side.offset((1.0 - self.content) * REVEAL_SHIFT)
    }

    /// The opacity of a surface drawn as one piece (no separate glass and content): the content's
    /// while it opens, the glass's melt folded in while it closes.
    pub fn whole(&self) -> f32 {
        if self.open {
            // A one-piece surface shows from the start of the travel, not 40% in.
            ramp(self.progress, 0.0, 0.6)
        } else {
            self.content.max(self.glass * 0.5).min(self.glass)
        }
    }
}

/// An open/close state with its spring. Keep one per surface; call [`Reveal::step`] in the frame
/// that draws it.
#[derive(Clone, Copy, Debug)]
pub struct Reveal {
    p: Spring,
    open_with: Preset,
    want: bool,
    /// Progress when the current move began (an open is revealed over the travel from here).
    from: f32,
    /// The content's opacity when the close began.
    from_alpha: f32,
    alpha: f32,
    clock: Clock,
    moving: bool,
}

impl Default for Reveal {
    fn default() -> Self {
        Self::new()
    }
}

impl Reveal {
    /// Closed, at rest. Opens on MORPH.
    pub fn new() -> Self {
        Self::with(Preset::Morph)
    }

    /// Closed, opening on `open_with` (POP for a menu from a point). It always closes on TUCK.
    pub fn with(open_with: Preset) -> Self {
        Reveal { p: Spring::ratio(open_with, 0.0), open_with, want: false, from: 0.0, from_alpha: 0.0, alpha: 0.0, clock: Clock::new(), moving: false }
    }

    /// Already open, at rest (a surface that was on screen before its host started).
    pub fn shown() -> Self {
        let mut r = Self::new();
        r.want = true;
        r.p.snap(1.0);
        r.alpha = 1.0;
        r
    }

    /// Starts opening (from wherever it is). Opening an open one does nothing.
    pub fn open(&mut self) {
        if self.want {
            return;
        }
        self.want = true;
        self.from = self.p.get().clamp(0.0, 1.0);
        self.p.to_with(1.0, self.open_with);
        self.moving = true;
    }

    /// Starts closing: it stops taking input now and is drawn until the collapse ends.
    pub fn close(&mut self) {
        if !self.want {
            return;
        }
        self.want = false;
        self.from = self.p.get().clamp(0.0, 1.0);
        self.from_alpha = self.alpha;
        self.p.to_with(0.0, Preset::Tuck);
        self.moving = true;
    }

    pub fn set(&mut self, open: bool) {
        if open {
            self.open()
        } else {
            self.close()
        }
    }

    pub fn toggle(&mut self) {
        self.set(!self.want);
    }

    /// Jumps to open or gone at rest (no motion).
    pub fn snap(&mut self, open: bool) {
        self.want = open;
        let v = if open { 1.0 } else { 0.0 };
        self.p.snap(v);
        self.alpha = v;
        self.moving = false;
        self.clock.rest();
    }

    /// Wanted open: it takes input. False from the moment a close starts.
    pub fn is_open(&self) -> bool {
        self.want
    }

    /// On its way out.
    pub fn closing(&self) -> bool {
        !self.want && self.visible()
    }

    /// Still to be drawn.
    pub fn visible(&self) -> bool {
        self.want || self.p.get() > 0.0 || !self.p.at_rest()
    }

    /// It moved in its last step, or was just opened or closed (the host wants a frame).
    pub fn moving(&self) -> bool {
        self.moving
    }

    /// Steps by the time since its last step in the current motion mode and returns this frame.
    pub fn step(&mut self) -> Phase {
        let dt = self.clock.tick();
        let ph = self.step_with(dt, motion::mode());
        if !ph.moving {
            self.clock.rest();
        }
        ph
    }

    /// Steps by `dt` seconds in mode `m`.
    pub fn step_with(&mut self, dt: f32, m: Mode) -> Phase {
        self.moving = self.p.step(paced(dt, m), m.reduce);
        let p = self.p.get();
        let (content, glass) = if self.want {
            let span = 1.0 - self.from;
            let travel = if span < 0.01 { 1.0 } else { ((p - self.from) / span).clamp(0.0, 1.0) };
            let a = if m.reduce || !self.moving && p >= 1.0 { 1.0 } else { reveal(travel).max(if self.from > 0.0 { self.alpha } else { 0.0 }) };
            (a, 1.0)
        } else {
            let done = if self.from < 0.01 { 1.0 } else { (1.0 - p / self.from).clamp(0.0, 1.0) };
            (self.from_alpha * conceal(done), melt(done))
        };
        self.alpha = content;
        let visible = self.visible();
        Phase { progress: if visible { p } else { 0.0 }, content: if visible { content } else { 0.0 }, glass: if visible { glass } else { 0.0 }, visible, moving: self.moving, open: self.want }
    }
}

impl Animated for Reveal {
    fn step(&mut self, dt: f32, reduce: bool) -> bool {
        self.step_with(dt, Mode { lean: false, reduce }).moving
    }
}

/// A surface's payload kept until its close has finished: `open(item)`, `close()`, and each frame
/// `step()`; `live()` is the item while it takes input, `get()` while it is drawn.
#[derive(Clone, Debug)]
pub struct Revealed<T> {
    item: Option<T>,
    r: Reveal,
}

impl<T> Default for Revealed<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> Revealed<T> {
    pub fn new() -> Self {
        Revealed { item: None, r: Reveal::new() }
    }

    pub fn with(open_with: Preset) -> Self {
        Revealed { item: None, r: Reveal::with(open_with) }
    }

    /// Opens on `item`. One already shown is replaced in place (no second open motion); one on its
    /// way out grows back with the new item.
    pub fn open(&mut self, item: T) {
        self.item = Some(item);
        self.r.open();
    }

    /// Starts closing; the item stays (for drawing) until the close ends. Returns whether it was open.
    pub fn close(&mut self) -> bool {
        let was = self.r.is_open();
        self.r.close();
        was
    }

    /// Drops it at once (the thing it was opened on went away).
    pub fn clear(&mut self) {
        self.item = None;
        self.r.snap(false);
    }

    /// The item while it takes input.
    pub fn live(&self) -> Option<&T> {
        self.item.as_ref().filter(|_| self.r.is_open())
    }

    pub fn live_mut(&mut self) -> Option<&mut T> {
        let open = self.r.is_open();
        self.item.as_mut().filter(|_| open)
    }

    /// The item while it is drawn (also on its way out).
    pub fn get(&self) -> Option<&T> {
        self.item.as_ref()
    }

    pub fn get_mut(&mut self) -> Option<&mut T> {
        self.item.as_mut()
    }

    pub fn is_open(&self) -> bool {
        self.item.is_some() && self.r.is_open()
    }

    pub fn moving(&self) -> bool {
        self.item.is_some() && self.r.moving()
    }

    pub fn reveal(&self) -> &Reveal {
        &self.r
    }

    /// Steps this frame; drops the item when its close has ended.
    pub fn step(&mut self) -> Phase {
        if self.item.is_none() {
            return Phase::GONE;
        }
        let ph = self.r.step();
        self.after(ph)
    }

    pub fn step_with(&mut self, dt: f32, m: Mode) -> Phase {
        if self.item.is_none() {
            return Phase::GONE;
        }
        let ph = self.r.step_with(dt, m);
        self.after(ph)
    }

    fn after(&mut self, ph: Phase) -> Phase {
        if !ph.visible {
            self.item = None;
        }
        ph
    }
}

/// Draws an element as a revealed one-piece surface: [`Phase::whole`] opacity and the content's
/// travel from `side`, applied as margins (they move an absolutely placed or deferred element without
/// changing its size or its neighbours' layout).
pub trait RevealExt: Styled + Sized {
    fn revealed(self, ph: &Phase, side: From) -> Self {
        let (dx, dy) = ph.offset(side);
        let mut el = self;
        if dx != 0.0 {
            el = el.ml(px(dx)).mr(px(-dx));
        }
        if dy != 0.0 {
            el = el.mt(px(dy)).mb(px(-dy));
        }
        let a = ph.whole();
        if a < 1.0 {
            el = el.opacity(a);
        }
        el
    }
}

impl<E: Styled> RevealExt for E {}

#[cfg(test)]
mod tests {
    use super::*;

    const FULL: Mode = Mode { lean: false, reduce: false };
    const LEAN: Mode = Mode { lean: true, reduce: false };
    const REDUCE: Mode = Mode { lean: false, reduce: true };
    const F: f32 = 1.0 / 60.0;

    /// Frames until it rests, and the phases on the way.
    fn run(r: &mut Reveal, dt: f32, m: Mode) -> Vec<Phase> {
        let mut out = vec![];
        loop {
            let ph = r.step_with(dt, m);
            out.push(ph);
            if !ph.moving {
                return out;
            }
            assert!(out.len() < 1000, "never rests");
        }
    }

    #[test]
    fn closed_costs_nothing() {
        let mut r = Reveal::new();
        assert!(!r.visible() && !r.is_open());
        let ph = r.step_with(F, FULL);
        assert_eq!(ph, Phase::GONE);
    }

    #[test]
    fn opens_with_progress_and_content_from_forty_percent() {
        let mut r = Reveal::new();
        r.open();
        assert!(r.is_open() && r.visible() && r.moving());
        let path = run(&mut r, F, FULL);
        let first = path[0];
        assert!(first.progress > 0.0 && first.progress < 0.5 && first.content == 0.0, "{first:?}");
        assert!(first.open, "takes input from its first frame");
        assert!(path.windows(2).all(|w| w[1].content >= w[0].content - 1e-6), "content only comes in");
        let last = *path.last().unwrap();
        assert_eq!((last.progress, last.content, last.glass), (1.0, 1.0, 1.0));
        assert!(!last.moving);
        // MORPH lands in about its t95 (179 ms), a dozen frames at 60 Hz.
        assert!(path.len() > 6 && path.len() < 30, "{} frames", path.len());
        // At rest it asks for nothing.
        assert!(!r.step_with(F, FULL).moving);
    }

    #[test]
    fn close_keeps_it_drawn_until_the_collapse_ends_then_it_is_gone() {
        let mut r = Reveal::new();
        r.open();
        run(&mut r, F, FULL);
        r.close();
        assert!(!r.is_open() && r.closing() && r.visible());
        let path = run(&mut r, F, FULL);
        assert!(path[0].visible && !path[0].open);
        // The content leaves first (by a third of the collapse), the shape melts last.
        let third = path.iter().position(|p| p.content <= 0.0).unwrap();
        assert!(third < path.len() / 2 + 1, "content gone at {third} of {}", path.len());
        assert!(path.iter().all(|p| p.content <= p.glass + 1e-6));
        assert!(!path.last().unwrap().visible);
        assert!(!r.visible() && !r.closing());
        // Closing is quicker than opening.
        let mut o = Reveal::new();
        o.open();
        assert!(path.len() < run(&mut o, F, FULL).len());
    }

    #[test]
    fn reduce_motion_lands_at_once() {
        let mut r = Reveal::new();
        r.open();
        let ph = r.step_with(F, REDUCE);
        assert_eq!(ph, Phase::SHOWN);
        r.close();
        let ph = r.step_with(F, REDUCE);
        assert!(!ph.visible && !ph.moving);
    }

    #[test]
    fn reopen_during_close_grows_back_from_where_it_is() {
        let mut r = Reveal::new();
        r.open();
        run(&mut r, F, FULL);
        r.close();
        for _ in 0..4 {
            r.step_with(F, FULL);
        }
        let mid = r.step_with(F, FULL);
        assert!(mid.progress > 0.0 && mid.progress < 1.0);
        r.open();
        let next = r.step_with(F, FULL);
        assert!(next.open && next.visible);
        // It keeps going down a little (its velocity), never jumps back to 0 or to 1.
        assert!(next.progress > 0.0 && next.progress < 1.0, "{next:?}");
        let path = run(&mut r, F, FULL);
        assert_eq!(path.last().unwrap().progress, 1.0);
        assert_eq!(path.last().unwrap().content, 1.0);
    }

    #[test]
    fn lean_steps_a_slow_frame_instead_of_jumping() {
        let mut r = Reveal::new();
        r.open();
        // A compositor busy with a workspace switch: 4 frames a second.
        let path = run(&mut r, 0.25, LEAN);
        assert!(path.len() >= 4, "{} frames", path.len());
        assert!(path[0].progress < 0.6, "{:?}", path[0]);
        // Full at the same slow rate lands in one or two.
        let mut f = Reveal::new();
        f.open();
        assert!(run(&mut f, 0.25, FULL).len() <= 2);
        assert_eq!(paced(0.25, LEAN), LEAN_DT);
        assert_eq!(paced(0.01, LEAN), 0.01);
        assert_eq!(paced(0.25, Mode { lean: true, reduce: true }), 0.25);
    }

    #[test]
    fn revealed_drops_its_item_only_after_the_close() {
        let mut m: Revealed<&str> = Revealed::new();
        assert_eq!(m.step_with(F, FULL), Phase::GONE);
        m.open("menu");
        assert_eq!(m.live(), Some(&"menu"));
        while m.step_with(F, FULL).moving {}
        assert!(m.close());
        assert_eq!(m.live(), None, "no input on its way out");
        assert_eq!(m.get(), Some(&"menu"), "still drawn");
        let mut frames = 0;
        while m.step_with(F, FULL).visible {
            frames += 1;
            assert!(frames < 200);
        }
        assert_eq!(m.get(), None);
        assert!(!m.close());
        // Opened again while closing: the new item, growing back.
        m.open("a");
        m.step_with(F, FULL);
        m.close();
        m.step_with(F, FULL);
        m.open("b");
        assert_eq!(m.live(), Some(&"b"));
        m.clear();
        assert_eq!(m.get(), None);
    }

    #[test]
    fn geometry_follows_progress() {
        let from = Bounds::new(point(px(100.0), px(0.0)), size(px(40.0), px(30.0)));
        let to = Bounds::new(point(px(60.0), px(50.0)), size(px(300.0), px(200.0)));
        let half = Phase { progress: 0.5, content: 0.0, ..Phase::SHOWN };
        let b = half.rect(from, to);
        assert_eq!(b.origin, point(px(80.0), px(25.0)));
        assert_eq!(b.size, size(px(170.0), px(115.0)));
        assert_eq!(Phase::SHOWN.rect(from, to), to);
        // Content short of its place by the shift, along the side it grows from.
        assert_eq!(half.offset(From::Top), (0.0, -REVEAL_SHIFT));
        assert_eq!(Phase::SHOWN.offset(From::Left), (0.0, 0.0));
        assert_eq!(Phase::SHOWN.content_at(to, to, From::Top), (0.0, 0.0));
        assert_eq!(Phase::SHOWN.whole(), 1.0);
        assert_eq!(Phase::GONE.whole(), 0.0);
    }
}
