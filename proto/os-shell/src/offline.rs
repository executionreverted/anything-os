//! The agent offline state: the harness runs but its provider refuses (free usage limit, no balance,
//! a bad key). The refusal reaches the shell as a session/prompt error, as a turn that ends with
//! nothing, or not at all (the harness retries in silence): then OpenCode's log tells
//! (`~/.local/share/opencode/log`, `level=ERROR ... session.id=<id> ... error.error="..."`).
//! A refusal first goes to the provider fallback (fallback.rs): the next enabled provider takes the
//! same prompt. Only when every provider refused is the agent offline: the bar's agent module reads
//! OFFLINE: QUOTA (red), its dropdown lists each provider tried and why, the caption carries the reason
//! and the Island offers SWITCH MODEL (the bar's model list) and RETRY (the last prompt again). A new
//! message from the user is a retry too.
use crate::island::{Choice, ChoiceAction, Choices};
use crate::{i18n, AgentState, PromptKind, Shell};
use std::io::{Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// A turn silent this long gets its harness log checked for a refusal. OpenCode keeps retrying a 429
/// with backoff and says nothing over ACP, while its log has the refusal from the first attempt on;
/// short, so the fallback (fallback.rs) takes over within seconds.
pub(crate) const SILENT: Duration = Duration::from_secs(12);
/// While it stays silent, the log is checked again this often.
pub(crate) const RECHECK: Duration = Duration::from_secs(5);
/// The log is read from where it ended when the turn started, at most this much.
const LOG_MAX: u64 = 2 << 20;
/// While the turn is heard from, where the log ends is looked up at most this often.
const MARK_EVERY: Duration = Duration::from_secs(1);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Cause {
    /// A usage limit (a free tier's, a plan's) is spent.
    Quota,
    /// Too many requests right now: the provider asks to wait.
    RateLimit,
    Balance,
    Auth,
    /// The provider does not know the model (renamed, withdrawn, not on this plan).
    NotFound,
    /// The provider could not be reached at all.
    Network,
    /// The provider's servers failed (5xx, overloaded).
    Server,
}

pub(crate) const CAUSES: [Cause; 7] = [Cause::Quota, Cause::RateLimit, Cause::Balance, Cause::Auth, Cause::NotFound, Cause::Network, Cause::Server];

impl Cause {
    /// The bar's short word ("QUOTA").
    pub fn word(self) -> &'static str {
        i18n::t(match self {
            Cause::Quota => "offline_quota",
            Cause::RateLimit => "offline_rate",
            Cause::Balance => "offline_balance",
            Cause::Auth => "offline_auth",
            Cause::NotFound => "offline_not_found",
            Cause::Network => "offline_network",
            Cause::Server => "offline_server",
        })
    }

    /// The name kept in the shell's provider state file.
    pub fn id(self) -> &'static str {
        match self {
            Cause::Quota => "quota",
            Cause::RateLimit => "rate_limit",
            Cause::Balance => "balance",
            Cause::Auth => "auth",
            Cause::NotFound => "not_found",
            Cause::Network => "network",
            Cause::Server => "server",
        }
    }

    pub fn from_id(id: &str) -> Option<Cause> {
        CAUSES.into_iter().find(|c| c.id() == id)
    }
}

#[derive(Clone, PartialEq, Debug)]
pub(crate) struct Offline {
    pub cause: Cause,
    /// The provider's own words, first sentence ("Free usage limit reached").
    pub detail: String,
    /// When the provider says its limit resets ("try again in 2h", "retry after 60").
    pub reset: Option<Duration>,
    /// Every provider the fallback tried for this turn (fallback.rs), shown by the bar's agent dropdown.
    pub tried: Vec<crate::fallback::Tried>,
}

