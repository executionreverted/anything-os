//! Accounts, quotas and usage per harness. Where every number comes from:
//! - Claude Code: sign-in and plan from ~/.claude/.credentials.json (subscriptionType, rateLimitTier;
//!   the access token is read in-process only to ask Anthropic's OAuth usage endpoint for the 5-hour and
//!   weekly windows, sent to curl on stdin, never logged, never written); tokens per day from the
//!   `message.usage` of assistant records in projects/*.jsonl (one count per message id).
//! - Codex: sign-in from ~/.codex/auth.json existing (never read); the 5-hour and weekly windows from the
//!   newest `token_count` event's `rate_limits` in the rollouts; tokens per day from the growth of
//!   `total_token_usage` between `token_count` events.
//! - OpenCode and the OS agent: tokens and cost per day from opencode.db assistant messages
//!   (`tokens.*`, `cost`), split by whether the root session is one the OS shell opened; the OS agent's
//!   context window, session cost and last turn from $XDG_RUNTIME_DIR/os/agent-usage.json, which os-shell
//!   writes from the ACP `usage_update` notification and the prompt result's `usage` (the top bar shows the
//!   same numbers).
use crate::model::*;
use serde_json::Value;
use std::collections::BTreeMap;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

/// Days of history in the usage chart.
pub const DAYS: i64 = 14;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Tokens {
    /// Fresh input tokens (cache reads not included).
    pub input: u64,
    /// Output tokens, reasoning included.
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
}

impl Tokens {
    pub fn total(&self) -> u64 {
        self.input + self.output + self.cache_read + self.cache_write
    }

    pub fn add(&mut self, o: &Tokens) {
        self.input += o.input;
        self.output += o.output;
        self.cache_read += o.cache_read;
        self.cache_write += o.cache_write;
    }

    pub fn sub(&mut self, o: &Tokens) {
        self.input = self.input.saturating_sub(o.input);
        self.output = self.output.saturating_sub(o.output);
        self.cache_read = self.cache_read.saturating_sub(o.cache_read);
        self.cache_write = self.cache_write.saturating_sub(o.cache_write);
    }
}

/// Usage of one local day: tokens and the cost the harness recorded (0 where it records none).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Cost {
    pub tokens: Tokens,
    pub usd: f64,
}

impl Cost {
    pub fn add(&mut self, o: &Cost) {
        self.tokens.add(&o.tokens);
        self.usd += o.usd;
    }
}

/// Usage per local day number (days since the epoch in local time, `model::local(ms).5`).
pub type Days = BTreeMap<i64, Cost>;

pub fn add_day(days: &mut Days, ms: i64, c: &Cost) {
    days.entry(local(ms).5).or_default().add(c);
}

