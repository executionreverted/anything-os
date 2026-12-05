//! The artifact store: ~/artifacts/<id>/view.json (every tile and deck, with `kind: tile|deck`),
//! ~/artifacts/<id>/deck.json (decks), assets/ and history/. ~/artifacts/.layout.json is the desktop order;
//! ~/artifacts/.keep.json is the shell's: {"pinned": [id], "used": {id: unix secs}} (pinned tiles stay,
//! the others go to the attic when nobody uses or updates them).
use crate::fsops::{read_json, write_json};
use crate::paths::artifacts_dir;
use serde_json::Value;
use std::path::PathBuf;

pub fn slug_ok(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// Checks an id the agent wants to write to.
pub fn writable_id(id: &str) -> Result<(), String> {
    if !slug_ok(id) {
        return Err(format!("id must contain only lowercase letters, digits and dashes (e.g. server-status); received {id:?}"));
    }
    // ~/artifacts/docs holds the scrolls (os-docs), not a tile.
    if id == os_docs::RESERVED {
        return Err(format!("the id {id} is reserved; pick another"));
    }
    Ok(())
}

/// What the agent passed as `id`, for an error: the string, another kind of value, or the argument names
/// when there was no id at all.
pub fn received_id(args: &Value) -> String {
    match args.get("id") {
        Some(Value::String(s)) => format!("{s:?}"),
        Some(v) if !v.is_null() => format!("{} (not a string)", v.to_string().chars().take(80).collect::<String>()),
        _ => match args.as_object() {
            Some(o) if !o.is_empty() => format!("no id (the arguments were: {})", o.keys().cloned().collect::<Vec<_>>().join(", ")),
            _ => "no id (no arguments)".into(),
        },
    }
}

pub fn dir(id: &str) -> PathBuf {
    artifacts_dir().join(id)
}

pub fn view_path(id: &str) -> PathBuf {
    dir(id).join("view.json")
}

pub fn deck_path(id: &str) -> PathBuf {
    dir(id).join("deck.json")
}

/// The tile's state: what the user set with its interactive components, by element `key`.
pub fn state_path(id: &str) -> PathBuf {
    dir(id).join("state.json")
}

pub fn read_state(id: &str) -> Option<Value> {
    read_json(&state_path(id))
}

pub fn layout_path() -> PathBuf {
    artifacts_dir().join(".layout.json")
}

/// Tiles the user pinned.
pub fn pinned() -> Vec<String> {
    read_json(&artifacts_dir().join(".keep.json"))
        .and_then(|k| k["pinned"].as_array().cloned())
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str().map(String::from))
        .collect()
}

pub fn read_view(id: &str) -> Option<Value> {
    read_json(&view_path(id))
}

pub fn read_deck(id: &str) -> Option<Value> {
    read_json(&deck_path(id))
}

pub fn write_view(id: &str, view: &Value) -> Result<(), String> {
    write_json(&view_path(id), view)
}

pub fn write_deck(id: &str, deck: &Value) -> Result<(), String> {
    write_json(&deck_path(id), deck)
}

/// "tile" or "deck" for an existing artifact.
pub fn kind(id: &str) -> Option<String> {
    read_view(id).map(|v| v["kind"].as_str().unwrap_or("tile").to_string())
}

/// Every agent artifact on the desktop: (id, view.json), sorted by id.
pub fn all_views() -> Vec<(String, Value)> {
    let mut out: Vec<(String, Value)> = std::fs::read_dir(artifacts_dir())
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let id = e.file_name().to_string_lossy().into_owned();
            (!id.starts_with('.')).then_some(())?;
            read_json(&e.path().join("view.json")).map(|v| (id, v))
        })
        .collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}
