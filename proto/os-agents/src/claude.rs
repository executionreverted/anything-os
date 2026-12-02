//! Claude Code sessions: ~/.claude/projects/<ENC(cwd)>/<sessionId>.jsonl (append-only JSONL), plus the
//! live registry ~/.claude/sessions/<pid>.json. Read-only; never touches .credentials.json or ide/*.lock.
use crate::jsonl;
use crate::model::*;
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Files up to this size are read completely; bigger ones are sampled (head + tail).
const FULL_LIMIT: u64 = 16 * 1024 * 1024;
const HEAD: u64 = 256 * 1024;
const TAIL: u64 = 1024 * 1024;
/// The reader shows at most the last this-many bytes of a transcript.
const READER_TAIL: u64 = 8 * 1024 * 1024;
const MAX_ITEMS: usize = 600;

pub fn root() -> PathBuf {
    std::env::var_os("CLAUDE_CONFIG_DIR").filter(|v| !v.is_empty()).map(PathBuf::from).unwrap_or_else(|| home().join(".claude"))
}

/// Project folder name for a cwd: every character outside [A-Za-z0-9] becomes '-'. Lossy; never decode it.
#[allow(dead_code)] // used by the tests and kept as the documented folder rule
pub fn enc(cwd: &str) -> String {
    cwd.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect()
}

/// Main transcripts (not subagent sidechains): projects/*/*.jsonl, with their modification time and size.
pub fn transcripts(root: &Path) -> Vec<(PathBuf, i64, u64)> {
    let mut out = Vec::new();
    let Ok(projects) = std::fs::read_dir(root.join("projects")) else { return out };
    for p in projects.flatten() {
        let Ok(files) = std::fs::read_dir(p.path()) else { continue };
        for f in files.flatten() {
            let path = f.path();
            if path.extension().and_then(|e| e.to_str()) != Some("jsonl") {
                continue;
            }
            if let Ok(m) = f.metadata() {
                if m.is_file() && m.len() > 0 {
                    out.push((path, mtime_ms(&m), m.len()));
                }
            }
        }
    }
    out
}

#[derive(Default)]
struct Acc {
    cwd: Option<String>,
    relocated: Option<String>,
    branch: Option<String>,
    first_prompt: Option<String>,
    custom_title: Option<String>,
    agent_name: Option<String>,
    last_prompt: Option<String>,
    first_ts: Option<i64>,
    last_ts: Option<i64>,
    model: Option<String>,
    prompts: usize,
    replies: usize,
    last_reply_id: Option<String>,
}

fn str_of<'a>(v: &'a Value, k: &str) -> Option<&'a str> {
    v.get(k).and_then(|x| x.as_str()).filter(|s| !s.is_empty())
}

/// First typed text of a user message, or None for tool results / injected context.
fn user_text(v: &Value) -> Option<String> {
    let content = v.get("message")?.get("content")?;
    match content {
        Value::String(s) => Some(s.clone()),
        Value::Array(blocks) => {
            if blocks.iter().any(|b| str_of(b, "type") == Some("tool_result")) {
                return None;
            }
            blocks.iter().find(|b| str_of(b, "type") == Some("text")).and_then(|b| str_of(b, "text")).map(str::to_string)
        }
        _ => None,
    }
}

impl Acc {
    fn feed(&mut self, v: &Value, count: bool) {
        let ty = str_of(v, "type").unwrap_or("");
        match ty {
            "custom-title" => self.custom_title = str_of(v, "customTitle").map(str::to_string).or(self.custom_title.take()),
            "agent-name" => self.agent_name = str_of(v, "agentName").map(str::to_string).or(self.agent_name.take()),
            "last-prompt" => self.last_prompt = str_of(v, "lastPrompt").map(str::to_string).or(self.last_prompt.take()),
            "relocated" => self.relocated = str_of(v, "relocatedCwd").map(str::to_string).or(self.relocated.take()),
            "user" | "assistant" | "attachment" | "system" => {
                if v.get("isSidechain").and_then(|b| b.as_bool()) == Some(true) {
                    return;
                }
                if self.cwd.is_none() {
                    self.cwd = str_of(v, "cwd").map(str::to_string);
                }
                if let Some(b) = str_of(v, "gitBranch") {
                    self.branch = Some(b.to_string());
                }
                if let Some(ts) = str_of(v, "timestamp").and_then(parse_iso_ms) {
                    self.first_ts = Some(self.first_ts.map_or(ts, |f| f.min(ts)));
                    self.last_ts = Some(self.last_ts.map_or(ts, |l| l.max(ts)));
                }
                let meta = v.get("isMeta").and_then(|b| b.as_bool()) == Some(true);
                if ty == "user" && !meta && v.get("isCompactSummary").and_then(|b| b.as_bool()) != Some(true) {
                    if let Some(text) = user_text(v) {
                        if !is_injected(&text) && !text.trim().is_empty() {
                            if count {
                                self.prompts += 1;
                            }
                            if self.first_prompt.is_none() {
                                self.first_prompt = Some(one_line(&text, 140));
                            }
                        }
                    }
                }
                if ty == "assistant" {
                    let msg = v.get("message");
                    if let Some(m) = msg.and_then(|m| str_of(m, "model")).filter(|m| !m.starts_with('<')) {
                        self.model = Some(m.to_string());
                    }
                    let has_text = msg
                        .and_then(|m| m.get("content"))
                        .and_then(|c| c.as_array())
                        .map_or(false, |a| a.iter().any(|b| str_of(b, "type") == Some("text")));
                    let id = msg.and_then(|m| str_of(m, "id")).map(str::to_string);
                    if count && has_text && (id.is_none() || id != self.last_reply_id) {
                        self.replies += 1;
                        self.last_reply_id = id;
                    }
                }
            }
            _ => {}
        }
    }
}

