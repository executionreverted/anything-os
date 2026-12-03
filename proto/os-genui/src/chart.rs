//! Chart: one series as a line, area, bars or dots. Ink only; one `highlight` point may carry the
//! key-datum red.
//!   {"type":"Chart","props":{"kind":"line|area|bar|dots","data":[...],"labels":[...],
//!    "highlight":3,"min":0,"max":100,"label":"temp","unit":"°"}}
use crate::check::Lint;
use crate::paint;
use crate::props;
use crate::render::Ren;
use crate::GenuiHost;
use gpui::{canvas, div, prelude::*, px, AnyElement};
use os_ui::style;
use serde_json::Value;

/// At most this many points are drawn (the most recent ones).
pub const MAX_POINTS: usize = 200;

/// Height of a header or axis-label row above or below the plot, with its gap.
const AXIS_ROW: f32 = 21.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Line,
    Area,
    Bar,
    Dots,
}

impl Kind {
    fn parse(s: &str) -> Self {
        match s {
            "area" => Kind::Area,
            "bar" | "bars" => Kind::Bar,
            "dots" | "scatter" => Kind::Dots,
            _ => Kind::Line,
        }
    }
}

/// The series: numbers, numeric strings, or objects with `y` / `value`.
pub fn values(el: &Value) -> Vec<f64> {
    let all: Vec<f64> = props::items(el, "data")
        .iter()
        .filter_map(|v| match v {
            Value::Object(o) => o.get("y").or_else(|| o.get("value")).and_then(props::as_num),
            other => props::as_num(other),
        })
        .collect();
    all[all.len().saturating_sub(MAX_POINTS)..].to_vec()
}

/// The value range: explicit `min`/`max`, else the data's; bars always include 0. Never empty.
pub fn range(values: &[f64], min: Option<f64>, max: Option<f64>, bars: bool) -> (f64, f64) {
    let lo = values.iter().copied().fold(f64::INFINITY, f64::min);
    let hi = values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let (mut lo, mut hi) = (min.unwrap_or(if lo.is_finite() { lo } else { 0.0 }), max.unwrap_or(if hi.is_finite() { hi } else { 1.0 }));
    if bars {
        lo = lo.min(0.0);
        hi = hi.max(0.0);
    }
    if hi - lo < 1e-9 {
        lo -= 1.0;
        hi += 1.0;
    }
    (lo, hi)
}

/// Point positions in a w × h box (y grows down). Line points span the full width; bar points are
/// the centres of equal slots.
pub fn plot(values: &[f64], (lo, hi): (f64, f64), w: f32, h: f32, slots: bool) -> Vec<(f32, f32)> {
    let n = values.len();
    values
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let x = if slots {
                (i as f32 + 0.5) * w / n as f32
            } else if n > 1 {
                i as f32 * w / (n - 1) as f32
            } else {
                w / 2.0
            };
            let t = ((v - lo) / (hi - lo)).clamp(0.0, 1.0) as f32;
            (x, h - t * h)
        })
        .collect()
}

