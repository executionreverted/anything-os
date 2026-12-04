//! Element motion a tile opts into, and the easing of changed values.
//!
//! - `marquee` (Text, Heading, List): a line too long for its box stays on one line and scrolls,
//!   holding at its start before each pass and looping seamlessly with a gap; its edges fade.
//! - `rotate` (List): one item at a time, the next one sliding up every `rotate` seconds.
//! - `typewriter` (Text, Heading, Quote): a short text types itself in when it first shows (and
//!   again when it changes).
//! - `pulse` (Text, Heading, Badge): a changed value lights up for a beat.
//! - Progress and single-value Rings ease to a new value (the tile's `motion.update` roll).
//!
//! Continuous motion runs on the host's per-element clock ([`GenuiHost::clock`]) and asks for a
//! frame only while it moves (`frame_in`): a marquee draws nothing while it holds, a rotator only
//! at its switches. One-shots end on their own. Without a clock (reduce motion, still renders) every
//! element draws its static fallback: the line truncated, the whole list, the whole text.
use crate::layout::ROTATOR_DOTS;
use crate::props;
use crate::render::Ren;
use crate::{Clock, GenuiHost, Tier, Update};
use gpui::{div, linear_color_stop, linear_gradient, prelude::*, px, AnyElement, Context, HighlightStyle, Rgba, SharedString, StyledText};
use os_ui::motion::Preset;
use os_ui::style;
use serde_json::Value;

/// A marquee rests this long at its start before each pass.
const HOLD: f32 = 2.0;
/// Space between the end of the line and its repeat, in px.
const GAP: f32 = 48.0;
/// Width of the edge fades, in px.
const FADE: f32 = 18.0;
/// Default and allowed marquee speeds, px/s.
pub(crate) const SPEED: f32 = 30.0;
pub(crate) const SPEED_RANGE: (f32, f32) = (10.0, 120.0);
/// Default and allowed seconds per rotated item.
pub(crate) const ROTATE: f32 = 6.0;
pub(crate) const ROTATE_RANGE: (f32, f32) = (3.0, 60.0);
/// Line height of a rotated item, per px of type (as the layout estimate counts it).
const LINE: f32 = 1.45;
/// Rotated items shown as position dots at most, and the dot's size.
const DOTS_MAX: usize = 12;
const DOT: f32 = 4.0;
/// Typewriter speed (characters per second) and the longest it may take.
const TYPE_CPS: f32 = 40.0;
const TYPE_MAX: f32 = 1.2;
/// Lean draws a typewriter in this many steps and a rotation in two (half-way, then in place).
const LEAN_TYPE_STEPS: f32 = 6.0;
const LEAN_STEP: f32 = 0.12;
/// Frame interval of a moving marquee: vsync-like on Full, a low steady rate on Lean (llvmpipe
/// redraws the whole desktop for each one).
const FULL_FRAME: f32 = 1.0 / 30.0;
const LEAN_FRAME: f32 = 1.0 / 8.0;

/// Where a marquee stands `age` seconds in: its offset in px, and how long it holds there (0 while
/// it moves). `span` is the line's width plus the gap: one pass moves it that far, back to the start.
pub(crate) fn marquee_at(age: f32, span: f32, speed: f32) -> (f32, f32) {
    let travel = span / speed;
    let t = age.max(0.0) % (HOLD + travel);
    if t < HOLD {
        (0.0, HOLD - t)
    } else {
        ((t - HOLD) * speed, 0.0)
    }
}

/// A rotation `age` seconds in over `n` items: the item shown, the one before it while the switch
/// runs, how far the switch is (1 = settled; `stepped` = half-way, then settled) and the seconds to
/// the next switch. The first item arrives without a switch.
pub(crate) fn rotation_at(age: f32, every: f32, n: usize, stepped: bool) -> (usize, usize, f32, f32) {
    let k = (age.max(0.0) / every) as usize;
    let since = age.max(0.0) - k as f32 * every;
    let (cur, prev) = (k % n.max(1), (k + n.max(1) - 1) % n.max(1));
    if k == 0 {
        return (cur, prev, 1.0, every - since);
    }
    let p = if stepped {
        if since < LEAN_STEP { 0.5 } else { 1.0 }
    } else if since >= Preset::Glide.settle_secs(0.002) {
        1.0
    } else {
        Preset::Glide.response_at(since)
    };
    (cur, prev, p, every - since)
}

