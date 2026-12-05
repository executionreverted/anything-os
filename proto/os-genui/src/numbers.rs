//! Number components: Metric, Display, Gauge and Progress. Numbers are heroes: big tabular sans figures
//! sized to the space they have (56 to 96 px in a tile with room), small-caps labels beside or above
//! them, a `~` prefix for estimates, the key-datum red past a threshold. The dot-matrix numerals are
//! kept for live readouts only (a Countdown, `readout: true`; the Timer in apps.rs).
use crate::check::Lint;
use crate::layout::{gauge_beside, gauge_size, DISPLAY_MIN_DOT, GAUGE_SIDE_GAP, GAUGE_STACKED_MIN};
use crate::paint;
use crate::props;
use crate::render::Ren;
use crate::{GenuiHost, Tier};
use gpui::{canvas, div, prelude::*, px, relative, AnyElement, FontWeight, Rgba};
use os_ui::icons::{icon, Icon};
use os_ui::{dotmatrix, style};
use serde_json::{json, Value};

/// Dot pitch of the matrix font relative to the dot diameter (dots plus gaps, one glyph row).
const ROW: f32 = 1.45;
/// The smallest dot a Metric's matrix goes down to; a value that does not fit even then (a long sum
/// in a narrow grid cell) is set as mono text sized to its box instead of running into its neighbour.
const METRIC_MIN_DOT: f32 = 2.5;

/// Mono text size (px) at which `chars` characters fit `width` (Geist Mono: 0.6 em a character).
fn mono_fit(chars: usize, width: f32) -> f32 {
    (width / (chars.max(1) as f32 * 0.6)).clamp(11.0, 20.0)
}

/// One tabular figure's advance as a share of the type size (Geist, `tnum`; separators are narrower,
/// so a value never runs wider than this).
const FIGURE_W: f32 = 0.62;
/// The hero figure's largest size in a tile, and in the focus view.
pub(crate) const HERO_MAX: f32 = 96.0;
const HERO_MAX_OPEN: f32 = 128.0;
/// The smallest a hero figure goes (a Grid cell of a one-row tile); below it the value is mono text.
pub(crate) const FIGURE_MIN: f32 = 28.0;
/// The side column a Metric's label, unit and delta take beside its figure, and the gap before it.
const SIDE_W: f32 = 88.0;
const SIDE_GAP: f32 = 12.0;

/// The largest whole type size up to `max` at which `chars` tabular figures fit `width` and `height`
/// (one line, set solid); None when not even `FIGURE_MIN` fits.
pub(crate) fn figure_size(chars: usize, width: f32, height: f32, max: f32) -> Option<f32> {
    let size = (width / (chars.max(1) as f32 * FIGURE_W)).min(height).min(max).floor();
    (size >= FIGURE_MIN).then_some(size)
}

