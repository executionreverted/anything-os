//! Desktop-wide editing: arrange (order, sizes, groups in ~/artifacts/.layout.json, which the shell applies
//! with one LAYOUT spring), and snapshots of the whole desktop in ~/artifacts/.history/NNN-label/
//! (layout.json, views/<id>.json, decks/<id>.json; a ring of 30). arrange is provisional: it snapshots
//! first and offers KEEP / REVERT; only the user's KEEP settles it (no auto-keep).
use crate::artifact::{self, all_views, layout_path, slug_ok};
use crate::fsops::{read_json, write_json};
use crate::paths::artifacts_dir;
use crate::registry::{arg, object, ok, opt, Outcome, Tool};
use crate::tiles::SIZES;
use crate::{attic, inbox};
use serde_json::{json, Map, Value};
use std::path::PathBuf;

const RING: usize = 30;

pub const TOOLS: &[Tool] = &[
    Tool {
        name: "arrange",
        describe: || {
            "Rearranges the desktop: order (tile ids, top to bottom), sizes ({id: \"2x1\"}) and groups ([{label, ids}]). \
             Ids you leave out keep their relative order after the ones you list. Ordered tiles leave the cells the \
             user dropped them on; sizes you set stay fixed (the OS no longer shrinks or widens them). A snapshot is taken first and the \
             user gets KEEP / REVERT chips; the change stays provisional until they press KEEP. Use it only when the \
             user asked for a tidier desktop or a new grouping."
                .into()
        },
        schema: || {
            object(
                json!({
                    "order": { "type": "array", "items": { "type": "string" } },
                    "sizes": { "type": "object", "additionalProperties": { "type": "string", "enum": SIZES } },
                    "groups": {
                        "type": "array",
                        "items": { "type": "object", "properties": { "label": { "type": "string" }, "ids": { "type": "array", "items": { "type": "string" } } } }
                    }
                }),
                &[],
            )
        },
        run: arrange,
    },
    Tool {
        name: "desktop_snapshot",
        describe: || {
            "Saves the whole desktop (layout and every tile and deck) as a snapshot you can return to with \
             desktop_revert. Take one before a desktop-wide change that arrange does not cover."
                .into()
        },
        schema: || object(json!({ "label": { "type": "string", "description": "short label, e.g. before-cleanup" } }), &[]),
        run: |args| {
            let name = snapshot(arg(args, "label"))?;
            ok(format!("Desktop saved as snapshot {name}."))
        },
    },
    Tool {
        name: "desktop_revert",
        describe: || {
            "Restores the desktop to a snapshot: layout and every tile and deck as they were. Tiles made after the \
             snapshot go to the attic. The current desktop is saved as a snapshot first, so this can be undone."
                .into()
        },
        schema: || object(json!({ "snapshot": { "type": "string", "description": "snapshot name, e.g. 004-arrange" } }), &["snapshot"]),
        run: |args| revert(arg(args, "snapshot")).and_then(ok),
    },
];

fn history_root() -> PathBuf {
    artifacts_dir().join(".history")
}

fn snapshots() -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(history_root())
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.split('-').next().map_or(false, |p| p.parse::<u32>().is_ok()))
        .collect();
    v.sort();
    v
}

/// Saves layout, views and decks; returns the snapshot's name (NNN-label).
pub fn snapshot(label: &str) -> Result<String, String> {
    let label: String = label
        .trim()
        .chars()
        .map(|c| if c.is_whitespace() || c == '_' { '-' } else { c.to_ascii_lowercase() })
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
        .take(32)
        .collect();
    let label = if label.is_empty() { "snapshot".to_string() } else { label };
    let existing = snapshots();
    let next = existing.last().and_then(|n| n.split('-').next()?.parse::<u32>().ok()).map_or(1, |n| n + 1);
    let name = format!("{next:03}-{label}");
    let dir = history_root().join(&name);
    std::fs::create_dir_all(dir.join("views")).map_err(|e| e.to_string())?;
    if let Some(layout) = read_json(&layout_path()) {
        write_json(&dir.join("layout.json"), &layout)?;
    }
    for (id, view) in all_views() {
        write_json(&dir.join("views").join(format!("{id}.json")), &view)?;
        if let Some(deck) = artifact::read_deck(&id) {
            write_json(&dir.join("decks").join(format!("{id}.json")), &deck)?;
        }
    }
    for old in existing.iter().take((existing.len() + 1).saturating_sub(RING)) {
        let _ = std::fs::remove_dir_all(history_root().join(old));
    }
    Ok(name)
}

