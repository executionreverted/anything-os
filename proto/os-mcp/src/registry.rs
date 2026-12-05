//! The tool registry: every module lists its tools here as plain data (name, description, schema, run).
use serde_json::{json, Value};

pub struct Tool {
    pub name: &'static str,
    pub describe: fn() -> String,
    pub schema: fn() -> Value,
    pub run: fn(&Value) -> Outcome,
}

pub struct Image {
    pub base64: String,
    pub mime: &'static str,
}

pub struct Reply {
    pub text: String,
    pub image: Option<Image>,
}

pub type Outcome = Result<Reply, String>;

pub fn ok(text: impl Into<String>) -> Outcome {
    Ok(Reply { text: text.into(), image: None })
}

/// Every tool the server offers, in the order tools/list shows them.
pub fn all() -> Vec<&'static Tool> {
    let groups: &[&'static [Tool]] = &[
        crate::tiles::TOOLS,
        crate::kits::TOOLS,
        crate::catalog::TOOLS,
        crate::patch::TOOLS,
        crate::intents::TOOLS,
        crate::bulk::TOOLS,
        crate::deck::TOOLS,
        crate::history::TOOLS,
        crate::tileact::TOOLS,
        crate::desktop::TOOLS,
        crate::preview::TOOLS,
        crate::brief::TOOLS,
    ];
    let tail: &[&'static [Tool]] = &[crate::scrolls::TOOLS, crate::media::TOOLS, crate::video::TOOLS, crate::memory::TOOLS, crate::notes::TOOLS, crate::timeline::TOOLS, crate::collections::TOOLS, crate::rules::TOOLS, crate::setext::TOOLS, crate::attic::TOOLS, crate::workspaces::TOOLS, crate::bays::TOOLS];
    let tools = groups.iter().chain(crate::ostools::GROUPS).chain(tail).copied().flat_map(|g: &'static [Tool]| g.iter());
    // Workspace compose turns get a small, fixed set (docs/workspaces.md 10.2); the composer's own
    // bookkeeping tools are not offered to the OS agent's turns.
    let composer = crate::workspaces::composer();
    tools
        .filter(|t| if composer { crate::workspaces::COMPOSER_TOOLS.contains(&t.name) } else { !crate::workspaces::COMPOSER_ONLY.contains(&t.name) })
        .collect()
}

pub fn list() -> Value {
    let tools: Vec<Value> = all()
        .into_iter()
        .map(|t| json!({ "name": t.name, "description": (t.describe)(), "inputSchema": (t.schema)() }))
        .collect();
    json!(tools)
}

/// Some agents send the arguments as one JSON string; the tools read an object.
fn unstring(args: &Value) -> Option<Value> {
    args.as_str().and_then(|s| serde_json::from_str::<Value>(s).ok()).filter(Value::is_object)
}

/// Runs a tool. Past the turn's soft budget every result (an error too) ends with the BUDGET nudge.
pub fn call(name: &str, args: &Value) -> Outcome {
    let parsed = unstring(args);
    let args = parsed.as_ref().unwrap_or(args);
    let nudge = crate::turnlog::note_call(name);
    let out = match all().into_iter().find(|t| t.name == name) {
        Some(t) => (t.run)(args),
        None => Err(format!("unknown tool: {name}")),
    };
    match (out, nudge) {
        (Ok(mut r), Some(n)) => {
            r.text = format!("{}\n{n}", r.text);
            Ok(r)
        }
        (Err(e), Some(n)) => Err(format!("{e}\n{n}")),
        (out, None) => out,
    }
}

/// A string argument, trimmed; "" when absent.
pub fn arg<'a>(args: &'a Value, key: &str) -> &'a str {
    args.get(key).and_then(|v| v.as_str()).map(str::trim).unwrap_or("")
}

/// An optional argument that is present and not null.
pub fn opt<'a>(args: &'a Value, key: &str) -> Option<&'a Value> {
    args.get(key).filter(|v| !v.is_null())
}

/// An object schema with the given properties and required keys.
pub fn object(props: Value, required: &[&str]) -> Value {
    json!({ "type": "object", "properties": props, "required": required })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arguments_sent_as_a_string_are_read_as_the_object() {
        assert_eq!(unstring(&json!("{\"id\": \"life\"}")), Some(json!({ "id": "life" })));
        assert_eq!(unstring(&json!({ "id": "life" })), None);
        assert_eq!(unstring(&json!("life")), None);
    }
}