impl<H: GenuiHost> Ren<'_, H> {
    /// The value's ink: the key-datum ink for an undemoted key datum (red for bad/warn, the action colour
    /// for accent), else the lit-dot ink.
    pub(crate) fn value_ink(&self, el: &Value, red: bool) -> Rgba {
        if red && !props::demoted(el) {
            self.pal().datum(props::s(el, "tone"))
        } else {
            self.pal().dot
        }
    }

    /// A dot-matrix number. Dots that just turned on flash white for one beat (Lean: they show as
    /// unlit for that beat). Text the matrix font lacks falls back to Inter 600.
    fn numeral(&self, el: &Value, path: &str, value: &str, dot: f32, color: Rgba) -> AnyElement {
        let pal = self.pal();
        let est = props::flag(el, "est").then(|| {
            if dotmatrix::supports("~") {
                dotmatrix::dot_text("~", dot, color, pal.off)
            } else {
                div().font_family(style::sans()).text_size(px(dot * 7.0)).text_color(pal.muted).child("~").into_any_element()
            }
        });
        let body = if dotmatrix::supports(value) {
            // Live generation: the number rolls in from blank as its element resolves.
            let (prev, roll) = match self.resolving() {
                Some(q) => (Some(String::new()), q),
                None => match self.changed(&self.memory_key(el, path), value) {
                    Some((prev, roll)) => (Some(prev), roll),
                    None => (None, 1.0),
                },
            };
            let hot = match self.host.tier() {
                Tier::Full => style::flash(),
                Tier::Lean => pal.off,
            };
            dotmatrix::dot_text_diff(value, prev.as_deref(), roll, dot, color, pal.off, hot)
        } else {
            if !value.is_empty() {
                self.host.lint(Lint::DotsFallback(value.to_string()));
            }
            div()
                .font_family(style::sans())
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(dot * 7.0))
                .line_height(px(dot * 7.0 * 1.1))
                .text_color(color)
                .child(value.to_string())
                .into_any_element()
        };
        match est {
            Some(tilde) => div().flex().items_center().gap(px(dot * 1.6)).child(tilde).child(body).into_any_element(),
            None => body,
        }
    }

    /// A hero figure: tabular sans, set solid at `size`. A fresh change flashes it in the action colour
    /// for one beat on Full (Lean shows the new value at once).
    fn figure(&self, el: &Value, path: &str, value: &str, size: f32, color: Rgba) -> AnyElement {
        let color = match self.changed(&self.memory_key(el, path), value) {
            Some((_, roll)) if self.host.tier() == Tier::Full => style::blend(style::flash(), color, roll),
            _ => color,
        };
        let face = |text: String, ink: Rgba| {
            div()
                .font_family(style::sans())
                .font_features(style::tabular())
                .font_weight(FontWeight::MEDIUM)
                .text_size(px(size))
                .line_height(px(size))
                .text_color(ink)
                .whitespace_nowrap()
                .child(text)
        };
        let body = face(value.to_string(), color);
        if props::flag(el, "est") {
            div().flex().items_end().child(face("~".into(), self.pal().muted)).child(body).into_any_element()
        } else {
            body.into_any_element()
        }
    }

    /// The largest dot size in `[lo, hi]` at which `chars` matrix characters fit `width`.
    pub(crate) fn fit_dot(&self, chars: usize, width: f32, lo: f32, hi: f32) -> f32 {
        let mut dot = hi;
        while dot > lo && dotmatrix::width_for(chars, dot) > width {
            dot -= 0.25;
        }
        dot
    }

    pub(crate) fn unit(&self, el: &Value) -> Option<gpui::Div> {
        let unit = props::text(el, "unit");
        (!unit.is_empty()).then(|| div().font_family(style::mono()).text_size(px(12.0)).text_color(self.pal().muted).child(unit))
    }

    /// Label, hero value (+ unit), and a delta / trend line. The figure takes the largest size its box
    /// allows; with the label, unit and delta beside it when that makes it bigger, else above and under
    /// it. A live readout (`readout`, a Countdown) keeps the dot-matrix numerals.
    pub(crate) fn metric(&self, el: &Value, path: &str) -> AnyElement {
        let value = props::text(el, "value");
        let (bw, bh) = self.host.body();
        let unit_w = if props::s(el, "unit").is_empty() { 0.0 } else { 40.0 };
        let chars = value.chars().count().max(1) + usize::from(props::flag(el, "est"));
        // The delta line under the value takes its share of the box first.
        let line = if props::s(el, "delta").is_empty() && props::s(el, "trend").is_empty() { 0.0 } else { 22.0 };
        let room = bw - 4.0 - unit_w;
        let max = if self.sc.compact { HERO_MAX } else { HERO_MAX_OPEN };
        // A tile box too short for the label, the figure and the delta line leaves the line out, so
        // nothing is cut at the foot (the figure is the reading).
        let short = self.sc.compact && line > 0.0 && !props::flag(el, "readout") && figure_size(chars, room, bh - 40.0 - line, max).is_none() && figure_size(chars, room - SIDE_W - SIDE_GAP, bh - 4.0, max).is_none();
        let line = if short { 0.0 } else { line };
        let color = self.value_ink(el, props::red_tone(el));
        let muted = self.pal().muted;
        let trend = match props::s(el, "trend") {
            "up" => Some(Icon::ArrowUp),
            "down" => Some(Icon::ArrowDown),
            "flat" => Some(Icon::ArrowRight),
            _ => None,
        };
        let delta = props::text(el, "delta");
        let delta_line = (!short && (!delta.is_empty() || trend.is_some())).then(|| {
            div().flex().items_center().gap(px(4.0)).font_family(style::mono()).text_size(px(11.0)).text_color(muted).children(trend.map(|t| icon(t, 12.0, muted))).child(delta)
        });
        let head = div().flex().items_center().gap(px(6.0)).children(self.prop_icon(el, 14.0, muted)).child(self.label(&props::text(el, "label")));
        let readout = props::flag(el, "readout");
        let stacked = figure_size(chars, room, bh - 40.0 - line, max);
        let beside = figure_size(chars, room - SIDE_W - SIDE_GAP, bh - 4.0, max);
        if let Some(size) = beside.filter(|b| !readout && stacked.is_none_or(|s| *b > s)) {
            // The unit rides the figure's foot; the label and the delta stand beside it.
            let figure = div().flex_none().flex().items_end().gap(px(8.0)).child(self.figure(el, path, &value, size, color)).children(self.unit(el).map(|u| u.pb(px(size * 0.12))));
            let side = div().flex_1().min_w_0().flex().flex_col().gap(px(6.0)).pb(px(size * 0.12)).child(head);
            return div().flex().items_end().gap(px(SIDE_GAP)).child(figure).child(side.children(delta_line)).into_any_element();
        }
        let number = match stacked {
            _ if readout && dotmatrix::width_for(chars, METRIC_MIN_DOT) <= room => {
                // No label and no icon: the head line takes no height, the numerals take it.
                let head_h = if props::s(el, "label").is_empty() && props::s(el, "icon").is_empty() { 4.0 } else { 40.0 };
                let hi = ((bh - head_h - line) / (7.0 * ROW)).clamp(3.0, 9.0);
                self.numeral(el, path, &value, self.fit_dot(chars, room, METRIC_MIN_DOT, hi), color)
            }
            Some(size) if !readout => self.figure(el, path, &value, size, color),
            _ => div().font_family(style::mono()).text_size(px(mono_fit(chars, room))).text_color(color).child(value.clone()).into_any_element(),
        };
        // On a sans figure the unit sits on its baseline, not its line's foot.
        let foot = stacked.filter(|_| !readout).map_or(0.0, |s| s * 0.12);
        let hero = div().flex().items_end().gap(px(8.0)).child(number).children(self.unit(el).map(|u| u.pb(px(foot))));
        // No label and no icon: no empty head line over the figure.
        let bare = props::s(el, "label").is_empty() && props::s(el, "icon").is_empty();
        div().flex().flex_col().gap(px(8.0)).when(!bare, |d| d.child(head)).child(hero).children(delta_line).into_any_element()
    }

    pub(crate) fn delta(&self, el: &Value, path: &str) -> AnyElement {
        self.metric(&delta_metric(el), path)
    }

    /// One giant value that fills its box (the slide and hero-tile number): a tabular sans figure, or
    /// dot-matrix numerals for a live readout (`readout`).
    pub(crate) fn display(&self, el: &Value, path: &str) -> AnyElement {
        let value = props::text(el, "value");
        let (bw, bh) = self.host.body();
        let label = props::text(el, "label");
        let room = bh - if label.is_empty() { 0.0 } else { 22.0 };
        let chars = value.chars().count().max(1) + usize::from(props::flag(el, "est"));
        let color = self.value_ink(el, props::red_tone(el));
        let mut d = div().flex().flex_col().gap(px(10.0));
        if !label.is_empty() {
            d = d.child(self.label(&label));
        }
        let max = if self.sc.compact { HERO_MAX } else { HERO_MAX_OPEN * 2.0 };
        let number = match figure_size(chars, bw - 4.0, room, max) {
            Some(size) if !props::flag(el, "readout") => self.figure(el, path, &value, size, color),
            _ => {
                let hi = (room / (7.0 * ROW)).clamp(DISPLAY_MIN_DOT, if self.sc.compact { 14.0 } else { 48.0 });
                self.numeral(el, path, &value, self.fit_dot(chars, bw - 4.0, 2.5, hi), color)
            }
        };
        d.child(number).into_any_element()
    }

    /// A 270° arc of dots, lit up to the value; past `warn` the lit dots carry the key-datum red.
    /// In a short tile (1x1, 2x1) the dial stands beside the label and a readable value; with room
    /// to spare the label sits above the dial and the value inside it.
    pub(crate) fn gauge(&self, el: &Value) -> AnyElement {
        let (min, max) = (props::num(el, "min").unwrap_or(0.0), props::num(el, "max").unwrap_or(100.0));
        let value = props::num(el, "value").unwrap_or(min);
        let frac = if max > min { ((value - min) / (max - min)).clamp(0.0, 1.0) as f32 } else { 0.0 };
        let past_warn = props::num(el, "warn").is_some_and(|w| value >= w);
        let lit = self.value_ink(el, past_warn || props::red_tone(el));
        let shown = props::text(el, "value");
        let label = props::text(el, "label");
        let (bw, bh) = self.host.body();
        if self.sc.compact && gauge_beside(bh) {
            let d = gauge_size(bh.min(bw * 0.45), GAUGE_STACKED_MIN);
            let unit_w = if props::s(el, "unit").is_empty() { 0.0 } else { 40.0 };
            let room = d - if label.is_empty() { 0.0 } else { 24.0 };
            let hi = (room / (7.0 * ROW)).clamp(2.5, 6.0);
            let dot = self.fit_dot(shown.chars().count().max(1), bw - d - GAUGE_SIDE_GAP - unit_w, 2.0, hi);
            let mut reading = div().flex().items_end().gap(px(6.0)).child(self.gauge_value(&shown, dot));
            if let Some(u) = self.unit(el) {
                reading = reading.child(u);
            }
            let mut side = div().flex().flex_col().justify_center().gap(px(10.0)).min_w_0();
            if !label.is_empty() {
                side = side.child(self.label(&label));
            }
            return div()
                .flex()
                .items_center()
                .gap(px(GAUGE_SIDE_GAP))
                .child(self.dial(d, frac, lit).flex_none())
                .child(side.child(reading))
                .into_any_element();
        }
        let d = if self.sc.compact { gauge_size(bw.min(bh - 22.0), 160.0) } else { gauge_size(bw, 220.0) };
        // The value sits inside the ring: it fits half the dial.
        let num_dot = self.fit_dot(shown.chars().count().max(1), d * 0.5, 1.0, (d * 0.028).clamp(1.5, 5.0));
        let mut middle = div().flex().flex_col().items_center().gap(px(4.0)).child(self.gauge_value(&shown, num_dot));
        if let Some(u) = self.unit(el) {
            middle = middle.child(u);
        }
        let face = self.dial(d, frac, lit).flex_none().flex().items_center().justify_center().child(middle);
        let mut col = div().flex().flex_col().gap(px(8.0));
        if !label.is_empty() {
            col = col.child(self.label(&label));
        }
        col.child(face).into_any_element()
    }

    /// A `d` px dial with `frac` of its dots lit in `lit`.
    fn dial(&self, d: f32, frac: f32, lit: Rgba) -> gpui::Div {
        let off = self.pal().off;
        let dots = canvas(
            |_, _, _| (),
            move |b, (), window, _| {
                let r = d / 2.0;
                let dot_d = (d * 0.05).clamp(2.5, 7.0);
                let on = (frac * GAUGE_DOTS as f32).round() as usize;
                for (i, (x, y)) in gauge_dots(r - dot_d).into_iter().enumerate() {
                    paint::dot(window, &b, r + x, r + y, dot_d, if i < on { lit } else { off });
                }
            },
        )
        .absolute()
        .size_full();
        div().relative().size(px(d)).child(dots)
    }

    /// The value of a dial (Gauge, Ring) in tabular sans, as tall as dot-matrix numerals of `dot` would be.
    pub(crate) fn gauge_value(&self, shown: &str, dot: f32) -> AnyElement {
        let size = (dot * 9.0).round().max(11.0);
        div()
            .font_family(style::sans())
            .font_features(style::tabular())
            .font_weight(FontWeight::MEDIUM)
            .text_size(px(size))
            .line_height(px(size))
            .text_color(self.pal().dot)
            .whitespace_nowrap()
            .child(shown.to_string())
            .into_any_element()
    }

    /// `style`: the dot row (default), `bar` (a hairline track) or `segments` (ten capsules).
    /// The meter eases to a new value (the label shows the new value at once).
    pub(crate) fn progress(&self, el: &Value, path: &str) -> AnyElement {
        let v = props::num(el, "value").unwrap_or(0.0).clamp(0.0, 100.0);
        let past_warn = props::num(el, "warn").is_some_and(|w| v >= w);
        let shown = self.eased(el, path, "bar", v);
        let on = self.value_ink(el, past_warn || props::red_tone(el));
        let off = self.pal().off;
        let mut d = div().flex().flex_col().gap(px(6.0));
        if !props::s(el, "label").is_empty() {
            d = d.child(
                div()
                    .flex()
                    .justify_between()
                    .child(self.label(&props::text(el, "label")))
                    .child(div().font_family(style::mono()).text_size(px(11.0)).text_color(self.pal().muted).child(format!("{v:.0}%"))),
            );
        }
        let meter = match props::s(el, "style") {
            "bar" => div()
                .relative()
                .h(px(4.0))
                .w_full()
                .rounded_full()
                .bg(off)
                .child(div().absolute().left_0().top_0().h_full().w(relative((shown / 100.0) as f32)).rounded_full().bg(on)),
            "segments" => {
                let lit = (shown / 10.0).round() as usize;
                div().flex().gap(px(3.0)).w_full().children((0..10).map(move |i| div().flex_1().h(px(8.0)).rounded_full().bg(if i < lit { on } else { off })))
            }
            _ => {
                let lit = ((shown / 100.0) * 16.0).round() as usize;
                div().flex().gap(px(4.0)).children((0..16).map(move |i| div().size(px(6.0)).rounded_full().bg(if i < lit { on } else { off })))
            }
        };
        d.child(meter).into_any_element()
    }
}

