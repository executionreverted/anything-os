//! Tools that talk to the shell through its inbox: notify, offer_choices, set_light, show, activity,
//! focus_start, focus_stop.
use super::cmd::local_time;
use crate::deck::LIGHTS;
use crate::fsops::{read_json, write_json};
use crate::paths::{now_secs, shell_state_dir};
use crate::registry::{arg, object, ok, Outcome, Tool};
use crate::{artifact, inbox, spec};
use serde_json::{json, Value};

const LEVELS: &[&str] = &["quiet", "normal", "urgent"];
const LIGHT_EVERY_S: u64 = 30;
const LIGHT_TTL_MAX: u64 = 600;
const ACTIVITY_KINDS: &[&str] = &["timer", "progress", "media", "call", "build", "download", "recording", "custom"];
const ACTIVITY_OPS: &[&str] = &["start", "update", "end"];
/// A focus session lasts 1..=FOCUS_MAX minutes (os-shell focus.rs).
const FOCUS_MAX: u64 = 240;

pub const TOOLS: &[Tool] = &[
    Tool {
        name: "notify",
        describe: || {
            "Shows the user a short notification in the Island, kept under the top bar's bell (with the notify sound \
             unless level is quiet; held during do not disturb or a fullscreen window unless urgent). \
             For things that finished or need attention while the user is elsewhere; not for chatting. \
             level: quiet (no sound), normal, urgent (stays until seen)."
                .into()
        },
        schema: || {
            object(
                json!({
                    "text": { "type": "string", "description": "one short line, at most 140 characters" },
                    "title": { "type": "string" },
                    "level": { "type": "string", "enum": LEVELS }
                }),
                &["text"],
            )
        },
        run: notify,
    },
    Tool {
        name: "offer_choices",
        describe: || {
            "Offers the user 2-4 short choices as chips in the tray instead of asking in prose. The chosen label comes \
             back to you as the user's next message. Proposals go here: when the user asks a question or for ideas \
             (\"what could we add?\"), offer options that are not already on the desktop and build nothing until \
             the pick arrives."
                .into()
        },
        schema: || {
            object(
                json!({
                    "choices": { "type": "array", "items": { "type": "string" }, "minItems": 2, "maxItems": 4 },
                    "title": { "type": "string", "description": "optional short question" }
                }),
                &["choices"],
            )
        },
        run: offer_choices,
    },
    Tool {
        name: "set_light",
        describe: || {
            format!(
                "Sets the mood of the light field behind the desktop: preset ({}), intensity 0.3-1.0, ttl_s up to {LIGHT_TTL_MAX}. \
                 A minor mood lever, at most once per {LIGHT_EVERY_S} s. The light returns to rest on the user's next \
                 prompt or when a window covers the screen.",
                LIGHTS.join(", ")
            )
        },
        schema: || {
            object(
                json!({
                    "preset": { "type": "string", "enum": LIGHTS },
                    "intensity": { "type": "number", "minimum": 0.3, "maximum": 1.0 },
                    "ttl_s": { "type": "integer", "minimum": 0, "maximum": LIGHT_TTL_MAX }
                }),
                &["preset"],
            )
        },
        run: set_light,
    },
    Tool {
        name: "show",
        describe: || "Opens a tile in the focus view, to point the user at it. The user closes it.".into(),
        schema: || object(json!({ "id": { "type": "string" } }), &["id"]),
        run: show,
    },
    Tool {
        name: "activity",
        describe: || {
            "Starts, updates or ends a Live Activity: something running that the user can glance at in the Island \
             above the orb (the orb's dots show it too): a timer (\"25-minute timer\" -> kind timer, minutes 25), a \
             long task's progress, a download, a call. op start (default) needs kind and title; update changes \
             progress, title or the end; end removes it. Use one id per thing and end it when it is over (a timer \
             ends itself). Not for messages: those are notify."
                .into()
        },
        schema: || {
            object(
                json!({
                    "id": { "type": "string", "description": "a short id: letters, digits, _ . : -" },
                    "op": { "type": "string", "enum": ACTIVITY_OPS },
                    "kind": { "type": "string", "enum": ACTIVITY_KINDS },
                    "title": { "type": "string", "description": "a few words, at most 48 characters" },
                    "progress": { "type": "number", "minimum": 0, "maximum": 1 },
                    "ends_at": { "type": "string", "description": "when it ends, ISO 8601 (local time or with an offset)" },
                    "minutes": { "type": "number", "minimum": 0, "description": "or: it ends this many minutes from now" }
                }),
                &["id"],
            )
        },
        run: activity,
    },
    Tool {
        name: "focus_start",
        describe: || {
            format!(
                "Starts a focus session for the user: a timer of 1-{FOCUS_MAX} minutes (default: the user's setting, usually \
                 50) with do not disturb on, the time left in the top bar, and at the end a chime and a summary in the \
                 Queue. Only when the user asks for focus time (\"let me focus for an hour\"). While it runs, do not \
                 interrupt: no whispers or proactive tiles; anything for the user goes to notify with level quiet."
            )
        },
        schema: || {
            object(
                json!({
                    "minutes": { "type": "integer", "minimum": 1, "maximum": FOCUS_MAX },
                    "intent": { "type": "string", "description": "what the user means to do, a few words, at most 80 characters" }
                }),
                &[],
            )
        },
        run: focus_start,
    },
    Tool {
        name: "focus_stop",
        describe: || "Ends the running focus session early (when the user asks to stop focusing).".into(),
        schema: || object(json!({}), &[]),
        run: focus_stop,
    },
];

