//! Moving a tile to another workspace: drag a tile (in edit mode, or by pressing it and moving past the
//! drag threshold outside it) up onto a workspace's cartridge in the top bar and let go, or drag its
//! block in the workspace overview onto another workspace's card. The tile becomes that workspace's (its
//! view.json `workspace` field), keeps its size and takes the first free cell on that workspace's board;
//! a short notice says where it went and offers Undo. The move is also an event of the tile history of
//! the workspace it left (tilehist.rs), so Ctrl+Z there undoes it too; either undo settles both.
//!
//! The bar is its own layer surface over the desktop's, but the drag never has to cross over to it: the
//! desktop surface covers the whole screen, bar strip included, and the compositor keeps sending the
//! pointer to the surface the button went down on until it is let go. So the desktop follows the pointer
//! into the strip and hit-tests the cartridges itself, against the seats the bar measured as it laid
//! them out (`TabRects`, shared with the bar's `Tabs`); the bar lights the target from the shell's state
//! (`Desktop::ws_drop`), as it does for a window dragged there (bar/wsdrop.rs).
//!
//! A target is a defined workspace that has a tile board (not an app workspace, not a temporary `#N`
//! one, which has no definition and only shows the global desktop), other than the one on screen and
//! the one the tile already belongs to.
use crate::layout::WsCells;
use crate::workspaces::{NoticeKind, WsDef};
use crate::Shell;
use os_bento::{Cell, Placed, Size};
use serde_json::Value;
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;

/// Each cartridge's seat as the bar last laid it out: workspace number -> (left, width), window px.
pub(crate) type TabRects = Rc<RefCell<HashMap<i64, (f32, f32)>>>;

/// How long the notice of a move stays.
const NOTICE_SECS: f32 = 6.0;

/// The workspace a tile owned by `owner` (None: a global tile) can be moved to at cartridge `index`,
/// with workspace `active` on screen.
pub(crate) fn target<'a>(defs: &'a [WsDef], index: i64, active: Option<i64>, owner: Option<&str>) -> Option<&'a WsDef> {
    let def = defs.iter().find(|d| d.index == index)?;
    let shows_tiles = crate::wstype::shows_tiles(Some(def));
    (shows_tiles && active != Some(index) && owner != Some(def.name.as_str())).then_some(def)
}

/// Where a tile of `size` lands on a board: the first free cell among the tiles that board shows
/// (`shown`; stored cells of tiles it no longer shows do not hold a place).
pub(crate) fn landing(board: Option<&HashMap<String, Cell>>, shown: &[String], id: &str, size: Size) -> Cell {
    let placed: Vec<Placed> = board
        .into_iter()
        .flatten()
        .filter(|(t, _)| t.as_str() != id && shown.contains(t))
        .map(|(t, c)| Placed::new(t, (c.col, c.row), (c.w, c.h)))
        .collect();
    let p = Placed::new(id, os_bento::first_free(&placed, size, crate::desktop::COLS), size);
    Cell::of(&p, size)
}

/// What a move changed, enough to undo it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Moved {
    pub tile: String,
    /// The boards (cells keys) it left and went to.
    pub from: String,
    pub to: String,
    /// Its `workspace` field before (None: none, the id or the global desktop decided).
    pub field: Option<String>,
    /// Its cell on the board it left, and what the board it went to had stored for it before.
    pub from_cell: Option<Cell>,
    pub to_cell: Option<Cell>,
    /// Where it landed on the board it went to (a redo puts it there again).
    pub landed: Cell,
}

impl Moved {
    pub(crate) fn to_json(&self) -> Value {
        let cell = |c: &Option<Cell>| c.as_ref().map_or(Value::Null, |c| serde_json::json!(c.encode()));
        serde_json::json!({
            "tile": self.tile, "from": self.from, "to": self.to, "field": self.field,
            "from_cell": cell(&self.from_cell), "to_cell": cell(&self.to_cell), "landed": self.landed.encode(),
        })
    }

    pub(crate) fn from_json(v: &Value) -> Option<Self> {
        let cell = |v: &Value| {
            let nums: Vec<u64> = v.as_array()?.iter().filter_map(Value::as_u64).collect();
            Cell::decode(&nums)
        };
        Some(Moved {
            tile: v["tile"].as_str()?.to_string(),
            from: v["from"].as_str()?.to_string(),
            to: v["to"].as_str()?.to_string(),
            field: v["field"].as_str().map(String::from),
            from_cell: cell(&v["from_cell"]),
            to_cell: cell(&v["to_cell"]),
            landed: cell(&v["landed"])?,
        })
    }
}

