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

#[derive(Clone, Debug, Default)]
pub struct Area {
    pub monitor: String,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// Usable area of the first monitor: monitor box minus reserved (dock) and `general:gaps_out`.
pub fn work_area(h: &Hypr) -> Option<Area> {
    let mons = h.json("j/monitors").ok()?;
    let m = mons.as_array()?.iter().min_by_key(|m| m["id"].as_i64().unwrap_or(0))?.clone();
    let scale = m["scale"].as_f64().unwrap_or(1.0).max(0.1);
    let (lw, lh) = (m["width"].as_f64()? / scale, m["height"].as_f64()? / scale);
    let r: Vec<f64> = m["reserved"].as_array().map(|a| a.iter().map(|x| x.as_f64().unwrap_or(0.0)).collect()).unwrap_or_default();
    let res = |i: usize| r.get(i).copied().unwrap_or(0.0);
    // gaps_out css: "top right bottom left"
    let g: Vec<f64> = h
        .json("j/getoption general:gaps_out")
        .ok()
        .and_then(|v| v["css"].as_str().map(|s| s.split_whitespace().filter_map(|x| x.parse().ok()).collect()))
        .unwrap_or_default();
    let gap = |i: usize| g.get(i).copied().or_else(|| g.first().copied()).unwrap_or(0.0);
    Some(Area {
        monitor: m["name"].as_str().unwrap_or("").to_string(),
        x: m["x"].as_f64().unwrap_or(0.0) + res(0) + gap(3),
        y: m["y"].as_f64().unwrap_or(0.0) + res(1) + gap(0),
        w: lw - res(0) - res(2) - gap(1) - gap(3),
        h: lh - res(1) - res(3) - gap(0) - gap(2),
    })
}

/// Pixel box of the tile region of a definition (`full` = the whole area).
pub fn region_box(d: &Def, area: &Area) -> Value {
    let mut x = area.x;
    let mut w = area.w;
    if d.region != "full" {
        for (slot, f) in &d.columns {
            if *slot == d.region {
                w = area.w * f;
                break;
            }
            x += area.w * f;
        }
    }
    json!({ "name": d.region, "monitor": area.monitor, "x": x.round(), "y": area.y.round(), "w": w.round(), "h": area.h.round() })
}

pub fn defs_json(loaded: &Loaded, area: Option<&Area>, caps: &Value) -> Value {
    let mut list = Vec::new();
    let mut sorted: Vec<&Def> = loaded.defs.iter().collect();
    sorted.sort_by_key(|d| d.index);
    for d in sorted {
        let region = match area {
            Some(a) => region_box(d, a),
            None => json!({ "name": d.region }),
        };
        list.push(json!({
            "name": d.name, "index": d.index, "label": { "en": d.label_en, "tr": d.label_tr }, "icon": d.icon,
            "hue": d.hue,
            "mode": d.mode.as_str(),
            "columns": d.columns.iter().map(|(s, f)| json!({ "slot": s, "fraction": f })).collect::<Vec<_>>(),
            "default_slot": d.default_slot,
            "compose": if d.compose_manual { "manual" } else { "on_entry" },
            "refresh_ttl": d.ttl_text,
            "confirmed": d.confirmed,
            "tiles": { "policy": d.policy.as_str(), "max": d.max, "show_global": d.show_global, "pinned": d.pinned,
                       "region": region, "fixed": d.eff.fixed },
        }));
    }
    json!({ "caps": caps, "workspaces": list, "error_count": loaded.errors.len() })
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

    let area = hypr.and_then(work_area);
    let caps = caps.unwrap_or_else(|| current_caps(paths));
    let dj = serde_json::to_vec_pretty(&defs_json(&loaded, area.as_ref(), &caps)).unwrap_or_default();
    let defs_changed = std::fs::read(paths.defs_json()).ok().as_deref() != Some(&dj[..]);
    if defs_changed {
        util::write_atomic(&paths.defs_json(), &dj).map_err(|e| e.to_string())?;
    }
    drop(_lock);
    if defs_changed {
        seed_fixed(paths, &caps);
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
