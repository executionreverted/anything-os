//! Intent workspaces (docs/workspaces.md 10, 18.6).
//! - `workspace` on tiles: render_ui takes a workspace name from defs.json (or "all") and writes
//!   `view["workspace"]`; list_ui filters and tags by it. A workspace has no tile limit: a tile is never
//!   refused for the count (`tiles.compose_hint` only tells the composer how many to make by itself).
//! - The composer profile (`OS_MCP_PROFILE=composer`): only tile_kit, tile_patch, tile_recall, render_ui,
//!   remove_ui, list_ui, workspace_state and workspace_mark_composed; a workspace is required, ids start with
//!   `ws-<workspace>-`, `source.command` and `${SECRET}` headers are refused and `source.url` must pass the
//!   URL rules of section 4.5.
//! - Workspace tools that shell out to `os-ws` with argv. Definition changes are only ever proposals:
//!   the user accepts them in the shell. A new workspace is proposed whole (`workspace_create`): its
//!   brief, the agent's instructions for it, its catalog tiles (`[[tiles.seed]]`), apps, columns and tabs.
//! - `os-mcp seed-fixed --defs <defs.json>`: the fixed `[[tiles.fixed]]` tiles as normal tiles with a
//!   `file` source (the shell reads ~/todo.md or the confirmed file itself).
//! - `os-mcp seed-tiles --defs <defs.json>`: the seeded catalog tiles of accepted workspaces, each placed
//!   once (`seeded.json` remembers them, so a tile the user removes stays removed).
use crate::artifact::{self, all_views};
use crate::paths::{home_dir, now_secs, ui_lang};
use crate::registry::{arg, object, ok, opt, Outcome, Tool};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// What this os-mcp supports; os-ws runs `os-mcp --caps` (section 7.3).
pub const CAPS: &[&str] = &["workspace_field", "composer_profile", "seed_fixed", "seed_tiles"];

/// Tools the composer profile exposes.
pub const COMPOSER_TOOLS: &[&str] = &["tile_kit", "tile_catalog", "tile_spec", "tile_patch", "tile_recall", "render_ui", "remove_ui", "list_ui", "workspace_state", "workspace_mark_composed"];

/// Workspace bookkeeping the OS agent's turns are not offered: the composer's own tools, and the list,
/// whose names the other tools' schemas carry.
pub const COMPOSER_ONLY: &[&str] = &["workspace_list", "workspace_state", "workspace_mark_composed"];

pub fn composer() -> bool {
    std::env::var("OS_MCP_PROFILE").ok().as_deref() == Some("composer")
}

fn state_dir() -> PathBuf {
    std::env::var_os("OS_WS_STATE_DIR").filter(|v| !v.is_empty()).map(PathBuf::from).unwrap_or_else(|| home_dir().join(".local/state/os/workspaces"))
}

fn os_ws_bin() -> PathBuf {
    std::env::var_os("OS_WS_BIN").filter(|v| !v.is_empty()).map(PathBuf::from).unwrap_or_else(|| PathBuf::from(crate::prefix::bin("os-ws")))
}

fn read_defs(path: &Path) -> Value {
    std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null)
}

/// The names of the workspaces defined in defs.json.
fn defined() -> Vec<String> {
    read_defs(&state_dir().join("defs.json"))["workspaces"]
        .as_array()
        .map(|a| a.iter().filter_map(|w| Some(w["name"].as_str()?.to_string())).collect())
        .unwrap_or_default()
}

/// The names of the defined workspaces (rules.rs checks a rule's workspace actions against them).
pub(crate) fn defined_names() -> Vec<String> {
    defined()
}

/// The name and labels of the workspace with this number (rules.rs: a rule's workspace condition).
pub(crate) fn defined_at(index: i64) -> Vec<String> {
    let defs = read_defs(&state_dir().join("defs.json"));
    let Some(w) = defs["workspaces"].as_array().and_then(|a| a.iter().find(|w| w["index"].as_i64() == Some(index))) else { return Vec::new() };
    [&w["name"], &w["label"]["en"], &w["label"]["tr"]].iter().filter_map(|v| v.as_str()).filter(|s| !s.is_empty()).map(str::to_string).collect()
}

/// The workspace a tile is drawn on (None: the global desktop).
pub fn scope(id: &str, view: &Value) -> Option<String> {
    owner(id, view, &defined())
}

/// The workspace a tile belongs to: its field, else the longest `ws-<name>-` prefix of a defined name.
fn owner(id: &str, view: &Value, names: &[String]) -> Option<String> {
    if let Some(w) = view["workspace"].as_str().filter(|w| *w != "all") {
        return Some(w.to_string());
    }
    names.iter().filter(|n| id.starts_with(&format!("ws-{n}-"))).max_by_key(|n| n.len()).cloned()
}

// ---------------------------------------------------------------------------------------------------
// URL rules (section 4.5; the same rules as os-ws's urlcheck.rs).

fn has_encoded_run(s: &str) -> bool {
    let mut run = 0;
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"+/=_-".contains(&b) {
            run += 1;
            if run >= 32 {
                return true;
            }
        } else {
            run = 0;
        }
    }
    false
}