/// Characters of an `n`-character text typed `age` seconds in (Lean: in a few steps).
pub(crate) fn typed_at(age: f32, n: usize, lean: bool) -> usize {
    let dur = (n as f32 / TYPE_CPS).min(TYPE_MAX);
    if n == 0 || age >= dur {
        return n;
    }
    let mut p = age.max(0.0) / dur;
    if lean {
        p = (p * LEAN_TYPE_STEPS).ceil() / LEAN_TYPE_STEPS;
    }
    ((p * n as f32) as usize).min(n)
}

/// The speed a `marquee` prop asks for: true is the default, a number is px/s (clamped).
pub(crate) fn marquee_speed(el: &Value) -> Option<f32> {
    match props::get(el, "marquee")? {
        Value::Bool(true) => Some(SPEED),
        v => props::as_num(v).map(|s| (s as f32).clamp(SPEED_RANGE.0, SPEED_RANGE.1)),
    }
}

/// Seconds per item a `rotate` prop asks for: true is the default, a number is seconds (clamped).
pub(crate) fn rotate_every(el: &Value) -> Option<f32> {
    match props::get(el, "rotate")? {
        Value::Bool(true) => Some(ROTATE),
        v => props::as_num(v).map(|s| (s as f32).clamp(ROTATE_RANGE.0, ROTATE_RANGE.1)),
    }
}

/// A short stable fingerprint of a text (a typewriter types again when its text changes).
fn fingerprint(s: &str) -> u64 {
    s.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3))
}

fn mix(a: Rgba, b: Rgba, t: f32) -> Rgba {
    let t = t.clamp(0.0, 1.0);
    Rgba { r: a.r + (b.r - a.r) * t, g: a.g + (b.g - a.g) * t, b: a.b + (b.b - a.b) * t, a: a.a + (b.a - a.a) * t }
}

