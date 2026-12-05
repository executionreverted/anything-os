//! Small data visuals: Sparkline, Ring, Heatmap and Rating. Ink only; a Ring past `warn` and a
//! Heatmap `highlight` cell may carry the key-datum red.
//!   {"type":"Sparkline","props":{"data":[3,5,4,8],"kind":"line|bar","label":"cpu","value":"8","unit":"%"}}
//!   {"type":"Ring","props":{"value":72,"max":100,"label":"disk","unit":"%","warn":90}}
//!   {"type":"Ring","props":{"segments":[{"value":5,"label":"done"},{"value":3,"label":"open"}]}}
//!   {"type":"Heatmap","props":{"data":[0,2,5,1,...],"rows":7,"levels":4,"labels":["Jan","Dec"]}}
//!   {"type":"Rating","props":{"value":4.5,"max":5,"style":"stars|dots","label":"review"}}
use crate::chart;
use crate::layout::{chart_rows, gauge_size, CHART_MIN_PLOT, GAUGE_MIN, GAUGE_SIDE_GAP};
use crate::paint;
use crate::props;
use crate::render::Ren;
use crate::GenuiHost;
use gpui::{canvas, div, prelude::*, px, AnyElement, Rgba};
use os_ui::style;
use serde_json::Value;

/// Height of an inline Sparkline (without `height`).
pub(crate) const SPARK_H: f32 = 20.0;

/// Dots around a Ring.
const RING_DOTS: usize = 40;

/// At most this many Ring segments get their own shade and legend row.
pub(crate) const RING_SEGMENTS: usize = 4;

/// A Ring legend row.
pub(crate) const LEGEND_ROW: f32 = 16.0;

/// The value sits inside a Ring at least this wide; a smaller ring has it beside.
const RING_VALUE_INSIDE: f32 = 88.0;

/// At most this many Heatmap cells are drawn (a year of days and then some).
pub const HEATMAP_CELLS: usize = 400;

/// A Heatmap cell is at most this pitch (outside a tile, where width alone would make it huge).
pub(crate) const HEATMAP_PITCH: f32 = 18.0;

/// One mark of a Rating and the gap after it.
pub(crate) const RATING_MARK: f32 = 12.0;
const RATING_GAP: f32 = 4.0;

/// Ring segments as fractions of the whole, with their labels and shown values. A plain `value`
/// is one segment of `max` (default 100); `segments` share `max`, or their sum when there is none.
pub(crate) fn ring_parts(el: &Value) -> Vec<(f32, String, String)> {
    let segs = props::items(el, "segments");
    if segs.is_empty() {
        let max = props::num(el, "max").unwrap_or(100.0);
        let v = props::num(el, "value").unwrap_or(0.0);
        let frac = if max > 0.0 { (v / max).clamp(0.0, 1.0) as f32 } else { 0.0 };
        return vec![(frac, props::text(el, "label"), props::text(el, "value"))];
    }
    let vals: Vec<f64> = segs.iter().map(|s| props::as_num(&s["value"]).unwrap_or(0.0).max(0.0)).collect();
    let total = props::num(el, "max").unwrap_or_else(|| vals.iter().sum::<f64>()).max(1e-9);
    segs.iter()
        .zip(&vals)
        .take(RING_SEGMENTS)
        .map(|(s, v)| ((v / total) as f32, props::display(&s["label"]), props::display(&s["value"])))
        .collect()
}

/// Which segment each ring dot belongs to (None = unlit), clockwise from the top.
pub(crate) fn ring_fill(parts: &[(f32, String, String)], dots: usize) -> Vec<Option<usize>> {
    (0..dots)
        .map(|i| {
            let at = (i as f32 + 0.5) / dots as f32;
            let mut edge = 0.0;
            parts.iter().position(|(f, _, _)| {
                edge += f;
                at < edge
            })
        })
        .collect()
}

/// Heatmap cells (missing or non-numeric = 0) and the intensity level of each, 0..=levels.
pub(crate) fn heat_levels(el: &Value) -> Vec<u8> {
    let all = props::items(el, "data");
    let vals: Vec<f64> = all[all.len().saturating_sub(HEATMAP_CELLS)..].iter().map(|v| props::as_num(v).unwrap_or(0.0)).collect();
    let levels = heat_level_count(el);
    let max = props::num(el, "max").unwrap_or_else(|| vals.iter().copied().fold(0.0, f64::max));
    vals.iter()
        .map(|&v| if v <= 0.0 || max <= 0.0 { 0 } else { ((v / max).min(1.0) * levels as f64).ceil().max(1.0) as u8 })
        .collect()
}