impl<H: GenuiHost> Ren<'_, H> {
    pub(crate) fn chart(&self, el: &Value) -> AnyElement {
        let data = values(el);
        let total = props::items(el, "data").len();
        if !(3..=MAX_POINTS).contains(&total) {
            self.host.lint(Lint::ChartPoints(total));
        }
        let kind = Kind::parse(props::s(el, "kind"));
        let range = range(&data, props::num(el, "min"), props::num(el, "max"), kind == Kind::Bar);
        let highlight = props::num(el, "highlight").map(|h| h as usize).filter(|&h| h < data.len());
        let pal = *self.pal();
        let hot = if props::demoted(el) { pal.fg } else { style::red() }; // red: KEY-DATUM
        let labels = props::strings(el, "labels");
        let has_labels = !labels.is_empty();
        // Inside a tile the plot takes what the header and axis rows leave (each a label line + gap).
        let has_header = !props::s(el, "label").is_empty() || !props::s(el, "unit").is_empty();
        let room = if self.sc.compact { AXIS_ROW * (f32::from(u8::from(has_header)) + f32::from(u8::from(has_labels))) } else { 0.0 };
        let h = self.visual_h(el, 40.0, 200.0) - room;
        let h = h.max(32.0);

        let plot_area = canvas(
            |_, _, _| (),
            move |b, (), window, _| {
                let (w, ph) = (paint::width(&b), paint::height(&b));
                // Leave room so dots and the line weight stay inside the box.
                let (inset, ih) = (3.0, ph - 6.0);
                let pts: Vec<(f32, f32)> = plot(&data, range, w - 2.0 * inset, ih, kind == Kind::Bar)
                    .into_iter()
                    .map(|(x, y)| (x + inset, y + inset))
                    .collect();
                paint::rect(window, &b, 0.0, ph - 1.0, w, 1.0, 0.0, pal.rule);
                match kind {
                    Kind::Bar => {
                        let slot = (w - 2.0 * inset) / data.len().max(1) as f32;
                        let bw = (slot - 2.0).max(1.0);
                        let zero = plot(&[0.0], range, 1.0, ih, false)[0].1 + inset;
                        for (i, &(x, y)) in pts.iter().enumerate() {
                            let ink = if highlight == Some(i) { hot } else { pal.dot };
                            paint::rect(window, &b, x - bw / 2.0, y.min(zero), bw, (zero - y).abs().max(1.0), 1.0, ink);
                        }
                    }
                    Kind::Dots => {
                        for &(x, y) in &pts {
                            paint::dot(window, &b, x, y, 3.0, pal.dot);
                        }
                    }
                    Kind::Line | Kind::Area => {
                        if kind == Kind::Area && pts.len() > 1 {
                            let mut poly = pts.clone();
                            poly.push((pts[pts.len() - 1].0, ph));
                            poly.push((pts[0].0, ph));
                            paint::polygon(window, &b, &poly, paint::alpha(pal.fg, 0.10));
                        }
                        paint::polylines(window, &b, &[pts.clone()], 1.5, pal.fg);
                    }
                }
                if let Some(i) = highlight.filter(|_| kind != Kind::Bar) {
                    let (x, y) = pts[i];
                    paint::dot(window, &b, x, y, 7.0, hot);
                }
            },
        )
        .w_full()
        .h(px(h));

        let mut d = div().flex().flex_col().gap(px(6.0));
        let label = props::text(el, "label");
        if !label.is_empty() || !props::s(el, "unit").is_empty() {
            let last = props::items(el, "data").last().map(chart_value).unwrap_or_default();
            let unit = props::text(el, "unit");
            d = d.child(
                div()
                    .flex()
                    .justify_between()
                    .child(self.label(&label))
                    .child(div().font_family(style::mono()).text_size(px(11.0)).text_color(pal.muted).child(format!("{last}{unit}"))),
            );
        }
        d = d.child(plot_area);
        if has_labels {
            let first = labels.first().cloned().unwrap_or_default();
            let last = if labels.len() > 1 { labels.last().cloned().unwrap_or_default() } else { String::new() };
            d = d.child(
                div()
                    .flex()
                    .justify_between()
                    .font_family(style::mono())
                    .text_size(px(style::size::LABEL))
                    .text_color(pal.faint)
                    .child(self.upper(&first))
                    .child(self.upper(&last)),
            );
        }
        d.into_any_element()
    }
}

fn chart_value(v: &Value) -> String {
    match v {
        Value::Object(o) => o.get("y").or_else(|| o.get("value")).map(props::display).unwrap_or_default(),
        other => props::display(other),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn series_from_mixed_data() {
        let el = json!({ "type": "Chart", "props": { "data": [1, "2", { "y": 3 }, { "value": 4 }, null] } });
        assert_eq!(values(&el), vec![1.0, 2.0, 3.0, 4.0]);
        let long = json!({ "type": "Chart", "props": { "data": (0..250).collect::<Vec<_>>() } });
        let v = values(&long);
        assert_eq!((v.len(), v[0]), (MAX_POINTS, 50.0));
    }

    #[test]
    fn plot_maps_range_to_box() {
        let v = [0.0, 5.0, 10.0];
        let pts = plot(&v, range(&v, None, None, false), 100.0, 50.0, false);
        assert_eq!(pts, vec![(0.0, 50.0), (50.0, 25.0), (100.0, 0.0)]);
        // A flat series still has a range.
        assert_eq!(range(&[3.0, 3.0], None, None, false), (2.0, 4.0));
        // Bars include zero.
        assert_eq!(range(&[2.0, 4.0], None, None, true), (0.0, 4.0));
    }
}