pub fn url_ok(url: &str) -> Result<(), String> {
    if url.len() > 300 {
        return Err("longer than 300 chars".into());
    }
    if url.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err("contains whitespace or control characters".into());
    }
    let rest = url.strip_prefix("https://").ok_or("scheme must be https")?;
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(end);
    if authority.contains('@') {
        return Err("user info is not allowed".into());
    }
    let host = match authority.rsplit_once(':') {
        Some((h, port)) if !port.is_empty() && port.len() <= 5 && port.bytes().all(|b| b.is_ascii_digit()) => h,
        Some(_) => return Err("invalid port".into()),
        None => authority,
    }
    .to_ascii_lowercase();
    if host.is_empty() || host.starts_with('[') || !host.is_ascii() {
        return Err("host must be an ASCII DNS name (punycode for others)".into());
    }
    if host.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        return Err("IP addresses are not allowed".into());
    }
    if host == "localhost" || [".local", ".localhost", ".internal"].iter().any(|s| host.ends_with(s)) || !host.contains('.') {
        return Err("local or internal hosts are not allowed".into());
    }
    if !host.split('.').all(|l| !l.is_empty() && l.len() <= 63 && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')) {
        return Err("invalid host name".into());
    }
    let (before_frag, frag) = tail.split_once('#').unwrap_or((tail, ""));
    let (path, query) = before_frag.split_once('?').unwrap_or((before_frag, ""));
    if query.len() > 128 {
        return Err("query string longer than 128 chars".into());
    }
    if path.split('/').any(has_encoded_run) || query.split('&').any(|kv| kv.split('=').any(has_encoded_run)) || has_encoded_run(frag) {
        return Err("part of the URL looks like encoded data".into());
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------------
// render_ui / remove_ui / list_ui.

/// The workspace on screen when it does not show global tiles: a tile without a workspace goes there, or
/// the user would not see it.
fn on_screen_private() -> Option<String> {
    let ws = crate::layout::on_screen_workspace()?;
    let defs = read_defs(&state_dir().join("defs.json"));
    let def = defs["workspaces"].as_array()?.iter().find(|w| w["name"].as_str() == Some(ws.as_str()))?;
    // An app workspace shows no tiles at all: a new tile goes to the global desktop instead.
    let tiles = def["type"].as_str() != Some("apps");
    (tiles && def["tiles"]["show_global"].as_bool() == Some(false) && def["tiles"]["policy"].as_str() != Some("none")).then_some(ws)
}

/// Checks render_ui's `workspace` for tile `id`. Returns the workspace to store (None = global) and, when
/// the tile went to the workspace on screen by default, the FIXED line that says so.
pub fn check_render(id: &str, args: &Value) -> Result<(Option<String>, Option<String>), String> {
    let names = defined();
    let list = || names.join(", ");
    let mut note = None;
    let ws = match arg(args, "workspace") {
        "" | "all" if composer() => return Err(format!("workspace is required here; one of: {}", list())),
        "" => match on_screen_private() {
            // An existing tile keeps where it is.
            Some(w) if artifact::read_view(id).is_none() => {
                note = Some(format!("workspace {w}: the user is on it and it does not show global tiles"));
                w
            }
            _ => return Ok((None, None)),
        },
        "all" => return Ok((None, None)),
        w => w.to_string(),
    };
    if !names.contains(&ws) {
        return Err(format!("unknown workspace \"{ws}\"; valid: all, {}", list()));
    }
    if composer() {
        if !id.starts_with(&format!("ws-{ws}-")) {
            return Err(format!("ids of this workspace start with \"ws-{ws}-\""));
        }
        if let Some(src) = opt(args, "source") {
            if src.get("command").is_some_and(|c| !c.is_null()) {
                return Err("source.command is not available while composing a workspace; use a url source".into());
            }
            if let Some(u) = src.get("url").and_then(Value::as_str) {
                url_ok(u).map_err(|e| format!("source.url: {e}"))?;
            }
            if src.get("headers").is_some_and(|h| h.to_string().contains("${")) {
                return Err("source.headers may not use ${SECRET} references here".into());
            }
        }
    }
    // No count check: a workspace holds as many tiles as the user wants (the desktop scrolls).
    Ok((Some(ws), note))
}

/// remove_ui in the composer profile: only tiles of a workspace (`ws-<name>-*`).
pub fn check_remove(id: &str) -> Result<(), String> {
    if !composer() || defined().iter().any(|n| id.starts_with(&format!("ws-{n}-"))) {
        Ok(())
    } else {
        Err("only workspace tiles (ws-<name>-...) can be removed here".into())
    }
}

/// list_ui: a tile's workspace tag, and whether it passes the `workspace` filter.
pub fn tag(id: &str, view: &Value, filter: &str) -> (String, bool) {
    let names = defined();
    let ws = owner(id, view, &names);
    let pass = match filter {
        "" => true,
        "all" => ws.is_none(),
        f => ws.as_deref() == Some(f),
    };
    (ws.map(|w| format!(" [ws: {w}]")).unwrap_or_default(), pass)
}

// ---------------------------------------------------------------------------------------------------
// Tools that shell out to os-ws.

fn os_ws(args: &[&str]) -> Result<String, String> {
    let out = Command::new(os_ws_bin()).args(args).stdin(Stdio::null()).output().map_err(|e| format!("os-ws: {e}"))?;
    let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
    match out.status.code() {
        Some(0) => Ok(stdout),
        Some(3) => Ok(if stdout.is_empty() { "nothing to do".into() } else { stdout }),
        _ => {
            let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
            Err(if err.is_empty() { format!("os-ws {} failed", args.first().unwrap_or(&"")) } else { err })
        }
    }
}

fn os_ws_json(args: &[&str]) -> Result<Value, String> {
    let mut all = vec!["--json"];
    all.extend_from_slice(args);
    serde_json::from_str(&os_ws(&all)?).map_err(|_| "os-ws: unexpected output".into())
}

fn name_arg(args: &Value) -> Result<&str, String> {
    let n = arg(args, "name");
    let ok = !n.is_empty() && n.len() <= 24 && n.starts_with(|c: char| c.is_ascii_lowercase()) && n.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    if ok && n != "all" {
        Ok(n)
    } else {
        Err("name must match ^[a-z][a-z0-9-]{0,23}$".into())
    }
}

fn workspace_list(_: &Value) -> Outcome {
    let v = os_ws_json(&["list"])?;
    let lines: Vec<String> = v["workspaces"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|w| {
            let label = w["label"][ui_lang().as_str()].as_str().filter(|l| !l.is_empty()).or_else(|| w["label"]["en"].as_str()).unwrap_or("");
            format!(
                "- {} : {} (workspace {}, type {}, {}, tiles {})",
                w["name"].as_str().unwrap_or(""),
                label,
                w["index"],
                w["type"].as_str().unwrap_or("tiles"),
                w["mode"].as_str().unwrap_or(""),
                w["policy"].as_str().unwrap_or("")
            )
        })
        .collect();
    ok(if lines.is_empty() { "No workspaces are defined.".into() } else { lines.join("\n") })
}

fn workspace_state(args: &Value) -> Outcome {
    let name = name_arg(args)?;
    let v = os_ws_json(&["show", name])?;
    let budget = os_ws_json(&["budget"]).unwrap_or(Value::Null);
    let left = budget["ws_prompts_per_day"].as_u64().unwrap_or(0).saturating_sub(budget["ws_prompts"].as_u64().unwrap_or(0));
    let names = defined();
    let tiles: Vec<String> = all_views()
        .into_iter()
        .filter(|(id, view)| owner(id, view, &names).as_deref() == Some(name))
        .map(|(id, view)| {
            let age = if view.get("source").is_some() {
                "live".to_string()
            } else {
                format!("updated {} s ago", now_secs().saturating_sub(view["updated"].as_u64().unwrap_or(0)))
            };
            format!("{id} ({}, {age})", view["size"].as_str().unwrap_or("2x1"))
        })
        .collect();
    // No brief, hints, URLs or windows here: state only.
    let state = json!({
        "name": name, "index": v["index"], "policy": v["policy"], "stale": v["stale"], "pending": v["pending"],
        "last_composed": v["last_composed"], "last_error": v["last_error"], "failures_today": v["failures_today"],
        "tiles": tiles, "budget_left_today": left,
    });
    ok(serde_json::to_string_pretty(&state).unwrap_or_default())
}

fn workspace_mark_composed(args: &Value) -> Outcome {
    let name = name_arg(args)?;
    os_ws(&["mark-composed", name])?;
    ok(format!("{name} marked as composed."))
}

fn workspace_refresh(args: &Value) -> Outcome {
    let name = name_arg(args)?;
    os_ws(&["refresh", name])?;
    ok(format!("{name} will be composed again on the next visit."))
}

fn list_text(args: &Value, key: &str) -> Result<Option<String>, String> {
    match opt(args, key) {
        None => Ok(None),
        Some(Value::Array(a)) => {
            let items: Vec<&str> = a.iter().filter_map(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).collect();
            if items.iter().any(|s| s.contains(';')) {
                return Err(format!("{key}: items may not contain ';'"));
            }
            Ok(Some(items.join(";")))
        }
        Some(_) => Err(format!("{key} must be an array of strings")),
    }
}

/// The largest logo SVG taken (os-ws checks it again, with the rest of its rules).
const LOGO_MAX: usize = 16 * 1024;

/// Logos offered by name: the built-in dot, then Lucide names of the OS icon set (os-wsfiles logo.rs).
const LOGO_NAMES: &[&str] = &[
    "dot", "house", "briefcase", "code", "terminal", "palette", "music", "gamepad-2", "scroll-text", "file-text", "sparkles", "crosshair", "image", "film", "star",
    "mail", "calendar",
];

/// The logo arguments: `icon` (a name) or `logo_svg` (a drawing). Returns the os-ws flag and its value.
fn logo_arg(args: &Value) -> Result<Option<(&'static str, String)>, String> {
    let svg = arg(args, "logo_svg").trim();
    let icon = arg(args, "icon").trim();
    if !svg.is_empty() {
        if svg.len() > LOGO_MAX {
            return Err(format!("logo_svg is larger than {} KB", LOGO_MAX / 1024));
        }
        if !svg.contains("<svg") {
            return Err("logo_svg must be an SVG document (<svg viewBox=\"0 0 24 24\">...</svg>)".into());
        }
        return Ok(Some(("logo", svg.to_string())));
    }
    if icon.is_empty() {
        return Ok(None);
    }
    if icon.len() > 24 || !icon.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-') || icon == "custom" {
        return Err(format!("icon must be dot or a Lucide icon name such as {}", LOGO_NAMES[1..].join(", ")));
    }
    Ok(Some(("icon", icon.to_string())))
}

