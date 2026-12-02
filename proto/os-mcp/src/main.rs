//! os-mcp: the LLM-first OS's MCP server (stdio, newline-delimited JSON-RPC).
//! Tools:
//!   render_ui  - puts a generative-UI tile on the desktop (artifact at ~/artifacts/<id>/view.json)
//!   remove_ui  - removes a tile from the desktop
//!   list_ui    - lists the tiles on the desktop
//!   health     - system health summary (the os-health command on Linux)
//!   discard / list_attic / restore - the attic (~/attic): finished, temporary or replaced things go
//!                there instead of being deleted; the OS purges entries older than 7 days
use serde_json::{json, Value};
use std::io::{BufRead, Write};
use std::path::PathBuf;

const COMPONENTS: &[(&str, &str)] = &[
    ("Stack", "lays out children. props: direction (\"vertical\"|\"horizontal\"), gap (number, px)"),
    ("Card", "labeled group. props: title, subtitle, tone. Contains children"),
    ("Heading", "heading. props: text, level (1-3)"),
    ("Text", "text. props: text, tone, size (\"sm\"|\"md\"|\"lg\")"),
    ("Markdown", "markdown text. props: text"),
    ("Metric", "big number. props: label, value, delta, tone"),
    ("Badge", "small label. props: text, tone"),
    ("Progress", "progress bar. props: value (0-100), label, tone"),
    ("List", "bulleted list. props: items (array of strings)"),
    ("KeyValue", "key-value rows. props: items ([{key, value}])"),
    ("Table", "table. props: columns (array of strings), rows (array of string arrays)"),
    ("Divider", "divider line. no props"),
    ("Button", "sends a prompt to the agent when clicked. props: label, prompt, tone"),
];
const TONES: &[&str] = &["default", "muted", "accent", "good", "warn", "bad"];
/// Bento grid sizes: columns x rows (6-column grid, one row is ~170 px).
const SIZES: &[&str] = &["1x1", "2x1", "3x1", "2x2", "1x2", "3x2", "4x2", "6x1"];

