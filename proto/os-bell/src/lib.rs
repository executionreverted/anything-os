//! The Doorbell (docs F3): every coding agent on the machine says "done" or "blocked", whichever
//! harness runs it, and the shell files a Queue ticket for it (NEEDS for blocked, DONE for done).
//!
//! The bus is one unix socket owned by the shell, `$XDG_RUNTIME_DIR/os-bell.sock` (0600, same uid
//! only). A sender writes one JSON line of at most `MAX_LINE` bytes and hangs up:
//!
//! `{"v":1,"harness":"claude","state":"done","title":"","detail":"…","cwd":"/home/u/os","session":"…","pids":[812,790],"elapsed":null,"via":"hook"}`
//!
//! Senders:
//! - the `os-bell` CLI, which harness hooks call (Claude Code managed hooks, Codex `notify`, the
//!   OpenCode plugin); it reads the hook's JSON from stdin or from its last argument;
//! - os-term, from OSC 9 / OSC 777 notify sequences and a "waiting after an output burst" heuristic
//!   for a known harness in the foreground (`Scan`, `harness_of`, `prompt_like`).
//!
//! Everything in an event is untrusted text: lengths are capped, control characters dropped, and the
//! shell shows it as data only. `Gate` keeps the noise down: repeated "blocked" coalesce, a short turn
//! the user watched finish does not ring, and the terminal fallback stays quiet where hooks report.
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::time::{Duration, Instant};

pub const MAX_LINE: usize = 4096;
pub const TITLE_MAX: usize = 120;
pub const DETAIL_MAX: usize = 280;
pub const PATH_MAX: usize = 512;
pub const SESSION_MAX: usize = 128;
pub const PIDS_MAX: usize = 16;
pub const HARNESS_MAX: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum State {
    /// A turn began (the user sent a prompt): clears the session's tickets.
    Start,
    /// The turn finished.
    Done,
    /// The agent waits for the user: a permission, a question.
    Blocked,
    /// The turn ended in an error (rate limit, API error).
    Error,
}

impl State {
    pub fn name(self) -> &'static str {
        match self {
            State::Start => "start",
            State::Done => "done",
            State::Blocked => "blocked",
            State::Error => "error",
        }
    }

    pub fn parse(s: &str) -> Option<State> {
        Some(match s {
            "start" => State::Start,
            "done" => State::Done,
            "blocked" => State::Blocked,
            "error" => State::Error,
            _ => return None,
        })
    }
}

/// Where an event came from: a harness hook (exact), or the terminal's guess (fallback).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Via {
    Hook,
    Term,
}

impl Via {
    fn name(self) -> &'static str {
        match self {
            Via::Hook => "hook",
            Via::Term => "term",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    pub harness: String,
    pub state: State,
    pub title: String,
    pub detail: String,
    pub cwd: String,
    pub session: String,
    /// The sender's process ancestry, nearest first: the shell finds the agent's window by it.
    pub pids: Vec<u32>,
    /// How long the turn ran, when the sender knows (os-term does).
    pub elapsed: Option<u64>,
    pub via: Via,
}

/// One line of text as data: control characters become spaces, runs of spaces one, capped at `max`
/// characters (an ellipsis marks the cut).
pub fn clean(s: &str, max: usize) -> String {
    let mut out = String::new();
    let mut space = false;
    for c in s.chars() {
        let c = if c.is_control() || c == '\u{2028}' || c == '\u{2029}' { ' ' } else { c };
        // Bidi overrides could reorder what the user reads.
        if matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}') {
            continue;
        }
        if c.is_whitespace() {
            space = !out.is_empty();
            continue;
        }
        if space {
            out.push(' ');
            space = false;
        }
        out.push(c);
    }
    if out.chars().count() > max {
        let mut cut: String = out.chars().take(max.saturating_sub(1)).collect();
        cut.push('…');
        return cut;
    }
    out
}

/// A harness name: 1 to 16 of a-z, 0-9 and '-'.
pub fn harness_ok(h: &str) -> bool {
    !h.is_empty() && h.len() <= HARNESS_MAX && h.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// An absolute path without control characters, else empty.
pub fn clean_path(s: &str) -> String {
    if !s.starts_with('/') || s.len() > PATH_MAX || s.chars().any(char::is_control) {
        return String::new();
    }
    s.to_string()
}

/// A session id: letters, digits and `._:-` only, capped.
pub fn clean_session(s: &str) -> String {
    s.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | ':' | '-')).take(SESSION_MAX).collect()
}

