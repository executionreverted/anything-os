//! The second brain's tiles: the user's notes vault (os-notes; ~/Notes or the vault Obsidian has open)
//! on the desktop. Each reads the shell's `{"notes": ...}` source and writes the Markdown files
//! themselves, so Obsidian sees every change:
//!   notesrecent  the newest notes, a search field (the bigger sizes) and a press opens one in the note
//!                view (`{"note": path}`)
//!   notesdaily   today's Daily/YYYY-MM-DD.md as a page: the shell keeps state.note and the file in step
//!                (its task boxes tick the file, one character), and a field adds a line to it (the
//!                strip is the page alone)
//!   notesgraph   the vault's link graph in dots; a press on a note's dot opens it
use super::{col, el, Cx, Kit};
use serde_json::{json, Value};

pub const KITS: &[Kit] = &[
    Kit { id: "notesrecent", about: "the newest notes of the user's vault, searchable; a press opens one", params: &[], sizes: &["2x2", "2x1"], build: recent },
    Kit { id: "notesdaily", about: "today's daily note of the vault: tasks tick in the file, a field adds a line", params: &[], sizes: &["2x2", "2x1", "3x2"], build: daily },
    Kit { id: "notesgraph", about: "the vault's link graph in dots; a press opens a note", params: &[], sizes: &["2x2", "2x1", "4x2"], build: graph },
];

/// The notes the search field leaves: those whose title, path or tags hold what was typed.
const FOUND: &str = "filter(data.notes, n => includes(n.hay, upper(state.q || '')))";

fn recent(cx: &Cx) -> Result<Value, String> {
    let open = json!({ "note": format!("={FOUND}[state.pick].rel") });
    let list = |items: String| el("List", json!({ "key": "notes", "icon": "file-text", "items": items, "tap": "pick", "do": open, "empty": cx.t("No notes yet", "Henüz not yok") }));
    let spec = if cx.rows() == 1 {
        // The rows a strip holds; a press opens the same row of data.notes.
        list("{{= slice(map(data.notes, n => n.title), 0, 2)}}".into())
    } else {
        let search = el("Input", json!({ "key": "q", "placeholder": cx.t("Search notes", "Notlarda ara") }));
        col(vec![search, list(format!("{{{{= map({FOUND}, n => n.title)}}}}"))])
    };
    Ok(json!({ "title": cx.t("Notes", "Notlar"), "spec": spec, "source": { "notes": "recent", "every": 60 }, "state": { "q": "", "pick": 0 } }))
}

/// Adds the typed line to the note: on a line of its own, a list item unless it starts one itself.
fn append_line() -> Value {
    json!([
        { "set": { "note": "=state.add ? (state.note || '') + (state.note && slice(state.note, -1) != '\n' ? '\n' : '') + (includes(['-', '*', '+', '#', '>'], slice(state.add, 0, 1)) ? state.add : '- ' + state.add) : state.note" } },
        { "clear": "add" }
    ])
}

fn daily(cx: &Cx) -> Result<Value, String> {
    let add = el("Input", json!({ "key": "add", "placeholder": cx.t("Add to today", "Bugüne ekle"), "do": append_line() }));
    let page = el("Input", json!({ "key": "note", "multiline": true, "markdown": true, "page": true, "autosave": true, "placeholder": cx.t("Nothing written today", "Bugün henüz bir şey yok") }));
    // The strip is the page itself, written and ticked in place; a taller tile adds the line field.
    let spec = if cx.rows() == 1 { page } else { col(vec![page, add]) };
    Ok(json!({ "title": cx.t("Today's note", "Günün notu"), "spec": spec, "source": { "notes": "daily", "every": 5 }, "state": { "note": "", "add": "" }, "user_text": ["note"] }))
}

/// The dot grid: one for every size (a tile's sizes share its source), drawn to fit the body.
const GRID: (u32, u32) = (32, 16);

fn graph(cx: &Cx) -> Result<Value, String> {
    let (cols, rows) = GRID;
    let dots = el(
        "Cells",
        json!({
            "key": "graph",
            "cols": cols,
            "rows": rows,
            "grid": false,
            "points": "{{lines}}",
            "tone": "faint",
            "layers": [{ "points": "{{nodes}}", "tone": "ink" }],
            "tap": "tap",
            "do": { "note": "=data.at[str(state.tap[0]) + ',' + str(state.tap[1])]" }
        }),
    );
    // A strip draws the graph as tall as the strip on its left, the counts beside it.
    let spec = if cx.rows() == 1 {
        let count = el("Metric", json!({ "key": "count", "label": cx.t("Notes", "Not"), "value": "{{count}}", "delta": format!("{{{{links}}}} {}", cx.t("links", "bağlantı")) }));
        super::row(vec![(7, dots), (5, count)])
    } else {
        dots
    };
    Ok(json!({ "title": cx.t("Note graph", "Not grafiği"), "spec": spec, "source": { "notes": "graph", "cols": cols, "rows": rows, "every": 120 } }))
}

