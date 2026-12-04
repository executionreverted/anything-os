//! Cells: a dot-matrix grid a tile draws from its state or data (a game board, a life grid, a year of
//! days). One canvas, round dots on whole pixels in the system's dot language; unlit cells are the
//! module's off dots. Content steps: a changed grid is drawn as it is now, never tweened.
//!
//!   {"type": "Cells", "props": {"cols": 20, "rows": 12, "points": "{{state.snake}}", "tone": "ink",
//!    "layers": [{"points": "{{state.food}}", "tone": "action"}], "grid": true, "shape": "round"}}
//!
//! `cells` is a grid (rows of strings or arrays), `points` a list of [x, y] or {x, y, tone?}; both may be
//! given, and each layer adds one more set drawn over the earlier ones. Grid values: `.`/space/0/false
//! off; `#` `x` 1 true the set's tone; `o` 2 faint; `*` 3 action; `+` 4 muted; or a tone name.
use crate::paint;
use crate::props;
use crate::render::Ren;
use crate::GenuiHost;
use gpui::{canvas, prelude::*, px, AnyElement, Rgba};
use serde_json::Value;

/// The largest grid side and the most cells a grid may have.
pub const SIDE_MAX: usize = 64;
pub const CELLS_MAX: usize = 2048;

/// What a lit cell is drawn in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Off,
    Ink,
    Muted,
    Faint,
    Action,
}

impl Tone {
    pub fn parse(s: &str) -> Option<Tone> {
        Some(match s {
            "ink" | "" => Tone::Ink,
            "muted" => Tone::Muted,
            "faint" => Tone::Faint,
            "action" | "accent" => Tone::Action,
            _ => return None,
        })
    }

    /// A grid value: off, the set's own tone, or a tone it names.
    fn of(v: &Value, own: Tone) -> Tone {
        match v {
            Value::Null | Value::Bool(false) => Tone::Off,
            Value::Bool(true) => own,
            Value::Number(n) => match n.as_f64().unwrap_or(0.0) as i64 {
                0 => Tone::Off,
                2 => Tone::Faint,
                3 => Tone::Action,
                4 => Tone::Muted,
                _ => own,
            },
            Value::String(s) => match s.as_str() {
                "" | "." | " " | "0" => Tone::Off,
                other => Tone::parse(other).or_else(|| other.chars().next().map(|c| Tone::char(c, own))).unwrap_or(own),
            },
            _ => Tone::Off,
        }
    }

    fn char(c: char, own: Tone) -> Tone {
        match c {
            '.' | ' ' | '0' | '_' => Tone::Off,
            'o' | '2' => Tone::Faint,
            '*' | '3' => Tone::Action,
            '+' | '4' => Tone::Muted,
            _ => own,
        }
    }
}

/// A resolved grid: `cols` x `rows` tones, row by row.
#[derive(Clone, Debug, PartialEq)]
pub struct Grid {
    pub cols: usize,
    pub rows: usize,
    pub cells: Vec<Tone>,
}

impl Grid {
    pub fn at(&self, x: usize, y: usize) -> Tone {
        self.cells[y * self.cols + x]
    }
}

/// The rows of a `cells` value: a list of strings or arrays (a bound string that is not a list is none).
fn rows_of(v: &Value) -> Vec<Vec<Value>> {
    v.as_array()
        .into_iter()
        .flatten()
        .map(|row| match row {
            Value::String(s) => s.chars().map(|c| Value::String(c.to_string())).collect(),
            Value::Array(a) => a.clone(),
            _ => Vec::new(),
        })
        .collect()
}

/// The point sets and grids of the element, each with its tone: the element's own first, then layers.
fn sets(el: &Value) -> Vec<(Option<&Value>, Option<&Value>, Tone)> {
    let own = Tone::parse(props::s(el, "tone")).unwrap_or(Tone::Ink);
    let mut out = vec![(props::get(el, "cells"), props::get(el, "points"), own)];
    for layer in props::items(el, "layers") {
        let tone = Tone::parse(layer.get("tone").and_then(Value::as_str).unwrap_or("")).unwrap_or(Tone::Ink);
        out.push((layer.get("cells"), layer.get("points"), tone));
    }
    out
}

/// The grid an element draws. The size is `cols`/`rows`, else the largest grid it is given (at least
/// 1 x 1), cut to [`SIDE_MAX`] a side and [`CELLS_MAX`] cells.
pub fn grid(el: &Value) -> Grid {
    let sets = sets(el);
    let given: Vec<Vec<Vec<Value>>> = sets.iter().map(|(cells, _, _)| cells.map(rows_of).unwrap_or_default()).collect();
    let side = |key: &str, from: usize| props::num(el, key).map_or(from, |n| n.max(1.0) as usize).clamp(1, SIDE_MAX);
    let rows = side("rows", given.iter().map(Vec::len).max().unwrap_or(1));
    let cols = side("cols", given.iter().flatten().map(Vec::len).max().unwrap_or(1));
    let rows = rows.min((CELLS_MAX / cols).max(1));
    let mut cells = vec![Tone::Off; cols * rows];
    for ((_, points, tone), grid) in sets.iter().zip(&given) {
        for (y, row) in grid.iter().enumerate().take(rows) {
            for (x, v) in row.iter().enumerate().take(cols) {
                let t = Tone::of(v, *tone);
                if t != Tone::Off {
                    cells[y * cols + x] = t;
                }
            }
        }
        for p in points.and_then(Value::as_array).into_iter().flatten() {
            let (x, y, t) = match p {
                Value::Array(a) => (a.first().and_then(props::as_num), a.get(1).and_then(props::as_num), *tone),
                Value::Object(m) => {
                    let t = m.get("tone").and_then(Value::as_str).and_then(Tone::parse).unwrap_or(*tone);
                    (m.get("x").and_then(props::as_num), m.get("y").and_then(props::as_num), t)
                }
                _ => (None, None, *tone),
            };
            if let (Some(x), Some(y)) = (x, y) {
                if x >= 0.0 && y >= 0.0 && (x as usize) < cols && (y as usize) < rows {
                    cells[y as usize * cols + x as usize] = t;
                }
            }
        }
    }
    Grid { cols, rows, cells }
}