impl<H: GenuiHost> Ren<'_, H> {
    fn lean(&self) -> bool {
        self.host.tier() == Tier::Lean
    }

    /// The element's motion clock; none during live generation or without host motion.
    fn clock(&self, key: &str) -> Option<Clock> {
        if self.resolving().is_some() || self.in_skeleton() {
            return None;
        }
        self.host.clock(self.sc.artifact, key)
    }

    /// The previous value of a changed element while its change is fresh, and how far it has moved
    /// to the new one (0..1). None unless the tile's update lets values change visibly.
    pub(crate) fn changed(&self, key: &str, value: &str) -> Option<(String, f32)> {
        if self.sc.update == Update::None || self.resolving().is_some() {
            return None;
        }
        let prev = self.host.changed_prev(key, value)?;
        let roll = if self.sc.update == Update::Roll { self.host.changed_roll(key) } else { 1.0 };
        Some((prev, roll))
    }

    /// A number that eases from its previous value when it changes (bars, rings).
    pub(crate) fn eased(&self, el: &Value, path: &str, what: &str, value: f64) -> f64 {
        let key = format!("{}~{what}", self.memory_key(el, path));
        match self.changed(&key, &format!("{value}")) {
            Some((prev, roll)) if self.sc.update == Update::Roll => prev.parse::<f64>().map_or(value, |p| p + (value - p) * roll as f64),
            _ => value,
        }
    }

    /// The width of one line of sans text (no wrapping).
    fn line_width(&self, text: &str, size: f32, cx: &Context<H>) -> f32 {
        let ts = cx.text_system();
        let id = ts.resolve_font(&gpui::font(style::sans()));
        text.chars().map(|c| ts.advance(id, px(size), c).map_or(size * 0.55, |a| f32::from(a.width))).sum()
    }

    /// A one-line text that scrolls when it overflows `room` px (`speed` px/s). Without a live clock,
    /// or when it fits, it is the line truncated.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn marquee(&self, text: String, size: f32, ink: Rgba, key: String, speed: f32, room: f32, cx: &mut Context<H>) -> AnyElement {
        let line = || div().flex_none().whitespace_nowrap().font_family(style::sans()).text_size(px(size)).text_color(ink);
        let still = || div().min_w_0().font_family(style::sans()).text_size(px(size)).text_color(ink).truncate().child(text.clone());
        let Some(clock) = self.clock(&key).filter(|c| !c.reduce) else { return still().into_any_element() };
        let width = self.line_width(&text, size, cx);
        if width <= room {
            return still().into_any_element();
        }
        let (offset, hold) = marquee_at(clock.age, width + GAP, speed);
        if clock.live {
            self.host.frame_in(if hold > 0.0 { hold } else if self.lean() { LEAN_FRAME } else { FULL_FRAME });
        }
        let bg = self.pal().bg;
        let fade = |left: bool| {
            let clear = Rgba { a: 0.0, ..bg };
            let (from, to) = if left { (bg, clear) } else { (clear, bg) };
            let d = div().absolute().top_0().bottom_0().w(px(FADE)).bg(linear_gradient(90.0, linear_color_stop(from, 0.0), linear_color_stop(to, 1.0)));
            if left { d.left_0() } else { d.right_0() }
        };
        let id = SharedString::from(format!("mq-{key}"));
        div()
            .id(id)
            .relative()
            .min_w_0()
            .w_full()
            .flex()
            .overflow_hidden()
            .child(
                div()
                    .flex_none()
                    .flex()
                    .relative()
                    .left(px(-offset.round()))
                    .child(line().child(text.clone()))
                    .child(div().flex_none().w(px(GAP)))
                    .child(line().child(text)),
            )
            .child(fade(false))
            .when(offset > 0.0, |d| d.child(fade(true)))
            .on_hover(cx.listener(move |this: &mut H, hovered: &bool, _w, cx| this.on_hover(key.clone(), *hovered, cx)))
            .into_any_element()
    }

    /// A text that types itself in, as a StyledText whose untyped rest is transparent (so the box
    /// keeps its final size). The whole text without a clock.
    pub(crate) fn typed(&self, el: &Value, path: &str, text: String) -> StyledText {
        if !props::flag(el, "typewriter") {
            return StyledText::new(text);
        }
        let key = format!("{}~type~{:x}", self.memory_key(el, path), fingerprint(&text));
        let Some(clock) = self.clock(&key).filter(|c| !c.reduce) else { return StyledText::new(text) };
        let n = text.chars().count();
        let shown = typed_at(clock.age, n, self.lean());
        if shown >= n {
            return StyledText::new(text);
        }
        if clock.live {
            let dur = (n as f32 / TYPE_CPS).min(TYPE_MAX);
            self.host.frame_in(if self.lean() { dur / LEAN_TYPE_STEPS } else { FULL_FRAME });
        }
        let cut = text.char_indices().nth(shown).map_or(text.len(), |(i, _)| i);
        let len = text.len();
        let clear = HighlightStyle { fade_out: Some(1.0), ..Default::default() };
        StyledText::new(text).with_highlights([(cut..len, clear)])
    }

    /// A text element's ink while a `pulse` runs (the value just changed): it starts at the flash
    /// white on a lit plate and settles to `ink`. The plate's alpha comes second (0 = no plate).
    pub(crate) fn pulse(&self, el: &Value, path: &str, text: &str, ink: Rgba) -> (Rgba, f32) {
        if !props::flag(el, "pulse") {
            return (ink, 0.0);
        }
        let key = format!("{}~pulse", self.memory_key(el, path));
        match self.changed(&key, text) {
            Some((_, roll)) => {
                let r = if self.sc.update == Update::Roll { roll } else { 0.5 };
                (mix(style::flash(), ink, r), 1.0 - r)
            }
            None => (ink, 0.0),
        }
    }

    /// Wraps a text element in the pulse plate while it shows.
    pub(crate) fn plate(&self, d: gpui::Div, plate: f32) -> gpui::Div {
        if plate <= 0.0 {
            return d;
        }
        d.bg(crate::paint::alpha(self.pal().key_hover, plate)).rounded(px(4.0)).px(px(4.0)).mx(px(-4.0))
    }

    /// A List that shows one item at a time inside a tile, in a box two lines tall (one with
    /// `marquee`) over its position dots. Without a clock it holds the first item. None outside a
    /// tile or with fewer than two items: the whole list is drawn.
    pub(crate) fn rotator(&self, el: &Value, path: &str, cx: &mut Context<H>) -> Option<AnyElement> {
        let every = rotate_every(el)?;
        let items = props::strings(el, "items");
        if !self.sc.compact || items.len() < 2 {
            return None;
        }
        let key = format!("{}~rotate", self.memory_key(el, path));
        let clock = self.clock(&key).unwrap_or(Clock { age: 0.0, live: false, reduce: true });
        let lean = self.lean();
        let (cur, prev, p, next) = rotation_at(clock.age, every, items.len(), lean || clock.reduce);
        let p = if clock.reduce { 1.0 } else { p };
        if clock.live {
            let step = if p >= 1.0 { next } else if lean { LEAN_STEP } else { FULL_FRAME };
            self.host.frame_in(step);
        }
        let pal = *self.pal();
        let speed = marquee_speed(el);
        let lh = style::size::BODY * LINE;
        let item = |i: usize, cx: &mut Context<H>| -> AnyElement {
            let t = items[i].clone();
            let d = div().min_w_0().font_family(style::sans()).text_size(px(style::size::BODY)).line_height(px(lh)).text_color(pal.fg);
            match speed {
                Some(s) if p >= 1.0 => d.child(self.marquee(t, style::size::BODY, pal.fg, format!("{key}.{i}"), s, self.host.body().0, cx)).into_any_element(),
                Some(_) => d.truncate().child(t).into_any_element(),
                None => d.line_clamp(2).child(t).into_any_element(),
            }
        };
        // The items roll up through the box like a flap: the old one leaves at the top while the new
        // one rises from below; the box clips both.
        let box_h = lh * if speed.is_some() { 1.0 } else { 2.0 };
        let incoming = div().relative().top(px(box_h * (1.0 - p))).opacity(p).child(item(cur, cx));
        let mut stage = div().relative().min_w_0().h(px(box_h)).overflow_hidden().child(incoming);
        if p < 1.0 {
            stage = stage.child(div().absolute().left_0().right_0().top(px(-box_h * p)).opacity(1.0 - p).child(item(prev, cx)));
        }
        let shown = items.len().min(DOTS_MAX);
        let dots = div().flex().gap(px(5.0)).children((0..shown).map(|i| div().size(px(DOT)).rounded_full().bg(if i == cur % shown { pal.fg } else { pal.faint })));
        Some(
            div()
                .id(SharedString::from(format!("rot-{key}")))
                .flex()
                .flex_col()
                .gap(px(ROTATOR_DOTS - DOT))
                .min_w_0()
                .overflow_hidden()
                .child(stage)
                .child(dots)
                .on_hover(cx.listener(move |this: &mut H, hovered: &bool, _w, cx| this.on_hover(key.clone(), *hovered, cx)))
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn marquee_holds_then_loops_seamlessly() {
        let span = 300.0;
        assert_eq!(marquee_at(0.0, span, 30.0), (0.0, HOLD));
        let (off, hold) = marquee_at(HOLD + 1.0, span, 30.0);
        assert_eq!((off, hold), (30.0, 0.0));
        // One pass moves exactly one span, then it holds at the start again.
        let period = HOLD + span / 30.0;
        assert_eq!(marquee_at(period, span, 30.0).0, 0.0);
        assert!(marquee_at(period - 0.01, span, 30.0).0 > span - 1.0);
    }

    #[test]
    fn rotation_switches_on_its_interval() {
        let (cur, _, p, next) = rotation_at(1.0, 6.0, 3, false);
        assert_eq!((cur, p), (0, 1.0), "the first item arrives without a switch");
        assert!((next - 5.0).abs() < 1e-4);
        let (cur, prev, p, _) = rotation_at(6.05, 6.0, 3, false);
        assert_eq!((cur, prev), (1, 0));
        assert!(p > 0.0 && p < 1.0);
        assert_eq!(rotation_at(6.05, 6.0, 3, true).2, 0.5, "Lean steps half-way first");
        assert_eq!(rotation_at(6.2, 6.0, 3, true).2, 1.0);
        assert_eq!(rotation_at(18.0 + 2.0, 6.0, 3, false).0, 0, "it wraps around");
    }

    #[test]
    fn typewriter_is_short_and_steps_on_lean() {
        assert_eq!(typed_at(0.0, 20, false), 0);
        assert_eq!(typed_at(0.25, 20, false), 10);
        assert_eq!(typed_at(10.0, 20, false), 20);
        // A long text still finishes within TYPE_MAX.
        assert_eq!(typed_at(TYPE_MAX, 500, false), 500);
        let lean: std::collections::BTreeSet<usize> = (0..60).map(|i| typed_at(i as f32 * 0.01, 20, true)).collect();
        assert!(lean.len() <= LEAN_TYPE_STEPS as usize + 1);
    }

    #[test]
    fn options_read_and_clamp() {
        let el = |p: Value| json!({ "type": "Text", "props": p });
        assert_eq!(marquee_speed(&el(json!({ "marquee": true }))), Some(SPEED));
        assert_eq!(marquee_speed(&el(json!({ "marquee": 500 }))), Some(SPEED_RANGE.1));
        assert_eq!(marquee_speed(&el(json!({ "marquee": false }))), None);
        assert_eq!(rotate_every(&el(json!({ "rotate": 1 }))), Some(ROTATE_RANGE.0));
        assert_eq!(rotate_every(&el(json!({}))), None);
    }
}
