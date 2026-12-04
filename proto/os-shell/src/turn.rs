//! The turn the agent is running, for tile provenance: os-mcp reads it when a tile is made or changed
//! (os-mcp provenance.rs) and keeps the prompt, the agent, the model and what the turn read with the tile.
//! Written to $XDG_RUNTIME_DIR/os-shell/ (RAM): turn.json for the OS agent, turn-composer.json for workspace compose
//! turns. {"kind": "user|heartbeat|os|compose", "prompt"?, "at", "agent", "model"?, "reads": [path],
//! "fetched": [url], "outside": [tag]}; the files and pages arrive with the agent's tool calls during the
//! turn. `outside` names the fenced blocks of outside text the prompt carries (notifications, away-events,
//! event-data, job-context): os-mcp marks a memory saved in such a turn with its origin.
use crate::{PromptKind, Shell};
use serde_json::{json, Value};

/// The prompt is kept to this many characters.
const PROMPT_MAX: usize = 280;
/// Files and pages kept per turn.
const READS_MAX: usize = 12;

#[derive(Default)]
pub struct Turn {
    record: Value,
}

/// The turn files change on every prompt and tool call, so they live in the runtime folder (RAM), not on
/// the stick. Without XDG_RUNTIME_DIR (a dev run) they sit next to the session file.
fn path(name: &str) -> std::path::PathBuf {
    match std::env::var_os("XDG_RUNTIME_DIR").filter(|d| !d.is_empty()) {
        Some(d) => {
            let dir = std::path::PathBuf::from(d).join("os-shell");
            let _ = std::fs::create_dir_all(&dir);
            dir.join(name)
        }
        None => crate::session_file().with_file_name(name),
    }
}

fn write(name: &str, v: &Value) {
    let p = path(name);
    let tmp = p.with_extension("json.tmp");
    if std::fs::write(&tmp, v.to_string()).and_then(|_| std::fs::rename(&tmp, &p)).is_err() {
        log::warn!("[turn] could not write {}", p.display());
    }
}

/// The program an agent command runs ("opencode acp" -> opencode).
fn agent_name(cmd: &str) -> String {
    let first = cmd.split_whitespace().next().unwrap_or("agent");
    first.rsplit('/').next().unwrap_or(first).to_string()
}

/// The user's words of a prompt: without the attachment blocks and the [OS context], at most PROMPT_MAX.
fn words(text: &str) -> String {
    let head = text.split("\n\n[").next().unwrap_or(text).trim();
    match head.char_indices().nth(PROMPT_MAX) {
        Some((i, _)) => format!("{}…", head[..i].trim_end()),
        None => head.to_string(),
    }
}

/// The fenced blocks of outside text (fence.rs, os-rules) a prompt carries.
pub(crate) const OUTSIDE_TAGS: [&str; 4] = ["notifications", "away-events", "event-data", "job-context"];

fn outside(text: &str) -> Vec<&'static str> {
    OUTSIDE_TAGS.into_iter().filter(|t| text.contains(&format!("<{t}>"))).collect()
}

/// A workspace compose turn starts (the composer's own os-mcp reads this file).
pub fn begin_compose(agent_cmd: &str) {
    write("turn-composer.json", &json!({ "kind": "compose", "at": crate::keep::now_secs(), "agent": agent_name(agent_cmd) }));
}

impl Turn {
    /// The user's words of the running turn (none for a heartbeat or an OS turn).
    pub(crate) fn prompt(&self) -> Option<&str> {
        self.record["prompt"].as_str().filter(|p| !p.trim().is_empty())
    }
}

impl Shell {
    /// The display name of the model the harness runs, when it offers a model option.
    fn model_name(&self) -> Option<String> {
        let o = self.config.iter().find(|o| o.id == "model" || o.name.to_lowercase().contains("model"))?;
        Some(o.options.iter().find(|(v, _)| *v == o.current).map_or_else(|| o.current.clone(), |(_, n)| n.clone())).filter(|m| !m.is_empty())
    }

    /// A prompt goes to the agent: a new turn record.
    pub(crate) fn begin_turn(&mut self, kind: PromptKind, text: &str) {
        let mut record = json!({
            "kind": match kind { PromptKind::User => "user", PromptKind::Heartbeat => "heartbeat", PromptKind::Os => "os", PromptKind::Rule(_) => "rule", PromptKind::Away => "away" },
            "at": crate::keep::now_secs(),
            "agent": agent_name(&self.agent_cmd),
            "reads": [],
            "fetched": [],
            "outside": outside(text),
        });
        if kind == PromptKind::User {
            record["prompt"] = json!(words(text));
        }
        if let Some(m) = self.model_name() {
            record["model"] = json!(m);
        }
        write("turn.json", &record);
        self.turn.record = record;
        // The Plan Strip follows the user's own turns only (plan.rs).
        self.island.plan.begin((kind == PromptKind::User).then(|| words(text)), std::time::Instant::now());
    }

    /// A tool call (or its update) of the running turn: files it reads and pages it fetches join the record.
    pub(crate) fn note_tool(&mut self, u: &Value) {
        let (key, found): (&str, Vec<String>) = match u["kind"].as_str() {
            Some("read") | Some("search") => {
                ("reads", u["locations"].as_array().into_iter().flatten().filter_map(|l| l["path"].as_str().map(String::from)).collect())
            }
            Some("fetch") => ("fetched", u.pointer("/rawInput/url").and_then(Value::as_str).filter(|x| x.starts_with("http")).map(String::from).into_iter().collect()),
            _ => return,
        };
        let Some(list) = self.turn.record.get_mut(key).and_then(Value::as_array_mut) else { return };
        let mut changed = false;
        for f in found {
            if list.len() < READS_MAX && !list.iter().any(|x| x.as_str() == Some(f.as_str())) {
                list.push(json!(f));
                changed = true;
            }
        }
        if changed {
            write("turn.json", &self.turn.record);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prompt_words_and_agent_names() {
        assert_eq!(words("Show the weather\n\n[Tiles the user is pointing at]\n- id"), "Show the weather");
        assert_eq!(words(&"a".repeat(400)).chars().count(), PROMPT_MAX + 1);
        assert_eq!(agent_name("opencode acp"), "opencode");
        assert_eq!(agent_name("/usr/bin/claude-code-acp --x"), "claude-code-acp");
    }

    #[test]
    fn outside_text_is_named() {
        let digest = crate::fence::block("notifications", &["- 09:00 app \"Mail\" title \"x\"".into()]);
        assert_eq!(outside(&format!("Summarise these.

{digest}")), vec!["notifications"]);
        assert!(outside("Show the weather").is_empty());
    }
}
