//! Intent workspaces (docs/workspaces.md 10, 18.6).
//! - `workspace` on tiles: render_ui takes a workspace name from defs.json (or "all") and writes
//!   `view["workspace"]`; list_ui filters and tags by it. A workspace has no tile limit: a tile is never
//!   refused for the count (`tiles.compose_hint` only tells the composer how many to make by itself).
//! - The composer profile (`OS_MCP_PROFILE=composer`): only tile_kit, tile_patch, tile_recall, render_ui,
//!   remove_ui, list_ui, workspace_state and workspace_mark_composed; a workspace is required, ids start with
//!   `ws-<workspace>-`, `source.command` and `${SECRET}` headers are refused and `source.url` must pass the
//!   URL rules of section 4.5.
//! - Workspace tools that shell out to `os-ws` with argv. Definition changes are only ever proposals:
//!   the user accepts them in the shell.
//! - `os-mcp seed-fixed --defs <defs.json>`: the fixed `[[tiles.fixed]]` tiles as normal tiles with a
//!   `file` source (the shell reads ~/todo.md or the confirmed file itself).
use crate::artifact::{self, all_views};
use crate::paths::{home_dir, now_secs, ui_lang};
use crate::registry::{arg, object, ok, opt, Outcome, Tool};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// What this os-mcp supports; os-ws runs `os-mcp --caps` (section 7.3).
pub const CAPS: &[&str] = &["workspace_field", "composer_profile", "seed_fixed"];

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
    std::env::var_os("OS_WS_BIN").filter(|v| !v.is_empty()).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/usr/local/bin/os-ws"))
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
    let path = std::env::temp_dir().join(format!("os-mcp-logo-{}-{}.svg", std::process::id(), now_secs()));
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    use std::io::Write;
    o.open(&path).and_then(|mut f| f.write_all(svg.as_bytes())).map_err(|e| format!("logo: {e}"))?;
    Ok(path)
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
    for key in ["brief", "refresh_ttl", "hue", "type"] {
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
        return Err("nothing to change: give brief, label, hue, type, hints, urls, refresh_ttl, enabled, icon or logo_svg".into());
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

fn workspace_create(args: &Value) -> Outcome {
    let name = name_arg(args)?;
    let index = opt(args, "index").and_then(Value::as_i64).filter(|i| (1..=9).contains(i)).ok_or("index must be 1-9")?;
    let brief = arg(args, "brief");
    let mut argv = vec!["propose-new".to_string(), name.to_string(), "--index".into(), index.to_string(), "--brief".into(), brief.to_string()];
    match arg(args, "mode") {
        "" => {}
        m @ ("floating" | "tiled" | "monocle") => argv.extend(["--mode".into(), m.to_string()]),
        m => return Err(format!("mode {m} is not one of floating, tiled, monocle")),
    }
    // Without a hue os-ws picks one no other workspace uses.
    let hue = arg(args, "hue");
    if !hue.is_empty() {
        argv.extend(["--hue".into(), hue.to_string()]);
    }
    let mut scratch = None;
    match logo_arg(args)? {
        Some(("logo", svg)) => {
            let file = svg_file(&svg)?;
            argv.extend(["--logo".into(), file.to_string_lossy().into_owned()]);
            scratch = Some(file);
        }
        Some((_, icon)) => argv.extend(["--icon".into(), icon]),
        None => {}
    }
    let refs: Vec<&str> = argv.iter().map(String::as_str).collect();
    let r = os_ws(&refs);
    if let Some(f) = scratch {
        let _ = std::fs::remove_file(f);
    }
    r?;
    ok(format!("Proposed a new workspace {name} on {index}. The user decides in the shell."))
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
            "Proposes a change to a workspace definition (what it is for, its label, its type tiles or apps, tile \
             hints, browser URLs, refresh interval, enabled) as a proposal: the user sees the difference in the shell and accepts or rejects it. \
             Its logo (icon or logo_svg, a drawing of your own) is set at once, as the user asked. Apps, web access \
             and local data are set by the user in Settings."
                .into()
        },
        schema: || {
            object(
                json!({
                    "name": name_schema(),
                    "brief": { "type": "string", "description": "what the workspace is for, in the user's words (max 600 chars)" },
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
        describe: || "Proposes a new workspace on a free number 1-9, with a logo (an icon name or an SVG you draw). The user accepts it in the shell.".into(),
        schema: || {
            object(
                json!({
                    "name": name_schema(),
                    "index": { "type": "integer", "description": "workspace number 1-9" },
                    "brief": { "type": "string", "description": "what it is for, in the user's words" },
                    "mode": { "type": "string", "enum": ["floating", "tiled", "monocle"] },
                    "hue": hue_schema(),
                    "icon": icon_schema(),
                    "logo_svg": logo_svg_schema()
                }),
                &["name", "index", "brief"],
            )
        },
        run: workspace_create,
    },
];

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
    fn owners() {
        let names = vec!["work".to_string(), "work-two".to_string()];
        assert_eq!(owner("ws-work-two-a", &json!({}), &names).as_deref(), Some("work-two"));
        assert_eq!(owner("ws-work-a", &json!({}), &names).as_deref(), Some("work"));
        assert_eq!(owner("weather", &json!({ "workspace": "fun" }), &names).as_deref(), Some("fun"));
        assert_eq!(owner("weather", &json!({ "workspace": "all" }), &names), None);
    }
}