impl Event {
    pub fn new(harness: &str, state: State) -> Event {
        Event { harness: harness.into(), state, title: String::new(), detail: String::new(), cwd: String::new(), session: String::new(), pids: Vec::new(), elapsed: None, via: Via::Hook }
    }

    /// Caps and cleans every field (what the sender and the receiver both do).
    pub fn sanitized(mut self) -> Event {
        self.title = clean(&self.title, TITLE_MAX);
        self.detail = clean(&self.detail, DETAIL_MAX);
        self.cwd = clean_path(&self.cwd);
        self.session = clean_session(&self.session);
        self.pids.retain(|p| *p > 1);
        self.pids.truncate(PIDS_MAX);
        self.elapsed = self.elapsed.filter(|e| *e < 1 << 32);
        self
    }

    pub fn to_line(&self) -> String {
        let v = json!({
            "v": 1,
            "harness": self.harness,
            "state": self.state.name(),
            "title": self.title,
            "detail": self.detail,
            "cwd": self.cwd,
            "session": self.session,
            "pids": self.pids,
            "elapsed": self.elapsed,
            "via": self.via.name(),
        });
        let mut line = v.to_string();
        line.push('\n');
        line
    }

    /// Parses one line strictly: known keys only, right types, a valid harness and state.
    pub fn parse_line(line: &str) -> Result<Event, String> {
        if line.len() > MAX_LINE {
            return Err("oversized".into());
        }
        let v: Value = serde_json::from_str(line.trim_end()).map_err(|_| "not JSON".to_string())?;
        let o = v.as_object().ok_or("not an object")?;
        const KEYS: [&str; 10] = ["v", "harness", "state", "title", "detail", "cwd", "session", "pids", "elapsed", "via"];
        if let Some(k) = o.keys().find(|k| !KEYS.contains(&k.as_str())) {
            return Err(format!("unknown key {k}"));
        }
        if o.get("v").and_then(Value::as_u64) != Some(1) {
            return Err("bad version".into());
        }
        let s = |k: &str| -> Result<String, String> {
            match o.get(k) {
                None | Some(Value::Null) => Ok(String::new()),
                Some(Value::String(s)) => Ok(s.clone()),
                _ => Err(format!("bad {k}")),
            }
        };
        let harness = s("harness")?;
        if !harness_ok(&harness) {
            return Err("bad harness".into());
        }
        let state = State::parse(&s("state")?).ok_or("bad state")?;
        let via = match s("via")?.as_str() {
            "" | "hook" => Via::Hook,
            "term" => Via::Term,
            _ => return Err("bad via".into()),
        };
        let pids = match o.get("pids") {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::Array(a)) if a.len() <= PIDS_MAX => a.iter().map(|p| p.as_u64().filter(|p| *p < 1 << 22).map(|p| p as u32).ok_or("bad pid")).collect::<Result<_, _>>()?,
            _ => return Err("bad pids".into()),
        };
        let elapsed = match o.get("elapsed") {
            None | Some(Value::Null) => None,
            Some(e) => Some(e.as_u64().ok_or("bad elapsed")?),
        };
        Ok(Event { harness, state, title: s("title")?, detail: s("detail")?, cwd: s("cwd")?, session: s("session")?, pids, elapsed, via }.sanitized())
    }

    /// The session a ticket belongs to: the harness and its session id, else its folder.
    pub fn key(&self) -> String {
        if self.session.is_empty() {
            format!("{}@{}", self.harness, self.cwd)
        } else {
            format!("{}#{}", self.harness, self.session)
        }
    }

    /// The project: the folder's last name.
    pub fn project(&self) -> String {
        self.cwd.trim_end_matches('/').rsplit('/').next().filter(|s| !s.is_empty()).unwrap_or("~").to_string()
    }
}

/// What a hook's JSON said.
#[derive(Clone, Debug, PartialEq)]
pub enum Hooked {
    Ring { state: State, title: String, detail: String, session: String, cwd: String },
    /// A known payload that should not ring (auth notices, subagent stops).
    Ignore,
    /// Not a payload this knows.
    Unknown,
}

fn text(v: &Value, k: &str) -> String {
    v.get(k).and_then(Value::as_str).unwrap_or("").to_string()
}

/// The first non-empty line of an answer.
fn first_line(s: &str) -> String {
    s.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("").to_string()
}

