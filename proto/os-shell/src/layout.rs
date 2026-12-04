//! The desktop layout pass in the shell (the packer itself is os-bento, shared with os-mcp): what each
//! tile asks for (its size, the user's size and cell, the smaller sizes its content still fits), where
//! new tiles go, which variant a shrunk tile shows, and `desk.json` in the shell's state folder, the
//! desktop's layout, which os-mcp reads to show the agent a map of the desktop.
use crate::canvas::Canvas;
use crate::desktop::GAP;
use crate::Shell;
use os_bento::{Placed, Size, Tile};
use serde_json::{json, Value};
use std::cell::RefCell;
use std::collections::HashMap;
use std::time::SystemTime;

/// The cells tiles are drawn in: columns, column width and row height (px).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Cells {
    pub cols: u32,
    pub col_w: f32,
    pub row_h: f32,
}

/// The last pass and its caches. The pass reruns only when what it reads changes.
#[derive(Default)]
pub struct Layout {
    /// Rows of the full desktop that fit the screen at the last frame.
    pub rows: u32,
    last: Option<(Vec<Tile>, u32, u32, Vec<Placed>)>,
    ghost: Option<(Vec<Tile>, Size, u32, u32, usize)>,
    /// Whether a tile shows whole at a size, per tile: for its view.json version, by (columns, column
    /// width, row height, size).
    whole: RefCell<HashMap<String, (SystemTime, HashMap<(u32, u32, u32, Size), bool>)>>,
    published: Option<Value>,
    /// The size each tile was drawn at in the last frame.
    pub(crate) drawn: HashMap<String, Size>,
}

impl Layout {
    pub fn arrange(&mut self, tiles: &[Tile], cols: u32, rows: u32) -> Vec<Placed> {
        if let Some((t, c, r, placed)) = &self.last {
            if t == tiles && *c == cols && *r == rows {
                return placed.clone();
            }
        }
        let placed = os_bento::arrange(tiles, cols, rows);
        self.last = Some((tiles.to_vec(), cols, rows, placed.clone()));
        placed
    }

    pub fn place_new(&mut self, tiles: &[Tile], new: &Tile, cols: u32, rows: u32) -> usize {
        if let Some((t, s, c, r, at)) = &self.ghost {
            if t == tiles && *s == new.size && *c == cols && *r == rows {
                return *at;
            }
        }
        let at = os_bento::place_new(tiles, new, cols, rows);
        self.ghost = Some((tiles.to_vec(), new.size, cols, rows, at));
        at
    }

    /// The cell a tile has on the desktop in the last pass.
    pub fn cell(&self, id: &str) -> Option<(u32, u32)> {
        self.last.as_ref()?.3.iter().find(|p| p.id == id).map(|p| (p.col, p.row))
    }
}

/// The body box of a tile of `size` cells, as tile.rs lays it out (padding 20, header and footer 14,
/// two 12 px gaps).
fn body_px((w, h): Size, c: Cells) -> (f32, f32) {
    let (w, h) = (w as f32, h as f32);
    (w * c.col_w + (w - 1.0) * GAP - 40.0, h * c.row_h + (h - 1.0) * GAP - 40.0 - 14.0 - 14.0 - 24.0)
}

