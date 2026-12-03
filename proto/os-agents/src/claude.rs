//! Claude Code sessions: ~/.claude/projects/<ENC(cwd)>/<sessionId>.jsonl (append-only JSONL), plus the
//! live registry ~/.claude/sessions/<pid>.json. Read-only; never touches .credentials.json or ide/*.lock.
use crate::jsonl::{self, Opts};
use crate::model::*;
use crate::usage::{self, Cost, Days};
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Files up to this size are read completely; bigger ones are sampled (head + tail) on the first pass.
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

#[derive(Clone, Default)]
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
    /// Tokens per day; streamed records of one message repeat its usage, so the newest one replaces the last.
    days: Days,
    last_usage: Option<(Option<String>, i64, Cost)>,
    /// The tool the agent called last and has no result for yet.
    tool: Option<String>,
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

/// "[Request interrupted by user]" / "... for tool use]": the user pressed Esc.
fn is_interrupt(text: &str) -> bool {
    text.trim_start().starts_with("[Request interrupted by user")
}

impl Acc {
    fn count_usage(&mut self, v: &Value) {
        let Some(ts) = str_of(v, "timestamp").and_then(parse_iso_ms) else { return };
        let Some((id, cost)) = usage::claude_record(v) else { return };
        if let Some((last_id, day_ms, last)) = self.last_usage.take() {
            if id.is_some() && last_id == id {
                if let Some(d) = self.days.get_mut(&local(day_ms).5) {
                    d.tokens.sub(&last.tokens);
                    d.usd -= last.usd;
                }
            }
        }
        usage::add_day(&mut self.days, ts, &cost);
        self.last_usage = Some((id, ts, cost));
    }

    fn feed(&mut self, v: &Value) {
        let ty = str_of(v, "type").unwrap_or("");
        if ty == "assistant" {
            self.count_usage(v);
        }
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
                let blocks = v.get("message").and_then(|m| m.get("content")).and_then(|c| c.as_array());
                if ty == "user" && blocks.map_or(false, |a| a.iter().any(|b| str_of(b, "type") == Some("tool_result"))) {
                    self.tool = None;
                }
                if ty == "assistant" {
                    if let Some(name) = blocks.and_then(|a| a.iter().rev().find(|b| str_of(b, "type") == Some("tool_use"))).and_then(|b| str_of(b, "name")) {
                        self.tool = Some(name.to_string());
                    } else if blocks.map_or(false, |a| a.iter().any(|b| str_of(b, "type") == Some("text"))) {
                        self.tool = None;
                    }
                }
                if ty == "user" && !meta && v.get("isCompactSummary").and_then(|b| b.as_bool()) != Some(true) {
                    if let Some(text) = user_text(v) {
                        if !is_injected(&text) && !is_interrupt(&text) && os_injection(&text).is_none() && !text.trim().is_empty() {
                            self.prompts += 1;
                            if self.first_prompt.is_none() {
                                self.first_prompt = Some(prompt_title(os_ui::turns::typed(&text)));
                            }
                        }
                    }
                }
                // API error replies are notes, not answers.
                if ty == "assistant" && v.get("isApiErrorMessage").and_then(|b| b.as_bool()) != Some(true) {
                    let msg = v.get("message");
                    if let Some(m) = msg.and_then(|m| str_of(m, "model")).filter(|m| !m.starts_with('<')) {
                        self.model = Some(m.to_string());
                    }
                    let has_text = msg
                        .and_then(|m| m.get("content"))
                        .and_then(|c| c.as_array())
                        .map_or(false, |a| a.iter().any(|b| str_of(b, "type") == Some("text")));
                    let id = msg.and_then(|m| str_of(m, "id")).map(str::to_string);
                    if has_text && (id.is_none() || id != self.last_reply_id) {
                        self.replies += 1;
                        self.last_reply_id = id;
                    }
                }
            }
            _ => {}
        }
    }

    fn session(&self, path: &Path, mtime: i64, approx: bool) -> Option<Session> {
        if self.prompts + self.replies == 0 && self.first_prompt.is_none() {
            return None;
        }
        let id = path.file_stem()?.to_string_lossy().into_owned();
        let sidecar = path.with_extension("").join("custom-title.json");
        let sidecar_title = std::fs::read_to_string(sidecar)
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
            .and_then(|v| str_of(&v, "customTitle").map(str::to_string));
        let title = self
            .custom_title
            .clone()
            .or(sidecar_title)
            .or(self.agent_name.clone())
            .or(self.first_prompt.clone())
            .or(self.last_prompt.as_deref().map(prompt_title))
            .unwrap_or_default();
        Some(Session {
            harness: Harness::Claude,
            id,
            title: one_line(&title, 140),
            cwd: self.relocated.clone().or(self.cwd.clone()).unwrap_or_default(),
            branch: self.branch.clone().filter(|b| b != "HEAD"),
            model: self.model.clone(),
            messages: self.prompts + self.replies,
            approx,
            created_ms: self.first_ts.unwrap_or(mtime),
            updated_ms: self.last_ts.unwrap_or(mtime),
            source: path.to_path_buf(),
        })
    }
}

