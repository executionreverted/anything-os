//! OpenAI Codex CLI sessions: ~/.codex/sessions/YYYY/MM/DD/rollout-<time>-<uuid>.jsonl ($CODEX_HOME overrides).
//! Current rollouts wrap every line as {timestamp, type, payload} (session_meta, response_item, turn_context,
//! event_msg, compacted); older ones put the items directly on the line. Both are accepted. Read-only.
use crate::jsonl::{self, Opts};
use crate::model::*;
use crate::usage::{self, Cost, Days, Tokens};
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

const FULL_LIMIT: u64 = 16 * 1024 * 1024;
const HEAD: u64 = 256 * 1024;
const TAIL: u64 = 1024 * 1024;
const READER_TAIL: u64 = 8 * 1024 * 1024;
const MAX_ITEMS: usize = 600;

pub fn root() -> PathBuf {
    std::env::var_os("CODEX_HOME").filter(|v| !v.is_empty()).map(PathBuf::from).unwrap_or_else(|| home().join(".codex"))
}

/// rollout-*.jsonl under sessions/ (date folders), with modification time and size.
pub fn transcripts(root: &Path) -> Vec<(PathBuf, i64, u64)> {
    let mut out = Vec::new();
    walk(&root.join("sessions"), 0, &mut out);
    out
}

fn walk(dir: &Path, depth: usize, out: &mut Vec<(PathBuf, i64, u64)>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let Ok(ft) = e.file_type() else { continue };
        let path = e.path();
        if ft.is_dir() && depth < 4 {
            walk(&path, depth + 1, out);
        } else if ft.is_file() && path.extension().and_then(|x| x.to_str()) == Some("jsonl") {
            if let Ok(m) = e.metadata() {
                if m.len() > 0 {
                    out.push((path, mtime_ms(&m), m.len()));
                }
            }
        }
    }
}

fn str_of<'a>(v: &'a Value, k: &str) -> Option<&'a str> {
    v.get(k).and_then(|x| x.as_str()).filter(|s| !s.is_empty())
}

/// (kind, payload, timestamp) for both the wrapped and the legacy line shapes.
fn normalize(v: &Value) -> Option<(&str, &Value, Option<i64>)> {
    let ts = str_of(v, "timestamp").and_then(parse_iso_ms);
    match (str_of(v, "type"), v.get("payload")) {
        (Some(kind), Some(p)) => Some((kind, p, ts)),
        (Some("message" | "function_call" | "function_call_output" | "custom_tool_call" | "custom_tool_call_output" | "local_shell_call" | "reasoning"), None) => {
            Some(("response_item", v, ts))
        }
        (None, None) if v.get("id").is_some() && v.get("record_type").is_none() => Some(("session_meta", v, ts)),
        _ => None,
    }
}

fn message_text(p: &Value) -> String {
    p.get("content")
        .and_then(|c| c.as_array())
        .map(|a| a.iter().filter_map(|b| str_of(b, "text")).collect::<Vec<_>>().join("\n"))
        .unwrap_or_default()
}

#[derive(Clone, Default)]
struct Acc {
    id: Option<String>,
    cwd: Option<String>,
    branch: Option<String>,
    model: Option<String>,
    first_prompt: Option<String>,
    first_ts: Option<i64>,
    last_ts: Option<i64>,
    count: usize,
    /// Tokens per day, from the growth of total_token_usage between token_count events.
    days: Days,
    total: Tokens,
    /// The newest rate_limits seen: (event time, the object).
    limits: Option<(i64, Value)>,
    tool: Option<String>,
}

