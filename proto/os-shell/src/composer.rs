//! The composer (docs/workspaces.md 2.5, 9.3): workspace tiles are composed in a second, restricted
//! ACP process, never in the user's session, so user prompts never wait behind a compose.
//! - Started lazily on the first compose, stopped after 15 min idle: `opencode acp` with
//!   `OPENCODE_CONFIG=/etc/os/workspaces/composer.opencode.json`, `OS_MCP_PROFILE=composer`, cwd
//!   `~/.local/state/os/workspaces/composer-cwd` (empty).
//! - One ACP session per compose, set up through its config options before the prompt: the agent
//!   (`ws-web` or `ws-local`) as the mode, low effort, and the model the user picked for the OS agent.
//! - A turn is cancelled (and counted as a failure) after 3 min, after 60 s without any update while
//!   no tool call runs (a running tool reports nothing until it ends; liveturn.rs), or past its tool
//!   budget. A provider refusal (a spent free quota) is retried silently by the harness and
//!   never reaches ACP: after `offline::SILENT` without an update the harness log is read for the
//!   session (offline.rs, as for the user's turns); a refusal ends the turn at once and that provider
//!   rests for the composer alone (the user's turns may still be served by it).
//! - Compose requests are queued (one per workspace); dequeue waits 30 s while the dock input is open or
//!   holds text. At dequeue `os-ws prompt compose` builds the prompt (exit 3: dropped); at turn end
//!   `os-ws mark-composed --by-shell --stop <stopReason>` runs.
//! - Permission requests are refused: composer turns are unattended. Replies make no chat bubble; they go
//!   to the activity history, and the closing sentence (unless NOOP) to a short notice. A failed turn of
//!   the workspace on screen leaves one quiet notice with RETRY (os-ws then stops composing it by itself
//!   for the day); any turn's end, failed or not, clears the workspace's "preparing" state.
use crate::acp;
use crate::workspaces::{os_ws, Done, NoticeKind};
use crate::{i18n, Shell};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::time::{Duration, Instant};

const TURN_TIMEOUT: Duration = Duration::from_secs(180);
const STALL_TIMEOUT: Duration = Duration::from_secs(60);
/// Tool calls a compose may make (os-ws's prompt asks for fewer).
const TOOL_BUDGET: usize = 12;
const IDLE_STOP: Duration = Duration::from_secs(15 * 60);
const BUSY_RETRY: Duration = Duration::from_secs(30);
/// How long the failure notice stays (it is quiet: no sound, no focus).
const FAILED_NOTICE_SECS: f32 = 12.0;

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

/// The failure notice's reason for a stop that carries no words of the provider's.
pub fn failure_words(stop: &str) -> &'static str {
    i18n::t(match stop {
        "stalled" => "ws_why_stalled",
        "timeout" => "ws_why_timeout",
        "no_free_model" => "ws_why_no_model",
        _ => "ws_why_error",
    })
}

/// The closing sentence: one line, at most 160 characters; None for NOOP or nothing.
pub fn closing_sentence(reply: &str) -> Option<String> {
    let line = reply.replace("**", "").split_whitespace().collect::<Vec<_>>().join(" ");
    if line.is_empty() || line.trim_matches(|c: char| !c.is_alphanumeric()) == "NOOP" {
        return None;
    }
    Some(if line.chars().count() > 160 { format!("{}…", line.chars().take(159).collect::<String>()) } else { line })
}

/// The config options a compose session needs (id, value), in the order they are set: the OS agent's
/// model, then low effort (its values depend on the model), then the agent as the mode. Only values the harness offers and that differ from the
/// current ones; the agent is logged when it is missing (the default agent then composes).
fn session_setup(options: &[crate::settings::ConfigOption], web: bool, model: Option<&str>) -> Vec<(String, String)> {
    let agent = if web { "ws-web" } else { "ws-local" };
    let mut out = Vec::new();
    for (id, want) in [("model", model), ("effort", Some("low")), ("mode", Some(agent))] {
        let Some(want) = want else { continue };
        match options.iter().find(|o| o.id == id) {
            Some(o) if o.current == want => {}
            Some(o) if o.options.iter().any(|(v, _)| v == want) => out.push((id.to_string(), want.to_string())),
            _ if id == "mode" => log::info!("[composer] agent {agent} is not offered; default agent"),
            _ => {}
        }
    }
    out
}