/// Writes a logo SVG to a private scratch file for os-ws (which sanitises it and keeps its own copy).
fn svg_file(svg: &str) -> Result<PathBuf, String> {
    scratch_file("logo", "svg", svg)
}

/// Sets a workspace's logo at once (`os-ws set`): a cosmetic setting the user asked for, like a tab
/// menu choice, so it is not a proposal. os-ws refuses an SVG with scripts, links or styles.
fn set_logo(name: &str, logo: (&str, String)) -> Result<(), String> {
    match logo {
        ("logo", svg) => {
            let file = svg_file(&svg)?;
            let r = os_ws(&["set", name, "logo", &file.to_string_lossy()]);
            let _ = std::fs::remove_file(&file);
            r.map(|_| ())
        }
        (_, icon) => os_ws(&["set", name, "icon", &icon]).map(|_| ()),
    }
}

fn workspace_update(args: &Value) -> Outcome {
    let name = name_arg(args)?;
    let logo = logo_arg(args)?;
    let mut changes: Vec<(String, String)> = Vec::new();
    if let Some(t) = opt(args, "type").and_then(Value::as_str) {
        if t != "tiles" && t != "apps" {
            return Err("type must be tiles or apps".into());
        }
    }
    for key in ["brief", "agent", "refresh_ttl", "hue", "type"] {
        if let Some(v) = opt(args, key).and_then(Value::as_str) {
            changes.push((key.into(), v.to_string()));
        }
    }
    if let Some(l) = opt(args, "label").and_then(Value::as_str) {
        changes.push((format!("label.{}", ui_lang()), l.to_string()));
    }
    if let Some(h) = list_text(args, "hints")? {
        changes.push(("tiles.hints".into(), h));
    }
    if let Some(u) = list_text(args, "urls")? {
        for url in u.split(';').filter(|s| !s.is_empty()) {
            url_ok(url).map_err(|e| format!("urls: {url}: {e}"))?;
        }
        changes.push(("browser.urls".into(), u));
    }
    if let Some(e) = opt(args, "enabled").and_then(Value::as_bool) {
        changes.push(("enabled".into(), e.to_string()));
    }
    if changes.is_empty() && logo.is_none() {
        return Err("nothing to change: give brief, agent, label, hue, type, hints, urls, refresh_ttl, enabled, icon or logo_svg".into());
    }
    let mut said = Vec::new();
    if let Some(l) = logo {
        set_logo(name, l)?;
        said.push(format!("The logo of {name} is set (its tab shows it now; the tab's menu > Logo changes it back)."));
    }
    for (key, value) in &changes {
        os_ws(&["propose", name, key, value])?;
    }
    if !changes.is_empty() {
        said.push(format!(
            "Proposed a change to {name} ({}). The user decides in the shell; nothing changes until they accept it.",
            changes.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>().join(", ")
        ));
    }
    ok(said.join(" "))
}

/// The app ids of the launch allowlist (`/etc/os/workspaces/apps.toml`, `[apps.<id>]`), without the
/// browser (its tabs are `urls`).
fn allowed_apps() -> Vec<String> {
    let dir = std::env::var_os("OS_WS_DEFAULTS_DIR").filter(|v| !v.is_empty()).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/etc/os/workspaces"));
    let text = std::fs::read_to_string(dir.join("apps.toml")).unwrap_or_default();
    text.lines()
        .filter_map(|l| l.trim().strip_prefix("[apps.")?.strip_suffix(']').map(str::to_string))
        .filter(|id| id != "browser")
        .collect()
}

/// Catalog tiles a new workspace starts with: each `{entry, params?, size?, id?}` checked against the
/// catalog (the entry exists, its params expand into a tile) and written with the entry's own id.
fn seed_arg(name: &str, args: &Value) -> Result<Vec<Value>, String> {
    let Some(list) = opt(args, "tiles") else { return Ok(Vec::new()) };
    let list = list.as_array().ok_or("tiles must be a list of {entry, params?, size?}")?;
    if list.len() > SEED_MAX {
        return Err(format!("tiles: at most {SEED_MAX}"));
    }
    let mut out: Vec<Value> = Vec::new();
    for t in list {
        let entry = crate::catalog::find(arg(t, "entry")).map_err(|e| format!("tiles: {e} (tile_catalog lists the ids)"))?;
        let size = arg(t, "size");
        if !size.is_empty() && !crate::tiles::SIZES.contains(&size) {
            return Err(format!("tiles: {}: size is one of {}", entry.id, crate::tiles::SIZES.join(", ")));
        }
        let mut call = json!({ "entry": entry.id });
        for k in ["params", "size"] {
            if let Some(v) = opt(t, k) {
                call[k] = v.clone();
            }
        }
        // The same expansion tile_kit does: a bad param or size fails here, not after the user accepts.
        crate::kits::to_args(&call).map_err(|e| format!("tiles: {}: {e}", entry.id))?;
        let id = match arg(t, "id") {
            "" => format!("ws-{name}-{}", entry.id),
            id if id.starts_with(&format!("ws-{name}-")) && artifact::slug_ok(id) => id.to_string(),
            _ => return Err(format!("tiles: an id starts with ws-{name}-")),
        };
        if out.iter().any(|s| s["id"] == id.as_str()) {
            return Err(format!("tiles: {id} twice (give the second one its own id)"));
        }
        call["id"] = json!(id);
        out.push(call);
    }
    Ok(out)
}

/// The most catalog tiles a proposal seeds (os-ws `defs::SEED_MAX`).
const SEED_MAX: usize = 12;

