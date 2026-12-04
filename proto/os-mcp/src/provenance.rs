//! Where a tile came from, kept in its view.json as `provenance` (the shell's Info view reads it):
//!   {"created": Turn, "updated": Turn, "agent": "opencode", "model": "…", "sources": [Source]}
//! A Turn is {"at": unix secs, "kind": "user|heartbeat|os|compose", "prompt"?: "the user's words, trimmed"};
//! a Source is {"url"}, {"command"}, {"media": "player"} or {"file"}: the tile's live source, the file
//! its numbers come from, and the files and pages the agent read during the turn.
//!
//! The shell writes the turn it is running to $XDG_RUNTIME_DIR/os-shell/ (turn.json; turn-composer.json for
//! workspace compose turns, which use the composer profile):
//!   {"kind", "prompt"?, "at", "agent", "model"?, "reads": [path], "fetched": [url]}
use crate::fsops::read_json;
use crate::paths::{expand_home, now_secs, shell_state_dir};
use crate::workspaces;
use serde_json::{json, Map, Value};

/// A turn file older than this belongs to a turn that is over.
const TURN_TTL: u64 = 30 * 60;
/// Sources kept per tile.
const SOURCES_MAX: usize = 8;

/// The turn the shell is running now, if any.
pub fn turn() -> Option<Value> {
    let name = if workspaces::composer() { "turn-composer.json" } else { "turn.json" };
    // The shell writes to $XDG_RUNTIME_DIR/os-shell/; the old place (its state folder) is read as a fallback for one release.
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").filter(|d| !d.is_empty()).map(|d| std::path::PathBuf::from(d).join("os-shell").join(name));
    runtime.and_then(|p| read_json(&p)).or_else(|| read_json(&shell_state_dir().join(name))).filter(|t| now_secs().saturating_sub(t["at"].as_u64().unwrap_or(0)) < TURN_TTL)
}

/// The current turn as a provenance Turn.
fn now_turn(turn: Option<&Value>) -> Value {
    let mut t = json!({ "at": now_secs(), "kind": turn.and_then(|t| t["kind"].as_str()).unwrap_or("agent") });
    if let Some(p) = turn.and_then(|t| t["prompt"].as_str()).filter(|p| !p.trim().is_empty()) {
        t["prompt"] = json!(p);
    }
    t
}

/// A view's own sources: its live source and its data file.
fn own(view: &Value) -> Vec<Value> {
    let mut out = Vec::new();
    let src = &view["source"];
    if let Some(u) = src["url"].as_str() {
        out.push(json!({ "url": u }));
    } else if let Some(c) = src["command"].as_str() {
        out.push(json!({ "command": c }));
    } else if src["media"].as_bool() == Some(true) {
        out.push(json!({ "media": src["player"].as_str().unwrap_or("") }));
    }
    if let Some(f) = view["data_file"].as_str() {
        out.push(json!({ "file": expand_home(f).to_string_lossy() }));
    }
    out
}

/// The tile's sources: its own, then what this and earlier turns read (deduplicated).
fn sources(view: &Value, turn: Option<&Value>, old: Option<&Value>) -> Vec<Value> {
    let mut out = own(view);
    let read = turn.into_iter().flat_map(|t| {
        let files = t["reads"].as_array().into_iter().flatten().filter_map(Value::as_str).map(|f| json!({ "file": f }));
        let pages = t["fetched"].as_array().into_iter().flatten().filter_map(Value::as_str).map(|u| json!({ "url": u }));
        files.chain(pages).collect::<Vec<_>>()
    });
    // An update keeps what earlier turns read; the old version's own sources are replaced by the new ones.
    let replaced = old.map(own).unwrap_or_default();
    let earlier = old
        .into_iter()
        .flat_map(|o| o["provenance"]["sources"].as_array().cloned().unwrap_or_default())
        .filter(|s| !replaced.contains(s) && s.get("command").is_none() && s.get("media").is_none());
    for s in read.chain(earlier) {
        if !out.contains(&s) {
            out.push(s);
        }
    }
    out.truncate(SOURCES_MAX);
    out
}

