//! Reminders: ~/.local/state/os-shell/reminders.json, a list of {id, at (unix s), text}. The shell fires
//! them (a REMINDER notification) and drops fired ones; os-mcp writes the list and sends /reminders-reload.
use super::cmd::{local_time, run};
use crate::fsops::{read_json, write_json};
use crate::paths::{now_secs, shell_state_dir};
use crate::registry::{arg, object, ok, Outcome, Tool};
use crate::{inbox, spec};
use serde_json::{json, Value};

const MAX_AHEAD_S: u64 = 30 * 86_400;

pub const TOOLS: &[Tool] = &[
    Tool {
        name: "remind",
        describe: || {
            "Sets a reminder the OS shows at a time, even if you are not running then. at: a delay (\"10m\", \"2h\", \
             \"1d\", \"90s\", \"in 20 minutes\", \"20 dk\") or a time (\"18:30\", \"tomorrow 9:00\", \"2026-12-24 10:00\"). \
             Up to 30 days ahead. text: what to remind, in the user's language."
                .into()
        },
        schema: || object(json!({ "at": { "type": "string" }, "text": { "type": "string" } }), &["at", "text"]),
        run: remind,
    },
    Tool {
        name: "list_reminders",
        describe: || "Lists the pending reminders with their ids and times.".into(),
        schema: || object(json!({}), &[]),
        run: list,
    },
    Tool {
        name: "cancel_reminder",
        describe: || "Cancels a pending reminder by id (from list_reminders).".into(),
        schema: || object(json!({ "id": { "type": "string" } }), &["id"]),
        run: cancel,
    },
];

fn file() -> std::path::PathBuf {
    shell_state_dir().join("reminders.json")
}

fn load() -> Vec<Value> {
    read_json(&file()).and_then(|v| v.as_array().cloned()).unwrap_or_default()
}

fn save(list: &[Value]) -> Result<(), String> {
    write_json(&file(), &json!(list))?;
    inbox::send("/reminders-reload")
}

/// Seconds for a delay like "10m", "in 2 hours", "20 dk"; None when it is not a delay.
fn parse_delay(s: &str) -> Option<u64> {
    let s = s.trim().to_lowercase();
    let s = s.strip_prefix("in ").unwrap_or(&s).trim();
    let split = s.find(|c: char| !c.is_ascii_digit())?;
    let n: u64 = s[..split].parse().ok()?;
    let unit = s[split..].trim().trim_end_matches(" sonra");
    let mult = match unit {
        "s" | "sec" | "secs" | "second" | "seconds" | "sn" | "saniye" => 1,
        "m" | "min" | "mins" | "minute" | "minutes" | "dk" | "dakika" => 60,
        "h" | "hr" | "hrs" | "hour" | "hours" | "sa" | "saat" => 3600,
        "d" | "day" | "days" | "g" | "gün" => 86_400,
        _ => return None,
    };
    Some(n * mult)
}

/// Unix time for `at`: a delay, or anything `date -d` understands (a bare HH:MM already past means tomorrow).
fn parse_at(at: &str) -> Result<u64, String> {
    if let Some(d) = parse_delay(at) {
        return Ok(now_secs() + d);
    }
    let ts: u64 = run("date", &["-d", at, "+%s"])
        .ok()
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| format!("could not read the time \"{at}\" (try \"10m\", \"18:30\" or \"tomorrow 9:00\")"))?;
    let bare_clock = at.trim().len() <= 5 && at.contains(':');
    Ok(if bare_clock && ts <= now_secs() { ts + 86_400 } else { ts })
}

fn remind(args: &Value) -> Outcome {
    let mut text = json!(arg(args, "text"));
    spec::strip_emoji(&mut text);
    let text = text.as_str().unwrap_or("").to_string();
    if text.is_empty() || text.chars().count() > 140 {
        return Err("text is one line of 1-140 characters".into());
    }
    let at = parse_at(arg(args, "at"))?;
    let now = now_secs();
    if at <= now || at > now + MAX_AHEAD_S {
        return Err("the time must be in the future and at most 30 days ahead".into());
    }
    let id = format!("r-{at}-{}", now % 1000);
    let mut list = load();
    list.push(json!({ "id": id, "at": at, "text": text }));
    list.sort_by_key(|r| r["at"].as_u64().unwrap_or(0));
    save(&list)?;
    ok(format!("Reminder {id} set for {} (in {} min).", local_time(at), (at - now).div_ceil(60)))
}

fn list(_: &Value) -> Outcome {
    let now = now_secs();
    let rows: Vec<String> = load()
        .iter()
        .filter(|r| r["at"].as_u64().unwrap_or(0) > now)
        .map(|r| {
            let at = r["at"].as_u64().unwrap_or(0);
            format!("- {} : {} at {}", r["id"].as_str().unwrap_or("?"), r["text"].as_str().unwrap_or(""), local_time(at))
        })
        .collect();
    ok(if rows.is_empty() { "No pending reminders.".into() } else { rows.join("\n") })
}

fn cancel(args: &Value) -> Outcome {
    let id = arg(args, "id");
    let mut list = load();
    let before = list.len();
    list.retain(|r| r["id"].as_str() != Some(id));
    if list.len() == before {
        return Err(format!("There is no reminder \"{id}\"."));
    }
    save(&list)?;
    ok(format!("Reminder {id} cancelled."))
}

#[cfg(test)]
mod tests {
    use super::parse_delay;

    #[test]
    fn delays() {
        assert_eq!(parse_delay("1m"), Some(60));
        assert_eq!(parse_delay("in 2 hours"), Some(7200));
        assert_eq!(parse_delay("20 dk"), Some(1200));
        assert_eq!(parse_delay("90s"), Some(90));
        assert_eq!(parse_delay("18:30"), None);
    }
}