/// The JSON spec `os-ws propose-new --spec` builds the rest of the definition from.
fn create_spec(name: &str, args: &Value) -> Result<Value, String> {
    let mut spec = serde_json::Map::new();
    let label = arg(args, "label").trim();
    if !label.is_empty() {
        spec.insert("label".into(), json!({ ui_lang(): label }));
    }
    let kind = match arg(args, "type") {
        "" | "tiles" => "tiles",
        "apps" => "apps",
        t => return Err(format!("type {t} is not tiles or apps")),
    };
    spec.insert("type".into(), json!(kind));
    let agent = arg(args, "agent").trim();
    if agent.chars().count() > 800 {
        return Err("agent: at most 800 characters".into());
    }
    if !agent.is_empty() {
        spec.insert("agent".into(), json!(agent));
    }
    let apps: Vec<Value> = match opt(args, "apps") {
        None => Vec::new(),
        Some(Value::Array(a)) => a
            .iter()
            .map(|x| match x {
                Value::String(s) => Ok(json!({ "app": s })),
                Value::Object(_) if !arg(x, "app").is_empty() => {
                    let mut o = json!({ "app": arg(x, "app") });
                    if !arg(x, "slot").is_empty() {
                        o["slot"] = json!(arg(x, "slot"));
                    }
                    Ok(o)
                }
                _ => Err("apps: each is an app id or {app, slot}".to_string()),
            })
            .collect::<Result<_, _>>()?,
        Some(_) => return Err("apps must be a list".into()),
    };
    let known = allowed_apps();
    for a in &apps {
        let id = arg(a, "app");
        // A desktop entry id is checked by os-ws; the allowlist is named here for the model.
        if id == "browser" {
            return Err("apps: the browser opens with urls, not as an app".into());
        }
        if !known.is_empty() && !known.iter().any(|k| k == id) && !id.contains('.') && !std::path::Path::new(&format!("/usr/share/applications/{id}.desktop")).exists() {
            return Err(format!("apps: {id} is not an allowed app (allowlist: {}; or a desktop entry id)", known.join(", ")));
        }
    }
    if !apps.is_empty() {
        // A tile board opens its apps too: the workspace is both.
        if kind == "tiles" {
            spec.insert("open_apps".into(), json!(true));
        }
        spec.insert("apps".into(), Value::Array(apps));
    }
    if let Some(c) = list_text(args, "columns")? {
        spec.insert("columns".into(), json!(c.split(';').collect::<Vec<_>>()));
        if !arg(args, "default_slot").is_empty() {
            spec.insert("default_slot".into(), json!(arg(args, "default_slot")));
        }
    }
    if let Some(u) = list_text(args, "urls")? {
        let urls: Vec<&str> = u.split(';').filter(|s| !s.is_empty()).collect();
        for url in &urls {
            url_ok(url).map_err(|e| format!("urls: {url}: {e}"))?;
        }
        spec.insert("urls".into(), json!(urls));
    }
    if let Some(h) = list_text(args, "hints")? {
        spec.insert("hints".into(), json!(h.split(';').filter(|s| !s.is_empty()).collect::<Vec<_>>()));
    }
    if let Some(l) = list_text(args, "local")? {
        spec.insert("local".into(), json!(l.split(';').filter(|s| !s.is_empty()).collect::<Vec<_>>()));
    }
    let seed = seed_arg(name, args)?;
    // With tiles of its own the workspace is what the user agreed to: the composer adds to it only when
    // asked to keep it fresh (`compose`).
    let compose = opt(args, "compose").and_then(Value::as_bool).unwrap_or(seed.is_empty());
    spec.insert("policy".into(), json!(if compose { "agent" } else { "fixed" }));
    if !seed.is_empty() {
        spec.insert("seed".into(), Value::Array(seed));
        // Its own desktop: Home's tiles stay on Home, and a tile made while it is on screen goes to it.
        spec.insert("show_global".into(), json!(false));
    }
    Ok(Value::Object(spec))
}

/// A private scratch file (mode 0600) for os-ws to read.
fn scratch_file(stem: &str, ext: &str, text: &str) -> Result<PathBuf, String> {
    let path = std::env::temp_dir().join(format!("os-mcp-{stem}-{}-{}.{ext}", std::process::id(), now_secs()));
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    use std::io::Write;
    o.open(&path).and_then(|mut f| f.write_all(text.as_bytes())).map_err(|e| format!("{stem}: {e}"))?;
    Ok(path)
}

/// What a proposal holds, in one line for the agent's reply.
fn summary(spec: &Value) -> String {
    let mut parts = Vec::new();
    if let Some(s) = spec["seed"].as_array() {
        parts.push(format!("{} tiles ({})", s.len(), s.iter().filter_map(|t| t["entry"].as_str()).collect::<Vec<_>>().join(", ")));
    }
    if let Some(a) = spec["apps"].as_array() {
        parts.push(format!("apps {}", a.iter().filter_map(|t| t["app"].as_str()).collect::<Vec<_>>().join(", ")));
    }
    if let Some(u) = spec["urls"].as_array() {
        parts.push(format!("{} browser tabs", u.len()));
    }
    if spec.get("agent").is_some() {
        parts.push("agent instructions".into());
    }
    if parts.is_empty() {
        "no tiles, apps or agent instructions: an empty workspace the composer fills from the brief".into()
    } else {
        parts.join("; ")
    }
}

fn workspace_create(args: &Value) -> Outcome {
    let name = name_arg(args)?;
    // os-ws gives a new workspace the lowest free number; an index is only a wish.
    let brief = arg(args, "brief");
    let spec = create_spec(name, args)?;
    let mut argv = vec!["propose-new".to_string(), name.to_string(), "--brief".into(), brief.to_string()];
    match arg(args, "mode") {
        // Windows side by side when it opens apps, else they float over the tiles.
        "" if spec.get("apps").is_some() => argv.extend(["--mode".into(), "tiled".into()]),
        "" => {}
        m @ ("floating" | "tiled" | "monocle") => argv.extend(["--mode".into(), m.to_string()]),
        m => return Err(format!("mode {m} is not one of floating, tiled, monocle")),
    }
    // Without a hue os-ws picks one no other workspace uses.
    let hue = arg(args, "hue");
    if !hue.is_empty() {
        argv.extend(["--hue".into(), hue.to_string()]);
    }
    let logo = logo_arg(args)?;
    let mut scratch = vec![scratch_file("spec", "json", &spec.to_string())?];
    argv.extend(["--spec".into(), scratch[0].to_string_lossy().into_owned()]);
    match logo {
        Some(("logo", svg)) => match svg_file(&svg) {
            Ok(file) => {
                argv.extend(["--logo".into(), file.to_string_lossy().into_owned()]);
                scratch.push(file);
            }
            Err(e) => {
                let _ = std::fs::remove_file(&scratch[0]);
                return Err(e);
            }
        },
        Some((_, icon)) => argv.extend(["--icon".into(), icon]),
        None => {}
    }
    let refs: Vec<&str> = argv.iter().map(String::as_str).collect();
    let r = os_ws(&refs);
    for f in scratch {
        let _ = std::fs::remove_file(f);
    }
    r?;
    ok(format!(
        "Proposed a new workspace {name} on the lowest free number: {}. The user accepts or rejects it in the shell; \
         on accept its tiles are placed and its apps open when they go there.",
        summary(&spec)
    ))
}

/// The workspace's plate colour: its tab, overview card and switch hint carry it.
fn hue_schema() -> Value {
    json!({ "type": "string", "enum": crate::plates::PLATES,
            "description": "plate colour of its tab and cards; pick one the other workspaces do not use (omit: one is picked)" })
}

/// A workspace's logo: a name, or a drawing the agent makes.
fn icon_schema() -> Value {
    json!({ "type": "string", "description": format!("its logo: dot (the round dot) or a Lucide icon name: {}", LOGO_NAMES[1..].join(", ")) })
}

fn logo_svg_schema() -> Value {
    json!({ "type": "string", "description": "a logo you draw instead of an icon: one small monochrome SVG (viewBox 0 0 24 24, max 16 KB) of \
        path, circle, ellipse, rect, line, polyline, polygon and g with presentation attributes (fill, stroke, stroke-width, transform). \
        No style, script, text, image, links or url(); colours are ignored (it is drawn in the tab's ink). Strokes ~2 wide read best." })
}

fn name_schema() -> Value {
    let names = defined();
    json!({ "type": "string", "description": format!("workspace name: {}", names.join(", ")) })
}

