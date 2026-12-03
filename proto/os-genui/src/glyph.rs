//! Glyph: a large dot-matrix pictogram the agent authors.
//!   {"type":"Glyph","props":{"bitmap":["0011100","0100010",...],"size":9,"scale":6}}
//! Rows are strings; `1`, `#`, `x` and `*` are lit. At most 16 × 16; at least 8 lit cells.
//! `scale` is the dot diameter in px (default: fit the box).
use crate::check::Lint;
use crate::paint;
use crate::props;
use crate::render::Ren;
use crate::GenuiHost;
use gpui::{canvas, prelude::*, px, AnyElement};
use serde_json::Value;

pub const MAX_SIDE: usize = 16;
pub const MIN_LIT: usize = 8;

/// The lit cells, cut to 16 × 16, and what lint the bitmap earned.
pub fn parse(el: &Value) -> (Vec<Vec<bool>>, Option<String>) {
    let rows: Vec<String> = props::strings(el, "bitmap");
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
        let big = json!({ "type": "Glyph", "props": { "bitmap": vec!["1".repeat(20); 18] } });
        let (cells, lint) = parse(&big);
        assert_eq!((cells.len(), cells[0].len()), (16, 16));
        assert_eq!(lint.as_deref(), Some("20x18 (max 16x16)"));
    }
}