/// Is this error text a provider refusal?
pub(crate) fn classify(text: &str) -> Option<Offline> {
    let t = text.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| t.contains(w));
    let cause = if has(&["insufficient balance", "insufficient credit", "credit balance", "payment required", "billing"]) {
        Cause::Balance
    } else if has(&["usage limit", "quota", "limit is used up", "resource_exhausted"]) {
        Cause::Quota
    } else if has(&["rate limit", "rate_limit", "too many requests", "429"]) {
        Cause::RateLimit
    } else if has(&["unauthorized", "invalid api key", "invalid x-api-key", "authentication", "api key not", "missing api key", "401", "token expired", "not logged in"]) {
        Cause::Auth
    } else if has(&["model not found", "unknown model", "no such model", "model_not_found", "does not exist", "is not available for", "not a valid model"]) {
        Cause::NotFound
    } else if has(&["econnrefused", "econnreset", "enotfound", "eai_again", "etimedout", "cannot connect to api", "network is unreachable", "fetch failed", "unable to connect"]) {
        Cause::Network
    } else if has(&["internal server error", "bad gateway", "service unavailable", "gateway timeout", "overloaded", "server error"]) {
        Cause::Server
    } else {
        return None;
    };
    Some(Offline { cause, detail: first_sentence(text), reset: reset_after(&t), tried: Vec::new() })
}

/// How long until a limit resets, when the (lowercase) error says so: "try again in 1h 20m",
/// "retry after 60" (seconds), "resets in 45 minutes", "resets at 2026-12-04T00:00:00Z". At most a day.
pub(crate) fn reset_after(t: &str) -> Option<Duration> {
    const DAY: u64 = 86_400;
    for anchor in ["reset at ", "resets at "] {
        if let Some((_, rest)) = t.split_once(anchor) {
            let stamp = rest.split_whitespace().next().unwrap_or("").trim_end_matches(['.', ',', ')']);
            if let Ok(at) = chrono::DateTime::parse_from_rfc3339(&stamp.to_uppercase()) {
                let secs = (at.timestamp() - chrono::Utc::now().timestamp()).max(0) as u64;
                return Some(Duration::from_secs(secs.min(DAY)));
            }
        }
    }
    let anchors = ["try again in ", "retry after ", "retry-after: ", "retry in ", "resets in ", "reset in ", "reset after "];
    let rest = anchors.iter().find_map(|a| t.split_once(a).map(|(_, r)| r))?;
    // Numbers each followed by a unit ("1h 20m", "37m12s", "45 minutes"); a bare number is seconds.
    let mut secs = 0u64;
    let mut found = false;
    let mut chars = rest.chars().peekable();
    loop {
        while chars.peek().map_or(false, |c| *c == ' ' || *c == ',') {
            chars.next();
        }
        let mut num = String::new();
        while let Some(c) = chars.peek().copied().filter(|c| c.is_ascii_digit() || *c == '.') {
            num.push(c);
            chars.next();
        }
        let Ok(n) = num.parse::<f64>() else { break };
        while chars.peek() == Some(&' ') {
            chars.next();
        }
        let mut unit = String::new();
        while let Some(c) = chars.peek().copied().filter(|c| c.is_ascii_alphabetic()) {
            unit.push(c);
            chars.next();
        }
        let scale = match unit.as_str() {
            "d" | "day" | "days" => 86_400.0,
            "h" | "hr" | "hrs" | "hour" | "hours" => 3600.0,
            "m" | "min" | "mins" | "minute" | "minutes" => 60.0,
            "" | "s" | "sec" | "secs" | "second" | "seconds" => 1.0,
            "ms" => 0.001,
            _ => break,
        };
        secs += (n * scale).ceil() as u64;
        found = true;
        // Seconds end the span ("37m12s"); a larger unit may be followed by a smaller one ("1h 20m").
        if scale < 60.0 {
            break;
        }
    }
    found.then(|| Duration::from_secs(secs.min(DAY)))
}

/// The message without its error-class prefix, up to its first full stop.
fn first_sentence(text: &str) -> String {
    let mut s = text.trim();
    if let Some((head, rest)) = s.split_once(": ") {
        if !head.contains(' ') {
            s = rest;
        }
    }
    let s = s.strip_prefix("Failed after 3 attempts. Last error: ").unwrap_or(s);
    let end = s.find(". ").or_else(|| s.strip_suffix('.').map(str::len)).unwrap_or(s.len());
    s[..end].chars().take(80).collect()
}

/// The harness log OpenCode writes (its newest file).
fn log_file() -> Option<PathBuf> {
    let data = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).unwrap_or_else(|| crate::home_dir().join(".local/share"));
    std::fs::read_dir(data.join("opencode/log"))
        .ok()?
        .flatten()
        .filter(|e| e.path().extension().map_or(false, |x| x == "log"))
        .max_by_key(|e| e.metadata().and_then(|m| m.modified()).ok())
        .map(|e| e.path())
}

