//! Desktop-wide editing: arrange (order, sizes, groups in ~/artifacts/.layout.json, which the shell applies
//! with one LAYOUT spring), and snapshots of the whole desktop in ~/artifacts/.history/NNN-label/
//! (layout.json, views/<id>.json, decks/<id>.json, meta.json with the time). arrange is provisional: it
//! snapshots first and offers KEEP / REVERT; only the user's KEEP settles it (no auto-keep).
//!
//! The shell also takes "auto" snapshots after the desktop changed (`os-mcp desktop-snapshot auto`, at
//! most every few minutes, none when nothing changed): the time scrubber steps through them. Retention
//! (`expired`): 7 days; past the first day one auto snapshot per hour; the 30 newest named ones; at most
//! HISTORY_BYTES in all.
use crate::artifact::{self, all_views, layout_path, slug_ok};
use crate::fsops::{read_json, write_json};
use crate::paths::artifacts_dir;
use crate::registry::{arg, object, ok, opt, Outcome, Tool};
use crate::tiles::SIZES;
use crate::{attic, inbox};
use serde_json::{json, Map, Value};
use std::path::PathBuf;

/// Named snapshots (arrange, before-revert, the agent's) kept at most.
const RING: usize = 30;
/// Snapshots are kept this long.
const KEEP_SECS: i64 = 7 * 86_400;
/// Past this age, one auto snapshot per hour is kept.
const DENSE_SECS: i64 = 86_400;
/// All snapshots together stay under this size.
const HISTORY_BYTES: u64 = 64 << 20;
/// The label of the shell's snapshots.
pub const AUTO: &str = "auto";

pub const TOOLS: &[Tool] = &[
    Tool {
        name: "arrange",
        describe: || {
            "Rearranges the desktop: order (tile ids, top to bottom), sizes ({id: \"2x1\"}) and groups ([{label, ids}]). \
             Ids you leave out keep their relative order after the ones you list. An order lays every workspace out \
             again, packed in that order (it replaces the cells the user moved tiles to); sizes you set stay fixed and \
             keep each tile's top-left cell. To move one tile, give render_ui its cell instead. A snapshot is taken first and the \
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

fn number(name: &str) -> Option<u32> {
    name.split('-').next()?.parse().ok()
}

/// Snapshot names, oldest first (by number: 1000 comes after 999).
fn snapshots() -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(history_root())
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| number(n).is_some())
        .collect();
    v.sort_by_key(|n| number(n));
    v
}

/// One snapshot as retention sees it.
#[derive(Clone, Debug, PartialEq)]
struct Snap {
    name: String,
    /// When it was taken (unix secs; meta.json, else the folder's time).
    at: i64,
    auto: bool,
    bytes: u64,
}

fn snap_info(name: &str) -> Snap {
    let dir = history_root().join(name);
    let at = read_json(&dir.join("meta.json")).and_then(|m| m["at"].as_i64()).unwrap_or_else(|| {
        std::fs::metadata(&dir).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs() as i64)
    });
    Snap { name: name.to_string(), at, auto: name.split_once('-').is_some_and(|(_, l)| l == AUTO), bytes: tree_bytes(&dir) }
}

fn tree_bytes(p: &std::path::Path) -> u64 {
    std::fs::read_dir(p)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| match e.file_type() {
            Ok(t) if t.is_dir() => tree_bytes(&e.path()),
            _ => e.metadata().map(|m| m.len()).unwrap_or(0),
        })
        .sum()
}

/// The snapshots to remove (`list` oldest first): older than KEEP_SECS; auto ones older than DENSE_SECS
/// past the newest in their hour; named ones past the RING newest; then the oldest until all fit in
/// HISTORY_BYTES. The newest snapshot always stays.
fn expired(list: &[Snap], now: i64) -> Vec<String> {
    let Some(newest) = list.last() else { return Vec::new() };
    let mut keep: Vec<&Snap> = Vec::new();
    let mut named = list.iter().filter(|s| !s.auto).count();
    for (i, s) in list.iter().enumerate() {
        let age = now - s.at;
        let newer_same_hour = list[i + 1..].iter().any(|n| n.auto && n.at / 3600 == s.at / 3600);
        let drop = s.name != newest.name
            && (age > KEEP_SECS || (s.auto && age > DENSE_SECS && newer_same_hour) || (!s.auto && named > RING));
        if !s.auto {
            named -= 1;
        }
        if !drop {
            keep.push(s);
        }
    }
    let mut total: u64 = keep.iter().map(|s| s.bytes).sum();
    while total > HISTORY_BYTES && keep.len() > 1 {
        total -= keep.remove(0).bytes;
    }
    list.iter().filter(|s| !keep.iter().any(|k| k.name == s.name)).map(|s| s.name.clone()).collect()
}

