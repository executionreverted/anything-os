//! The running turn as the shell follows it (the OS agent's turns and the composer's): which tool calls
//! are open, whether it ran any, and how long it may stay silent.
//! - A tool reports nothing while it runs (a build, a slow fetch, a sub-agent): while one is open the
//!   turn may stay silent for `TOOL_SILENCE`, otherwise for `SILENCE`, before the shell ends it.
//! - A turn that ran a tool may have changed something: a refusal later in it does not send the same
//!   prompt again (fallback.rs), and a turn that ends without words is not taken for a refusal.
//! - A turn the shell ends itself (a timeout, a refusal) is cancelled and its request kept as
//!   abandoned: its late reply is ignored, and the next prompt waits until it ended (at most `DRAIN`),
//!   so two turns never run in one session at once.
use serde_json::Value;
use std::collections::HashSet;
use std::time::{Duration, Instant};

/// Silence that ends a turn while no tool runs.
pub(crate) const SILENCE: Duration = Duration::from_secs(90);
/// Silence allowed while a tool call runs.
pub(crate) const TOOL_SILENCE: Duration = Duration::from_secs(600);
/// How long a cancelled turn may take to end before the next prompt goes out anyway.
pub(crate) const DRAIN: Duration = Duration::from_secs(15);

#[derive(Default, Debug)]
pub(crate) struct Live {
    /// Tool calls started and not reported finished.
    open: HashSet<String>,
    /// The turn ran a tool call (it may have changed something).
    pub acted: bool,
}

impl Live {
    /// A prompt goes out.
    pub fn begin(&mut self) {
        *self = Self::default();
    }

    /// A `session/update` of the turn.
    pub fn on_update(&mut self, u: &Value) {
        let kind = u["sessionUpdate"].as_str().unwrap_or("");
        if kind != "tool_call" && kind != "tool_call_update" {
            return;
        }
        self.acted = true;
        let Some(id) = u["toolCallId"].as_str() else { return };
        match u["status"].as_str() {
            Some("completed") | Some("failed") => {
                self.open.remove(id);
            }
            Some(_) => {
                self.open.insert(id.to_string());
            }
            // A new call without a status is pending; an update without one only carries output.
            None if kind == "tool_call" => {
                self.open.insert(id.to_string());
            }
            None => {}
        }
    }

    /// A tool call runs now.
    pub fn tool_running(&self) -> bool {
        !self.open.is_empty()
    }

    /// How long the turn may stay silent now.
    pub fn silence_limit(&self) -> Duration {
        if self.tool_running() { TOOL_SILENCE } else { SILENCE }
    }

    /// The turn ended (or broke off): nothing runs any more.
    pub fn end(&mut self) {
        self.open.clear();
    }
}

/// Is a cancelled turn (abandoned at `at`) still owed its end at `now`?
pub(crate) fn draining(at: Instant, now: Instant) -> bool {
    now.saturating_duration_since(at) < DRAIN
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_running_tool_extends_the_silence_until_it_ends() {
        let mut l = Live::default();
        assert_eq!(l.silence_limit(), SILENCE);
        assert!(!l.acted);
        l.on_update(&json!({ "sessionUpdate": "agent_message_chunk", "content": { "text": "hi" } }));
        assert!(!l.acted, "words are no action");
        l.on_update(&json!({ "sessionUpdate": "tool_call", "toolCallId": "a", "status": "pending", "title": "bash" }));
        assert!(l.acted && l.tool_running());
        assert_eq!(l.silence_limit(), TOOL_SILENCE);
        // Output while it runs changes nothing; its end does.
        l.on_update(&json!({ "sessionUpdate": "tool_call_update", "toolCallId": "a", "content": [] }));
        assert!(l.tool_running());
        l.on_update(&json!({ "sessionUpdate": "tool_call_update", "toolCallId": "a", "status": "completed" }));
        assert!(!l.tool_running());
        assert_eq!(l.silence_limit(), SILENCE);
        // A call first seen running, and one without a status, are open; a failed one is not.
        l.on_update(&json!({ "sessionUpdate": "tool_call_update", "toolCallId": "b", "status": "in_progress" }));
        l.on_update(&json!({ "sessionUpdate": "tool_call", "toolCallId": "c" }));
        l.on_update(&json!({ "sessionUpdate": "tool_call_update", "toolCallId": "b", "status": "failed" }));
        assert!(l.tool_running());
        l.end();
        assert!(!l.tool_running() && l.acted);
        l.begin();
        assert!(!l.acted);
    }

    #[test]
    fn a_cancelled_turn_is_waited_for_a_while() {
        let t = Instant::now();
        assert!(draining(t, t + Duration::from_secs(3)));
        assert!(!draining(t, t + DRAIN));
    }
}