fn home_dir() -> PathBuf {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

fn artifacts_dir() -> PathBuf {
    std::env::var_os("OS_ARTIFACTS").map(PathBuf::from).unwrap_or_else(|| home_dir().join("artifacts"))
}

fn attic_dir() -> PathBuf {
    home_dir().join("attic")
}

/// Moves (or copies) a path into the attic with a manifest; returns the entry name.
fn attic_store(path: &std::path::Path, name: &str, reason: &str, copy: bool) -> Result<String, String> {
    let mut entry_name = format!("{}-{name}", now_secs());
    let mut n = 2;
    while attic_dir().join(&entry_name).exists() {
        entry_name = format!("{}-{name}-{n}", now_secs());
        n += 1;
    }
    let entry = attic_dir().join(&entry_name);
    std::fs::create_dir_all(&entry).map_err(|e| e.to_string())?;
    let file_name = path.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_else(|| name.to_string());
    if copy {
        std::fs::copy(path, entry.join(&file_name)).map_err(|e| e.to_string())?;
    } else {
        if let Err(e) = move_path(path, &entry.join(&file_name)) {
            let _ = std::fs::remove_dir_all(&entry);
            return Err(format!("could not move {}: {e}", path.display()));
        }
    }
    let manifest = json!({ "original": path.to_string_lossy(), "reason": reason, "discarded_at": now_secs() });
    std::fs::write(entry.join(".attic.json"), manifest.to_string()).map_err(|e| e.to_string())?;
    Ok(entry_name)
}

fn expand_home(p: &str) -> PathBuf {
    match p.strip_prefix("~/") {
        Some(rest) => home_dir().join(rest),
        None if p == "~" => home_dir(),
        None => PathBuf::from(p),
    }
}

/// Validates agent-defined context menu items.
fn validate_menu(menu: &Value, path: &str, errors: &mut Vec<String>) {
    let Some(arr) = menu.as_array() else {
        errors.push(format!("{path}: menu must be an array"));
        return;
    };
    for (i, it) in arr.iter().enumerate() {
        let acts = ["prompt", "url", "copy", "ask"].iter().filter(|k| it.get(**k).and_then(|v| v.as_str()).is_some()).count();
        if it.get("label").and_then(|v| v.as_str()).is_none() || acts != 1 {
            errors.push(format!("{path}[{i}]: needs a label and exactly one of prompt, url, copy, ask"));
        }
    }
}

fn catalog_text() -> String {
    let mut s = String::new();
    for (name, desc) in COMPONENTS {
        s.push_str(&format!("- {name}: {desc}\n"));
    }
    s
}

fn tools() -> Value {
    json!([
        {
            "name": "render_ui",
            "description": format!(
                "Puts a tile on the OS desktop. The desktop is a vertically scrolling 6-column bento grid; it is a \
                 living desktop, not a chat app. When the user wants to see, monitor or use something, use this \
                 instead of answering with text. Calling it again with the same id updates the tile. The OS draws \
                 the tile frame and title: do not put a Card at the root of the spec, write the content directly. \
                 Keep content compact enough to fit the tile: 1x1 ~ one big number and one line, 2x1 ~ 3 metrics or \
                 2-3 lines, 2x2 ~ 5-6 lines or a list. Be calm: little text, big numbers, use tone only when it \
                 carries meaning. Write tile text in the user's language.\n\
                 spec is an element tree: {{\"type\": ..., \"props\": {{...}}, \"children\": [...]}}.\n\
                 Components:\n{}tone values: {}.\nsize (columns x rows): {}.\n\
                 LIVE DATA: for anything that changes over time (weather, prices, server status, feeds), add a                  `source` instead of hardcoding values. The OS then polls it by itself every `every` seconds and                  re-renders the tile; you are not involved again unless the user asks. source =                  {{\"url\": \"https://...\", \"every\": 600, \"headers\": {{...}}}} (JSON response) or                  {{\"command\": \"shell command printing JSON\", \"every\": 60}}. Non-JSON output becomes {{\"text\": ...}}.                  Bind values in any spec string with {{{{path}}}} using dots and [index], e.g. \"{{{{current.temperature_2m|round}}}}°\";                  filters: round, upper, time (ISO timestamp -> HH:MM). A string that is exactly \"{{{{path}}}}\" takes the raw                  value (e.g. a List's items array). Secrets: write ${{NAME}} (filled from the user's secrets.env), never                  the key itself. Prefer keyless APIs (weather: api.open-meteo.com). Check the URL with curl first so the                  paths are right.
                 CONTEXT MENUS: everything on the OS has a right-click menu. The OS adds its own items (open, refer \
                 in chat, refresh, resize, move to attic); add the ones that make sense for this tile with `menu`, and \
                 for a single element with props.menu. Items: {{\"label\": \"...\", \"prompt\": \"...\"}} (asks you), \
                 {{\"label\", \"url\"}} (opens in the browser), {{\"label\", \"copy\"}} (copies text), {{\"label\", \"ask\"}} \
                 (prefills the input); optional \"danger\": true. Max 8, short labels, {{{{path}}}} bindings work.\n\
                 Example (2x1): {{\"type\":\"Stack\",\"props\":{{\"direction\":\"horizontal\",\"gap\":24}},\"children\":[{{\"type\":\"Metric\",\"props\":{{\"label\":\"CPU\",\"value\":\"12%\"}}}},{{\"type\":\"Metric\",\"props\":{{\"label\":\"Disk\",\"value\":\"89%\",\"tone\":\"warn\"}}}}]}}",
                catalog_text(), TONES.join(", "), SIZES.join(", ")
            ),
            "inputSchema": {
                "type": "object",
                "properties": {
                    "id": { "type": "string", "description": "short, stable id (lowercase, dashes). E.g. server-status" },
                    "title": { "type": "string", "description": "short tile label (e.g. Istanbul, Servers)" },
                    "size": { "type": "string", "enum": SIZES, "description": "tile size (default 2x1)" },
                    "tone": {
                        "type": "string",
                        "enum": ["default", "inverse"],
                        "description": "module color. \"inverse\" draws a light tile (#f2f2f2, black text and dots) that stands out \
                            on the black desktop. Use it for at most one or two tiles, for the single most important tile; \
                            everything else stays \"default\". Red still means only warnings/accents (props tone)."
                    },
                    "spec": { "type": "object", "description": "element tree" },
                    "detail": {
                        "type": "object",
                        "description": "optional focus view shown when the user opens the tile: an element tree with the same \
                            components as spec (bindings and source data apply too). Give it when the tile summarizes \
                            something bigger: the full list or table, extra metrics, explanations, sources, buttons. Omit it \
                            when the tile already shows everything (such tiles then simply don't open)."
                    },
                    "menu": {
                        "type": "array",
                        "description": "optional right-click menu items for the tile: [{label, prompt|url|copy|ask, danger?}]",
                        "items": { "type": "object" }
                    },
                    "source": {
                        "type": "object",
                        "description": "optional live data source polled by the OS: {url, every, headers} or {command, every}",
                        "properties": {
                            "url": { "type": "string" },
                            "command": { "type": "string" },
                            "every": { "type": "integer", "description": "seconds between refreshes (30-86400, default 600)" },
                            "headers": { "type": "object" }
                        }
                    }
                },
                "required": ["id", "title", "spec"]
            }
        },
        {
            "name": "remove_ui",
            "description": "Removes a tile from the desktop. It goes to the attic (restorable for 7 days), never deleted outright.",
            "inputSchema": { "type": "object", "properties": { "id": { "type": "string" }, "reason": { "type": "string" } }, "required": ["id"] }
        },
        {
            "name": "discard",
            "description": "Moves a file or folder to the attic (~/attic) instead of deleting it. ALWAYS use this rather than rm \
                for anything that is finished, temporary, obsolete or replaced by a newer version: old files, scripts, \
                downloads, apps or widgets you built. The OS purges attic entries after 7 days; until then they can be \
                restored. Give a short reason.",
            "inputSchema": {
                "type": "object",
                "properties": { "path": { "type": "string", "description": "absolute path or ~/..." }, "reason": { "type": "string" } },
                "required": ["path", "reason"]
            }
        },
        {
            "name": "list_attic",
            "description": "Lists what is in the attic: entry name, original path, reason, age and days left before purge.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "restore",
            "description": "Restores an attic entry to its original path (fails if something already exists there).",
            "inputSchema": { "type": "object", "properties": { "name": { "type": "string", "description": "entry name from list_attic" } }, "required": ["name"] }
        },
        {
            "name": "list_ui",
            "description": "Lists the tiles (artifacts) on the desktop with their ids, titles, sizes and age.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "health",
            "description": "System health summary: session, render mode, GPU/Vulkan, failed services, network, disk.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "theme",
            "description": "The system look (Hyprland, GTK/Qt apps, notifications, lock screen, GRUB, console, prompt colors, fonts, \
                cursor, icons). Agent-only: the user never edits it directly; change it only when the user asks for a different \
                look, in natural language. Read /etc/os/theme/AGENT.md once before the first change (keys, allowed values, the \
                aesthetic rules: one accent color only, no gradients/glow; when changing `accent` also set ansi_1 and ansi_9 to it). \
                Every change is validated and the previous theme goes to the attic, so it can be undone with action=reset or by \
                restoring it. Actions: keys (schema), get, set (values), apply, diff (changes vs defaults), reset.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action": { "type": "string", "enum": ["keys", "get", "set", "apply", "diff", "reset"] },
                    "values": { "type": "object", "description": "for set: {key: value}, e.g. {\"accent\": \"#ff2a1a\"}" },
                    "keys": { "type": "array", "items": { "type": "string" }, "description": "for get: only these keys" },
                    "apply": { "type": "boolean", "description": "for set: apply right away (default true)" }
                },
                "required": ["action"]
            }
        }
    ])
}

/// Validates a spec against the catalog; collects errors with their paths.
fn validate(el: &Value, path: &str, errors: &mut Vec<String>) {
    let Some(obj) = el.as_object() else {
        errors.push(format!("{path}: an element must be an object"));
        return;
    };
    let ty = obj.get("type").and_then(|t| t.as_str()).unwrap_or("");
    if !COMPONENTS.iter().any(|(n, _)| *n == ty) {
        errors.push(format!(
            "{path}: unknown type \"{ty}\". Allowed: {}",
            COMPONENTS.iter().map(|(n, _)| *n).collect::<Vec<_>>().join(", ")
        ));
    }
    if let Some(tone) = el.pointer("/props/tone").and_then(|t| t.as_str()) {
        if !TONES.contains(&tone) {
            errors.push(format!("{path}: invalid tone \"{tone}\" ({})", TONES.join(", ")));
        }
    }
    if let Some(m) = el.pointer("/props/menu") {
        validate_menu(m, &format!("{path}.props.menu"), errors);
    }
    if let Some(children) = obj.get("children") {
        match children.as_array() {
            Some(arr) => {
                for (i, c) in arr.iter().enumerate() {
                    validate(c, &format!("{path}.children[{i}]"), errors);
                }
            }
            None => errors.push(format!("{path}.children: must be an array")),
        }
    }
}

/// Ids of tiles the OS draws itself; the agent may not create artifacts with them.
const RESERVED_IDS: &[&str] = &["os-clock", "os-system"];

fn slug_ok(id: &str) -> bool {
    !RESERVED_IDS.contains(&id) && !id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn call_tool(name: &str, args: &Value) -> Result<String, String> {
    match name {
        "render_ui" => {
            let id = args.get("id").and_then(|v| v.as_str()).unwrap_or("");
            if !slug_ok(id) {
                return Err(if RESERVED_IDS.contains(&id) {
                    format!("\"{id}\" is a built-in OS tile and cannot be replaced; pick another id.")
                } else {
                    "id must contain only lowercase letters, digits and dashes (e.g. server-status)".into()
                });
            }
            let spec = args.get("spec").cloned().unwrap_or(Value::Null);
            let mut errors = Vec::new();
            validate(&spec, "spec", &mut errors);
            if !errors.is_empty() {
                return Err(format!("Invalid spec, fix it and try again:\n{}", errors.join("\n")));
            }
            let detail = args.get("detail").filter(|v| !v.is_null()).cloned();
            if let Some(d) = &detail {
                let mut errors = Vec::new();
                validate(d, "detail", &mut errors);
                if !errors.is_empty() {
                    return Err(format!("Invalid detail, fix it and try again:\n{}", errors.join("\n")));
                }
            }
            let source = args.get("source").filter(|v| !v.is_null()).cloned();
            if let Some(src) = &source {
                let url = src.get("url").and_then(|v| v.as_str());
                let cmd = src.get("command").and_then(|v| v.as_str());
                match (url, cmd) {
                    (Some(u), None) if u.starts_with("https://") || u.starts_with("http://") => {}
                    (None, Some(c)) if !c.trim().is_empty() => {}
                    _ => return Err("source needs exactly one of: url (http/https) or command".into()),
                }
            }
            let menu = args.get("menu").filter(|v| !v.is_null()).cloned();
            if let Some(m) = &menu {
                let mut errors = Vec::new();
                validate_menu(m, "menu", &mut errors);
                if !errors.is_empty() {
                    return Err(format!("Invalid menu:\n{}", errors.join("\n")));
                }
            }
            let size = args.get("size").and_then(|v| v.as_str()).unwrap_or("2x1");
            let size = if SIZES.contains(&size) { size } else { "2x1" };
            let mut view = json!({
                "id": id,
                "title": args.get("title").and_then(|v| v.as_str()).unwrap_or(id),
                "size": size,
                "spec": spec,
                "updated": now_secs(),
            });
            match args.get("tone").and_then(|v| v.as_str()) {
                None | Some("default") => {}
                Some("inverse") => view["tone"] = json!("inverse"),
                Some(other) => return Err(format!("invalid tone \"{other}\" (default, inverse)")),
            }
            if let Some(d) = detail {
                view["detail"] = d;
            }
            let live = source.is_some();
            if let Some(src) = source {
                view["source"] = src;
            }
            if let Some(m) = menu {
                view["menu"] = m;
            }
            let dir = artifacts_dir().join(id);
            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            // The version being replaced goes to the attic.
            let old = dir.join("view.json");
            if old.exists() {
                let _ = attic_store(&old, &format!("{id}-replaced"), "replaced by a newer version of the tile", true);
            }
            let tmp = dir.join("view.json.tmp");
            std::fs::write(&tmp, serde_json::to_vec_pretty(&view).unwrap()).map_err(|e| e.to_string())?;
            std::fs::rename(&tmp, dir.join("view.json")).map_err(|e| e.to_string())?;
            let note = if live { " The OS keeps it updated from its source; no need to refresh it yourself." } else { "" };
            Ok(format!("Tile \"{id}\" placed on the desktop ({size}).{note} Call again with the same id to update it."))
        }
        "remove_ui" => {
            let id = args.get("id").and_then(|v| v.as_str()).unwrap_or("");
            if !slug_ok(id) {
                return Err("invalid id".into());
            }
            let path = artifacts_dir().join(id);
            if path.join("view.json").exists() {
                let reason = args.get("reason").and_then(|v| v.as_str()).unwrap_or("removed by the agent");
                let entry = attic_store(&path, id, reason, false)?;
                Ok(format!("\"{id}\" moved to the attic as {entry} (restorable for 7 days)."))
            } else {
                Err(format!("There is no tile named \"{id}\"."))
            }
        }
        "discard" => {
            let raw = args.get("path").and_then(|v| v.as_str()).unwrap_or("").trim();
            let reason = args.get("reason").and_then(|v| v.as_str()).unwrap_or("");
            let path = expand_home(raw);
            let path = path.canonicalize().map_err(|e| format!("{raw}: {e}"))?;
            let home = home_dir().canonicalize().unwrap_or_else(|_| home_dir());
            let forbidden = ["/", "/usr", "/etc", "/bin", "/sbin", "/lib", "/lib64", "/boot", "/var", "/opt", "/root", "/home"];
            if forbidden.iter().any(|f| path == std::path::Path::new(f))
                || path == home
                || path.starts_with(attic_dir())
                || path == artifacts_dir()
            {
                return Err(format!("{} cannot be discarded.", path.display()));
            }
            let name = path.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_else(|| "item".into());
            let entry = attic_store(&path, &name, reason, false)?;
            Ok(format!("Moved {} to the attic as {entry}. It will be purged in 7 days.", path.display()))
        }
        "list_attic" => {
            let mut rows = Vec::new();
            if let Ok(entries) = std::fs::read_dir(attic_dir()) {
                for e in entries.flatten() {
                    let m: Value = std::fs::read_to_string(e.path().join(".attic.json"))
                        .ok()
                        .and_then(|t| serde_json::from_str(&t).ok())
                        .unwrap_or(Value::Null);
                    let age_days = now_secs().saturating_sub(m["discarded_at"].as_u64().unwrap_or(0)) / 86_400;
                    rows.push(format!(
                        "- {} : from {} ({}), {age_days} d old, {} d left",
                        e.file_name().to_string_lossy(),
                        m["original"].as_str().unwrap_or("?"),
                        m["reason"].as_str().unwrap_or(""),
                        7u64.saturating_sub(age_days)
                    ));
                }
            }
            rows.sort();
            Ok(if rows.is_empty() { "The attic is empty.".into() } else { rows.join("\n") })
        }
        "restore" => {
            let name = args.get("name").and_then(|v| v.as_str()).unwrap_or("");
            if name.is_empty() || name.contains('/') || name.contains("..") {
                return Err("invalid entry name".into());
            }
            let entry = attic_dir().join(name);
            let m: Value = std::fs::read_to_string(entry.join(".attic.json"))
                .ok()
                .and_then(|t| serde_json::from_str(&t).ok())
                .ok_or_else(|| format!("no attic entry named {name}"))?;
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
            Ok(format!("Restored {}.", original.display()))
        }
        "list_ui" => {
            let mut items = Vec::new();
            if let Ok(entries) = std::fs::read_dir(artifacts_dir()) {
                for e in entries.flatten() {
                    let view = e.path().join("view.json");
                    if let Ok(text) = std::fs::read_to_string(&view) {
                        if let Ok(v) = serde_json::from_str::<Value>(&text) {
                            let age = if v.get("source").is_some() {
                                "live: refreshed by the OS, do not refresh".to_string()
                            } else {
                                format!("updated {} s ago", now_secs().saturating_sub(v["updated"].as_u64().unwrap_or(0)))
                            };
                            let inverse = if v["tone"].as_str() == Some("inverse") { ", inverse" } else { "" };
                            items.push(format!(
                                "- {} : {} ({}{inverse}, {age})",
                                v["id"].as_str().unwrap_or("?"),
                                v["title"].as_str().unwrap_or(""),
                                v["size"].as_str().unwrap_or("2x1"),
                            ));
                        }
                    }
                }
            }
            Ok(if items.is_empty() { "The desktop has no agent tiles.".into() } else { items.join("\n") })
        }
        "theme" => {
            let action = args.get("action").and_then(|v| v.as_str()).unwrap_or("");
            let mut cmd = std::process::Command::new("os-theme");
            match action {
                "keys" | "get" | "apply" | "diff" | "reset" => {
                    cmd.arg(action);
                    if action == "get" {
                        for k in args.get("keys").and_then(|v| v.as_array()).into_iter().flatten().filter_map(|k| k.as_str()) {
                            cmd.arg(k);
                        }
                    }
                }
                "set" => {
                    let Some(values) = args.get("values").and_then(|v| v.as_object()).filter(|m| !m.is_empty()) else {
                        return Err("set needs values: {key: value}".into());
                    };
                    cmd.arg("set");
                    if args.get("apply").and_then(|v| v.as_bool()) == Some(false) {
                        cmd.arg("--no-apply");
                    }
                    for (k, v) in values {
                        // Passed as separate argv entries (no shell), so values cannot inject commands.
                        let v = match v { Value::String(s) => s.clone(), other => other.to_string() };
                        cmd.arg(format!("{k}={v}"));
                    }
                }
                _ => return Err("action must be one of keys, get, set, apply, diff, reset".into()),
            }
            match cmd.output() {
                Ok(out) => {
                    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)).trim().to_string();
                    if out.status.success() { Ok(if text.is_empty() { "ok".into() } else { text }) } else { Err(text) }
                }
                Err(_) => Err("os-theme is not installed on this system.".into()),
            }
        }
        "health" => match std::process::Command::new("os-health").output() {
            Ok(out) if out.status.success() => Ok(String::from_utf8_lossy(&out.stdout).into_owned()),
            Ok(out) => Err(String::from_utf8_lossy(&out.stderr).into_owned()),
            Err(_) => Ok("os-health is not available on this system (probably the Windows development environment).".into()),
        },
        _ => Err(format!("unknown tool: {name}")),
    }
}

