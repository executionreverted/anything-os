//! The attic (~/attic): removed, finished or temporary things go there instead of being deleted; the OS
//! purges entries older than 7 days. Edits never use the attic: they go to each item's history ring.
use crate::fsops::{move_path, read_json};
use crate::paths::{artifacts_dir, attic_dir, expand_home, home_dir, now_secs};
use crate::registry::{arg, object, ok, Outcome, Tool};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// Moves (or copies) a path into the attic with a manifest; returns the entry name.
pub fn store(path: &Path, name: &str, reason: &str, copy: bool) -> Result<String, String> {
    let mut entry_name = format!("{}-{name}", now_secs());
    let mut n = 2;
    while attic_dir().join(&entry_name).exists() {
        entry_name = format!("{}-{name}-{n}", now_secs());
        n += 1;
    }
    let entry = attic_dir().join(&entry_name);
    std::fs::create_dir_all(&entry).map_err(|e| e.to_string())?;
    let file_name = path.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_else(|| name.to_string());
    let moved = if copy {
        std::fs::copy(path, entry.join(&file_name)).map(|_| ())
    } else {
        move_path(path, &entry.join(&file_name))
    };
    if let Err(e) = moved {
        let _ = std::fs::remove_dir_all(&entry);
        return Err(format!("could not move {}: {e}", path.display()));
    }
    let manifest = json!({ "original": path.to_string_lossy(), "reason": reason, "discarded_at": now_secs() });
    std::fs::write(entry.join(".attic.json"), manifest.to_string()).map_err(|e| e.to_string())?;
    Ok(entry_name)
}

pub const TOOLS: &[Tool] = &[
    Tool {
        name: "discard",
        describe: || {
            "Moves a file or folder to the attic (~/attic) instead of deleting it. ALWAYS use this rather than rm \
             for anything that is finished, temporary, obsolete or replaced by a newer version: old files, scripts, \
             downloads, apps or widgets you built. The OS purges attic entries after 7 days; until then they can be \
             restored. Give a short reason."
                .into()
        },
        schema: || {
            object(
                json!({ "path": { "type": "string", "description": "absolute path or ~/..." }, "reason": { "type": "string" } }),
                &["path", "reason"],
            )
        },
        run: discard,
    },
    Tool {
        name: "list_attic",
        describe: || "Lists what is in the attic: entry name, original path, reason, age and days left before purge.".into(),
        schema: || object(json!({}), &[]),
        run: list_attic,
    },
    Tool {
        name: "restore",
        describe: || "Restores an attic entry to its original path (fails if something already exists there).".into(),
        schema: || object(json!({ "name": { "type": "string", "description": "entry name from list_attic" } }), &["name"]),
        run: restore,
    },
];

fn discard(args: &Value) -> Outcome {
    let raw = arg(args, "path");
    let path = expand_home(raw).canonicalize().map_err(|e| format!("{raw}: {e}"))?;
    let home = home_dir().canonicalize().unwrap_or_else(|_| home_dir());
    let forbidden = ["/", "/usr", "/etc", "/bin", "/sbin", "/lib", "/lib64", "/boot", "/var", "/opt", "/root", "/home"];
    if forbidden.iter().any(|f| path == Path::new(f)) || path == home || path.starts_with(attic_dir()) || path == artifacts_dir() {
        return Err(format!("{} cannot be discarded.", path.display()));
    }
    let name = path.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_else(|| "item".into());
    let entry = store(&path, &name, arg(args, "reason"), false)?;
    ok(format!("Moved {} to the attic as {entry}. It will be purged in 7 days.", path.display()))
}

fn list_attic(_: &Value) -> Outcome {
    let mut rows = Vec::new();
    for e in std::fs::read_dir(attic_dir()).into_iter().flatten().flatten() {
        let m = read_json(&e.path().join(".attic.json")).unwrap_or(Value::Null);
        if m.is_null() && e.path().join(".batch.json").exists() {
            continue;
        }
        let age_days = now_secs().saturating_sub(m["discarded_at"].as_u64().unwrap_or(0)) / 86_400;
        rows.push(format!(
            "- {} : from {} ({}), {age_days} d old, {} d left",
            e.file_name().to_string_lossy(),
            m["original"].as_str().unwrap_or("?"),
            m["reason"].as_str().unwrap_or(""),
            7u64.saturating_sub(age_days)
        ));
    }
    rows.sort();
    ok(if rows.is_empty() { "The attic is empty.".into() } else { rows.join("\n") })
}

/// The original path recorded in an entry's manifest, if the entry exists.
pub fn original_of(name: &str) -> Option<PathBuf> {
    if name.is_empty() || name.contains('/') || name.contains("..") {
        return None;
    }
    let m = read_json(&attic_dir().join(name).join(".attic.json"))?;
    m["original"].as_str().map(PathBuf::from)
}

/// Moves one entry back to its original path; returns that path.
pub fn restore_entry(name: &str) -> Result<PathBuf, String> {
    if name.is_empty() || name.contains('/') || name.contains("..") {
        return Err("invalid entry name".into());
    }
    let entry = attic_dir().join(name);
    let m = read_json(&entry.join(".attic.json")).ok_or_else(|| format!("no attic entry named {name}"))?;
    let original = PathBuf::from(m["original"].as_str().unwrap_or(""));
    if original.exists() {
        return Err(format!("{} already exists; move it away first.", original.display()));
    }
    let file_name = original.file_name().ok_or("bad original path")?;
    if let Some(parent) = original.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    move_path(&entry.join(file_name), &original).map_err(|e| e.to_string())?;
    let _ = std::fs::remove_dir_all(&entry);
    Ok(original)
}

fn restore(args: &Value) -> Outcome {
    let name = arg(args, "name");
    let original = restore_entry(name)?;
    ok(format!("Restored {}.", original.display()))
}
