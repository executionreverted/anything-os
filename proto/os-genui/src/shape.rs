//! Shape: hairline compositions on the 12-column grid, in ink, with at most one red (accent) item.
//!   {"type":"Shape","props":{"rows":6,"items":[{"line":[0,6,12,0],"weight":1},
//!    {"ring":[6,3,2]},{"arc":[6,3,3,180,360]},{"rect":[1,1,4,2],"accent":true}]}}
//! Coordinates are grid units: x in 0..12 columns, y in 0..`rows` (default 6), square cells.
//! line [x1,y1,x2,y2] · rect [x,y,w,h] · ring [cx,cy,r] · arc [cx,cy,r,from°,to°] (0° = right, clockwise).
use crate::paint;
use crate::props;
use crate::render::Ren;
use crate::GenuiHost;
use gpui::{canvas, prelude::*, px, AnyElement};
use os_ui::style;
use serde_json::Value;

pub const COLUMNS: f32 = 12.0;
/// At most this many items are drawn.
pub const MAX_ITEMS: usize = 64;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Geom {
    Line([f32; 4]),
    Rect([f32; 4]),
    Ring([f32; 3]),
    Arc([f32; 5]),
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Item {
    pub geom: Geom,
    /// 1 or 2 px.
    pub weight: f32,
    pub accent: bool,
}

fn coords<const N: usize>(v: &Value) -> Option<[f32; N]> {
    let a = v.as_array()?;
    if a.len() != N {
        return None;
    }
    let mut out = [0.0; N];
    for (o, x) in out.iter_mut().zip(a) {
        *o = props::as_num(x)? as f32;
    }
    Some(out)
}

/// The drawable items; malformed ones are skipped. Only the first accent item stays an accent.
pub fn parse(el: &Value) -> Vec<Item> {
    let mut accent_used = false;
    props::items(el, "items")
        .iter()
        .filter_map(|it| {
            let geom = coords(&it["line"])
                .map(Geom::Line)
                .or_else(|| coords(&it["rect"]).map(Geom::Rect))
                .or_else(|| coords(&it["ring"]).map(Geom::Ring))
                .or_else(|| coords(&it["arc"]).map(Geom::Arc))?;
            let accent = it["accent"] == Value::Bool(true) && !std::mem::replace(&mut accent_used, true);
            let weight = if props::as_num(&it["weight"]) == Some(2.0) { 2.0 } else { 1.0 };
            Some(Item { geom, weight, accent })
        })
        .take(MAX_ITEMS)
        .collect()
}

/// Grid unit and the offset that centres the 12 × rows grid in a w × h box.
pub fn grid(rows: f32, w: f32, h: f32) -> (f32, (f32, f32)) {
    let u = (w / COLUMNS).min(h / rows);
    (u, ((w - COLUMNS * u) / 2.0, (h - rows * u) / 2.0))
}

impl<H: GenuiHost> Ren<'_, H> {
    pub(crate) fn shape(&self, el: &Value) -> AnyElement {
        let items = parse(el);
        let rows = props::num(el, "rows").map_or(6.0, |r| r as f32).clamp(1.0, 24.0);
        let ink = self.pal().fg;
        let accent = if props::demoted(el) { ink } else { style::red() }; // red: KEY-DATUM
        canvas(
            |_, _, _| (),
            move |b, (), window, _| {
                let (u, (ox, oy)) = grid(rows, paint::width(&b), paint::height(&b));
                let p = |x: f32, y: f32| (ox + x * u, oy + y * u);
                for it in &items {
                    let color = if it.accent { accent } else { ink };
                    match it.geom {
                        Geom::Line([x1, y1, x2, y2]) => paint::polylines(window, &b, &[vec![p(x1, y1), p(x2, y2)]], it.weight, color),
                        Geom::Rect([x, y, w, h]) => {
                            let corners = vec![p(x, y), p(x + w, y), p(x + w, y + h), p(x, y + h), p(x, y)];
                            paint::polylines(window, &b, &[corners], it.weight, color)
                        }
                        Geom::Ring([cx, cy, r]) => paint::arc(window, &b, p(cx, cy), r * u, 0.0, 360.0, it.weight, color),
                        Geom::Arc([cx, cy, r, a0, a1]) => paint::arc(window, &b, p(cx, cy), r * u, a0, a1, it.weight, color),
                    }
                }
            },
        )
        .w_full()
        .h(px(self.visual_h(el, 48.0, 200.0)))
        .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parse_items() {
        let el = json!({ "type": "Shape", "props": { "items": [
            { "line": [0, 6, 12, 0], "weight": 2 },
            { "ring": [6, 3, 2], "accent": true },
            { "rect": [1, 1, 4, 2], "accent": true },
            { "arc": [6, 3, 3, 180, 360] },
            { "blob": [1, 2] },
            { "line": [0, 1] }
        ] } });
        let items = parse(&el);
        assert_eq!(items.len(), 4);
        assert_eq!(items[0], Item { geom: Geom::Line([0.0, 6.0, 12.0, 0.0]), weight: 2.0, accent: false });
        assert!(items[1].accent);
        assert!(!items[2].accent, "only the first accent item stays red");
    }

    #[test]
    fn grid_is_square_and_centred() {
        let (u, (ox, oy)) = grid(6.0, 480.0, 120.0);
        assert_eq!(u, 20.0);
        assert_eq!((ox, oy), (120.0, 0.0));
    }
}