fn main() {
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        let Ok(msg) = serde_json::from_str::<Value>(&line) else { continue };
        let Some(id) = msg.get("id").cloned() else { continue }; // notifications: no reply
        let method = msg.get("method").and_then(|m| m.as_str()).unwrap_or("");
        let params = msg.get("params").cloned().unwrap_or(Value::Null);
        let result = match method {
            "initialize" => json!({
                "protocolVersion": params.get("protocolVersion").cloned().unwrap_or(json!("2025-06-18")),
                "capabilities": { "tools": {} },
                "serverInfo": { "name": "os", "version": env!("CARGO_PKG_VERSION") }
            }),
            "tools/list" => json!({ "tools": tools() }),
            "tools/call" => {
                let name = params.get("name").and_then(|n| n.as_str()).unwrap_or("");
                let args = params.get("arguments").cloned().unwrap_or(json!({}));
                match call_tool(name, &args) {
                    Ok(text) => json!({ "content": [{ "type": "text", "text": text }] }),
                    Err(text) => json!({ "content": [{ "type": "text", "text": text }], "isError": true }),
                }
            }
            "ping" => json!({}),
            _ => {
                let err = json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32601, "message": "method not found" } });
                let _ = writeln!(stdout, "{err}");
                let _ = stdout.flush();
                continue;
            }
        };
        let _ = writeln!(stdout, "{}", json!({ "jsonrpc": "2.0", "id": id, "result": result }));
        let _ = stdout.flush();
    }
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