// ---------------------------------------------------------------------------------------------
// Preview data for the catalog: shaped like the source's output.
// ---------------------------------------------------------------------------------------------

pub(crate) fn recent_preview(tr: bool) -> Value {
    let titles: [(&str, &str, &str); 5] = [
        ("Garden plan", "Bahçe planı", "Projects/Garden.md"),
        ("Reading list", "Okuma listesi", "Reading.md"),
        ("Trip to Izmir", "İzmir gezisi", "Trips/Izmir.md"),
        ("Standup notes", "Toplantı notları", "Work/Standup.md"),
        ("Recipes", "Tarifler", "Recipes.md"),
    ];
    let notes: Vec<Value> = titles
        .iter()
        .map(|(en, t, rel)| {
            let title = if tr { *t } else { *en };
            json!({ "title": title, "rel": rel, "modified": 0, "hay": format!("{title} {rel}").to_uppercase() })
        })
        .collect();
    json!({ "vault": "~/Notes", "count": 42, "notes": notes })
}

pub(crate) fn daily_preview(_tr: bool) -> Value {
    let day = chrono::Local::now().format("%Y-%m-%d").to_string();
    json!({ "rel": format!("Daily/{day}.md"), "date": day, "text": "", "exists": true, "open": 2, "done": 1 })
}

pub(crate) fn graph_preview(_tr: bool) -> Value {
    // Two hubs with their spokes and a bridge between them, spread over the grid as the source lays
    // a vault out.
    let nodes: [(i64, i64); 12] = [(9, 8), (22, 7), (3, 3), (4, 13), (13, 2), (14, 14), (2, 8), (17, 11), (28, 2), (29, 13), (25, 14), (30, 8)];
    let edges: [(usize, usize); 13] = [(0, 1), (0, 2), (0, 3), (0, 4), (0, 5), (0, 6), (0, 7), (1, 7), (1, 8), (1, 9), (1, 10), (1, 11), (1, 4)];
    let mut lines = Vec::new();
    for (a, b) in edges {
        let ((x0, y0), (x1, y1)) = (nodes[a], nodes[b]);
        let steps = (x1 - x0).abs().max((y1 - y0).abs());
        for k in 1..steps {
            let t = k as f32 / steps as f32;
            let p = ((x0 as f32 + (x1 - x0) as f32 * t).round() as i64, (y0 as f32 + (y1 - y0) as f32 * t).round() as i64);
            if !nodes.contains(&p) {
                lines.push(json!([p.0, p.1]));
            }
        }
    }
    let nodes: Vec<Value> = nodes.iter().map(|(x, y)| json!([x, y])).collect();
    json!({ "count": 12, "links": edges.len(), "cols": GRID.0, "rows": GRID.1, "nodes": nodes, "lines": lines, "at": { "9,8": "Home.md", "22,7": "Projects.md" } })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kits;

    #[test]
    fn every_size_expands_and_the_sources_are_the_vaults() {
        for k in KITS {
            for size in k.sizes() {
                let e = kits::expand_in(k, Some(&json!({})), size, false).unwrap_or_else(|why| panic!("{} {size}: {why}", k.id));
                assert!(e.args["source"]["notes"].is_string(), "{} {size}", k.id);
            }
        }
    }

    #[test]
    fn a_daily_line_is_appended_on_its_own_line() {
        use crate::spec::ops;
        let ops = ops::parse(&append_line()).unwrap();
        let run = |note: &str, add: &str| {
            let mut state = json!({ "note": note, "add": add });
            ops::apply(&mut state, &ops, &Value::Null, ops::Clock { now: 0.0, today: 0.0 }).unwrap();
            (state["note"].as_str().unwrap_or("").to_string(), state["add"].clone())
        };
        assert_eq!(run("", "call Ada").0, "- call Ada");
        assert_eq!(run("# Day\n- [ ] a", "[ ] b").0, "# Day\n- [ ] a\n- [ ] b");
        assert_eq!(run("# Day\n", "- [ ] b").0, "# Day\n- [ ] b");
        assert_eq!(run("x", "# Evening").0, "x\n# Evening");
        assert_eq!(run("x", "").0, "x", "an empty line adds nothing");
        assert!(run("x", "y").1.is_null() || run("x", "y").1 == "", "the field clears");
    }
}