/// A Claude Code hook payload (code.claude.com/docs/en/hooks: common fields `session_id`, `cwd`,
/// `hook_event_name`; Notification `message`, `title`, `notification_type`; PermissionRequest
/// `tool_name`, `tool_input`; Stop `last_assistant_message`; StopFailure `error`, `error_details`).
pub fn from_claude(v: &Value) -> Hooked {
    let Some(name) = v.get("hook_event_name").and_then(Value::as_str) else { return Hooked::Unknown };
    let ring = |state, title: String, detail: String| Hooked::Ring { state, title, detail, session: text(v, "session_id"), cwd: text(v, "cwd") };
    match name {
        "UserPromptSubmit" => ring(State::Start, String::new(), String::new()),
        "Notification" => match text(v, "notification_type").as_str() {
            "permission_prompt" | "elicitation_dialog" | "elicitation_url_dialog" | "agent_needs_input" => ring(State::Blocked, text(v, "message"), text(v, "title")),
            "agent_completed" => ring(State::Done, text(v, "message"), String::new()),
            // idle_prompt repeats a finished turn a minute later; auth and quota notices are not the agent's.
            _ => Hooked::Ignore,
        },
        "PermissionRequest" => {
            let input = v.get("tool_input").cloned().unwrap_or(Value::Null);
            let what = ["command", "file_path", "url", "pattern", "description"].iter().map(|k| text(&input, k)).find(|s| !s.is_empty()).unwrap_or_default();
            ring(State::Blocked, text(v, "tool_name"), what)
        }
        "Stop" => ring(State::Done, String::new(), first_line(&text(v, "last_assistant_message"))),
        "StopFailure" => ring(State::Error, text(v, "error"), first_line(&text(v, "last_assistant_message"))),
        _ => Hooked::Ignore,
    }
}

/// A Codex `notify` payload (its single JSON argument): `type` "agent-turn-complete" with
/// `thread-id`, `turn-id`, `cwd`, `last-assistant-message`.
pub fn from_codex(v: &Value) -> Hooked {
    let Some(kind) = v.get("type").and_then(Value::as_str) else { return Hooked::Unknown };
    let ring = |state, detail: String| Hooked::Ring { state, title: String::new(), detail, session: text(v, "thread-id"), cwd: text(v, "cwd") };
    match kind {
        "agent-turn-complete" => ring(State::Done, first_line(&text(v, "last-assistant-message"))),
        "approval-requested" => ring(State::Blocked, first_line(&text(v, "message"))),
        _ => Hooked::Ignore,
    }
}

/// Any known payload, with the harness it implies.
pub fn from_json(v: &Value) -> (Option<&'static str>, Hooked) {
    match from_claude(v) {
        Hooked::Unknown => {}
        h => return (Some("claude"), h),
    }
    match from_codex(v) {
        Hooked::Unknown => (None, Hooked::Unknown),
        h => (Some("codex"), h),
    }
}

/// What the shell does with an event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// File (or refresh) the ticket and ring.
    Ring,
    /// File (or refresh) the ticket without a sound.
    Quiet,
    /// Take the session's tickets away (a new turn began, or a watched short turn ended).
    Clear,
    /// Nothing.
    Drop,
}

/// A finished turn shorter than this, watched by the user, does not ring.
pub const SHORT_TURN: Duration = Duration::from_secs(30);
/// Blocked again within this: the same ticket, no new sound.
pub const COALESCE_BLOCKED: Duration = Duration::from_secs(600);
/// Done or error again within this: the same ticket, no new sound.
pub const COALESCE_DONE: Duration = Duration::from_secs(20);
/// The terminal's guesses stay quiet in a folder a harness hook reported from within this.
pub const HOOK_SHADOW: Duration = Duration::from_secs(900);
/// At most this many rings a minute, all agents together; the rest file quietly.
pub const RINGS_PER_MIN: usize = 6;
const MAX_SESSIONS: usize = 64;

#[derive(Default, Clone, Copy)]
struct Sess {
    start: Option<Instant>,
    blocked: Option<Instant>,
    done: Option<Instant>,
    seen: Option<Instant>,
}

/// Dedupe and rate limits, per session (time is passed in, so it is testable).
#[derive(Default)]
pub struct Gate {
    sessions: HashMap<String, Sess>,
    hooked: Vec<(String, String, Instant)>,
    rings: VecDeque<Instant>,
}

