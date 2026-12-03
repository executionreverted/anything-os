//! Slide layout on the 1920x1080 logical canvas (§8.5): margins 120, 12 columns, gutter 24,
//! baseline 8, the mono kicker, capsule segments at the bottom centre and at most one dot-matrix
//! hero per slide.
//!
//! deck.json (written by os-mcp's create_deck): {id, title, lang, arc, signature, light, phase,
//! slides:[{id, move, layout, title, spec, transition, build, notes}]}. `spec` is a render_ui
//! element tree; each layout lifts its hero element out of the spec (the number, the chart, the
//! image, the quote, the list) and flows the rest. The stage light is one per deck and does not
//! reach the plate, so the PDF ignores it.
use crate::compose::{Composer, Source};
use crate::fit::Style;
use crate::flow::{self, text_of, ty, Flow};
use crate::page::{Ink, Page, Paint, Rect, Role};
use os_genui::{Lang, Measure};
use serde_json::Value;

pub const W: f32 = 1920.0;
pub const H: f32 = 1080.0;
pub const MARGIN: f32 = 120.0;
pub const COLS: usize = 12;
pub const GUTTER: f32 = 24.0;
/// Slide type scale relative to a tile: body 14 px becomes 35 px.
pub const K: f32 = 2.5;
const SLIDE: Flow = Flow { k: K, compact: false };

const TOP: f32 = 200.0;
const BOTTOM: f32 = H - 150.0;

pub fn col_w() -> f32 {
    (W - 2.0 * MARGIN - GUTTER * (COLS - 1) as f32) / COLS as f32
}

/// Columns `start..start+span` across a band of height `h` at `y`.
pub fn cols(start: usize, span: usize, y: f32, h: f32) -> Rect {
    let cw = col_w();
    Rect::new(MARGIN + start as f32 * (cw + GUTTER), y, span as f32 * cw + (span - 1) as f32 * GUTTER, h.max(0.0))
}

/// Snaps to the 8 px baseline.
fn base(y: f32) -> f32 {
    (y / 8.0).ceil() * 8.0
}

pub fn slides(deck: &Value) -> &[Value] {
    deck["slides"].as_array().map(Vec::as_slice).unwrap_or(&[])
}

pub fn lang(deck: &Value) -> Lang {
    if deck["lang"].as_str() == Some("tr") {
        Lang::Tr
    } else {
        Lang::En
    }
}

/// A slide's name in reports: its id and layout.
pub fn name(slide: &Value) -> String {
    let layout = slide["layout"].as_str().unwrap_or("outline");
    match slide["id"].as_str() {
        Some(id) => format!("{id} {layout}"),
        None => layout.to_string(),
    }
}

/// Lays out every slide.
pub fn pages(deck: &Value, m: &dyn Measure, src: &Source) -> Vec<Page> {
    (0..slides(deck).len()).map(|n| page(deck, n, m, src)).collect()
}

/// Lays out slide `n` (0-based).
pub fn page(deck: &Value, n: usize, m: &dyn Measure, src: &Source) -> Page {
    let all = slides(deck);
    let slide = &all[n];
    let content = Rect::new(MARGIN, MARGIN, W - 2.0 * MARGIN, H - 2.0 * MARGIN);
    let mut page = Page::new(W, H, crate::page::plate(), content);
    // A slide is composed on the plate, so its content is held to BALANCE.
    page.balanced = true;
    let mut c = Composer::new(m, page, src);

    // System identity: the kicker "03 / 12 · DECK TITLE" and the capsule segments.
    let section = c.upper(deck["title"].as_str().unwrap_or(""));
    let number = format!("{:02} / {:02}", n + 1, all.len());
    let kicker = if section.is_empty() { number } else { format!("{number} · {section}") };
    c.text(Role::Kicker, Rect::new(MARGIN, 72.0, W - 2.0 * MARGIN, 32.0), &kicker, Style::new(22.0, 400, true, 1), Ink::Muted);
    let count = all.len().min(24);
    let seg_w = 28.0 + 8.0;
    let seg_rect = Rect::new((W - seg_w * count as f32 + 8.0) / 2.0, H - 72.0, seg_w * count as f32 - 8.0, 8.0);
    c.page.push(Role::Segments, seg_rect, Ink::Fg, Paint::Segments { count, lit: n.min(count.saturating_sub(1)) });

    let spec = flow::budget(&mut c, &slide["spec"]);
    let title = slide["title"].as_str().unwrap_or("");
    let s = Slide { title, spec: &spec };
    match slide["layout"].as_str().unwrap_or("free") {
        "title" => title_slide(&mut c, &s),
        "statement" => statement(&mut c, &s),
        "number" => number_slide(&mut c, &s),
        "split" => split(&mut c, &s),
        "chart" => chart(&mut c, &s),
        "image-full" => image_full(&mut c, &s),
        "quote" => quote(&mut c, &s),
        "list" => list(&mut c, &s),
        // grid and free: the heading and the spec's own layout.
        _ => free(&mut c, &s),
    }
    c.page
}