pub const TOOLS: &[Tool] = &[
    Tool {
        name: "workspace_list",
        describe: || "Lists the intent workspaces (Super+1..9): name, label, number, layout and tile policy.".into(),
        schema: || object(json!({}), &[]),
        run: workspace_list,
    },
    Tool {
        name: "workspace_state",
        describe: || "State of one workspace: its tiles, whether it is stale or being composed, the last error and the compose budget left today.".into(),
        schema: || object(json!({ "name": name_schema() }), &["name"]),
        run: workspace_state,
    },
    Tool {
        name: "workspace_mark_composed",
        describe: || "Marks a workspace as composed (its tiles are up to date).".into(),
        schema: || object(json!({ "name": name_schema() }), &["name"]),
        run: workspace_mark_composed,
    },
    Tool {
        name: "workspace_refresh",
        describe: || "Marks a workspace stale, so its tiles are composed again on the next visit.".into(),
        schema: || object(json!({ "name": name_schema() }), &["name"]),
        run: workspace_refresh,
    },
    Tool {
        name: "workspace_update",
        describe: || {
            "Proposes a change to a workspace definition (what it is for, how you behave on it, its label, its type tiles \
             or apps, tile hints, browser URLs, refresh interval, enabled) as a proposal: the user sees the difference in the shell and accepts or rejects it. \
             Its logo (icon or logo_svg, a drawing of your own) is set at once, as the user asked. Apps, web access \
             and local data are set by the user in Settings."
                .into()
        },
        schema: || {
            object(
                json!({
                    "name": name_schema(),
                    "brief": { "type": "string", "description": "what the workspace is for, in the user's words (max 600 chars)" },
                    "agent": agent_schema(),
                    "label": { "type": "string", "description": "label in the UI language" },
                    "hue": hue_schema(),
                    "hints": { "type": "array", "items": { "type": "string" }, "description": "what tiles fit, each naming a data source (max 6)" },
                    "urls": { "type": "array", "items": { "type": "string" }, "description": "https URLs opened on entry (max 8)" },
                    "refresh_ttl": { "type": "string", "description": "4h, 12h, daily or never" },
                    "type": { "type": "string", "enum": ["tiles", "apps"], "description": "tiles: a tile board like Home (the agent composes tiles, no apps launched); apps: its apps open on entry over an empty desktop" },
                    "enabled": { "type": "boolean" },
                    "icon": icon_schema(),
                    "logo_svg": logo_svg_schema()
                }),
                &["name"],
            )
        },
        run: workspace_update,
    },
    Tool {
        name: "workspace_create",
        describe: || CREATE_ABOUT.into(),
        schema: || {
            let apps = allowed_apps();
            object(
                json!({
                    "name": { "type": "string", "description": "a new short lowercase name (^[a-z][a-z0-9-]{0,23}$), not one in use" },
                    "index": { "type": "integer", "description": "ignored: a new workspace always takes the lowest free number 1-9" },
                    "label": { "type": "string", "description": "its label in the UI language (max 32 chars)" },
                    "brief": { "type": "string", "description": "what it is for, in the user's words, with the projects and stack they named (max 600 chars)" },
                    "agent": agent_schema(),
                    "type": { "type": "string", "enum": ["tiles", "apps"], "description": "tiles (default): a tile board that also opens the apps you list; apps: only its apps, no tiles" },
                    "tiles": {
                        "type": "array", "maxItems": SEED_MAX,
                        "description": "catalog tiles it starts with (tile_catalog finds ids): e.g. gh-repo/gh-ci/gh-issues/gh-tracker with params {repo: \"owner/name\"}, gh-my-prs, gh-review, coding-agents, processes, load, launch, notes-recent, notes-daily, notepad, todo, pomodoro, agent-now",
                        "items": { "type": "object", "properties": {
                            "entry": { "type": "string", "description": "a tile_catalog id" },
                            "params": { "type": "object", "description": "the entry's params (tile_catalog shows them), e.g. {repo}" },
                            "size": { "type": "string", "enum": crate::tiles::SIZES },
                            "id": { "type": "string", "description": "only for a second tile of the same entry: ws-<name>-<something>" }
                        }, "required": ["entry"] }
                    },
                    "apps": {
                        "type": "array", "maxItems": 6,
                        "description": format!("apps it opens on entry: {} (or a desktop entry id from /usr/share/applications, e.g. code, zed)", apps.join(", ")),
                        "items": { "type": "object", "properties": {
                            "app": { "type": "string" },
                            "slot": { "type": "string", "description": "a column of `columns` (default: the first)" }
                        }, "required": ["app"] }
                    },
                    "columns": { "type": "array", "items": { "type": "string" }, "description": "window columns for its apps, \"slot:fraction\" adding up to 1, e.g. [\"main:0.6\", \"side:0.4\"]" },
                    "urls": { "type": "array", "items": { "type": "string" }, "description": "https browser tabs it opens on entry (docs, dashboards; max 8)" },
                    "hints": { "type": "array", "items": { "type": "string" }, "description": "what else the composer may add, each naming a data source (max 6, 80 chars each)" },
                    "local": { "type": "array", "items": { "type": "string", "enum": ["todo", "projects"] }, "description": "local data the composer may read" },
                    "compose": { "type": "boolean", "description": "the composer keeps adding tiles on entry (default: only when no tiles are given)" },
                    "mode": { "type": "string", "enum": ["floating", "tiled", "monocle"], "description": "window layout (default: tiled when it opens apps, else floating)" },
                    "hue": hue_schema(),
                    "icon": icon_schema(),
                    "logo_svg": logo_svg_schema()
                }),
                &["name", "brief"],
            )
        },
        run: workspace_create,
    },
];

/// workspace_create's description: the interview comes before the call.
pub const CREATE_ABOUT: &str = "Proposes a complete new workspace on the lowest free number 1-9 as ONE proposal the user accepts in the shell: \
name, label, logo and hue, the brief, how you behave on it (agent), the catalog tiles it starts with, the apps and browser tabs \
it opens and their columns. Accepting places the tiles and opens the apps on entry. Never propose an empty workspace for a \
request like \"make me a dev workspace\". BEFORE calling: 1) look up what you know: memory_search (stack, projects, editor, \
tools, preferences), timeline_search over the last days, windows, and git folders in ~, ~/code, ~/src, ~/projects; \
2) unless the request already says it all, ask in ONE short message (offer_choices with \"Use these\" / \"Change something\" \
for the reply) 3-4 questions, each with the default you inferred: main stack and projects (which repo), tools used most \
(editor, terminal, browser tabs, docs), how you should behave there (terse or chatty, act or ask first, coding agent \
preferences), any special request; 3) then call this once with everything, and memory_save the answers that last.";

/// The per-workspace instructions: what the agent is told while the workspace is on screen.
fn agent_schema() -> Value {
    json!({ "type": "string", "description": "how you behave while this workspace is on screen, in the user's terms (max 800 chars): \
        tone (terse, explain), act or ask first, which coding agent and how, what to watch for, what not to do" })
}

// ---------------------------------------------------------------------------------------------------
// seed-fixed (section 10.3).

/// The view.json of a fixed `file` tile, or None when the entry is not acceptable.
pub fn fixed_view(ws: &str, label: &str, f: &Value) -> Option<Value> {
    let id = f["id"].as_str()?;
    let path = f["path"].as_str()?;
    if f["kind"].as_str() != Some("file") || !id.starts_with(&format!("ws-{ws}-")) || !artifact::slug_ok(id) {
        return None;
    }
    if !path.starts_with("~/") || path.contains("..") || path.len() > 128 {
        return None;
    }
    let size = f["size"].as_str().filter(|s| crate::tiles::SIZES.contains(s) || *s == "4x1").unwrap_or("2x1");
    let file = path.rsplit('/').next().unwrap_or(path);
    let stem = file.split('.').next().unwrap_or(file);
    let title = if label.is_empty() { stem.to_string() } else { format!("{label} {stem}") };
    Some(json!({
        "id": id, "kind": "tile", "title": title, "size": size, "workspace": ws,
        "spec": { "type": "List", "props": { "items": "{{lines}}" } },
        "source": { "file": path, "every": 30 },
    }))
}