impl Gate {
    pub fn new() -> Gate {
        Gate::default()
    }

    fn ring(&mut self, now: Instant) -> Verdict {
        while self.rings.front().is_some_and(|t| now.duration_since(*t) >= Duration::from_secs(60)) {
            self.rings.pop_front();
        }
        if self.rings.len() >= RINGS_PER_MIN {
            return Verdict::Quiet;
        }
        self.rings.push_back(now);
        Verdict::Ring
    }

    /// `focused`: the user looks at the agent's window right now.
    pub fn admit(&mut self, ev: &Event, focused: bool, now: Instant) -> Verdict {
        let within = |t: Option<Instant>, d: Duration| t.is_some_and(|t| now.duration_since(t) < d);
        self.hooked.retain(|(_, _, t)| now.duration_since(*t) < HOOK_SHADOW);
        if !ev.cwd.is_empty() {
            match ev.via {
                Via::Hook => {
                    self.hooked.retain(|(h, c, _)| !(*h == ev.harness && *c == ev.cwd));
                    self.hooked.push((ev.harness.clone(), ev.cwd.clone(), now));
                }
                Via::Term if self.hooked.iter().any(|(h, c, _)| *h == ev.harness && *c == ev.cwd) => return Verdict::Drop,
                Via::Term => {}
            }
        }
        if self.sessions.len() >= MAX_SESSIONS && !self.sessions.contains_key(&ev.key()) {
            if let Some(old) = self.sessions.iter().min_by_key(|(_, s)| s.seen).map(|(k, _)| k.clone()) {
                self.sessions.remove(&old);
            }
        }
        let mut s = self.sessions.get(&ev.key()).copied().unwrap_or_default();
        s.seen = Some(now);
        let verdict = match ev.state {
            State::Start => {
                s = Sess { start: Some(now), seen: Some(now), ..Sess::default() };
                Verdict::Clear
            }
            State::Blocked => {
                let again = within(s.blocked, COALESCE_BLOCKED);
                s.blocked = Some(now);
                if again || focused { Verdict::Quiet } else { self.ring(now) }
            }
            State::Done | State::Error => {
                let ran = ev.elapsed.map(Duration::from_secs).or(s.start.map(|t| now.duration_since(t)));
                let was_blocked = s.blocked.take().is_some();
                s.start = None;
                let again = within(s.done, COALESCE_DONE);
                s.done = Some(now);
                if ev.state == State::Done && focused && ran.is_some_and(|r| r < SHORT_TURN) {
                    if was_blocked { Verdict::Clear } else { Verdict::Drop }
                } else if again || focused {
                    Verdict::Quiet
                } else {
                    self.ring(now)
                }
            }
        };
        self.sessions.insert(ev.key(), s);
        verdict
    }
}

/// An OSC 9 (iTerm2) or OSC 777 (`notify;title;body`, rxvt/foot) desktop notification.
#[derive(Clone, Debug, PartialEq)]
pub struct Notice {
    pub title: String,
    pub body: String,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum St {
    Ground,
    Esc,
    Csi,
    Osc,
    OscEsc,
    /// DCS, SOS, PM, APC: skipped up to ST.
    Str,
    StrEsc,
}

const OSC_MAX: usize = 1024;
const TAIL_MAX: usize = 512;

/// A terminal output scanner: finds OSC 9 / 777 notifications and keeps the last plain text (no
/// escape sequences) for `prompt_like`. Bytes may arrive split anywhere.
pub struct Scan {
    st: St,
    osc: Vec<u8>,
    overflow: bool,
    tail: VecDeque<u8>,
}

impl Default for Scan {
    fn default() -> Self {
        Scan { st: St::Ground, osc: Vec::new(), overflow: false, tail: VecDeque::new() }
    }
}

impl Scan {
    pub fn new() -> Scan {
        Scan::default()
    }