/// The length of the harness log now (a turn's reading starts there).
pub(crate) fn log_mark() -> u64 {
    log_file().and_then(|p| std::fs::metadata(p).ok()).map_or(0, |m| m.len())
}

/// The last refusal in the log lines after `from` that belongs to `session` (or names no session).
pub(crate) fn scan(text: &str, session: &str) -> Option<Offline> {
    text.lines()
        .filter(|l| l.contains("level=ERROR"))
        // A session's title comes from a side request (`small=true agent=title`) on a model of its own: its
        // failure (no paid balance) does not fail the turn and must not hide the turn's own refusal.
        .filter(|l| !l.contains(" small=true "))
        .filter(|l| match l.split_once("session.id=") {
            Some((_, rest)) => rest.split_whitespace().next() == Some(session),
            None => true,
        })
        .filter_map(|l| {
            let (_, err) = l.split_once("error.error=\"").or_else(|| l.split_once("error=\""))?;
            classify(err.split('"').next().unwrap_or(err))
        })
        .last()
}

/// A refusal of `session` in the harness log written since `from` (the composer's turns, composer.rs).
pub(crate) fn refusal_since(from: u64, session: &str) -> Option<Offline> {
    scan(&read_log(from)?, session)
}

fn read_log(from: u64) -> Option<String> {
    let mut f = std::fs::File::open(log_file()?).ok()?;
    let len = f.metadata().ok()?.len();
    // A rotated log is shorter than the mark: read it from the start.
    let from = if len < from { 0 } else { from.max(len.saturating_sub(LOG_MAX)) };
    f.seek(SeekFrom::Start(from)).ok()?;
    let mut text = String::new();
    f.take(LOG_MAX).read_to_string(&mut text).ok()?;
    Some(text)
}

/// The turn's view of the harness log: where it ended when the turn was last heard from, and the last
/// check. A refusal written before the turn went on (words, a tool call) was overcome by the harness's
/// own retry: only what comes after the last sign of life counts.
pub(crate) struct Watch {
    pub from: u64,
    checked: Option<Instant>,
    /// The turn was heard from since the mark was last moved.
    heard: bool,
    marked: Option<Instant>,
}

impl Watch {
    pub fn new() -> Self {
        Self { from: 0, checked: None, heard: false, marked: None }
    }

    pub fn start(&mut self) {
        self.from = log_mark();
        self.checked = None;
        self.heard = false;
        self.marked = Some(Instant::now());
    }

    /// The running turn sent something.
    pub fn heard(&mut self) {
        self.heard = true;
    }

    /// Moves the mark to where the log ends now when the turn was heard from (at most every MARK_EVERY).
    pub fn follow(&mut self, now: Instant) {
        self.follow_with(now, log_mark);
    }

    fn follow_with(&mut self, now: Instant, mark: impl FnOnce() -> u64) {
        if !self.heard || self.marked.is_some_and(|m| now.saturating_duration_since(m) < MARK_EVERY) {
            return;
        }
        self.from = mark();
        self.marked = Some(now);
        self.heard = false;
    }
}

impl Offline {
    /// The provider's words, or that every provider failed when the fallback went through several.
    pub fn title(&self) -> String {
        if self.tried.len() > 1 { i18n::t("offline_all_failed").to_string() } else { self.detail.clone() }
    }

    /// The Island's line: the provider's reason, the bar's model list and the last prompt again.
    fn choices(&self) -> Choices {
        let chip = |key: &'static str, cmd: &str, primary: bool| Choice { label: i18n::t(key).to_string(), action: ChoiceAction::Run(cmd.to_string()), primary };
        Choices {
            title: self.title(),
            items: vec![chip("choice_switch_model", "/agent-models", true), chip("retry", "/retry", false)],
            transient: false,
        }
    }
}

impl Shell {
    /// A refusal for the running turn in the harness log, read at most every RECHECK.
    fn refusal_in_log(&mut self) -> Option<Offline> {
        if self.watch.checked.map_or(false, |t| t.elapsed() < RECHECK) {
            return None;
        }
        self.watch.checked = Some(Instant::now());
        let sid = self.session_id.clone()?;
        scan(&read_log(self.watch.from)?, &sid)
    }