fn focus_start(args: &Value) -> Outcome {
    let mut cmd = json!({ "op": "start" });
    if let Some(m) = args.get("minutes").filter(|v| !v.is_null()) {
        match m.as_u64() {
            Some(m) if (1..=FOCUS_MAX).contains(&m) => cmd["minutes"] = json!(m),
            _ => return Err(format!("minutes is a whole number 1-{FOCUS_MAX}")),
        }
    }
    let mut intent = json!({ "t": arg(args, "intent") });
    spec::strip_emoji(&mut intent);
    match intent["t"].as_str().unwrap_or("").trim() {
        "" => {}
        t if t.chars().count() > 80 || t.contains('\n') => return Err("intent is one line of at most 80 characters".into()),
        t => cmd["intent"] = json!(t),
    }
    inbox::send(&format!("/focus {cmd}"))?;
    ok(match cmd["minutes"].as_u64() {
        Some(m) => format!("Focus session started: {m} minutes. Notifications wait; do not interrupt until it ends."),
        None => "Focus session started for the user's default length. Notifications wait; do not interrupt until it ends.".to_string(),
    })
}

fn focus_stop(_: &Value) -> Outcome {
    inbox::send(&format!("/focus {}", json!({ "op": "stop" })))?;
    ok("Focus session ended; the summary and the held notifications are in the Queue.")
}

fn notify(args: &Value) -> Outcome {
    let mut payload = json!({ "text": arg(args, "text"), "title": arg(args, "title") });
    spec::strip_emoji(&mut payload);
    let text = payload["text"].as_str().unwrap_or("");
    if text.is_empty() || text.chars().count() > 140 {
        return Err("text is one line of 1-140 characters".into());
    }
    let level = match arg(args, "level") {
        "" => "normal",
        l if LEVELS.contains(&l) => l,
        l => return Err(format!("level \"{l}\" is not one of {}", LEVELS.join(", "))),
    };
    payload["level"] = json!(level);
    inbox::send(&format!("/notify {payload}"))?;
    ok(format!("Notification shown ({level})."))
}

fn offer_choices(args: &Value) -> Outcome {
    let labels: Vec<&str> = args["choices"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::trim).collect();
    if !(2..=4).contains(&labels.len()) || labels.iter().any(|l| l.is_empty() || l.chars().count() > 24) {
        return Err("choices are 2-4 labels of 1-24 characters".into());
    }
    let choices = labels.iter().map(|l| json!({ "label": l, "send": l })).collect();
    inbox::offer(&format!("agent-{}", now_secs()), arg(args, "title"), choices)?;
    ok("The choices are in the tray. The user's pick arrives as their next message; stop here until then.")
}

fn set_light(args: &Value) -> Outcome {
    let preset = arg(args, "preset");
    if !LIGHTS.contains(&preset) {
        return Err(format!("preset is one of {}", LIGHTS.join(", ")));
    }
    let intensity = args["intensity"].as_f64().unwrap_or(0.6);
    if !(0.3..=1.0).contains(&intensity) {
        return Err("intensity is 0.3-1.0".into());
    }
    let ttl = args["ttl_s"].as_u64().unwrap_or(300);
    if ttl > LIGHT_TTL_MAX {
        return Err(format!("ttl_s is at most {LIGHT_TTL_MAX}"));
    }
    let state_path = shell_state_dir().join("light.json");
    let last = read_json(&state_path).unwrap_or(Value::Null);
    let since = now_secs().saturating_sub(last["set_at"].as_u64().unwrap_or(0));
    if since < LIGHT_EVERY_S {
        return Err(format!(
            "set_light was called {since} s ago (at most once per {LIGHT_EVERY_S} s). The light stays {} until {}.",
            last["preset"].as_str().unwrap_or("rest"),
            local_time(last["until"].as_u64().unwrap_or(0))
        ));
    }
    let until = now_secs() + ttl;
    inbox::send(&format!("/light {}", json!({ "preset": preset, "intensity": intensity, "ttl_s": ttl })))?;
    write_json(&state_path, &json!({ "set_at": now_secs(), "preset": preset, "until": until }))?;
    ok(format!(
        "Light: {preset} at {intensity:.2} until {} ({ttl} s). It returns to rest on the user's next prompt or when a window covers the screen.",
        local_time(until)
    ))
}