    pub fn feed(&mut self, bytes: &[u8]) -> Vec<Notice> {
        let mut out = Vec::new();
        for &b in bytes {
            self.st = match (self.st, b) {
                (_, 0x18 | 0x1a) => St::Ground,
                (St::Ground, 0x1b) => St::Esc,
                (St::Ground, b) => {
                    if b >= 0x20 && b != 0x7f || b == b'\n' {
                        if self.tail.len() >= TAIL_MAX {
                            self.tail.pop_front();
                        }
                        self.tail.push_back(b);
                    }
                    St::Ground
                }
                (St::Esc, b'[') => St::Csi,
                (St::Esc, b']') => {
                    self.osc.clear();
                    self.overflow = false;
                    St::Osc
                }
                (St::Esc, b'P' | b'X' | b'^' | b'_') => St::Str,
                (St::Esc, 0x1b) => St::Esc,
                (St::Esc, _) => St::Ground,
                (St::Csi, 0x40..=0x7e) => St::Ground,
                (St::Csi, 0x1b) => St::Esc,
                (St::Csi, _) => St::Csi,
                (St::Osc, 0x07) => {
                    self.end_osc(&mut out);
                    St::Ground
                }
                (St::Osc, 0x1b) => St::OscEsc,
                (St::Osc, b) => {
                    if self.osc.len() < OSC_MAX {
                        self.osc.push(b);
                    } else {
                        self.overflow = true;
                    }
                    St::Osc
                }
                (St::OscEsc, b'\\') => {
                    self.end_osc(&mut out);
                    St::Ground
                }
                // ESC inside an OSC that is not ST starts a new sequence; the OSC is lost.
                (St::OscEsc, b']') => {
                    self.osc.clear();
                    self.overflow = false;
                    St::Osc
                }
                (St::OscEsc, b'[') => St::Csi,
                (St::OscEsc, _) => St::Ground,
                (St::Str, 0x1b) => St::StrEsc,
                (St::Str, 0x07) => St::Ground,
                (St::Str, _) => St::Str,
                (St::StrEsc, b'\\') => St::Ground,
                (St::StrEsc, _) => St::Str,
            };
        }
        out
    }

    fn end_osc(&mut self, out: &mut Vec<Notice>) {
        if self.overflow {
            return;
        }
        let s = String::from_utf8_lossy(&self.osc).into_owned();
        if let Some(rest) = s.strip_prefix("9;") {
            // ConEmu reuses OSC 9 with a number for progress, sleep, cwd...: not a message.
            let code = rest.split(';').next().unwrap_or("");
            let conemu = rest.contains(';') && code.parse::<u8>().is_ok_and(|n| (1..=12).contains(&n)) || rest.parse::<u8>().is_ok();
            if !conemu && !rest.trim().is_empty() {
                out.push(Notice { title: String::new(), body: clean(rest, DETAIL_MAX) });
            }
        } else if let Some(rest) = s.strip_prefix("777;notify;") {
            let (title, body) = rest.split_once(';').unwrap_or((rest, ""));
            out.push(Notice { title: clean(title, TITLE_MAX), body: clean(body, DETAIL_MAX) });
        }
    }

    /// The last plain text the program printed.
    pub fn tail(&self) -> String {
        let (a, b) = self.tail.as_slices();
        let mut v = a.to_vec();
        v.extend_from_slice(b);
        String::from_utf8_lossy(&v).into_owned()
    }
}

/// Text that reads as a question waiting for the user (a permission menu, a y/n).
pub fn prompt_like(text: &str) -> bool {
    let start = text.char_indices().rev().nth(299).map_or(0, |(i, _)| i);
    let t = text[start..].to_lowercase();
    ["[y/n", "(y/n", "(yes/no", "do you want", "allow ", "approve", "permission", "proceed?", "continue?", "❯ 1.", "› 1."].iter().any(|p| t.contains(p))
}

/// The coding harnesses the terminal watches, by their program names.
pub const HARNESSES: [&str; 9] = ["claude", "codex", "aider", "gemini", "opencode", "goose", "amp", "crush", "qwen"];

/// The harness a process runs, from its command line (argv[0], or the script a node or python runs).
pub fn harness_of(argv: &[&str]) -> Option<&'static str> {
    let base = |s: &str| s.rsplit('/').next().unwrap_or(s).trim_end_matches(".js").trim_end_matches(".mjs").trim_end_matches(".py").to_string();
    let first = base(argv.first()?);
    let named = |n: &str| HARNESSES.iter().copied().find(|h| *h == n);
    if let Some(h) = named(&first) {
        return Some(h);
    }
    if ["node", "bun", "deno", "python", "python3"].contains(&first.as_str()) || first.starts_with("python3.") {
        return argv.iter().skip(1).find(|a| !a.starts_with('-')).and_then(|a| named(&base(a)));
    }
    None
}

