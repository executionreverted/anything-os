//! The intent cache: what the user asked for, and the tile that answered it, so the agent can reuse a
//! tile it made before instead of composing one again. Every write of a tile records
//! `<artifacts>/.intents.json`: [{"id", "title", "prompt", "hash" (of the normalised prompt), "via",
//! "kit": {id, params}?, "bytes", "at"}], one entry per tile, newest last. `tile_recall {query}` ranks
//! the entries of tiles the user kept (still on a desktop; removed ones drop out) and answers with up to
//! three compact lines: the kit call to repeat, or the spec tile to copy with tile_patch `from`.
use crate::artifact::{self, pinned};
use crate::fsops::{read_json, write_json};
use crate::paths::{artifacts_dir, now_secs};
use crate::registry::{arg, object, ok, Outcome, Tool};
use serde_json::{json, Value};
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;

/// Entries kept (the oldest go first).
const KEEP: usize = 300;
const SHOWN: usize = 3;
const PROMPT_MAX: usize = 160;

fn path() -> PathBuf {
    artifacts_dir().join(".intents.json")
}

fn entries() -> Vec<Value> {
    read_json(&path()).and_then(|v| v.as_array().cloned()).unwrap_or_default()
}

/// Lowercase words without Turkish marks, so "Alışkanlık" and "aliskanlik" meet.
pub(crate) fn words(s: &str) -> Vec<String> {
    let folded: String = s
        .chars()
        .flat_map(char::to_lowercase)
        // "İ" lowercases to i and a combining dot.
        .filter(|c| *c != '\u{307}')
        .map(|c| match c {
            'ı' | 'î' => 'i',
            'â' => 'a',
            'ş' => 's',
            'ğ' => 'g',
            'ü' => 'u',
            'ö' => 'o',
            'ç' => 'c',
            c if c.is_alphanumeric() => c,
            _ => ' ',
        })
        .collect();
    folded.split_whitespace().filter(|w| w.chars().count() >= 2).map(String::from).collect()
}

/// The hash of a prompt's words (order and punctuation aside, so "a habit tracker!" and "habit tracker a" match).
pub fn hash(prompt: &str) -> u64 {
    let mut w = words(prompt);
    w.sort();
    w.dedup();
    let mut h = DefaultHasher::new();
    w.hash(&mut h);
    h.finish()
}

/// Records the tile just written with the words of the turn that made it.
pub fn remember(id: &str, view: &Value) {
    if view["kind"].as_str() == Some("deck") {
        return;
    }
    let prompt = crate::provenance::turn().and_then(|t| t["prompt"].as_str().map(String::from)).unwrap_or_default();
    let prompt: String = prompt.trim().chars().take(PROMPT_MAX).collect();
    let mut list = entries();
    let old = list.iter().position(|e| e["id"] == id).map(|i| list.remove(i));
    // An update without words (a heartbeat, a patch) keeps the words that made the tile.
    let prompt = if prompt.is_empty() { old.as_ref().and_then(|o| o["prompt"].as_str()).unwrap_or("").to_string() } else { prompt };
    let mut e = json!({
        "id": id,
        "title": view["title"],
        "prompt": prompt,
        "hash": hash(&prompt).to_string(),
        "via": view["provenance"]["gen"]["via"],
        "bytes": view["spec"].to_string().len(),
        "at": now_secs(),
    });
    if view["kit"].is_object() {
        e["kit"] = view["kit"].clone();
    }
    list.push(e);
    let extra = list.len().saturating_sub(KEEP);
    list.drain(..extra);
    let _ = write_json(&path(), &Value::Array(list));
}

/// How well an entry answers the query: shared words (a prefix of 4+ letters counts half), the very
/// same words, a pinned tile.
fn score(e: &Value, query: &[String], qhash: u64, pins: &[String]) -> f64 {
    let kit = e["kit"]["id"].as_str().unwrap_or("");
    let hay: Vec<String> = [e["prompt"].as_str().unwrap_or(""), e["title"].as_str().unwrap_or(""), e["id"].as_str().unwrap_or(""), kit]
        .iter()
        .flat_map(|s| words(s))
        .collect();
    let mut s = 0.0;
    for q in query {
        if hay.iter().any(|h| h == q) {
            s += 2.0;
        } else if q.chars().count() >= 4 && hay.iter().any(|h| h.starts_with(q.as_str()) || (h.chars().count() >= 4 && q.starts_with(h.as_str()))) {
            s += 1.0;
        }
    }
    if s == 0.0 {
        return 0.0;
    }
    if e["hash"].as_str() == Some(qhash.to_string().as_str()) {
        s += 10.0;
    }
    if e["id"].as_str().is_some_and(|id| pins.iter().any(|p| p == id)) {
        s += 1.0;
    }
    s
}