/// The tile's cells after a move from board `from` to board `to`, where it lands on `landed`. Returns
/// (its cell on `from`, what `to` had for it), both taken out or replaced.
pub(crate) fn move_cells(cells: &mut WsCells, id: &str, from: &str, to: &str, landed: Cell) -> (Option<Cell>, Option<Cell>) {
    let from_cell = cells.get_mut(from).and_then(|b| b.remove(id));
    let to_cell = cells.entry(to.to_string()).or_default().insert(id.to_string(), landed);
    (from_cell, to_cell)
}

/// Puts the cells back as they were before `m`.
pub(crate) fn unmove_cells(cells: &mut WsCells, m: &Moved) {
    if let Some(b) = cells.get_mut(&m.to) {
        match m.to_cell {
            Some(c) => b.insert(m.tile.clone(), c),
            None => b.remove(&m.tile),
        };
    }
    if let Some(c) = m.from_cell {
        cells.entry(m.from.clone()).or_default().insert(m.tile.clone(), c);
    }
}

/// A tile's view.json with its `workspace` field set (None: removed).
pub(crate) fn with_field(mut view: Value, ws: Option<&str>) -> Value {
    if let Some(o) = view.as_object_mut() {
        match ws {
            Some(w) => {
                o.insert("workspace".into(), Value::String(w.to_string()));
            }
            None => {
                o.remove("workspace");
            }
        }
    }
    view
}

/// Writes the `workspace` field of the tile in folder `dir` (atomically; the rest of view.json as it is).
pub(crate) fn write_field(dir: &Path, ws: Option<&str>) -> Result<(), String> {
    let path = dir.join("view.json");
    let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let view: Value = serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    if !view.is_object() {
        return Err(format!("{}: not an object", path.display()));
    }
    let out = with_field(view, ws);
    crate::statefile::write_atomic(&path, out.to_string().as_bytes()).map_err(|e| format!("{}: {e}", path.display()))
}

/// The card under `at` among the overview's `cards` (one per workspace number in `ids`, in order) that
/// a block dragged from card `from` would drop on: none over the card it came from or between cards.
pub(crate) fn card_at(cards: &[(f32, f32, f32, f32)], ids: &[i64], at: (f32, f32), from: i64) -> Option<i64> {
    let (x, y) = at;
    let i = cards.iter().position(|&(cx, cy, cw, ch)| x >= cx && x < cx + cw && y >= cy && y < cy + ch)?;
    ids.get(i).copied().filter(|to| *to != from)
}

impl Shell {
    /// The workspace number a tile held at `at` (desktop px) would move to: a target cartridge under it.
    pub(crate) fn tile_ws_target(&self, id: &str, at: (f32, f32)) -> Option<i64> {
        if id.starts_with('~') {
            return None;
        }
        let index = crate::bar::wsdrop::tab_at(&self.desk.bar_tabs.borrow(), at)?;
        target(&self.ws.defs, index, self.ws.active.id, self.tile_ws(id).as_deref()).map(|d| d.index)
    }

    /// Moves tile `id` from the workspace on screen to the workspace numbered `index` (see the module
    /// comment). False when it is not a target or its view.json could not be written (nothing changes then).
    pub(crate) fn move_tile_to_ws(&mut self, id: &str, index: i64) -> bool {
        let (from, key) = (self.ws.active.id, self.ws_key());
        self.move_tile_from(id, from, key, index)
    }

    /// The cells key of workspace number `index`: its definition's name ("" for one without, which shows
    /// the global desktop, as `ws_key`).
    pub(crate) fn cells_key(&self, index: i64) -> String {
        self.ws.defs.iter().find(|d| d.index == index).map(|d| d.name.clone()).unwrap_or_default()
    }

    /// Moves tile `id` off the board of workspace `from` (its number; `from_key` its cells key) to the
    /// workspace numbered `index`: from the desktop (the workspace on screen) or the overview (any card).
    pub(crate) fn move_tile_from(&mut self, id: &str, from_ws: Option<i64>, from: String, index: i64) -> bool {
        if id.starts_with('~') {
            return false;
        }
        let owner = self.tile_ws(id);
        let Some(def) = target(&self.ws.defs, index, from_ws, owner.as_deref()).cloned() else { return false };
        let field = self.canvas.views.get(id).and_then(|v| v.workspace.clone());
        if let Err(e) = self.canvas.set_workspace(id, Some(&def.name)) {
            log::warn!("[tilews] {id} to {}: {e}", def.name);
            return false;
        }
        let order = self.canvas.order.clone();
        let shown = self.shown_on(&order, Some(index));
        let landed = landing(self.canvas.cells.get(&def.name), &shown, id, self.canvas.size_of(id));
        let (from_cell, to_cell) = move_cells(&mut self.canvas.cells, id, &from, &def.name, landed);
        self.canvas.save_layout();
        if self.desk.selected.as_deref() == Some(id) {
            self.desk.selected = None;
        }
        if self.desk.last_tile.as_deref() == Some(id) {
            self.desk.last_tile = None;
        }
        let moved = Moved { tile: id.to_string(), from, to: def.name.clone(), field, from_cell, to_cell, landed };
        log::info!("[tilews] {id} moved to {}", def.name);
        self.hist_ws_moved(&moved);
        self.ws.notify(NoticeKind::TileMoved(moved), Some(def.name), Some(NOTICE_SECS));
        true
    }