/// What a quota window measures.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum WinKind {
    FiveHour,
    Week,
    WeekOpus,
    WeekSonnet,
    /// Another window length, in minutes.
    Other(u32),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Window {
    pub kind: WinKind,
    /// Percent of the window used, 0..100.
    pub used: f32,
    pub resets_ms: Option<i64>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SignIn {
    Yes,
    /// An API key in the environment or secrets.env (no plan windows).
    ApiKey,
    No,
    /// The saved sign-in ran out; the harness refreshes it the next time it runs.
    Expired,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Limits {
    /// The harness has no plan windows (OpenCode, the OS agent).
    None,
    /// Not known yet or not available: an i18n key that says why.
    Unknown(&'static str),
    /// Measured at `at_ms`.
    Windows { list: Vec<Window>, at_ms: i64 },
}

/// The OS agent's live numbers, as the top bar shows them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LiveUsage {
    pub session: String,
    pub used: u64,
    pub size: u64,
    pub cost: Option<(f64, String)>,
    pub turn: Option<(u64, u64)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Account {
    pub harness: Harness,
    pub installed: bool,
    pub signin: SignIn,
    pub plan: Option<String>,
    pub limits: Limits,
    /// The last DAYS local days, oldest first, zero-filled: (day number, usage).
    pub days: Vec<(i64, Cost)>,
    /// The harness records cost (OpenCode); otherwise only tokens are shown.
    pub has_cost: bool,
    pub live: Option<LiveUsage>,
}

impl Account {
    pub fn today(&self) -> Cost {
        self.days.last().map(|d| d.1).unwrap_or_default()
    }

    pub fn period(&self) -> Cost {
        let mut c = Cost::default();
        for (_, d) in &self.days {
            c.add(d);
        }
        c
    }
}

/// The last DAYS days of `days` ending today, zero-filled.
pub fn window(days: &Days, today: i64) -> Vec<(i64, Cost)> {
    (today - DAYS + 1..=today).map(|d| (d, days.get(&d).copied().unwrap_or_default())).collect()
}

/// Compact token count, the same format as the top bar: 999, 12.4K, 340K, 1.2M.
pub fn tokens(n: u64) -> String {
    match n {
        0..=999 => n.to_string(),
        1_000..=99_999 => format!("{:.1}K", n as f64 / 1e3),
        100_000..=999_999 => format!("{}K", n / 1000),
        _ => format!("{:.1}M", n as f64 / 1e6),
    }
}

/// Money as the top bar shows it: "$0.04", other currencies as "0.04 EUR".
pub fn money(amount: f64, currency: &str) -> String {
    if currency == "USD" {
        format!("${amount:.2}")
    } else {
        format!("{amount:.2} {currency}")
    }
}

// ---------- Claude Code ----------

/// Sign-in state and plan from the credentials file. The token is not kept.
#[derive(Clone, Debug, PartialEq)]
pub struct ClaudeAuth {
    pub signin: SignIn,
    pub plan: Option<String>,
}

fn claude_credentials() -> Option<Value> {
    let text = std::fs::read_to_string(crate::claude::root().join(".credentials.json")).ok()?;
    let v: Value = serde_json::from_str(&text).ok()?;
    v.get("claudeAiOauth").cloned()
}

/// Names assigned in ~/.config/os/secrets.env (values are never read into anything kept).
fn secret_names() -> Vec<String> {
    let text = std::fs::read_to_string(home().join(".config/os/secrets.env")).unwrap_or_default();
    text.lines()
        .filter_map(|l| {
            let l = l.trim().trim_start_matches("export ").trim();
            let name = l.split('=').next()?.trim();
            (l.contains('=') && !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')).then(|| name.to_string())
        })
        .collect()
}

fn has_key(name: &str) -> bool {
    std::env::var_os(name).map_or(false, |v| !v.is_empty()) || secret_names().iter().any(|n| n == name)
}

/// "max" + "default_claude_max_20x" -> "MAX 20X".
pub fn claude_plan(subscription: Option<&str>, tier: Option<&str>) -> Option<String> {
    let sub = subscription.filter(|s| !s.is_empty())?.to_ascii_uppercase();
    let mult = tier.and_then(|t| t.rsplit('_').next()).filter(|m| m.ends_with('x') && m[..m.len() - 1].chars().all(|c| c.is_ascii_digit()) && m.len() > 1);
    Some(match mult {
        Some(m) => format!("{sub} {}", m.to_ascii_uppercase()),
        None => sub,
    })
}

pub fn claude_auth() -> ClaudeAuth {
    match claude_credentials() {
        Some(o) => {
            let expired = o.get("expiresAt").and_then(|e| e.as_i64()).map_or(false, |e| e < now_ms());
            ClaudeAuth {
                signin: if expired { SignIn::Expired } else { SignIn::Yes },
                plan: claude_plan(o.get("subscriptionType").and_then(|s| s.as_str()), o.get("rateLimitTier").and_then(|s| s.as_str())),
            }
        }
        None if has_key("ANTHROPIC_API_KEY") => ClaudeAuth { signin: SignIn::ApiKey, plan: None },
        None => ClaudeAuth { signin: SignIn::No, plan: None },
    }
}

/// Parses the OAuth usage endpoint's reply: {five_hour: {utilization, resets_at}, seven_day: {...}, ...}.
pub fn parse_claude_usage(v: &Value) -> Option<Vec<Window>> {
    let fields = [("five_hour", WinKind::FiveHour), ("seven_day", WinKind::Week), ("seven_day_opus", WinKind::WeekOpus), ("seven_day_sonnet", WinKind::WeekSonnet)];
    let mut out = Vec::new();
    for (k, kind) in fields {
        let Some(w) = v.get(k).filter(|w| w.is_object()) else { continue };
        let Some(used) = w.get("utilization").and_then(|u| u.as_f64()) else { continue };
        let resets_ms = w.get("resets_at").and_then(|r| r.as_str()).and_then(parse_iso_ms);
        out.push(Window { kind, used: used.clamp(0.0, 100.0) as f32, resets_ms });
    }
    (v.get("five_hour").is_some() || v.get("seven_day").is_some()).then_some(out)
}

/// Asks Anthropic for the plan windows. The token goes to curl on stdin (`-H @-`), so it never shows in
/// a process list; neither it nor the reply is logged. Blocking: call it off the UI thread.
pub fn claude_limits() -> Result<Vec<Window>, &'static str> {
    let creds = claude_credentials().ok_or("limits_signin")?;
    let token = creds.get("accessToken").and_then(|t| t.as_str()).filter(|t| !t.is_empty() && !t.chars().any(char::is_control)).ok_or("limits_signin")?;
    if creds.get("expiresAt").and_then(|e| e.as_i64()).map_or(false, |e| e < now_ms()) {
        return Err("limits_expired");
    }
    let mut child = Command::new("curl")
        .args(["-sS", "--max-time", "10", "-H", "@-", "-H", "Accept: application/json", "https://api.anthropic.com/api/oauth/usage"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "limits_offline")?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = write!(stdin, "Authorization: Bearer {token}\nanthropic-beta: oauth-2025-04-20\n");
    }
    let out = child.wait_with_output().map_err(|_| "limits_offline")?;
    if !out.status.success() {
        return Err("limits_offline");
    }
    let v: Value = serde_json::from_slice(&out.stdout).map_err(|_| "limits_unknown")?;
    if v.get("error").is_some() {
        log::warn!("[usage] claude usage endpoint refused the request");
        return Err("limits_denied");
    }
    parse_claude_usage(&v).ok_or("limits_unknown")
}

/// Usage of one Claude assistant record: (message id, tokens, recorded cost).
pub fn claude_record(v: &Value) -> Option<(Option<String>, Cost)> {
    let msg = v.get("message")?;
    let u = msg.get("usage")?;
    let n = |k: &str| u.get(k).and_then(|x| x.as_u64()).unwrap_or(0);
    let tokens = Tokens { input: n("input_tokens"), output: n("output_tokens"), cache_read: n("cache_read_input_tokens"), cache_write: n("cache_creation_input_tokens") };
    let usd = v.get("costUSD").and_then(|c| c.as_f64()).unwrap_or(0.0);
    Some((msg.get("id").and_then(|i| i.as_str()).map(str::to_string), Cost { tokens, usd }))
}

// ---------- Codex ----------

pub fn codex_signin() -> SignIn {
    if crate::codex::root().join("auth.json").is_file() {
        SignIn::Yes
    } else if has_key("OPENAI_API_KEY") || has_key("CODEX_API_KEY") {
        SignIn::ApiKey
    } else {
        SignIn::No
    }
}

/// `total_token_usage` of a token_count event as Tokens (OpenAI counts cached input inside input).
pub fn codex_total(info: &Value) -> Option<Tokens> {
    let t = info.get("total_token_usage")?;
    let n = |k: &str| t.get(k).and_then(|x| x.as_u64()).unwrap_or(0);
    let cached = n("cached_input_tokens");
    Some(Tokens { input: n("input_tokens").saturating_sub(cached), output: n("output_tokens"), cache_read: cached, cache_write: 0 })
}

fn codex_window(v: &Value, event_ms: i64) -> Option<Window> {
    let used = v.get("used_percent")?.as_f64()?;
    let minutes = v.get("window_minutes").and_then(|m| m.as_u64()).map(|m| m as u32);
    let resets_ms = v
        .get("resets_at")
        .and_then(|r| r.as_i64())
        .map(|s| if s > 100_000_000_000 { s } else { s * 1000 })
        .or_else(|| v.get("resets_in_seconds").and_then(|r| r.as_i64()).map(|s| event_ms + s * 1000));
    let kind = match minutes {
        Some(m) if (240..=360).contains(&m) => WinKind::FiveHour,
        Some(m) if (9000..=11000).contains(&m) => WinKind::Week,
        Some(m) => WinKind::Other(m),
        None => WinKind::Other(0),
    };
    Some(Window { kind, used: used.clamp(0.0, 100.0) as f32, resets_ms })
}

/// The windows and plan of a token_count event's `rate_limits`.
pub fn codex_limits(rl: &Value, event_ms: i64) -> (Vec<Window>, Option<String>) {
    let list = ["primary", "secondary"].iter().filter_map(|k| rl.get(*k).and_then(|w| codex_window(w, event_ms))).collect();
    let plan = rl.get("plan_type").and_then(|p| p.as_str()).filter(|p| !p.is_empty()).map(|p| p.to_ascii_uppercase());
    (list, plan)
}

// ---------- OS agent ----------

pub fn usage_file() -> PathBuf {
    let rt = std::env::var_os("XDG_RUNTIME_DIR").filter(|v| !v.is_empty()).map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    rt.join("os/agent-usage.json")
}

/// The OS agent's live usage as os-shell last wrote it.
pub fn os_live() -> Option<LiveUsage> {
    let v: Value = serde_json::from_str(&std::fs::read_to_string(usage_file()).ok()?).ok()?;
    let n = |k: &str| v.get(k).and_then(|x| x.as_u64());
    Some(LiveUsage {
        session: v.get("session").and_then(|s| s.as_str()).unwrap_or("").to_string(),
        used: n("used").unwrap_or(0),
        size: n("size").unwrap_or(0),
        cost: v.get("cost").and_then(|c| c.as_f64()).map(|c| (c, v.get("currency").and_then(|c| c.as_str()).unwrap_or("USD").to_string())),
        turn: n("turn_in").zip(n("turn_out")),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn plan_names() {
        assert_eq!(claude_plan(Some("max"), Some("default_claude_max_20x")).as_deref(), Some("MAX 20X"));
        assert_eq!(claude_plan(Some("pro"), Some("default_claude_ai")).as_deref(), Some("PRO"));
        assert_eq!(claude_plan(None, Some("x")), None);
    }

    #[test]
    fn claude_usage_reply() {
        let v = json!({"five_hour": {"utilization": 42.0, "resets_at": "2026-12-03T18:00:00Z"}, "seven_day": {"utilization": 7.5, "resets_at": null}, "seven_day_opus": null});
        let w = parse_claude_usage(&v).unwrap();
        assert_eq!(w.len(), 2);
        assert_eq!(w[0].kind, WinKind::FiveHour);
        assert_eq!(w[0].used, 42.0);
        assert_eq!(w[0].resets_ms, parse_iso_ms("2026-12-03T18:00:00Z"));
        assert_eq!(w[1].resets_ms, None);
        assert!(parse_claude_usage(&json!({"error": {"type": "x"}})).is_none());
    }

    #[test]
    fn codex_rate_limits() {
        let rl = json!({"primary": {"used_percent": 12.5, "window_minutes": 300, "resets_in_seconds": 600}, "secondary": {"used_percent": 3.0, "window_minutes": 10080, "resets_at": 1796300000}, "plan_type": "plus"});
        let (w, plan) = codex_limits(&rl, 1_000_000);
        assert_eq!(plan.as_deref(), Some("PLUS"));
        assert_eq!(w[0], Window { kind: WinKind::FiveHour, used: 12.5, resets_ms: Some(1_600_000) });
        assert_eq!(w[1].kind, WinKind::Week);
        assert_eq!(w[1].resets_ms, Some(1_796_300_000_000));
    }

    #[test]
    fn formats_match_the_bar() {
        assert_eq!(tokens(999), "999");
        assert_eq!(tokens(12_400), "12.4K");
        assert_eq!(tokens(340_000), "340K");
        assert_eq!(tokens(1_200_000), "1.2M");
        assert_eq!(money(0.04, "USD"), "$0.04");
        assert_eq!(money(1.5, "EUR"), "1.50 EUR");
    }

    #[test]
    fn window_is_zero_filled() {
        let mut d = Days::new();
        d.insert(100, Cost { tokens: Tokens { input: 5, ..Default::default() }, usd: 0.0 });
        let w = window(&d, 101);
        assert_eq!(w.len(), DAYS as usize);
        assert_eq!(w.last().unwrap().0, 101);
        assert_eq!(w[w.len() - 2].1.tokens.input, 5);
    }
}