/// The snapshot files as they would be written now (relative path -> JSON).
fn current_files() -> std::collections::BTreeMap<String, Value> {
    let mut out = std::collections::BTreeMap::new();
    if let Some(layout) = read_json(&layout_path()) {
        out.insert("layout.json".to_string(), layout);
    }
    for (id, view) in all_views() {
        if let Some(deck) = artifact::read_deck(&id) {
            out.insert(format!("decks/{id}.json"), deck);
        }
        out.insert(format!("views/{id}.json"), view);
    }
    out
}

fn snapshot_files(name: &str) -> std::collections::BTreeMap<String, Value> {
    let dir = history_root().join(name);
    let mut out = std::collections::BTreeMap::new();
    if let Some(layout) = read_json(&dir.join("layout.json")) {
        out.insert("layout.json".to_string(), layout);
    }
    for sub in ["views", "decks"] {
        for e in std::fs::read_dir(dir.join(sub)).into_iter().flatten().flatten() {
            if let Some(v) = read_json(&e.path()) {
                out.insert(format!("{sub}/{}", e.file_name().to_string_lossy()), v);
            }
        }
    }
    out
}

/// The shell's snapshot after the desktop changed: none when the desktop is as the newest snapshot has
/// it. Returns the snapshot's name, or None when nothing changed.
pub fn auto_snapshot() -> Result<Option<String>, String> {
    if snapshots().last().is_some_and(|n| snapshot_files(n) == current_files()) {
        return Ok(None);
    }
    snapshot(AUTO).map(Some)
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
    let next = existing.last().and_then(|n| number(n)).map_or(1, |n| n + 1);
    let name = format!("{next:03}-{label}");
    let dir = history_root().join(&name);
    std::fs::create_dir_all(dir.join("views")).map_err(|e| e.to_string())?;
    for (rel, v) in current_files() {
        write_json(&dir.join(rel), &v)?;
    }
    write_json(&dir.join("meta.json"), &json!({ "at": crate::paths::now_secs(), "label": label }))?;
    let mut list: Vec<Snap> = existing.iter().map(|n| snap_info(n)).collect();
    list.push(snap_info(&name));
    for old in expired(&list, crate::paths::now_secs() as i64) {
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
        // Every workspace is packed again in the new order (the shell lays out a workspace without cells
        // that way), cells the user dropped tiles on included.
        if let Some(l) = layout.as_object_mut() {
            l.remove("cells");
            l.remove("at");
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

#[cfg(test)]
mod tests {
    use super::{expired, Snap, DENSE_SECS, HISTORY_BYTES, KEEP_SECS, RING};

    fn snap(n: u32, at: i64, auto: bool) -> Snap {
        Snap { name: format!("{n:03}-{}", if auto { "auto" } else { "arrange" }), at, auto, bytes: 1000 }
    }

    #[test]
    fn snapshots_keep_seven_days_hourly_past_the_first() {
        let now = 100 * 86_400;
        let list = vec![
            snap(1, now - KEEP_SECS - 10, false),
            // Two days ago, three autos in one hour: the newest of them stays.
            snap(2, now - 2 * 86_400, true),
            snap(3, now - 2 * 86_400 + 600, true),
            snap(4, now - 2 * 86_400 + 1200, true),
            // Today: every auto stays.
            snap(5, now - 3000, true),
            snap(6, now - 2400, true),
            snap(7, now - 60, false),
        ];
        assert_eq!(expired(&list, now), ["001-arrange", "002-auto", "003-auto"]);
        assert!(DENSE_SECS < KEEP_SECS);
        let old_only = vec![snap(9, 0, true)];
        assert!(expired(&old_only, now).is_empty(), "the newest stays, however old");
    }

    #[test]
    fn named_ring_and_size_cap() {
        let now = 10 * 86_400;
        let list: Vec<Snap> = (1..=RING as u32 + 2).map(|n| snap(n, now - 100 + n as i64, false)).collect();
        assert_eq!(expired(&list, now), ["001-arrange", "002-arrange"]);
        let mut big: Vec<Snap> = (1..=4).map(|n| snap(n, now - 100 + n as i64, true)).collect();
        for s in &mut big {
            s.bytes = HISTORY_BYTES / 3;
        }
        assert_eq!(expired(&big, now), ["001-auto"], "the oldest go until the rest fit");
    }
}