struct Slide<'a> {
    title: &'a str,
    spec: &'a Value,
}

impl Slide<'_> {
    /// The first element (depth first) of one of `types`, and the spec without it.
    fn lift(&self, types: &[&str]) -> Option<(Value, Value)> {
        let path = find(self.spec, types, &mut Vec::new())?;
        let mut rest = self.spec.clone();
        let hero = take(&mut rest, &path);
        Some((hero, rest))
    }
}

fn find(el: &Value, types: &[&str], path: &mut Vec<usize>) -> Option<Vec<usize>> {
    if types.contains(&ty(el)) {
        return Some(path.clone());
    }
    for (i, kid) in el["children"].as_array().into_iter().flatten().enumerate() {
        path.push(i);
        if let Some(found) = find(kid, types, path) {
            return Some(found);
        }
        path.pop();
    }
    None
}

/// Removes the element at `path` and returns it (the root is replaced by null).
fn take(root: &mut Value, path: &[usize]) -> Value {
    match path.split_last() {
        None => std::mem::take(root),
        Some((last, parents)) => {
            let mut el = root;
            for &i in parents {
                el = &mut el["children"][i];
            }
            el["children"].as_array_mut().map(|kids| kids.remove(*last)).unwrap_or_default()
        }
    }
}

/// The slide title as a heading over the body. Returns where the body starts.
fn heading(c: &mut Composer, title: &str, lines: usize) -> f32 {
    let used = c.text(Role::Title, cols(0, 11, TOP, 108.0 * lines as f32), title, Style::new(88.0, 600, false, lines), Ink::Fg);
    base(used.bottom() + if used.h > 0.0 { 48.0 } else { 0.0 })
}

/// Flows the rest of the spec into `area`.
fn rest(c: &mut Composer, spec: &Value, area: Rect) -> f32 {
    flow::layout(c, spec, area, SLIDE)
}

fn title_slide(c: &mut Composer, s: &Slide) {
    let title = c.text(Role::Title, cols(0, 10, 360.0, 320.0), s.title, Style::new(88.0, 600, false, 3), Ink::Fg);
    let y = base(title.bottom() + 32.0);
    rest(c, s.spec, cols(0, 8, y, BOTTOM - y));
}

fn statement(c: &mut Composer, s: &Slide) {
    let used = c.text(Role::Statement, cols(0, 11, TOP + 40.0, 600.0), s.title, Style::new(120.0, 600, false, 4), Ink::Fg);
    let y = base(used.bottom() + 40.0);
    rest(c, s.spec, cols(0, 8, y, BOTTOM - y));
}

/// The giant number: a Metric or Display value as a ~420 px dot-matrix hero.
fn number_slide(c: &mut Composer, s: &Slide) {
    let Some((hero, others)) = s.lift(&["Display", "Metric"]) else {
        c.fault("LAYOUT number has no Metric or Display to make the hero".into());
        return free(c, s);
    };
    let label = match text_of(&hero, "label") {
        l if l.is_empty() => s.title.to_string(),
        l => l,
    };
    let top = c.text(Role::Body, cols(0, 10, TOP, 56.0), &label, Style::new(36.0, 400, false, 1), Ink::Muted);
    let y = base(top.bottom() + 40.0);
    let ink = if flow::red(&hero) { Ink::Red } else { Ink::Fg }; // red: KEY-DATUM
    let unit = text_of(&hero, "unit");
    let unit_w = if unit.is_empty() { 0.0 } else { c.m.advance(&unit, 44.0, 600, false) + 32.0 };
    let est = hero["props"]["est"] == Value::Bool(true);
    let band = cols(0, 12, y, 420.0);
    let value = c.display(band.with_w(band.w - unit_w), &text_of(&hero, "value"), est, ink, 420.0);
    let unit = c.text(Role::Value, Rect::new(value.right() + 32.0, value.bottom() - 60.0, unit_w, 60.0), &unit, Style::new(44.0, 600, false, 1), Ink::Fg);
    let y = base(value.bottom().max(unit.bottom()) + 40.0);
    rest(c, &others, cols(0, 8, y, BOTTOM - y));
}