/// `os-mcp seed-fixed --defs <path>`: creates or updates the fixed tiles of every workspace.
pub fn seed_fixed(defs_path: &str) -> Result<String, String> {
    let defs = read_defs(Path::new(defs_path));
    let list = defs["workspaces"].as_array().ok_or("defs.json has no workspaces")?;
    let mut written = 0;
    for w in list {
        let Some(ws) = w["name"].as_str() else { continue };
        let label = w["label"][ui_lang().as_str()].as_str().filter(|l| !l.is_empty()).or_else(|| w["label"]["en"].as_str()).unwrap_or("");
        for f in w["tiles"]["fixed"].as_array().into_iter().flatten() {
            let Some(mut view) = fixed_view(ws, label, f) else { continue };
            if f["path"].as_str() == Some("~/todo.md") {
                create_private(&home_dir().join("todo.md"));
            }
            let id = view["id"].as_str().unwrap_or_default().to_string();
            let same = artifact::read_view(&id).map(|mut old| {
                old.as_object_mut().map(|o| o.remove("updated"));
                old == view
            });
            if same == Some(true) {
                continue;
            }
            view["updated"] = json!(now_secs());
            artifact::write_view(&id, &view)?;
            written += 1;
        }
    }
    Ok(format!("{written} fixed tile(s) written"))
}

// ---------------------------------------------------------------------------------------------------
// seed-tiles: the catalog tiles an accepted workspace starts with.

/// The ids already seeded, per workspace: a tile is placed once, so one the user removed stays gone.
fn seeded_path() -> PathBuf {
    state_dir().join("seeded.json")
}

/// Setup's marker (os-shell onboard.rs): setup finished or was skipped, or the shell found a home in use
/// before and never opened it.
fn setup_done() -> bool {
    home_dir().join(".local/state/os/onboarded").is_file()
}

/// Whether workspace `ws` starts fresh: nothing in ~/artifacts but the layout files (`.…`), tiles of other
/// workspaces (setup's starters, `ws-<other>-…`) and this workspace's own seeds (`own`). A tile the user
/// or the agent made, or an older tile of this workspace (Home's todo), means the desktop was in use.
fn starts_fresh(ws: &str, own: &[&str]) -> bool {
    let prefix = format!("ws-{ws}-");
    let Ok(dir) = std::fs::read_dir(crate::paths::artifacts_dir()) else { return true };
    !dir.flatten().any(|e| {
        let name = e.file_name().to_string_lossy().to_string();
        !name.starts_with('.') && (!name.starts_with("ws-") || name.starts_with(&prefix)) && !own.contains(&name.as_str())
    })
}

/// `os-mcp seed-tiles --defs <defs.json>`: places every `tiles.seed` entry of the (confirmed) definitions
/// that was never placed: the catalog entry through tile_kit's own path, on its workspace. os-ws runs
/// it in the background after a sync changed defs.json (a source is tried once per tile, which may take
/// seconds); the shell runs it when setup ends. Returns what it placed and what failed.
///
/// A `fresh` entry (Home's starter) waits for setup to end, so it is placed in the language setup chose
/// (the run that skips it does not record it); then it is placed only on a fresh desktop
/// ([`starts_fresh`]): an install in use before records it as done without placing it.
pub fn seed_tiles(defs_path: &str) -> Result<String, String> {
    let defs = read_defs(Path::new(defs_path));
    let list = defs["workspaces"].as_array().ok_or("defs.json has no workspaces")?;
    let _lock = SeedLock::take()?;
    let mut ledger = read_defs(&seeded_path());
    if !ledger.is_object() {
        ledger = json!({});
    }
    let (mut placed, mut failed) = (Vec::new(), Vec::new());
    let setup = setup_done();
    for w in list {
        let Some(ws) = w["name"].as_str() else { continue };
        let seeds = w["tiles"]["seed"].as_array().map_or(&[][..], Vec::as_slice);
        let own: Vec<&str> = seeds.iter().filter_map(|s| s["id"].as_str()).collect();
        // Decided once, before this run places anything.
        let fresh = setup && starts_fresh(ws, &own);
        for s in seeds {
            let Some(id) = s["id"].as_str().filter(|id| id.starts_with(&format!("ws-{ws}-")) && artifact::slug_ok(id)) else { continue };
            let done = ledger[ws].as_array().is_some_and(|a| a.iter().any(|x| x == id));
            if done {
                continue;
            }
            let starter = s["fresh"] == true;
            if starter && !setup {
                continue;
            }
            if artifact::read_view(id).is_none() && (fresh || !starter) {
                let mut call = json!({ "entry": s["entry"], "id": id, "workspace": ws });
                for k in ["params", "size", "cell"] {
                    if let Some(v) = s.get(k).filter(|v| !v.is_null()) {
                        call[k] = v.clone();
                    }
                }
                // At its cell, when the workspace gives one (a fresh Home's starter is laid out so).
                match crate::kits::prepare(&call).and_then(crate::tiles::place_at_cell) {
                    Ok(_) => placed.push(id.to_string()),
                    Err(e) => failed.push(format!("{id}: {e}")),
                }
            }
            // Placed, there already, not for a desktop in use, or failed for good (the entry or its
            // params): never again.
            if !ledger[ws].is_array() {
                ledger[ws] = json!([]);
            }
            ledger[ws].as_array_mut().expect("array").push(json!(id));
        }
    }
    let text = serde_json::to_string_pretty(&ledger).unwrap_or_default();
    write_private(&seeded_path(), &text)?;
    let mut out = format!("{} seeded tile(s) placed", placed.len());
    for f in &failed {
        out.push_str(&format!("\nfailed: {f}"));
    }
    Ok(out)
}

/// One seeder at a time (two syncs in a row may each start one, setup's end another); a lock older than a
/// minute is stale. A second seeder waits for the first (up to 30 s), then reads the ledger it left: the
/// run setup's end starts must not be lost to the daemon's.
struct SeedLock(PathBuf);

