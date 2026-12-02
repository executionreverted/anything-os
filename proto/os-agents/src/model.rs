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
    pub const ALL: [Harness; 4] = [Harness::Claude, Harness::Codex, Harness::OpenCode, Harness::Os];

    /// Keycap text. Product names stay untranslated.
    pub fn cap(self) -> &'static str {
        match self {
            Harness::Claude => "CLAUDE",
            Harness::Codex => "CODEX",
            Harness::OpenCode => "OPENCODE",
            Harness::Os => "OS",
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
            return "—".into();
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
    Tool { name: String, arg: String, detail: String, error: bool, ts: Option<i64> },
    /// Session events (context compacted, API error, slash command).
    Note { text: String, error: bool },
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
}

impl Live {
    pub fn project(&self) -> String {
        let c = self.cwd.trim_end_matches('/');
        if c.is_empty() {
            return "—".into();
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

/// Keeps line breaks, truncates to `max` chars and `max_lines` lines with "…".
pub fn clip(s: &str, max: usize, max_lines: usize) -> String {
    let mut out = String::new();
    for (i, line) in s.lines().enumerate() {
        if i >= max_lines {
            out.push_str("\n…");
            return out;
        }
        if i > 0 {
            out.push('\n');
        }
        for c in line.chars() {
            if out.chars().count() >= max {
                out.push('…');
                return out;
            }
            out.push(if c == '\t' { ' ' } else { c });
        }
    }
    out.trim_end().to_string()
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
    let mut rest = &s[19..];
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

/// User text that is injected context, not something the user typed (XML-ish tag prefixes).
pub fn is_injected(text: &str) -> bool {
    let t = text.trim_start();
    t.starts_with('<') || t.starts_with("# AGENTS.md instructions") || t.starts_with("Caveat: The messages below")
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
    }

    #[test]
    fn text_helpers() {
        assert_eq!(one_line("  a\n b   c ", 10), "a b c");
        assert_eq!(one_line("abcdef", 3), "abc…");
        assert!(is_injected("<system-reminder>x"));
        assert!(!is_injected("fix the bug"));
        assert_eq!(slash_command("<command-name>/model</command-name><command-args></command-args>").as_deref(), Some("/model"));
        let input = serde_json::json!({"command": ["bash", "-lc", "cargo build"]});
        assert_eq!(tool_arg("shell", &input, "/x"), "cargo build");
        let input = serde_json::json!({"file_path": "/home/u/p/src/main.rs"});
        assert_eq!(tool_arg("Edit", &input, "/home/u/p"), "src/main.rs");
    }
}
