//! Tools that talk to the shell through its inbox: notify, offer_choices, set_light, show.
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
];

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

fn show(args: &Value) -> Outcome {
    let id = arg(args, "id");
    if !artifact::slug_ok(id) || artifact::read_view(id).is_none() {
        return Err(format!("There is no tile named \"{id}\"."));
    }
    inbox::send(&format!("/open {id}"))?;
    ok(format!("\"{id}\" is open in the focus view (it stays closed if it has nothing more to show)."))
}
