//! Where things live: ~/artifacts/<id>/{view.json, deck.json, assets/, thumbs/}, the user's
//! settings and the attic.
use os_genui::Lang;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/root"))
}

/// OS_ARTIFACTS, else ~/artifacts (the same rule as os-mcp and the shell, so preview proofs what it wrote).
pub fn artifacts() -> PathBuf {
    std::env::var_os("OS_ARTIFACTS").map(PathBuf::from).unwrap_or_else(|| home().join("artifacts"))
}

pub fn artifact(id: &str) -> PathBuf {
    artifacts().join(id)
}

/// The UI language from ~/.config/os/settings.json (tiles carry no language of their own).
pub fn ui_lang() -> Lang {
    match read_json(&home().join(".config/os/settings.json")) {
        Ok(v) if v["lang"].as_str() == Some("tr") => Lang::Tr,
        _ => Lang::En,
    }
}

/// Default place for proof PNGs that are not written next to an artifact.
pub fn proof_dir() -> PathBuf {
    home().join(".cache/os/proof")
}

pub fn read_json(path: &Path) -> anyhow::Result<Value> {
    let text = std::fs::read_to_string(path).map_err(|e| anyhow::anyhow!("{}: {e}", path.display()))?;
    serde_json::from_str(&text).map_err(|e| anyhow::anyhow!("{}: {e}", path.display()))
}

/// Tile ids in the user's desktop order (.layout.json first, then the rest by name).
pub fn desktop_order() -> Vec<String> {
    let mut order: Vec<String> = read_json(&artifacts().join(".layout.json"))
        .ok()
        .and_then(|v| v["order"].as_array().cloned())
        .unwrap_or_default()
        .iter()
        .filter_map(|x| x.as_str().map(str::to_string))
        .collect();
    let mut rest: Vec<String> = std::fs::read_dir(artifacts())
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().join("view.json").exists())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|id| !id.starts_with('.') && !order.contains(id))
        .collect();
    rest.sort();
    order.retain(|id| artifact(id).join("view.json").exists());
    order.extend(rest);
    order
}

/// The size the user gave a tile by hand, if any.
pub fn user_size(id: &str) -> Option<String> {
    read_json(&artifacts().join(".layout.json")).ok()?["sizes"][id].as_str().map(str::to_string)
}

/// Moves an existing file into ~/attic/<secs>-<name>/ with an .attic.json manifest (the shell's
/// attic format), so an export never overwrites anything.
pub fn to_attic(path: &Path, reason: &str) -> std::io::Result<()> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "item".into());
    let attic = home().join("attic");
    let mut entry = attic.join(format!("{now}-{name}"));
    let mut n = 2;
    while entry.exists() {
        entry = attic.join(format!("{now}-{name}-{n}"));
        n += 1;
    }
    std::fs::create_dir_all(&entry)?;
    let target = entry.join(&name);
    if std::fs::rename(path, &target).is_err() {
        std::fs::copy(path, &target)?;
        std::fs::remove_file(path)?;
    }
    let manifest = json!({ "original": path.to_string_lossy(), "reason": reason, "discarded_at": now });
    std::fs::write(entry.join(".attic.json"), manifest.to_string())
}
