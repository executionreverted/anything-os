//! The desktop as the user sees it, for the agent. The shell writes the layout it draws to desk.json in its
//! state folder (os-shell layout.rs): the workspace on screen and each tile's size and cell. Every tile's
//! stored cell per workspace is in ~/artifacts/.layout.json (`cells`); this lays the desktop out the way the
//! shell does (os_bento::place) to show a change it has not drawn yet, and puts a tile on the cell the agent
//! asked for (`put`).
use crate::artifact::layout_path;
use crate::fsops::{read_json, write_json};
use crate::paths::shell_state_dir;
use os_bento::{Cell, Placed, Size};
use serde_json::{json, Value};
use std::collections::HashMap;

struct Desk {
    cols: u32,
    rows: u32,
    workspace: Option<String>,
    /// The tiles on screen and the sizes they ask for, in the desktop order.
    tiles: Vec<(String, Size)>,
    /// Their stored cells (as drawn when .layout.json has none for the workspace yet).
    stored: HashMap<String, Cell>,
}

fn size_of(v: &Value) -> Option<Size> {
    v.as_str().and_then(os_bento::parse_size)
}

/// The workspace's key in `cells`: its name, "" for the global desktop.
fn key(ws: Option<&str>) -> String {
    ws.unwrap_or_default().to_string()
}

/// The cells .layout.json stores for workspace `ws`.
fn stored_cells(layout: &Value, ws: &str) -> Option<HashMap<String, Cell>> {
    let tiles = layout["cells"].get(ws)?.as_object()?;
    Some(
        tiles
            .iter()
            .filter_map(|(id, c)| {
                let nums: Vec<u64> = c.as_array()?.iter().filter_map(Value::as_u64).collect();
                Some((id.clone(), Cell::decode(&nums)?))
            })
            .collect(),
    )
}

fn read() -> Option<Desk> {
    let text = std::fs::read_to_string(shell_state_dir().join("desk.json")).ok()?;
    let v: Value = serde_json::from_str(&text).ok()?;
    let num = |x: &Value| x.as_u64().unwrap_or(0) as u32;
    let workspace = v["workspace"].as_str().map(String::from);
    let mut tiles = Vec::new();
    let mut drawn = HashMap::new();
    for t in v["tiles"].as_array()? {
        let id = t["id"].as_str()?.to_string();
        let size = size_of(&t["size"])?;
        let p = Placed::new(&id, (num(&t["col"]), num(&t["row"])), (num(&t["w"]).max(1), num(&t["h"]).max(1)));
        drawn.insert(id.clone(), Cell::of(&p, size));
        tiles.push((id, size));
    }
    let layout = read_json(&layout_path()).unwrap_or(Value::Null);
    let stored = stored_cells(&layout, &key(workspace.as_deref())).unwrap_or(drawn);
    Some(Desk { cols: num(&v["cols"]).max(1), rows: num(&v["rows"]), workspace, tiles, stored })
}

fn map_of(d: &Desk) -> String {
    os_bento::map(&os_bento::place(&d.tiles, &d.stored, d.cols), d.cols, d.rows)
}

/// The map of the desktop on screen now, as the shell draws it (None before the shell has drawn one).
pub fn map_now() -> Option<String> {
    read().map(|d| map_of(&d))
}

/// The workspace the shell shows now (None: the global desktop, or no layout drawn yet).
pub fn on_screen_workspace() -> Option<String> {
    read()?.workspace
}

/// The map once tile `id` is put on the desktop (`Some(view)`) or removed (`None`). None when the shell has
/// drawn no layout yet or the tile belongs to a workspace that is not on screen.
pub fn map_after(id: &str, view: Option<&Value>) -> Option<String> {
    match view {
        Some(view) => map_after_many(&[(id, view)]),
        None => {
            let mut d = read()?;
            d.tiles.retain(|(t, _)| t != id);
            Some(map_of(&d))
        }
    }
}

