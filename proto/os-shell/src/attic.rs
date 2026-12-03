//! ~/attic: an OS-level holding area. Things that are done with (removed tiles, replaced versions,
//! temporary files the agent finished with) are moved here instead of being deleted, and entries
//! older than N days (default 7; OS_ATTIC_DAYS or settings.json "attic_days") are purged.
//! Each entry is a folder "<unix-secs>-<name>/" holding the item and an .attic.json manifest.
use serde_json::json;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub fn dir() -> PathBuf {
    crate::home_dir().join("attic")
}

pub fn days() -> u64 {
    if let Some(d) = std::env::var("OS_ATTIC_DAYS").ok().and_then(|s| s.parse().ok()) {
        return d;
    }
    std::fs::read_to_string(crate::home_dir().join(".config/os/settings.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|v| v["attic_days"].as_u64())
        .unwrap_or(7)
}

fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Moves `path` into the attic. Returns the entry folder.
pub fn discard(path: &Path, reason: &str) -> std::io::Result<PathBuf> {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "item".into());
    let mut entry = dir().join(format!("{}-{name}", now_secs()));
    let mut n = 2;
    while entry.exists() {
        entry = dir().join(format!("{}-{name}-{n}", now_secs()));
        n += 1;
    }
    std::fs::create_dir_all(&entry)?;
    if let Err(e) = move_path(path, &entry.join(&name)) {
        let _ = std::fs::remove_dir_all(&entry);
        return Err(e);
    }
    let manifest = json!({ "original": path.to_string_lossy(), "reason": reason, "discarded_at": now_secs() });
    std::fs::write(entry.join(".attic.json"), manifest.to_string())?;
    log::info!("[attic] {} -> {}", path.display(), entry.display());
    Ok(entry)
}

/// Moves an entry's item back to its original path (the desktop cleanup's Undo); returns that path.
pub fn restore(entry: &Path) -> std::io::Result<PathBuf> {
    let manifest: serde_json::Value = std::fs::read_to_string(entry.join(".attic.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    let original = PathBuf::from(manifest["original"].as_str().unwrap_or_default());
    let name = original.file_name().ok_or_else(|| std::io::Error::other("the entry names no original path"))?;
    if original.exists() {
        return Err(std::io::Error::other(format!("{} exists again", original.display())));
    }
    move_path(&entry.join(name), &original)?;
    let _ = std::fs::remove_dir_all(entry);
    log::info!("[attic] {} restored", original.display());
    Ok(original)
}

/// The newest entry that holds what was at `original` (the activity ledger's undo of a removal).
pub fn latest_for(original: &Path) -> Option<PathBuf> {
    std::fs::read_dir(dir())
        .ok()?
        .flatten()
        .filter_map(|e| {
            let m: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(e.path().join(".attic.json")).ok()?).ok()?;
            (Path::new(m["original"].as_str()?) == original).then(|| (m["discarded_at"].as_u64().unwrap_or(0), e.path()))
        })
        .max_by_key(|(at, _)| *at)
        .map(|(_, p)| p)
}

/// Deletes entries older than `days()`. Returns how many were removed.
pub fn purge() -> usize {
    let max_age = Duration::from_secs(days() * 86_400);
    let Ok(entries) = std::fs::read_dir(dir()) else { return 0 };
    let mut removed = 0;
    for e in entries.flatten() {
        let path = e.path();
        let at = std::fs::read_to_string(path.join(".attic.json"))
            .ok()
            .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
            .and_then(|v| v["discarded_at"].as_u64())
            .map(|s| UNIX_EPOCH + Duration::from_secs(s))
            .or_else(|| e.metadata().and_then(|m| m.modified()).ok());
        let old = at.and_then(|t| t.elapsed().ok()).map_or(false, |age| age > max_age);
        if old {
            let ok = if path.is_dir() { std::fs::remove_dir_all(&path) } else { std::fs::remove_file(&path) };
            if ok.is_ok() {
                removed += 1;
            }
        }
    }
    if removed > 0 {
        log::info!("[attic] purged {removed} entries older than {} days", days());
    }
    removed
}

/// rename(), falling back to copy + delete across filesystems (e.g. /tmp is tmpfs).
fn move_path(from: &std::path::Path, to: &std::path::Path) -> std::io::Result<()> {
    match std::fs::rename(from, to) {
        Ok(()) => Ok(()),
        Err(e) if e.raw_os_error() == Some(18) => {
            copy_tree(from, to)?;
            if from.is_dir() { std::fs::remove_dir_all(from) } else { std::fs::remove_file(from) }
        }
        Err(e) => Err(e),
    }
}

fn copy_tree(from: &std::path::Path, to: &std::path::Path) -> std::io::Result<()> {
    if from.is_dir() {
        std::fs::create_dir_all(to)?;
        for e in std::fs::read_dir(from)? {
            let e = e?;
            copy_tree(&e.path(), &to.join(e.file_name()))?;
        }
        Ok(())
    } else {
        std::fs::copy(from, to).map(|_| ())
    }
}
