//! Shared building blocks for slide and tile layout: fitted text, dot-matrix heroes, pictures and
//! the vector components (chart, gauge, meter, pattern, glyph, shape). The geometry comes from
//! os-genui, so a proof draws the same marks as the shell; each element is pushed onto the page
//! with the rect it really occupies.
use crate::fit::{fit, Style};
use crate::page::{Ink, Mark, Page, Paint, Rect, Role};
use crate::picture::Pictures;
use os_genui::{chart, glyph, pattern, sentence, shape, Lang, Measure};
use os_ui::dotmatrix;
use serde_json::Value;
use std::path::Path;

/// Where the content comes from: the artifact (for relative image paths) and its language.
pub struct Source<'a> {
    pub artifact: &'a str,
    pub dir: &'a Path,
    pub lang: Lang,
    pub pictures: &'a Pictures,
}

pub struct Composer<'a> {
    pub m: &'a dyn Measure,
    pub page: Page,
    pub src: &'a Source<'a>,
}

/// Glyph dot pitch relative to the dot diameter (os-genui's glyph pitch).
const GLYPH_PITCH: f32 = 1.5;
/// Dots on a gauge arc (os-genui's gauge).
const GAUGE_DOTS: usize = 27;

impl<'a> Composer<'a> {
    pub fn new(m: &'a dyn Measure, page: Page, src: &'a Source<'a>) -> Self {
        Self { m, page, src }
    }

    pub fn sentence(&self, s: &str) -> String {
        sentence(s, self.src.lang)
    }

    pub fn fault(&mut self, line: String) {
        self.page.faults.push(line);
    }

    /// Fits text into `area` and pushes it. Returns the rect it really used (zero height if empty).
    pub fn text(&mut self, role: Role, area: Rect, text: &str, st: Style, ink: Ink) -> Rect {
        if text.trim().is_empty() || area.w <= 0.0 {
            return Rect::new(area.x, area.y, 0.0, 0.0);
        }
        let fitted = fit(self.m, text, &st, area.w, area.h);
        let width = fitted.lines.iter().map(|l| self.m.advance(l, fitted.size, fitted.weight, fitted.mono)).fold(0.0, f32::max);
        let used = Rect::new(area.x, area.y, width.min(area.w), fitted.height());
        self.page.push(role, used, ink, Paint::Text(fitted));
        used
    }

    /// A mono sentence-case label.
    pub fn label(&mut self, area: Rect, text: &str, size: f32, ink: Ink) -> Rect {
        let text = self.sentence(text);
        self.text(Role::Label, area, &text, Style::new(size, 400, true, 1), ink)
    }

    /// The dot-matrix hero, as tall as `target_h` allows within `area`'s width. Text the matrix
    /// cannot draw falls back to Inter 600 and records DOTS FALLBACK. `est` adds the `~` prefix.
    pub fn display(&mut self, area: Rect, value: &str, est: bool, ink: Ink, target_h: f32) -> Rect {
        if value.trim().is_empty() {
            return Rect::new(area.x, area.y, 0.0, 0.0);
        }
        let shown = if est { format!("~{value}") } else { value.to_string() };
        if dotmatrix::supports(&shown) {
            // Height is linear in the dot size once the gaps pass their 1 px floor.
            let chars = shown.chars().count();
            let mut dot = target_h * 10.0 / dotmatrix::height_for(&shown, 10.0);
            while dot > 1.5 && (dotmatrix::width_for(chars, dot) > area.w || dotmatrix::height_for(&shown, dot) > target_h) {
                dot -= 0.25;
            }
            let rect = Rect::new(area.x, area.y, dotmatrix::width_for(chars, dot), dotmatrix::height_for(&shown, dot));
            self.page.push(Role::Display, rect, ink, Paint::Dots { text: shown, dot });
            rect
        } else {
            // A live {{binding}} is filled by the shell from the tile's source; a proof has no data to judge it by.
            if !value.contains("{{") {
                self.fault(format!("DOTS FALLBACK '{shown}'"));
            }
            let area = Rect::new(area.x, area.y, area.w, target_h);
            self.text(Role::Display, area, &shown, Style::new(target_h * 0.8, 600, false, 1), ink)
        }
    }

