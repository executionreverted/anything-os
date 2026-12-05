//! Layout estimation without a window: how tall an element tree is at a width, and whether the
//! compact (in-tile) rendering cuts anything off. Text widths come from a [`Measure`].
use crate::glyph::{MAX_SIDE, MIN_DOT as GLYPH_MIN_DOT, PITCH as GLYPH_PITCH};
use crate::motion::{marquee_speed, rotate_every};
use crate::props::{self, children, ty};
use crate::{apps, cards, interact, time, viz};
use os_ui::{dotmatrix, style};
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

    /// Does a compact estimate overflow a tile body `body_h` px tall, or cut something off?
    /// Visuals that fit their box count only with their smallest size, so they never clip alone.
    pub fn clipped(&self, body_h: f32) -> bool {
        self.cut || self.h > body_h + 2.0
    }
}

/// Lines `text` wraps to at `width`.
pub(crate) fn lines(m: &dyn Measure, text: &str, size: f32, width: f32, mono: bool) -> usize {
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
        // A marquee line inside a tile is one line, never cut.
        "Heading" | "Text" | "Markdown" if compact && marquee_speed(el).is_some() => {
            let size = if ty(el) == "Heading" { heading_size(el) } else { text_size(el) };
            Est::fixed(m.line_height(size))
        }
        "Heading" => {
            let size = heading_size(el);
            clamped(m, &props::text(el, "text"), size, width, m.line_height(size) * 0.9, clamp(2))
        }
        "Text" | "Markdown" if props::flag(el, "markdown") => Est::fixed(crate::note::height(&props::text(el, "text"), width, m)),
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
        // Display and Gauge fit the box they get inside a tile: they need only their smallest size.
        "Display" => {
            let label = if props::s(el, "label").is_empty() { 0.0 } else { label_h };
            Est::fixed(label + if compact { dotmatrix::height_for(&props::text(el, "value"), DISPLAY_MIN_DOT) } else { 160.0 })
        }
        "Gauge" if compact => Est::fixed(GAUGE_MIN),
        "Gauge" => Est::fixed(gauge_size(width, 220.0) + label_h),
        "Badge" => Est::fixed(20.0),
        "Progress" => Est::fixed(8.0 + if props::s(el, "label").is_empty() { 0.0 } else { label_h }),
        "Divider" => Est::fixed(1.0),
        "Button" => Est::fixed(34.0),
        // A rotating list shows one item in a box two lines tall (one with marquee) over a row of
        // position dots.
        "List" if compact && rotate_every(el).is_some() && props::strings(el, "items").len() > 1 => {
            let marquee = marquee_speed(el).is_some();
            let cut = !marquee && props::strings(el, "items").iter().any(|t| lines(m, t, style::size::BODY, width, false) > 2);
            let n = if marquee { 1.0 } else { 2.0 };
            Est { h: n * m.line_height(style::size::BODY) + ROTATOR_DOTS, cut }
        }
        "List" => {
            let items = props::strings(el, "items");
            let n = items.len() as f32;
            if compact {
                let marquee = marquee_speed(el).is_some();
                let cut = !marquee && items.iter().any(|t| lines(m, t, style::size::BODY, width - 32.0, false) > 1);
                Est { h: n * LIST_ROW + (n - 1.0).max(0.0) * LIST_GAP, cut }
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
            Est { h: h + (n - 1.0).max(0.0) * crate::lists::kv_gap(compact, rows.len()), cut }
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
        // Visuals without a `height` fill the tile's box (see `Ren::visual_h`): their smallest size.
        "Chart" => {
            let rows = chart_rows(el);
            match props::num(el, "height") {
                Some(h) if compact => Est::fixed((h as f32 - rows).max(CHART_MIN_PLOT) + rows),
                Some(h) => Est::fixed(h as f32 + rows),
                None if compact => Est::fixed(VISUAL_MIN.max(rows + CHART_MIN_PLOT)),
                None => Est::fixed(200.0 + rows),
            }
        }
        "Image" => {
            let caption = if props::s(el, "caption").is_empty() { 0.0 } else { label_h };
            match props::num(el, "height") {
                // Inside a tile the caption comes out of the picture's height.
                Some(h) => Est::fixed(h as f32 + if compact { 0.0 } else { caption }),
                None if compact => Est::fixed(VISUAL_MIN),
                None => Est::fixed(260.0 + caption),
            }
        }
        "Pattern" | "Shape" | "Cells" => Est::fixed(props::num(el, "height").map_or(if compact { VISUAL_MIN } else { 200.0 }, |h| h as f32)),
        "Glyph" => {
            let bitmap = crate::glyph::rows(el);
            let rows = bitmap.len().clamp(1, MAX_SIDE) as f32;
            let cols = bitmap.iter().map(|r| r.chars().count()).max().unwrap_or(1).clamp(1, MAX_SIDE) as f32;
            let dot = match props::num(el, "scale") {
                Some(s) => s as f32,
                None if compact => GLYPH_MIN_DOT,
                None => (width / (cols * GLYPH_PITCH)).min(24.0),
            };
            Est::fixed(rows * dot.clamp(GLYPH_MIN_DOT, 24.0) * GLYPH_PITCH)
        }
        "Delta" => estimate(&crate::numbers::delta_metric(el), width, compact, m),
        "Countdown" => estimate(&time::countdown_metric(el, time::now(), crate::Lang::En), width, compact, m),
        "Sparkline" => Est::fixed(props::num(el, "height").map_or(viz::SPARK_H, |h| h as f32)),
        "Ring" => {
            let label = if props::s(el, "label").is_empty() { 0.0 } else { label_h };
            let legend = if props::items(el, "segments").is_empty() { 0.0 } else { viz::ring_parts(el).len() as f32 * viz::LEGEND_ROW };
            let side = label + legend;
            Est::fixed(if compact { viz::RING_MIN.max(side) } else { gauge_size(width * 0.5, 200.0).max(side) })
        }
        "Heatmap" => {
            let rows = chart_rows(el);
            if compact {
                Est::fixed(VISUAL_MIN.max(rows + CHART_MIN_PLOT))
            } else {
                let pitch = (width / viz::heat_cols(el) as f32).min(viz::HEATMAP_PITCH);
                Est::fixed(rows + pitch * viz::heat_rows(el) as f32)
            }
        }
        "Rating" => Est::fixed(viz::RATING_MARK + 4.0),
        "Avatar" => Est::fixed(cards::AVATAR),
        "NowPlaying" => Est::fixed(if compact { cards::NOW_PLAYING } else { cards::NOW_PLAYING_FULL }),
        "LinkCard" => {
            let desc = if props::s(el, "text").is_empty() { 0.0 } else { 4.0 + cards::LINK_TEXT };
            let thumb = if props::s(el, "image").is_empty() { 0.0 } else { cards::LINK_THUMB };
            Est::fixed((cards::LINK_TITLE + 4.0 + cards::LINK_HOST + desc).max(thumb))
        }
        "Skeleton" => {
            let n = cards::skeleton_lines(el) as f32;
            Est::fixed(match props::s(el, "kind") {
                "metric" => 8.0 + cards::SKEL_GAP + if compact { 31.0 } else { 92.0 },
                "chart" => props::num(el, "height").map_or(if compact { VISUAL_MIN } else { 200.0 }, |h| (h as f32).max(VISUAL_MIN)),
                "list" => n * cards::SKEL_ROW + (n - 1.0) * cards::SKEL_GAP,
                _ => n * cards::SKEL_LINE + (n - 1.0) * cards::SKEL_GAP,
            })
        }
        "Agenda" => {
            let rows = time::agenda_rows(el, time::now());
            if rows.is_empty() && compact && !props::s(el, "empty").is_empty() {
                return Est::fixed(time::AGENDA_ROW);
            }
            let heads = rows.iter().filter(|r| r.day.is_some()).count() as f32;
            let n = rows.len() as f32;
            let cut = compact && rows.iter().any(|r| m.advance(&r.text, style::size::BODY, 400, false) > width - 68.0);
            Est { h: n * time::AGENDA_ROW + heads * (time::AGENDA_ROW - time::AGENDA_GAP) + (n + heads - 1.0).max(0.0) * time::AGENDA_GAP, cut }
        }
        "Calendar" => {
            let (year, month) = time::calendar_month(el, time::now());
            let weeks = time::calendar_weeks(year, month) as f32;
            let label = if props::s(el, "label").is_empty() { 0.0 } else { label_h };
            let cell = if compact { time::CAL_MIN_CELL } else { (width / 7.0).min(time::CAL_MAX_CELL).floor().max(time::CAL_MIN_CELL) };
            Est::fixed(label + time::CAL_HEAD + weeks * cell)
        }
        "Checklist" => {
            let items: Vec<String> = props::items(el, "items").iter().map(|it| interact::check_item(it).1).collect();
            let n = items.len() as f32;
            let text_w = width - 23.0;
            let gaps = (n - 1.0).max(0.0) * interact::CHECK_GAP;
            if compact {
                let cut = items.iter().any(|t| lines(m, t, style::size::BODY, text_w, false) > 1);
                Est { h: n * interact::CHECK_ROW + gaps, cut }
            } else {
                let h: f32 = items.iter().map(|t| (lines(m, t, style::size::BODY, text_w, false) as f32 * 20.0).max(interact::CHECK_ROW)).sum();
                Est::fixed(h + gaps)
            }
        }
        "Toggle" => Est::fixed(interact::TOGGLE_H),
        "Stepper" => Est::fixed(if props::s(el, "label").is_empty() { 0.0 } else { interact::FIELD_LABEL } + interact::STEPPER_H),
        "Slider" => {
            let head = !props::s(el, "label").is_empty() || !props::s(el, "unit").is_empty();
            Est::fixed(if head { interact::FIELD_LABEL } else { 0.0 } + interact::SLIDER_H)
        }
        // A note fills what its column leaves (stretch); its smallest box is a text area's.
        "Input" if props::flag(el, "page") || props::flag(el, "markdown") => Est::fixed(interact::INPUT_AREA_H),
        "Segmented" | "Input" => {
            let label = if props::s(el, "label").is_empty() { 0.0 } else { interact::FIELD_LABEL };
            let field = match ty(el) {
                "Input" if props::get(el, "multiline").and_then(Value::as_bool) == Some(true) => interact::INPUT_AREA_H,
                "Input" => interact::INPUT_H,
                _ => interact::SEGMENTED_H,
            };
            Est::fixed(label + field)
        }
        "Actions" => {
            let w: f32 = props::items(el, "items")
                .iter()
                .take(interact::ACTIONS_MAX)
                .map(|it| {
                    let icon = if it.get("icon").and_then(serde_json::Value::as_str).is_some_and(|i| !i.is_empty()) { interact::CHIP_ICON + 6.0 } else { 0.0 };
                    m.advance(&props::display(&it["label"]), interact::CHIP_TEXT, 400, true) + interact::CHIP_EXTRA + icon
                })
                .sum();
            Est { h: interact::CHIP_H, cut: compact && w - 6.0 > width }
        }
        "Icon" => Est::fixed(crate::icon::size(el)),
        "Form" if apps::inline_field(el).is_some() => Est::fixed(interact::INPUT_H),
        "Form" => {
            let body = stacked(kids.iter().map(|k| estimate(k, width, compact, m)), gap);
            Est { h: body.h + gap + interact::CHIP_H, cut: body.cut }
        }
        // The records come from the state: a tile shows the newest that fit.
        "Records" => Est::fixed(2.0 * apps::RECORD_ROW + apps::RECORD_GAP),
        // In a one-row tile the keys sit beside the time (apps.rs TIMER_STACKED).
        // A stopwatch with laps lists them under its keys: it wants a square tile's height.
        "Timer" if compact && props::flag(el, "laps") && props::s(el, "mode") == "stopwatch" => Est::fixed(TIMER_LAPS_MIN),
        "Timer" if compact => Est::fixed(label_h + 8.0 + 31.0),
        "Timer" => Est::fixed(label_h + 8.0 + 92.0 + 8.0 + interact::CHIP_H),
        "Keypad" => {
            let cols = apps::keypad_columns(el);
            let spans: Vec<usize> = props::items(el, "keys").iter().map(|k| k.get("span").and_then(Value::as_u64).map_or(1, |s| (s as usize).clamp(1, cols))).collect();
            let rows = apps::keypad_rows(&spans, cols) as f32;
            Est::fixed(rows * if compact { apps::KEY_MIN } else { 44.0 } + (rows - 1.0) * apps::KEY_GAP)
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

/// The smallest box a visual without a `height` (Chart, Image, Pattern, Shape) takes in a tile.
pub(crate) const VISUAL_MIN: f32 = 48.0;

/// A chart's header or axis-label row (a label line and its gap) inside a tile.
pub(crate) const CHART_ROW: f32 = 21.0;

/// The smallest chart plot inside a tile.
pub(crate) const CHART_MIN_PLOT: f32 = 32.0;

/// Height of a chart's header and axis-label rows inside a tile.
pub(crate) fn chart_rows(el: &Value) -> f32 {
    let header = !props::s(el, "label").is_empty() || !props::s(el, "unit").is_empty();
    let labels = !props::items(el, "labels").is_empty();
    CHART_ROW * f32::from(u8::from(header) + u8::from(labels))
}

/// The smallest dot of a Display value inside a tile.
pub(crate) const DISPLAY_MIN_DOT: f32 = 3.0;

/// The smallest Gauge dial (and the compact gauge's smallest height).
pub(crate) const GAUGE_MIN: f32 = 56.0;

/// The least a tile stopwatch with laps takes: its time, its keys and three laps.
pub(crate) const TIMER_LAPS_MIN: f32 = 180.0;

/// A tile gauge stacks its label over the dial only when the dial gets at least this much.
pub(crate) const GAUGE_STACKED_MIN: f32 = 120.0;

/// Space between a side-by-side gauge's dial and its reading.
pub(crate) const GAUGE_SIDE_GAP: f32 = 16.0;

/// Does a tile gauge in a body `body_h` px tall put its reading beside the dial?
pub(crate) fn gauge_beside(body_h: f32) -> bool {
    body_h - 22.0 < GAUGE_STACKED_MIN
}

/// How much of a column's spare height an element takes: 0 for content with a fixed height, more
/// for content that grows into its box (dot numerals, visuals, record lists). Heroes take twice the share.
fn stretch(el: &Value) -> f32 {
    match ty(el) {
        // A month under figures takes the larger share: its weeks need the height.
        "Display" | "Timer" | "Gauge" | "Calendar" => 2.0,
        "Metric" | "Delta" | "Records" | "Chart" | "Pattern" | "Cells" | "Image" | "Ring" | "Sparkline" | "Heatmap" => 1.0,
        "Input" if props::flag(el, "page") => 1.0,
        "Stack" | "Grid" | "Card" if children(el).iter().any(|c| stretch(c) > 0.0) => 1.0,
        _ => 0.0,
    }
}

/// The heights of a vertical Stack's children in a column `room` px tall (gaps already taken off).
/// A Keypad takes about 60% (more if its keys need it, at most 75%); content with a fixed height
/// gets what it needs; content that grows shares the rest (each at least its own need). With nothing
/// to grow, the shares are equal.
pub(crate) fn column_heights(kids: &[Value], width: f32, room: f32, compact: bool, m: &dyn Measure) -> Vec<f32> {
    let n = kids.len().max(1) as f32;
    let share = |k: f32| (room * 0.62).max(k).min(room * 0.75);
    // A Keypad's share, at most what its tallest keys draw.
    let keypad: Vec<Option<f32>> = kids.iter().map(|c| (ty(c) == "Keypad").then(|| share(apps::keypad_want(c)).min(apps::keypad_cap(c)))).collect();
    let taken: f32 = keypad.iter().flatten().sum();
    let weights: Vec<f32> = kids.iter().zip(&keypad).map(|(c, k)| if k.is_some() { 0.0 } else { stretch(c) }).collect();
    let total: f32 = weights.iter().sum();
    if total <= 0.0 {
        let others = keypad.iter().filter(|k| k.is_none()).count().max(1) as f32;
        return keypad.iter().map(|k| k.unwrap_or(if taken > 0.0 { (room - taken) / others } else { room / n })).collect();
    }
    let needs: Vec<f32> = kids.iter().map(|c| estimate(c, width, compact, m).h).collect();
    let fixed: f32 = (0..kids.len()).filter(|&i| weights[i] == 0.0 && keypad[i].is_none()).map(|i| needs[i]).sum();
    let spare = (room - taken - fixed).max(0.0);
    (0..kids.len())
        .map(|i| match keypad[i] {
            Some(k) => k,
            None if weights[i] == 0.0 => needs[i],
            None => (spare * weights[i] / total).max(needs[i]),
        })
        .collect()
}

/// A List row inside a tile, and the gap between rows (the 8 px grid: three rows fill a 2x1 body).
pub(crate) const LIST_ROW: f32 = 20.0;
pub(crate) const LIST_GAP: f32 = 8.0;

/// How many of `n` list rows a tile body `body_h` px tall shows whole (at least one).
pub(crate) fn list_fit(body_h: f32, n: usize) -> usize {
    let fit = ((body_h + LIST_GAP + 1.0) / (LIST_ROW + LIST_GAP)).floor().max(1.0) as usize;
    fit.min(n)
}

/// Code blocks show this many lines inside a tile.
pub(crate) const CODE_LINES: usize = 6;

/// A rotating List's row of position dots under its item: the gap and the dot.
pub(crate) const ROTATOR_DOTS: f32 = 10.0 + 4.0;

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
    width.min(max).max(GAUGE_MIN)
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
    fn a_list_shows_whole_rows() {
        // A 2x1 body (76 px) holds three rows; a 2x2 body (258 px) nine.
        assert_eq!(list_fit(76.0, 4), 3);
        assert_eq!(list_fit(76.0, 2), 2);
        assert_eq!(list_fit(70.0, 4), 2);
        assert_eq!(list_fit(258.0, 20), 9);
        assert_eq!(list_fit(5.0, 4), 1);
        assert_eq!(list_fit(76.0, 0), 0);
    }

    #[test]
    fn a_column_gives_its_spare_height_to_what_grows() {
        let m = FixedMeasure::default();
        let progress = json!({ "type": "Progress", "props": { "label": "goal", "value": 40 } });
        let hero = json!({ "type": "Display", "props": { "value": "5" } });
        let metric = json!({ "type": "Metric", "props": { "label": "runs", "value": "2" } });
        // Fixed content gets what it needs, the rest goes to the hero.
        let h = column_heights(&[hero.clone(), progress.clone()], 300.0, 200.0, true, &m);
        assert_eq!(h[1], estimate(&progress, 300.0, true, &m).h);
        assert_eq!(h[0], 200.0 - h[1]);
        // A hero takes twice a metric's share of the spare height.
        let h = column_heights(&[hero.clone(), metric.clone()], 300.0, 300.0, true, &m);
        assert!((h[0] - 2.0 * h[1]).abs() < 0.01, "{h:?}");
        // A grid of numbers grows like a number.
        let grid = json!({ "type": "Grid", "children": [metric.clone(), metric.clone()] });
        let h = column_heights(&[progress.clone(), grid], 300.0, 200.0, true, &m);
        assert_eq!(h[1], 200.0 - h[0]);
        // Nothing grows: equal shares, as before.
        assert_eq!(column_heights(&[progress.clone(), progress], 300.0, 100.0, true, &m), vec![50.0, 50.0]);
        // Never less than an element needs, even in a short column.
        let h = column_heights(&[metric.clone()], 300.0, 10.0, true, &m);
        assert_eq!(h[0], estimate(&metric, 300.0, true, &m).h);
    }

    #[test]
    fn motion_options_change_the_shape() {
        let m = FixedMeasure::default();
        let long = "a headline much longer than the tile is wide ".repeat(3);
        let line = json!({ "type": "Text", "props": { "text": long, "marquee": true } });
        assert_eq!(estimate(&line, 300.0, true, &m), Est::fixed(14.0 * 1.45));
        assert!(estimate(&line, 300.0, false, &m).h > 14.0 * 1.45, "the focus view wraps it");
        let feed = json!({ "type": "List", "props": { "items": ["one", "two", "three", "four"], "rotate": 6 } });
        assert_eq!(estimate(&feed, 300.0, true, &m), Est::fixed(2.0 * 14.0 * 1.45 + ROTATOR_DOTS));
        let scrolling = json!({ "type": "List", "props": { "items": [long.clone(), "two"], "marquee": true } });
        assert!(!estimate(&scrolling, 300.0, true, &m).cut);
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

    /// Tile body boxes (w, h) as the shell computes them: 1x1, 2x1 and 2x2 tiles.
    const BODIES: [(f32, f32); 3] = [(250.0, 76.0), (554.0, 76.0), (554.0, 258.0)];

    #[test]
    fn fitted_visuals_never_clip() {
        let m = FixedMeasure::default();
        let visuals = [
            json!({ "type": "Chart", "props": { "kind": "line", "label": "temp", "unit": "°", "data": [1, 3, 2, 5], "labels": ["06", "15"] } }),
            json!({ "type": "Chart", "props": { "kind": "bar", "data": [1, 3, 2, 5] } }),
            json!({ "type": "Gauge", "props": { "label": "disk", "value": 91, "warn": 85, "unit": "%" } }),
            json!({ "type": "Display", "props": { "label": "days to launch", "value": "12" } }),
            json!({ "type": "Image", "props": { "src": "assets/a.png", "caption": "ramp" } }),
            json!({ "type": "Pattern", "props": { "kind": "rings" } }),
            json!({ "type": "Shape", "props": {} }),
            json!({ "type": "Cells", "props": { "cols": 20, "rows": 12, "points": [[1, 2]] } }),
            json!({ "type": "Glyph", "props": { "bitmap": ["0110", "1001", "1001", "0110", "0110", "1001", "1001", "0110"] } }),
            json!({ "type": "Ring", "props": { "label": "disk", "value": 72, "unit": "%" } }),
            json!({ "type": "Heatmap", "props": { "label": "commits", "data": vec![1; 120], "labels": ["Aug", "Dec"] } }),
            json!({ "type": "Calendar", "props": { "month": "2026-11", "marked": [3, 9] } }),
            json!({ "type": "Sparkline", "props": { "data": [1, 3, 2, 5], "label": "cpu", "value": 5 } }),
            json!({ "type": "NowPlaying", "props": { "title": "a", "artist": "b", "art": "" } }),
        ];
        for el in &visuals {
            for (bw, bh) in BODIES {
                let e = estimate(el, bw, true, &m);
                assert!(!e.clipped(bh), "{} in {bw}x{bh}: {e:?}", ty(el));
            }
        }
        // Side by side, a chart and a gauge still fit a 2x1 tile.
        let pair = json!({ "type": "Stack", "props": { "direction": "horizontal" }, "children": [visuals[0], visuals[2]] });
        assert!(!estimate(&pair, 554.0, true, &m).clipped(76.0));
    }

    #[test]
    fn overflowing_content_clips() {
        let m = FixedMeasure::default();
        let (bw, bh) = BODIES[1];
        let items: Vec<String> = (1..=6).map(|i| format!("item {i}")).collect();
        let list = json!({ "type": "List", "props": { "items": items } });
        assert!(estimate(&list, bw, true, &m).clipped(bh), "six list items overflow a 2x1 tile");
        let text = json!({ "type": "Text", "props": { "text": "word ".repeat(200) } });
        assert!(estimate(&text, bw, true, &m).clipped(bh), "clamped text is cut");
        let rows: Vec<Vec<String>> = (1..=6).map(|i| vec![format!("r{i}"), "x".into()]).collect();
        let table = json!({ "type": "Table", "props": { "columns": ["a", "b"], "rows": rows } });
        assert!(estimate(&table, bw, true, &m).clipped(bh), "six table rows overflow a 2x1 tile");
        let todo: Vec<String> = (1..=5).map(|i| format!("task {i}")).collect();
        assert!(estimate(&json!({ "type": "Checklist", "props": { "items": todo } }), bw, true, &m).clipped(bh), "five checklist rows overflow a 2x1 tile");
        let chips = json!({ "type": "Actions", "props": { "items": [
            { "label": "Summarize everything", "prompt": "a" }, { "label": "Reply to all of them", "prompt": "b" },
            { "label": "Snooze until tomorrow", "prompt": "c" }, { "label": "Archive the thread", "prompt": "d" }] } });
        assert!(estimate(&chips, 250.0, true, &m).cut, "four long chips do not fit a 1x1 tile");
        // A fitted visual above a list still counts the list's rows.
        let chart = json!({ "type": "Chart", "props": { "data": [1, 2, 3] } });
        let both = json!({ "type": "Stack", "children": [chart, list] });
        assert!(estimate(&both, bw, true, &m).clipped(bh));
    }
}