struct Job {
    ws: String,
    reason: String,
    not_before: Instant,
    /// A compose sent again on the main agent's model after its own model refused (`fallback_model`):
    /// that model, and the refused model's name and words.
    fallback: Option<(String, Fallback)>,
}

/// What a compose that fell back to the main agent's model remembers of the refusal.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Fallback {
    pub from: String,
    pub why: String,
}

/// The model a refused compose tries once more on: the main agent's model, when it is another model,
/// the main agent is not offline (`main_ok`), its provider is not resting for the composer or the
/// fallback, and this compose did not fall back already. Once only, and only for this compose: the
/// composer's own rule (free models by default) stays, so a paid main model is not used by stealth,
/// and the notice says it was used.
pub(crate) fn fallback_model(refused: Option<&str>, main: Option<&str>, already: bool, main_ok: bool, resting: &dyn Fn(&str) -> bool) -> Option<String> {
    let main = main.filter(|m| !m.is_empty())?;
    if already || !main_ok || Some(main) == refused || resting(crate::fallback::provider(main)) {
        return None;
    }
    Some(main.to_string())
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
    /// The model the session runs on (its provider rests after a refusal).
    model: Option<String>,
    /// Set when this compose runs on the main agent's model after a refusal (the model to use).
    fallback: Option<(String, Fallback)>,
    /// Where the harness log ended when the prompt went out, and the last look at it.
    log_from: u64,
    checked: Option<Instant>,
    prompt: String,
    web: bool,
    session: Option<String>,
    /// Config options still to set on the session before the prompt (id, value).
    setup: Vec<(String, String)>,
    since: Instant,
    /// The last update from the harness while the prompt runs.
    heard: Instant,
    reply: String,
    tools: usize,
    /// Its open tool calls (a silence while one runs is no stall).
    live: crate::liveturn::Live,
    /// The tiles its tool calls placed or changed (ids).
    tiles: std::collections::HashSet<String>,
}

enum Req {
    Initialize,
    NewSession,
    SetConfig,
    Prompt,
}

pub struct Composer {
    client: Option<acp::Client>,
    ready: bool,
    pending: HashMap<u64, Req>,
    queue: VecDeque<Job>,
    turn: Option<Turn>,
    last_used: Instant,
    /// Providers that refused a compose: provider → unix seconds it rests until.
    rest: BTreeMap<String, u64>,
}

impl Composer {
    pub fn new() -> Self {
        Self { client: None, ready: false, pending: HashMap::new(), queue: VecDeque::new(), turn: None, last_used: Instant::now(), rest: BTreeMap::new() }
    }

    /// Queues a compose (one per workspace; a running one for it is not repeated).
    pub fn enqueue(&mut self, ws: &str, reason: &str) {
        if self.busy_with(ws) || self.queue.iter().any(|j| j.ws == ws) {
            return;
        }
        self.queue.push_back(Job { ws: ws.to_string(), reason: reason.to_string(), not_before: Instant::now(), fallback: None });
    }

    /// The same compose again, now, on `model` (the main agent's) after its own model refused. A user
    /// request for os-ws, which stops composing a workspace by itself after a failure.
    fn enqueue_fallback(&mut self, ws: &str, model: String, fb: Fallback) {
        self.queue.retain(|j| j.ws != ws);
        self.queue.push_front(Job { ws: ws.to_string(), reason: "user_request".into(), not_before: Instant::now(), fallback: Some((model, fb)) });
    }

    pub fn busy_with(&self, ws: &str) -> bool {
        self.turn.as_ref().map_or(false, |t| t.ws == ws)
    }

    /// Is `provider` resting after it refused a compose?
    pub(crate) fn resting(&self, provider: &str, at: u64) -> bool {
        self.rest.get(provider).map_or(false, |until| *until > at)
    }

    /// The user's RETRY: every provider may compose again.
    pub(crate) fn new_chance(&mut self) {
        self.rest.clear();
    }