const VISUALS: &[&str] = &["Image", "Pattern", "Glyph", "Shape", "Chart", "Gauge", "Display", "Metric"];

/// Text on the left five columns, the spec's visual on the right six.
fn split(c: &mut Composer, s: &Slide) {
    let title = c.text(Role::Title, cols(0, 5, TOP, 430.0), s.title, Style::new(88.0, 600, false, 4), Ink::Fg);
    let y = base(title.bottom() + 40.0);
    match s.lift(VISUALS) {
        Some((hero, others)) => {
            rest(c, &others, cols(0, 5, y, BOTTOM - y));
            visual(c, &hero, cols(6, 6, TOP, BOTTOM - TOP));
        }
        None => {
            c.fault("LAYOUT split has no visual (Image, Pattern, Glyph, Shape, Chart or number)".into());
            rest(c, s.spec, cols(0, 5, y, BOTTOM - y));
        }
    }
}

/// A visual element filling `area`.
fn visual(c: &mut Composer, el: &Value, area: Rect) {
    match ty(el) {
        "Image" => {
            c.picture(area, &text_of(el, "src"), el["props"]["dither"] != Value::Bool(false));
        }
        "Pattern" => {
            c.pattern(area, el);
        }
        "Glyph" => {
            c.glyph(area, el);
        }
        "Shape" => {
            c.shape(area, el, flow::red(el), K);
        }
        "Chart" => {
            c.chart(area, el, flow::red(el), K);
        }
        "Gauge" => {
            let d = area.w.min(area.h);
            c.gauge(area.x, area.y, d, el, flow::red(el));
        }
        _ => {
            let ink = if flow::red(el) { Ink::Red } else { Ink::Fg }; // red: KEY-DATUM
            c.display(area, &text_of(el, "value"), el["props"]["est"] == Value::Bool(true), ink, area.h.min(420.0));
        }
    }
}

/// The chart as the hero across all twelve columns, its first and last labels under it.
fn chart(c: &mut Composer, s: &Slide) {
    let y0 = heading(c, s.title, 1);
    let Some((hero, others)) = s.lift(&["Chart"]) else {
        c.fault("LAYOUT chart has no Chart".into());
        rest(c, s.spec, cols(0, 12, y0, BOTTOM - y0));
        return;
    };
    let labels: Vec<String> = hero["props"]["labels"].as_array().map(|a| a.iter().map(|v| v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string())).collect()).unwrap_or_default();
    let caption = if others.is_null() { 0.0 } else { 64.0 };
    let foot = if labels.is_empty() { 0.0 } else { 48.0 };
    let area = cols(0, 12, y0, BOTTOM - y0 - foot - caption);
    c.chart(area, &hero, flow::red(&hero), K);
    // Each label sits under its point: slot centres for bars, evenly spread points for lines.
    let n = hero["props"]["data"].as_array().map_or(0, Vec::len).max(1);
    let bars = matches!(hero["props"]["kind"].as_str(), Some("bar" | "bars"));
    let inner = area.w - 6.0 * K;
    for (i, label) in labels.iter().take(n).enumerate() {
        let at = if bars { (i as f32 + 0.5) * inner / n as f32 } else if n > 1 { i as f32 * inner / (n - 1) as f32 } else { inner / 2.0 };
        let shown = c.upper(label);
        let w = c.m.advance(&shown, 18.0, 400, true).min(inner / n as f32);
        let x = (area.x + 3.0 * K + at - w / 2.0).clamp(area.x, area.right() - w);
        c.label(Rect::new(x, area.bottom() + 16.0, w + 1.0, 32.0), label, 18.0, Ink::Muted);
    }
    let y = base(area.bottom() + foot + 16.0);
    rest(c, &others, cols(0, 12, y, BOTTOM - y));
}