    pub fn picture(&mut self, area: Rect, src: &str, dithered: bool) -> Rect {
        match self.src.pictures.load(self.src.artifact, self.src.dir, src, dithered, area.w as u32, area.h as u32) {
            Ok(paint) => self.page.push(Role::Image, area, Ink::Fg, paint),
            Err(why) => {
                self.fault(format!("IMAGE FAILED {src}: {why}"));
                self.page.push(Role::Image, area, Ink::Faint, Paint::Missing);
            }
        }
        area
    }

    /// Pushes vector marks; the element is red when any of its marks is.
    pub fn marks(&mut self, role: Role, rect: Rect, marks: Vec<Mark>) -> Rect {
        let ink = if marks.iter().any(|m| m.ink() == Ink::Red) { Ink::Red } else { Ink::Fg };
        self.page.push(role, rect, ink, Paint::Marks(marks));
        rect
    }

    pub fn pattern(&mut self, area: Rect, el: &Value) -> Rect {
        let spec = pattern::Spec::from_el(el);
        let marks = pattern::marks(&spec, area.w, area.h)
            .into_iter()
            .map(|m| match m {
                pattern::Mark::Dot { x, y, d, a } => Mark::Dot { x, y, d, a, ink: Ink::Fg },
                pattern::Mark::Line { x1, y1, x2, y2, a } => Mark::Line { pts: vec![(x1, y1), (x2, y2)], weight: 1.0, a, ink: Ink::Fg },
                pattern::Mark::Ring { x, y, r, a } => Mark::Arc { c: (x, y), r, from: 0.0, to: 360.0, weight: 1.0, a, ink: Ink::Fg },
            })
            .collect();
        self.marks(Role::Pattern, area, marks)
    }

    /// A dot-matrix pictogram, as large as `area` allows (lit and unlit cells, like the shell).
    pub fn glyph(&mut self, area: Rect, el: &Value) -> Rect {
        let (cells, lint) = glyph::parse(el);
        if let Some(why) = lint {
            self.fault(format!("GLYPH {why}"));
        }
        let cols = cells.iter().map(Vec::len).max().unwrap_or(0).max(1);
        let rows = cells.len().max(1);
        let dot = (area.w / (cols as f32 * GLYPH_PITCH)).min(area.h / (rows as f32 * GLYPH_PITCH)).max(1.0);
        let mut marks = Vec::new();
        for (j, row) in cells.iter().enumerate() {
            for i in 0..cols {
                let lit = row.get(i).copied().unwrap_or(false);
                let (x, y) = ((i as f32 + 0.5) * dot * GLYPH_PITCH, (j as f32 + 0.5) * dot * GLYPH_PITCH);
                marks.push(Mark::Dot { x, y, d: dot, a: 1.0, ink: if lit { Ink::Fg } else { Ink::Off } });
            }
        }
        let rect = Rect::new(area.x, area.y, cols as f32 * dot * GLYPH_PITCH, rows as f32 * dot * GLYPH_PITCH);
        self.marks(Role::Glyph, rect, marks)
    }

    /// Hairlines on the 12-column grid; the one accent item is red unless the budget demoted it.
    pub fn shape(&mut self, area: Rect, el: &Value, red: bool, k: f32) -> Rect {
        let rows = el["props"]["rows"].as_f64().map_or(6.0, |r| r as f32).clamp(1.0, 24.0);
        let (u, (ox, oy)) = shape::grid(rows, area.w, area.h);
        let p = |x: f32, y: f32| (ox + x * u, oy + y * u);
        let marks = shape::parse(el)
            .into_iter()
            .map(|it| {
                let ink = if it.accent && red { Ink::Red } else { Ink::Fg }; // red: KEY-DATUM
                let weight = it.weight * k;
                match it.geom {
                    shape::Geom::Line([x1, y1, x2, y2]) => Mark::Line { pts: vec![p(x1, y1), p(x2, y2)], weight, a: 1.0, ink },
                    shape::Geom::Rect([x, y, w, h]) => Mark::Line { pts: vec![p(x, y), p(x + w, y), p(x + w, y + h), p(x, y + h), p(x, y)], weight, a: 1.0, ink },
                    shape::Geom::Ring([cx, cy, r]) => Mark::Arc { c: p(cx, cy), r: r * u, from: 0.0, to: 360.0, weight, a: 1.0, ink },
                    shape::Geom::Arc([cx, cy, r, a0, a1]) => Mark::Arc { c: p(cx, cy), r: r * u, from: a0, to: a1, weight, a: 1.0, ink },
                }
            })
            .collect();
        self.marks(Role::Shape, area, marks)
    }