/// A process's parent, from /proc/<pid>/stat.
pub fn parent_of(pid: u32) -> Option<u32> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let rest = &stat[stat.rfind(')')? + 1..];
    rest.split_whitespace().nth(1)?.parse().ok()
}

/// `pid` and its ancestors up to (not including) init, nearest first.
pub fn ancestry(pid: u32) -> Vec<u32> {
    let mut out = Vec::new();
    let mut p = pid;
    while p > 1 && out.len() < PIDS_MAX && !out.contains(&p) {
        out.push(p);
        match parent_of(p) {
            Some(n) => p = n,
            None => break,
        }
    }
    out
}

/// The bus: `OS_BELL_SOCK`, else `$XDG_RUNTIME_DIR/os-bell.sock`.
pub fn socket_path() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("OS_BELL_SOCK").filter(|p| !p.is_empty()) {
        return Some(PathBuf::from(p));
    }
    std::env::var_os("XDG_RUNTIME_DIR").filter(|p| !p.is_empty()).map(|d| PathBuf::from(d).join("os-bell.sock"))
}

/// Rings: one line to the shell; gives up fast when nobody listens.
#[cfg(unix)]
pub fn send(ev: &Event) -> std::io::Result<()> {
    use std::io::Write;
    let path = socket_path().ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "no XDG_RUNTIME_DIR"))?;
    let mut s = std::os::unix::net::UnixStream::connect(path)?;
    s.set_write_timeout(Some(Duration::from_millis(500)))?;
    s.write_all(ev.clone().sanitized().to_line().as_bytes())
}

