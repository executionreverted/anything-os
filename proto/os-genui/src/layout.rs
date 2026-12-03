//! Layout estimation without a window: how tall an element tree is at a width, and whether the
//! compact (in-tile) rendering cuts anything off. Text widths come from a [`Measure`].
use crate::props::{self, children, ty};
use os_ui::style;
use serde_json::Value;

/// Text metrics. The shell and os-proof implement it with the window's text system; tests and
/// estimates without a window use [`FixedMeasure`].
pub trait Measure {
    /// Width in px of `text` on one line.
    fn advance(&self, text: &str, size: f32, weight: u16, mono: bool) -> f32;
    fn line_height(&self, size: f32) -> f32;
}

/// Every glyph has the same advance (a fraction of the font size).
#[derive(Clone, Copy, Debug)]
pub struct FixedMeasure {
    pub sans_em: f32,
    pub mono_em: f32,
}

impl Default for FixedMeasure {
    fn default() -> Self {
        Self { sans_em: 0.55, mono_em: 0.55 }
    }
}

impl Measure for FixedMeasure {
    fn advance(&self, text: &str, size: f32, _weight: u16, mono: bool) -> f32 {
        text.chars().count() as f32 * size * if mono { self.mono_em } else { self.sans_em }
    }

    fn line_height(&self, size: f32) -> f32 {
        size * 1.45
    }
}

/// Estimated height in px, and whether the compact rendering clamps or truncates something.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Est {
    pub h: f32,
    pub cut: bool,
}

impl Est {
    const fn fixed(h: f32) -> Self {
        Self { h, cut: false }
    }
}

/// Lines `text` wraps to at `width`.
fn lines(m: &dyn Measure, text: &str, size: f32, width: f32, mono: bool) -> usize {
    let width = width.max(size);
    text.split('\n').map(|l| ((m.advance(l, size, 400, mono) / width).ceil() as usize).max(1)).sum::<usize>().max(1)
}

/// Clamped text block: (height, cut).
fn clamped(m: &dyn Measure, text: &str, size: f32, width: f32, lh: f32, clamp: Option<usize>) -> Est {
    let n = lines(m, text, size, width, false);
    let shown = clamp.map_or(n, |c| n.min(c));
    Est { h: shown as f32 * lh, cut: clamp.is_some_and(|c| n > c) }
}