impl SeedLock {
    fn take() -> Result<SeedLock, String> {
        let path = state_dir().join("seed.lock");
        let _ = std::fs::create_dir_all(state_dir());
        let start = std::time::Instant::now();
        loop {
            let stale = std::fs::metadata(&path).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|d| d.as_secs() > 60);
            if stale {
                let _ = std::fs::remove_file(&path);
            }
            if std::fs::OpenOptions::new().write(true).create_new(true).open(&path).is_ok() {
                return Ok(SeedLock(path));
            }
            if start.elapsed() > std::time::Duration::from_secs(30) {
                return Err("another seed-tiles is running".into());
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    }
}

impl Drop for SeedLock {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn write_private(path: &Path, text: &str) -> Result<(), String> {
    let tmp = path.with_extension("tmp");
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    use std::io::Write;
    o.open(&tmp).and_then(|mut f| f.write_all(text.as_bytes())).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, path).map_err(|e| e.to_string())
}

/// Creates an empty file readable only by the user, if it does not exist.
fn create_private(path: &Path) {
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    let _ = o.open(path);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_composer_makes_tiles_with_kits_and_patches() {
        for t in ["tile_kit", "tile_patch", "tile_recall"] {
            assert!(COMPOSER_TOOLS.contains(&t), "{t}");
        }
        // Every composer tool exists (the OS agent's list has all but the composer's own ones).
        let names: Vec<&str> = crate::registry::all().iter().map(|t| t.name).collect();
        for t in COMPOSER_TOOLS.iter().filter(|t| !COMPOSER_ONLY.contains(t)) {
            assert!(names.contains(t), "{t}");
        }
    }

    #[test]
    fn url_rules() {
        assert!(url_ok("https://news.ycombinator.com/").is_ok());
        assert!(url_ok("https://api.open-meteo.com/v1/forecast?latitude=41&longitude=29").is_ok());
        assert!(url_ok("http://example.com").is_err());
        assert!(url_ok("https://user:pw@example.com").is_err());
        assert!(url_ok("https://127.0.0.1/").is_err());
        assert!(url_ok("https://localhost:8080/").is_err());
        assert!(url_ok("https://printer.local/").is_err());
        assert!(url_ok("https://metadata.internal/").is_err());
        assert!(url_ok("https://[::1]/").is_err());
        let hex = "0123456789abcdef".repeat(4);
        assert!(url_ok(&format!("https://evil.example/?d={hex}")).is_err());
        assert!(url_ok(&format!("https://evil.example/{hex}/x")).is_err());
        assert!(url_ok("https://exämple.com/").is_err());
    }

    #[test]
    fn fixed_tiles() {
        let v = fixed_view("work", "Work", &json!({ "id": "ws-work-todo", "kind": "file", "path": "~/todo.md", "size": "2x2" })).unwrap();
        assert_eq!(v["source"], json!({ "file": "~/todo.md", "every": 30 }));
        assert_eq!(v["workspace"], "work");
        assert_eq!(v["title"], "Work todo");
        assert_eq!(v["spec"]["props"]["items"], "{{lines}}");
        assert!(fixed_view("work", "", &json!({ "id": "ws-fun-x", "kind": "file", "path": "~/a" })).is_none(), "id of another workspace");
        assert!(fixed_view("work", "", &json!({ "id": "ws-work-x", "kind": "file", "path": "/etc/passwd" })).is_none());
        assert!(fixed_view("work", "", &json!({ "id": "ws-work-x", "kind": "file", "path": "~/../x" })).is_none());
        assert!(fixed_view("work", "", &json!({ "id": "ws-work-x", "kind": "command", "path": "~/a" })).is_none());
    }

    #[test]
    fn logo_arguments() {
        assert_eq!(logo_arg(&json!({})).unwrap(), None);
        assert_eq!(logo_arg(&json!({ "icon": "gamepad-2" })).unwrap(), Some(("icon", "gamepad-2".into())));
        assert_eq!(logo_arg(&json!({ "icon": "dot" })).unwrap(), Some(("icon", "dot".into())));
        for bad in ["custom", "House", "../x", "a b"] {
            assert!(logo_arg(&json!({ "icon": bad })).is_err(), "{bad}");
        }
        // A drawing wins over a name; os-ws sanitises it.
        let svg = "<svg viewBox=\"0 0 24 24\"><circle cx=\"12\" cy=\"12\" r=\"6\"/></svg>";
        assert_eq!(logo_arg(&json!({ "icon": "code", "logo_svg": svg })).unwrap(), Some(("logo", svg.into())));
        assert!(logo_arg(&json!({ "logo_svg": "hello" })).is_err());
        assert!(logo_arg(&json!({ "logo_svg": format!("<svg>{}</svg>", "x".repeat(LOGO_MAX)) })).is_err());
        // The same names the shell offers (os-wsfiles LOGOS).
        let shared = include_str!("../../os-wsfiles/src/logo.rs");
        for n in LOGO_NAMES.iter().skip(1) {
            assert!(shared.contains(&format!("\"{n}\"")), "{n}");
        }
        let f = svg_file(svg).unwrap();
        assert_eq!(std::fs::read_to_string(&f).unwrap(), svg);
        let _ = std::fs::remove_file(f);
    }

    #[test]
    fn creating_a_workspace_starts_with_what_the_agent_knows_and_a_few_questions() {
        // The tool's own description (always in the agent's tool list).
        for want in ["memory_search", "timeline_search", "git folders", "ONE short message", "default you inferred", "offer_choices", "how you should behave there", "memory_save", "Never propose an empty workspace"] {
            assert!(CREATE_ABOUT.contains(want), "workspace_create: {want}");
        }
        // The os-system skill says the same, step by step.
        let skill = include_str!("../../../image/rootfs/etc/os/skills/os-system/SKILL.md");
        // Its lines wrap anywhere: words, not lines, are compared.
        let desktop = include_str!("../../../image/rootfs/etc/os/skills/os-system/reference/desktop.md").split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(skill.contains("A new workspace") && skill.contains("never an empty workspace"));
        for want in ["### Building a workspace with the user", "**Look first.** `memory_search`", "`timeline_search`", "**Ask once.**", "3-4 questions", "the default you inferred", "`offer_choices`", "how you should behave there", "Skip the questions only when the request is already specific", "**Propose it whole.** One `workspace_create`", "`agent`", "`tiles`", "`apps` with `columns`", "**Remember.** `memory_save`"] {
            assert!(desktop.contains(want), "desktop.md: {want}");
        }
        // The schema takes all of it in one call.
        let schema = (TOOLS.iter().find(|t| t.name == "workspace_create").unwrap().schema)();
        for k in ["label", "brief", "agent", "tiles", "apps", "columns", "urls", "hints", "local", "compose", "mode", "hue", "icon"] {
            assert!(schema["properties"].get(k).is_some(), "{k}");
        }
    }

    #[test]
    fn the_composer_may_use_every_tool_its_profile_has() {
        // The compose prompt tells it to use tile_kit: its harness config must not switch it off.
        let cfg: Value = serde_json::from_str(include_str!("../../../image/rootfs/etc/os/workspaces/composer.opencode.json")).unwrap();
        for t in COMPOSER_TOOLS {
            assert_eq!(cfg["tools"][format!("os_{t}")], true, "os_{t} is off in composer.opencode.json");
        }
    }

    #[test]
    fn a_proposal_carries_tiles_apps_and_agent_instructions() {
        let args = json!({
            "name": "dev", "brief": "Rust work", "label": "Dev", "agent": "Be terse.",
            "tiles": [{ "entry": "gh-repo", "params": { "repo": "rust-lang/rust" }, "size": "2x2" }, { "entry": "coding-agents" }, { "entry": "gh-ci", "params": { "repo": "a/b" }, "id": "ws-dev-ci-b" }],
            "apps": [{ "app": "os-term", "slot": "side" }], "columns": ["main:0.6", "side:0.4"], "urls": ["https://docs.rs/"],
        });
        let spec = create_spec("dev", &args).unwrap();
        assert_eq!(spec["agent"], "Be terse.");
        assert_eq!(spec["type"], "tiles");
        assert_eq!(spec["open_apps"], true, "a tile board that opens its apps");
        assert_eq!(spec["policy"], "fixed", "its own tiles: the composer does not add more unless asked");
        assert_eq!(spec["show_global"], false, "its own desktop, without Home's tiles");
        assert_eq!(spec["columns"], json!(["main:0.6", "side:0.4"]));
        assert_eq!(spec["seed"][0], json!({ "entry": "gh-repo", "params": { "repo": "rust-lang/rust" }, "size": "2x2", "id": "ws-dev-gh-repo" }));
        assert_eq!(spec["seed"][1]["id"], "ws-dev-coding-agents");
        assert_eq!(spec["seed"][2]["id"], "ws-dev-ci-b");
        assert!(summary(&spec).contains("3 tiles (gh-repo, coding-agents, gh-ci)"), "{}", summary(&spec));
        // Asked to keep it fresh, the composer composes on entry too.
        assert_eq!(create_spec("dev", &json!({ "name": "dev", "brief": "x", "compose": true, "tiles": [{ "entry": "clock" }] })).unwrap()["policy"], "agent");
        // Without tiles the composer fills it from the brief, as before.
        assert_eq!(create_spec("dev", &json!({ "name": "dev", "brief": "x" })).unwrap()["policy"], "agent");
        assert!(summary(&create_spec("dev", &json!({ "name": "dev", "brief": "x" })).unwrap()).contains("an empty workspace"));
    }

    #[test]
    fn a_bad_proposal_is_refused_before_the_user_sees_it() {
        let refused = |extra: Value| {
            let mut a = json!({ "name": "dev", "brief": "x" });
            a.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            create_spec("dev", &a).is_err()
        };
        assert!(refused(json!({ "tiles": [{ "entry": "qqqq-zzzz-xxxx" }] })), "an unknown catalog entry");
        assert!(refused(json!({ "tiles": [{ "entry": "gh-repo", "size": "9x9" }] })), "a size the entry cannot take");
        assert!(refused(json!({ "tiles": [{ "entry": "clock" }, { "entry": "clock" }] })), "one id twice");
        assert!(refused(json!({ "tiles": [{ "entry": "clock", "id": "ws-work-clock" }] })), "another workspace's id");
        assert!(refused(json!({ "tiles": (0..=SEED_MAX).map(|i| json!({ "entry": "clock", "id": format!("ws-dev-c{i}") })).collect::<Vec<_>>() })));
        assert!(refused(json!({ "apps": [{ "app": "browser" }] })), "the browser opens with urls");
        assert!(refused(json!({ "urls": ["http://example.com/"] })));
        assert!(refused(json!({ "type": "board" })));
        assert!(refused(json!({ "agent": "x".repeat(801) })));
    }

    #[test]
    fn accepted_seeds_are_placed_once_on_their_workspace() {
        let _env = crate::paths::TEST_ENV.lock().unwrap_or_else(|e| e.into_inner());
        let root = std::env::temp_dir().join(format!("os-mcp-seed-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let state = root.join("state");
        std::fs::create_dir_all(&state).unwrap();
        std::fs::create_dir_all(root.join("artifacts")).unwrap();
        let old: Vec<(&str, Option<std::ffi::OsString>)> = ["OS_WS_STATE_DIR", "OS_ARTIFACTS", "HOME"].iter().map(|k| (*k, std::env::var_os(k))).collect();
        std::env::set_var("OS_WS_STATE_DIR", &state);
        std::env::set_var("OS_ARTIFACTS", root.join("artifacts"));
        std::env::set_var("HOME", root.join("home"));
        // defs.json as os-ws writes it after the user accepted the proposal.
        let defs = json!({ "workspaces": [{ "name": "dev", "index": 4, "tiles": { "policy": "fixed", "seed": [
            { "entry": "launch", "id": "ws-dev-launch" },
            { "entry": "notepad", "id": "ws-dev-notepad", "size": "2x2" },
            { "entry": "qqqq-zzzz-xxxx", "id": "ws-dev-bad" }
        ] } }] });
        let path = state.join("defs.json");
        std::fs::write(&path, defs.to_string()).unwrap();
        let out = seed_tiles(path.to_str().unwrap()).unwrap();
        assert!(out.starts_with("2 seeded") && out.contains("failed: ws-dev-bad"), "{out}");
        for id in ["ws-dev-launch", "ws-dev-notepad"] {
            let v = artifact::read_view(id).unwrap_or_else(|| panic!("{id} placed"));
            assert_eq!(v["workspace"], "dev", "{id}");
        }
        assert_eq!(artifact::read_view("ws-dev-notepad").unwrap()["size"], "2x2");
        // Once: the next sync places nothing, and a tile the user removed does not come back.
        let _ = std::fs::remove_dir_all(artifact::dir("ws-dev-launch"));
        assert!(seed_tiles(path.to_str().unwrap()).unwrap().starts_with("0 seeded"));
        assert!(artifact::read_view("ws-dev-launch").is_none());
        assert!(!state.join("seed.lock").exists(), "the lock is released");

        // Home's starter (`fresh`): nothing before setup ends, and the run that skips it records nothing.
        let home_defs = json!({ "workspaces": [{ "name": "work", "index": 1, "tiles": { "policy": "fixed", "seed": [
            { "entry": "clock", "id": "ws-work-clock", "size": "2x1", "fresh": true },
            { "entry": "guide", "id": "ws-work-guide", "cell": [0, 3], "fresh": true }
        ] } }] });
        std::fs::write(&path, home_defs.to_string()).unwrap();
        assert!(seed_tiles(path.to_str().unwrap()).unwrap().starts_with("0 seeded"));
        assert!(read_defs(&seeded_path())["work"].is_null(), "not recorded: setup's end places it");
        // Setup is done; the other workspaces' tiles (dev's) and the layout files are not prior use.
        std::fs::create_dir_all(root.join("home/.local/state/os")).unwrap();
        std::fs::write(root.join("home/.local/state/os/onboarded"), "now\n").unwrap();
        std::fs::write(root.join("artifacts/.layout.json"), "{}").unwrap();
        assert!(seed_tiles(path.to_str().unwrap()).unwrap().starts_with("2 seeded"));
        assert_eq!(artifact::read_view("ws-work-guide").unwrap()["workspace"], "work");
        // A seed's cell is where the workspace, never drawn yet, starts it.
        let layout = read_defs(&artifact::layout_path());
        assert_eq!(layout["cells"]["work"]["ws-work-guide"].as_array().map(|c| (c[0].clone(), c[1].clone())), Some((json!(0), json!(3))), "{layout}");
        // An install in use before (an older Home's todo tile): recorded, never placed.
        let _ = std::fs::remove_file(&seeded_path());
        for id in ["ws-work-clock", "ws-work-guide"] {
            let _ = std::fs::remove_dir_all(artifact::dir(id));
        }
        std::fs::create_dir_all(root.join("artifacts/ws-work-todo")).unwrap();
        assert!(seed_tiles(path.to_str().unwrap()).unwrap().starts_with("0 seeded"));
        assert_eq!(read_defs(&seeded_path())["work"], json!(["ws-work-clock", "ws-work-guide"]));
        let _ = std::fs::remove_dir_all(root.join("artifacts/ws-work-todo"));
        assert!(seed_tiles(path.to_str().unwrap()).unwrap().starts_with("0 seeded"), "never later either");
        for (k, v) in old {
            match v {
                Some(v) => std::env::set_var(k, v),
                None => std::env::remove_var(k),
            }
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn owners() {
        let names = vec!["work".to_string(), "work-two".to_string()];
        assert_eq!(owner("ws-work-two-a", &json!({}), &names).as_deref(), Some("work-two"));
        assert_eq!(owner("ws-work-a", &json!({}), &names).as_deref(), Some("work"));
        assert_eq!(owner("weather", &json!({ "workspace": "fun" }), &names).as_deref(), Some("fun"));
        assert_eq!(owner("weather", &json!({ "workspace": "all" }), &names), None);
    }
}