/// A full-bleed dithered image behind everything; the kicker, title and caption sit on solid
/// plates so they read over any picture.
fn image_full(c: &mut Composer, s: &Slide) {
    let Some((hero, _)) = s.lift(&["Image"]) else {
        c.fault("LAYOUT image-full has no Image".into());
        return free(c, s);
    };
    c.picture(Rect::new(0.0, 0.0, W, H), &text_of(&hero, "src"), hero["props"]["dither"] != Value::Bool(false));
    let picture = c.page.items.pop().expect("picture was pushed");
    c.page.items.insert(0, picture);
    // The kicker and the segments are already laid out (indices 1 and 2 now): plates under both.
    let (kicker, segments) = (c.page.items[1].rect, c.page.items[2].rect);
    c.page.items.insert(2, panel(segments, 16.0));
    c.page.items.insert(1, panel(kicker, 16.0));
    let mut text = Vec::new();
    let title = c.text(Role::Title, cols(0, 8, H - 400.0, 216.0), s.title, Style::new(88.0, 600, false, 2), Ink::Fg);
    text.push(c.page.items.len() - 1);
    let caption = text_of(&hero, "caption");
    let mut bottom = title.bottom();
    if !caption.is_empty() {
        let used = c.label(cols(0, 8, base(title.bottom() + 16.0), 40.0), &caption, 18.0, Ink::Muted);
        text.push(c.page.items.len() - 1);
        bottom = used.bottom();
    }
    let width = text.iter().map(|&i| c.page.items[i].rect.w).fold(0.0, f32::max);
    let first = text[0];
    c.page.items.insert(first, panel(Rect::new(MARGIN, title.y, width, bottom - title.y), 32.0));
}

/// A plate around `r` with `pad` px on every side.
fn panel(r: Rect, pad: f32) -> crate::page::Item {
    let rect = Rect::new(r.x - pad, r.y - pad, r.w + 2.0 * pad, r.h + 2.0 * pad);
    crate::page::Item { role: Role::Panel, rect, ink: Ink::Fg, paint: Paint::Panel }
}

fn quote(c: &mut Composer, s: &Slide) {
    let (text, by) = match s.lift(&["Quote"]) {
        Some((q, _)) => (text_of(&q, "text"), text_of(&q, "by")),
        None => (s.title.to_string(), String::new()),
    };
    // The quote and its source sit in the middle of the body band.
    let (text, style) = (format!("“{text}”"), Style::new(88.0, 400, false, 5));
    let area = cols(1, 10, TOP, BOTTOM - TOP);
    let block = crate::fit::fit(c.m, &text, &style, area.w, 560.0).height() + if by.is_empty() { 0.0 } else { 80.0 };
    let q = c.text(Role::Quote, Rect::new(area.x, base(TOP + (area.h - block) / 2.0), area.w, 560.0), &text, style, Ink::Fg);
    if !by.is_empty() {
        c.label(cols(1, 10, base(q.bottom() + 40.0), 40.0), &format!("— {by}"), 22.0, Ink::Muted);
    }
}

/// Numbered rows at body size. Items that do not fit are reported.
fn list(c: &mut Composer, s: &Slide) {
    let mut y = heading(c, s.title, 1);
    let Some((hero, _)) = s.lift(&["List", "Steps", "Timeline"]) else {
        c.fault("LAYOUT list has no List, Steps or Timeline".into());
        rest(c, s.spec, cols(0, 12, y, BOTTOM - y));
        return;
    };
    let items = hero["props"]["items"].as_array().cloned().unwrap_or_default();
    for (i, item) in items.iter().enumerate() {
        if y + 52.0 > BOTTOM {
            c.fault(format!("TRUNCATED list: {i} of {} items fit", items.len()));
            break;
        }
        let text = match item {
            Value::String(t) => t.clone(),
            Value::Object(o) => o.get("text").and_then(Value::as_str).unwrap_or("").to_string(),
            other => other.to_string(),
        };
        c.text(Role::Label, Rect::new(MARGIN, y + 8.0, 80.0, 40.0), &format!("{:02}", i + 1), Style::new(22.0, 400, true, 1).fixed(), Ink::Muted);
        let used = c.text(Role::Item, cols(1, 10, y, (BOTTOM - y).min(96.0)), &text, Style::new(36.0, 400, false, 2), Ink::Fg);
        y = base(used.bottom() + 28.0);
    }
}

