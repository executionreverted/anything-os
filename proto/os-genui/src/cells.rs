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
//!
//! Drawing on it: `"tap": "cell", "do": {"key": "toggle"}` makes a click on a dot write its [x, y] to
//! the state path `tap`, then run the `do` operations (ops.rs), as a key would.
//!
//! `toss` draws a tossed coin or rolled dice instead of a grid (toss.rs): `face`, `at`, `word`.
use crate::ops::{self, Arg, Op};
use crate::paint;
use crate::props;
use crate::render::Ren;
use crate::toss;
use crate::GenuiHost;
use gpui::{canvas, div, point, prelude::*, px, AnyElement, Context, MouseButton, Rgba, SharedString};
use os_ui::mascot;
use serde_json::{json, Value};
use std::rc::Rc;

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
    pub(crate) fn cells(&self, el: &Value, path: &str, cx: &mut Context<H>) -> AnyElement {
        if let Some(t) = toss::of(props::s(el, "toss"), props::get(el, "face").unwrap_or(&Value::Null)) {
            return self.toss(el, path, t, cx);
        }
        let g = grid(el);
        let pal = *self.pal();
        // Past the tile's one red (check.rs red budget) the action tone is ink.
        let hot = if props::demoted(el) { pal.dot } else { pal.hot() };
        let color = move |t: Tone| -> Rgba {
            match t {
                Tone::Off => pal.off,
                Tone::Ink => pal.dot,
                Tone::Muted => pal.muted,
                Tone::Faint => pal.faint,
                Tone::Action => hot,
            }
        };
        let blank = !props::flag_or(el, "grid", true);
        let square = props::s(el, "shape") == "square";
        // Where the dots were last painted (left, top, pitch), for a tap to find its cell.
        let placed: Rc<std::cell::Cell<(f32, f32, f32)>> = Rc::new(std::cell::Cell::new((0.0, 0.0, 0.0)));
        let paint_at = placed.clone();
        let (cols, rows) = (g.cols, g.rows);
        let board = canvas(
            |_, _, _| (),
            move |b, (), window, _| {
                let (w, h) = (paint::width(&b), paint::height(&b));
                // The canvas may start between pixels: the grid is placed from the next whole one.
                let (sx, sy) = (f32::from(b.origin.x), f32::from(b.origin.y));
                let (fx, fy) = (sx.ceil() - sx, sy.ceil() - sy);
                let (pitch, dot, ox, oy) = fit(g.cols, g.rows, w - fx, h - fy);
                let inset = ((pitch - dot) / 2.0).floor();
                paint_at.set((f32::from(b.origin.x) + fx + ox, f32::from(b.origin.y) + fy + oy, pitch));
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
        .h(px(self.visual_h(el, 200.0)));
        let tap = props::s(el, "tap");
        let todo = props::get(el, "do").map(ops::parse);
        let (tap, todo) = match (tap, todo) {
            ("", None) => return board.into_any_element(),
            (tap, Some(Ok(todo))) if !tap.is_empty() => match ops::key_path(tap) {
                Ok(p) => (p, todo),
                Err(why) => {
                    self.host.lint(crate::check::Lint::Action(format!("Cells tap: {why}")));
                    return board.into_any_element();
                }
            },
            (_, Some(Err(why))) => {
                self.host.lint(crate::check::Lint::Action(format!("Cells do: {why}")));
                return board.into_any_element();
            }
            _ => {
                self.host.lint(crate::check::Lint::Action("Cells: tap (a state key) and do go together".into()));
                return board.into_any_element();
            }
        };
        let (artifact, key) = (self.sc.artifact.to_string(), format!("cells-{path}"));
        div()
            .id(SharedString::from(key.clone()))
            .w_full()
            .cursor_pointer()
            .child(board)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this: &mut H, e: &gpui::MouseDownEvent, _w, cx| {
                    let (left, top, pitch) = placed.get();
                    let Some((x, y)) = hit(f32::from(e.position.x) - left, f32::from(e.position.y) - top, pitch, cols, rows) else { return };
                    // The tile under the board does not open: the press drew on it.
                    cx.stop_propagation();
                    let mut ops = vec![Op::Set(vec![(tap.clone(), Arg::Lit(json!([x, y])))])];
                    ops.extend(todo.iter().cloned());
                    this.on_ops(artifact.clone(), key.clone(), ops, cx);
                }),
            )
            .into_any_element()
    }

    /// A tossed coin or rolled dice (toss.rs): frames at 30 fps (15 on Lean) only while it moves.
    fn toss(&self, el: &Value, path: &str, t: toss::Toss, cx: &mut Context<H>) -> AnyElement {
        let at = props::num(el, "at").unwrap_or(0.0);
        let seed = (at * 1000.0) as u64;
        let h = self.visual_h(el, 200.0);
        let (bw, _) = self.host.body();
        // Dice in a tall box (a 1x2 tile) stand one above the other, so they take its height.
        let pitch = |(c, r): (usize, usize)| (bw / c as f32).min(h / r as f32);
        let stacked = matches!(&t, toss::Toss::Dice(d) if d.len() > 1) && pitch(t.size_in(true)) > pitch(t.size_in(false));
        let a = toss::anim_in(&t, seed, stacked);
        let clock = self.host.clock(&self.sc.artifact, &self.memory_key(el, path));
        let age_ms = ((crate::apps::unix_now() - at) * 1000.0).max(0.0) as u64;
        let land = toss::landed_ms(&a);
        // Reduce motion, a still render (no clock) or long ago: the result at once. Off screen or held,
        // it asks for no frames; it is drawn where it stands when it shows again.
        let still = at <= 0.0 || clock.is_none_or(|c| c.reduce) || age_ms > land + toss::REVEAL_MS + 1000;
        let live = clock.is_some_and(|c| c.live);
        let pal = *self.pal();
        let mp = mascot::Palette { off: pal.off, base: pal.dot, accent: pal.hot() };
        let colors = mascot::colors_in(&a, age_ms, still, &mp);
        let reveal = if still { 1.0 } else { ((age_ms.saturating_sub(land)) as f32 / toss::REVEAL_MS as f32).clamp(0.0, 1.0) };
        if live && !still && age_ms < land + toss::REVEAL_MS {
            self.host.frame_in(mascot::frame_period(self.host.tier()).as_secs_f32());
        }
        let (cols, rows) = t.size_in(stacked);
        let word = self.sentence(&props::text(el, "word"));
        let word = (matches!(t, toss::Toss::Coin(_)) && os_ui::dotmatrix::supports(&word)).then_some(word);
        const WORD_DOT: f32 = 2.0;
        // A wide, low box (a one-row tile) puts the word beside the coin, so the coin keeps the height.
        let beside = word.is_some() && bw > h * 2.2;
        let word_h = if beside { 0.0 } else { word.as_ref().map_or(0.0, |w| os_ui::dotmatrix::height_for(w, WORD_DOT) + 8.0) };
        let board = canvas(
            |_, _, _| (),
            move |b, (), window, _| {
                // The grid on device pixels: the pitch, the dot and the origin are whole device pixels.
                let s = window.scale_factor();
                let (w, h) = (paint::width(&b) * s, paint::height(&b) * s);
                let (pitch, dot, ox, oy) = fit(cols, rows, w, h);
                let (x0, y0) = ((f32::from(b.origin.x) * s).ceil() + ox, (f32::from(b.origin.y) * s).ceil() + oy);
                let inset = ((pitch - dot) / 2.0).floor();
                for (i, c) in colors.iter().enumerate() {
                    if c.a <= 0.0 {
                        continue;
                    }
                    let (x, y) = ((i % cols) as f32, (i / cols) as f32);
                    let o = point(px((x0 + x * pitch + inset) / s), px((y0 + y * pitch + inset) / s));
                    window.paint_quad(gpui::fill(gpui::Bounds::new(o, gpui::size(px(dot / s), px(dot / s))), *c).corner_radii(px(dot / s / 2.0)));
                }
            },
        )
        .h(px((h - word_h).max(24.0)));
        let board = if beside { board.w(px(h)).flex_none() } else { board.w_full() };
        // `do`: pressing the coin or the dice runs it (a one-row tile tosses by a press, no key).
        let board = match props::get(el, "do").map(ops::parse) {
            Some(Ok(todo)) => {
                let (artifact, key) = (self.sc.artifact.to_string(), format!("toss-{path}"));
                div()
                    .id(SharedString::from(key.clone()))
                    .w_full()
                    .cursor_pointer()
                    .child(board)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this: &mut H, _e: &gpui::MouseDownEvent, _w, cx| {
                            cx.stop_propagation();
                            this.on_ops(artifact.clone(), key.clone(), todo.clone(), cx);
                        }),
                    )
                    .into_any_element()
            }
            Some(Err(why)) => {
                self.host.lint(crate::check::Lint::Action(format!("Cells do: {why}")));
                board.into_any_element()
            }
            None => board.into_any_element(),
        };
        let Some(word) = word else { return board };
        // The word resolves out of the off dots once the coin lands.
        let on = mascot::mix(pal.off, pal.fg, reveal);
        div()
            .w_full()
            .flex()
            .when(!beside, |d| d.flex_col())
            .items_center()
            .gap(px(if beside { 16.0 } else { 8.0 }))
            .child(board)
            .child(os_ui::dotmatrix::dot_text(&word, WORD_DOT, on, pal.off))
            .into_any_element()
    }
}

/// The cell under a point (px from the grid's top-left dot), if it is on the grid.
pub fn hit(x: f32, y: f32, pitch: f32, cols: usize, rows: usize) -> Option<(usize, usize)> {
    if pitch <= 0.0 || x < 0.0 || y < 0.0 {
        return None;
    }
    let (cx, cy) = ((x / pitch) as usize, (y / pitch) as usize);
    (cx < cols && cy < rows).then_some((cx, cy))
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
    fn a_tap_finds_its_cell() {
        assert_eq!(hit(0.0, 0.0, 8.0, 4, 3), Some((0, 0)));
        assert_eq!(hit(31.9, 23.9, 8.0, 4, 3), Some((3, 2)));
        assert_eq!(hit(32.0, 0.0, 8.0, 4, 3), None, "past the last column");
        assert_eq!(hit(-1.0, 0.0, 8.0, 4, 3), None);
        assert_eq!(hit(5.0, 5.0, 0.0, 4, 3), None, "not painted yet");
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