/// Where the grid sits in a w x h box: the whole-pixel pitch, the dot's diameter and the top-left
/// offset (whole pixels too, so every dot lands on the pixel grid).
pub fn fit(cols: usize, rows: usize, w: f32, h: f32) -> (f32, f32, f32, f32) {
    let pitch = (w / cols as f32).min(h / rows as f32).floor().max(1.0);
    let dot = if pitch >= 3.0 { (pitch * 0.72).round().max(2.0) } else { pitch };
    let ox = ((w - pitch * cols as f32) / 2.0).floor().max(0.0);
    let oy = ((h - pitch * rows as f32) / 2.0).floor().max(0.0);
    (pitch, dot, ox, oy)
}

impl<H: GenuiHost> Ren<'_, H> {
    pub(crate) fn cells(&self, el: &Value) -> AnyElement {
        let g = grid(el);
        let pal = *self.pal();
        let color = move |t: Tone| -> Rgba {
            match t {
                Tone::Off => pal.off,
                Tone::Ink => pal.dot,
                Tone::Muted => pal.muted,
                Tone::Faint => pal.faint,
                Tone::Action => pal.hot(),
            }
        };
        let blank = !props::flag_or(el, "grid", true);
        let square = props::s(el, "shape") == "square";
        canvas(
            |_, _, _| (),
            move |b, (), window, _| {
                let (w, h) = (paint::width(&b), paint::height(&b));
                // The canvas may start between pixels: the grid is placed from the next whole one.
                let (sx, sy) = (f32::from(b.origin.x), f32::from(b.origin.y));
                let (fx, fy) = (sx.ceil() - sx, sy.ceil() - sy);
                let (pitch, dot, ox, oy) = fit(g.cols, g.rows, w - fx, h - fy);
                let inset = ((pitch - dot) / 2.0).floor();
                let radius = if square { (dot / 5.0).floor() } else { dot / 2.0 };
                for y in 0..g.rows {
                    for x in 0..g.cols {
                        let t = g.at(x, y);
                        if t == Tone::Off && blank {
                            continue;
                        }
                        let (px0, py0) = (fx + ox + x as f32 * pitch + inset, fy + oy + y as f32 * pitch + inset);
                        paint::rect(window, &b, px0, py0, dot, dot, radius, color(t));
                    }
                }
            },
        )
        .w_full()
        .h(px(self.visual_h(el, 200.0)))
        .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn el(props: Value) -> Value {
        json!({ "type": "Cells", "props": props })
    }

    #[test]
    fn points_layers_and_tones() {
        let g = grid(&el(json!({ "cols": 4, "rows": 3, "points": [[0, 0], [1, 0], [9, 9], [-1, 0], { "x": 3, "y": 2, "tone": "faint" }],
            "layers": [{ "points": [[1, 0]], "tone": "action" }] })));
        assert_eq!((g.cols, g.rows), (4, 3));
        assert_eq!(g.at(0, 0), Tone::Ink);
        assert_eq!(g.at(1, 0), Tone::Action, "a later layer wins");
        assert_eq!(g.at(3, 2), Tone::Faint);
        assert_eq!(g.cells.iter().filter(|t| **t != Tone::Off).count(), 3, "out-of-range points are ignored");
    }

    #[test]
    fn grids_from_strings_and_arrays_size_themselves() {
        let g = grid(&el(json!({ "cells": ["#.o", ".*+"] })));
        assert_eq!((g.cols, g.rows), (3, 2));
        assert_eq!([g.at(0, 0), g.at(1, 0), g.at(2, 0), g.at(1, 1), g.at(2, 1)], [Tone::Ink, Tone::Off, Tone::Faint, Tone::Action, Tone::Muted]);
        let g = grid(&el(json!({ "cells": [[0, 1], [true, 3], [null, "faint"]], "tone": "muted" })));
        assert_eq!((g.cols, g.rows), (2, 3));
        assert_eq!([g.at(1, 0), g.at(0, 1), g.at(1, 1), g.at(1, 2)], [Tone::Muted, Tone::Muted, Tone::Action, Tone::Faint]);
        // An unbound binding ("…") is an empty 1 x 1 grid, not an error.
        let g = grid(&el(json!({ "cells": "…" })));
        assert_eq!((g.cols, g.rows, g.at(0, 0)), (1, 1, Tone::Off));
    }

    #[test]
    fn grids_are_bounded() {
        let g = grid(&el(json!({ "cols": 500, "rows": 500 })));
        assert!(g.cols <= SIDE_MAX && g.cols * g.rows <= CELLS_MAX);
    }

    #[test]
    fn dots_land_on_whole_pixels() {
        for (cols, rows, w, h) in [(20, 12, 251.3, 96.0), (64, 32, 554.0, 258.0), (3, 3, 10.0, 10.0)] {
            let (pitch, dot, ox, oy) = fit(cols, rows, w, h);
            assert_eq!(pitch.fract() + dot.fract() + ox.fract() + oy.fract(), 0.0);
            assert!(pitch * cols as f32 + ox <= w && pitch * rows as f32 + oy <= h);
            assert!(dot <= pitch && dot >= 1.0);
        }
    }
}
