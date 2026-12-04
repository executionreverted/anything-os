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
    if hex.is_empty() || hex.len() > 16 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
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

/// Hyprland 0.57 (Lua config) dispatch expressions. `addr` must come from `address()` (0x + hex only),
/// so it can't break out of the Lua string literal.
mod dsp {
    pub fn focus(addr: &str) -> String {
        format!("hl.dsp.focus({{ window = \"address:{addr}\" }})")
    }
    pub fn fullscreen(addr: &str) -> String {
        format!("hl.dsp.window.fullscreen({{ mode = \"fullscreen\", action = \"toggle\", window = \"address:{addr}\" }})")
    }
    pub fn float(addr: &str) -> String {
        format!("hl.dsp.window.float({{ action = \"toggle\", window = \"address:{addr}\" }})")
    }
    pub fn to_workspace(addr: &str, ws: u64) -> String {
        format!("hl.dsp.window.move({{ workspace = {ws}, window = \"address:{addr}\", follow = false }})")
    }
    pub fn close(addr: &str) -> String {
        format!("hl.dsp.window.close({{ window = \"address:{addr}\" }})")
    }
}

/// One `hl.dsp.*` expression, passed to hyprctl as a single argv element (no shell).
fn dispatch(expr: &str) -> Result<(), String> {
    let out = run("hyprctl", &["dispatch", expr])?;
    if out.is_empty() || out == "ok" { Ok(()) } else { Err(format!("hyprctl: {out}")) }
}

/// Window dispatchers answer "ok" for addresses that don't exist, so check first.
fn ensure_window(addr: &str) -> Result<(), String> {
    let out = run("hyprctl", &["clients", "-j"])?;
    let clients: Value = serde_json::from_str(&out).map_err(|e| format!("hyprctl clients: {e}"))?;
    let found = clients.as_array().into_iter().flatten().any(|c| c["address"].as_str().map(str::to_lowercase).as_deref() == Some(addr));
    if found { Ok(()) } else { Err(format!("no window has address {addr}; list them with windows")) }
}

fn window(args: &Value) -> Outcome {
    let addr = address(args)?;
    let action = arg(args, "action");
    let expr = match action {
        "focus" => dsp::focus(&addr),
        "fullscreen" => dsp::fullscreen(&addr),
        "float" => dsp::float(&addr),
        "workspace" => {
            let ws = args["workspace"].as_u64().filter(|w| (1..=10).contains(w)).ok_or("workspace is 1-10")?;
            dsp::to_workspace(&addr, ws)
        }
        other => return Err(format!("action \"{other}\" is not focus, fullscreen, float or workspace")),
    };
    ensure_window(&addr)?;
    if action == "fullscreen" {
        dispatch(&dsp::focus(&addr))?;
    }
    dispatch(&expr)?;
    ok("Done.")
}

fn window_close(args: &Value) -> Outcome {
    let addr = address(args)?;
    ensure_window(&addr)?;
    dispatch(&dsp::close(&addr))?;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dispatch_strings_are_lua() {
        let a = "0x55d0c3a1b2c0";
        assert_eq!(dsp::focus(a), r#"hl.dsp.focus({ window = "address:0x55d0c3a1b2c0" })"#);
        assert_eq!(
            dsp::fullscreen(a),
            r#"hl.dsp.window.fullscreen({ mode = "fullscreen", action = "toggle", window = "address:0x55d0c3a1b2c0" })"#
        );
        assert_eq!(dsp::float(a), r#"hl.dsp.window.float({ action = "toggle", window = "address:0x55d0c3a1b2c0" })"#);
        assert_eq!(
            dsp::to_workspace(a, 3),
            r#"hl.dsp.window.move({ workspace = 3, window = "address:0x55d0c3a1b2c0", follow = false })"#
        );
        assert_eq!(dsp::close(a), r#"hl.dsp.window.close({ window = "address:0x55d0c3a1b2c0" })"#);
        for s in [dsp::focus(a), dsp::fullscreen(a), dsp::float(a), dsp::to_workspace(a, 10), dsp::close(a)] {
            assert_eq!(s.matches("hl.dsp.").count(), 1, "{s}");
        }
    }

    #[test]
    fn address_is_hex_only() {
        assert_eq!(address(&json!({ "address": "0x55D0C3A1B2C0" })).unwrap(), "0x55d0c3a1b2c0");
        assert_eq!(address(&json!({ "address": " 0x1\n" })).unwrap(), "0x1");
        for bad in ["", "0x", "55d0c3", "0xzz", "0x1\" }) hl.dsp.exec_cmd(\"x", "0x1 2", "address:0x1", "0x12345678901234567"] {
            assert!(address(&json!({ "address": bad })).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn bad_input_fails_before_dispatch() {
        assert!(window(&json!({ "address": "0x1", "action": "minimize" })).is_err());
        assert!(window(&json!({ "address": "0x1", "action": "workspace", "workspace": 11 })).is_err());
        assert!(window(&json!({ "address": "nope", "action": "focus" })).is_err());
        assert!(window_close(&json!({ "address": "0x1\"" })).is_err());
    }
}