/// Incremental summary state of one transcript: the accumulator and where the next pass resumes.
/// JSONL is append-only, so a growing live session costs only its new bytes per poll.
#[derive(Clone, Default)]
pub struct Summ {
    acc: Acc,
    offset: u64,
    approx: bool,
}

impl Summ {
    /// Tokens per day of this transcript (a sampled huge file counts its head and tail only).
    pub fn days(&self) -> &Days {
        &self.acc.days
    }

    /// The tool call still waiting for its result.
    pub fn tool(&self) -> Option<&str> {
        self.acc.tool.as_deref()
    }
}

const INC: Opts = Opts { max_line: jsonl::MAX_LINE, skip_first: false, unterminated: false };

/// Summary row for one transcript, continuing from `prev` when the file only grew.
pub fn summarize_inc(prev: Option<Summ>, path: &Path, mtime: i64, size: u64) -> (Option<Summ>, Option<Session>) {
    let mut st = prev.filter(|p| size >= p.offset).unwrap_or_default();
    if st.offset == 0 && size > FULL_LIMIT {
        // Head for cwd / first prompt; tail for the latest title, model and time. Count is extrapolated.
        let Ok(_) = jsonl::scan(path, 0, HEAD, INC, |v| {
            st.acc.feed(&v);
            true
        }, |_| {}) else {
            return (None, None);
        };
        let head_count = st.acc.prompts + st.acc.replies;
        st.acc.prompts = 0;
        st.acc.replies = 0;
        st.acc.last_reply_id = None;
        let Ok(pass) = jsonl::scan(path, size - TAIL, size, Opts { skip_first: true, ..INC }, |v| {
            st.acc.feed(&v);
            true
        }, |_| {}) else {
            return (None, None);
        };
        let sampled = head_count + st.acc.prompts + st.acc.replies;
        st.acc.prompts = ((sampled as f64) * (size as f64) / ((HEAD + TAIL) as f64)).round() as usize;
        st.acc.replies = 0;
        st.approx = true;
        st.offset = pass.end.max(size - TAIL);
    } else {
        let Ok(pass) = jsonl::scan(path, st.offset, size, INC, |v| {
            st.acc.feed(&v);
            true
        }, |_| {}) else {
            return (None, None);
        };
        st.offset = pass.end;
    }
    // A complete last record without '\n' counts now but is re-read next pass (it may still grow).
    let mut view = st.acc.clone();
    if st.offset < size {
        let _ = jsonl::scan(path, st.offset, size, Opts { unterminated: true, ..INC }, |v| {
            view.feed(&v);
            true
        }, |_| {});
    }
    let s = view.session(path, mtime, st.approx);
    (Some(st), s)
}

/// One-shot summary (tests and callers without a cache).
#[allow(dead_code)]
pub fn summarize(path: &Path, mtime: i64, size: u64) -> Option<Session> {
    summarize_inc(None, path, mtime, size).1
}

