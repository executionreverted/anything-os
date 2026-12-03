//! The agent offline state: the harness runs but its provider refuses (free usage limit, no balance,
//! a bad key). The refusal reaches the shell as a session/prompt error, as a turn that ends with
//! nothing, or not at all (the harness retries in silence): then OpenCode's log tells
//! (`~/.local/share/opencode/log`, `level=ERROR ... session.id=<id> ... error.error="..."`).
//! Offline, the bar's agent module reads OFFLINE: QUOTA (red), the caption carries the reason and the
//! Island offers SWITCH MODEL (the bar's model list) and RETRY (the last prompt again). A new message
//! from the user is a retry too.
use crate::island::{Choice, ChoiceAction, Choices};
use crate::{i18n, AgentState, PromptKind, Shell};
use serde_json::json;
use std::io::{Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// A turn silent this long gets its harness log checked for a refusal.
pub(crate) const SILENT: Duration = Duration::from_secs(45);
/// While it stays silent, the log is checked again this often.
const RECHECK: Duration = Duration::from_secs(5);
/// The log is read from where it ended when the turn started, at most this much.
const LOG_MAX: u64 = 2 << 20;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Cause {
    Quota,
    Balance,
    Auth,
}

impl Cause {
    /// The bar's short word ("QUOTA").
    pub fn word(self) -> &'static str {
        i18n::t(match self {
            Cause::Quota => "offline_quota",
            Cause::Balance => "offline_balance",
            Cause::Auth => "offline_auth",
        })
    }
}

#[derive(Clone, PartialEq, Debug)]
pub(crate) struct Offline {
    pub cause: Cause,
    /// The provider's own words, first sentence ("Free usage limit reached").
    pub detail: String,
}

/// Is this error text a provider refusal?
pub(crate) fn classify(text: &str) -> Option<Offline> {
    let t = text.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| t.contains(w));
    let cause = if has(&["insufficient balance", "insufficient credit", "credit balance", "payment required", "billing"]) {
        Cause::Balance
    } else if has(&["usage limit", "quota", "rate limit", "too many requests", "resource_exhausted"]) {
        Cause::Quota
    } else if has(&["unauthorized", "invalid api key", "invalid x-api-key", "authentication", "api key not", "missing api key", "401"]) {
        Cause::Auth
    } else {
        return None;
    };
    Some(Offline { cause, detail: first_sentence(text) })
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

/// The turn's view of the harness log: where it ended when the turn started, and the last check.
pub(crate) struct Watch {
    pub from: u64,
    checked: Option<Instant>,
}

impl Watch {
    pub fn new() -> Self {
        Self { from: 0, checked: None }
    }

    pub fn start(&mut self) {
        self.from = log_mark();
        self.checked = None;
    }
}

impl Offline {
    /// The Island's line: the provider's reason, the bar's model list and the last prompt again.
    fn choices(&self) -> Choices {
        let chip = |key: &'static str, cmd: &str, primary: bool| Choice { label: i18n::t(key).to_string(), action: ChoiceAction::Run(cmd.to_string()), primary };
        Choices {
            title: self.detail.clone(),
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

    /// The running turn has been silent for SILENT: if the provider refused it, it ends now.
    pub(crate) fn check_silent_turn(&mut self) -> bool {
        if self.state != AgentState::Thinking || self.last_activity.elapsed() < SILENT {
            return false;
        }
        match self.refusal_in_log() {
            Some(off) => {
                self.go_offline(off);
                true
            }
            None => false,
        }
    }

    /// A turn ended with no words: was it refused?
    pub(crate) fn check_empty_turn(&mut self) {
        self.watch.checked = None;
        if let Some(off) = self.refusal_in_log() {
            self.go_offline(off);
        }
    }

    /// The provider refused: the turn ends, the agent reads offline until a retry or a new message.
    pub(crate) fn go_offline(&mut self, off: Offline) {
        log::warn!("[agent] offline: {:?} ({})", off.cause, off.detail);
        if self.state == AgentState::Thinking {
            if let (Some(agent), Some(sid)) = (self.agent.as_mut(), self.session_id.clone()) {
                agent.notify("session/cancel", json!({ "sessionId": sid }));
            }
        }
        self.pending.retain(|_, p| !matches!(p, crate::Pending::Prompt));
        self.streaming = None;
        self.end_building();
        self.state = AgentState::Offline;
        self.show_caption(i18n::t("offline_title"), &off.detail, true, 0.0);
        self.island.choices = Some(off.choices());
        self.fx(crate::fx::Fx::Error, None);
        self.offline = Some(off);
    }

    /// Back online for another try: the next queued message goes out.
    fn back_online(&mut self) -> bool {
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

    /// `/retry`: the last prompt again.
    pub(crate) fn retry(&mut self) {
        let last = self.last_prompt.clone();
        if !self.back_online() {
            return;
        }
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
        assert_eq!(q, Offline { cause: Cause::Quota, detail: "Free usage limit reached".into() });
        let b = classify("AI_APICallError: Insufficient balance. Top up at https://opencode.ai/console").unwrap();
        assert_eq!(b.cause, Cause::Balance);
        assert_eq!(b.detail, "Insufficient balance");
        assert_eq!(classify("401 Unauthorized: invalid x-api-key").map(|o| o.cause), Some(Cause::Auth));
        assert_eq!(classify("AI_RetryError: Failed after 3 attempts. Last error: Free usage limit reached. x").map(|o| o.detail), Some("Free usage limit reached".into()));
        assert_eq!(classify("connection reset by peer"), None);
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
}
