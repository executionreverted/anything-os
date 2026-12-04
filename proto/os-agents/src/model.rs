//! Shared data model: harnesses, session summaries, transcripts, live agents, and small text/time helpers.
//! Nothing in here does I/O except `home()` and the local-time conversion.
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Harness {
    Claude,
    Codex,
    OpenCode,
    /// The OS's own agent (an OpenCode session driven by os-shell over ACP).
    Os,
}

impl Harness {
    /// Keycap text. Product names stay untranslated.
    pub fn cap(self) -> &'static str {
        match self {
            Harness::Claude => "CLAUDE",
            Harness::Codex => "CODEX",
            Harness::OpenCode => "OPENCODE",
            Harness::Os => "OS",
        }
    }

    /// The product's full name (sidebar, account cards).
    pub fn name(self) -> &'static str {
        match self {
            Harness::Claude => "Claude Code",
            Harness::Codex => "Codex",
            Harness::OpenCode => "OpenCode",
            Harness::Os => crate::i18n::t("os_agent"),
        }
    }

    pub fn slug(self) -> &'static str {
        match self {
            Harness::Claude => "claude",
            Harness::Codex => "codex",
            Harness::OpenCode => "opencode",
            Harness::Os => "os",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Session {
    pub harness: Harness,
    pub id: String,
    pub title: String,
    /// Working directory the session ran in ("" when unknown).
    pub cwd: String,
    pub branch: Option<String>,
    pub model: Option<String>,
    /// Real conversation messages (user prompts + assistant replies), not tool plumbing.
    pub messages: usize,
    /// The count was extrapolated from a sample of a huge file.
    pub approx: bool,
    pub created_ms: i64,
    pub updated_ms: i64,
    /// Transcript file (Claude, Codex) or database (OpenCode).
    pub source: PathBuf,
}

impl Session {
    /// Last path component of the working directory, for compact display.
    pub fn project(&self) -> String {
        let c = self.cwd.trim_end_matches(['/', '\\']);
        if c.is_empty() {
            return String::new();
        }
        if Some(c) == home().to_str().map(|h| h.trim_end_matches('/')) {
            return "~".into();
        }
        c.rsplit(['/', '\\']).next().unwrap_or(c).to_string()
    }

    pub fn key(&self) -> (Harness, String) {
        (self.harness, self.id.clone())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    User { text: String, ts: Option<i64> },
    Assistant { text: String, ts: Option<i64> },
    /// One tool call: `name` and a one-line `arg` for the chip, `detail` (input + output, truncated) on expand.
    /// `id` is stable across reloads (the harness's call id), so expansion survives a live-tail reload.
    Tool { id: String, name: String, arg: String, detail: String, error: bool, ts: Option<i64> },
    /// Session events drawn as a rule label: `key` is an i18n key (compacted, api_error, aborted, os_event,
    /// shell_input, skipped, ...) or a literal slash command ("/model"); `arg` follows the label; `detail`
    /// opens on click (error message, OS event text, shell output). Red only when `error`.
    Note { id: String, key: String, arg: String, detail: String, error: bool, ts: Option<i64> },
}

impl Item {
    pub fn note(key: &str, arg: &str, detail: &str, error: bool, ts: Option<i64>) -> Item {
        Item::Note {
            id: stable_id(&[key, arg, detail, &ts.unwrap_or(0).to_string()]),
            key: key.into(),
            arg: arg.into(),
            detail: detail.into(),
            error,
            ts,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Transcript {
    pub items: Vec<Item>,
    /// Only the tail of a huge transcript was read; older turns are not shown.
    pub head_cut: bool,
    pub model: Option<String>,
}

/// Working state of a live agent.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Activity {
    Working,
    Idle,
    /// Error or waiting for the user (red).
    Attention,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Live {
    pub pid: i32,
    pub harness: Harness,
    pub cwd: String,
    pub started_ms: i64,
    pub activity: Activity,
    /// CPU ticks per poll for the last samples (oldest first), for the activity bar.
    pub history: Vec<u32>,
    /// pid of the Hyprland client window that hosts the agent (its terminal).
    pub window_pid: Option<i32>,
    /// Matched session (harness, id), if any.
    pub session: Option<(Harness, String)>,
    /// Display name from the harness's own registry (Claude sessions/<pid>.json).
    pub name: Option<String>,
    /// Hosted in tmux/screen: listed but not focusable.
    pub in_mux: bool,
    /// The tool call the agent is waiting on right now (from its transcript), if any.
    pub tool: Option<String>,
    /// A child of this app (an in-app chat's ACP agent).
    pub in_app: bool,
}

impl Live {
    pub fn project(&self) -> String {
        let c = self.cwd.trim_end_matches('/');
        if c.is_empty() {
            return String::new();
        }
        if Some(c) == home().to_str().map(|h| h.trim_end_matches('/')) {
            return "~".into();
        }
        c.rsplit('/').next().unwrap_or(c).to_string()
    }
}

/// Which harnesses have any trace on this machine (data folder or binary).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Installed {
    pub claude: bool,
    pub codex: bool,
    pub opencode: bool,
}

impl Installed {
    pub fn has(&self, h: Harness) -> bool {
        match h {
            Harness::Claude => self.claude,
            Harness::Codex => self.codex,
            Harness::OpenCode | Harness::Os => self.opencode,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snapshot {
    pub live: Vec<Live>,
    /// Newest first.
    pub sessions: Vec<Session>,
    pub installed: Installed,
    /// The OS shell's current agent session (the composer messages it through the shell's inbox).
    pub os_current: Option<String>,
    /// Accounts, quotas and usage per harness (Claude, Codex, OpenCode, OS agent).
    pub accounts: Vec<crate::usage::Account>,
    /// Bays (os-bay), oldest first.
    pub bays: Vec<crate::bays::BayRow>,
}

/// Newest-first sort, then one row per (harness, id): a session resumed from a second folder, a Codex
/// resume that writes a new rollout, or a copied transcript all share a key. The newest copy wins.
pub fn sort_dedup(all: &mut Vec<Session>) {
    all.sort_by(|a, b| b.updated_ms.cmp(&a.updated_ms));
    let mut seen = std::collections::HashSet::new();
    all.retain(|s| seen.insert(s.key()));
}

// ---------- helpers ----------

pub fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/"))
}

pub fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

pub fn mtime_ms(meta: &std::fs::Metadata) -> i64 {
    meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_millis() as i64).unwrap_or(0)
}

/// Collapses whitespace to single spaces and truncates to `max` chars with "…".
pub fn one_line(s: &str, max: usize) -> String {
    let mut out = String::new();
    let mut n = 0;
    for w in s.split_whitespace() {
        if n > 0 {
            out.push(' ');
            n += 1;
        }
        for c in w.chars() {
            if n >= max {
                out.push('…');
                return out;
            }
            out.push(c);
            n += 1;
        }
    }
    out
}

/// Keeps line breaks, truncates to `max` chars and `max_lines` lines with "…". Linear in the output size.
pub fn clip(s: &str, max: usize, max_lines: usize) -> String {
    let mut out = String::new();
    let mut n = 0usize;
    for (i, line) in s.lines().enumerate() {
        if i >= max_lines {
            out.push_str("\n…");
            return out;
        }
        if i > 0 {
            out.push('\n');
            n += 1;
        }
        for c in line.chars() {
            if n >= max {
                out.push('…');
                return out;
            }
            out.push(if c == '\t' { ' ' } else { c });
            n += 1;
        }
    }
    out.trim_end().to_string()
}

/// A short deterministic id from content (std's SipHash with fixed keys), for items without a harness id.
pub fn stable_id(parts: &[&str]) -> String {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for p in parts {
        p.hash(&mut h);
    }
    format!("h{:016x}", h.finish())
}

/// Removes control characters (newlines included), so a value cannot add lines to a line-based file.
pub fn no_controls(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).collect()
}

/// 8-4-4-4-12 hex UUID.
pub fn is_uuid(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 36 && b.iter().enumerate().all(|(i, c)| if matches!(i, 8 | 13 | 18 | 23) { *c == b'-' } else { c.is_ascii_hexdigit() })
}

/// Whether a session id is safe to put on a command line and in the OS agent's inbox: Claude and Codex
/// ids are UUIDs, OpenCode ids are `ses_` + 1..64 ASCII alphanumerics. Never starts with '-'.
pub fn valid_id(h: Harness, id: &str) -> bool {
    match h {
        Harness::Claude | Harness::Codex => is_uuid(id),
        Harness::OpenCode | Harness::Os => {
            id.strip_prefix("ses_").map_or(false, |r| (1..=64).contains(&r.len()) && r.bytes().all(|c| c.is_ascii_alphanumeric()))
        }
    }
}

/// A working directory we may hand to another program: absolute, no control characters.
pub fn safe_dir(cwd: &str) -> bool {
    cwd.starts_with('/') && !cwd.chars().any(char::is_control)
}

/// Title from a prompt: one line, with one layer of surrounding quotes removed ("\"tamam\"" -> tamam).
pub fn prompt_title(text: &str) -> String {
    let t = one_line(text, 160);
    let pairs = [('"', '"'), ('\'', '\''), ('“', '”'), ('«', '»'), ('`', '`')];
    let mut out = t.as_str();
    for (a, z) in pairs {
        if out.chars().count() >= 2 && out.starts_with(a) && out.ends_with(z) {
            out = out[a.len_utf8()..out.len() - z.len_utf8()].trim();
            break;
        }
    }
    one_line(out, 140)
}

/// Maps a harness error name to an i18n note key.
pub fn error_key(name: &str) -> &'static str {
    let n = name.to_ascii_lowercase();
    if n.contains("abort") || n.contains("interrupt") || n.contains("cancel") {
        "aborted"
    } else if n.contains("auth") || n.contains("credential") || n.contains("unauthorized") {
        "auth_error"
    } else if n.contains("outputlength") || n.contains("output_length") || n.contains("max_tokens") {
        "output_length"
    } else if n.contains("context") || n.contains("overflow") || n.contains("too long") {
        "context_overflow"
    } else if n.contains("rate") || n.contains("quota") || n.contains("429") {
        "rate_limit"
    } else if n.contains("api") || n.contains("provider") || n.contains("overload") || n.contains("stream") {
        "api_error"
    } else {
        "error"
    }
}

/// First line of an error message, at most ~200 chars.
pub fn error_line(msg: &str) -> String {
    one_line(msg.lines().find(|l| !l.trim().is_empty()).unwrap_or(""), 200)
}

/// Parses an ISO 8601 UTC timestamp ("2026-11-30T12:34:56.317Z") into Unix milliseconds.
pub fn parse_iso_ms(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    if b.len() < 19 || b[4] != b'-' || b[7] != b'-' || (b[10] != b'T' && b[10] != b' ') {
        return None;
    }
    let num = |a: usize, z: usize| -> Option<i64> { s.get(a..z)?.parse().ok() };
    let (y, mo, d, h, mi, se) = (num(0, 4)?, num(5, 7)?, num(8, 10)?, num(11, 13)?, num(14, 16)?, num(17, 19)?);
    let mut ms = 0i64;
    let mut rest = s.get(19..)?;
    if let Some(frac) = rest.strip_prefix('.') {
        let digits: String = frac.chars().take_while(|c| c.is_ascii_digit()).collect();
        rest = &frac[digits.len()..];
        let d3: String = digits.chars().chain("000".chars()).take(3).collect();
        ms = d3.parse().unwrap_or(0);
    }
    // Offset: Z or +HH:MM / -HH:MM.
    let mut off = 0i64;
    if rest.len() >= 6 && (rest.starts_with('+') || rest.starts_with('-')) {
        let sign = if rest.starts_with('-') { -1 } else { 1 };
        let oh: i64 = rest.get(1..3)?.parse().ok()?;
        let om: i64 = rest.get(4..6)?.parse().ok()?;
        off = sign * (oh * 3600 + om * 60);
    }
    // Days from civil (Howard Hinnant).
    let (y2, m2) = if mo <= 2 { (y - 1, mo + 9) } else { (y, mo - 3) };
    let era = if y2 >= 0 { y2 } else { y2 - 399 } / 400;
    let yoe = y2 - era * 400;
    let doy = (153 * m2 + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    Some((days * 86400 + h * 3600 + mi * 60 + se - off) * 1000 + ms)
}

/// Local broken-down time: (year, month 1-12, day, hour, minute, days since epoch in local time).
pub fn local(ms: i64) -> (i32, u32, u32, u32, u32, i64) {
    let secs = (ms / 1000) as libc::time_t;
    // SAFETY: localtime_r only writes into the tm we pass.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    let ok = unsafe { !libc::localtime_r(&secs, &mut tm).is_null() };
    if !ok {
        return (1970, 1, 1, 0, 0, 0);
    }
    let local_secs = secs as i64 + tm.tm_gmtoff as i64;
    (tm.tm_year + 1900, (tm.tm_mon + 1) as u32, tm.tm_mday as u32, tm.tm_hour as u32, tm.tm_min as u32, local_secs.div_euclid(86400))
}

/// Text of a JSON value that is either a string or an array of {type:"text", text} blocks.
pub fn json_text(v: &serde_json::Value) -> String {
    match v {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Array(a) => a
            .iter()
            .filter_map(|b| match b {
                serde_json::Value::String(s) => Some(s.clone()),
                _ => b.get("text").and_then(|t| t.as_str()).map(str::to_string),
            })
            .collect::<Vec<_>>()
            .join("\n"),
        serde_json::Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// One-line summary of a tool call's input, for the chip ("src/main.rs", "cargo build").
pub fn tool_arg(name: &str, input: &serde_json::Value, cwd: &str) -> String {
    let s = |k: &str| input.get(k).and_then(|v| v.as_str()).map(str::to_string);
    let rel = |p: String| -> String {
        let c = cwd.trim_end_matches(['/', '\\']);
        if !c.is_empty() {
            if let Some(r) = p.strip_prefix(c) {
                let r = r.trim_start_matches(['/', '\\']);
                if !r.is_empty() {
                    return r.to_string();
                }
            }
        }
        p
    };
    let lower = name.to_lowercase();
    let picked = match lower.as_str() {
        "bash" | "shell" | "exec_command" | "local_shell" | "container.exec" => s("command").or_else(|| s("cmd")).or_else(|| {
            input.get("command").and_then(|c| c.as_array()).map(|a| {
                let parts: Vec<&str> = a.iter().filter_map(|x| x.as_str()).collect();
                // ["bash", "-lc", "cargo build"] -> "cargo build"
                if parts.len() == 3 && (parts[1] == "-lc" || parts[1] == "-c") {
                    parts[2].to_string()
                } else {
                    parts.join(" ")
                }
            })
        }),
        "todowrite" => input.get("todos").and_then(|t| t.as_array()).map(|a| format!("{} ×", a.len())),
        _ => None,
    };
    let picked = picked.or_else(|| {
        ["file_path", "filePath", "path", "notebook_path", "pattern", "url", "query", "description", "prompt", "command", "skill"]
            .iter()
            .find_map(|k| s(k))
            .map(|v| if k_is_path(&v) { rel(v) } else { v })
    });
    let picked = picked.or_else(|| input.as_object().and_then(|o| o.values().find_map(|v| v.as_str().map(str::to_string))));
    let picked = picked.or_else(|| input.as_str().map(|x| x.lines().find(|l| !l.trim().is_empty()).unwrap_or("").to_string()));
    one_line(&picked.unwrap_or_default(), 90)
}

fn k_is_path(v: &str) -> bool {
    v.starts_with('/') || v.as_bytes().get(1) == Some(&b':')
}

/// Detail text for an expanded tool chip: compact input, then the output, both truncated.
pub fn tool_detail(input: &serde_json::Value, output: Option<&str>) -> String {
    let inp = match input {
        serde_json::Value::Null => String::new(),
        serde_json::Value::String(s) => clip(s, 900, 14),
        v => clip(&serde_json::to_string_pretty(v).unwrap_or_default(), 900, 14),
    };
    match output {
        Some(o) if !o.trim().is_empty() => format!("{inp}\n→ {}", clip(o.trim(), 1500, 24)),
        _ => inp,
    }
}

/// Wrapper tags the harnesses use for context they inject into user turns.
const WRAPPER_TAGS: &[&str] = &[
    "system-reminder",
    "command-name",
    "command-message",
    "command-args",
    "local-command-stdout",
    "local-command-stderr",
    "local-command-caveat",
    "bash-input",
    "bash-stdout",
    "bash-stderr",
    "user-prompt-submit-hook",
    "environment_context",
    "user_instructions",
    "ide_selection",
    "ide_opened_file",
    "ide_diagnostics",
    "user_shell_command",
    "turn_aborted",
];

/// The tag name when `text` starts with a known wrapper tag ("<bash-input>ls</bash-input>" -> "bash-input").
pub fn wrapper_tag(text: &str) -> Option<&'static str> {
    let t = text.trim_start().strip_prefix('<')?;
    let end = t.find(|c: char| c == '>' || c.is_whitespace() || c == '/')?;
    let name = &t[..end];
    WRAPPER_TAGS.iter().find(|w| **w == name).copied()
}

/// Inner text of the first <tag>…</tag> in `text`.
pub fn tag_body<'a>(text: &'a str, tag: &str) -> Option<&'a str> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let a = text.find(&open)? + open.len();
    let z = text[a..].find(&close).map_or(text.len(), |z| z + a);
    Some(&text[a..z])
}

/// User text that is injected context, not something the user typed. A prompt that merely starts with
/// HTML/XML ("<div> why is this misaligned") is real; only the harnesses' own wrapper tags count.
pub fn is_injected(text: &str) -> bool {
    let t = text.trim_start();
    wrapper_tag(t).is_some() || t.starts_with("# AGENTS.md instructions") || t.starts_with("Caveat: The messages below")
}

/// Text os-shell injects as a user turn ("[OS]", "[OS event]", "[OS heartbeat]"): (note key, body).
pub fn os_injection(text: &str) -> Option<(&'static str, &str)> {
    let t = text.trim_start();
    for (prefix, key) in [("[OS event]", "os_event"), ("[OS heartbeat]", "os_heartbeat"), ("[OS]", "os_brief")] {
        if let Some(rest) = t.strip_prefix(prefix) {
            return Some((key, rest.trim()));
        }
    }
    None
}

/// "<command-name>/model</command-name>..." -> "/model".
pub fn slash_command(text: &str) -> Option<String> {
    let a = text.find("<command-name>")? + "<command-name>".len();
    let z = text[a..].find("</command-name>")? + a;
    let name = text[a..z].trim();
    (!name.is_empty()).then(|| if name.starts_with('/') { name.to_string() } else { format!("/{name}") })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iso_parsing() {
        assert_eq!(parse_iso_ms("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_iso_ms("1970-01-01T00:00:01.5Z"), Some(1500));
        assert_eq!(parse_iso_ms("2026-12-02T10:00:00.000Z"), Some(1796205600000));
        assert_eq!(parse_iso_ms("2026-12-02T12:00:00+02:00"), Some(1796205600000));
        assert_eq!(parse_iso_ms("garbage"), None);
        assert_eq!(parse_iso_ms("2026-12-02T12:00:0ü"), None);
    }

    #[test]
    fn text_helpers() {
        assert_eq!(one_line("  a\n b   c ", 10), "a b c");
        assert_eq!(one_line("abcdef", 3), "abc…");
        assert!(is_injected("<system-reminder>x"));
        assert!(is_injected("  <bash-input>ls</bash-input>"));
        assert!(!is_injected("fix the bug"));
        // Pasted markup is a real prompt.
        assert!(!is_injected("<div> why is this misaligned"));
        assert!(!is_injected("<Button onClick={x}/> breaks"));
        assert_eq!(tag_body("<bash-input>ls -la</bash-input>", "bash-input"), Some("ls -la"));
        assert_eq!(os_injection("[OS event] The system restarted."), Some(("os_event", "The system restarted.")));
        assert_eq!(os_injection("what is [OS event]"), None);
        assert_eq!(slash_command("<command-name>/model</command-name><command-args></command-args>").as_deref(), Some("/model"));
        let input = serde_json::json!({"command": ["bash", "-lc", "cargo build"]});
        assert_eq!(tool_arg("shell", &input, "/x"), "cargo build");
        let input = serde_json::json!({"file_path": "/home/u/p/src/main.rs"});
        assert_eq!(tool_arg("Edit", &input, "/home/u/p"), "src/main.rs");
    }

    #[test]
    fn clip_is_linear_and_bounded() {
        let long = "x".repeat(200_000);
        let t0 = std::time::Instant::now();
        let c = clip(&long, 6000, 200);
        assert!(t0.elapsed().as_millis() < 200, "clip took {:?}", t0.elapsed());
        assert_eq!(c.chars().count(), 6001);
        assert_eq!(clip("a\nb\nc", 100, 2), "a\nb\n…");
        // The newline counts toward the limit.
        assert_eq!(clip("ab\ncd", 4, 10), "ab\nc…");
    }

    #[test]
    fn ids_titles_errors() {
        assert!(valid_id(Harness::Claude, "11111111-1111-4111-8111-111111111111"));
        assert!(!valid_id(Harness::Claude, "--dangerously-skip-permissions"));
        assert!(!valid_id(Harness::Codex, "11111111-1111-4111-8111-11111111111\n"));
        assert!(valid_id(Harness::OpenCode, "ses_abc123"));
        assert!(!valid_id(Harness::OpenCode, "ses_"));
        assert!(!valid_id(Harness::OpenCode, "ses_a b"));
        assert!(!valid_id(Harness::Os, "-ses_x"));
        assert!(safe_dir("/home/u/p"));
        assert!(!safe_dir("rel"));
        assert!(!safe_dir("--foo"));
        assert!(!safe_dir("/a\nb"));
        assert_eq!(prompt_title("\"Sadece \\\"tamam\\\" yaz.\""), "Sadece \\\"tamam\\\" yaz.");
        assert_eq!(prompt_title("“quoted”"), "quoted");
        assert_eq!(prompt_title("\"half"), "\"half");
        assert_eq!(error_key("MessageAbortedError"), "aborted");
        assert_eq!(error_key("ProviderAuthError"), "auth_error");
        assert_eq!(error_key("MessageOutputLengthError"), "output_length");
        assert_eq!(error_key("APIError"), "api_error");
        assert_eq!(error_key("Weird"), "error");
        assert_eq!(no_controls("a\nb\r\tc"), "abc");
    }

    #[test]
    fn dedup_keeps_newest() {
        let mk = |id: &str, upd: i64, src: &str| Session {
            harness: Harness::Claude,
            id: id.into(),
            title: String::new(),
            cwd: String::new(),
            branch: None,
            model: None,
            messages: 1,
            approx: false,
            created_ms: 0,
            updated_ms: upd,
            source: PathBuf::from(src),
        };
        let mut v = vec![mk("a", 1, "/old"), mk("b", 5, "/b"), mk("a", 9, "/new")];
        sort_dedup(&mut v);
        assert_eq!(v.len(), 2);
        assert_eq!(v[0].source, PathBuf::from("/new"));
        assert_eq!(v[1].id, "b");
    }
}