/// A Delta as the Metric it draws: the value as the hero and the change against `previous` under it,
/// "+12 (+4.1%)" with an up or down arrow. Direction is shown by the arrow, never by red; red comes only
/// from `tone`, like any key datum.
pub(crate) fn delta_metric(el: &Value) -> Value {
    let value = props::text(el, "value");
    let unit = props::text(el, "unit");
    let (now, prev) = (props::num(el, "value"), props::num(el, "previous"));
    let decimals = [props::get(el, "value"), props::get(el, "previous")]
        .into_iter()
        .flatten()
        .map(|v| props::display(v).split_once('.').map_or(0, |(_, f)| f.trim_end_matches('%').len()))
        .max()
        .unwrap_or(0)
        .min(2);
    let (trend, line) = match (now, prev) {
        (Some(n), Some(p)) => {
            let d = n - p;
            let sign = |x: f64| if x > 0.0 { "+" } else if x < 0.0 { "−" } else { "" };
            let mut line = format!("{}{:.*}{unit}", sign(d), decimals, d.abs());
            if p != 0.0 {
                let pct = d / p.abs() * 100.0;
                line.push_str(&format!(" ({}{:.1}%)", sign(pct), pct.abs()));
            }
            (if d > 0.0 { "up" } else if d < 0.0 { "down" } else { "flat" }, line)
        }
        _ => ("", String::new()),
    };
    let mut p = json!({ "label": props::text(el, "label"), "value": value, "unit": unit, "delta": line, "trend": trend });
    for k in ["tone", "demoted", "key", "est", "icon"] {
        if let Some(v) = props::get(el, k) {
            p[k] = v.clone();
        }
    }
    json!({ "type": "Metric", "props": p })
}

