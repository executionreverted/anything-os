//! render_ui specs ({type, props, children}) laid out with real text metrics: the component
//! catalog at os-genui's type scale times `k` (1 in a tile, larger on a slide). The flow mirrors
//! os-genui's layout closely enough to measure fit, fill and balance and to place the PDF text layer.
use crate::compose::{Composer, Source};
use crate::fit::Style;
use crate::page::{Ink, Mark, Page, Paint, Rect, Role};
use os_genui::check::{red_budget, wants_red};
use os_genui::Measure;
use os_ui::style::size;
use serde_json::Value;

/// Tile grid on a 1920-wide output (desktop.rs: grid width 1320, 6 columns, gap 14, row 168).
pub const TILE_COL: f32 = (1320.0 - 14.0 * 5.0) / 6.0;
pub const TILE_ROW: f32 = 168.0;
pub const TILE_GAP: f32 = 14.0;
pub const TILE_PAD: f32 = 16.0;
/// Height of the tile header (index keycap and title).
pub const TILE_HEADER: f32 = 28.0;

pub fn tile_px(cols: u32, rows: u32) -> (f32, f32) {
    (cols as f32 * TILE_COL + (cols - 1) as f32 * TILE_GAP, rows as f32 * TILE_ROW + (rows - 1) as f32 * TILE_GAP)
}

pub fn parse_size(s: &str) -> (u32, u32) {
    let mut it = s.split('x').filter_map(|n| n.trim().parse::<u32>().ok());
    match (it.next(), it.next()) {
        (Some(w), Some(h)) => (w.clamp(1, 6), h.clamp(1, 3)),
        _ => (2, 1),
    }
}

/// A whole tile: the module colour, the header title and the spec in the padded body.
pub fn tile_page(m: &dyn Measure, src: &Source, title: &str, spec: &Value, size: (u32, u32), inverse: bool) -> Page {
    let (w, h) = tile_px(size.0, size.1);
    let body = Rect::new(TILE_PAD, TILE_PAD + TILE_HEADER, w - 2.0 * TILE_PAD, h - 2.0 * TILE_PAD - TILE_HEADER);
    let mut page = Page::new(w, h, crate::page::tile_bg(inverse), body);
    page.inverse = inverse;
    let mut c = Composer::new(m, page, src);
    c.label(Rect::new(TILE_PAD, TILE_PAD, w - 2.0 * TILE_PAD, TILE_HEADER - 8.0), title, size::LABEL, Ink::Muted);
    let spec = budget(&mut c, spec);
    layout(&mut c, &spec, body, Flow::TILE);
    c.page
}

/// Scale and clamping of one flow.
#[derive(Clone, Copy)]
pub struct Flow {
    pub k: f32,
    /// Inside a tile: text clamps to a few lines and visuals take the room they get.
    pub compact: bool,
}

impl Flow {
    pub const TILE: Flow = Flow { k: 1.0, compact: true };

    fn lines(self, compact: usize, full: usize) -> usize {
        if self.compact { compact } else { full }
    }
}

/// Applies the red budget of one tile or slide: only the first R2 source stays red, the rest are
/// marked demoted (and reported).
pub fn budget(c: &mut Composer, spec: &Value) -> Value {
    let (spec, reds) = red_budget(spec.clone());
    if reds > 1 {
        c.fault(format!("ACCENTS {reds} (max 1)"));
    }
    spec
}

/// Lays a budgeted `spec` out from the top of `area`. Returns the height used. Content that does
/// not fit is recorded as a TRUNCATED fault.
pub fn layout(c: &mut Composer, spec: &Value, area: Rect, f: Flow) -> f32 {
    if spec.is_null() {
        return 0.0;
    }
    let mut y = area.y;
    place(c, spec, area.x, &mut y, area.w, area.bottom(), f);
    y - area.y
}

/// Does this element draw the key-datum red? (Asked for, and not demoted by the budget.)
pub fn red(el: &Value) -> bool {
    wants_red(el) && el["props"]["demoted"] != Value::Bool(true)
}