/// Text of an error field: a string, {message}, or {error: {message}}.
fn error_text(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.clone(),
        Some(o @ Value::Object(_)) => o
            .get("message")
            .and_then(|m| m.as_str())
            .or_else(|| o.get("error").and_then(|e| e.get("message")).and_then(|m| m.as_str()))
            .unwrap_or("")
            .to_string(),
        _ => String::new(),
    }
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
    let mut big = Vec::new();
    let opts = Opts { max_line: jsonl::READER_MAX_LINE, skip_first: start > 0, unterminated: true };
    let _ = jsonl::scan(path, start, size, opts, |v| {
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
                    t.items.push(Item::note("compacted", "", "", false, ts));
                    return true;
                }
                let Some(content) = v.get("message").and_then(|m| m.get("content")) else { return true };
                let push_text = |items: &mut Vec<Item>, text: &str| {
                    if let Some(cmd) = slash_command(text) {
                        items.push(Item::note("command", &cmd, "", false, ts));
                    } else if let Some(cmd) = tag_body(text, "bash-input").filter(|_| wrapper_tag(text) == Some("bash-input")) {
                        // A '!' shell command typed in Claude: a note, with its output attached below.
                        items.push(Item::note("shell_input", &one_line(cmd, 80), "", false, ts));
                    } else if matches!(wrapper_tag(text), Some("bash-stdout" | "bash-stderr")) {
                        let out = [tag_body(text, "bash-stdout"), tag_body(text, "bash-stderr")]
                            .into_iter()
                            .flatten()
                            .filter(|s| !s.trim().is_empty())
                            .collect::<Vec<_>>()
                            .join("\n");
                        if let Some(Item::Note { key, detail, .. }) = items.last_mut() {
                            if key == "shell_input" && detail.is_empty() {
                                *detail = clip(out.trim(), 1500, 24);
                            }
                        }
                    } else if is_interrupt(text) {
                        items.push(Item::note("aborted", "", "", false, ts));
                    } else if let Some((key, body)) = os_injection(text) {
                        items.push(Item::note(key, "", &clip(body, 3000, 60), false, ts));
                    } else if !is_injected(text) && !text.trim().is_empty() {
                        items.push(Item::User { text: clip(os_ui::turns::typed(text).trim(), 6000, 200), ts });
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
                    let text = msg.get("content").map(json_text).unwrap_or_default();
                    let key = str_of(&v, "error").map(error_key).filter(|k| *k != "error").unwrap_or_else(|| error_key(&text));
                    let key = if key == "error" { "api_error" } else { key };
                    t.items.push(Item::note(key, "", &error_line(&text), key != "aborted", ts));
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
                            let id = str_of(b, "id").map(str::to_string).unwrap_or_else(|| stable_id(&[&name, &ts.unwrap_or(0).to_string(), &t.items.len().to_string()]));
                            tools.insert(id.clone(), t.items.len());
                            t.items.push(Item::Tool { id, arg: tool_arg(&name, &input, &cwd), detail: tool_detail(&input, None), name, error: false, ts });
                        }
                        _ => {}
                    }
                }
            }
            "system" => match str_of(&v, "subtype") {
                Some("compact_boundary") => t.items.push(Item::note("compacted", "", "", false, ts)),
                Some("api_error") => {
                    let msg = error_line(&error_text(v.get("error")).to_string());
                    let key = match error_key(&msg) {
                        "error" => "api_error",
                        k => k,
                    };
                    t.items.push(Item::note(key, "", &msg, key != "aborted", ts));
                }
                _ => {}
            },
            _ => {}
        }
        true
    }, |at| big.push(at));
    if !big.is_empty() {
        t.items.push(Item::note("skipped", &big.len().to_string(), "", false, None));
    }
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
    /// When the registering process started (startedAt / procStart, Unix ms), if recorded.
    pub started_ms: Option<i64>,
    /// Modification time of the registry file (Unix ms).
    pub mtime_ms: i64,
}