/// Summary row for one transcript, or None when the file holds no conversation.
pub fn summarize(path: &Path, mtime: i64, size: u64) -> Option<Session> {
    let mut acc = Acc::default();
    let mut approx = false;
    if size <= FULL_LIMIT {
        jsonl::for_each(path, 0, size, |v| {
            acc.feed(&v, true);
            true
        })
        .ok()?;
    } else {
        // Head for cwd / first prompt; tail for the latest title, model and time. Count is extrapolated.
        jsonl::for_each(path, 0, HEAD, |v| {
            acc.feed(&v, true);
            true
        })
        .ok()?;
        let head_count = acc.prompts + acc.replies;
        acc.prompts = 0;
        acc.replies = 0;
        acc.last_reply_id = None;
        jsonl::for_each(path, size - TAIL, size, |v| {
            acc.feed(&v, true);
            true
        })
        .ok()?;
        let sampled = head_count + acc.prompts + acc.replies;
        acc.prompts = ((sampled as f64) * (size as f64) / ((HEAD + TAIL) as f64)).round() as usize;
        acc.replies = 0;
        approx = true;
    }
    if acc.prompts + acc.replies == 0 && acc.first_prompt.is_none() {
        return None;
    }
    let id = path.file_stem()?.to_string_lossy().into_owned();
    let sidecar = path.with_extension("").join("custom-title.json");
    let sidecar_title = std::fs::read_to_string(sidecar)
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .and_then(|v| str_of(&v, "customTitle").map(str::to_string));
    let title = acc
        .custom_title
        .or(sidecar_title)
        .or(acc.agent_name)
        .or(acc.first_prompt)
        .or(acc.last_prompt.map(|p| one_line(&p, 140)))
        .unwrap_or_default();
    Some(Session {
        harness: Harness::Claude,
        id,
        title: one_line(&title, 140),
        cwd: acc.relocated.or(acc.cwd).unwrap_or_default(),
        branch: acc.branch.filter(|b| b != "HEAD"),
        model: acc.model,
        messages: acc.prompts + acc.replies,
        approx,
        created_ms: acc.first_ts.unwrap_or(mtime),
        updated_ms: acc.last_ts.unwrap_or(mtime),
        source: path.to_path_buf(),
    })
}