/// What the layout pass reads of one tile; `smaller` gives the smaller sizes it shows well at.
fn tile_of(canvas: &Canvas, id: &str, smaller: impl FnOnce(Size) -> Vec<Size>) -> Tile {
    let fixed = canvas.user_sizes.contains_key(id);
    let size = canvas.size_of(id);
    let view = canvas.views.get(id);
    Tile {
        id: id.to_string(),
        size,
        fixed,
        at: canvas.pins.get(id).copied(),
        smaller: if fixed { Vec::new() } else { smaller(size) },
        priority: view.map_or(0, |v| v.priority),
        updated: view.and_then(|v| v.modified.duration_since(SystemTime::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs()),
    }
}

impl Shell {
    /// What the layout pass knows of tiles `ids` (in order) drawn in `cells`.
    pub(crate) fn bento_tiles(&self, ids: &[String], cells: Cells) -> Vec<Tile> {
        ids.iter().map(|id| tile_of(&self.canvas, id, |size| self.smaller_sizes(id, size, cells))).collect()
    }

    /// The smaller sizes a tile still shows well at, largest first (see `shows_whole`).
    fn smaller_sizes(&self, id: &str, size: Size, cells: Cells) -> Vec<Size> {
        os_bento::ladder(size).into_iter().take_while(|s| self.shows_whole(id, *s, cells)).collect()
    }

    /// The tile shows well at `size` as `cells` draws it: it has a variant for that size, or its content
    /// fits without clipping (estimated with the data bound in).
    pub(crate) fn shows_whole(&self, id: &str, size: Size, cells: Cells) -> bool {
        let Some(view) = self.canvas.views.get(id) else { return false };
        let drawn = (size.0.min(cells.cols), size.1);
        let key = (cells.cols, cells.col_w.round() as u32, cells.row_h.round() as u32, drawn);
        let mut cache = self.desk.layout.whole.borrow_mut();
        let entry = cache.entry(id.to_string()).or_insert_with(|| (view.modified, HashMap::new()));
        if entry.0 != view.modified {
            *entry = (view.modified, HashMap::new());
        }
        if let Some(known) = entry.1.get(&key) {
            return *known;
        }
        let shows = crate::views::pick(view.size, &view.variants, drawn).is_some() || {
            let (bw, bh) = body_px(drawn, cells);
            !crate::canvas::estimate(&self.bound_spec(id), bw, true).clipped(bh)
        };
        entry.1.insert(key, shows);
        shows
    }

    /// The tile's spec as drawn in its grid cell: its view for the size the layout gave it (views.rs),
    /// with live data and the clock bound in.
    pub(crate) fn bound_tile_spec(&self, id: &str) -> Value {
        let Some(view) = self.canvas.views.get(id) else { return Value::Null };
        let drawn = self.desk.layout.drawn.get(id).copied().unwrap_or(view.size);
        let picked = crate::views::pick(view.size, &view.variants, drawn);
        let mode = self.desk.motion.mode;
        self.views.note(id, picked, mode.lean || mode.reduce);
        match picked.and_then(|p| view.variants.iter().find(|(s, _)| *s == p)) {
            Some((_, spec)) => crate::datasrc::bind(spec, self.source_data(id), Some(&view.state)),
            None => self.bound_spec(id),
        }
    }

    /// Scans the artifact folder; tiles new to the layout go where the layout pass fits them best among
    /// the tiles shown with them (a tile for another workspace goes first in the order).
    pub(crate) fn scan_tiles(&mut self) -> Vec<String> {
        let added = self.canvas.scan();
        let mut placed = false;
        for id in &added {
            if self.canvas.order.contains(id) {
                continue;
            }
            let at = self.new_tile_index(id);
            self.canvas.order.insert(at, id.clone());
            placed = true;
        }
        if placed {
            self.canvas.save_layout();
        }
        added
    }

    fn new_tile_index(&mut self, id: &str) -> usize {
        let mut with = self.canvas.order.clone();
        with.push(id.to_string());
        if !self.ws_shown(&with).iter().any(|s| s == id) {
            return 0;
        }
        // Where it goes on the desktop.
        let shown = self.ws_shown(&self.canvas.order);
        let full = self.desk.full;
        let tiles = self.bento_tiles(&shown, full);
        let new = self.bento_tiles(&[id.to_string()], full).remove(0);
        let at = os_bento::place_new(&tiles, &new, full.cols, self.desk.layout.rows);
        let pos = |x: &String| self.canvas.order.iter().position(|o| o == x);
        match shown.get(at) {
            Some(next) => pos(next).unwrap_or(0),
            None => shown.last().and_then(pos).map_or(0, |i| i + 1),
        }
    }

    /// Writes desk.json when the desktop's layout changed: the grid, the active workspace and every
    /// tile with what the pass read and where it went.
    pub(crate) fn publish_layout(&mut self, tiles: &[Tile], placed: &[Placed], cols: u32, rows: u32) {
        self.desk.layout.rows = rows;
        let list: Vec<Value> = tiles
            .iter()
            .zip(placed)
            .filter(|(t, _)| !t.id.starts_with('~'))
            .map(|(t, p)| {
                json!({
                    "id": t.id, "size": os_bento::size_text(t.size), "fixed": t.fixed, "at": t.at.map(|(c, r)| [c, r]),
                    "smaller": t.smaller.iter().map(|s| os_bento::size_text(*s)).collect::<Vec<_>>(), "priority": t.priority,
                    "updated": t.updated, "col": p.col, "row": p.row, "w": p.w, "h": p.h,
                })
            })
            .collect();
        let desk = json!({ "cols": cols, "rows": rows, "workspace": self.ws.current().map(|d| d.name.clone()), "tiles": list });
        if self.desk.layout.published.as_ref() == Some(&desk) {
            return;
        }
        let path = crate::session_file().with_file_name("desk.json");
        let tmp = path.with_extension("json.tmp");
        if let Err(e) = std::fs::write(&tmp, desk.to_string()).and_then(|()| std::fs::rename(&tmp, &path)) {
            log::warn!("[layout] desk.json: {e}");
        }
        self.desk.layout.published = Some(desk);
    }
}