/// The map once every tile of `views` is on the desktop the user sees: a new tile in the first free hole
/// that fits (or on its stored cell), a tile that changed size grown from its corner. Tiles of another
/// workspace are left out; None when none of them is on screen or the shell has drawn no layout yet.
pub fn map_after_many(views: &[(&str, &Value)]) -> Option<String> {
    let mut d = read()?;
    let user_sizes = read_json(&layout_path()).map(|l| l["sizes"].clone()).unwrap_or(Value::Null);
    let mut shown = 0;
    for (id, view) in views {
        if view["workspace"].as_str().is_some_and(|ws| ws != "all" && d.workspace.as_deref() != Some(ws)) {
            continue;
        }
        let Some(size) = size_of(&user_sizes[*id]).or_else(|| size_of(&view["size"])) else { continue };
        shown += 1;
        match d.tiles.iter_mut().find(|(t, _)| t == id) {
            Some(t) => t.1 = size,
            None => d.tiles.push((id.to_string(), size)),
        }
    }
    (shown > 0).then(|| map_of(&d))
}

/// A tool's `cell` argument: [col, row] on the grid, from the top-left.
pub fn parse_cell(cell: &Value) -> Result<(u32, u32), String> {
    let at = cell.as_array().filter(|a| a.len() == 2).and_then(|a| Some((a[0].as_u64()?, a[1].as_u64()?)));
    match at.filter(|(c, r)| *c < os_bento::COLS as u64 && *r < 100) {
        Some((c, r)) => Ok((c as u32, r as u32)),
        None => Err(format!("cell is [col, row]: col 0-{}, row 0-99", os_bento::COLS - 1)),
    }
}

/// Puts tile `id` (its view as written) on `(col, row)` of the workspace it shows on: its own, else the one
/// on screen. The tiles it covers there move down. Returns a note for the result.
pub fn put(id: &str, view: &Value, (col, row): (u32, u32)) -> Result<String, String> {
    let desk = read();
    let ws = match view["workspace"].as_str().filter(|w| *w != "all") {
        Some(w) => Some(w.to_string()),
        None => desk.as_ref().and_then(|d| d.workspace.clone()),
    };
    let ws_key = key(ws.as_deref());
    let path = layout_path();
    let mut layout = read_json(&path).unwrap_or_else(|| json!({}));
    let stored = match stored_cells(&layout, &ws_key) {
        Some(s) => s,
        // The shell stores a workspace's cells the first time it draws it: until then, what it drew. A
        // workspace never drawn starts with this cell (a fresh Home's starter is laid out so); its other
        // tiles take the first free holes when it is drawn.
        None => match desk.filter(|d| d.workspace == ws) {
            Some(d) => d.stored,
            None => HashMap::new(),
        },
    };
    let size = size_of(&layout["sizes"][id]).or_else(|| size_of(&view["size"])).unwrap_or((2, 1));
    let mut placed: Vec<Placed> = stored.iter().map(|(t, c)| Placed::new(t, (c.col, c.row), (c.w, c.h))).collect();
    placed.sort_by(|a, b| a.id.cmp(&b.id));
    let placed = os_bento::insert(&placed, Placed::new(id, (col, row), size), os_bento::COLS);
    let cells: serde_json::Map<String, Value> = placed
        .iter()
        .map(|p| {
            let asked = if p.id == id { size } else { stored[&p.id].asked };
            (p.id.clone(), json!(Cell::of(p, asked).encode()))
        })
        .collect();
    if !layout["cells"].is_object() {
        layout["cells"] = json!({});
    }
    layout["cells"][&ws_key] = Value::Object(cells);
    write_json(&path, &layout)?;
    let me = placed.iter().find(|p| p.id == id).map_or((col, row), Placed::cell);
    Ok(format!("Placed at [{}, {}]; tiles it covered moved down.", me.0, me.1))
}
