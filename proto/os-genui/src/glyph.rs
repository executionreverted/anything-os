//! Glyph: a large dot-matrix pictogram the agent authors.
//!   {"type":"Glyph","props":{"bitmap":["0011100","0100010",...],"size":9,"scale":6}}
//! Rows are strings; `1`, `#`, `x` and `*` are lit. At most 16 × 16; at least 8 lit cells.
//! `scale` is the dot diameter in px (default: fit the box).
//! Instead of a bitmap, `weather` (a WMO code, Open-Meteo's `weather_code`) draws the OS's own weather
//! glyph (weather.rs: sun, cloud, rain, snow, storm, fog, and the night's moon when `day` is 0):
//!   {"type":"Glyph","props":{"weather":"{{current.weather_code}}","day":"{{current.is_day}}","scale":6}}
use crate::check::Lint;
use crate::paint;
use crate::props;
use crate::render::Ren;
use crate::GenuiHost;
use gpui::{canvas, prelude::*, px, AnyElement};
use serde_json::Value;

pub const MAX_SIDE: usize = 16;
pub const MIN_LIT: usize = 8;

/// The rows a Glyph draws: its bitmap, else the weather glyph of its `weather` code (a code still
/// waiting for its data draws the cloud).
pub fn rows(el: &Value) -> Vec<String> {
    let bitmap = props::strings(el, "bitmap");
    if !bitmap.is_empty() || props::get(el, "weather").is_none() {
        return bitmap;
    }
    let day = match props::get(el, "day") {
        Some(Value::Bool(b)) => *b,
        Some(v) => props::as_num(v).is_none_or(|d| d != 0.0),
        None => true,
    };
    let g = props::num(el, "weather").and_then(|c| crate::weather::glyph(c, day)).unwrap_or(crate::weather::CLOUD);
    g.iter().map(|r| r.to_string()).collect()
}

/// The lit cells, cut to 16 × 16, and what lint the bitmap earned.
pub fn parse(el: &Value) -> (Vec<Vec<bool>>, Option<String>) {
    let rows: Vec<String> = rows(el);
    let width = rows.iter().map(|r| r.chars().count()).max().unwrap_or(0);
    let cells: Vec<Vec<bool>> =
        rows.iter().take(MAX_SIDE).map(|r| r.chars().take(MAX_SIDE).map(|c| matches!(c, '1' | '#' | 'x' | 'X' | '*')).collect()).collect();
    let lit = cells.iter().flatten().filter(|&&c| c).count();
    let lint = if rows.len() > MAX_SIDE || width > MAX_SIDE {
        Some(format!("{width}x{} (max {MAX_SIDE}x{MAX_SIDE})", rows.len()))
    } else if lit < MIN_LIT {
        Some(format!("{lit} LIT (min {MIN_LIT})"))
    } else {
        None
    };
    (cells, lint)
}

/// Pitch between dot centres relative to the dot diameter.
pub(crate) const PITCH: f32 = 1.5;

/// The smallest dot a fitted Glyph gets.
pub(crate) const MIN_DOT: f32 = 2.0;

impl<H: GenuiHost> Ren<'_, H> {
    pub(crate) fn glyph(&self, el: &Value) -> AnyElement {
        let (cells, lint) = parse(el);
        if let Some(why) = lint {
            self.host.lint(Lint::Glyph(why));
        }
        let cols = cells.iter().map(Vec::len).max().unwrap_or(0).max(1);
        let rows = cells.len().max(1);
        let (bw, bh) = self.host.body();
        let fit = (bw / (cols as f32 * PITCH)).min(if self.sc.compact { bh / (rows as f32 * PITCH) } else { 24.0 });
        let dot = props::num(el, "scale").map_or(fit, |s| s as f32).clamp(MIN_DOT, 24.0);
        let (on, off) = (self.pal().dot, self.pal().off);
        canvas(
            |_, _, _| (),
            move |b, (), window, _| {
                for (j, row) in cells.iter().enumerate() {
                    for i in 0..cols {
                        let lit = row.get(i).copied().unwrap_or(false);
                        let (x, y) = ((i as f32 + 0.5) * dot * PITCH, (j as f32 + 0.5) * dot * PITCH);
                        paint::dot(window, &b, x, y, dot, if lit { on } else { off });
                    }
                }
            },
        )
        .flex_none()
        .w(px(cols as f32 * dot * PITCH))
        .h(px(rows as f32 * dot * PITCH))
        .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn lint_and_cells() {
        let ok = json!({ "type": "Glyph", "props": { "bitmap": ["0110", "1001", "1001", "0110"] } });
        let (cells, lint) = parse(&ok);
        assert_eq!(cells.len(), 4);
        assert_eq!(lint, None);
        let sparse = json!({ "type": "Glyph", "props": { "bitmap": ["1000", "0001"] } });
        assert_eq!(parse(&sparse).1.as_deref(), Some("2 LIT (min 8)"));
        // A weather code draws its glyph; by night the clear sky is the moon.
        let sun = json!({ "type": "Glyph", "props": { "weather": "0", "day": "1" } });
        assert_eq!(rows(&sun), crate::weather::SUN.map(String::from).to_vec());
        let moon = json!({ "type": "Glyph", "props": { "weather": 0, "day": 0 } });
        assert_eq!(rows(&moon), crate::weather::NIGHT.map(String::from).to_vec());
        assert_eq!(parse(&moon).1, None);
        let waiting = json!({ "type": "Glyph", "props": { "weather": "…" } });
        assert_eq!(rows(&waiting), crate::weather::CLOUD.map(String::from).to_vec());
        let big = json!({ "type": "Glyph", "props": { "bitmap": vec!["1".repeat(20); 18] } });
        let (cells, lint) = parse(&big);
        assert_eq!((cells.len(), cells[0].len()), (16, 16));
        assert_eq!(lint.as_deref(), Some("20x18 (max 16x16)"));
    }
}