pub(crate) fn heat_level_count(el: &Value) -> u8 {
    props::num(el, "levels").map_or(4, |l| l as u8).clamp(1, 6)
}

/// Rows of a Heatmap (cells run down a column first, as in a contribution calendar).
pub(crate) fn heat_rows(el: &Value) -> usize {
    props::num(el, "rows").map_or(7, |r| r as usize).clamp(1, 12)
}

pub(crate) fn heat_cols(el: &Value) -> usize {
    props::items(el, "data").len().min(HEATMAP_CELLS).div_ceil(heat_rows(el)).max(1)
}

/// A star with five points in a `d` box at (x, y).
fn star(x: f32, y: f32, d: f32) -> Vec<(f32, f32)> {
    let (cx, cy, r) = (x + d / 2.0, y + d / 2.0 + d * 0.04, d / 2.0);
    (0..10)
        .map(|i| {
            let a = (-90.0 + 36.0 * i as f32).to_radians();
            let rr = if i % 2 == 0 { r } else { r * 0.45 };
            (cx + rr * a.cos(), cy + rr * a.sin())
        })
        .collect()
}

impl<H: GenuiHost> Ren<'_, H> {
    /// A line or bars the height of a text line: next to a number, in a row, in a list.
    pub(crate) fn sparkline(&self, el: &Value) -> AnyElement {
        let data = chart::values(el);
        let bars = props::s(el, "kind") == "bar";
        let range = chart::range(&data, props::num(el, "min"), props::num(el, "max"), bars);
        let h = props::num(el, "height").map_or(SPARK_H, |h| h as f32);
        let pal = *self.pal();
        let plot = canvas(
            |_, _, _| (),
            move |b, (), window, _| {
                let (w, ph) = (paint::width(&b), paint::height(&b));
                let pts: Vec<(f32, f32)> = chart::plot(&data, range, w - 2.0, ph - 2.0, bars).into_iter().map(|(x, y)| (x + 1.0, y + 1.0)).collect();
                if bars {
                    let slot = (w - 2.0) / data.len().max(1) as f32;
                    let bw = (slot - 1.5).max(1.0);
                    let zero = chart::plot(&[0.0], range, 1.0, ph - 2.0, false)[0].1 + 1.0;
                    for &(x, y) in &pts {
                        paint::rect(window, &b, x - bw / 2.0, y.min(zero), bw, (zero - y).abs().max(1.0), 0.5, pal.dot);
                    }
                } else {
                    paint::polylines(window, &b, &[pts], 1.25, pal.fg);
                }
            },
        )
        .flex_1()
        .min_w(px(24.0))
        .h(px(h));
        let label = props::text(el, "label");
        let value = props::text(el, "value");
        let mut row = div().flex().items_center().gap(px(10.0)).h(px(h));
        if !label.is_empty() {
            row = row.child(self.label(&label).flex_none());
        }
        row = row.child(plot);
        if !value.is_empty() {
            row = row.child(
                div().flex_none().font_family(style::mono()).text_size(px(11.0)).text_color(pal.fg).child(format!("{value}{}", props::text(el, "unit"))),
            );
        }
        row.into_any_element()
    }

    /// A ring of dots: one value of `max`, or up to four segments in four grays. A single value past
    /// `warn` (or with a red tone) lights in the key-datum red. A single value eases to a new one.
    pub(crate) fn ring(&self, el: &Value, path: &str) -> AnyElement {
        let mut parts = ring_parts(el);
        let single = props::items(el, "segments").is_empty();
        if single {
            parts[0].0 = self.eased(el, path, "ring", parts[0].0 as f64) as f32;
        }
        let past_warn = single && props::num(el, "warn").is_some_and(|w| props::num(el, "value").is_some_and(|v| v >= w));
        let lead = self.value_ink(el, past_warn || props::red_tone(el));
        let pal = *self.pal();
        let shades: [Rgba; RING_SEGMENTS] = [lead, paint::alpha(pal.dot, 0.62), paint::alpha(pal.dot, 0.38), paint::alpha(pal.dot, 0.2)];
        let fill = ring_fill(&parts, RING_DOTS);
        let label = props::text(el, "label");
        let legend = !single;
        let (bw, bh) = self.host.body();
        let side_h = if label.is_empty() { 0.0 } else { 22.0 } + if legend { parts.len() as f32 * LEGEND_ROW } else { 0.0 };
        let d = if self.sc.compact { gauge_size(bh.min(bw * 0.45), 160.0) } else { gauge_size(bw * 0.5, 200.0).max(side_h) };
        let off = pal.off;
        let dots = canvas(
            |_, _, _| (),
            move |b, (), window, _| {
                let r = d / 2.0;
                let dot_d = (d * 0.055).clamp(2.5, 7.0);
                let rr = r - dot_d;
                for (i, seg) in fill.iter().enumerate() {
                    let a = (-90.0 + 360.0 * i as f32 / RING_DOTS as f32).to_radians();
                    paint::dot(window, &b, r + rr * a.cos(), r + rr * a.sin(), dot_d, seg.map_or(off, |s| shades[s]));
                }
            },
        )
        .absolute()
        .size_full();
        let mut face = div().relative().flex_none().size(px(d)).flex().items_center().justify_center().child(dots);
        let mut side = div().flex().flex_col().justify_center().gap(px(4.0)).min_w_0();
        if !label.is_empty() {
            side = side.child(self.label(&label).pb(px(6.0)));
        }
        if single {
            let shown = props::text(el, "value");
            let mut reading = div().flex().items_end().gap(px(6.0));
            if d >= RING_VALUE_INSIDE {
                let dot = self.fit_dot(shown.chars().count().max(1), d * 0.5, 1.0, (d * 0.028).clamp(1.5, 5.0));
                reading = reading.child(self.gauge_value(&shown, dot));
                if let Some(u) = self.unit(el) {
                    reading = reading.child(u);
                }
                face = face.child(reading);
            } else {
                let room = d - if label.is_empty() { 0.0 } else { 24.0 };
                let dot = self.fit_dot(shown.chars().count().max(1), bw - d - GAUGE_SIDE_GAP - 40.0, 2.0, (room / 10.0).clamp(2.5, 5.0));
                reading = reading.child(self.gauge_value(&shown, dot));
                if let Some(u) = self.unit(el) {
                    reading = reading.child(u);
                }
                side = side.child(reading);
            }
        } else {
            for (i, (_, name, value)) in parts.iter().enumerate() {
                side = side.child(
                    div()
                        .h(px(LEGEND_ROW - 4.0))
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(div().size(px(6.0)).flex_none().rounded_full().bg(shades[i]))
                        .child(self.label(name).flex_1().min_w_0().truncate())
                        .child(div().flex_none().font_family(style::mono()).text_size(px(11.0)).text_color(pal.fg).child(value.clone())),
                );
            }
        }
        div().flex().items_center().gap(px(GAUGE_SIDE_GAP)).child(face).child(side.flex_1()).into_any_element()
    }

    /// A grid of cells in `levels` grays, column by column (`rows` per column, 7 for days of the week).
    pub(crate) fn heatmap(&self, el: &Value) -> AnyElement {
        let cells = heat_levels(el);
        let levels = heat_level_count(el);
        let (rows, cols) = (heat_rows(el), heat_cols(el));
        let pal = *self.pal();
        // The highlighted point is the one thing to look at: the action colour.
        let hot = if props::demoted(el) { pal.fg } else { pal.hot() };
        let highlight = props::num(el, "highlight").map(|h| h as usize).filter(|&h| h < cells.len());
        let (bw, _) = self.host.body();
        let room = if self.sc.compact { chart_rows(el) } else { 0.0 };
        let box_h = (self.visual_h(el, f32::INFINITY) - room).max(CHART_MIN_PLOT);
        let pitch = (bw / cols as f32).min(box_h / rows as f32).min(if self.sc.compact { f32::INFINITY } else { HEATMAP_PITCH }).max(2.0);
        let ink = move |l: u8| if l == 0 { pal.off } else { paint::alpha(pal.dot, 0.25 + 0.75 * l as f32 / levels as f32) };
        let grid = canvas(
            |_, _, _| (),
            move |b, (), window, _| {
                let cell = pitch * 0.78;
                for (i, &l) in cells.iter().enumerate() {
                    let (c, r) = (i / rows, i % rows);
                    let color = if highlight == Some(i) { hot } else { ink(l) };
                    paint::rect(window, &b, c as f32 * pitch, r as f32 * pitch, cell, cell, cell * 0.25, color);
                }
            },
        )
        .w(px(pitch * cols as f32))
        .h(px(pitch * rows as f32));
        let mut d = div().flex().flex_col().gap(px(6.0));
        let label = props::text(el, "label");
        if !label.is_empty() || !props::s(el, "unit").is_empty() {
            d = d.child(self.label(&label));
        }
        d = d.child(grid);
        let labels = props::strings(el, "labels");
        if !labels.is_empty() {
            let last = if labels.len() > 1 { labels.last().cloned().unwrap_or_default() } else { String::new() };
            d = d.child(
                div()
                    .w(px(pitch * cols as f32))
                    .flex()
                    .justify_between()
                    .font_family(style::mono())
                    .text_size(px(style::size::LABEL))
                    .text_color(pal.faint)
                    .child(self.sentence(&labels[0]))
                    .child(self.sentence(&last)),
            );
        }
        d.into_any_element()
    }

    /// Stars or dots out of `max`; a half step shows in the muted ink.
    pub(crate) fn rating(&self, el: &Value) -> AnyElement {
        let max = props::num(el, "max").map_or(5, |m| m as usize).clamp(1, 10);
        let value = props::num(el, "value").unwrap_or(0.0);
        let stars = props::s(el, "style") != "dots";
        let pal = *self.pal();
        let marks = canvas(
            |_, _, _| (),
            move |b, (), window, _| {
                for i in 0..max {
                    let ink = if value >= i as f64 + 1.0 {
                        pal.dot
                    } else if value >= i as f64 + 0.5 {
                        pal.muted
                    } else {
                        pal.off
                    };
                    let x = i as f32 * (RATING_MARK + RATING_GAP);
                    if stars {
                        paint::polygon(window, &b, &star(x, 0.0, RATING_MARK), ink);
                    } else {
                        paint::dot(window, &b, x + RATING_MARK / 2.0, RATING_MARK / 2.0, RATING_MARK * 0.7, ink);
                    }
                }
            },
        )
        .flex_none()
        .w(px(max as f32 * (RATING_MARK + RATING_GAP) - RATING_GAP))
        .h(px(RATING_MARK));
        let mut row = div().flex().items_center().gap(px(10.0)).h(px(RATING_MARK + 4.0));
        let label = props::text(el, "label");
        if !label.is_empty() {
            row = row.child(self.label(&label).flex_1().min_w_0());
        }
        row.child(marks)
            .child(div().flex_none().font_family(style::mono()).text_size(px(11.0)).text_color(pal.muted).child(props::text(el, "value")))
            .into_any_element()
    }
}