/// `free` and `grid`: the heading and the spec in the body.
fn free(c: &mut Composer, s: &Slide) {
    let y0 = heading(c, s.title, 2);
    rest(c, s.spec, cols(0, 12, y0, BOTTOM - y0));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::picture::Pictures;
    use os_genui::FixedMeasure;
    use serde_json::json;
    use std::path::Path;

    fn lay(deck: &Value) -> Vec<Page> {
        let pictures = Pictures::new();
        let src = Source { artifact: "test", dir: Path::new("/nonexistent"), lang: lang(deck), pictures: &pictures };
        pages(deck, &FixedMeasure::default(), &src)
    }

    #[test]
    fn layout_is_deterministic_under_fixed_measure() {
        let deck = crate::fixtures::q4();
        assert_eq!(lay(&deck), lay(&deck));
    }

    #[test]
    fn every_layout_stays_inside_the_canvas_and_margins() {
        let deck = crate::fixtures::q4();
        let layouts: std::collections::BTreeSet<&str> = slides(&deck).iter().filter_map(|s| s["layout"].as_str()).collect();
        assert_eq!(layouts.len(), 10, "the fixture covers every layout: {layouts:?}");
        for (n, page) in lay(&deck).iter().enumerate() {
            for item in &page.items {
                let r = item.rect;
                assert!(r.x >= 0.0 && r.y >= 0.0 && r.right() <= W + 0.5 && r.bottom() <= H + 0.5, "slide {n} {:?} {r:?}", item.role);
                if !matches!(item.role, Role::Image | Role::Panel) {
                    assert!(r.x >= MARGIN - 0.5 && r.right() <= W - MARGIN + 0.5, "slide {n} {:?} {r:?}", item.role);
                }
            }
        }
    }

    #[test]
    fn kicker_numbers_the_slide_and_names_the_deck() {
        let page = &lay(&crate::fixtures::q4())[1];
        let kicker = page.items.iter().find(|i| i.role == Role::Kicker).unwrap();
        assert_eq!(kicker.plain().unwrap(), "02 / 10 · Q4 PLANS");
    }

    #[test]
    fn number_slide_lifts_the_metric_into_a_red_matrix_hero() {
        let page = &lay(&crate::fixtures::q4())[1];
        let hero = page.items.iter().find(|i| i.role == Role::Display).unwrap();
        assert_eq!(hero.ink, Ink::Red);
        assert!(matches!(&hero.paint, Paint::Dots { text, .. } if text == "~4.2"));
        assert!(hero.rect.h > 300.0, "{:?}", hero.rect);
        assert!(page.faults.is_empty(), "{:?}", page.faults);
    }

    #[test]
    fn letters_fall_back_from_the_matrix() {
        // The matrix has capitals only; lowercase falls back to Inter.
        let deck = json!({"slides": [{"layout": "number", "title": "Mood", "spec": {"type": "Display", "props": {"value": "good"}}}]});
        assert!(lay(&deck)[0].faults.iter().any(|f| f.starts_with("DOTS FALLBACK")));
    }

    #[test]
    fn turkish_deck_titles_uppercase_with_dotted_i() {
        let deck = json!({"lang": "tr", "title": "bilgi", "slides": [{"layout": "statement", "title": "Kısa"}]});
        let page = &lay(&deck)[0];
        assert!(page.items[0].plain().unwrap().ends_with("BİLGİ"));
    }

    #[test]
    fn a_second_red_on_a_slide_is_demoted() {
        let spec = json!({"type": "Stack", "children": [
            {"type": "Metric", "props": {"value": "12", "tone": "accent"}},
            {"type": "Text", "props": {"text": "falling", "tone": "bad"}}
        ]});
        let deck = json!({"slides": [{"layout": "number", "title": "Churn", "spec": spec}]});
        let page = &lay(&deck)[0];
        assert_eq!(page.red_items(), 1);
        assert!(page.faults.iter().any(|f| f.starts_with("ACCENTS 2")));
    }
}
