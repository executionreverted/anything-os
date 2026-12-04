//! The desktop layout in the shell (the grid model is os-bento, shared with os-mcp): every tile's cell
//! per workspace (`WsCells`, stored with the layout in .layout.json), the pass that lays out what the
//! active workspace shows from them, the move of a workspace that has no cells yet from the old
//! order-based packer (what each tile asked for there: its size, the user's size and cell, the smaller
//! sizes its content still fits), which variant a tile drawn smaller shows, and `desk.json` in the
//! shell's state folder, the desktop's layout, which os-mcp reads to show the agent a map of the desktop.
use crate::canvas::Canvas;
use crate::desktop::{COLS, GAP};
use crate::Shell;
use os_bento::legacy::Tile;
use os_bento::{Cell, Placed, Size};
use serde_json::{json, Value};
use std::cell::RefCell;
use std::collections::HashMap;
use std::time::SystemTime;

/// Each workspace's tile cells, by workspace name ("" when no workspace is active), then by tile.
pub(crate) type WsCells = HashMap<String, HashMap<String, Cell>>;

/// `"cells"` of .layout.json: {workspace: {tile: [col, row, w, h(, asked w, asked h)]}}.
pub(crate) fn cells_from_json(v: &Value) -> WsCells {
    let mut out = WsCells::new();
    for (ws, tiles) in v.as_object().into_iter().flatten() {
        let tiles = tiles.as_object().into_iter().flatten().filter_map(|(id, c)| {
            let nums: Vec<u64> = c.as_array()?.iter().filter_map(Value::as_u64).collect();
            Some((id.clone(), Cell::decode(&nums)?))
        });
        out.insert(ws.clone(), tiles.collect());
    }
    out
}

pub(crate) fn cells_to_json(cells: &WsCells) -> Value {
    let ws = cells.iter().map(|(ws, tiles)| (ws.clone(), Value::Object(tiles.iter().map(|(id, c)| (id.clone(), json!(c.encode()))).collect())));
    Value::Object(ws.collect())
}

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
    /// The last pass: the workspace, its tiles with the sizes they ask for, its stored cells, and where the
    /// tiles went.
    last: Option<(String, Vec<(String, Size)>, HashMap<String, Cell>, Vec<Placed>)>,
    /// Whether a tile shows whole at a size, per tile: for its view.json version, by (columns, column
    /// width, row height, size).
    whole: RefCell<HashMap<String, (SystemTime, HashMap<(u32, u32, u32, Size), bool>)>>,
    published: Option<Value>,
    /// The size each tile was drawn at in the last frame.
    pub(crate) drawn: HashMap<String, Size>,
}

impl Layout {
    /// The tiles of workspace `ws` on the grid (os_bento::place), and whether the pass ran again.
    fn place(&mut self, ws: &str, tiles: &[(String, Size)], stored: &HashMap<String, Cell>) -> (Vec<Placed>, bool) {
        if let Some((w, t, s, placed)) = &self.last {
            if w == ws && t == tiles && s == stored {
                return (placed.clone(), false);
            }
        }
        let placed = os_bento::place(tiles, stored, COLS);
        self.last = Some((ws.to_string(), tiles.to_vec(), stored.clone(), placed.clone()));
        (placed, true)
    }

    /// The tiles as the last pass placed them (before a drag's preview).
    pub(crate) fn placed(&self) -> &[Placed] {
        self.last.as_ref().map_or(&[], |l| &l.3)
    }
}

/// The body box of a tile of `size` cells, as tile.rs lays it out (padding 20, header and footer 14,
/// two 12 px gaps).
fn body_px((w, h): Size, c: Cells) -> (f32, f32) {
    let (w, h) = (w as f32, h as f32);
    (w * c.col_w + (w - 1.0) * GAP - 40.0, h * c.row_h + (h - 1.0) * GAP - 40.0 - 14.0 - 14.0 - 24.0)
}

