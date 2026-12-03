//! The artifact store: ~/artifacts/<id>/view.json (every tile and deck, with `kind: tile|deck`),
//! ~/artifacts/<id>/deck.json (decks), assets/ and history/. ~/artifacts/.layout.json is the desktop order.
use crate::fsops::{read_json, write_json};
use crate::paths::artifacts_dir;
use serde_json::Value;
use std::path::PathBuf;

/// Ids of tiles the OS draws itself; the agent may not create artifacts with them.
pub const RESERVED_IDS: &[&str] = &["os-clock", "os-system"];

pub fn slug_ok(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// Checks an id the agent wants to write to.
pub fn writable_id(id: &str) -> Result<(), String> {
    if RESERVED_IDS.contains(&id) {
        return Err(format!("\"{id}\" is a built-in OS tile and cannot be replaced; pick another id."));
    }
    if !slug_ok(id) {
        return Err("id must contain only lowercase letters, digits and dashes (e.g. server-status)".into());
    }
    Ok(())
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