    /// Undo on a move's notice: the tile goes back to the workspace and the cell it came from, through the
    /// tile history of the workspace it left when the move is there (so Ctrl+Z does not undo it again).
    pub(crate) fn undo_tile_move(&mut self, notice: u64, m: &Moved) {
        self.ws.dismiss(notice);
        if let Some(seq) = self.hist_ws_event(m) {
            self.hist_undo(&m.from.clone(), Some(seq));
            return;
        }
        if let Err(e) = self.unmove_tile(m) {
            log::warn!("[tilews] undo {}: {e}", m.tile);
        }
    }

    /// Puts a moved tile back: its `workspace` field and the cells of both boards as before the move.
    pub(crate) fn unmove_tile(&mut self, m: &Moved) -> Result<(), String> {
        self.canvas.set_workspace(&m.tile, m.field.as_deref())?;
        unmove_cells(&mut self.canvas.cells, m);
        self.canvas.save_layout();
        self.dismiss_tile_moved(&m.tile);
        Ok(())
    }

    /// Makes a move again (a redo): the tile is the other workspace's, on the cell it landed on.
    pub(crate) fn remove_tile_again(&mut self, m: &Moved) -> Result<(), String> {
        self.canvas.set_workspace(&m.tile, Some(&m.to))?;
        move_cells(&mut self.canvas.cells, &m.tile, &m.from, &m.to, m.landed);
        self.canvas.save_layout();
        if self.desk.selected.as_deref() == Some(m.tile.as_str()) {
            self.desk.selected = None;
        }
        Ok(())
    }