/// The conversation as display items (tail of huge files only).
pub fn transcript(path: &Path) -> Transcript {
    let size = jsonl::size(path);
    let start = size.saturating_sub(READER_TAIL);
    let mut t = Transcript { head_cut: start > 0, ..Default::default() };
    let mut cwd = String::new();
    // tool_use id -> item index, to attach results.
    let mut tools: HashMap<String, usize> = HashMap::new();
    let mut last_msg: Option<String> = None;
    let _ = jsonl::for_each(path, start, size, |v| {
        let ty = str_of(&v, "type").unwrap_or("");
        if !matches!(ty, "user" | "assistant" | "system") || v.get("isSidechain").and_then(|b| b.as_bool()) == Some(true) {
            return true;
        }
        if cwd.is_empty() {
            cwd = str_of(&v, "cwd").unwrap_or("").to_string();
        }
        let ts = str_of(&v, "timestamp").and_then(parse_iso_ms);
        let meta = v.get("isMeta").and_then(|b| b.as_bool()) == Some(true);
        match ty {
            "user" => {
                last_msg = None;
                if v.get("isCompactSummary").and_then(|b| b.as_bool()) == Some(true) {
                    t.items.push(Item::Note { text: "compacted".into(), error: false });
                    return true;
                }
                let Some(content) = v.get("message").and_then(|m| m.get("content")) else { return true };
                let push_text = |items: &mut Vec<Item>, text: &str| {
                    if let Some(cmd) = slash_command(text) {
                        items.push(Item::Note { text: cmd, error: false });
                    } else if !is_injected(text) && !text.trim().is_empty() {
                        items.push(Item::User { text: clip(text.trim(), 6000, 200), ts });
                    }
                };
                match content {
                    Value::String(s) if !meta => push_text(&mut t.items, s),
                    Value::Array(blocks) => {
                        for b in blocks {
                            match str_of(b, "type") {
                                Some("text") if !meta => push_text(&mut t.items, str_of(b, "text").unwrap_or("")),
                                Some("image") if !meta => t.items.push(Item::User { text: "[image]".into(), ts }),
                                Some("tool_result") => {
                                    let id = str_of(b, "tool_use_id").unwrap_or("");
                                    if let Some(&ix) = tools.get(id) {
                                        let out = b.get("content").map(json_text).unwrap_or_default();
                                        let err = b.get("is_error").and_then(|e| e.as_bool()) == Some(true);
                                        if let Some(Item::Tool { detail, error, .. }) = t.items.get_mut(ix) {
                                            if !out.trim().is_empty() {
                                                detail.push_str(&format!("\n→ {}", clip(out.trim(), 1500, 24)));
                                            }
                                            *error |= err;
                                        }
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                    _ => {}
                }
            }
            "assistant" => {
                let Some(msg) = v.get("message") else { return true };
                if let Some(m) = str_of(msg, "model").filter(|m| !m.starts_with('<')) {
                    t.model = Some(m.to_string());
                }
                if v.get("isApiErrorMessage").and_then(|b| b.as_bool()) == Some(true) {
                    t.items.push(Item::Note { text: "api error".into(), error: true });
                    return true;
                }
                let id = str_of(msg, "id").map(str::to_string);
                let same = id.is_some() && id == last_msg;
                last_msg = id;
                for b in msg.get("content").and_then(|c| c.as_array()).into_iter().flatten() {
                    match str_of(b, "type") {
                        Some("text") => {
                            let text = str_of(b, "text").unwrap_or("").trim();
                            if text.is_empty() {
                                continue;
                            }
                            match t.items.last_mut() {
                                Some(Item::Assistant { text: prev, .. }) if same => {
                                    prev.push_str("\n\n");
                                    prev.push_str(&clip(text, 6000, 200));
                                }
                                _ => t.items.push(Item::Assistant { text: clip(text, 6000, 200), ts }),
                            }
                        }
                        Some("tool_use") => {
                            let name = str_of(b, "name").unwrap_or("tool").to_string();
                            let input = b.get("input").cloned().unwrap_or(Value::Null);
                            if let Some(id) = str_of(b, "id") {
                                tools.insert(id.to_string(), t.items.len());
                            }
                            t.items.push(Item::Tool { arg: tool_arg(&name, &input, &cwd), detail: tool_detail(&input, None), name, error: false, ts });
                        }
                        _ => {}
                    }
                }
            }
            "system" => match str_of(&v, "subtype") {
                Some("compact_boundary") => t.items.push(Item::Note { text: "compacted".into(), error: false }),
                Some("api_error") => t.items.push(Item::Note { text: "api error".into(), error: true }),
                _ => {}
            },
            _ => {}
        }
        true
    });
    if t.items.len() > MAX_ITEMS {
        t.items.drain(..t.items.len() - MAX_ITEMS);
        t.head_cut = true;
    }
    t
}

/// One live entry of ~/.claude/sessions/<pid>.json.
#[derive(Clone, Debug, PartialEq)]
pub struct Reg {
    pub pid: i32,
    pub session_id: String,
    pub cwd: String,
    pub status: String,
    pub name: Option<String>,
}

/// The live session registry. Ignores <pid>.<hash>.key files. Callers check that the pid is alive.
pub fn registry(root: &Path) -> Vec<Reg> {
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(root.join("sessions")) else { return out };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let Some(stem) = name.strip_suffix(".json") else { continue };
        let Ok(pid) = stem.parse::<i32>() else { continue };
        let Ok(text) = std::fs::read_to_string(e.path()) else { continue };
        let Ok(v) = serde_json::from_str::<Value>(&text) else { continue };
        out.push(Reg {
            pid: v.get("pid").and_then(|p| p.as_i64()).map(|p| p as i32).unwrap_or(pid),
            session_id: str_of(&v, "sessionId").unwrap_or("").to_string(),
            cwd: str_of(&v, "cwd").unwrap_or("").to_string(),
            status: str_of(&v, "status").unwrap_or("").to_string(),
            name: str_of(&v, "name").map(str::to_string),
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(rel: &str) -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(rel)
    }

    #[test]
    fn enc_rule() {
        assert_eq!(enc("/home/cnr/os"), "-home-cnr-os");
        assert_eq!(enc("C:\\Users\\Cnr\\Desktop\\os"), "C--Users-Cnr-Desktop-os");
        assert_eq!(enc("/x/iroh-hub/.claude/worktrees/x"), "-x-iroh-hub--claude-worktrees-x");
    }

    #[test]
    fn lists_main_transcripts_only() {
        let root = fixture("claude");
        let files = transcripts(&root);
        let names: Vec<String> = files.iter().map(|(p, _, _)| p.file_name().unwrap().to_string_lossy().into_owned()).collect();
        assert!(names.contains(&"11111111-1111-4111-8111-111111111111.jsonl".to_string()));
        assert!(names.contains(&"22222222-2222-4222-8222-222222222222.jsonl".to_string()));
        // 0-byte files and subagent sidechains are not sessions.
        assert!(!names.iter().any(|n| n.starts_with("33333333") || n.starts_with("agent-")));
    }

    #[test]
    fn summary_title_priority_and_counts() {
        let p = fixture("claude/projects/-home-cnr-os/11111111-1111-4111-8111-111111111111.jsonl");
        let s = summarize(&p, 0, jsonl::size(&p)).expect("session");
        assert_eq!(s.id, "11111111-1111-4111-8111-111111111111");
        // The last custom-title wins over the first prompt.
        assert_eq!(s.title, "Fix the boot splash");
        assert_eq!(s.cwd, "/home/cnr/os");
        assert_eq!(s.branch.as_deref(), Some("main"));
        assert_eq!(s.model.as_deref(), Some("claude-opus-5-5"));
        // 2 real prompts (tag-prefixed, meta and tool_result turns do not count) + 2 assistant text replies
        // (one streamed across two records with the same message.id).
        assert_eq!(s.messages, 4);
        assert_eq!(s.created_ms, parse_iso_ms("2026-12-01T09:00:00.000Z").unwrap());
        assert!(!s.approx);
    }

    #[test]
    fn summary_falls_back_to_first_real_prompt() {
        let p = fixture("claude/projects/-home-cnr-os/22222222-2222-4222-8222-222222222222.jsonl");
        let s = summarize(&p, 0, jsonl::size(&p)).expect("session");
        assert_eq!(s.title, "add a dark mode toggle to settings");
        assert_eq!(s.branch, None); // "HEAD" is not a branch
    }

    #[test]
    fn transcript_items() {
        let p = fixture("claude/projects/-home-cnr-os/11111111-1111-4111-8111-111111111111.jsonl");
        let t = transcript(&p);
        assert_eq!(t.model.as_deref(), Some("claude-opus-5-5"));
        let kinds: Vec<&str> = t
            .items
            .iter()
            .map(|i| match i {
                Item::User { .. } => "user",
                Item::Assistant { .. } => "assistant",
                Item::Tool { .. } => "tool",
                Item::Note { .. } => "note",
            })
            .collect();
        assert_eq!(kinds, vec!["user", "assistant", "tool", "tool", "assistant", "note", "user"]);
        match &t.items[1] {
            Item::Assistant { text, .. } => assert!(text.contains("splash") && text.contains("Let me look")),
            _ => unreachable!(),
        }
        match &t.items[2] {
            Item::Tool { name, arg, detail, error, .. } => {
                assert_eq!(name, "Bash");
                assert_eq!(arg, "cargo build");
                assert!(detail.contains("→ Finished"));
                assert!(!error);
            }
            _ => unreachable!(),
        }
        match &t.items[3] {
            Item::Tool { name, arg, error, .. } => {
                assert_eq!(name, "Edit");
                assert_eq!(arg, "src/main.rs");
                assert!(error);
            }
            _ => unreachable!(),
        }
        match &t.items[5] {
            Item::Note { text, .. } => assert_eq!(text, "/model"),
            _ => unreachable!(),
        }
    }

    #[test]
    fn registry_entries() {
        let regs = registry(&fixture("claude"));
        assert_eq!(regs.len(), 1);
        assert_eq!(regs[0].pid, 4242);
        assert_eq!(regs[0].status, "busy");
        assert_eq!(regs[0].session_id, "11111111-1111-4111-8111-111111111111");
    }
}
