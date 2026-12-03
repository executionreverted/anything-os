//! Windows and launching: windows, window, window_close (asks), open, open_any (asks).
use super::cmd::{run, spawn};
use crate::paths::expand_home;
use crate::registry::{arg, object, ok, Outcome, Tool};
use serde_json::{json, Value};

/// Apps `open` starts without asking.
const CORE_APPS: &[&str] = &["os-term", "os-files", "os-settings", "firefox"];

pub const TOOLS: &[Tool] = &[
    Tool {
        name: "windows",
        describe: || "Lists the open windows: address, app, title, workspace, and which one has focus.".into(),
        schema: || object(json!({}), &[]),
        run: windows,
    },
    Tool {
        name: "window",
        describe: || {
            "Acts on a window (address from windows): focus, fullscreen (toggle), float (toggle) or workspace (moves \
             it to `workspace` without following it)."
                .into()
        },
        schema: || {
            object(
                json!({
                    "address": { "type": "string" },
                    "action": { "type": "string", "enum": ["focus", "fullscreen", "float", "workspace"] },
                    "workspace": { "type": "integer", "minimum": 1, "maximum": 10 }
                }),
                &["address", "action"],
            )
        },
        run: window,
    },
    Tool {
        name: "window_close",
        describe: || "Closes a window (address from windows). The user is asked first; unsaved work in it may be lost.".into(),
        schema: || object(json!({ "address": { "type": "string" } }), &["address"]),
        run: window_close,
    },
    Tool {
        name: "open",
        describe: || {
            format!(
                "Opens an https:// link in the browser, or starts one of the core apps ({}). Anything else (other \
                 schemes, files, other programs) goes through open_any, which asks the user first.",
                CORE_APPS.join(", ")
            )
        },
        schema: || object(json!({ "target": { "type": "string", "description": "https URL or core app name" } }), &["target"]),
        run: open,
    },
    Tool {
        name: "open_any",
        describe: || {
            "Opens anything with the user's permission: a link with any scheme (file://, mailto:, ...), a file or folder \
             path, or a program with arguments. The user is asked first."
                .into()
        },
        schema: || {
            object(
                json!({
                    "target": { "type": "string", "description": "URL, path or program name" },
                    "args": { "type": "array", "items": { "type": "string" }, "description": "program arguments" }
                }),
                &["target"],
            )
        },
        run: open_any,
    },
];

fn address(args: &Value) -> Result<String, String> {
    let a = arg(args, "address").to_lowercase();
    let hex = a.strip_prefix("0x").unwrap_or("");
    if hex.is_empty() || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err("address is a window address from windows, e.g. 0x55d0c3a1b2c0".into());
    }
    Ok(a)
}

fn windows(_: &Value) -> Outcome {
    let out = run("hyprctl", &["clients", "-j"])?;
    let clients: Value = serde_json::from_str(&out).map_err(|e| format!("hyprctl clients: {e}"))?;
    let rows: Vec<String> = clients
        .as_array()
        .into_iter()
        .flatten()
        .filter(|c| c["mapped"].as_bool() != Some(false))
        .map(|c| {
            let title: String = c["title"].as_str().unwrap_or("").chars().take(60).collect();
            let focus = if c["focusHistoryID"].as_i64() == Some(0) { ", focused" } else { "" };
            format!(
                "- {} : {} \"{title}\" (workspace {}{focus})",
                c["address"].as_str().unwrap_or("?"),
                c["class"].as_str().unwrap_or("?"),
                c["workspace"]["id"].as_i64().unwrap_or(0)
            )
        })
        .collect();
    ok(if rows.is_empty() { "No windows are open.".into() } else { rows.join("\n") })
}

fn dispatch(args: &[&str]) -> Result<(), String> {
    let mut argv = vec!["dispatch"];
    argv.extend_from_slice(args);
    let out = run("hyprctl", &argv)?;
    if out.is_empty() || out == "ok" { Ok(()) } else { Err(format!("hyprctl: {out}")) }
}

fn window(args: &Value) -> Outcome {
    let addr = format!("address:{}", address(args)?);
    match arg(args, "action") {
        "focus" => dispatch(&["focuswindow", &addr])?,
        "fullscreen" => {
            dispatch(&["focuswindow", &addr])?;
            dispatch(&["fullscreen", "0"])?;
        }
        "float" => dispatch(&["togglefloating", &addr])?,
        "workspace" => {
            let ws = args["workspace"].as_u64().filter(|w| (1..=10).contains(w)).ok_or("workspace is 1-10")?;
            dispatch(&["movetoworkspacesilent", &format!("{ws},{addr}")])?;
        }
        other => return Err(format!("action \"{other}\" is not focus, fullscreen, float or workspace")),
    }
    ok("Done.")
}

fn window_close(args: &Value) -> Outcome {
    let addr = format!("address:{}", address(args)?);
    dispatch(&["closewindow", &addr])?;
    ok("Window closed.")
}

fn open(args: &Value) -> Outcome {
    let target = arg(args, "target");
    if target.starts_with("https://") && !target.contains(char::is_whitespace) {
        spawn("xdg-open", &[target])?;
        ok(format!("Opened {target} in the browser."))
    } else if CORE_APPS.contains(&target) {
        spawn(target, &[])?;
        ok(format!("Started {target}."))
    } else {
        Err(format!("open only takes https:// links and {}; use open_any (it asks the user) for \"{target}\".", CORE_APPS.join(", ")))
    }
}

fn open_any(args: &Value) -> Outcome {
    let target = arg(args, "target");
    if target.is_empty() {
        return Err("target is empty".into());
    }
    let extra: Vec<&str> = args["args"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    let path = expand_home(target);
    if target.contains("://") || target.starts_with("mailto:") || path.exists() {
        if !extra.is_empty() {
            return Err("args are only for programs".into());
        }
        spawn("xdg-open", &[&path.to_string_lossy()])?;
        ok(format!("Opened {target}."))
    } else {
        spawn(target, &extra)?;
        ok(format!("Started {target}."))
    }
}
