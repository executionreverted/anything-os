//! The composer (docs/workspaces.md 2.5, 9.3): workspace tiles are composed in a second, restricted
//! ACP process, never in the user's session, so user prompts never wait behind a compose.
//! - Started lazily on the first compose, stopped after 15 min idle: `opencode acp` with
//!   `OPENCODE_CONFIG=/etc/os/workspaces/composer.opencode.json`, `OS_MCP_PROFILE=composer`, cwd
//!   `~/.local/state/os/workspaces/composer-cwd` (empty).
//! - One ACP session per compose; the agent `ws-web` or `ws-local` is chosen as the session mode when the
//!   harness offers it. Turn timeout 3 min (then `session/cancel`, counted as a failure).
//! - Compose requests are queued (one per workspace); dequeue waits 30 s while the dock input is open or
//!   holds text. At dequeue `os-ws prompt compose` builds the prompt (exit 3: dropped); at turn end
//!   `os-ws mark-composed --by-shell --stop <stopReason>` runs.
//! - Permission requests are refused: composer turns are unattended. Replies make no chat bubble; they go
//!   to the activity history, and the closing sentence (unless NOOP) to a short notice.
use crate::acp;
use crate::workspaces::{os_ws, Done, NoticeKind};
use crate::{i18n, Shell};
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::time::{Duration, Instant};

const TURN_TIMEOUT: Duration = Duration::from_secs(180);
const IDLE_STOP: Duration = Duration::from_secs(15 * 60);
const BUSY_RETRY: Duration = Duration::from_secs(30);

fn command() -> String {
    std::env::var("OS_COMPOSER_CMD").ok().filter(|c| !c.trim().is_empty()).unwrap_or_else(|| "opencode acp".into())
}

fn config() -> PathBuf {
    std::env::var_os("OS_COMPOSER_CONFIG").filter(|p| !p.is_empty()).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/etc/os/workspaces/composer.opencode.json"))
}

fn cwd() -> PathBuf {
    os_wsfiles::state_dir().join("composer-cwd")
}

/// The OS tools for the composer: os-mcp in its composer profile.
fn mcp_servers() -> Value {
    let mut servers = crate::mcp_servers();
    if let Some(list) = servers.as_array_mut() {
        for s in list {
            if let Some(env) = s["env"].as_array_mut() {
                env.push(json!({ "name": "OS_MCP_PROFILE", "value": "composer" }));
            }
        }
    }
    servers
}

/// A stop reason as os-ws accepts it (`[A-Za-z0-9_.:-]`, ≤ 64).
pub fn stop_token(s: &str) -> String {
    if !s.is_empty() && s.len() <= 64 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"_.:-".contains(&b)) {
        s.to_string()
    } else {
        "unknown".into()
    }
}

/// The closing sentence: one line, at most 160 characters; None for NOOP or nothing.
pub fn closing_sentence(reply: &str) -> Option<String> {
    let line = reply.replace("**", "").split_whitespace().collect::<Vec<_>>().join(" ");
    if line.is_empty() || line.trim_matches(|c: char| !c.is_alphanumeric()) == "NOOP" {
        return None;
    }
    Some(if line.chars().count() > 160 { format!("{}…", line.chars().take(159).collect::<String>()) } else { line })
}

struct Job {
    ws: String,
    reason: String,
    not_before: Instant,
}

#[derive(PartialEq)]
enum Phase {
    /// `os-ws prompt compose` is running.
    Preparing,
    /// The ACP process or session is starting.
    Starting,
    Running,
}

struct Turn {
    ws: String,
    phase: Phase,
    prompt: String,
    web: bool,
    session: Option<String>,
    since: Instant,
    reply: String,
    tools: usize,
}

enum Req {
    Initialize,
    NewSession,
    SetMode,
    Prompt,
}

pub struct Composer {
    client: Option<acp::Client>,
    ready: bool,
    pending: HashMap<u64, Req>,
    queue: VecDeque<Job>,
    turn: Option<Turn>,
    last_used: Instant,
}

