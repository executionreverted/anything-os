//! The desktop as the user sees it, for the agent. The shell writes the layout it draws to desk.json in its
//! state folder (os-shell layout.rs); this reads it, and runs the same os-bento pass to show a change the
//! shell has not drawn yet (a tile just placed or removed).
use crate::paths::shell_state_dir;
use crate::taste;
use os_bento::{Placed, Size, Tile};
use serde_json::Value;

struct Desk {
    cols: u32,
    rows: u32,
    workspace: Option<String>,
    tiles: Vec<Tile>,
    placed: Vec<Placed>,
}

fn size_of(v: &Value) -> Option<Size> {
    v.as_str().and_then(os_bento::parse_size)
}

fn read() -> Option<Desk> {
    let text = std::fs::read_to_string(shell_state_dir().join("desk.json")).ok()?;
    let v: Value = serde_json::from_str(&text).ok()?;
    let num = |x: &Value| x.as_u64().unwrap_or(0) as u32;
    let mut tiles = Vec::new();
    let mut placed = Vec::new();
    for t in v["tiles"].as_array()? {
        let id = t["id"].as_str()?.to_string();
        tiles.push(Tile {
            id: id.clone(),
            size: size_of(&t["size"])?,
            fixed: t["fixed"].as_bool().unwrap_or(false),
            at: t["at"].as_array().map(|a| (num(&a[0]), num(&a[1]))),
            smaller: t["smaller"].as_array().into_iter().flatten().filter_map(size_of).collect(),
            priority: t["priority"].as_i64().unwrap_or(0).clamp(-1, 1) as i8,
            updated: t["updated"].as_u64().unwrap_or(0),
        });
        placed.push(Placed { id, col: num(&t["col"]), row: num(&t["row"]), w: num(&t["w"]), h: num(&t["h"]) });
    }
    Some(Desk { cols: num(&v["cols"]), rows: num(&v["rows"]), workspace: v["workspace"].as_str().map(String::from), tiles, placed })
}

/// What the layout pass reads from a tile's view.json: its size, the smaller sizes it has a variant for or
/// its content fits, and its priority.
fn tile_of(id: &str, view: &Value) -> Option<Tile> {
    let size = size_of(&view["size"])?;
    let smaller = os_bento::ladder(size)
        .into_iter()
        .take_while(|s| {
            let s = os_bento::size_text(*s);
            view["variants"].get(&s).is_some() || taste::fits_tile(&view["spec"], &s)
        })
        .collect();
    let priority = match (view["salience"].as_str(), view["material"].as_str(), view["tone"].as_str()) {
        (Some("ambient"), _, _) => -1,
        (Some("notable"), _, _) | (_, Some("ceramic"), _) | (_, _, Some("inverse")) => 1,
        _ => 0,
    };
    Some(Tile { id: id.to_string(), size, fixed: false, at: None, smaller, priority, updated: view["updated"].as_u64().unwrap_or_else(crate::paths::now_secs) })
}

/// The map of the desktop on screen now, as the shell drew it (None before the shell has drawn one).
pub fn map_now() -> Option<String> {
    let d = read()?;
    Some(os_bento::map(&d.tiles, &d.placed, d.cols, d.rows))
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
            d.tiles.retain(|t| t.id != id);
            let placed = os_bento::arrange(&d.tiles, d.cols, d.rows);
            Some(os_bento::map(&d.tiles, &placed, d.cols, d.rows))
        }
    }
}

/// The map once every tile of `views` is on the desktop the user sees. Tiles of another workspace are left
/// out; None when none of them is on screen or the shell has drawn no layout yet.
pub fn map_after_many(views: &[(&str, &Value)]) -> Option<String> {
    let mut d = read()?;
    let mut shown = 0;
    for (id, view) in views {
        if view["workspace"].as_str().is_some_and(|ws| d.workspace.as_deref() != Some(ws)) {
            continue;
        }
        let Some(tile) = tile_of(id, view) else { continue };
        shown += 1;
        match d.tiles.iter_mut().find(|t| t.id == *id) {
            // An update keeps the tile's place, and a size the user set.
            Some(t) if t.fixed => t.priority = tile.priority,
            Some(t) => *t = Tile { at: t.at, ..tile },
            None => {
                let at = os_bento::place_new(&d.tiles, &tile, d.cols, d.rows);
                d.tiles.insert(at, tile);
            }
        }
    }
    if shown == 0 {
        return None;
    }
    let placed = os_bento::arrange(&d.tiles, d.cols, d.rows);
    Some(os_bento::map(&d.tiles, &placed, d.cols, d.rows))
}
