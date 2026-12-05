//! Memory tools: what the agent keeps between sessions (os-memory: ~/.local/share/os/memory). The shell
//! lists the pinned, due and related memories in each turn's <memory> block; these tools save, find,
//! change and forget them. While the user has memory off (Settings > Memory) every tool refuses.
//! A memory saved or changed during a turn that read outside content (a fetched page, a notification
//! digest, an automation's event data: the shell's turn.json, provenance.rs) is marked with that origin;
//! the agent cannot choose or clear the mark.
use crate::registry::{arg, object, ok, opt, Outcome, Tool};
use crate::spec;
use os_memory::{Draft, Kind, Origin, Patch, Saved, Source, Store, KINDS};
use serde_json::{json, Value};

pub const TOOLS: &[Tool] = &[
    Tool {
        name: "memory_save",
        describe: || {
            "Remembers one thing across sessions: one or two sentences in the user's language. Save stable facts \
             and preferences the user states, people and projects they mention, plans and reminders with a date \
             (due), and decisions about the OS (\"background prompts use free providers only\"). Never save \
             secrets, passwords, keys or card numbers, health details unless the user explicitly asks, or what \
             is already on screen. A nearly identical memory is updated instead of duplicated. For a \
             notification at a set time use remind; a dated plan also goes in the calendar (calendar_add)."
                .into()
        },
        schema: || {
            object(
                json!({
                    "text": { "type": "string" },
                    "kind": { "type": "string", "enum": kind_names() },
                    "tags": { "type": "array", "items": { "type": "string" }, "description": "up to 6 short topic words" },
                    "due": { "type": "string", "description": "local YYYY-MM-DD or YYYY-MM-DD HH:MM, for plans and reminders" },
                    "source": { "type": "string", "enum": ["user", "agent", "tile"], "description": "user: the user said it (default); agent: you inferred it; tile: a tile recorded it" }
                }),
                &["text", "kind"],
            )
        },
        run: save,
    },
    Tool {
        name: "memory_search",
        describe: || {
            "Finds memories by words and tags, best and newest first; with no query lists them pinned and due \
             first. A query of several words finds memories with ANY of them, so search a topic in one call \
             with its synonyms and both languages (\"meeting meet appointment toplantı görüşme buluşma\"). \
             pattern is a case-insensitive regex over the text and tags for exact shapes (\"ahmet|mehmet\", \
             \"\\d{1,2}:\\d{2}\"). kind and due_before (YYYY-MM-DD) filter. Each turn's [Memory] block \
             already lists the pinned, due and most related ones."
                .into()
        },
        schema: || {
            object(
                json!({
                    "query": { "type": "string", "description": "words; a memory matching any of them is found" },
                    "pattern": { "type": "string", "description": "case-insensitive regex over text and tags" },
                    "kind": { "type": "string", "enum": kind_names() },
                    "due_before": { "type": "string", "description": "YYYY-MM-DD: only memories due on or before it" },
                    "limit": { "type": "integer", "description": "default 20, at most 50" }
                }),
                &[],
            )
        },
        run: search,
    },
    Tool {
        name: "memory_update",
        describe: || {
            "Changes a memory by id (from <memory> or memory_search) when a plan moves, a preference changes or a \
             fact is corrected. due \"\" clears the date; pinned keeps it in every turn's [Memory] block."
                .into()
        },
        schema: || {
            object(
                json!({
                    "id": { "type": "string" },
                    "text": { "type": "string" },
                    "kind": { "type": "string", "enum": kind_names() },
                    "tags": { "type": "array", "items": { "type": "string" } },
                    "due": { "type": "string" },
                    "pinned": { "type": "boolean" }
                }),
                &["id"],
            )
        },
        run: update,
    },
    Tool {
        name: "memory_forget",
        describe: || "Deletes a memory by id: when the user asks you to forget it, or it is done or wrong.".into(),
        schema: || object(json!({ "id": { "type": "string" } }), &["id"]),
        run: forget,
    },
];

fn kind_names() -> Vec<&'static str> {
    KINDS.iter().map(|k| k.name()).collect()
}

fn on() -> Result<(), String> {
    if os_memory::enabled() {
        Ok(())
    } else {
        Err(os_memory::OFF.into())
    }
}

fn kind_arg(args: &Value) -> Result<Option<Kind>, String> {
    match arg(args, "kind") {
        "" => Ok(None),
        k => Kind::parse(k).map(Some).ok_or_else(|| format!("kind is one of {}", kind_names().join(", "))),
    }
}

fn tags_arg(args: &Value) -> Option<Vec<String>> {
    opt(args, "tags").and_then(Value::as_array).map(|a| a.iter().filter_map(|t| t.as_str().map(str::to_string)).collect())
}

/// The text without emoji (the store's own checks follow).
fn text_arg(args: &Value) -> String {
    let mut text = json!(arg(args, "text"));
    spec::strip_emoji(&mut text);
    text.as_str().unwrap_or("").to_string()
}