    /// The running turn has been silent for SILENT: if the provider refused it, it ends now. A running
    /// tool call is silent by itself and is not the provider (liveturn.rs).
    pub(crate) fn check_silent_turn(&mut self) -> bool {
        self.watch.follow(Instant::now());
        if self.state != AgentState::Thinking || self.last_activity.elapsed() < SILENT || self.live.tool_running() {
            return false;
        }
        match self.refusal_in_log() {
            Some(off) => {
                self.refused(off);
                true
            }
            None => false,
        }
    }

    /// A turn ended with no words: was it refused? One that ran tools did its work in them.
    pub(crate) fn check_empty_turn(&mut self) {
        if self.live.acted {
            return;
        }
        self.watch.checked = None;
        if let Some(off) = self.refusal_in_log() {
            self.refused(off);
        }
    }

    /// The provider refused: the turn ends, the agent reads offline until a retry or a new message.
    pub(crate) fn go_offline(&mut self, off: Offline) {
        log::warn!("[agent] offline: {:?} ({})", off.cause, off.detail);
        self.abandon_turn();
        self.state = AgentState::Offline;
        // The model-error modal (modelerr.rs) says why and offers what fits: another model, RETRY,
        // sign-in or billing; when the user is not there it waits in the Queue.
        let model = self.model_option().map(|o| o.current.clone()).unwrap_or_default();
        let task = self.last_prompt.as_ref().map_or(crate::fallback::Task::Chat, |(k, _)| crate::fallback::Task::of(*k));
        self.raise_model_error(task, &model, &off, None, None);
        self.offline = Some(off);
    }

    /// Back online for another try: the next queued message goes out.
    pub(crate) fn back_online(&mut self) -> bool {
        if self.offline.take().is_none() {
            return false;
        }
        if self.state == AgentState::Offline && self.agent.is_some() {
            self.state = AgentState::Idle;
        }
        self.island.choices = None;
        self.caption = None;
        true
    }

    /// `/retry`: the last prompt again, every provider gets a new chance at it.
    pub(crate) fn retry(&mut self) {
        let last = self.last_prompt.clone();
        if !self.back_online() {
            return;
        }
        self.fallback.new_chance();
        if let Some((kind, text)) = last {
            if !self.queue.iter().any(|(_, t)| *t == text) {
                self.queue.push_front((kind, text));
            }
        }
    }

    /// A new message from the user while offline is the retry.
    pub(crate) fn retry_with_new_message(&mut self) {
        self.back_online();
    }

    /// `/agent-models`: the bar's agent dropdown opens on the model list; the offer stays.
    pub(crate) fn open_model_list(&mut self) {
        self.bar_agent = Some(crate::topbar::AgentView::Models);
        if let Some(off) = &self.offline {
            self.island.choices = Some(off.choices());
        }
    }