/// What the old packer read of one tile; `smaller` gives the smaller sizes it shows well at.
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
    /// What the old packer knew of tiles `ids` (in order) drawn in `cells`.
    fn bento_tiles(&self, ids: &[String], cells: Cells) -> Vec<Tile> {
        ids.iter().map(|id| tile_of(&self.canvas, id, |size| self.smaller_sizes(id, size, cells))).collect()
    }

    /// The smaller sizes a tile still shows well at, largest first (see `shows_whole`).
    fn smaller_sizes(&self, id: &str, size: Size, cells: Cells) -> Vec<Size> {
        os_bento::ladder(size).into_iter().take_while(|s| self.shows_whole(id, *s, cells)).collect()
    }

    /// The tile shows well at `size` as `cells` draws it: it has a variant for that size, or its content
    /// fits without clipping (estimated with the data bound in).
    fn shows_whole(&self, id: &str, size: Size, cells: Cells) -> bool {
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

    /// Scans the artifact folder; tiles new to the desktop join the end of the order (on each workspace
    /// that shows them the layout pass gives them the first free hole that fits).
    pub(crate) fn scan_tiles(&mut self) -> Vec<String> {
        let added = self.canvas.scan();
        let before = self.canvas.order.len();
        for id in &added {
            if !self.canvas.order.contains(id) {
                self.canvas.order.push(id.clone());
            }
        }
        if self.canvas.order.len() != before {
            self.canvas.save_layout();
        }
        added
    }

    /// The workspace whose cells the desktop shows: the active one's name, "" without one.
    fn ws_key(&self) -> String {
        self.ws.current().map(|d| d.name.clone()).unwrap_or_default()
    }

    /// The tiles `shown` (in order) on the active workspace's grid, from its stored cells; tiles the pass
    /// placed anew (in the first free hole, at a changed size, into a narrower grid) are stored. A workspace
    /// without cells yet starts from what the old order-based packer drew for it (`rows` fit the screen).
    pub(crate) fn lay_out(&mut self, shown: &[String], rows: u32) -> Vec<Placed> {
        let ws = self.ws_key();
        if !self.canvas.cells.contains_key(&ws) && !shown.is_empty() {
            let tiles = self.bento_tiles(shown, self.desk.full);
            let drawn = os_bento::legacy::arrange(&tiles, COLS, rows);
            let cells = drawn.iter().zip(&tiles).map(|(p, t)| (p.id.clone(), Cell::of(p, t.size))).collect();
            self.canvas.cells.insert(ws.clone(), cells);
            self.canvas.save_layout();
        }
        let tiles: Vec<(String, Size)> = shown.iter().map(|id| (id.clone(), self.canvas.size_of(id))).collect();
        let none = HashMap::new();
        let stored = self.canvas.cells.get(&ws).unwrap_or(&none);
        let (placed, fresh) = self.desk.layout.place(&ws, &tiles, stored);
        if fresh {
            self.store_cells(&placed);
        }
        placed
    }

    /// Stores the cells of `placed` on the active workspace, each with the size its tile asks for now;
    /// writes the layout when that changed anything.
    pub(crate) fn store_cells(&mut self, placed: &[Placed]) {
        let ws = self.ws_key();
        let mut changed = false;
        for p in placed.iter().filter(|p| !p.id.starts_with('~')) {
            let cell = Cell::of(p, self.canvas.size_of(&p.id));
            let stored = self.canvas.cells.entry(ws.clone()).or_default();
            if stored.get(&p.id) != Some(&cell) {
                stored.insert(p.id.clone(), cell);
                changed = true;
            }
        }
        if changed {
            self.canvas.save_layout();
        }
    }

    /// Tile `id` dropped with its top-left corner on `cell` (os_bento::drop: a tile of its size under it
    /// swaps places, the others it covers move down). False when nothing moved.
    pub(crate) fn drop_tile(&mut self, id: &str, cell: (u32, u32)) -> bool {
        let before = self.desk.layout.placed().to_vec();
        let after = os_bento::drop(&before, id, cell, COLS);
        self.store_cells(&after);
        after != before
    }

    /// Writes desk.json when the desktop's layout changed: the grid, the active workspace and every
    /// tile with the size it asks for and its cell.
    pub(crate) fn publish_layout(&mut self, placed: &[Placed], cols: u32, rows: u32) {
        self.desk.layout.rows = rows;
        let list: Vec<Value> = placed
            .iter()
            .filter(|p| !p.id.starts_with('~'))
            .map(|p| json!({ "id": p.id, "size": os_bento::size_text(self.canvas.size_of(&p.id)), "col": p.col, "row": p.row, "w": p.w, "h": p.h }))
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

