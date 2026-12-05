//! `os-ws sync`: validate definitions, write `layout.txt`, `defs.json` and `confirmed/<name>.json`, and
//! reload Hyprland only when `layout.txt` changed.

use serde_json::{json, Value};

use crate::defs::{self, Def, Loaded};
use crate::hypr::Hypr;
use crate::layout;
use crate::paths::Paths;
use crate::util;

pub struct SyncReport {
    pub layout_changed: bool,
    pub reloaded: bool,
    pub defs_changed: bool,
}

pub fn defs_json(loaded: &Loaded, caps: &Value) -> Value {
    let mut list = Vec::new();
    let mut sorted: Vec<&Def> = loaded.defs.iter().collect();
    sorted.sort_by_key(|d| d.index);
    for d in sorted {
        list.push(json!({
            "name": d.name, "index": d.index, "label": { "en": d.label_en, "tr": d.label_tr }, "icon": d.icon,
            "hue": d.hue,
            // Tiles or apps: the shell hides the desktop's tiles on an app workspace.
            "type": d.kind.as_str(),
            "mode": d.mode.as_str(),
            "columns": d.columns.iter().map(|(s, f)| json!({ "slot": s, "fraction": f })).collect::<Vec<_>>(),
            "default_slot": d.default_slot,
            "compose": if d.compose_manual { "manual" } else { "on_entry" },
            "refresh_ttl": d.ttl_text,
            "confirmed": d.confirmed,
            // The intent and the apps in effect (the confirmed ones), for the bar's cartridge card.
            "brief": d.eff.brief,
            "apps": d.eff.apps,
            // The user's instructions for the agent while this workspace is on screen (confirmed).
            "agent": d.eff.agent,
            "open_apps": d.launches_apps(),
            // `seed`: the catalog tiles os-mcp places once (seed-fixed), confirmed like the fixed ones.
            "tiles": { "policy": d.policy.as_str(), "compose_hint": d.compose_hint, "show_global": d.show_global, "pinned": d.pinned,
                       "fixed": d.eff.fixed, "seed": d.eff.seed },
        }));
    }
    // Disabled definitions: the cartridges on the bar's shelf, which `os-ws set NAME enabled true` puts back.
    let saved: Vec<Value> = loaded
        .saved
        .iter()
        .map(|d| json!({ "name": d.name, "index": d.index, "label": { "en": d.label_en, "tr": d.label_tr }, "icon": d.icon, "hue": d.hue, "brief": d.sens.brief }))
        .collect();
    json!({ "caps": caps, "workspaces": list, "saved": saved, "error_count": loaded.errors.len() })
}

/// Caps recorded in the current defs.json (kept by CLI syncs; the daemon passes fresh ones).
pub fn current_caps(paths: &Paths) -> Value {
    util::read_limited(&paths.defs_json(), 1024 * 1024)
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .and_then(|v| v.get("caps").cloned())
        .unwrap_or_else(|| json!({ "shell": [], "mcp": [] }))
}

pub fn sync(paths: &Paths, hypr: Option<&Hypr>, reload: bool, caps: Option<Value>) -> Result<(Loaded, SyncReport), String> {
    util::ensure_dir(&paths.state).map_err(|e| e.to_string())?;
    let loaded = defs::load_all(paths);
    let _lock = util::lock_file(&paths.state_lock(), false).ok().flatten();

    // Last confirmed sensitive fields, used when a user file changes outside Settings.
    for d in loaded.defs.iter().filter(|d| d.confirmed) {
        let p = paths.confirmed_dir().join(format!("{}.json", d.name));
        let data = serde_json::to_vec_pretty(&d.eff).unwrap_or_default();
        if std::fs::read(&p).ok().as_deref() != Some(&data[..]) {
            util::write_atomic(&p, &data).map_err(|e| e.to_string())?;
        }
    }

    let text = layout::generate(&loaded.defs, &loaded.allow);
    let (ws_lines, skipped) = layout::parse(&text);
    if ws_lines != loaded.defs.len() || skipped != 0 {
        return Err(format!("internal: generated layout.txt failed its own grammar ({skipped} lines)"));
    }
    let layout_changed = std::fs::read_to_string(paths.layout_txt()).ok().as_deref() != Some(text.as_str());
    if layout_changed {
        util::write_atomic(&paths.layout_txt(), text.as_bytes()).map_err(|e| e.to_string())?;
    }

    let caps = caps.unwrap_or_else(|| current_caps(paths));
    let dj = serde_json::to_vec_pretty(&defs_json(&loaded, &caps)).unwrap_or_default();
    let defs_changed = std::fs::read(paths.defs_json()).ok().as_deref() != Some(&dj[..]);
    if defs_changed {
        util::write_atomic(&paths.defs_json(), &dj).map_err(|e| e.to_string())?;
    }
    drop(_lock);
    if defs_changed {
        seed_fixed(paths, &caps);
        if loaded.defs.iter().any(|d| !d.eff.seed.is_empty()) {
            seed_tiles(paths, &caps);
        }
    }

    let no_reload = std::env::var_os("OS_WS_NO_RELOAD").is_some();
    let mut reloaded = false;
    if layout_changed && reload && !no_reload {
        if let Some(h) = hypr {
            reloaded = h.reload().is_ok();
        }
    }
    Ok((loaded, SyncReport { layout_changed, reloaded, defs_changed }))
}

/// The catalog tiles an accepted workspace starts with (`[[tiles.seed]]`): os-mcp places the ones it
/// never placed. It tries each tile's source once, which can take seconds, so it runs in the background
/// (absolute path, no stdin or output) and keeps its own ledger and lock.
fn seed_tiles(paths: &Paths, caps: &Value) {
    let has = caps["mcp"].as_array().is_some_and(|a| a.iter().any(|c| c == "seed_tiles"));
    if !has || !paths.mcp.is_file() {
        return;
    }
    let spawned = std::process::Command::new(&paths.mcp)
        .arg("seed-tiles")
        .arg("--defs")
        .arg(paths.defs_json())
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
    util::log(paths, if spawned.is_ok() { "os-mcp seed-tiles started" } else { "os-mcp seed-tiles could not start" });
    // The daemon lives on: reap the child when it ends (a CLI sync exits first; init reaps it then).
    if let Ok(mut child) = spawned {
        std::thread::spawn(move || {
            let _ = child.wait();
        });
    }
}

/// Fixed tiles (docs 10.3): once os-mcp reports `seed_fixed`, let it create/update the
/// `[[tiles.fixed]]` tiles from defs.json. Absolute path, stdin closed, 2 s limit.
fn seed_fixed(paths: &Paths, caps: &Value) {
    let has = caps["mcp"].as_array().map(|a| a.iter().any(|c| c == "seed_fixed")).unwrap_or(false);
    if !has || !paths.mcp.is_file() {
        return;
    }
    let child = std::process::Command::new(&paths.mcp)
        .arg("seed-fixed")
        .arg("--defs")
        .arg(paths.defs_json())
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
    let Ok(mut child) = child else { return };
    let start = std::time::Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(st)) => {
                util::log(paths, &format!("os-mcp seed-fixed exited ({st})"));
                return;
            }
            Ok(None) if start.elapsed() < std::time::Duration::from_secs(2) => {
                std::thread::sleep(std::time::Duration::from_millis(20))
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                util::log(paths, "os-mcp seed-fixed timed out");
                return;
            }
        }
    }
}