/// The smallest Ring inside a tile.
pub(crate) const RING_MIN: f32 = GAUGE_MIN;

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn ring_segments_fill_in_order() {
        let el = json!({ "type": "Ring", "props": { "segments": [{ "value": 1, "label": "a" }, { "value": 1, "label": "b" }], "max": 4 } });
        let parts = ring_parts(&el);
        assert_eq!(parts.iter().map(|p| p.0).collect::<Vec<_>>(), vec![0.25, 0.25]);
        let fill = ring_fill(&parts, 8);
        assert_eq!(fill, vec![Some(0), Some(0), Some(1), Some(1), None, None, None, None]);
        let single = ring_parts(&json!({ "type": "Ring", "props": { "value": 50 } }));
        assert_eq!(single[0].0, 0.5);
        // Without max the segments fill the whole ring.
        let whole = ring_parts(&json!({ "type": "Ring", "props": { "segments": [{ "value": 3 }, { "value": 1 }] } }));
        assert_eq!(ring_fill(&whole, 4), vec![Some(0), Some(0), Some(0), Some(1)]);
    }

    #[test]
    fn heat_levels_scale_to_the_max() {
        let el = json!({ "type": "Heatmap", "props": { "data": [0, 1, 2, 4, null, "8"], "levels": 4 } });
        assert_eq!(heat_levels(&el), vec![0, 1, 1, 2, 0, 4]);
        assert_eq!((heat_rows(&el), heat_cols(&el)), (7, 1));
        let year = json!({ "type": "Heatmap", "props": { "data": vec![1; 365] } });
        assert_eq!(heat_cols(&year), 53);
    }
}