pub fn ty(el: &Value) -> &str {
    el["type"].as_str().unwrap_or("")
}

pub fn text_of(el: &Value, key: &str) -> String {
    match &el["props"][key] {
        Value::String(s) => s.replace("**", ""),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn num(el: &Value, key: &str) -> Option<f32> {
    let v = &el["props"][key];
    v.as_f64().or_else(|| v.as_str().and_then(|s| s.trim().parse().ok())).map(|n| n as f32)
}

fn strings(el: &Value, key: &str) -> Vec<String> {
    el["props"][key].as_array().map(|a| a.iter().map(cell).collect()).unwrap_or_default()
}

fn cell(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Object(o) => o.get("text").map(cell).unwrap_or_default(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn kids(el: &Value) -> &[Value] {
    el["children"].as_array().map(Vec::as_slice).unwrap_or(&[])
}

/// Text ink from `tone`.
fn tone(el: &Value) -> Ink {
    if red(el) {
        Ink::Red // red: KEY-DATUM
    } else if el["props"]["tone"].as_str() == Some("muted") {
        Ink::Muted
    } else {
        Ink::Fg
    }
}

/// Places `el` at (`x`, `*y`) with `width`, advancing `*y`. Returns false when the bottom is reached.
fn place(c: &mut Composer, el: &Value, x: f32, y: &mut f32, width: f32, bottom: f32, f: Flow) -> bool {
    let k = f.k;
    let t = ty(el);
    let room = bottom - *y;
    if room < 8.0 * k {
        c.fault(format!("TRUNCATED {t}: no room left"));
        return false;
    }
    let gap = num(el, "gap").unwrap_or(if t == "Card" { 8.0 } else { 10.0 }) * k;
    let label_h = 22.0 * k;
    let at = |dy: f32, h: f32| Rect::new(x, *y + dy, width, h);
    let used = match t {
        "Stack" | "Card" | "Grid" => return container(c, el, x, y, width, bottom, gap, f),
        "Heading" => {
            let s = if num(el, "level").unwrap_or(2.0) <= 2.0 { size::TITLE } else { size::LEAD };
            c.text(Role::Title, at(0.0, room), &text_of(el, "text"), Style::new(s * k, 600, false, f.lines(2, 3)), Ink::Fg).h
        }
        "Text" | "Markdown" => {
            let s = match el["props"]["size"].as_str() {
                Some("sm") => 13.0,
                Some("lg") => size::LEAD,
                _ => size::BODY,
            };
            c.text(Role::Body, at(0.0, room), &text_of(el, "text"), Style::new(s * k, 400, false, f.lines(3, 6)), tone(el)).h
        }
        "Quote" => {
            let s = if f.compact { size::LEAD } else { size::TITLE };
            let q = c.text(Role::Quote, at(0.0, room), &format!("“{}”", text_of(el, "text")), Style::new(s * k, 400, false, f.lines(4, 5)), Ink::Fg);
            let by = text_of(el, "by");
            if by.is_empty() {
                q.h
            } else {
                q.h + 8.0 * k + c.label(at(q.h + 8.0 * k, 16.0 * k), &by, size::LABEL * k, Ink::Muted).h
            }
        }
        "Code" => {
            let mut st = Style::new(12.0 * k, 400, true, f.lines(6, 16));
            st.min = st.size;
            c.text(Role::Body, at(0.0, room), &text_of(el, "text"), st, Ink::Fg).h
        }
        "Callout" => {
            let inner = Rect::new(x + 14.0 * k, *y + 12.0 * k, width - 26.0 * k, room - 12.0 * k);
            let mut h = 12.0 * k;
            let title = text_of(el, "title");
            if !title.is_empty() {
                h += c.label(inner, &title, size::LABEL * k, Ink::Muted).h + 6.0 * k;
            }
            h += c.text(Role::Body, Rect::new(inner.x, *y + h, inner.w, room - h), &text_of(el, "text"), Style::new(size::BODY * k, 400, false, f.lines(3, 6)), tone(el)).h;
            h += 12.0 * k;
            let ink = if red(el) { Ink::Red } else { Ink::Faint }; // red: KEY-DATUM (a warning callout)
            c.page.push(Role::Rule, Rect::new(x, *y, 2.0 * k, h), ink, Paint::Line);
            h
        }
        "Badge" | "Button" => {
            let key = if t == "Badge" { "text" } else { "label" };
            c.label(at(0.0, 20.0 * k), &text_of(el, key), 11.0 * k, tone(el)).h.max(20.0 * k)
        }
        "Divider" => {
            c.page.push(Role::Rule, Rect::new(x, *y, width, 1.0), Ink::Faint, Paint::Line);
            1.0
        }
        "Metric" | "Display" => {
            let mut h = 0.0;
            let label = text_of(el, "label");
            if !label.is_empty() {
                h += c.label(at(0.0, 16.0 * k), &label, size::LABEL * k, Ink::Muted).h + 8.0 * k;
            }
            let delta = [match el["props"]["trend"].as_str() { Some("up") => "↗", Some("down") => "↘", Some("flat") => "→", _ => "" }, &text_of(el, "delta")]
                .iter()
                .filter(|s| !s.is_empty())
                .copied()
                .collect::<Vec<_>>()
                .join(" ");
            let unit = text_of(el, "unit");
            let unit_w = if unit.is_empty() { 0.0 } else { c.m.advance(&unit, 12.0 * k, 400, true) + 8.0 * k };
            let tall = if t == "Display" { if f.compact { 96.0 } else { 160.0 } } else if f.compact { 44.0 } else { 92.0 };
            let target = (room - h - if delta.is_empty() { 0.0 } else { label_h }).min(tall * k).max(10.0);
            let ink = if red(el) { Ink::Red } else { Ink::Fg }; // red: KEY-DATUM
            let hero = c.display(at(h, target).with_w(width - unit_w), &text_of(el, "value"), el["props"]["est"] == Value::Bool(true), ink, target);
            if !unit.is_empty() {
                c.text(Role::Value, Rect::new(hero.right() + 8.0 * k, hero.bottom() - 16.0 * k, unit_w, 16.0 * k), &unit, Style::new(12.0 * k, 400, true, 1), Ink::Muted);
            }
            h += hero.h;
            if !delta.is_empty() {
                h += 8.0 * k + c.text(Role::Caption, at(h + 8.0 * k, 16.0 * k), &delta, Style::new(11.0 * k, 400, true, 1), Ink::Muted).h;
            }
            h
        }
        "Gauge" => {
            let mut h = 0.0;
            let label = text_of(el, "label");
            if !label.is_empty() {
                h += c.label(at(0.0, 16.0 * k), &label, size::LABEL * k, Ink::Muted).h + 8.0 * k;
            }
            let d = width.min(room - h).min(if f.compact { 160.0 } else { 220.0 } * k).max(24.0);
            let dial = c.gauge(x, *y + h, d, el, red(el));
            let value = format!("{}{}", text_of(el, "value"), text_of(el, "unit"));
            let vs = (d * 0.16).max(10.0);
            let vw = c.m.advance(&value, vs, 400, true);
            c.text(Role::Value, Rect::new(dial.x + (d - vw) / 2.0, dial.y + (d - vs * 1.2) / 2.0, vw + 1.0, vs * 1.2), &value, Style::new(vs, 400, true, 1).fixed(), Ink::Fg);
            h + dial.h
        }
        "Progress" => {
            let mut h = 0.0;
            let v = num(el, "value").unwrap_or(0.0).clamp(0.0, 100.0);
            let label = text_of(el, "label");
            if !label.is_empty() {
                let pct = format!("{v:.0}%");
                let pw = c.m.advance(&pct, 11.0 * k, 400, true);
                c.text(Role::Caption, Rect::new(x + width - pw, *y, pw + 1.0, 16.0 * k), &pct, Style::new(11.0 * k, 400, true, 1).fixed(), Ink::Muted);
                h += c.label(at(0.0, 16.0 * k).with_w(width - pw - 8.0 * k), &label, size::LABEL * k, Ink::Muted).h + 6.0 * k;
            }
            let on = if red(el) { Ink::Red } else { Ink::Fg }; // red: KEY-DATUM (tone, or past warn)
            let meter_h = 8.0 * k;
            c.marks(Role::Meter, at(h, meter_h), meter(el["props"]["style"].as_str().unwrap_or(""), v / 100.0, width, k, on));
            h + meter_h
        }
        "List" | "Steps" | "Timeline" => rows(c, el, x, *y, width, room, f),
        "KeyValue" | "Table" => table(c, el, x, *y, width, room, f),
        "Chart" => {
            let mut h = 0.0;
            let (label, unit) = (text_of(el, "label"), text_of(el, "unit"));
            if !label.is_empty() || !unit.is_empty() {
                let last = el["props"]["data"].as_array().and_then(|a| a.last()).map(|v| cell(v.get("y").or_else(|| v.get("value")).unwrap_or(v))).unwrap_or_default();
                let tail = format!("{last}{unit}");
                let tw = c.m.advance(&tail, 11.0 * k, 400, true);
                c.text(Role::Caption, Rect::new(x + width - tw, *y, tw + 1.0, 16.0 * k), &tail, Style::new(11.0 * k, 400, true, 1).fixed(), Ink::Muted);
                h += c.label(at(0.0, 16.0 * k).with_w(width - tw - 8.0 * k), &label, size::LABEL * k, Ink::Muted).h.max(16.0 * k) + 6.0 * k;
            }
            let labels = strings(el, "labels");
            let foot = if labels.is_empty() { 0.0 } else { 22.0 * k };
            let plot_h = num(el, "height").map(|v| v * k).unwrap_or(if f.compact { room } else { 200.0 * k }).min(room - h - foot).max(16.0 * k);
            c.chart(at(h, plot_h), el, red(el), k);
            h += plot_h;
            if let (Some(first), Some(last)) = (labels.first(), labels.last()) {
                c.label(at(h + 6.0 * k, 16.0 * k), first, size::LABEL * k, Ink::Faint);
                if labels.len() > 1 {
                    let lw = c.m.advance(&c.sentence(last), size::LABEL * k, 400, true);
                    c.label(Rect::new(x + width - lw, *y + h + 6.0 * k, lw + 1.0, 16.0 * k), last, size::LABEL * k, Ink::Faint);
                }
                h += foot;
            }
            h
        }
        "Image" => {
            let caption = text_of(el, "caption");
            let cap_h = if caption.is_empty() { 0.0 } else { label_h };
            let h = num(el, "height").map(|v| v * k).unwrap_or(if f.compact { room } else { width * 0.5625 }).min(room - cap_h).max(16.0 * k);
            c.picture(at(0.0, h), &text_of(el, "src"), el["props"]["dither"] != Value::Bool(false));
            if !caption.is_empty() {
                c.label(at(h + 8.0 * k, 16.0 * k), &caption, size::LABEL * k, Ink::Muted);
            }
            h + cap_h
        }
        "Pattern" | "Shape" => {
            let h = num(el, "height").map(|v| v * k).unwrap_or(if f.compact { room } else { 200.0 * k }).min(room);
            if t == "Pattern" {
                c.pattern(at(0.0, h), el).h
            } else {
                c.shape(at(0.0, h), el, red(el), k).h
            }
        }
        "Glyph" => {
            // `scale` is the dot diameter; without it the glyph fills the room it has.
            // Its bitmap's rows, or the weather glyph's (os-genui glyph::rows).
            let rows = os_genui::glyph::rows(el).len().clamp(1, 16) as f32;
            let h = num(el, "scale").map_or(room, |s| rows * s * 1.5 * k).min(room);
            c.glyph(at(0.0, h), el).h
        }
        // The rest of the catalog (small visuals, cards, controls): os-genui's estimated box, with the
        // element's words as one text line so fit, word count and the PDF text layer still see them.
        t if os_genui::COMPONENTS.contains(&t) => {
            let h = (os_genui::estimate(el, width / k, f.compact, c.m).h * k).min(room);
            let words: Vec<String> = ["label", "title", "name", "text", "value"].iter().map(|key| text_of(el, key)).filter(|s| !s.is_empty()).collect();
            if !words.is_empty() {
                c.text(Role::Body, at(0.0, h.max(16.0 * k)), &words.join(" "), Style::new(size::BODY * k, 400, false, 1), tone(el));
            }
            h
        }
        other => {
            c.fault(format!("UNKNOWN TYPE {other}"));
            c.text(Role::Body, at(0.0, 20.0 * k), &format!("? {other}"), Style::new(11.0 * k, 400, true, 1), Ink::Red).h // red: NEEDS-YOU (unknown component)
        }
    };
    *y += used;
    true
}

/// Stack (vertical or horizontal), Card (a titled column) and Grid (`columns`, children `span`).
#[allow(clippy::too_many_arguments)]
fn container(c: &mut Composer, el: &Value, x: f32, y: &mut f32, width: f32, bottom: f32, gap: f32, f: Flow) -> bool {
    let k = f.k;
    let children = kids(el);
    let t = ty(el);
    if t == "Card" {
        let title = text_of(el, "title");
        if !title.is_empty() {
            *y += c.label(Rect::new(x, *y, width, 16.0 * k), &title, size::LABEL * k, Ink::Muted).h + 8.0 * k;
        }
    }
    let row = t == "Grid" || el["props"]["direction"].as_str() == Some("horizontal");
    if !row {
        for (i, kid) in children.iter().enumerate() {
            if i > 0 {
                *y += gap;
            }
            if !place(c, kid, x, y, width, bottom, f) {
                return false;
            }
        }
        return true;
    }
    // Rows of cells: a Grid wraps at `columns` (spans count), a horizontal Stack is one row.
    let cols = if t == "Grid" { num(el, "columns").map_or(2, |n| n as usize).clamp(1, 12) } else { children.len().max(1) };
    let unit = (width - gap * (cols as f32 - 1.0)) / cols as f32;
    let (mut col, mut row_top, mut tallest) = (0usize, *y, *y);
    for kid in children {
        let span = if t == "Grid" { num(kid, "span").map_or(1, |s| s as usize).clamp(1, cols) } else { 1 };
        if col + span > cols {
            row_top = tallest + gap;
            col = 0;
        }
        let mut ky = row_top;
        let cx = x + col as f32 * (unit + gap);
        if !place(c, kid, cx, &mut ky, unit * span as f32 + gap * (span as f32 - 1.0), bottom, f) {
            return false;
        }
        tallest = tallest.max(ky);
        col += span;
    }
    *y = tallest;
    true
}

/// The Progress meter: a dot row (default), a hairline `bar` or ten `segments`.
fn meter(style: &str, v: f32, width: f32, k: f32, on: Ink) -> Vec<Mark> {
    match style {
        "bar" => vec![
            Mark::Block { x: 0.0, y: 2.0 * k, w: width, h: 4.0 * k, radius: 2.0 * k, ink: Ink::Off },
            Mark::Block { x: 0.0, y: 2.0 * k, w: width * v, h: 4.0 * k, radius: 2.0 * k, ink: on },
        ],
        "segments" => {
            let lit = (v * 10.0).round() as usize;
            let seg = (width - 27.0 * k) / 10.0;
            (0..10).map(|i| Mark::Block { x: i as f32 * (seg + 3.0 * k), y: 0.0, w: seg, h: 8.0 * k, radius: 4.0 * k, ink: if i < lit { on } else { Ink::Off } }).collect()
        }
        _ => {
            let lit = (v * 16.0).round() as usize;
            (0..16).map(|i| Mark::Dot { x: 3.0 * k + i as f32 * 10.0 * k, y: 4.0 * k, d: 6.0 * k, a: 1.0, ink: if i < lit { on } else { Ink::Off } }).collect()
        }
    }
}

/// List, Steps and Timeline: numbered (or time-stamped) rows. Returns the height used.
fn rows(c: &mut Composer, el: &Value, x: f32, y: f32, width: f32, room: f32, f: Flow) -> f32 {
    let k = f.k;
    let t = ty(el);
    let items: Vec<Value> = el["props"]["items"].as_array().cloned().unwrap_or_default();
    let mark = |key: &str| num(el, key).map(|n| n as usize);
    let (now, current) = (mark("now"), mark("current"));
    let lead_w = if t == "List" { 26.0 * k } else { 64.0 * k };
    let line = 20.0 * k;
    let mut h = 0.0;
    for (i, item) in items.iter().enumerate() {
        if h + line > room + 0.5 {
            c.fault(format!("TRUNCATED {t}: {i} of {} rows fit", items.len()));
            break;
        }
        let lead = match (t, item) {
            ("List", _) => format!("{:02}", i + 1),
            (_, Value::Object(o)) => o.get("at").map(cell).unwrap_or_else(|| format!("{:02}", i + 1)),
            _ => format!("{:02}", i + 1),
        };
        let hot = t == "Timeline" && now == Some(i) && red(el);
        // List indices are decorative; Steps and Timeline stamps carry information.
        let lead_ink = if hot { Ink::Red } else if t == "List" { Ink::Faint } else { Ink::Muted }; // red: KEY-DATUM (Timeline "now")
        c.text(Role::Label, Rect::new(x, y + h + 2.0 * k, lead_w, 16.0 * k), &lead, Style::new(11.0 * k, 400, true, 1).fixed(), lead_ink);
        let ink = match current {
            Some(cur) if t == "Steps" && i > cur => Ink::Muted,
            _ => Ink::Fg,
        };
        let text = Rect::new(x + lead_w, y + h, width - lead_w, (room - h).min(line * f.lines(1, 2) as f32));
        h += c.text(Role::Item, text, &cell(item), Style::new(size::BODY * k, 400, false, f.lines(1, 2)), ink).h.max(line) + 10.0 * k;
    }
    (h - 10.0 * k).max(0.0)
}

/// KeyValue (`items` [{key, value}]) and Table (`columns`, `rows`). Returns the height used.
fn table(c: &mut Composer, el: &Value, x: f32, y: f32, width: f32, room: f32, f: Flow) -> f32 {
    let k = f.k;
    let t = ty(el);
    let mut h = 0.0;
    let row_h = 20.0 * k;
    if t == "KeyValue" {
        let items = el["props"]["items"].as_array().cloned().unwrap_or_default();
        for (i, r) in items.iter().enumerate() {
            if h + row_h > room + 0.5 {
                c.fault(format!("TRUNCATED KeyValue: {i} of {} rows fit", items.len()));
                break;
            }
            let kr = c.label(Rect::new(x, y + h + 2.0 * k, width * 0.45, 16.0 * k), &cell(&r["key"]), size::LABEL * k, Ink::Muted);
            let vr = c.text(Role::Body, Rect::new(x + width * 0.5, y + h, width * 0.5, row_h), &cell(&r["value"]), Style::new(14.0 * k, 400, false, 1), Ink::Fg);
            h += kr.h.max(vr.h).max(row_h) + 8.0 * k;
        }
        return (h - 8.0 * k).max(0.0);
    }
    let columns = strings(el, "columns");
    let n = columns.len().max(1);
    let cw = (width - 8.0 * k * (n as f32 - 1.0)) / n as f32;
    for (j, name) in columns.iter().enumerate() {
        c.label(Rect::new(x + j as f32 * (cw + 8.0 * k), y, cw, 16.0 * k), name, size::LABEL * k, Ink::Muted);
    }
    h += 22.0 * k;
    let rows = el["props"]["rows"].as_array().cloned().unwrap_or_default();
    for (i, r) in rows.iter().enumerate() {
        if h + 18.0 * k > room + 0.5 {
            c.fault(format!("TRUNCATED Table: {i} of {} rows fit", rows.len()));
            break;
        }
        for (j, v) in r.as_array().map(Vec::as_slice).unwrap_or(&[]).iter().take(n).enumerate() {
            c.text(Role::Body, Rect::new(x + j as f32 * (cw + 8.0 * k), y + h, cw, 18.0 * k), &cell(v), Style::new(13.0 * k, 400, false, 1), Ink::Fg);
        }
        h += 24.0 * k;
    }
    (h - 6.0 * k).max(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::picture::Pictures;
    use os_genui::{FixedMeasure, Lang};
    use serde_json::json;
    use std::path::Path;

    fn run(spec: &Value, w: f32, h: f32) -> Page {
        let pictures = Pictures::new();
        let src = Source { artifact: "test", dir: Path::new("/nonexistent"), lang: Lang::En, pictures: &pictures };
        let m = FixedMeasure::default();
        let mut c = Composer::new(&m, Page::new(w, h, crate::page::tile_bg(false), Rect::new(0.0, 0.0, w, h)), &src);
        let spec = budget(&mut c, spec);
        layout(&mut c, &spec, Rect::new(0.0, 0.0, w, h), Flow::TILE);
        c.page
    }

    #[test]
    fn tile_sizes_match_the_shell_grid() {
        let (w, h) = tile_px(2, 1);
        assert!((w - 430.67).abs() < 0.1, "{w}");
        assert_eq!(h, 168.0);
    }

    #[test]
    fn a_long_list_in_a_small_tile_is_truncated() {
        let items: Vec<String> = (0..12).map(|i| format!("item {i}")).collect();
        let page = run(&json!({"type": "List", "props": {"items": items}}), 300.0, 120.0);
        assert!(page.faults.iter().any(|f| f.starts_with("TRUNCATED List")), "{:?}", page.faults);
    }

    #[test]
    fn a_metric_draws_a_matrix_value_with_its_label() {
        let page = run(&json!({"type": "Metric", "props": {"label": "CPU", "value": "42%"}}), 300.0, 120.0);
        assert!(page.items.iter().any(|i| i.role == Role::Display && matches!(i.paint, Paint::Dots { .. })));
        assert!(page.items.iter().any(|i| i.plain().as_deref() == Some("CPU")));
    }

    #[test]
    fn only_the_first_red_source_stays_red() {
        let spec = json!({"type": "Stack", "children": [
            {"type": "Metric", "props": {"value": "3", "tone": "bad"}},
            {"type": "Chart", "props": {"data": [1, 2, 3], "highlight": 1}},
            {"type": "Text", "props": {"text": "late", "tone": "accent"}}
        ]});
        let page = run(&spec, 400.0, 400.0);
        assert_eq!(page.red_items(), 1, "{:?}", page.items.iter().map(|i| (i.role, i.ink)).collect::<Vec<_>>());
        assert!(page.faults.iter().any(|f| f == "ACCENTS 3 (max 1)"));
    }

    #[test]
    fn every_catalog_component_lays_out() {
        for t in os_genui::COMPONENTS {
            let page = run(&json!({"type": t, "props": {"text": "x", "value": "7", "items": ["a", "b"], "data": [1, 2, 3], "bitmap": ["1111", "1001", "1001", "1111"]}}), 400.0, 300.0);
            assert!(!page.faults.iter().any(|f| f.starts_with("UNKNOWN")), "{t}: {:?}", page.faults);
        }
    }

    #[test]
    fn grid_spans_wrap_rows() {
        let cell = json!({"type": "Badge", "props": {"text": "x"}});
        let wide = json!({"type": "Badge", "props": {"text": "y", "span": 2}});
        let page = run(&json!({"type": "Grid", "props": {"columns": 2, "gap": 10}, "children": [cell, cell, wide]}), 400.0, 300.0);
        let ys: Vec<f32> = page.items.iter().map(|i| i.rect.y).collect();
        assert_eq!(ys[0], ys[1]);
        assert!(ys[2] > ys[0]);
    }
}