    /// A move of tile `id` was undone: its notice (and its Undo key) goes.
    fn dismiss_tile_moved(&mut self, id: &str) {
        let ids: Vec<u64> = self.ws.notices.iter().filter(|n| matches!(&n.kind, NoticeKind::TileMoved(m) if m.tile == id)).map(|n| n.id).collect();
        for n in ids {
            self.ws.dismiss(n);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bar::wsdrop::tab_at;
    use crate::topbar::BAR_H;
    use crate::wstype::WsType;

    fn def(name: &str, index: i64, kind: WsType) -> WsDef {
        WsDef {
            name: name.into(),
            index,
            label_en: name.into(),
            label_tr: name.into(),
            icon: String::new(),
            hue: None,
            kind,
            show_global: false,
            pinned: Vec::new(),
            mode: "tiled".into(),
            policy: "agent".into(),
            compose_hint: 0,
            brief: String::new(),
            apps: Vec::new(),
            agent: String::new(),
        }
    }

    fn defs() -> Vec<WsDef> {
        vec![def("work", 1, WsType::Tiles), def("focus", 2, WsType::Tiles), def("music", 3, WsType::Apps)]
    }

    fn cell(col: u32, row: u32, (w, h): Size) -> Cell {
        Cell { col, row, w, h, asked: (w, h) }
    }

    fn ids(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_tile_held_over_a_cartridge_hits_it_only_inside_the_strip() {
        // Seats as the bar measured them: Home, Focus, Music, and a temporary #5.
        let tabs: HashMap<i64, (f32, f32)> = [(1, (190.0, 70.0)), (2, (262.0, 30.0)), (3, (294.0, 30.0)), (5, (326.0, 30.0))].into();
        let d = defs();
        let hit = |at: (f32, f32)| tab_at(&tabs, at).and_then(|i| target(&d, i, Some(1), None)).map(|d| d.index);
        assert_eq!(hit((270.0, 20.0)), Some(2), "Focus, from Home");
        assert_eq!(hit((270.0, BAR_H + 4.0)), None, "below the strip: the grid, not the bar");
        assert_eq!(hit((200.0, 20.0)), None, "the workspace on screen is no target");
        assert_eq!(hit((300.0, 20.0)), None, "an app workspace has no tile board");
        assert_eq!(hit((330.0, 20.0)), None, "a temporary workspace has no definition, so no board");
        assert_eq!(hit((50.0, 20.0)), None, "the strip outside the cartridges");
    }

    #[test]
    fn a_tile_is_never_moved_to_where_it_already_belongs() {
        let d = defs();
        assert!(target(&d, 2, Some(1), Some("focus")).is_none(), "already Focus's (shown there pinned or not)");
        assert_eq!(target(&d, 2, Some(1), Some("work")).map(|d| d.name.as_str()), Some("focus"));
        assert_eq!(target(&d, 1, None, None).map(|d| d.name.as_str()), Some("work"), "from a plain workspace, a global tile goes to Home");
        assert!(target(&d, 9, Some(1), None).is_none(), "no such workspace");
    }

    #[test]
    fn a_moved_tile_takes_the_first_free_cell_at_its_own_size() {
        // Focus's board: a 2x1 at the start of row 0 and a 2x2 at columns 3-4; a stale cell of a tile
        // Focus no longer shows sits at column 2 and holds nothing.
        let board: HashMap<String, Cell> =
            [("a".to_string(), cell(0, 0, (2, 1))), ("b".to_string(), cell(3, 0, (2, 2))), ("gone".to_string(), cell(2, 0, (1, 1)))].into();
        let shown = ids(&["a", "b"]);
        let c = landing(Some(&board), &shown, "t", (1, 1));
        assert_eq!((c.col, c.row, c.w, c.h, c.asked), (2, 0, 1, 1, (1, 1)));
        // A 2x1 does not fit beside them in row 0 (column 2 then 3 is taken), so it goes to row 1.
        let c = landing(Some(&board), &shown, "t", (2, 1));
        assert_eq!((c.col, c.row, c.w, c.h), (0, 1, 2, 1));
        // A board never laid out yet: the very first cell.
        let c = landing(None, &[], "t", (4, 2));
        assert_eq!((c.col, c.row, c.w, c.h), (0, 0, 4, 2));
    }

    #[test]
    fn a_move_takes_the_tile_off_one_board_onto_the_other_and_undo_puts_it_back() {
        let mut cells: WsCells = HashMap::new();
        cells.insert("work".into(), [("t".to_string(), cell(1, 2, (2, 1))), ("x".to_string(), cell(0, 0, (1, 1)))].into());
        cells.insert("focus".into(), [("y".to_string(), cell(0, 0, (2, 1)))].into());
        let before = cells.clone();
        let landed = landing(cells.get("focus"), &ids(&["y"]), "t", (2, 1));
        let (from_cell, to_cell) = move_cells(&mut cells, "t", "work", "focus", landed);
        assert_eq!(from_cell, Some(cell(1, 2, (2, 1))));
        assert_eq!(to_cell, None);
        assert!(!cells["work"].contains_key("t"), "off Home's board");
        assert_eq!(cells["work"]["x"], cell(0, 0, (1, 1)), "the others stay");
        assert_eq!(cells["focus"]["t"], cell(2, 0, (2, 1)), "beside y, at its size");
        let m = Moved { tile: "t".into(), from: "work".into(), to: "focus".into(), field: None, from_cell, to_cell, landed };
        let after = cells.clone();
        unmove_cells(&mut cells, &m);
        assert_eq!(cells, before);
        // A redo puts it where it landed, and the record survives the journal's JSON.
        move_cells(&mut cells, "t", &m.from, &m.to, m.landed);
        assert_eq!(cells, after);
        assert_eq!(Moved::from_json(&m.to_json()), Some(m));
    }

    #[test]
    fn a_block_dropped_in_the_overview_goes_to_the_card_under_it() {
        let cards = [(0.0, 0.0, 100.0, 80.0), (116.0, 0.0, 100.0, 80.0), (232.0, 0.0, 100.0, 80.0)];
        let ids = [1, 2, 5];
        assert_eq!(card_at(&cards, &ids, (150.0, 40.0), 1), Some(2));
        assert_eq!(card_at(&cards, &ids, (300.0, 79.0), 1), Some(5));
        assert_eq!(card_at(&cards, &ids, (50.0, 40.0), 1), None, "its own card");
        assert_eq!(card_at(&cards, &ids, (108.0, 40.0), 1), None, "between cards");
        assert_eq!(card_at(&cards, &ids, (150.0, 90.0), 1), None, "under the cards");
    }

    #[test]
    fn the_workspace_field_is_set_and_cleared_keeping_the_rest() {
        let view = serde_json::json!({ "id": "t", "title": "T", "size": "2x1", "spec": { "type": "Text" } });
        let moved = with_field(view.clone(), Some("focus"));
        assert_eq!(moved["workspace"], "focus");
        assert_eq!(moved["spec"], view["spec"]);
        assert_eq!(with_field(moved, None), view, "undo of a global tile removes the field again");

        let dir = std::env::temp_dir().join(format!("tilews-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("view.json"), view.to_string()).unwrap();
        write_field(&dir, Some("focus")).unwrap();
        let back: Value = serde_json::from_str(&std::fs::read_to_string(dir.join("view.json")).unwrap()).unwrap();
        assert_eq!(back["workspace"], "focus");
        assert_eq!(back["title"], "T");
        assert!(write_field(&dir.join("missing"), Some("focus")).is_err(), "no tile there: nothing written");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