    /// A series as a line, area, bars or dots, with one highlighted point in red when `red`.
    pub fn chart(&mut self, area: Rect, el: &Value, red: bool, k: f32) -> Rect {
        let data = chart::values(el);
        let total = el["props"]["data"].as_array().map_or(0, Vec::len);
        if !(3..=chart::MAX_POINTS).contains(&total) {
            self.fault(format!("CHART POINTS {total} (3..200)"));
        }
        let kind = el["props"]["kind"].as_str().unwrap_or("line");
        let bars = matches!(kind, "bar" | "bars");
        let num = |key: &str| el["props"][key].as_f64();
        let range = chart::range(&data, num("min"), num("max"), bars);
        let highlight = num("highlight").map(|h| h as usize).filter(|&h| h < data.len());
        let hot = if red { Ink::Red } else { Ink::Fg }; // red: KEY-DATUM
        let (w, h) = (area.w, area.h);
        let inset = 3.0 * k;
        let ih = h - 2.0 * inset;
        let pts: Vec<(f32, f32)> = chart::plot(&data, range, w - 2.0 * inset, ih, bars).into_iter().map(|(x, y)| (x + inset, y + inset)).collect();
        let mut marks = vec![Mark::Block { x: 0.0, y: h - k, w, h: k, radius: 0.0, ink: Ink::Faint }];
        match kind {
            "bar" | "bars" => {
                let slot = (w - 2.0 * inset) / data.len().max(1) as f32;
                // Bars stay narrow on a wide slide: a column, not a slab.
                let bw = (slot - 2.0 * k).min(40.0 * k).max(1.0);
                let zero = chart::plot(&[0.0], range, 1.0, ih, false)[0].1 + inset;
                for (i, &(x, y)) in pts.iter().enumerate() {
                    let ink = if highlight == Some(i) { hot } else { Ink::Fg };
                    marks.push(Mark::Block { x: x - bw / 2.0, y: y.min(zero), w: bw, h: (zero - y).abs().max(1.0), radius: k, ink });
                }
            }
            "dots" | "scatter" => marks.extend(pts.iter().map(|&(x, y)| Mark::Dot { x, y, d: 3.0 * k, a: 1.0, ink: Ink::Fg })),
            _ => {
                if kind == "area" && pts.len() > 1 {
                    let mut poly = pts.clone();
                    poly.push((pts[pts.len() - 1].0, h));
                    poly.push((pts[0].0, h));
                    marks.push(Mark::Area { pts: poly, a: 0.10, ink: Ink::Fg });
                }
                marks.push(Mark::Line { pts: pts.clone(), weight: 1.5 * k, a: 1.0, ink: Ink::Fg });
            }
        }
        if let Some(i) = highlight.filter(|_| !bars) {
            marks.push(Mark::Dot { x: pts[i].0, y: pts[i].1, d: 7.0 * k, a: 1.0, ink: hot });
        }
        self.marks(Role::Chart, area, marks)
    }

    /// A 270° arc of dots lit up to the value, in a square of side `d`.
    pub fn gauge(&mut self, x: f32, y: f32, d: f32, el: &Value, red: bool) -> Rect {
        let num = |key: &str| el["props"][key].as_f64();
        let (min, max) = (num("min").unwrap_or(0.0), num("max").unwrap_or(100.0));
        let value = num("value").unwrap_or(min);
        let frac = if max > min { ((value - min) / (max - min)).clamp(0.0, 1.0) as f32 } else { 0.0 };
        let lit = if red { Ink::Red } else { Ink::Fg }; // red: KEY-DATUM (past warn)
        let r = d / 2.0;
        let dot = (d * 0.045).max(2.0);
        let marks = (0..GAUGE_DOTS)
            .map(|i| {
                let a = (135.0 + 270.0 * i as f32 / (GAUGE_DOTS - 1) as f32).to_radians();
                let on = (i as f32) < (frac * GAUGE_DOTS as f32).round();
                Mark::Dot { x: r + (r - dot) * a.cos(), y: r + (r - dot) * a.sin(), d: dot, a: 1.0, ink: if on { lit } else { Ink::Off } }
            })
            .collect();
        self.marks(Role::Gauge, Rect::new(x, y, d, d), marks)
    }
}
