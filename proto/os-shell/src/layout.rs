//! The desktop layout pass in the shell (the packer itself is os-bento, shared with os-mcp): what each
//! tile asks for (its size, the user's size and cell, the smaller sizes its content still fits), where
//! new tiles go, which variant a shrunk tile shows, and `desk.json` in the shell's state folder, the
//! layout as drawn, which os-mcp reads to show the agent a map of the desktop.
use crate::desktop::{GAP, ROW_H};
use crate::Shell;
use os_bento::{Placed, Size, Tile};
use serde_json::{json, Value};
use std::cell::RefCell;
use std::collections::HashMap;
use std::time::SystemTime;

/// The last pass and its caches. The pass reruns only when what it reads changes.
#[derive(Default)]
pub struct Layout {
    /// Rows that fit the screen at the last frame.
    pub rows: u32,
    last: Option<(Vec<Tile>, u32, u32, Vec<Placed>)>,
    ghost: Option<(Vec<Tile>, Size, u32, u32, usize)>,
    /// Smaller sizes per tile, by (view.json version, columns, column width, size).
    shrink: RefCell<HashMap<String, ((SystemTime, u32, u32, Size), Vec<Size>)>>,
    published: Option<Value>,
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

    /// The cell a tile was drawn on in the last pass.
    pub fn cell(&self, id: &str) -> Option<(u32, u32)> {
        self.last.as_ref()?.3.iter().find(|p| p.id == id).map(|p| (p.col, p.row))
    }

    /// The size a tile was drawn at in the last pass.
    fn drawn(&self, id: &str) -> Option<Size> {
        self.last.as_ref()?.3.iter().find(|p| p.id == id).map(Placed::size)
    }
}

/// The body box of a tile of `size` cells, as tile.rs lays it out (padding 20, header and footer 14,
/// two 12 px gaps).
fn body_px((w, h): Size, col_w: f32) -> (f32, f32) {
    let (w, h) = (w as f32, h as f32);
    (w * col_w + (w - 1.0) * GAP - 40.0, h * ROW_H + (h - 1.0) * GAP - 40.0 - 14.0 - 14.0 - 24.0)
}

impl Shell {
    /// What the layout pass knows of tiles `ids` (in order).
    pub(crate) fn bento_tiles(&self, ids: &[String]) -> Vec<Tile> {
        ids.iter()
            .map(|id| {
                let fixed = self.canvas.user_sizes.contains_key(id);
                let size = self.canvas.size_of(id);
                Tile {
                    id: id.clone(),
                    size,
                    fixed,
                    at: self.canvas.pins.get(id).copied(),
                    smaller: if fixed { Vec::new() } else { self.smaller_sizes(id, size) },
                    priority: self.canvas.views.get(id).map_or(0, |v| v.priority),
                    updated: self.canvas.views.get(id).and_then(|v| v.modified.duration_since(SystemTime::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs()),
                }
            })
            .collect()
    }

    /// The smaller sizes a tile still shows well at, largest first: one it has a variant for, or one its
    /// content fits without clipping (estimated with the data bound in), each as the current grid draws it
    /// (a workspace's narrow tile column narrows sizes wider than it).
    fn smaller_sizes(&self, id: &str, size: Size) -> Vec<Size> {
        let Some(view) = self.canvas.views.get(id) else { return Vec::new() };
        let (cols, col_w) = (self.desk.cols, self.desk.col_w);
        let key = (view.modified, cols, col_w.round() as u32, size);
        if let Some((k, sizes)) = self.desk.layout.shrink.borrow().get(id) {
            if *k == key {
                return sizes.clone();
            }
        }
        let spec = self.bound_spec(id);
        let sizes: Vec<Size> = os_bento::ladder(size)
            .into_iter()
            .take_while(|s| {
                let drawn = (s.0.min(cols), s.1);
                view.variants.iter().any(|(v, _)| *v == drawn) || {
                    let (bw, bh) = body_px(drawn, col_w);
                    !crate::canvas::estimate(&spec, bw, true).clipped(bh)
                }
            })
            .collect();
        self.desk.layout.shrink.borrow_mut().insert(id.to_string(), (key, sizes.clone()));
        sizes
    }

    /// The tile's spec as drawn in its grid cell: the variant for the size the layout gave it, if the
    /// tile has one, with live data and the clock bound in.
    pub(crate) fn bound_tile_spec(&self, id: &str) -> Value {
        let Some(view) = self.canvas.views.get(id) else { return Value::Null };
        let drawn = self.desk.layout.drawn(id);
        match view.variants.iter().find(|(s, _)| Some(*s) == drawn && *s != view.size) {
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
        let shown = self.ws_shown(&self.canvas.order);
        let tiles = self.bento_tiles(&shown);
        let new = self.bento_tiles(&[id.to_string()]).remove(0);
        let (cols, rows) = (self.desk.cols, self.desk.layout.rows);
        let at = os_bento::place_new(&tiles, &new, cols, rows);
        let pos = |x: &String| self.canvas.order.iter().position(|o| o == x);
        match shown.get(at) {
            Some(next) => pos(next).unwrap_or(0),
            None => shown.last().and_then(pos).map_or(0, |i| i + 1),
        }
    }

    /// Writes desk.json when the drawn layout changed: the grid, the active workspace and every tile with
    /// what the pass read and where it went.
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