#[cfg(not(unix))]
pub fn send(_ev: &Event) -> std::io::Result<()> {
    Err(std::io::Error::new(std::io::ErrorKind::Unsupported, "unix only"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLAUDE_NOTIFICATION: &str = include_str!("../tests/fixtures/claude-notification.json");
    const CLAUDE_STOP: &str = include_str!("../tests/fixtures/claude-stop.json");
    const CLAUDE_PERMISSION: &str = include_str!("../tests/fixtures/claude-permission-request.json");
    const CLAUDE_PROMPT: &str = include_str!("../tests/fixtures/claude-user-prompt-submit.json");
    const CLAUDE_FAILURE: &str = include_str!("../tests/fixtures/claude-stop-failure.json");
    const CODEX_NOTIFY: &str = include_str!("../tests/fixtures/codex-notify.json");

    fn parse(s: &str) -> Value {
        serde_json::from_str(s).unwrap()
    }

    #[test]
    fn claude_payloads_map_to_states() {
        let (h, n) = from_json(&parse(CLAUDE_NOTIFICATION));
        assert_eq!(h, Some("claude"));
        assert_eq!(
            n,
            Hooked::Ring { state: State::Blocked, title: "Claude needs your permission".into(), detail: String::new(), session: "abc123".into(), cwd: "/home/u/os".into() }
        );
        let Hooked::Ring { state, detail, session, .. } = from_claude(&parse(CLAUDE_STOP)) else { panic!() };
        assert_eq!((state, detail.as_str(), session.as_str()), (State::Done, "I've completed the refactoring. Here's a summary...", "abc123"));
        let Hooked::Ring { state, title, detail, .. } = from_claude(&parse(CLAUDE_PERMISSION)) else { panic!() };
        assert_eq!((state, title.as_str(), detail.as_str()), (State::Blocked, "Bash", "rm -rf node_modules"));
        let Hooked::Ring { state, title, .. } = from_claude(&parse(CLAUDE_PROMPT)) else { panic!() };
        // The prompt's words never travel.
        assert_eq!((state, title.as_str()), (State::Start, ""));
        let Hooked::Ring { state, title, detail, .. } = from_claude(&parse(CLAUDE_FAILURE)) else { panic!() };
        assert_eq!((state, title.as_str(), detail.as_str()), (State::Error, "rate_limit", "API Error: Rate limit reached"));
        // Notices that are not the agent waiting stay quiet; unknown JSON is unknown.
        let idle = r#"{"session_id":"a","cwd":"/x","hook_event_name":"Notification","message":"Claude is waiting for your input","notification_type":"idle_prompt"}"#;
        assert_eq!(from_claude(&parse(idle)), Hooked::Ignore);
        assert_eq!(from_claude(&parse(r#"{"hook_event_name":"SubagentStop","session_id":"a"}"#)), Hooked::Ignore);
        assert_eq!(from_json(&parse(r#"{"hello":1}"#)), (None, Hooked::Unknown));
    }

    #[test]
    fn codex_notify_maps_to_done() {
        let (h, n) = from_json(&parse(CODEX_NOTIFY));
        assert_eq!(h, Some("codex"));
        assert_eq!(n, Hooked::Ring { state: State::Done, title: String::new(), detail: "Rename complete and verified `cargo build` succeeds.".into(), session: "b5f6c1c2-1111-2222-3333-444455556666".into(), cwd: "/home/u/proj".into() });
    }

    #[test]
    fn lines_round_trip_and_untrusted_text_is_capped() {
        let mut ev = Event::new("claude", State::Blocked);
        ev.title = format!("a\x1b[31mred\nline\u{202e}{}", "x".repeat(500));
        ev.cwd = "/home/u/os".into();
        ev.session = "abc;rm -rf".into();
        ev.pids = vec![812, 1, 790];
        let ev = ev.sanitized();
        assert!(ev.title.starts_with("a [31mred line"), "{}", ev.title);
        assert_eq!(ev.title.chars().count(), TITLE_MAX);
        assert_eq!(ev.session, "abcrm-rf");
        assert_eq!(ev.pids, vec![812, 790]);
        let back = Event::parse_line(&ev.to_line()).unwrap();
        assert_eq!(back, ev);
        assert_eq!(back.project(), "os");
        assert_eq!(back.key(), "claude#abcrm-rf");
        for bad in [
            r#"{"v":1,"harness":"Claude","state":"done"}"#,
            r#"{"v":1,"harness":"claude","state":"finished"}"#,
            r#"{"v":2,"harness":"claude","state":"done"}"#,
            r#"{"v":1,"harness":"claude","state":"done","cmd":"x"}"#,
            r#"{"v":1,"harness":"claude","state":"done","pids":["1"]}"#,
            r#"{"v":1,"harness":"claude","state":"done","title":5}"#,
            "nope",
        ] {
            assert!(Event::parse_line(bad).is_err(), "{bad}");
        }
        assert!(Event::parse_line(&format!(r#"{{"v":1,"harness":"claude","state":"done","detail":"{}"}}"#, "y".repeat(5000))).is_err());
        // A relative or odd folder is dropped, not shown.
        assert_eq!(Event::parse_line(r#"{"v":1,"harness":"x","state":"done","cwd":"../etc"}"#).unwrap().cwd, "");
    }

    fn ev(state: State, session: &str) -> Event {
        let mut e = Event::new("claude", state);
        e.session = session.into();
        e.cwd = "/home/u/os".into();
        e
    }

    #[test]
    fn blocked_coalesces_and_done_clears() {
        let mut g = Gate::new();
        let t = Instant::now();
        assert_eq!(g.admit(&ev(State::Blocked, "a"), false, t), Verdict::Ring);
        // The same ask again (PermissionRequest, then the 6 s Notification): one ticket, no second sound.
        assert_eq!(g.admit(&ev(State::Blocked, "a"), false, t + Duration::from_secs(6)), Verdict::Quiet);
        // Another session rings on its own.
        assert_eq!(g.admit(&ev(State::Blocked, "b"), false, t + Duration::from_secs(7)), Verdict::Ring);
        // Much later the same session asks again: a new ring.
        assert_eq!(g.admit(&ev(State::Blocked, "a"), false, t + COALESCE_BLOCKED + Duration::from_secs(10)), Verdict::Ring);
        assert_eq!(g.admit(&ev(State::Start, "a"), false, t + Duration::from_secs(700)), Verdict::Clear);
        // Looking at the window: the ticket files, quietly.
        assert_eq!(g.admit(&ev(State::Blocked, "c"), true, t + Duration::from_secs(8)), Verdict::Quiet);
    }

    #[test]
    fn short_watched_turns_do_not_ring() {
        let mut g = Gate::new();
        let t = Instant::now();
        g.admit(&ev(State::Start, "a"), false, t);
        assert_eq!(g.admit(&ev(State::Done, "a"), true, t + Duration::from_secs(5)), Verdict::Drop);
        // The same short turn while the user looks elsewhere rings.
        g.admit(&ev(State::Start, "b"), false, t);
        assert_eq!(g.admit(&ev(State::Done, "b"), false, t + Duration::from_secs(5)), Verdict::Ring);
        // A long turn watched to the end files quietly.
        g.admit(&ev(State::Start, "c"), false, t);
        assert_eq!(g.admit(&ev(State::Done, "c"), true, t + Duration::from_secs(90)), Verdict::Quiet);
        // A short watched turn that had asked clears its ask.
        g.admit(&ev(State::Start, "d"), false, t);
        g.admit(&ev(State::Blocked, "d"), false, t + Duration::from_secs(2));
        assert_eq!(g.admit(&ev(State::Done, "d"), true, t + Duration::from_secs(8)), Verdict::Clear);
        // The sender's own measure counts when no start was seen.
        let mut e = ev(State::Done, "e");
        e.elapsed = Some(3);
        assert_eq!(g.admit(&e, true, t + Duration::from_secs(9)), Verdict::Drop);
        // Done twice in a row: one sound.
        assert_eq!(g.admit(&ev(State::Done, "f"), false, t + Duration::from_secs(10)), Verdict::Ring);
        assert_eq!(g.admit(&ev(State::Done, "f"), false, t + Duration::from_secs(12)), Verdict::Quiet);
    }

    #[test]
    fn rings_are_rate_limited_and_hooks_shadow_the_terminal() {
        let mut g = Gate::new();
        let t = Instant::now();
        let rung = (0..10).filter(|i| g.admit(&ev(State::Blocked, &format!("s{i}")), false, t + Duration::from_secs(*i)) == Verdict::Ring).count();
        assert_eq!(rung, RINGS_PER_MIN);
        assert_eq!(g.admit(&ev(State::Blocked, "late"), false, t + Duration::from_secs(70)), Verdict::Ring);

        let mut g = Gate::new();
        let mut term = ev(State::Done, "");
        term.via = Via::Term;
        assert_eq!(g.admit(&term, false, t), Verdict::Ring);
        g.admit(&ev(State::Done, "x"), false, t + Duration::from_secs(1));
        assert_eq!(g.admit(&term, false, t + Duration::from_secs(60)), Verdict::Drop);
        assert_ne!(g.admit(&term, false, t + HOOK_SHADOW + Duration::from_secs(5)), Verdict::Drop);
    }

    #[test]
    fn osc_notifications_parse_across_splits() {
        let mut s = Scan::new();
        let mut got = s.feed(b"hello \x1b]9;Build fin");
        assert!(got.is_empty());
        got.extend(s.feed(b"ished\x07 world\x1b]777;notify;Codex;Approve rm?\x1b\\"));
        assert_eq!(got, vec![Notice { title: String::new(), body: "Build finished".into() }, Notice { title: "Codex".into(), body: "Approve rm?".into() }]);
        assert_eq!(s.tail(), "hello  world");
        // ConEmu progress (OSC 9;4), titles (OSC 0/2) and colours are not notifications.
        assert!(s.feed(b"\x1b]9;4;1;50\x07\x1b]0;title\x07\x1b]11;?\x07\x1b]9;9;/home\x07").is_empty());
        // CSI and DCS are skipped from the text; an oversized OSC is dropped whole.
        s.feed(b"\x1b[1;31mDo you want to proceed?\x1b[0m\x1bPq#0;2;0\x1b\\");
        assert!(s.tail().ends_with("Do you want to proceed?"));
        let big = [b"\x1b]9;".as_slice(), &[b'a'; 2000], b"\x07"].concat();
        assert!(s.feed(&big).is_empty());
        assert_eq!(s.feed(b"\x1b]9;again\x07").len(), 1);
    }

    #[test]
    fn prompts_and_harnesses_are_recognised() {
        assert!(prompt_like("Bash command\n rm -rf x\nDo you want to proceed?\n❯ 1. Yes\n  2. No"));
        assert!(prompt_like("Apply edit? [y/N]"));
        assert!(!prompt_like("All 42 tests passed.\n> "));
        assert_eq!(harness_of(&["/home/u/.npm-global/bin/claude"]), Some("claude"));
        assert_eq!(harness_of(&["node", "--no-warnings", "/usr/lib/node_modules/@google/gemini-cli/dist/gemini.js"]), Some("gemini"));
        assert_eq!(harness_of(&["/usr/bin/python3", "/home/u/.local/bin/aider", "--model", "x"]), Some("aider"));
        assert_eq!(harness_of(&["codex"]), Some("codex"));
        assert_eq!(harness_of(&["vim", "claude"]), None);
        assert_eq!(harness_of(&[]), None);
    }
}