/// Mirrors the renderer's layout closely enough to tell whether a tile is clipped and how tall its
/// focus view is. `compact`: in-tile rendering (clamps and truncation) vs the expanded view.
pub fn estimate(el: &Value, width: f32, compact: bool, m: &dyn Measure) -> Est {
    let kids = children(el);
    let gap = props::gap(el);
    let width = width.max(40.0);
    let clamp = |n: usize| compact.then_some(n);
    let label_h = 22.0;
    match ty(el) {
        "Stack" => {
            let n = kids.len().max(1) as f32;
            if props::s(el, "direction") == "horizontal" {
                let cw = (width - gap * (n - 1.0)) / n;
                let ests: Vec<Est> = kids.iter().map(|k| estimate(k, cw, compact, m)).collect();
                Est { h: ests.iter().map(|e| e.h).fold(0.0, f32::max), cut: ests.iter().any(|e| e.cut) }
            } else {
                stacked(kids.iter().map(|k| estimate(k, width, compact, m)), gap)
            }
        }
        "Card" => {
            let title = if props::s(el, "title").is_empty() { 0.0 } else { label_h };
            let body = stacked(kids.iter().map(|k| estimate(k, width, compact, m)), 8.0);
            Est { h: title + body.h, cut: body.cut }
        }
        "Grid" => {
            let cols = grid_columns(el);
            let unit = (width - gap * (cols as f32 - 1.0)) / cols as f32;
            let mut rows: Vec<Est> = Vec::new();
            let mut used = cols;
            for k in kids {
                let span = grid_span(k, cols);
                let e = estimate(k, unit * span as f32 + gap * (span as f32 - 1.0), compact, m);
                if used + span > cols {
                    rows.push(e);
                    used = span;
                } else if let Some(r) = rows.last_mut() {
                    *r = Est { h: r.h.max(e.h), cut: r.cut || e.cut };
                    used += span;
                }
            }
            stacked(rows.into_iter(), gap)
        }
        "Heading" => {
            let size = heading_size(el);
            clamped(m, &props::text(el, "text"), size, width, m.line_height(size) * 0.9, clamp(2))
        }
        "Text" | "Markdown" => {
            let size = text_size(el);
            clamped(m, &props::text(el, "text"), size, width, m.line_height(size), clamp(3))
        }
        "Quote" => {
            let size = quote_size(compact);
            let body = clamped(m, &props::text(el, "text"), size, width, m.line_height(size), clamp(4));
            let by = if props::s(el, "by").is_empty() { 0.0 } else { label_h };
            Est { h: body.h + by, cut: body.cut }
        }
        "Code" => {
            let n = props::text(el, "text").lines().count().max(1);
            let shown = if compact { n.min(CODE_LINES) } else { n };
            Est { h: shown as f32 * 12.0 * 1.5 + 20.0, cut: compact && n > CODE_LINES }
        }
        "Callout" => {
            let title = if props::s(el, "title").is_empty() { 0.0 } else { label_h };
            let body = clamped(m, &props::text(el, "text"), style::size::BODY, width - 26.0, m.line_height(style::size::BODY), clamp(3));
            Est { h: 24.0 + title + body.h, cut: body.cut }
        }
        // Dot numerals shrink to fit inside a tile; in the focus view they get up to 9 px dots.
        "Metric" => {
            let delta = if props::s(el, "delta").is_empty() && props::s(el, "trend").is_empty() { 0.0 } else { label_h };
            Est::fixed(label_h + if compact { 31.0 } else { 92.0 } + delta)
        }
        "Display" => Est::fixed(label_h + if compact { 64.0 } else { 160.0 }),
        "Gauge" => Est::fixed(gauge_size(width, if compact { 120.0 } else { 220.0 }) + label_h),
        "Badge" => Est::fixed(20.0),
        "Progress" => Est::fixed(8.0 + if props::s(el, "label").is_empty() { 0.0 } else { label_h }),
        "Divider" => Est::fixed(1.0),
        "Button" => Est::fixed(34.0),
        "List" => {
            let items = props::strings(el, "items");
            let n = items.len() as f32;
            if compact {
                let cut = items.iter().any(|t| lines(m, t, style::size::BODY, width - 32.0, false) > 1);
                Est { h: n * 20.0 + (n - 1.0).max(0.0) * 10.0, cut }
            } else {
                let h: f32 = items.iter().map(|t| 16.0 + lines(m, t, style::size::BODY, width - 62.0, false) as f32 * 20.0).sum();
                Est { h: h + (n - 1.0).max(0.0) * 4.0, cut: false }
            }
        }
        "KeyValue" => {
            let rows: Vec<(String, String)> =
                props::items(el, "items").iter().map(|x| (props::display(&x["key"]), props::display(&x["value"]))).collect();
            let n = rows.len() as f32;
            let key_w = |k: &str| m.advance(k, style::size::LABEL, 400, true);
            let cut = compact && rows.iter().any(|(k, v)| key_w(k) + m.advance(v, 14.0, 400, false) + 16.0 > width);
            let h: f32 = rows
                .iter()
                .map(|(k, v)| if compact { 20.0 } else { lines(m, v, 14.0, (width - key_w(k) - 16.0).max(60.0), false) as f32 * 24.0 })
                .sum();
            Est { h: h + (n - 1.0).max(0.0) * 8.0, cut }
        }
        "Table" => {
            let cols = props::strings(el, "columns").len().max(1) as f32;
            let rows: Vec<Vec<String>> = props::items(el, "rows")
                .iter()
                .map(|r| r.as_array().map(|c| c.iter().map(props::display).collect()).unwrap_or_default())
                .collect();
            let cw = (width - 8.0 * (cols - 1.0)) / cols;
            let cut = compact && rows.iter().flatten().any(|c| m.advance(c, 13.0, 400, false) > cw);
            let h: f32 = rows
                .iter()
                .map(|r| if compact { 18.0 } else { r.iter().map(|c| lines(m, c, 13.0, cw, false)).max().unwrap_or(1) as f32 * 18.0 })
                .sum();
            Est { h: 16.0 + rows.len() as f32 * 6.0 + h, cut }
        }
        "Timeline" | "Steps" => {
            let rows = props::items(el, "items");
            let text_w = width - 72.0;
            let cut = compact && rows.iter().any(|r| m.advance(&row_text(r), style::size::BODY, 400, false) > text_w);
            Est { h: rows.len() as f32 * 22.0 + (rows.len() as f32 - 1.0).max(0.0) * 8.0, cut }
        }
        "Chart" => Est::fixed(label_h + if compact { 64.0 } else { 200.0 } + if props::items(el, "labels").is_empty() { 0.0 } else { 16.0 }),
        "Image" => Est::fixed(props::num(el, "height").map_or(if compact { 96.0 } else { 260.0 }, |h| h as f32)),
        "Pattern" | "Shape" => Est::fixed(props::num(el, "height").map_or(if compact { 48.0 } else { 200.0 }, |h| h as f32)),
        "Glyph" => {
            let rows = props::items(el, "bitmap").len().clamp(1, 16) as f32;
            Est::fixed(rows * if compact { 4.0 } else { 9.0 } * 1.5)
        }
        _ => Est::fixed(16.0),
    }
}

