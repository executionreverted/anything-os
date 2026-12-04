//! The machine: system (info, volume, brightness, lock), suspend (asks), health, update_status (read-only),
//! theme and theme_reset (asks).
use super::cmd::{run, spawn};
use crate::registry::{arg, object, ok, Outcome, Tool};
use serde_json::{json, Value};

pub const TOOLS: &[Tool] = &[
    Tool {
        name: "system",
        describe: || {
            "The machine's state and simple controls. action info (uptime, battery, volume, brightness), volume \
             (value 0-100), mute (toggle), brightness (value 1-100), lock (locks the screen)."
                .into()
        },
        schema: || {
            object(
                json!({
                    "action": { "type": "string", "enum": ["info", "volume", "mute", "brightness", "lock"] },
                    "value": { "type": "integer", "minimum": 0, "maximum": 100 }
                }),
                &["action"],
            )
        },
        run: system,
    },
    Tool {
        name: "suspend",
        describe: || "Suspends the computer (sleep); the user is asked first. The screen locks on the way down.".into(),
        schema: || object(json!({}), &[]),
        run: |_| {
            spawn("os-ctl", &["power", "suspend"])?;
            ok("Suspending.")
        },
    },
    Tool {
        name: "health",
        describe: || "System health summary: session, render mode, GPU/Vulkan, failed services, network, disk.".into(),
        schema: || object(json!({}), &[]),
        run: |_| match run("os-health", &[]) {
            Ok(out) => ok(out),
            Err(e) if e.contains("not installed") => ok("os-health is not available on this system (probably a development machine)."),
            Err(e) => Err(e),
        },
    },
    Tool {
        name: "update_status",
        describe: || {
            "OS update status (read-only, no network): the installed version and channel, a release on offer with its \
             notes and what installing it restarts, whether one waits for the next restart or for its health check, \
             the rollback target and the update history. Installing and rolling back are the user's click in \
             Settings › Updates (os-settings updates); never try to do them yourself."
                .into()
        },
        schema: || object(json!({}), &[]),
        run: |_| match run("os-update", &["status", "--json"]) {
            Ok(out) => ok(out),
            Err(e) if e.contains("not installed") => ok("os-update is not available on this system (a development machine)."),
            Err(e) => Err(e),
        },
    },
    Tool {
        name: "theme",
        describe: || {
            "The system look (Hyprland, GTK/Qt apps, notifications, lock screen, GRUB, console, prompt colors, fonts, \
             cursor, icons). Agent-only: the user never edits it directly; change it only when the user asks for a \
             different look, in natural language. Read /etc/os/theme/AGENT.md once before the first change (keys, \
             allowed values, the aesthetic rules: one accent color only, no gradients/glow; when changing `accent` also \
             set ansi_1 and ansi_9 to it). Every change is validated and the previous theme goes to the attic. Actions: \
             keys (schema), get, set (values), apply, diff (changes vs defaults). Going back to the defaults is \
             theme_reset."
                .into()
        },
        schema: || {
            object(
                json!({
                    "action": { "type": "string", "enum": ["keys", "get", "set", "apply", "diff"] },
                    "values": { "type": "object", "description": "for set: {key: value}, e.g. {\"accent\": \"#ff2a1a\"}" },
                    "keys": { "type": "array", "items": { "type": "string" }, "description": "for get: only these keys" },
                    "apply": { "type": "boolean", "description": "for set: apply right away (default true)" }
                }),
                &["action"],
            )
        },
        run: theme,
    },
    Tool {
        name: "theme_reset",
        describe: || "Resets the whole system look to the OS defaults (the user is asked first; the current theme goes to the attic).".into(),
        schema: || object(json!({}), &[]),
        run: |_| run("os-theme", &["reset"]).map(|out| if out.is_empty() { "Theme reset to the defaults.".into() } else { out }).and_then(ok),
    },
];

fn info() -> String {
    let mut rows = Vec::new();
    if let Some(up) = std::fs::read_to_string("/proc/uptime").ok().and_then(|s| s.split_whitespace().next()?.parse::<f64>().ok()) {
        let up = up as u64;
        rows.push(format!("uptime: {} h {} min", up / 3600, up % 3600 / 60));
    }
    for e in std::fs::read_dir("/sys/class/power_supply").into_iter().flatten().flatten() {
        let p = e.path();
        if let Ok(cap) = std::fs::read_to_string(p.join("capacity")) {
            let status = std::fs::read_to_string(p.join("status")).unwrap_or_default();
            rows.push(format!("battery: {}% {}", cap.trim(), status.trim().to_lowercase()));
        }
    }
    if let Ok(v) = run("wpctl", &["get-volume", "@DEFAULT_AUDIO_SINK@"]) {
        rows.push(format!("volume: {}", v.trim_start_matches("Volume: ")));
    }
    if let Ok(b) = run("brightnessctl", &["-m"]) {
        if let Some(pct) = b.split(',').nth(3) {
            rows.push(format!("brightness: {pct}"));
        }
    }
    if rows.is_empty() { "No system information is available here.".into() } else { rows.join("\n") }
}

fn system(args: &Value) -> Outcome {
    let value = args["value"].as_u64();
    match arg(args, "action") {
        "info" => ok(info()),
        "volume" => {
            let v = value.filter(|v| *v <= 100).ok_or("volume needs value 0-100")?;
            run("wpctl", &["set-volume", "-l", "1.0", "@DEFAULT_AUDIO_SINK@", &format!("{v}%")])?;
            ok(format!("Volume {v}%."))
        }
        "mute" => {
            run("wpctl", &["set-mute", "@DEFAULT_AUDIO_SINK@", "toggle"])?;
            ok("Mute toggled.")
        }
        "brightness" => {
            let v = value.filter(|v| (1..=100).contains(v)).ok_or("brightness needs value 1-100")?;
            run("brightnessctl", &["set", &format!("{v}%")])?;
            ok(format!("Brightness {v}%."))
        }
        "lock" => {
            spawn("os-ctl", &["power", "lock"])?;
            ok("Screen locked.")
        }
        other => Err(format!("action \"{other}\" is not info, volume, mute, brightness or lock")),
    }
}

fn theme(args: &Value) -> Outcome {
    let action = arg(args, "action");
    let mut argv: Vec<String> = vec![action.to_string()];
    match action {
        "keys" | "apply" | "diff" => {}
        "get" => argv.extend(args["keys"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string)),
        "set" => {
            let values = args["values"].as_object().filter(|m| !m.is_empty()).ok_or("set needs values: {key: value}")?;
            if args["apply"].as_bool() == Some(false) {
                argv.push("--no-apply".into());
            }
            // Separate argv entries (no shell), so values cannot inject commands.
            for (k, v) in values {
                let v = match v {
                    Value::String(s) => s.clone(),
                    other => other.to_string(),
                };
                argv.push(format!("{k}={v}"));
            }
        }
        _ => return Err("action must be one of keys, get, set, apply, diff".into()),
    }
    let argv: Vec<&str> = argv.iter().map(String::as_str).collect();
    let out = run("os-theme", &argv)?;
    ok(if out.is_empty() { "ok".into() } else { out })
}