impl Composer {
    pub fn new() -> Self {
        Self { client: None, ready: false, pending: HashMap::new(), queue: VecDeque::new(), turn: None, last_used: Instant::now() }
    }

    /// Queues a compose (one per workspace; a running one for it is not repeated).
    pub fn enqueue(&mut self, ws: &str, reason: &str) {
        if self.busy_with(ws) || self.queue.iter().any(|j| j.ws == ws) {
            return;
        }
        self.queue.push_back(Job { ws: ws.to_string(), reason: reason.to_string(), not_before: Instant::now() });
    }

    pub fn busy_with(&self, ws: &str) -> bool {
        self.turn.as_ref().map_or(false, |t| t.ws == ws)
    }

    fn request(&mut self, method: &str, params: Value, kind: Req) {
        if let Some(c) = self.client.as_mut() {
            let id = c.request(method, params);
            self.pending.insert(id, kind);
        }
    }
}

impl Shell {
    /// Dequeues, starts and supervises composer turns. True when something visible changed.
    pub(crate) fn tick_composer(&mut self, input_busy: bool) -> bool {
        let mut changed = self.poll_composer();
        let now = Instant::now();
        let c = &mut self.composer;
        if c.turn.is_none() {
            if let Some(job) = c.queue.front_mut().filter(|j| j.not_before <= now) {
                if input_busy {
                    job.not_before = now + BUSY_RETRY;
                } else if let Some(job) = c.queue.pop_front() {
                    c.turn = Some(Turn { ws: job.ws.clone(), phase: Phase::Preparing, prompt: String::new(), web: false, session: None, since: now, reply: String::new(), tools: 0 });
                    let tx = self.ws.done_tx.clone();
                    let lang = if i18n::lang() == i18n::Lang::Tr { "tr" } else { "en" };
                    std::thread::spawn(move || {
                        let (code, prompt) = os_ws(&["prompt", "compose", &job.ws, "--reason", &job.reason, "--lang", lang]);
                        let web = code == 0
                            && serde_json::from_str::<Value>(&os_ws(&["--json", "show", &job.ws]).1).ok().and_then(|v| v["web"].as_bool()).unwrap_or(false);
                        let _ = tx.send(Done::Prompt { ws: job.ws, code, prompt, web });
                    });
                    changed = true;
                }
            }
        }
        let c = &mut self.composer;
        if c.turn.as_ref().map_or(false, |t| t.phase != Phase::Preparing && t.since.elapsed() > TURN_TIMEOUT) {
            if let (Some(client), Some(sid)) = (c.client.as_mut(), c.turn.as_ref().and_then(|t| t.session.clone())) {
                client.notify("session/cancel", json!({ "sessionId": sid }));
            }
            self.finish_turn("timeout");
            changed = true;
        }
        let c = &mut self.composer;
        if c.turn.is_none() && c.client.is_some() && c.last_used.elapsed() > IDLE_STOP {
            log::info!("[composer] idle: stopped");
            c.client = None;
            c.ready = false;
            c.pending.clear();
        }
        changed
    }

    /// `os-ws prompt compose` finished.
    pub(crate) fn composer_prompt(&mut self, ws: String, code: i32, prompt: String, web: bool) {
        let c = &mut self.composer;
        let Some(turn) = c.turn.as_mut().filter(|t| t.ws == ws && t.phase == Phase::Preparing) else { return };
        if code != 0 || prompt.trim().is_empty() {
            log::info!("[composer] {ws}: nothing to compose (os-ws exit {code})");
            c.turn = None;
            return;
        }
        turn.prompt = prompt;
        turn.web = web;
        turn.phase = Phase::Starting;
        turn.since = Instant::now();
        self.ws.pending.insert(ws);
        if self.composer.client.is_none() && !self.start_composer() {
            self.finish_turn("composer_config");
            return;
        }
        if self.composer.ready {
            self.composer_new_session();
        }
    }

