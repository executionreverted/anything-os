//! Day notes: ~/.local/state/os/day-notes.json, {"YYYY-MM-DD": [{"text", "at" (unix s)}]}. The agent pins
//! a line to a date (the new-day review, a plan, "the dentist moved to Friday"); the top bar's calendar
//! shows them under that day. Read-only for the shell; os-mcp is the only writer.
use super::cmd::run;
use crate::fsops::{read_json, write_json};
use crate::paths::{home_dir, now_secs};
use crate::registry::{arg, object, ok, Outcome, Tool};
use crate::spec;
use serde_json::{json, Map, Value};

/// Notes kept per day (the oldest leaves first).
const PER_DAY: usize = 6;
/// Days kept behind and allowed ahead of today.
const KEEP_DAYS: u32 = 400;
const MAX_CHARS: usize = 200;

pub const TOOLS: &[Tool] = &[Tool {
    name: "day_note",
    describe: || {
        "Pins a short note to a calendar day; the top bar's calendar shows it under that day (a dot marks the \
         day). Use it for what matters on a date: today's plan from the new-day review, a deadline, something \
         the user asked to remember for a day. date: \"today\", \"tomorrow\", \"2026-12-24\", \"next friday\". \
         text: one line in the user's language (at most 200 characters); an empty text clears that day's notes. \
         An event with a time or a place belongs in the user's real calendar (calendar_add) when an account is \
         connected; a day note is for the rest."
            .into()
    },
    schema: || object(json!({ "date": { "type": "string" }, "text": { "type": "string" }, "note": { "type": "string", "description": crate::tileact::NOTE_ARG } }), &["date", "text"]),
    run: day_note,
}];

fn file() -> std::path::PathBuf {
    home_dir().join(".local/state/os/day-notes.json")
}

/// "today", "yarın", "2026-12-24", "next friday" → "2026-12-24" (anything `date -d` reads).
fn resolve_date(date: &str) -> Result<String, String> {
    let d = date.trim().to_lowercase();
    let d = match d.as_str() {
        "bugün" => "today",
        "yarın" => "tomorrow",
        "dün" => "yesterday",
        other => other,
    };
    if d.is_empty() || d.starts_with('-') {
        return Err("date is a day like \"today\", \"tomorrow\" or \"2026-12-24\"".into());
    }
    run("date", &["-d", d, "+%F"]).map_err(|_| format!("could not read the date \"{date}\" (try \"tomorrow\" or \"2026-12-24\")"))
}

/// Adds `text` to `day` (or clears the day for an empty text); drops days outside [`from`, `to`].
fn apply(notes: &mut Map<String, Value>, day: &str, text: &str, at: u64, from: &str, to: &str) {
    if text.is_empty() {
        notes.remove(day);
    } else {
        let list = notes.entry(day.to_string()).or_insert_with(|| json!([]));
        if let Some(rows) = list.as_array_mut() {
            if !rows.iter().any(|r| r["text"].as_str() == Some(text)) {
                rows.push(json!({ "text": text, "at": at }));
            }
            let extra = rows.len().saturating_sub(PER_DAY);
            rows.drain(..extra);
        }
    }
    notes.retain(|d, _| d.as_str() >= from && d.as_str() <= to);
}

fn day_note(args: &Value) -> Outcome {
    let mut text = json!(arg(args, "text"));
    spec::strip_emoji(&mut text);
    let text = text.as_str().unwrap_or("").split_whitespace().collect::<Vec<_>>().join(" ");
    if text.chars().count() > MAX_CHARS {
        return Err(format!("text is one line of at most {MAX_CHARS} characters"));
    }
    let day = resolve_date(arg(args, "date"))?;
    let from = run("date", &["-d", &format!("-{KEEP_DAYS} days"), "+%F"])?;
    let to = run("date", &["-d", &format!("+{KEEP_DAYS} days"), "+%F"])?;
    if day < from || day > to {
        return Err(format!("the date must be within {KEEP_DAYS} days of today"));
    }
    let mut notes = read_json(&file()).and_then(|v| v.as_object().cloned()).unwrap_or_default();
    apply(&mut notes, &day, &text, now_secs(), &from, &to);
    write_json(&file(), &Value::Object(notes.clone()))?;
    let n = notes.get(&day).and_then(|v| v.as_array()).map_or(0, Vec::len);
    ok(if text.is_empty() { format!("Cleared the notes of {day}.") } else { format!("Pinned to {day} ({n} note(s) that day).") })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_append_dedupe_cap_and_prune() {
        let mut m = Map::new();
        m.insert("2020-01-01".into(), json!([{ "text": "old", "at": 1 }]));
        apply(&mut m, "2026-12-04", "Dentist 15:00", 10, "2025-11-01", "2028-01-01");
        apply(&mut m, "2026-12-04", "Dentist 15:00", 11, "2025-11-01", "2028-01-01");
        assert!(!m.contains_key("2020-01-01"), "days outside the window are dropped");
        assert_eq!(m["2026-12-04"].as_array().unwrap().len(), 1, "the same text is pinned once");
        for i in 0..10 {
            apply(&mut m, "2026-12-04", &format!("n{i}"), 20 + i, "2025-11-01", "2028-01-01");
        }
        let rows = m["2026-12-04"].as_array().unwrap();
        assert_eq!(rows.len(), PER_DAY);
        assert_eq!(rows.last().unwrap()["text"], "n9");
        apply(&mut m, "2026-12-04", "", 30, "2025-11-01", "2028-01-01");
        assert!(m.is_empty(), "an empty text clears the day");
    }

    #[test]
    fn dates_resolve() {
        if run("date", &["+%F"]).is_err() {
            return;
        }
        assert_eq!(resolve_date("2026-12-24").unwrap(), "2026-12-24");
        assert_eq!(resolve_date("bugün").unwrap(), run("date", &["+%F"]).unwrap());
        assert!(resolve_date("-x").is_err());
        assert!(resolve_date("not a date at all").is_err());
    }
}