    /// What the last prompt was (RETRY sends it again).
    pub(crate) fn remember_prompt(&mut self, kind: PromptKind, text: &str) {
        self.last_prompt = Some((kind, text.to_string()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refusals() {
        let q = classify("AI_APICallError: Free usage limit reached. Free models work in OpenCode (https://opencode.ai); subscribe").unwrap();
        assert_eq!(q, Offline { cause: Cause::Quota, detail: "Free usage limit reached".into(), reset: None, tried: Vec::new() });
        let b = classify("AI_APICallError: Insufficient balance. Top up at https://opencode.ai/console").unwrap();
        assert_eq!(b.cause, Cause::Balance);
        assert_eq!(b.detail, "Insufficient balance");
        assert_eq!(classify("401 Unauthorized: invalid x-api-key").map(|o| o.cause), Some(Cause::Auth));
        assert_eq!(classify("AI_RetryError: Failed after 3 attempts. Last error: Free usage limit reached. x").map(|o| o.detail), Some("Free usage limit reached".into()));
        assert_eq!(classify("connection reset by peer"), None);
        assert_eq!(classify("AI_APICallError: Service Unavailable").map(|o| o.cause), Some(Cause::Server));
        assert_eq!(classify("429 Too Many Requests: rate limit, try again in 37m12s.").and_then(|o| o.reset), Some(Duration::from_secs(37 * 60 + 12)));
    }

    #[test]
    fn reset_times() {
        let r = |t: &str| reset_after(t).map(|d| d.as_secs());
        assert_eq!(r("free usage limit reached. try again in 1h 20m"), Some(4800));
        assert_eq!(r("rate limited, retry after 60"), Some(60));
        assert_eq!(r("retry-after: 30 seconds"), Some(30));
        assert_eq!(r("quota resets in 45 minutes."), Some(2700));
        assert_eq!(r("try again in 2 days"), Some(86_400));
        assert_eq!(r("try again in a while"), None);
        assert_eq!(r("try again in 90 s and then"), Some(90));
        assert_eq!(r("free usage limit reached"), None);
        let later = (chrono::Utc::now() + chrono::Duration::minutes(90)).format("%Y-%m-%dT%H:%M:%SZ").to_string().to_lowercase();
        let secs = r(&format!("your quota resets at {later}.")).unwrap();
        assert!((5390..=5400).contains(&secs), "{secs}");
    }

    #[test]
    fn the_log_mark_follows_the_turn() {
        let t0 = Instant::now();
        let mut w = Watch::new();
        w.marked = Some(t0);
        w.from = 100;
        // Nothing heard: the mark stays where the turn started.
        w.follow_with(t0 + Duration::from_secs(5), || 900);
        assert_eq!(w.from, 100);
        // Heard from: a refusal before this point was retried away, so the log is read from here.
        w.heard();
        w.follow_with(t0 + Duration::from_secs(5), || 900);
        assert_eq!(w.from, 900);
        // Heard again within a second: looked up once that second is over.
        w.heard();
        w.follow_with(t0 + Duration::from_millis(5500), || 950);
        assert_eq!(w.from, 900);
        w.follow_with(t0 + Duration::from_secs(6), || 960);
        assert_eq!(w.from, 960);
    }

    #[test]
    fn log_lines_of_this_session() {
        let log = "\
timestamp=1 level=INFO message=ok session.id=ses_a
timestamp=2 level=ERROR message=\"stream error\" providerID=opencode session.id=ses_b error.error=\"AI_APICallError: Insufficient balance. Top up\"
timestamp=3 level=ERROR message=\"stream error\" providerID=opencode session.id=ses_a small=false error.error=\"AI_APICallError: Free usage limit reached. Free models\"
timestamp=4 level=ERROR message=process session.id=ses_a error=Aborted stack=undefined";
        assert_eq!(scan(log, "ses_a").map(|o| o.cause), Some(Cause::Quota));
        assert_eq!(scan(log, "ses_b").map(|o| o.cause), Some(Cause::Balance));
        assert_eq!(scan(log, "ses_c"), None);
    }

    /// The composer's turns on the VM (2026-12-04, ids and the account path redacted): its free model
    /// refused every compose while the title side request failed on balance, before or after it.
    #[test]
    fn the_composer_refusal_is_found_and_the_title_request_ignored() {
        let quota = "timestamp=2026-12-04T22:04:55.888Z level=ERROR run=r message=\"stream error\" providerID=opencode modelID=deepseek-v4.1-flash-free session.id=ses_X small=false agent=ws-local mode=all error.error=\"AI_APICallError: Free usage limit reached. Free models work in OpenCode (https://opencode.ai); subscribe to OpenCode Go to keep going: https://opencode.ai/go\"";
        let title = "timestamp=2026-12-04T22:04:55.896Z level=ERROR run=r message=\"stream error\" providerID=opencode modelID=gpt-5.4-nano session.id=ses_X small=true agent=title mode=primary error.error=\"AI_APICallError: This model is from OpenCode API, which is billed from your balance, not your Go subscription. Your balance is empty. Switch to an OpenCode Go model, or add balance: https://opencode.ai/console/wrk_REDACTED/billing?credits=1\"";
        for log in [format!("{quota}
{title}"), format!("{title}
{quota}")] {
            let off = scan(&log, "ses_X").expect("the refusal");
            assert_eq!((off.cause, off.detail.as_str()), (Cause::Quota, "Free usage limit reached"));
        }
        assert_eq!(scan(title, "ses_X"), None, "a failed title alone is no refusal");
    }
}