    fn start_composer(&mut self) -> bool {
        let config = config();
        if !config.is_file() {
            log::warn!("[composer] {} is missing", config.display());
            return false;
        }
        let dir = cwd();
        let _ = std::fs::create_dir_all(&dir);
        let env = [("OPENCODE_CONFIG", config.to_string_lossy().into_owned()), ("OS_MCP_PROFILE", "composer".to_string())];
        match acp::Client::spawn(&command(), &env, Some(&dir)) {
            Ok(client) => {
                let c = &mut self.composer;
                c.client = Some(client);
                c.ready = false;
                c.pending.clear();
                c.request(
                    "initialize",
                    json!({ "protocolVersion": 1, "clientCapabilities": { "fs": { "readTextFile": false, "writeTextFile": false }, "terminal": false } }),
                    Req::Initialize,
                );
                log::info!("[composer] started");
                true
            }
            Err(e) => {
                log::warn!("[composer] start failed: {e}");
                false
            }
        }
    }

    fn composer_new_session(&mut self) {
        let params = json!({ "cwd": cwd().to_string_lossy(), "mcpServers": mcp_servers() });
        self.composer.request("session/new", params, Req::NewSession);
    }

    fn composer_send_prompt(&mut self) {
        let c = &mut self.composer;
        let Some(turn) = c.turn.as_mut() else { return };
        let Some(sid) = turn.session.clone() else { return };
        turn.phase = Phase::Running;
        turn.since = Instant::now();
        let text = std::mem::take(&mut turn.prompt);
        c.request("session/prompt", json!({ "sessionId": sid, "prompt": [{ "type": "text", "text": text }] }), Req::Prompt);
    }

    /// Ends the current turn: bookkeeping in os-ws, the activity history and the closing sentence.
    fn finish_turn(&mut self, stop: &str) {
        let Some(turn) = self.composer.turn.take() else { return };
        self.composer.pending.retain(|_, r| matches!(r, Req::Initialize));
        self.composer.last_used = Instant::now();
        self.ws.pending.remove(&turn.ws);
        let stop = stop_token(stop);
        log::info!("[composer] {} done: {stop}, {} tool call(s)", turn.ws, turn.tools);
        let ok = stop == "end_turn";
        let sentence = closing_sentence(&turn.reply);
        let text = match (&sentence, ok) {
            (Some(s), true) => s.clone(),
            (None, true) => i18n::t("ws_no_change").to_string(),
            (_, false) => i18n::tf("ws_turn_failed", &stop),
        };
        self.ws.record(&turn.ws, text, turn.tools);
        if let (Some(s), true) = (sentence, ok) {
            self.ws.notify(NoticeKind::Said(s), Some(turn.ws.clone()), Some(4.0));
        }
        let tx = self.ws.done_tx.clone();
        let ws = turn.ws;
        std::thread::spawn(move || {
            os_ws(&["mark-composed", &ws, "--by-shell", "--stop", &stop]);
            let failures = serde_json::from_str::<Value>(&os_ws(&["--json", "show", &ws]).1).ok().and_then(|v| v["failures_today"].as_u64()).unwrap_or(0);
            let _ = tx.send(Done::Marked { ws, failures });
        });
    }