impl Acc {
    fn feed(&mut self, v: &Value) {
        let Some((kind, p, ts)) = normalize(v) else { return };
        if let Some(ts) = ts {
            self.first_ts = Some(self.first_ts.map_or(ts, |f| f.min(ts)));
            self.last_ts = Some(self.last_ts.map_or(ts, |l| l.max(ts)));
        }
        match kind {
            "event_msg" if str_of(p, "type") == Some("token_count") => {
                let at = ts.unwrap_or(0);
                if let Some(total) = p.get("info").and_then(usage::codex_total) {
                    let mut delta = total;
                    if total.total() >= self.total.total() {
                        delta.sub(&self.total);
                    }
                    if at > 0 && delta.total() > 0 {
                        usage::add_day(&mut self.days, at, &Cost { tokens: delta, usd: 0.0 });
                    }
                    self.total = total;
                }
                if let Some(rl) = p.get("rate_limits").filter(|r| r.is_object()) {
                    if self.limits.as_ref().map_or(true, |(t, _)| at >= *t) {
                        self.limits = Some((at, rl.clone()));
                    }
                }
            }
            "response_item" if matches!(str_of(p, "type"), Some("function_call" | "custom_tool_call" | "local_shell_call")) => {
                self.tool = Some(call_parts(p).0);
            }
            "response_item" if matches!(str_of(p, "type"), Some("function_call_output" | "custom_tool_call_output")) => self.tool = None,
            "session_meta" => {
                self.id = self.id.take().or(str_of(p, "id").map(str::to_string));
                self.cwd = self.cwd.take().or(str_of(p, "cwd").map(str::to_string));
                if let Some(b) = p.get("git").and_then(|g| str_of(g, "branch")) {
                    self.branch = Some(b.to_string());
                }
                if let Some(ts) = str_of(p, "timestamp").and_then(parse_iso_ms) {
                    self.first_ts = Some(self.first_ts.map_or(ts, |f| f.min(ts)));
                }
            }
            "turn_context" => {
                if self.cwd.is_none() {
                    self.cwd = str_of(p, "cwd").map(str::to_string);
                }
                if let Some(m) = str_of(p, "model") {
                    self.model = Some(m.to_string());
                }
            }
            "response_item" if str_of(p, "type") == Some("message") => {
                let text = message_text(p);
                match str_of(p, "role") {
                    Some("user") if !is_injected(&text) && !text.trim().is_empty() => {
                        self.count += 1;
                        if self.first_prompt.is_none() {
                            self.first_prompt = Some(prompt_title(os_ui::turns::typed(&text)));
                        }
                    }
                    Some("assistant") if !text.trim().is_empty() => {
                        self.count += 1;
                        self.tool = None;
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }

    fn session(&self, path: &Path, mtime: i64, approx: bool) -> Option<Session> {
        if self.count == 0 && self.first_prompt.is_none() {
            return None;
        }
        Some(Session {
            harness: Harness::Codex,
            id: self.id.clone().or_else(|| id_from_name(path))?,
            title: self.first_prompt.clone().unwrap_or_default(),
            cwd: self.cwd.clone().unwrap_or_default(),
            branch: self.branch.clone(),
            model: self.model.clone(),
            messages: self.count,
            approx,
            created_ms: self.first_ts.unwrap_or(mtime),
            updated_ms: self.last_ts.unwrap_or(mtime),
            source: path.to_path_buf(),
        })
    }
}

/// Codex session id from a rollout file name (the trailing UUID). Never panics on non-ASCII names.
fn id_from_name(path: &Path) -> Option<String> {
    let stem = path.file_stem()?.to_string_lossy().into_owned();
    let tail = stem.get(stem.len().checked_sub(36)?..)?;
    is_uuid(tail).then(|| tail.to_string())
}

/// Incremental summary state of one rollout (see claude::Summ).
#[derive(Clone, Default)]
pub struct Summ {
    acc: Acc,
    offset: u64,
    approx: bool,
}

impl Summ {
    pub fn days(&self) -> &Days {
        &self.acc.days
    }

    /// The newest rate_limits of this rollout: (event time, object).
    pub fn limits(&self) -> Option<&(i64, Value)> {
        self.acc.limits.as_ref()
    }

    pub fn tool(&self) -> Option<&str> {
        self.acc.tool.as_deref()
    }
}

const INC: Opts = Opts { max_line: jsonl::MAX_LINE, skip_first: false, unterminated: false };

pub fn summarize_inc(prev: Option<Summ>, path: &Path, mtime: i64, size: u64) -> (Option<Summ>, Option<Session>) {
    let mut st = prev.filter(|p| size >= p.offset).unwrap_or_default();
    if st.offset == 0 && size > FULL_LIMIT {
        let Ok(_) = jsonl::scan(path, 0, HEAD, INC, |v| {
            st.acc.feed(&v);
            true
        }, |_| {}) else {
            return (None, None);
        };
        let Ok(pass) = jsonl::scan(path, size - TAIL, size, Opts { skip_first: true, ..INC }, |v| {
            st.acc.feed(&v);
            true
        }, |_| {}) else {
            return (None, None);
        };
        st.acc.count = ((st.acc.count as f64) * (size as f64) / ((HEAD + TAIL) as f64)).round() as usize;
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

#[allow(dead_code)]
pub fn summarize(path: &Path, mtime: i64, size: u64) -> Option<Session> {
    summarize_inc(None, path, mtime, size).1
}

/// Tool name and parsed input of a call item.
fn call_parts(p: &Value) -> (String, Value) {
    let ty = str_of(p, "type").unwrap_or("");
    match ty {
        "local_shell_call" => ("shell".into(), p.get("action").cloned().unwrap_or(Value::Null)),
        "custom_tool_call" => (str_of(p, "name").unwrap_or("tool").to_string(), p.get("input").cloned().unwrap_or(Value::Null)),
        _ => {
            let name = str_of(p, "name").unwrap_or("tool").to_string();
            let args = p.get("arguments");
            let input = match args {
                Some(Value::String(s)) => serde_json::from_str(s).unwrap_or_else(|_| Value::String(s.clone())),
                Some(v) => v.clone(),
                None => Value::Null,
            };
            (name, input)
        }
    }
}

/// apply_patch input -> the touched file names.
fn patch_files(input: &Value) -> Option<String> {
    let text = input.as_str().or_else(|| input.get("input").and_then(|i| i.as_str()))?;
    let files: Vec<&str> = text
        .lines()
        .filter_map(|l| l.strip_prefix("*** Update File: ").or_else(|| l.strip_prefix("*** Add File: ")).or_else(|| l.strip_prefix("*** Delete File: ")))
        .collect();
    (!files.is_empty()).then(|| files.join(", "))
}

/// Output text and error flag of a *_output item (the output may be a JSON string {output, metadata{exit_code}}).
fn output_parts(p: &Value) -> (String, bool) {
    let raw = p.get("output").map(|o| match o {
        Value::String(s) => s.clone(),
        Value::Object(_) => o.get("content").map(json_text).unwrap_or_else(|| o.to_string()),
        other => json_text(other),
    });
    let raw = raw.unwrap_or_default();
    if let Ok(v) = serde_json::from_str::<Value>(&raw) {
        if let Some(out) = v.get("output").and_then(|o| o.as_str()) {
            let code = v.get("metadata").and_then(|m| m.get("exit_code")).and_then(|c| c.as_i64()).unwrap_or(0);
            return (out.to_string(), code != 0);
        }
    }
    let err = p.get("output").and_then(|o| o.get("success")).and_then(|s| s.as_bool()) == Some(false);
    (raw, err)
}

pub fn transcript(path: &Path) -> Transcript {
    let size = jsonl::size(path);
    let start = size.saturating_sub(READER_TAIL);
    let mut t = Transcript { head_cut: start > 0, ..Default::default() };
    let mut cwd = String::new();
    let mut calls: HashMap<String, usize> = HashMap::new();
    let mut big = 0usize;
    let opts = Opts { max_line: jsonl::READER_MAX_LINE, skip_first: start > 0, unterminated: true };
    let _ = jsonl::scan(path, start, size, opts, |v| {
        let Some((kind, p, ts)) = normalize(&v) else { return true };
        match kind {
            "session_meta" | "turn_context" => {
                if let Some(c) = str_of(p, "cwd") {
                    cwd = c.to_string();
                }
                if let Some(m) = str_of(p, "model") {
                    t.model = Some(m.to_string());
                }
            }
            "compacted" => t.items.push(Item::note("compacted", "", "", false, ts)),
            "response_item" => match str_of(p, "type").unwrap_or("") {
                "message" => {
                    let text = message_text(p);
                    if text.trim().is_empty() || is_injected(&text) {
                        return true;
                    }
                    match str_of(p, "role") {
                        Some("user") => match os_injection(&text) {
                            Some((key, body)) => t.items.push(Item::note(key, "", &clip(body, 3000, 60), false, ts)),
                            None => t.items.push(Item::User { text: clip(os_ui::turns::typed(&text).trim(), 6000, 200), ts }),
                        },
                        Some("assistant") => t.items.push(Item::Assistant { text: clip(text.trim(), 6000, 200), ts }),
                        _ => {}
                    }
                }
                "function_call" | "custom_tool_call" | "local_shell_call" => {
                    let (name, input) = call_parts(p);
                    let arg = if name == "apply_patch" { patch_files(&input).unwrap_or_default() } else { tool_arg(&name, &input, &cwd) };
                    let id = str_of(p, "call_id")
                        .or_else(|| str_of(p, "id"))
                        .map(str::to_string)
                        .unwrap_or_else(|| stable_id(&[&name, &ts.unwrap_or(0).to_string(), &t.items.len().to_string()]));
                    calls.insert(id.clone(), t.items.len());
                    t.items.push(Item::Tool { id, name, arg: one_line(&arg, 90), detail: tool_detail(&input, None), error: false, ts });
                }
                "function_call_output" | "custom_tool_call_output" => {
                    let (out, err) = output_parts(p);
                    if let Some(&ix) = str_of(p, "call_id").and_then(|id| calls.get(id)) {
                        if let Some(Item::Tool { detail, error, .. }) = t.items.get_mut(ix) {
                            if !out.trim().is_empty() {
                                detail.push_str(&format!("\n→ {}", clip(out.trim(), 1500, 24)));
                            }
                            *error |= err;
                        }
                    }
                }
                _ => {}
            },
            "event_msg" => match str_of(p, "type") {
                Some("error" | "stream_error") => {
                    let msg = str_of(p, "message").unwrap_or("");
                    let key = match error_key(msg) {
                        "error" => "api_error",
                        k => k,
                    };
                    t.items.push(Item::note(key, "", &error_line(msg), key != "aborted", ts));
                }
                Some("turn_aborted") => t.items.push(Item::note("aborted", "", str_of(p, "reason").unwrap_or(""), false, ts)),
                _ => {}
            },
            _ => {}
        }
        true
    }, |_| big += 1);
    if big > 0 {
        t.items.push(Item::note("skipped", &big.to_string(), "", false, None));
    }
    if t.items.len() > MAX_ITEMS {
        t.items.drain(..t.items.len() - MAX_ITEMS);
        t.head_cut = true;
    }
    t
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(rel: &str) -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(rel)
    }

    const ROLLOUT: &str = "codex/sessions/2026/12/01/rollout-2026-12-01T10-00-00-0199a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a5b.jsonl";

    #[test]
    fn finds_rollouts() {
        let files = transcripts(&fixture("codex"));
        assert_eq!(files.len(), 2);
    }

    #[test]
    fn summary() {
        let p = fixture(ROLLOUT);
        let s = summarize(&p, 0, jsonl::size(&p)).expect("session");
        assert_eq!(s.id, "0199a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a5b");
        assert_eq!(s.cwd, "/home/cnr/proj");
        assert_eq!(s.branch.as_deref(), Some("feature/x"));
        assert_eq!(s.model.as_deref(), Some("gpt-5-codex"));
        assert_eq!(s.title, "make the tests pass");
        // 1 user prompt + 2 assistant messages (injected environment/instructions turns do not count).
        assert_eq!(s.messages, 3);
    }

    #[test]
    fn token_counts_and_limits() {
        let d = std::env::temp_dir().join(format!("os-agents-codex-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&d);
        let p = d.join("rollout-2026-12-01T10-00-00-0199a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a5c.jsonl");
        let tc = |ts: &str, input: u64, out: u64, used: f64| {
            serde_json::json!({"timestamp": ts, "type": "event_msg", "payload": {"type": "token_count",
                "info": {"total_token_usage": {"input_tokens": input, "cached_input_tokens": 0, "output_tokens": out, "total_tokens": input + out}},
                "rate_limits": {"primary": {"used_percent": used, "window_minutes": 300, "resets_in_seconds": 60}}}}).to_string()
        };
        let meta = serde_json::json!({"timestamp": "2026-12-01T10:00:00.000Z", "type": "session_meta", "payload": {"id": "0199a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a5c", "cwd": "/p"}}).to_string();
        let user = serde_json::json!({"timestamp": "2026-12-01T10:00:01.000Z", "type": "response_item", "payload": {"type": "message", "role": "user", "content": [{"type": "input_text", "text": "go"}]}}).to_string();
        let rows = [meta, user, tc("2026-12-01T10:00:02.000Z", 100, 10, 5.0), tc("2026-12-01T10:00:03.000Z", 100, 10, 5.0), tc("2026-12-01T10:00:04.000Z", 300, 30, 9.0)];
        std::fs::write(&p, rows.join("
") + "
").unwrap();
        let (st, s) = summarize_inc(None, &p, 0, jsonl::size(&p));
        assert!(s.is_some());
        let st = st.unwrap();
        let total: u64 = st.days().values().map(|c| c.tokens.total()).sum();
        // A repeated total adds nothing.
        assert_eq!(total, 330);
        let (at, rl) = st.limits().unwrap();
        assert_eq!(*at, parse_iso_ms("2026-12-01T10:00:04.000Z").unwrap());
        assert_eq!(rl["primary"]["used_percent"], 9.0);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn legacy_shape() {
        let p = fixture("codex/sessions/2025/06/01/rollout-2025-06-01T08-00-00-5973b6c0-94b8-487b-a530-2aeb6098ae0e.jsonl");
        let s = summarize(&p, 0, jsonl::size(&p)).expect("session");
        assert_eq!(s.id, "5973b6c0-94b8-487b-a530-2aeb6098ae0e");
        assert_eq!(s.title, "explain this repo");
        assert_eq!(s.messages, 2);
    }

    #[test]
    fn id_from_odd_names() {
        // A multi-byte character right where the 36-byte tail would start must not panic.
        let name = format!("rollout-{}{}.jsonl", "ü".repeat(3), "a".repeat(35));
        assert_eq!(id_from_name(Path::new(&name)), None);
        assert_eq!(id_from_name(Path::new("rollout-ü.jsonl")), None);
        assert_eq!(id_from_name(Path::new("x.jsonl")), None);
        assert_eq!(id_from_name(Path::new("rollout-2026-01-01T00-00-00-0199a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a5b.jsonl")).as_deref(), Some("0199a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a5b"));
        assert_eq!(id_from_name(Path::new("rollout-------------------------------------.jsonl")), None);
    }

    #[test]
    fn transcript_items() {
        let t = transcript(&fixture(ROLLOUT));
        assert_eq!(t.model.as_deref(), Some("gpt-5-codex"));
        let tools: Vec<(String, String, bool, String)> = t
            .items
            .iter()
            .filter_map(|i| match i {
                Item::Tool { name, arg, error, id, .. } => Some((name.clone(), arg.clone(), *error, id.clone())),
                _ => None,
            })
            .collect();
        assert_eq!(
            tools,
            vec![("shell".into(), "cargo test".into(), true, "call_1".into()), ("apply_patch".into(), "src/lib.rs".into(), false, "call_2".into())]
        );
        assert!(matches!(&t.items[0], Item::User { text, .. } if text == "make the tests pass"));
        assert!(matches!(t.items.last(), Some(Item::Assistant { text, .. }) if text.contains("pass now")));
        assert!(t.items.iter().any(|i| matches!(i, Item::Note { key, .. } if key == "compacted")));
    }
}
