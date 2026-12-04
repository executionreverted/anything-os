//! Per-artifact version history: ~/artifacts/<id>/history/NNN.json, a ring of the last 30 versions.
//! render_ui, create_deck and update_slide push the version they replace; revert pushes the current one
//! first, so a revert can itself be reverted. The attic is only for removal.
use crate::artifact::{self, dir, read_deck, read_view, slug_ok};
use crate::fsops::{read_json, write_json};
use crate::paths::now_secs;
use crate::registry::{arg, object, ok, Outcome, Tool};
use serde_json::{json, Value};
use std::path::PathBuf;

const RING: usize = 30;

fn history_dir(id: &str) -> PathBuf {
    dir(id).join("history")
}

/// Version numbers on disk, oldest first.
fn versions(id: &str) -> Vec<u32> {
    let mut v: Vec<u32> = std::fs::read_dir(history_dir(id))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().to_string_lossy().strip_suffix(".json")?.parse().ok())
        .collect();
    v.sort_unstable();
    v
}

/// The newest saved version's number.
pub fn latest(id: &str) -> Option<u32> {
    versions(id).last().copied()
}

/// Saves the current version of an artifact (view.json and deck.json) before it changes.
pub fn push(id: &str, note: &str) -> Result<(), String> {
    push_entry(id, note, false)
}

/// `push`, with the tile's state.json too: a change to the state (tile_act) is undone with it.
pub fn push_with_state(id: &str, note: &str) -> Result<(), String> {
    push_entry(id, note, true)
}

fn push_entry(id: &str, note: &str, with_state: bool) -> Result<(), String> {
    let Some(view) = read_view(id) else { return Ok(()) };
    let mut entry = json!({ "at": now_secs(), "note": note, "view": view });
    if with_state {
        entry["state"] = artifact::read_state(id).unwrap_or_else(|| json!({}));
    }
    if let Some(deck) = read_deck(id) {
        entry["deck"] = deck;
    }
    let existing = versions(id);
    let next = existing.last().map_or(1, |n| n + 1);
    write_json(&history_dir(id).join(format!("{next:03}.json")), &entry)?;
    for old in existing.iter().take((existing.len() + 1).saturating_sub(RING)) {
        let _ = std::fs::remove_file(history_dir(id).join(format!("{old:03}.json")));
    }
    Ok(())
}

pub const TOOLS: &[Tool] = &[
    Tool {
        name: "history",
        describe: || {
            "Lists the saved versions of a tile or deck (the last 30 edits): version number, age, title and what \
             replaced it. Use revert to go back to one."
                .into()
        },
        schema: || object(json!({ "id": { "type": "string" } }), &["id"]),
        run: list,
    },
    Tool {
        name: "revert",
        describe: || {
            "Restores a tile or deck to an earlier version from history. The current version is saved first, so a \
             revert can be undone the same way."
                .into()
        },
        schema: || object(json!({ "id": { "type": "string" }, "version": { "type": "integer" } }), &["id", "version"]),
        run: revert,
    },
];

fn list(args: &Value) -> Outcome {
    let id = arg(args, "id");
    if !slug_ok(id) || artifact::read_view(id).is_none() {
        return Err(format!("There is no tile or deck named \"{id}\"."));
    }
    let rows: Vec<String> = versions(id)
        .into_iter()
        .rev()
        .filter_map(|n| {
            let e = read_json(&history_dir(id).join(format!("{n:03}.json")))?;
            let age = now_secs().saturating_sub(e["at"].as_u64().unwrap_or(0));
            Some(format!(
                "- {n} : {} ({}, {} min ago) then {}",
                e["view"]["title"].as_str().unwrap_or(id),
                e["view"]["kind"].as_str().unwrap_or("tile"),
                age / 60,
                e["note"].as_str().unwrap_or("edited")
            ))
        })
        .collect();
    ok(if rows.is_empty() { format!("\"{id}\" has no earlier versions.") } else { rows.join("\n") })
}

fn revert(args: &Value) -> Outcome {
    let n = args.get("version").and_then(Value::as_u64).ok_or("version must be a number from history")?;
    ok(restore(arg(args, "id"), n)?)
}

/// Puts version `n` back; the version it replaces becomes the newest entry.
pub fn restore(id: &str, n: u64) -> Result<String, String> {
    if !slug_ok(id) {
        return Err("invalid id".into());
    }
    let entry = read_json(&history_dir(id).join(format!("{n:03}.json"))).ok_or_else(|| format!("\"{id}\" has no version {n}."))?;
    // A version that carries the state puts it back too (before view.json: the shell reads both together),
    // and the version it replaces keeps the state it had, so the revert can be undone the same way.
    let state = entry.get("state").filter(|s| s.is_object());
    push_entry(id, &format!("reverted to version {n}"), state.is_some())?;
    if let Some(s) = state {
        write_json(&artifact::state_path(id), s)?;
    }
    artifact::write_view(id, &entry["view"])?;
    match entry.get("deck") {
        Some(deck) => artifact::write_deck(id, deck)?,
        None => {
            let _ = std::fs::remove_file(artifact::deck_path(id));
        }
    }
    Ok(format!("\"{id}\" is back at version {n}. The version it replaced is now the newest entry in history."))
}