/// Up to three kept tiles that answered something like `query`, best first.
pub fn recall(query: &str) -> Vec<Value> {
    let q = words(query);
    if q.is_empty() {
        return Vec::new();
    }
    let qhash = hash(query);
    let pins = pinned();
    let mut hits: Vec<(f64, u64, Value)> = entries()
        .into_iter()
        .filter(|e| e["id"].as_str().is_some_and(|id| artifact::read_view(id).is_some()))
        .map(|e| (score(&e, &q, qhash, &pins), e["at"].as_u64().unwrap_or(0), e))
        .filter(|(s, _, _)| *s > 0.0)
        .collect();
    hits.sort_by(|a, b| b.0.total_cmp(&a.0).then(b.1.cmp(&a.1)));
    hits.into_iter().take(SHOWN).map(|(_, _, e)| e).collect()
}

/// One compact line for an entry: what to call to get the same tile again.
fn line(e: &Value) -> String {
    let id = e["id"].as_str().unwrap_or("");
    let title = e["title"].as_str().unwrap_or(id);
    let asked = match e["prompt"].as_str().filter(|p| !p.is_empty()) {
        Some(p) => format!(" asked \"{p}\""),
        None => String::new(),
    };
    let reuse = if e["kit"].is_object() {
        json!({ "kit": e["kit"]["id"], "params": e["kit"]["params"] }).to_string()
    } else {
        // A copy needs no ops; in the composer the new id names the workspace it goes to.
        let new = if crate::workspaces::composer() { "ws-<workspace>-<name>" } else { "<new>" };
        format!("tile_patch {{\"id\":\"{new}\",\"from\":\"{id}\"}} ({} B spec)", e["bytes"].as_u64().unwrap_or(0))
    };
    format!("- {id} \"{title}\"{asked}: {reuse}")
}

pub const TOOLS: &[Tool] = &[Tool {
    name: "tile_recall",
    describe: || {
        "Up to 3 kept tiles that answered a similar request, each with the call that makes it again. Use it \
         before composing a tile like an earlier one (\"like yesterday's\")."
            .into()
    },
    schema: || object(json!({ "query": { "type": "string" } }), &["query"]),
    run,
}];

fn run(args: &Value) -> Outcome {
    let hits = recall(arg(args, "query"));
    if hits.is_empty() {
        return ok("No kept tile matches; make it with tile_kit (or render_ui).");
    }
    ok(hits.iter().map(line).collect::<Vec<_>>().join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_and_hashes_ignore_case_order_and_marks() {
        assert_eq!(words("Alışkanlık takibi!"), vec!["aliskanlik", "takibi"]);
        assert_eq!(hash("a Habit tracker"), hash("tracker, habit"));
        assert_ne!(hash("habit tracker"), hash("expense tracker"));
    }

    #[test]
    fn ranking_prefers_the_same_words_then_shared_words_then_pins() {
        let q = words("expense tracker for food");
        let qh = hash("expense tracker for food");
        let exact = json!({ "id": "spend", "title": "Spending", "prompt": "expense tracker for food", "hash": qh.to_string() });
        let near = json!({ "id": "expenses", "title": "Expenses", "prompt": "track what I spend", "kit": { "id": "expenses" }, "hash": "1" });
        let other = json!({ "id": "weather", "title": "Weather", "prompt": "weather in Istanbul", "hash": "2" });
        let pins = vec!["expenses".to_string()];
        let (a, b, c) = (score(&exact, &q, qh, &pins), score(&near, &q, qh, &pins), score(&other, &q, qh, &pins));
        assert!(a > b && b > c && c == 0.0, "{a} {b} {c}");
        // A prefix counts: "tracker" meets "track".
        assert!(score(&json!({ "id": "x", "prompt": "habit track" }), &words("habit tracker"), 0, &[]) == 3.0);
    }

    #[test]
    fn lines_say_how_to_make_it_again() {
        let kit = json!({ "id": "habits", "title": "Habits", "prompt": "track running", "kit": { "id": "habits", "params": { "habits": ["Run"] } } });
        assert_eq!(line(&kit), "- habits \"Habits\" asked \"track running\": {\"kit\":\"habits\",\"params\":{\"habits\":[\"Run\"]}}");
        let spec = json!({ "id": "build", "title": "Build", "bytes": 900 });
        assert!(line(&spec).contains("\"from\":\"build\"") && line(&spec).contains("900 B"));
    }
}