/// Writes `provenance` into a view that render_ui is about to place: created is kept from the version
/// it replaces (a tile from before provenance counts from its last update), updated is this turn.
pub fn stamp(view: &mut Value, old: Option<&Value>) {
    let turn = turn();
    let prior = old.map(|o| &o["provenance"]).filter(|p| p.is_object());
    let created = match (prior, old) {
        (Some(p), _) => p["created"].clone(),
        (None, Some(o)) => json!({ "at": o["updated"].as_u64().unwrap_or_else(now_secs), "kind": "agent" }),
        (None, None) => now_turn(turn.as_ref()),
    };
    let mut p = Map::new();
    p.insert("created".into(), created);
    p.insert("updated".into(), now_turn(turn.as_ref()));
    let pick = |key: &str| turn.as_ref().and_then(|t| t[key].as_str()).or_else(|| prior.and_then(|p| p[key].as_str())).map(String::from);
    for key in ["agent", "model"] {
        if let Some(v) = pick(key) {
            p.insert(key.into(), json!(v));
        }
    }
    let sources = sources(view, turn.as_ref(), old);
    if !sources.is_empty() {
        p.insert("sources".into(), Value::Array(sources));
    }
    view["provenance"] = Value::Object(p);
}

/// A change that is not a render_ui (edit_many, append_item): only `updated` moves.
pub fn touch(view: &mut Value) {
    let updated = now_turn(turn().as_ref());
    if view["provenance"].is_object() {
        view["provenance"]["updated"] = updated;
    } else {
        view["provenance"] = json!({ "created": { "at": view["updated"].as_u64().unwrap_or_else(now_secs), "kind": "agent" }, "updated": updated });
    }
}

/// How the tile was generated this time, in `provenance.gen` (the Info view shows it in one line):
/// {"via": "kit habits" | "recipe weather" | "spec" | "patch", "ms": since the turn began, "calls": tool
/// calls of the turn so far, "bytes": the size of spec and detail as JSON}.
pub fn gen(view: &mut Value, via: &str) {
    let bytes = view["spec"].to_string().len() + view.get("detail").map_or(0, |d| d.to_string().len());
    let mut g = json!({ "via": via, "bytes": bytes, "calls": crate::turnlog::calls() });
    if let Some(at) = turn().and_then(|t| t["at"].as_u64()) {
        let now_ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
        g["ms"] = json!(now_ms.saturating_sub(at * 1000));
    }
    if !view["provenance"].is_object() {
        view["provenance"] = json!({});
    }
    view["provenance"]["gen"] = g;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gen_records_how_a_tile_was_made() {
        let mut v = json!({ "spec": { "type": "Text", "props": { "text": "hi" } }, "provenance": { "created": {} } });
        gen(&mut v, "kit notes");
        let g = &v["provenance"]["gen"];
        assert_eq!(g["via"], "kit notes");
        assert_eq!(g["bytes"].as_u64(), Some(v["spec"].to_string().len() as u64));
        assert!(g["calls"].is_u64());
        assert!(v["provenance"]["created"].is_object(), "the rest of provenance stays");
    }

    #[test]
    fn sources_put_the_live_source_first_and_keep_earlier_reads() {
        let view = json!({ "source": { "url": "https://api.example/x", "every": 600 }, "data_file": "~/budget.csv" });
        let turn = json!({ "reads": ["/home/u/notes.md", "/home/u/notes.md"], "fetched": ["https://news.example/a"] });
        let old = json!({ "source": { "url": "https://api.example/old" }, "provenance": { "sources": [
            { "url": "https://api.example/old" }, { "file": "/home/u/plan.md" }, { "url": "https://news.example/b" }] } });
        let s = sources(&view, Some(&turn), Some(&old));
        assert_eq!(s[0], json!({ "url": "https://api.example/x" }));
        assert_eq!(s[1], json!({ "file": expand_home("~/budget.csv").to_string_lossy() }));
        assert_eq!(s[2], json!({ "file": "/home/u/notes.md" }));
        assert_eq!(s[3], json!({ "url": "https://news.example/a" }));
        // Earlier reads stay; the replaced live source does not.
        assert!(s.contains(&json!({ "file": "/home/u/plan.md" })) && s.contains(&json!({ "url": "https://news.example/b" })));
        assert!(!s.contains(&json!({ "url": "https://api.example/old" })));
        assert_eq!(s.iter().filter(|x| **x == json!({ "file": "/home/u/notes.md" })).count(), 1);
    }

    #[test]
    fn a_turn_without_words_has_no_prompt() {
        let t = now_turn(Some(&json!({ "kind": "heartbeat", "prompt": "  " })));
        assert_eq!(t["kind"], "heartbeat");
        assert!(t.get("prompt").is_none());
        assert_eq!(now_turn(None)["kind"], "agent");
    }
}