/// Dots on a Gauge arc.
const GAUGE_DOTS: usize = 27;

/// Dot centres of a 270° gauge arc of radius `r` around (0, 0), from the lower left clockwise.
pub(crate) fn gauge_dots(r: f32) -> Vec<(f32, f32)> {
    (0..GAUGE_DOTS)
        .map(|i| {
            let a = (135.0 + 270.0 * i as f32 / (GAUGE_DOTS - 1) as f32).to_radians();
            (r * a.cos(), r * a.sin())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_metric_too_long_for_its_cell_is_text_that_fits() {
        // "1705.25" in a 90 px cell with a unit: not even the smallest matrix fits; the text does.
        assert!(dotmatrix::width_for(7, METRIC_MIN_DOT) > 46.0);
        let size = mono_fit(7, 46.0);
        assert!(7.0 * 0.6 * size <= 46.5 && size >= 11.0);
        assert_eq!(mono_fit(3, 400.0), 20.0, "never larger than a lead line");
    }

    use serde_json::json;

    #[test]
    fn hero_figures_take_the_largest_size_that_fits() {
        // A 4x2 tile's body: the height caps it at the hero's largest size.
        assert_eq!(figure_size(3, 800.0, 300.0, HERO_MAX), Some(HERO_MAX));
        // A 2x1 tile beside its label: the body's height sets it.
        assert_eq!(figure_size(2, 300.0, 70.0, HERO_MAX), Some(70.0));
        // Width-bound: five figures in 200 px.
        let s = figure_size(5, 200.0, 300.0, HERO_MAX).unwrap();
        assert!(5.0 * FIGURE_W * s <= 200.0 && s >= 60.0);
        // Too cramped for even the smallest figure: the caller sets mono text.
        assert_eq!(figure_size(9, 90.0, 60.0, HERO_MAX), None);
        assert_eq!(figure_size(2, 400.0, 20.0, HERO_MAX), None);
    }

    #[test]
    fn delta_against_previous() {
        let m = delta_metric(&json!({ "type": "Delta", "props": { "label": "users", "value": 1250, "previous": 1200 } }));
        assert_eq!((m["props"]["delta"].as_str(), m["props"]["trend"].as_str()), (Some("+50 (+4.2%)"), Some("up")));
        let m = delta_metric(&json!({ "type": "Delta", "props": { "value": "3.10", "previous": "3.4", "unit": "s" } }));
        assert_eq!((m["props"]["delta"].as_str(), m["props"]["trend"].as_str()), (Some("−0.30s (−8.8%)"), Some("down")));
        let m = delta_metric(&json!({ "type": "Delta", "props": { "value": "…" } }));
        assert_eq!(m["props"]["delta"], "");
    }

    #[test]
    fn gauge_arc_is_symmetric() {
        let dots = gauge_dots(50.0);
        assert_eq!(dots.len(), GAUGE_DOTS);
        let (first, last) = (dots[0], dots[GAUGE_DOTS - 1]);
        assert!((first.0 + last.0).abs() < 1e-3 && (first.1 - last.1).abs() < 1e-3);
        // The middle dot is at the top.
        let mid = dots[GAUGE_DOTS / 2];
        assert!(mid.0.abs() < 1e-3 && (mid.1 + 50.0).abs() < 1e-3);
    }
}
