//! The desktop layout pass in the shell (the packer itself is os-bento, shared with os-mcp): what each
//! tile asks for (its size, the user's size and cell, the smaller sizes its content still fits), where
//! new tiles go, which variant a shrunk tile shows, the docked tile column (`os_bento::dock`), and
//! `desk.json` in the shell's state folder, the full desktop's layout, which os-mcp reads to show the
//! agent a map of the desktop. Docking is a view: it never changes the order, sizes or cells the user
//! set (`.layout.json`), and desk.json keeps describing the full desktop while tiles are docked.
use crate::canvas::Canvas;
use crate::desktop::GAP;
use crate::Shell;
use os_bento::{Docked, Form, Placed, Size, Tile};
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
    docked: RefCell<Option<(Vec<Tile>, Cells, u32, bool, Docked)>>,
    ghost: Option<(Vec<Tile>, Size, u32, u32, usize)>,
    /// Whether a tile shows whole at a size, per tile: for its view.json version, by (columns, column
    /// width, row height, size). Both the full desktop's cells and the docked column's are kept.
    whole: RefCell<HashMap<String, (SystemTime, HashMap<(u32, u32, u32, Size), bool>)>>,
    published: Option<Value>,
    /// What each tile was drawn as at the last frame: its size in grid rows and its form.
    pub(crate) drawn: HashMap<String, (Size, Form)>,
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

    /// The docked column's pass (os_bento::dock) in `cells`, rerun only when what it reads changes.
    pub fn dock(&self, tiles: &[Tile], cells: Cells, rows: u32, open: bool, whole: impl Fn(&Tile, Size) -> bool) -> Docked {
        if let Some((t, c, r, o, d)) = self.docked.borrow().as_ref() {
            if t == tiles && *c == cells && *r == rows && *o == open {
                return d.clone();
            }
        }
        let d = os_bento::dock(tiles, cells.cols, rows, open, whole);
        *self.docked.borrow_mut() = Some((tiles.to_vec(), cells, rows, open, d.clone()));
        d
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

    /// The cell a tile has on the full desktop in the last pass.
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

/// What the layout pass reads of one tile; `smaller` gives the smaller sizes it shows well at. Docked, the
/// sizes and cells the user set (the full desktop's) do not hold and every tile may step down.
fn tile_of(canvas: &Canvas, id: &str, docked: bool, smaller: impl FnOnce(Size) -> Vec<Size>) -> Tile {
    let fixed = !docked && canvas.user_sizes.contains_key(id);
    let size = canvas.size_of(id);
    let view = canvas.views.get(id);
    Tile {
        id: id.to_string(),
        size,
        fixed,
        at: if docked { None } else { canvas.pins.get(id).copied() },
        smaller: if fixed { Vec::new() } else { smaller(size) },
        priority: view.map_or(0, |v| v.priority),
        updated: view.and_then(|v| v.modified.duration_since(SystemTime::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs()),
    }
}

impl Shell {
    /// What the layout pass knows of tiles `ids` (in order) drawn in `cells`. Docked (`docked`), sizes and
    /// cells the user set do not hold: they belong to the full desktop, and every tile may step down.
    pub(crate) fn bento_tiles(&self, ids: &[String], cells: Cells, docked: bool) -> Vec<Tile> {
        ids.iter().map(|id| tile_of(&self.canvas, id, docked, |size| self.smaller_sizes(id, size, cells))).collect()
    }

    /// The smaller sizes a tile still shows well at, largest first (see `shows_whole`).
    fn smaller_sizes(&self, id: &str, size: Size, cells: Cells) -> Vec<Size> {
        os_bento::ladder(size).into_iter().take_while(|s| self.shows_whole(id, *s, cells)).collect()
    }

    /// The tile shows well at `size` as `cells` draws it (a workspace's narrow tile column narrows sizes
    /// wider than it): it has a variant for that size, or its content fits without clipping (estimated
    /// with the data bound in).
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
        let shows = view.variants.iter().any(|(v, _)| *v == drawn) || {
            let (bw, bh) = body_px(drawn, cells);
            !crate::canvas::estimate(&self.bound_spec(id), bw, true).clipped(bh)
        };
        entry.1.insert(key, shows);
        shows
    }

    /// The tile's spec as drawn in its grid cell: the variant for the size the layout gave it, if the
    /// tile has one, with live data and the clock bound in.
    pub(crate) fn bound_tile_spec(&self, id: &str) -> Value {
        let Some(view) = self.canvas.views.get(id) else { return Value::Null };
        let drawn = self.desk.layout.drawn.get(id).filter(|d| d.1 == Form::Full).map(|d| d.0);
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
        // Where it goes on the full desktop (also while the tiles are docked).
        let shown = self.ws_shown(&self.canvas.order);
        let full = self.desk.full;
        let tiles = self.bento_tiles(&shown, full, false);
        let new = self.bento_tiles(&[id.to_string()], full, false).remove(0);
        let at = os_bento::place_new(&tiles, &new, full.cols, self.desk.layout.rows);
        let pos = |x: &String| self.canvas.order.iter().position(|o| o == x);
        match shown.get(at) {
            Some(next) => pos(next).unwrap_or(0),
            None => shown.last().and_then(pos).map_or(0, |i| i + 1),
        }
    }

    /// Writes desk.json when the full desktop's layout changed: the grid, the active workspace and every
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Docking and spreading out again only change what is drawn: `.layout.json` (the user's order, sizes
    /// and cells) is not written, and the full desktop's layout comes back exactly.
    #[test]
    fn docking_round_trip_leaves_the_layout_file_alone() {
        let dir = std::env::temp_dir().join(format!("os-shell-dock-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for (id, size) in [("music", "3x2"), ("hn", "3x2"), ("todo", "2x2"), ("system", "2x1")] {
            std::fs::create_dir_all(dir.join(id)).unwrap();
            let view = json!({ "title": id, "size": size, "spec": { "type": "Text", "props": { "text": id } } });
            std::fs::write(dir.join(id).join("view.json"), view.to_string()).unwrap();
        }
        let file = dir.join(".layout.json");
        let saved = r#"{"order":["todo","music","hn","system"],"sizes":{"music":"1x2","hn":"3x2"},"at":{"system":[4,0]}}"#;
        std::fs::write(&file, saved).unwrap();
        let mut canvas = Canvas::new(dir.clone());
        canvas.scan();
        let ids = canvas.order.clone();
        let mut layout = Layout::default();
        let full = |canvas: &Canvas| ids.iter().map(|id| tile_of(canvas, id, false, |s| os_bento::ladder(s))).collect::<Vec<Tile>>();
        let before = layout.arrange(&full(&canvas), 6, 4);
        let cells_before: Vec<_> = ids.iter().map(|id| layout.cell(id)).collect();

        let docked: Vec<Tile> = ids.iter().map(|id| tile_of(&canvas, id, true, |s| os_bento::ladder(s))).collect();
        assert!(docked.iter().all(|t| !t.fixed && t.at.is_none()), "docked, the user's sizes and cells do not hold");
        let column = layout.dock(&docked, Cells { cols: 2, col_w: 275.0, row_h: 207.5 }, 4, false, |_, _| true);
        assert!(column.placed.iter().all(|(p, _)| p.row + p.h <= 4 * os_bento::UNITS));
        assert_eq!(cells_before, ids.iter().map(|id| layout.cell(id)).collect::<Vec<_>>(), "pins come from the full desktop");

        canvas.scan_soon();
        canvas.scan();
        assert_eq!(layout.arrange(&full(&canvas), 6, 4), before, "the full layout comes back exactly");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), saved, ".layout.json is byte-identical");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