    /// Why the running turn must end now, if it must: too long, silent too long, too many tools.
    fn overdue(&self, now: Instant) -> Option<&'static str> {
        let t = self.turn.as_ref()?;
        match t.phase {
            Phase::Preparing => None,
            _ if now.duration_since(t.since) > TURN_TIMEOUT => Some("timeout"),
            Phase::Running if !t.live.tool_running() && now.duration_since(t.heard) > STALL_TIMEOUT => Some("stalled"),
            Phase::Running if t.tools > TOOL_BUDGET => Some("tool_budget"),
            _ => None,
        }
    }

    /// Ends the turn: its workspace is no longer being prepared (the daemon's pending mark goes too, so
    /// the tab's dot, the tooltip and the tiles' breathing stop whatever the outcome).
    fn end_turn(&mut self, pending: &mut HashSet<String>) -> Option<Turn> {
        let turn = self.turn.take()?;
        self.pending.retain(|_, r| matches!(r, Req::Initialize));
        self.last_used = Instant::now();
        pending.remove(&turn.ws);
        Some(turn)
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
                    c.turn = Some(Turn {
                        ws: job.ws.clone(),
                        phase: Phase::Preparing,
                        model: None,
                        fallback: job.fallback.clone(),
                        log_from: 0,
                        checked: None,
                        prompt: String::new(),
                        web: false,
                        session: None,
                        setup: Vec::new(),
                        since: now,
                        heard: now,
                        reply: String::new(),
                        tools: 0,
                        live: Default::default(),
                        tiles: Default::default(),
                    });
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
        let refused = self.composer_refusal();
        let over = match refused {
            Some(off) => {
                self.composer_rest(&off);
                Some((format!("refused_{}", off.cause.id()), Some(off)))
            }
            None => self.composer.overdue(Instant::now()).map(|s| (s.to_string(), None)),
        };
        if let Some((stop, off)) = over {
            let c = &mut self.composer;
            if let (Some(client), Some(sid)) = (c.client.as_mut(), c.turn.as_ref().and_then(|t| t.session.clone())) {
                client.notify("session/cancel", json!({ "sessionId": sid }));
            }
            self.finish_turn_why(&stop, off);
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

    /// A composer turn runs (the state loop follows it closely: its timeouts and stall check).
    pub(crate) fn composer_busy(&self) -> bool {
        self.composer.turn.is_some()
    }

    /// When the composer next does something by itself: a queued job's start, an idle client's stop.
    pub(crate) fn composer_wake(&self) -> Option<Instant> {
        let c = &self.composer;
        let job = c.queue.front().filter(|_| c.turn.is_none()).map(|j| j.not_before);
        let stop = c.client.as_ref().filter(|_| c.turn.is_none()).map(|_| c.last_used + IDLE_STOP + Duration::from_millis(1));
        job.into_iter().chain(stop).min()
    }

    /// `os-ws prompt compose` finished.
    pub(crate) fn composer_prompt(&mut self, ws: String, code: i32, prompt: String, web: bool) {
        let c = &mut self.composer;
        let Some(turn) = c.turn.as_mut().filter(|t| t.ws == ws && t.phase == Phase::Preparing) else { return };
        if code != 0 || prompt.trim().is_empty() {
            log::info!("[composer] {ws}: nothing to compose (os-ws exit {code})");
            // The daemon marked it pending when it asked: nothing runs, so it is not being prepared.
            c.end_turn(&mut self.ws.pending);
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

    /// Sets the next config option of the session, or sends the prompt once all are set.
    fn composer_next_setup(&mut self) {
        let c = &mut self.composer;
        let Some(turn) = c.turn.as_mut() else { return };
        let Some(sid) = turn.session.clone() else { return };
        if turn.setup.is_empty() {
            self.composer_send_prompt();
        } else {
            let (id, value) = turn.setup.remove(0);
            c.request("session/set_config_option", json!({ "sessionId": sid, "configId": id, "value": value }), Req::SetConfig);
        }
    }

    fn composer_send_prompt(&mut self) {
        let c = &mut self.composer;
        let Some(turn) = c.turn.as_mut() else { return };
        let Some(sid) = turn.session.clone() else { return };
        turn.phase = Phase::Running;
        turn.since = Instant::now();
        turn.heard = Instant::now();
        turn.log_from = crate::offline::log_mark();
        turn.checked = None;
        let text = std::mem::take(&mut turn.prompt);
        crate::turn::begin_compose(&command());
        c.request("session/prompt", json!({ "sessionId": sid, "prompt": [{ "type": "text", "text": text }] }), Req::Prompt);
    }

    /// A provider refusal of the running turn in the harness log, looked at once the turn has been
    /// silent for `offline::SILENT`, then every `offline::RECHECK`.
    fn composer_refusal(&mut self) -> Option<crate::offline::Offline> {
        // A running tool is not the provider: nothing to look for while it runs.
        let t = self.composer.turn.as_mut().filter(|t| t.phase == Phase::Running && !t.live.tool_running())?;
        if t.heard.elapsed() < crate::offline::SILENT || t.checked.map_or(false, |c| c.elapsed() < crate::offline::RECHECK) {
            return None;
        }
        t.checked = Some(Instant::now());
        let sid = t.session.clone()?;
        crate::offline::refusal_since(t.log_from, &sid)
    }

    /// The running turn's provider refused: it rests for the composer until the reset the provider named
    /// (else an hour; five minutes after a server error). The user's turns are not affected.
    fn composer_rest(&mut self, off: &crate::offline::Offline) {
        let Some(model) = self.composer.turn.as_ref().and_then(|t| t.model.clone()) else { return };
        let provider = crate::fallback::provider(&model).to_string();
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        log::warn!("[composer] {model} refused ({:?}: {})", off.cause, off.detail);
        self.composer.rest.insert(provider, now + crate::fallback::rest(off).as_secs().max(1));
    }

    /// Ends the current turn: bookkeeping in os-ws, the activity ledger and the closing sentence.
    fn finish_turn(&mut self, stop: &str) {
        self.finish_turn_why(stop, None);
    }

    /// As `finish_turn`, with the provider's refusal when it refused: the compose falls back once to the
    /// main agent's model (`fallback_model`), else the model-error modal (modelerr.rs) says why.
    fn finish_turn_why(&mut self, stop: &str, refusal: Option<crate::offline::Offline>) {
        let Some(turn) = self.composer.end_turn(&mut self.ws.pending) else { return };
        if let Some(off) = refusal.as_ref() {
            let main = self.model_option().map(|o| o.current.clone());
            let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
            let resting = |p: &str| self.composer.resting(p, at) || self.fallback.cooling(p, at);
            let main_ok = self.offline.is_none() && self.agent.is_some();
            if let Some(m) = fallback_model(turn.model.as_deref(), main.as_deref(), turn.fallback.is_some(), main_ok, &resting) {
                let from = turn.model.as_deref().map(|v| self.model_display(v)).unwrap_or_default();
                log::info!("[composer] {} refused on {from}; once more on the main agent's {m}", turn.ws);
                self.composer.enqueue_fallback(&turn.ws, m, Fallback { from, why: off.detail.clone() });
                // os-ws books the failure; the fallback runs as the user's request.
                let (ws, stop) = (turn.ws.clone(), stop_token(stop));
                std::thread::spawn(move || {
                    os_ws(&["mark-composed", &ws, "--by-shell", "--stop", &stop]);
                });
                return;
            }
            let model = turn.model.clone().unwrap_or_default();
            let label = self.ws.label_of(&turn.ws);
            let also = turn.fallback.as_ref().map(|(m, _)| self.model_display(m));
            self.raise_model_error(crate::fallback::Task::Composer, &model, off, Some((turn.ws.clone(), label)), also);
        }
        // A refusal went to the modal; the quiet notice is for the other failures (a stall, a timeout).
        let shown = stop.starts_with("refused_");
        let stop = stop_token(stop);
        log::info!("[composer] {} done: {stop}, {} tool call(s)", turn.ws, turn.tools);
        let ok = stop == "end_turn";
        let sentence = closing_sentence(&turn.reply);
        let text = match (&sentence, ok) {
            (Some(s), true) => s.clone(),
            (None, true) => i18n::t("ws_no_change").to_string(),
            (_, false) => i18n::tf("ws_turn_failed", &stop),
        };
        let what = if ok && !turn.tiles.is_empty() { i18n::tf("ws_tiles", turn.tiles.len()) } else { text };
        self.ledger_prepared(&turn.ws, what);
        if let (Some(s), true) = (sentence, ok) {
            self.ws.notify(NoticeKind::Said(s), Some(turn.ws.clone()), Some(4.0));
        }
        // Prepared on the main agent's model after the composer's own refused: say so, once.
        if let (true, Some((m, fb))) = (ok, turn.fallback.as_ref()) {
            let text = i18n::t("ws_composed_fallback")
                .replace("{model}", &self.model_display(m))
                .replace("{from}", &fb.from)
                .replace("{why}", &fb.why);
            self.ws.notify(NoticeKind::Said(text), Some(turn.ws.clone()), Some(8.0));
        }
        // A failure of the workspace on screen: one quiet notice with RETRY (os-ws composes it no more by
        // itself today). One elsewhere stays in the activity history.
        if !ok && !shown && self.ws.current().map_or(false, |d| d.name == turn.ws) {
            let why = failure_words(&stop).to_string();
            self.ws.notify(NoticeKind::ComposeFailed(why), Some(turn.ws.clone()), Some(FAILED_NOTICE_SECS));
        }
        let ws = turn.ws;
        std::thread::spawn(move || {
            os_ws(&["mark-composed", &ws, "--by-shell", "--stop", &stop]);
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
                        turn.heard = Instant::now();
                        turn.live.on_update(u);
                        match u["sessionUpdate"].as_str().unwrap_or("") {
                            "agent_message_chunk" => turn.reply.push_str(u["content"]["text"].as_str().unwrap_or("")),
                            "tool_call" => turn.tools += 1,
                            _ => {}
                        }
                        let title = u["title"].as_str().unwrap_or("");
                        if ["render_ui", "tile_kit", "tile_patch", "create_deck"].iter().any(|t| title.contains(t)) {
                            if let Some(id) = u["rawInput"]["id"].as_str() {
                                turn.tiles.insert(id.to_string());
                            }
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
            if !matches!(kind, Req::SetConfig) {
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
                if turn.session.is_none() {
                    self.finish_turn("error");
                    return;
                }
                // A background turn: the user's model when it is free, else a free one (fallback.rs).
                let want = crate::settings::load_prefs().get("model").and_then(Value::as_str).map(String::from);
                let options = crate::settings::parse(&result["configOptions"]);
                let forced = self.composer.turn.as_ref().and_then(|t| t.fallback.as_ref().map(|(m, _)| m.clone()));
                let offered_forced = forced.filter(|m| options.iter().any(|o| o.id == "model" && o.options.iter().any(|(v, _)| v == m)));
                let model = if let Some(m) = offered_forced {
                    Some(m)
                } else if options.iter().any(|o| o.id == "model") {
                    let Some(m) = self.composer_model(&options, want.as_deref()) else {
                        log::info!("[composer] skipped: no free model available");
                        self.turn_skipped(crate::fallback::Task::Composer);
                        self.finish_turn("no_free_model");
                        return;
                    };
                    Some(m)
                } else {
                    want
                };
                let Some(turn) = self.composer.turn.as_mut() else { return };
                turn.model = model.clone().or_else(|| options.iter().find(|o| o.id == "model").map(|o| o.current.clone()));
                turn.setup = session_setup(&options, turn.web, model.as_deref());
                self.composer_next_setup();
            }
            Req::SetConfig => self.composer_next_setup(),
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
    fn session_setup_picks_agent_effort_and_model() {
        // What OpenCode offered the composer on the VM: the agents come as a "mode" option, not as modes.
        let options = crate::settings::parse(&json!([
            { "id": "model", "type": "select", "currentValue": "opencode/a-free", "options": [{ "value": "opencode/a-free", "name": "A" }, { "value": "opencode/b", "name": "B" }] },
            { "id": "effort", "type": "select", "currentValue": "max", "options": [{ "value": "low", "name": "Low" }, { "value": "max", "name": "Max" }] },
            { "id": "mode", "type": "select", "currentValue": "build", "options": [{ "value": "build", "name": "build" }, { "value": "ws-local", "name": "ws-local" }, { "value": "ws-web", "name": "ws-web" }] }
        ]));
        let set = |web, model| session_setup(&options, web, model);
        assert_eq!(set(true, Some("opencode/b")), vec![("model".into(), "opencode/b".into()), ("effort".into(), "low".into()), ("mode".into(), "ws-web".into())]);
        // The current model, an unknown model and no preference change nothing but effort and agent.
        assert_eq!(set(false, Some("opencode/a-free")), vec![("effort".into(), "low".into()), ("mode".into(), "ws-local".into())]);
        assert_eq!(set(false, Some("gone/model")), set(false, None));
        assert!(session_setup(&[], true, None).is_empty());
    }

    fn running(ws: &str, silent: Duration) -> Turn {
        let now = Instant::now();
        Turn {
            ws: ws.into(),
            phase: Phase::Running,
            model: Some("opencode/deepseek-v4.1-flash-free".into()),
            fallback: None,
            log_from: 0,
            checked: None,
            prompt: String::new(),
            web: false,
            session: Some("ses_X".into()),
            setup: Vec::new(),
            since: now - silent,
            heard: now - silent,
            reply: String::new(),
            tools: 0,
            live: Default::default(),
            tiles: Default::default(),
        }
    }

    #[test]
    fn a_stall_ends_the_turn_and_clears_preparing() {
        let mut c = Composer::new();
        // The daemon marked Fun pending when it asked; the turn runs and hears nothing.
        let mut pending: HashSet<String> = ["fun".to_string()].into();
        c.turn = Some(running("fun", Duration::from_secs(30)));
        assert_eq!(c.overdue(Instant::now()), None, "30 s of silence is not a stall yet");
        assert!(crate::workspaces::preparing(&pending, &c, "fun"));
        c.turn = Some(running("fun", STALL_TIMEOUT + Duration::from_secs(1)));
        assert_eq!(c.overdue(Instant::now()), Some("stalled"));
        let turn = c.end_turn(&mut pending).expect("the turn");
        assert_eq!(turn.ws, "fun");
        assert!(!c.busy_with("fun"));
        assert!(!crate::workspaces::preparing(&pending, &c, "fun"), "no dot, tooltip or breathing after a stall");
        // A tool call that runs long is no stall; the turn's own limit still holds.
        let mut t = running("fun", STALL_TIMEOUT + Duration::from_secs(1));
        t.live.on_update(&json!({ "sessionUpdate": "tool_call", "toolCallId": "t1", "status": "in_progress" }));
        c.turn = Some(t);
        assert_eq!(c.overdue(Instant::now()), None, "a running tool is not a stall");
        c.turn.as_mut().unwrap().since = Instant::now() - TURN_TIMEOUT - Duration::from_secs(1);
        assert_eq!(c.overdue(Instant::now()), Some("timeout"));
        c.end_turn(&mut pending);
        // Another workspace's pending mark (queued behind it) stays.
        pending.insert("work".into());
        c.turn = Some(running("fun", Duration::ZERO));
        c.end_turn(&mut pending);
        assert!(crate::workspaces::preparing(&pending, &c, "work"));
    }

    #[test]
    fn a_refused_provider_rests_for_the_composer_until_retry() {
        let mut c = Composer::new();
        let now = 1_000;
        c.rest.insert("opencode".into(), now + 3600);
        assert!(c.resting("opencode", now));
        assert!(!c.resting("opencode", now + 3600));
        assert!(!c.resting("openrouter", now));
        c.new_chance();
        assert!(!c.resting("opencode", now));
    }

    #[test]
    fn failure_words_cover_every_stop() {
        for stop in ["stalled", "timeout", "no_free_model", "error", "exited", "tool_budget"] {
            assert!(!failure_words(stop).is_empty(), "{stop}");
        }
        assert_eq!(stop_token("refused_quota"), "refused_quota");
    }

    /// Composing is only a look: the right-click handlers of the desktop, the tiles and the workspace
    /// cartridges, and the menus they open, never ask whether a compose runs, and the breathing edge
    /// drawn over a composing tile has no hitbox (no id, listener, cursor, hover or occlusion), so a
    /// click goes through it to the tile.
    #[test]
    fn right_click_is_never_gated_by_composing() {
        let gated = ["composing", "busy_with", "ws_busy", "preparing(", "ws.pending", "composer"];
        let body = |src: &'static str, start: &str| -> &'static str {
            let at = src.find(start).unwrap_or_else(|| panic!("{start} not found"));
            let rest = &src[at..];
            let end = rest[start.len()..].find("
    pub(crate) fn ").or_else(|| rest[start.len()..].find("
    fn ")).map_or(rest.len(), |e| e + start.len());
            &rest[..end]
        };
        let menu = include_str!("menu.rs");
        let wsmenu = include_str!("wsmenu.rs");
        for (name, text) in [
            ("tile_menu", body(menu, "pub(crate) fn tile_menu(")),
            ("desktop_menu", body(menu, "pub(crate) fn desktop_menu(")),
            ("open_menu", body(menu, "pub(crate) fn open_menu(")),
            ("ws_tab_menu", body(wsmenu, "pub(crate) fn ws_tab_menu(")),
            ("ws_menu_page", body(wsmenu, "fn ws_menu_page(")),
        ] {
            for g in gated {
                assert!(!text.contains(g), "{name} looks at {g}");
            }
        }
        // The handlers themselves: the lines from each right-click registration to its menu call.
        for (file, src, call) in [
            ("surfaces.rs", include_str!("surfaces.rs"), "desktop_menu("),
            ("tile.rs", include_str!("tile.rs"), "tile_menu("),
            ("bar/wstabs.rs", include_str!("bar/wstabs.rs"), "ws_tab_menu("),
        ] {
            let at = src.find(call).unwrap_or_else(|| panic!("{file}: {call}"));
            let from = src[..at].rfind("MouseButton::Right").unwrap_or_else(|| panic!("{file}: no right-click handler"));
            let handler = &src[from..at];
            for g in gated {
                assert!(!handler.contains(g), "{file}: the right-click handler looks at {g}");
            }
        }
        let desktop = include_str!("desktop.rs");
        let at = desktop.find("The composer is preparing this tile's workspace").expect("the breathing edge");
        let edge = &desktop[at..at + desktop[at..].find(".into_any_element()").expect("its end")];
        for hit in [".id(", "on_mouse", "on_click", "occlude", "cursor", "hover", "tooltip", "track_focus"] {
            assert!(!edge.contains(hit), "the breathing edge takes the pointer: {hit}");
        }
    }

    #[test]
    fn a_refused_compose_falls_back_to_the_main_model_once() {
        let none = |_: &str| false;
        let free = Some("opencode/deepseek-free");
        // The main agent works on another model: the compose runs once more on it.
        assert_eq!(fallback_model(free, Some("openrouter/main"), false, true, &none), Some("openrouter/main".into()));
        // Not a second time, and not to the model that just refused (the VM: both on the same free model).
        assert_eq!(fallback_model(free, Some("openrouter/main"), true, true, &none), None);
        assert_eq!(fallback_model(free, free, false, true, &none), None);
        // Not while the main agent is offline, nor to a provider resting for the composer.
        assert_eq!(fallback_model(free, Some("openrouter/main"), false, false, &none), None);
        assert_eq!(fallback_model(free, Some("openrouter/main"), false, true, &|p| p == "openrouter"), None);
        assert_eq!(fallback_model(free, None, false, true, &none), None);
        // The fallback job is a user request (os-ws stops composing by itself after a failure) and
        // replaces a queued compose of the same workspace.
        let mut c = Composer::new();
        c.enqueue("fun", "entry");
        c.enqueue_fallback("fun", "openrouter/main".into(), Fallback { from: "Free".into(), why: "Free usage limit reached".into() });
        assert_eq!(c.queue.len(), 1);
        let j = c.queue.front().unwrap();
        assert_eq!((j.reason.as_str(), j.fallback.as_ref().map(|(m, _)| m.as_str())), ("user_request", Some("openrouter/main")));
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