    /// Drains the composer's ACP events. True when any arrived.
    fn poll_composer(&mut self) -> bool {
        let mut any = false;
        loop {
            let Some(event) = self.composer.client.as_ref().and_then(|c| c.try_recv()) else { break };
            any = true;
            match event {
                acp::Event::Response { id, result, error } => {
                    let Some(kind) = self.composer.pending.remove(&id) else { continue };
                    self.on_composer_response(kind, result.unwrap_or(Value::Null), error);
                }
                acp::Event::Notification { method, params } => {
                    let ours = self.composer.turn.as_ref().and_then(|t| t.session.as_deref()) == params["sessionId"].as_str();
                    if method != "session/update" || !ours {
                        continue;
                    }
                    let u = &params["update"];
                    if let Some(turn) = self.composer.turn.as_mut() {
                        match u["sessionUpdate"].as_str().unwrap_or("") {
                            "agent_message_chunk" => turn.reply.push_str(u["content"]["text"].as_str().unwrap_or("")),
                            "tool_call" => turn.tools += 1,
                            _ => {}
                        }
                    }
                }
                acp::Event::Request { id, method, .. } => {
                    let reply = if method == "session/request_permission" {
                        log::info!("[composer] permission request refused");
                        json!({ "outcome": { "outcome": "cancelled" } })
                    } else {
                        Value::Null
                    };
                    if let Some(c) = self.composer.client.as_mut() {
                        c.respond(id, reply);
                    }
                }
                acp::Event::Exited => {
                    log::warn!("[composer] process exited");
                    let c = &mut self.composer;
                    c.client = None;
                    c.ready = false;
                    c.pending.clear();
                    if c.turn.as_ref().map_or(false, |t| t.phase != Phase::Preparing) {
                        self.finish_turn("exited");
                    }
                    break;
                }
            }
        }
        any
    }

    fn on_composer_response(&mut self, kind: Req, result: Value, error: Option<Value>) {
        if let Some(e) = error {
            log::warn!("[composer] error: {}", e["message"].as_str().unwrap_or("unknown"));
            if !matches!(kind, Req::SetMode) {
                self.finish_turn("error");
                return;
            }
        }
        match kind {
            Req::Initialize => {
                self.composer.ready = true;
                if self.composer.turn.as_ref().map_or(false, |t| t.phase == Phase::Starting) {
                    self.composer_new_session();
                }
            }
            Req::NewSession => {
                let Some(turn) = self.composer.turn.as_mut() else { return };
                turn.session = result["sessionId"].as_str().map(String::from);
                let mode = if turn.web { "ws-web" } else { "ws-local" };
                let offered = result["modes"]["availableModes"].as_array().map_or(false, |m| m.iter().any(|x| x["id"].as_str() == Some(mode)));
                match turn.session.clone() {
                    Some(sid) if offered => self.composer.request("session/set_mode", json!({ "sessionId": sid, "modeId": mode }), Req::SetMode),
                    Some(_) => {
                        log::info!("[composer] agent {mode} is not offered; default composer agent");
                        self.composer_send_prompt();
                    }
                    None => self.finish_turn("error"),
                }
            }
            Req::SetMode => self.composer_send_prompt(),
            Req::Prompt => {
                let stop = result["stopReason"].as_str().unwrap_or("unknown").to_string();
                self.finish_turn(&stop);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stop_tokens() {
        assert_eq!(stop_token("end_turn"), "end_turn");
        assert_eq!(stop_token("max_tokens"), "max_tokens");
        assert_eq!(stop_token("a b"), "unknown");
        assert_eq!(stop_token(""), "unknown");
        assert_eq!(stop_token("--stop;rm"), "unknown");
    }

    #[test]
    fn closing_sentences() {
        assert_eq!(closing_sentence("NOOP"), None);
        assert_eq!(closing_sentence(" NOOP.\n"), None);
        assert_eq!(closing_sentence(""), None);
        assert_eq!(closing_sentence("Updated the **todo** tile.\n"), Some("Updated the todo tile.".into()));
        assert_eq!(closing_sentence(&"x".repeat(300)).map(|s| s.chars().count()), Some(160));
    }

    #[test]
    fn queue_dedups_by_workspace() {
        let mut c = Composer::new();
        c.enqueue("work", "entry");
        c.enqueue("work", "refresh");
        c.enqueue("fun", "background");
        assert_eq!(c.queue.iter().map(|j| (j.ws.as_str(), j.reason.as_str())).collect::<Vec<_>>(), vec![("work", "entry"), ("fun", "background")]);
    }
}