impl Reg {
    /// Whether this entry was written by the process with this start time, not by an earlier process
    /// whose pid was reused after a crash left the file behind.
    pub fn belongs_to(&self, proc_start_ms: i64) -> bool {
        match self.started_ms {
            Some(s) => (s - proc_start_ms).abs() < 15_000,
            None => self.mtime_ms + 2_000 >= proc_start_ms,
        }
    }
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
        let started = ["startedAt", "procStart", "startTime"].iter().find_map(|k| match v.get(*k) {
            Some(Value::Number(n)) => n.as_i64(),
            Some(Value::String(s)) => parse_iso_ms(s).or_else(|| s.parse().ok()),
            _ => None,
        });
        out.push(Reg {
            pid: v.get("pid").and_then(|p| p.as_i64()).map(|p| p as i32).unwrap_or(pid),
            session_id: str_of(&v, "sessionId").unwrap_or("").to_string(),
            cwd: str_of(&v, "cwd").unwrap_or("").to_string(),
            status: str_of(&v, "status").unwrap_or("").to_string(),
            name: str_of(&v, "name").map(str::to_string),
            started_ms: started.filter(|s| *s > 1_000_000_000_000),
            mtime_ms: e.metadata().map(|m| mtime_ms(&m)).unwrap_or(0),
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

    fn tmpdir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("os-agents-claude-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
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

    fn line(ty: &str, n: usize, text: &str) -> String {
        let ts = format!("2026-12-01T10:{:02}:{:02}.000Z", (n / 60) % 60, n % 60);
        match ty {
            "user" => serde_json::json!({"type":"user","cwd":"/p","timestamp":ts,"message":{"role":"user","content":text}}).to_string(),
            _ => serde_json::json!({"type":"assistant","cwd":"/p","timestamp":ts,"message":{"id":format!("m{n}"),"model":"m","content":[{"type":"text","text":text}]}}).to_string(),
        }
    }

    #[test]
    fn incremental_equals_full_parse() {
        let d = tmpdir("inc");
        let p = d.join("44444444-4444-4444-8444-444444444444.jsonl");
        let mut body = String::new();
        for n in 0..10 {
            body.push_str(&line(if n % 2 == 0 { "user" } else { "assistant" }, n, &format!("turn {n}")));
            body.push('\n');
        }
        std::fs::write(&p, &body).unwrap();
        let (st, s1) = summarize_inc(None, &p, 0, jsonl::size(&p));
        assert_eq!(s1.unwrap().messages, 10);
        // Append 4 more records plus a half-written line.
        let mut more = String::new();
        for n in 10..14 {
            more.push_str(&line(if n % 2 == 0 { "user" } else { "assistant" }, n, "more"));
            more.push('\n');
        }
        more.push_str("{\"type\":\"user\",\"mess");
        std::fs::write(&p, format!("{body}{more}")).unwrap();
        let (st2, s2) = summarize_inc(st, &p, 0, jsonl::size(&p));
        let full = summarize(&p, 0, jsonl::size(&p)).unwrap();
        let s2 = s2.unwrap();
        assert_eq!(s2.messages, 14);
        assert_eq!(s2, full);
        // The resume point sits before the partial line.
        assert_eq!(st2.unwrap().offset as usize, body.len() + more.rfind('\n').unwrap() + 1);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn huge_file_is_sampled() {
        let d = tmpdir("huge");
        let p = d.join("55555555-5555-4555-8555-555555555555.jsonl");
        let pad = "y".repeat(4000);
        let mut body = String::with_capacity(18 * 1024 * 1024);
        let mut n = 0;
        while body.len() < 17 * 1024 * 1024 {
            body.push_str(&line(if n % 2 == 0 { "user" } else { "assistant" }, n, &format!("turn {n} {pad}")));
            body.push('\n');
            n += 1;
        }
        std::fs::write(&p, &body).unwrap();
        let s = summarize(&p, 0, jsonl::size(&p)).unwrap();
        assert!(s.approx);
        // The estimate is within 25% of the truth.
        let err = (s.messages as f64 - n as f64).abs() / n as f64;
        assert!(err < 0.25, "estimated {} for {n}", s.messages);
        assert_eq!(s.title, prompt_title(&format!("turn 0 {pad}")));
        let _ = std::fs::remove_dir_all(&d);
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
            Item::Tool { name, arg, detail, error, id, .. } => {
                assert_eq!(name, "Bash");
                assert_eq!(arg, "cargo build");
                assert!(detail.contains("→ Finished"));
                assert!(!error);
                assert!(!id.is_empty());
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
            Item::Note { key, arg, .. } => assert_eq!((key.as_str(), arg.as_str()), ("command", "/model")),
            _ => unreachable!(),
        }
    }

    #[test]
    fn transcript_notes_and_markup_prompts() {
        let d = tmpdir("notes");
        let p = d.join("66666666-6666-4666-8666-666666666666.jsonl");
        let rows = [
            line("user", 0, "<div> why is this misaligned"),
            line("user", 1, "<bash-input>ls -la</bash-input>"),
            line("user", 2, "<bash-stdout>total 0</bash-stdout><bash-stderr></bash-stderr>"),
            line("user", 3, "[Request interrupted by user]"),
            serde_json::json!({"type":"assistant","isApiErrorMessage":true,"error":"rate_limit","timestamp":"2026-12-01T10:00:09.000Z","message":{"content":[{"type":"text","text":"API Error: 429 too many\nmore"}]}}).to_string(),
        ];
        std::fs::write(&p, rows.join("\n") + "\n").unwrap();
        let t = transcript(&p);
        assert!(matches!(&t.items[0], Item::User { text, .. } if text.starts_with("<div>")));
        assert!(matches!(&t.items[1], Item::Note { key, arg, detail, .. } if key == "shell_input" && arg == "ls -la" && detail == "total 0"));
        assert!(matches!(&t.items[2], Item::Note { key, error: false, .. } if key == "aborted"));
        assert!(matches!(&t.items[3], Item::Note { key, detail, error: true, .. } if key == "rate_limit" && detail == "API Error: 429 too many"));
        let s = summarize(&p, 0, jsonl::size(&p)).unwrap();
        assert_eq!(s.title, "<div> why is this misaligned");
        assert_eq!(s.messages, 1);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn usage_per_day_counts_each_message_once() {
        let d = tmpdir("usage");
        let p = d.join("77777777-7777-4777-8777-777777777777.jsonl");
        let rec = |id: &str, out: u64, tool: bool| {
            let block = if tool { serde_json::json!({"type":"tool_use","id":"t1","name":"Bash","input":{}}) } else { serde_json::json!({"type":"text","text":"hi"}) };
            serde_json::json!({"type":"assistant","cwd":"/p","timestamp":"2026-12-01T10:00:00.000Z","message":{"id":id,"model":"m","content":[block],"usage":{"input_tokens":10,"output_tokens":out,"cache_read_input_tokens":100,"cache_creation_input_tokens":5}}}).to_string()
        };
        let user = serde_json::json!({"type":"user","cwd":"/p","timestamp":"2026-12-01T10:00:00.000Z","message":{"role":"user","content":"go"}}).to_string();
        let rows = [user, rec("m1", 3, false), rec("m1", 7, true), rec("m2", 1, true)];
        std::fs::write(&p, rows.join("
") + "
").unwrap();
        let (st, _) = summarize_inc(None, &p, 0, jsonl::size(&p));
        let st = st.unwrap();
        let day = local(parse_iso_ms("2026-12-01T10:00:00.000Z").unwrap()).5;
        let c = st.days()[&day];
        // m1 counted once (its newest record), plus m2.
        assert_eq!(c.tokens.output, 8);
        assert_eq!(c.tokens.input, 20);
        assert_eq!(c.tokens.cache_read, 200);
        assert_eq!(st.tool(), Some("Bash"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn registry_entries() {
        let regs = registry(&fixture("claude"));
        assert_eq!(regs.len(), 1);
        assert_eq!(regs[0].pid, 4242);
        assert_eq!(regs[0].status, "busy");
        assert_eq!(regs[0].session_id, "11111111-1111-4111-8111-111111111111");
        let r = Reg { started_ms: Some(1_000_000_000_000_0), ..regs[0].clone() };
        assert!(r.belongs_to(1_000_000_000_000_0 + 3_000));
        assert!(!r.belongs_to(1_000_000_000_000_0 + 3_600_000));
    }
}