/// The outside content the running turn read, from the shell's turn record: a fetched page first, then
/// a fenced block of notifications or event data in its prompt (or a turn kind that only carries such).
pub(crate) fn turn_origin(turn: Option<&Value>) -> Option<Origin> {
    let turn = turn?;
    if turn["fetched"].as_array().is_some_and(|f| !f.is_empty()) {
        return Some(Origin::Web);
    }
    let tags: Vec<&str> = turn["outside"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    if tags.iter().any(|t| ["notifications", "away-events"].contains(t)) || turn["kind"] == "away" {
        return Some(Origin::Notification);
    }
    if tags.iter().any(|t| ["event-data", "job-context"].contains(t)) || turn["kind"] == "rule" {
        return Some(Origin::Event);
    }
    None
}

fn origin_now() -> Option<Origin> {
    turn_origin(crate::provenance::turn().as_ref())
}

fn save(args: &Value) -> Outcome {
    on()?;
    let kind = kind_arg(args)?.ok_or("kind is required")?;
    let source = match arg(args, "source") {
        "" => Source::User,
        s => Source::parse(s).ok_or("source is user, agent or tile")?,
    };
    let draft = Draft { text: text_arg(args), kind, tags: tags_arg(args).unwrap_or_default(), due: os_memory::parse_due(arg(args, "due"))?, source, origin: origin_now() };
    match Store::open().save(draft, os_memory::now_secs())? {
        Saved::New(id) => ok(format!("Remembered as {id}.")),
        Saved::Updated(id) => ok(format!("{id} said nearly the same; updated it instead of adding another.")),
    }
}

fn search(args: &Value) -> Outcome {
    on()?;
    let kind = kind_arg(args)?;
    let due_before = match arg(args, "due_before") {
        "" => None,
        d => Some(os_memory::parse_day(d).ok_or("due_before is a date: YYYY-MM-DD")?),
    };
    let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(20).clamp(1, 50) as usize;
    let mut list = Store::open().load();
    let pattern = arg(args, "pattern");
    if !pattern.is_empty() {
        let re = regex::RegexBuilder::new(pattern)
            .case_insensitive(true)
            .size_limit(1 << 20)
            .build()
            .map_err(|e| format!("pattern is not a valid regex: {e}"))?;
        list.retain(|m| re.is_match(&m.text) || m.tags.iter().any(|t| re.is_match(t)));
    }
    let found = os_memory::search(&list, arg(args, "query"), kind, due_before, os_memory::now_secs());
    if found.is_empty() {
        return ok(if list.is_empty() { "No memories yet." } else { "No memory matches." });
    }
    let rows: Vec<String> = found.iter().take(limit).map(|m| format!("- {}{}", m.line(), tags(m))).collect();
    let more = found.len().saturating_sub(limit);
    ok(if more > 0 { format!("{}\n({more} more)", rows.join("\n")) } else { rows.join("\n") })
}

fn tags(m: &os_memory::Memory) -> String {
    if m.tags.is_empty() {
        String::new()
    } else {
        format!(" [{}]", m.tags.join(", "))
    }
}

fn update(args: &Value) -> Outcome {
    on()?;
    let id = arg(args, "id");
    let patch = Patch {
        text: opt(args, "text").map(|_| text_arg(args)),
        kind: kind_arg(args)?,
        tags: tags_arg(args),
        due: match opt(args, "due") {
            Some(_) => Some(os_memory::parse_due(arg(args, "due"))?),
            None => None,
        },
        pinned: opt(args, "pinned").and_then(Value::as_bool),
        // Only a mark, never a clearing: a clean turn leaves the old origin as it is.
        origin: origin_now().map(Some),
    };
    let m = Store::open().update(id, patch, os_memory::now_secs())?;
    ok(format!("Updated: {}", m.line()))
}

fn forget(args: &Value) -> Outcome {
    on()?;
    let m = Store::open().forget(arg(args, "id"))?;
    ok(format!("Forgot {}: {}", m.id, os_memory::short(&m.text, 80)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_turn_names_the_origin() {
        assert_eq!(turn_origin(None), None);
        assert_eq!(turn_origin(Some(&json!({ "kind": "user", "fetched": [], "outside": [] }))), None);
        assert_eq!(turn_origin(Some(&json!({ "kind": "user", "fetched": ["https://x.example/a"], "outside": ["notifications"] }))), Some(Origin::Web));
        assert_eq!(turn_origin(Some(&json!({ "kind": "user", "fetched": [], "outside": ["notifications"] }))), Some(Origin::Notification));
        assert_eq!(turn_origin(Some(&json!({ "kind": "away" }))), Some(Origin::Notification));
        assert_eq!(turn_origin(Some(&json!({ "kind": "rule", "outside": [] }))), Some(Origin::Event));
        assert_eq!(turn_origin(Some(&json!({ "kind": "heartbeat", "outside": ["event-data"] }))), Some(Origin::Event));
    }
}