/// Restores a snapshot (also run by the shell's REVERT chip through `os-mcp desktop-revert <name>`).
pub fn revert(name: &str) -> Result<String, String> {
    let name = name.trim();
    let dir = history_root().join(name);
    if name.is_empty() || name.contains('/') || name.contains("..") || !dir.is_dir() {
        let list = snapshots();
        return Err(format!("No snapshot named \"{name}\". Snapshots: {}", if list.is_empty() { "none".into() } else { list.join(", ") }));
    }
    let undo = snapshot("before-revert")?;
    match read_json(&dir.join("layout.json")) {
        Some(layout) => write_json(&layout_path(), &layout)?,
        None => {
            let _ = std::fs::remove_file(layout_path());
        }
    }
    let mut restored = Vec::new();
    for e in std::fs::read_dir(dir.join("views")).into_iter().flatten().flatten() {
        let file = e.file_name().to_string_lossy().into_owned();
        let Some(id) = file.strip_suffix(".json").filter(|id| slug_ok(id)) else { continue };
        let Some(view) = read_json(&e.path()) else { continue };
        artifact::write_view(id, &view)?;
        match read_json(&dir.join("decks").join(&file)) {
            Some(deck) => artifact::write_deck(id, &deck)?,
            None if artifact::deck_path(id).exists() => {
                attic::store(&artifact::deck_path(id), &format!("{id}-deck"), "not in the restored desktop snapshot", false)?;
            }
            None => {}
        }
        restored.push(id.to_string());
    }
    let mut removed = Vec::new();
    for (id, _) in all_views() {
        if !restored.contains(&id) {
            attic::store(&artifact::dir(&id), &id, "not in the restored desktop snapshot", false)?;
            removed.push(id);
        }
    }
    let gone = if removed.is_empty() { String::new() } else { format!(" Moved to the attic: {}.", removed.join(", ")) };
    Ok(format!("Desktop restored to {name} ({} tiles).{gone} The previous desktop is snapshot {undo}.", restored.len()))
}

fn arrange(args: &Value) -> Outcome {
    let known: Vec<String> = all_views().into_iter().map(|(id, _)| id).collect();
    let check = |id: &str| if known.iter().any(|k| k == id) { Ok(()) } else { Err(format!("there is no tile \"{id}\" (list_ui shows the ids)")) };
    let current = read_json(&layout_path()).unwrap_or_else(|| json!({}));
    let mut layout = current.clone();

    if let Some(order) = opt(args, "order") {
        let wanted: Vec<&str> = order.as_array().ok_or("order is an array of tile ids")?.iter().filter_map(Value::as_str).collect();
        let mut out: Vec<String> = Vec::new();
        for id in &wanted {
            check(id)?;
            if out.iter().any(|o| o == id) {
                return Err(format!("\"{id}\" appears twice in order"));
            }
            out.push(id.to_string());
        }
        let previous = current["order"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string);
        for id in previous.chain(known.iter().cloned()) {
            if known.contains(&id) && !out.contains(&id) {
                out.push(id);
            }
        }
        layout["order"] = json!(out);
        // Tiles the user dropped somewhere follow the new order instead.
        if let Some(at) = layout["at"].as_object_mut() {
            at.retain(|id, _| !wanted.contains(&id.as_str()));
        }
    }
    if let Some(sizes) = opt(args, "sizes") {
        let sizes = sizes.as_object().ok_or("sizes is an object {id: \"2x1\"}")?;
        let mut merged = current["sizes"].as_object().cloned().unwrap_or_default();
        for (id, s) in sizes {
            check(id)?;
            if !s.as_str().map_or(false, |s| SIZES.contains(&s)) {
                return Err(format!("size of \"{id}\": {s} is not one of {}", SIZES.join(", ")));
            }
            merged.insert(id.clone(), s.clone());
        }
        layout["sizes"] = Value::Object(merged);
    }
    if let Some(groups) = opt(args, "groups") {
        let mut out = Vec::new();
        for (i, g) in groups.as_array().ok_or("groups is an array of {label, ids}")?.iter().enumerate() {
            let label = g["label"].as_str().map(str::trim).filter(|l| !l.is_empty()).ok_or(format!("groups[{i}]: needs a label"))?;
            let ids: Vec<&str> = g["ids"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
            if ids.is_empty() {
                return Err(format!("groups[{i}]: needs ids"));
            }
            for id in &ids {
                check(id)?;
            }
            let mut group = Map::new();
            group.insert("label".into(), json!(label));
            group.insert("ids".into(), json!(ids));
            out.push(Value::Object(group));
        }
        layout["groups"] = json!(out);
    }
    if layout == current {
        return Err("nothing to change: give order, sizes or groups".into());
    }
    let snap = snapshot("arrange")?;
    write_json(&layout_path(), &layout)?;
    inbox::offer(
        &format!("arrange-{snap}"),
        "",
        vec![json!({ "key": "keep", "primary": true }), json!({ "key": "revert", "run": format!("/desktop-revert {snap}") })],
    )?;
    ok(format!(
        "Desktop rearranged (snapshot {snap}). KEEP and REVERT are in the tray: the change is provisional until the user \
         presses KEEP; REVERT restores the snapshot."
    ))
}