fn activity(args: &Value) -> Outcome {
    let id = arg(args, "id");
    if !(1..=64).contains(&id.len()) || !id.chars().all(|c| c.is_ascii_alphanumeric() || "_.:-".contains(c)) {
        return Err("id is 1-64 letters, digits or _ . : -".into());
    }
    let op = match arg(args, "op") {
        "" => "start",
        o if ACTIVITY_OPS.contains(&o) => o,
        o => return Err(format!("op \"{o}\" is one of {}", ACTIVITY_OPS.join(", "))),
    };
    let mut cmd = json!({ "op": op, "id": id });
    if op != "end" {
        let kind = arg(args, "kind");
        match kind {
            "" if op == "start" => return Err("start needs a kind".into()),
            "" => {}
            k if ACTIVITY_KINDS.contains(&k) => cmd["kind"] = json!(k),
            k => return Err(format!("kind \"{k}\" is one of {}", ACTIVITY_KINDS.join(", "))),
        }
        let mut title = json!({ "t": arg(args, "title") });
        spec::strip_emoji(&mut title);
        match title["t"].as_str().unwrap_or("").trim() {
            "" if op == "start" => return Err("start needs a title".into()),
            "" => {}
            t if t.chars().count() > 48 => return Err("title is at most 48 characters".into()),
            t => cmd["title"] = json!(t),
        }
        if let Some(p) = args.get("progress").filter(|v| !v.is_null()) {
            match p.as_f64() {
                Some(p) if (0.0..=1.0).contains(&p) => cmd["progress"] = json!(p),
                _ => return Err("progress is a number 0..1".into()),
            }
        }
        let ends = match (args.get("minutes").and_then(Value::as_f64), arg(args, "ends_at")) {
            (Some(m), _) if m >= 0.0 => Some(now_secs() as f64 + m * 60.0),
            (Some(_), _) => return Err("minutes is 0 or more".into()),
            (None, "") => None,
            (None, iso) => Some(iso_secs(iso).ok_or_else(|| format!("ends_at \"{iso}\" is not an ISO 8601 time like 2026-05-01T14:30"))?),
        };
        if let Some(e) = ends {
            cmd["ends_at"] = json!(e.round());
        }
    }
    inbox::send(&format!("/activity {cmd}"))?;
    ok(match (op, cmd["ends_at"].as_f64()) {
        ("end", _) => format!("Activity {id} ended."),
        (_, Some(e)) => format!("Activity {id} is in the Island until {}.", local_time(e as u64)),
        _ => format!("Activity {id} is in the Island; end it when it is over."),
    })
}

/// Unix seconds of an ISO 8601 time: with an offset, or local.
fn iso_secs(s: &str) -> Option<f64> {
    use chrono::{Local, NaiveDateTime, TimeZone};
    if let Ok(t) = chrono::DateTime::parse_from_rfc3339(s) {
        return Some(t.timestamp() as f64);
    }
    ["%Y-%m-%dT%H:%M:%S", "%Y-%m-%dT%H:%M", "%Y-%m-%d %H:%M"]
        .iter()
        .find_map(|f| NaiveDateTime::parse_from_str(s, f).ok())
        .and_then(|t| Local.from_local_datetime(&t).earliest())
        .map(|t| t.timestamp() as f64)
}

fn show(args: &Value) -> Outcome {
    let id = arg(args, "id");
    if !artifact::slug_ok(id) || artifact::read_view(id).is_none() {
        return Err(format!("There is no tile named \"{id}\"."));
    }
    inbox::send(&format!("/open {id}"))?;
    ok(format!("\"{id}\" is open in the focus view (it stays closed if it has nothing more to show)."))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn focus_arguments_are_checked_before_anything_is_sent() {
        let err = |v: Value| focus_start(&v).err().unwrap_or_default();
        assert!(err(json!({ "minutes": 0 })).contains("minutes"));
        assert!(err(json!({ "minutes": 500 })).contains("minutes"));
        assert!(err(json!({ "minutes": 2.5 })).contains("minutes"));
        assert!(err(json!({ "intent": "x".repeat(81) })).contains("intent"));
        assert!(TOOLS.iter().any(|t| t.name == "focus_stop"));
    }

    #[test]
    fn activity_arguments_are_checked_before_anything_is_sent() {
        let err = |v: Value| activity(&v).err().unwrap_or_default();
        assert!(err(json!({ "id": "a b", "kind": "timer", "title": "x" })).contains("id"));
        assert!(err(json!({ "id": "t", "title": "x" })).contains("kind"));
        assert!(err(json!({ "id": "t", "kind": "alarm", "title": "x" })).contains("kind"));
        assert!(err(json!({ "id": "t", "kind": "timer" })).contains("title"));
        assert!(err(json!({ "id": "t", "kind": "progress", "title": "x", "progress": 2 })).contains("0..1"));
        assert!(err(json!({ "id": "t", "kind": "timer", "title": "x", "ends_at": "soon" })).contains("ISO"));
        assert!(err(json!({ "id": "t", "op": "pause" })).contains("op"));
        assert_eq!(iso_secs("2027-01-15T09:00:00+01:00"), Some(1_800_000_000.0));
        assert!(iso_secs("2027-01-15T09:00").is_some());
    }
}
