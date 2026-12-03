//! Number components: Metric, Display, Gauge and Progress. Numbers are heroes: dot-matrix numerals
//! sized to the space they have, a `~` prefix for estimates, the key-datum red past a threshold.
use crate::check::Lint;
use crate::layout::{gauge_beside, gauge_size, DISPLAY_MIN_DOT, GAUGE_SIDE_GAP, GAUGE_STACKED_MIN};
use crate::paint;
use crate::props;
use crate::render::Ren;
use crate::{GenuiHost, Tier};
use gpui::{canvas, div, prelude::*, px, relative, AnyElement, FontWeight, Rgba};
use os_ui::{dotmatrix, style};
use serde_json::Value;

/// Dot pitch of the matrix font relative to the dot diameter (dots plus gaps, one glyph row).
const ROW: f32 = 1.45;

impl<H: GenuiHost> Ren<'_, H> {
    /// The value's ink: red for an undemoted key datum, else the lit-dot ink.
    fn value_ink(&self, el: &Value, red: bool) -> Rgba {
        if red && !props::demoted(el) {
            style::red() // red: KEY-DATUM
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
            let prev = if self.flash { self.host.changed_prev(&self.memory_key(el, path), value) } else { None };
            let hot = match self.host.tier() {
                Tier::Full => style::flash(),
                Tier::Lean => pal.off,
            };
            dotmatrix::dot_text_diff(value, prev.as_deref(), dot, color, pal.off, hot)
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

    /// The largest dot size in `[lo, hi]` at which `chars` matrix characters fit `width`.
    fn fit_dot(&self, chars: usize, width: f32, lo: f32, hi: f32) -> f32 {
        let mut dot = hi;
        while dot > lo && dotmatrix::width_for(chars, dot) > width {
            dot -= 0.25;
        }
        dot
    }

    fn unit(&self, el: &Value) -> Option<gpui::Div> {
        let unit = props::text(el, "unit");
        (!unit.is_empty()).then(|| div().font_family(style::mono()).text_size(px(12.0)).text_color(self.pal().muted).child(unit))
    }

    /// Label, hero value (+ unit), and a delta / trend line.
    pub(crate) fn metric(&self, el: &Value, path: &str) -> AnyElement {
        let value = props::text(el, "value");
        let (bw, bh) = self.host.body();
        let unit_w = if props::s(el, "unit").is_empty() { 0.0 } else { 40.0 };
        let chars = value.chars().count().max(1) + usize::from(props::flag(el, "est"));
        let hi = ((bh - 40.0) / (7.0 * ROW)).clamp(3.0, 9.0);
        let dot = self.fit_dot(chars, bw - 4.0 - unit_w, 2.5, hi);
        let color = self.value_ink(el, props::red_tone(el));
        let mut hero = div().flex().items_end().gap(px(8.0)).child(self.numeral(el, path, &value, dot, color));
        if let Some(u) = self.unit(el) {
            hero = hero.child(u);
        }
        let mut d = div().flex().flex_col().gap(px(8.0)).child(self.label(&props::text(el, "label"))).child(hero);
        let trend = match props::s(el, "trend") {
            "up" => "↗",
            "down" => "↘",
            "flat" => "→",
            _ => "",
        };
        let delta = props::text(el, "delta");
        if !delta.is_empty() || !trend.is_empty() {
            let line = [trend, delta.as_str()].iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join(" ");
            d = d.child(div().font_family(style::mono()).text_size(px(11.0)).text_color(self.pal().muted).child(line));
        }
        d.into_any_element()
    }

    /// One giant dot-matrix value that fills its box (the slide and hero-tile number).
    pub(crate) fn display(&self, el: &Value, path: &str) -> AnyElement {
        let value = props::text(el, "value");
        let (bw, bh) = self.host.body();
        let label = props::text(el, "label");
        let room = bh - if label.is_empty() { 0.0 } else { 22.0 };
        let hi = (room / (7.0 * ROW)).clamp(DISPLAY_MIN_DOT, if self.sc.compact { 14.0 } else { 48.0 });
        let chars = value.chars().count().max(1) + usize::from(props::flag(el, "est"));
        let dot = self.fit_dot(chars, bw - 4.0, 2.5, hi);
        let color = self.value_ink(el, props::red_tone(el));
        let mut d = div().flex().flex_col().gap(px(10.0));
        if !label.is_empty() {
            d = d.child(self.label(&label));
        }
        d.child(self.numeral(el, path, &value, dot, color)).into_any_element()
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

    /// The gauge's value in dot-matrix numerals (mono text when the matrix font lacks a character).
    fn gauge_value(&self, shown: &str, dot: f32) -> AnyElement {
        if dotmatrix::supports(shown) {
            dotmatrix::dot_text(shown, dot, self.pal().dot, self.pal().off)
        } else {
            div().font_family(style::mono()).text_size(px(dot * 7.0)).text_color(self.pal().fg).child(shown.to_string()).into_any_element()
        }
    }

    /// `style`: the dot row (default), `bar` (a hairline track) or `segments` (ten capsules).
    pub(crate) fn progress(&self, el: &Value) -> AnyElement {
        let v = props::num(el, "value").unwrap_or(0.0).clamp(0.0, 100.0);
        let past_warn = props::num(el, "warn").is_some_and(|w| v >= w);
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
                .child(div().absolute().left_0().top_0().h_full().w(relative((v / 100.0) as f32)).rounded_full().bg(on)),
            "segments" => {
                let lit = (v / 10.0).round() as usize;
                div().flex().gap(px(3.0)).w_full().children((0..10).map(move |i| div().flex_1().h(px(8.0)).rounded_full().bg(if i < lit { on } else { off })))
            }
            _ => {
                let lit = ((v / 100.0) * 16.0).round() as usize;
                div().flex().gap(px(4.0)).children((0..16).map(move |i| div().size(px(6.0)).rounded_full().bg(if i < lit { on } else { off })))
            }
        };
        d.child(meter).into_any_element()
    }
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
