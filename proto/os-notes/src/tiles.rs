//! The data of the vault tiles: the shell's `{"notes": "recent" | "daily" | "graph"}` source reads it
//! (os-shell datasrc.rs) and the tile specs bind it (os-mcp kits/notes.rs).
//!   recent  {vault, count, notes: [{title, rel, modified, hay}]}   the newest notes; `hay` is the
//!           upper-cased title, path and tags the search field filters on
//!   daily   {rel, date, text, exists, open, done}                  today's Daily/YYYY-MM-DD.md
//!   graph   {count, links, cols, rows, nodes: [[x, y]], lines: [[x, y]], at: {"x,y": rel}}
//!           the link graph on a cols × rows dot grid: a node's cell and its neighbours name it
use crate::{graph, parse, Vault};
use serde_json::{json, Value};

/// Notes the recent tile carries.
pub const RECENT_MAX: usize = 60;

pub fn data(vault: &Vault, source: &Value, today: chrono::NaiveDate) -> Result<Value, String> {
    if !vault.exists() {
        return Ok(json!({ "missing": true, "vault": vault.root.display().to_string(), "count": 0, "notes": [], "nodes": [], "lines": [], "at": {}, "text": "", "rel": crate::daily_rel(today) }));
    }
    match source["notes"].as_str().unwrap_or("") {
        "recent" => Ok(recent(vault)),
        "daily" => daily(vault, today),
        "graph" => {
            let cols = source["cols"].as_u64().unwrap_or(32).clamp(4, 64) as usize;
            let rows = source["rows"].as_u64().unwrap_or(16).clamp(4, 64) as usize;
            Ok(graph_data(vault, cols, rows.min(2048 / cols)))
        }
        other => Err(format!("source.notes: recent, daily or graph, not \"{other}\"")),
    }
}

pub fn recent(vault: &Vault) -> Value {
    let notes = vault.notes();
    let items: Vec<Value> = notes
        .iter()
        .take(RECENT_MAX)
        .map(|n| {
            let text = vault.read(&n.rel).unwrap_or_default();
            let title = parse::title(&n.rel, &text);
            let tags = parse::tags(&text);
            let hay = format!("{} {} {}", title, n.rel, tags.iter().map(|t| format!("#{t}")).collect::<Vec<_>>().join(" ")).to_uppercase();
            json!({ "title": title, "rel": n.rel, "modified": n.modified, "hay": hay })
        })
        .collect();
    json!({ "vault": vault.root.display().to_string(), "count": notes.len(), "notes": items })
}

pub fn daily(vault: &Vault, today: chrono::NaiveDate) -> Result<Value, String> {
    let rel = crate::daily_rel(today);
    let text = vault.read_or_empty(&rel)?;
    let tasks = parse::tasks(&text);
    let done = tasks.iter().filter(|t| t.1).count();
    Ok(json!({
        "rel": rel,
        "date": today.format("%Y-%m-%d").to_string(),
        "text": text,
        "exists": !text.is_empty() || vault.path(&rel).is_ok_and(|p| p.exists()),
        "open": tasks.len() - done,
        "done": done,
    }))
}

pub fn graph_data(vault: &Vault, cols: usize, rows: usize) -> Value {
    let list = vault.notes();
    let texts: Vec<(String, String)> = list.iter().take(crate::NOTES_MAX).map(|n| (n.rel.clone(), vault.read(&n.rel).unwrap_or_default())).collect();
    let g = graph::build(&texts, |t| vault.find(t, &list));
    let cells = graph::layout(&g, cols, rows);
    let mut at = serde_json::Map::new();
    let mut lines: Vec<Value> = Vec::new();
    for (a, b) in &g.edges {
        if let (Some(p), Some(q)) = (cells.get(*a), cells.get(*b)) {
            for (x, y) in graph::line(*p, *q) {
                if !cells.contains(&(x, y)) {
                    lines.push(json!([x, y]));
                }
            }
        }
    }
    // A press near a node opens it: its own cell first, then free neighbours.
    for (i, (x, y)) in cells.iter().enumerate() {
        at.insert(format!("{x},{y}"), json!(g.nodes[i]));
    }
    for (i, (x, y)) in cells.iter().enumerate() {
        for (dx, dy) in [(-1i64, 0i64), (1, 0), (0, -1), (0, 1)] {
            let (nx, ny) = (*x as i64 + dx, *y as i64 + dy);
            if nx >= 0 && ny >= 0 && (nx as usize) < cols && (ny as usize) < rows {
                at.entry(format!("{nx},{ny}")).or_insert_with(|| json!(g.nodes[i]));
            }
        }
    }
    let nodes: Vec<Value> = cells.iter().map(|(x, y)| json!([x, y])).collect();
    json!({ "count": g.nodes.len(), "links": g.edges.len(), "cols": cols, "rows": rows, "nodes": nodes, "lines": lines, "at": at })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testvault::Temp;

    #[test]
    fn the_three_sources() {
        let t = Temp::new(&[("Home.md", "# Home\n[[Garden]] #start"), ("Garden.md", "[[Home]]"), ("Daily/2026-12-05.md", "- [ ] a\n- [x] b\n- [ ] c\n")]);
        let day = chrono::NaiveDate::from_ymd_opt(2026, 12, 5).unwrap();
        let r = data(&t.vault, &json!({ "notes": "recent" }), day).unwrap();
        assert_eq!(r["count"], 3);
        let home = r["notes"].as_array().unwrap().iter().find(|n| n["rel"] == "Home.md").unwrap();
        assert_eq!(home["title"], "Home");
        assert_eq!(home["hay"], "HOME HOME.MD #START");
        let d = data(&t.vault, &json!({ "notes": "daily" }), day).unwrap();
        assert_eq!((d["rel"].as_str(), d["open"].as_u64(), d["done"].as_u64(), d["exists"].as_bool()), (Some("Daily/2026-12-05.md"), Some(2), Some(1), Some(true)));
        let tomorrow = data(&t.vault, &json!({ "notes": "daily" }), day.succ_opt().unwrap()).unwrap();
        assert_eq!((tomorrow["text"].as_str(), tomorrow["exists"].as_bool()), (Some(""), Some(false)));
        let g = data(&t.vault, &json!({ "notes": "graph", "cols": 12, "rows": 8 }), day).unwrap();
        assert_eq!((g["count"].as_u64(), g["links"].as_u64()), (Some(3), Some(1)));
        for n in g["nodes"].as_array().unwrap() {
            let key = format!("{},{}", n[0], n[1]);
            assert!(g["at"][key.as_str()].is_string(), "{key}");
        }
        assert!(data(&t.vault, &json!({ "notes": "other" }), day).is_err());
        let gone = data(&Vault::at(t.dir.join("none")), &json!({ "notes": "recent" }), day).unwrap();
        assert_eq!(gone["missing"], true);
    }
}