fn stacked(ests: impl Iterator<Item = Est>, gap: f32) -> Est {
    let (mut h, mut cut, mut n) = (0.0, false, 0);
    for e in ests {
        h += e.h;
        cut |= e.cut;
        n += 1;
    }
    Est { h: h + gap * (n as f32 - 1.0).max(0.0), cut }
}

/// Code blocks show this many lines inside a tile.
pub(crate) const CODE_LINES: usize = 6;

pub(crate) fn heading_size(el: &Value) -> f32 {
    match props::num(el, "level").unwrap_or(2.0) as u64 {
        1 | 2 => style::size::TITLE,
        _ => style::size::LEAD,
    }
}

pub(crate) fn text_size(el: &Value) -> f32 {
    match props::s(el, "size") {
        "sm" => 13.0,
        "lg" => style::size::LEAD,
        _ => style::size::BODY,
    }
}

pub(crate) fn quote_size(compact: bool) -> f32 {
    if compact {
        style::size::LEAD
    } else {
        style::size::TITLE
    }
}

pub(crate) fn grid_columns(el: &Value) -> usize {
    props::num(el, "columns").map_or(2, |c| c as usize).clamp(1, 12)
}

pub(crate) fn grid_span(el: &Value, cols: usize) -> usize {
    props::num(el, "span").map_or(1, |s| s as usize).clamp(1, cols)
}

/// Diameter of a Gauge dial in a box of `width`, at most `max`.
pub(crate) fn gauge_size(width: f32, max: f32) -> f32 {
    width.min(max).max(56.0)
}

/// Timeline and Steps rows are strings or `{at, text}` objects.
pub(crate) fn row_text(row: &Value) -> String {
    match row {
        Value::Object(_) => props::display(&row["text"]),
        other => props::display(other),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn deterministic_and_clamped() {
        let m = FixedMeasure::default();
        let long = "word ".repeat(60);
        let el = json!({ "type": "Text", "props": { "text": long } });
        let a = estimate(&el, 300.0, true, &m);
        assert_eq!(a, estimate(&el, 300.0, true, &m));
        assert!(a.cut);
        assert_eq!(a.h, 3.0 * 14.0 * 1.45);
        let full = estimate(&el, 300.0, false, &m);
        assert!(!full.cut && full.h > a.h);
    }

    #[test]
    fn grid_rows_follow_spans() {
        let m = FixedMeasure::default();
        let cell = json!({ "type": "Badge", "props": { "text": "x" } });
        let wide = json!({ "type": "Badge", "props": { "text": "x", "span": 2 } });
        let grid = json!({ "type": "Grid", "props": { "columns": 2, "gap": 10 }, "children": [cell, cell, wide] });
        // Two rows of 20 px badges and one 10 px gap.
        assert_eq!(estimate(&grid, 400.0, true, &m).h, 50.0);
    }

    #[test]
    fn every_component_estimates() {
        let m = FixedMeasure::default();
        for t in crate::COMPONENTS {
            let e = estimate(&json!({ "type": t, "props": {} }), 300.0, true, &m);
            assert!(e.h >= 0.0, "{t}");
        }
    }
}
