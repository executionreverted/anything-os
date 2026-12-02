// os-shell: the single interface of the LLM-first OS.
// Visual language: Nothing (black and white, dot matrix, a single red) + Teenage Engineering (modules, keys).
// - A vertically scrolling bento-grid desktop; tiles are agent-made artifacts (~/artifacts) plus native tiles
// - A dot-sphere orb in the dock; pressing any key morphs the dock into a text input
// - Agent replies type out in a slim ticker strip above the dock and fade (no chat list)
// - Heartbeat: every OS_HEARTBEAT_SECS (default 600) seconds the agent reviews the desktop
// - Slash commands: /new, /clear, /connect, /heartbeat, /settings, /prompt
// - Shortcuts: Ctrl+E edit mode, Ctrl+, settings, Ctrl+Shift+D frame stats, Esc closes
// - Under Hyprland (Wayland): two layer-shell surfaces, os-desktop (background) and os-dock (top);
//   elsewhere a single normal window.
mod acp;
mod apps;
mod attic;
mod canvas;
mod datasrc;
mod desktop;
mod i18n;
mod menu;
mod native;
mod orb;
mod settings;
use os_ui::{dotmatrix, style};

use desktop::Part;
use gpui::{
    div, point, prelude::*, px, size, AnyWindowHandle, App, Bounds, Context, FocusHandle, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, ScrollWheelEvent,
    SharedString, Window, WindowBackgroundAppearance, WindowBounds, WindowOptions,
};
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq)]
enum Role {
    User,
    Agent,
    System,
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum AgentState {
    Connecting,
    Idle,
    Thinking,
    Permission,
    Offline,
}

pub(crate) enum Pending {
    Initialize,
    NewSession,
    LoadSession,
    Prompt,
    SetConfig,
}

#[derive(Clone, Copy, PartialEq)]
enum PromptKind {
    User,
    Os,
    Heartbeat,
}

struct PermissionAsk {
    id: Value,
    allow: Option<String>,
    reject: Option<String>,
}

pub(crate) struct Caption {
    pub label: String,
    pub text: String,
    pub alert: bool,
    /// None: indefinite (while the agent is writing); Some: visible until this instant.
    pub until: Option<Instant>,
    /// When the typewriter started revealing `text` (kept while streamed text only grows).
    pub since: Instant,
    /// A tool is running: the text is a verb followed by a stepped 3-dot progress.
    pub progress: bool,
}

impl Caption {
    /// Characters revealed so far: ~60 chars/s until `window` characters are visible, then reading
    /// speed (~18 chars/s) so a long line ticks past slowly enough to read.
    pub fn revealed(&self, window: usize) -> usize {
        let len = self.text.chars().count();
        if self.progress {
            return len;
        }
        let t = self.since.elapsed().as_secs_f32();
        let fast = (t * 60.0) as usize;
        let n = if fast <= window { fast } else { window + ((t - window as f32 / 60.0) * 18.0) as usize };
        n.min(len)
    }

    pub fn visible(&self) -> bool {
        self.until.map_or(true, |u| Instant::now() < u)
    }
}

struct FrameStats {
    last: Instant,
    window_start: Instant,
    frames: u32,
    sum: Duration,
    max: Duration,
    text: SharedString,
}

impl FrameStats {
    fn new() -> Self {
        let now = Instant::now();
        Self { last: now, window_start: now, frames: 0, sum: Duration::ZERO, max: Duration::ZERO, text: "".into() }
    }

    fn tick(&mut self) {
        let now = Instant::now();
        let dt = now - self.last;
        self.last = now;
        self.frames += 1;
        self.sum += dt;
        self.max = self.max.max(dt);
        let elapsed = now - self.window_start;
        if elapsed >= Duration::from_secs(1) {
            let fps = self.frames as f64 / elapsed.as_secs_f64();
            let avg = self.sum.as_secs_f64() * 1000.0 / self.frames as f64;
            let max = self.max.as_secs_f64() * 1000.0;
            self.text = format!("{fps:.0} FPS · AVG {avg:.1} MS · MAX {max:.1} MS").into();
            log::info!("fps: {fps:.1} avg_ms: {avg:.2} max_ms: {max:.2}");
            self.window_start = now;
            self.frames = 0;
            self.sum = Duration::ZERO;
            self.max = Duration::ZERO;
        }
    }
}

pub(crate) fn home_dir() -> PathBuf {
    std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."))
}

fn session_file() -> PathBuf {
    let dir = if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(home_dir).join("os-shell")
    } else {
        home_dir().join(".local/state/os-shell")
    };
    let _ = std::fs::create_dir_all(&dir);
    dir.join("session")
}

/// OS event inbox: every line written here becomes a message (or a slash command) for the shell.
fn inbox_file() -> PathBuf {
    session_file().with_file_name("inbox")
}

fn host_name() -> String {
    std::env::var("COMPUTERNAME")
        .ok()
        .or_else(|| std::fs::read_to_string("/etc/hostname").ok().map(|s| s.trim().to_string()))
        .unwrap_or_else(|| "unknown".into())
}

fn artifacts_dir() -> PathBuf {
    std::env::var_os("OS_ARTIFACTS").map(PathBuf::from).unwrap_or_else(|| home_dir().join("artifacts"))
}

/// MCP servers handed to the agent: the OS's own tools (os-mcp).
fn mcp_servers() -> Value {
    let exe_name = if cfg!(windows) { "os-mcp.exe" } else { "os-mcp" };
    let path = std::env::var("OS_MCP_PATH").ok().map(PathBuf::from).or_else(|| {
        let sibling = std::env::current_exe().ok()?.parent()?.join(exe_name);
        sibling.exists().then_some(sibling)
    });
    let path = path.unwrap_or_else(|| PathBuf::from("/usr/local/bin/os-mcp"));
    if !path.exists() {
        log::warn!("os-mcp not found: {}", path.display());
        return json!([]);
    }
    let artifacts = std::env::var("OS_ARTIFACTS").unwrap_or_default();
    let env = if artifacts.is_empty() { json!([]) } else { json!([{ "name": "OS_ARTIFACTS", "value": artifacts }]) };
    json!([{ "name": "os", "command": path.to_string_lossy(), "args": [], "env": env }])
}

/// The agent stays silent this long -> the prompt is cancelled.
const PROMPT_TIMEOUT: Duration = Duration::from_secs(90);

pub struct Shell {
    focus: FocusHandle,
    dock_focus: FocusHandle,
    /// Set when the dock runs in its own layer-shell surface.
    dock_window: Option<AnyWindowHandle>,
    start: Instant,
    input: String,
    messages: Vec<(Role, String)>,
    state: AgentState,
    stats: FrameStats,
    show_stats: bool,
    agent_cmd: String,
    agent: Option<acp::Client>,
    pending: HashMap<u64, Pending>,
    session_id: Option<String>,
    can_load: bool,
    streaming: Option<usize>,
    replay_user: Option<usize>,
    loading: bool,
    permission: Option<PermissionAsk>,
    canvas: canvas::Canvas,
    desk: desktop::Desktop,
    queue: VecDeque<(PromptKind, String)>,
    last_inbox: Instant,
    current_kind: PromptKind,
    caption: Option<Caption>,
    heartbeat_every: Duration,
    last_heartbeat: Instant,
    last_heartbeat_done: Option<Instant>,
    sys: native::SysStats,
    running: apps::Running,
    sources: datasrc::Sources,
    /// Tiles the user referenced for the next message (right click > refer, or @mention).
    refs: Vec<String>,
    last_purge: Instant,
    /// A tool call is running (the orb flattens into its "writing" disc).
    tool_until: Option<Instant>,
    /// Settings the harness exposes (model, thinking level, mode...).
    config: Vec<settings::ConfigOption>,
    settings_open: bool,
    settings_filter: String,
    /// Time of the last event from the agent (for the timeout).
    last_activity: Instant,
}

impl Shell {
    fn new(cx: &mut Context<Self>) -> Self {
        // Env wins (dev/testing); otherwise what os-settings saved in ~/.config/os/agent.json.
        let prefs = settings::load_prefs();
        let agent_cmd = std::env::var("OS_AGENT_CMD")
            .ok()
            .or_else(|| prefs.get("agent_cmd").and_then(|v| v.as_str()).map(str::to_string))
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "opencode acp".into());
        let heartbeat_secs = std::env::var("OS_HEARTBEAT_SECS")
            .ok()
            .and_then(|s| s.parse().ok())
            .or_else(|| prefs.get("heartbeat_secs").and_then(|v| v.as_u64()))
            .unwrap_or(600)
            .max(60);
        let mut shell = Self {
            focus: cx.focus_handle(),
            dock_focus: cx.focus_handle(),
            dock_window: None,
            start: Instant::now(),
            input: String::new(),
            messages: Vec::new(),
            state: AgentState::Connecting,
            stats: FrameStats::new(),
            show_stats: std::env::var("OS_SHOW_STATS").is_ok(),
            agent_cmd,
            agent: None,
            pending: HashMap::new(),
            session_id: None,
            can_load: false,
            streaming: None,
            replay_user: None,
            loading: false,
            permission: None,
            canvas: canvas::Canvas::new(artifacts_dir()),
            desk: desktop::Desktop::new(),
            queue: VecDeque::new(),
            last_inbox: Instant::now(),
            current_kind: PromptKind::Os,
            caption: None,
            heartbeat_every: Duration::from_secs(heartbeat_secs),
            last_heartbeat: Instant::now(),
            last_heartbeat_done: None,
            sys: native::SysStats::new(),
            running: apps::Running::new(),
            sources: datasrc::Sources::new(),
            refs: Vec::new(),
            last_purge: Instant::now(),
            tool_until: None,
            config: Vec::new(),
            settings_open: false,
            settings_filter: String::new(),
            last_activity: Instant::now(),
        };
        attic::purge();
        shell.connect();
        // 20 Hz ticker for shared state. The full-screen desktop is redrawn only when something changed
        // (agent events, scans, data), once a second (clock, stats), and at 8 fps while the build scanner runs.
        // Captions live on the dock, which has its own frames.
        cx.spawn(async move |this, cx| {
            let mut last_sec = 0i64;
            let mut last_scan_step = u64::MAX;
            loop {
                cx.background_executor().timer(Duration::from_millis(50)).await;
                let alive = this.update(cx, |shell, cx| {
                    let changed = shell.tick_shared();
                    let sec = chrono::Utc::now().timestamp();
                    let scan_step = shell.desk.scanner_step().unwrap_or(u64::MAX);
                    if changed || sec != last_sec || scan_step != last_scan_step {
                        last_sec = sec;
                        last_scan_step = scan_step;
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
        shell
    }

    pub(crate) fn show_caption(&mut self, label: &str, text: &str, alert: bool, secs: f32) {
        // Streaming: the text only grows, so the typewriter keeps going instead of starting over.
        let since = match &self.caption {
            Some(c) if !c.progress && c.label == label && !c.text.is_empty() && text.starts_with(c.text.as_str()) && c.visible() => c.since,
            _ => Instant::now(),
        };
        self.caption = Some(Caption {
            label: label.to_string(),
            text: text.to_string(),
            alert,
            until: if secs > 0.0 { Some(Instant::now() + Duration::from_secs_f32(secs)) } else { None },
            since,
            progress: false,
        });
    }

    /// A tool call is running: "<VERB> ···" with stepped dots, until the next caption.
    fn show_progress(&mut self, label: &str, verb: &str) {
        self.caption = Some(Caption {
            label: label.to_string(),
            text: verb.to_string(),
            alert: false,
            until: None,
            since: Instant::now(),
            progress: true,
        });
    }

    /// The agent's turn is over (or broke off): no tile is being built any more.
    fn end_building(&mut self) {
        self.desk.building = None;
    }

    fn sys(&mut self, text: impl Into<String>) {
        let text = text.into();
        log::info!("[system] {text}");
        self.messages.push((Role::System, text));
        self.streaming = None;
    }

    fn connect(&mut self) {
        self.sys(format!("connecting to agent: {}", self.agent_cmd));
        match acp::Client::spawn(&self.agent_cmd) {
            Ok(mut client) => {
                let id = client.request(
                    "initialize",
                    json!({
                        "protocolVersion": 1,
                        "clientCapabilities": { "fs": { "readTextFile": false, "writeTextFile": false }, "terminal": false }
                    }),
                );
                self.pending.insert(id, Pending::Initialize);
                self.agent = Some(client);
                self.state = AgentState::Connecting;
            }
            Err(e) => {
                self.sys(format!("failed to start agent: {e}"));
                self.show_caption(i18n::t("error"), &i18n::tf("agent_start_failed", e), true, 10.0);
                self.state = AgentState::Offline;
            }
        }
    }

    fn request(&mut self, method: &str, params: Value, kind: Pending) {
        if let Some(agent) = self.agent.as_mut() {
            let id = agent.request(method, params);
            self.pending.insert(id, kind);
        }
    }

    fn cwd() -> String {
        home_dir().to_string_lossy().into_owned()
    }

    fn new_session(&mut self) {
        self.request("session/new", json!({ "cwd": Self::cwd(), "mcpServers": mcp_servers() }), Pending::NewSession);
        self.state = AgentState::Connecting;
    }

    fn send_prompt(&mut self, kind: PromptKind, text: &str) {
        let Some(sid) = self.session_id.clone() else { return };
        self.streaming = None;
        self.current_kind = kind;
        self.request("session/prompt", json!({ "sessionId": sid, "prompt": [{ "type": "text", "text": text }] }), Pending::Prompt);
        self.state = AgentState::Thinking;
        self.last_activity = Instant::now();
        match kind {
            PromptKind::Heartbeat => self.show_caption(i18n::t("heartbeat"), i18n::t("heartbeat_reviewing"), false, 0.0),
            PromptKind::User => self.show_caption(i18n::t("agent"), "…", false, 0.0),
            PromptKind::Os => {}
        }
    }

    fn boot_prompt(&self) -> String {
        format!(
            "[OS] You are the agent of this computer's operating system (an LLM-first OS). This is not a chat app: \
             the user sees you as a desktop. Your replies appear on screen as a one-line caption, so always keep them \
             short (1-2 sentences) and reply in {lang}. Put longer content, lists and data on the desktop as tiles with \
             render_ui. The system just booted on machine '{host}'. First look at the desktop with list_ui. If it is \
             empty, create 3-4 useful tiles for the user (e.g. system status via the health tool, the weather, a \
             summary of the day). Then greet the user in one short sentence. House rule: never delete anything with rm; \
             whatever is finished, temporary or replaced (files, apps, tiles) goes to the attic with the discard tool \
             (it is purged automatically after a few days).",
            lang = i18n::lang_name(),
            host = host_name()
        )
    }

    fn heartbeat_prompt() -> String {
        format!(
            "[OS heartbeat] Review the desktop: look at the tiles with list_ui. Update tiles whose data is stale \
             (render_ui with the same id; tiles marked live refresh themselves, leave them alone; if a static tile \
             shows data that changes over time, convert it to a live tile with a source), remove ones that no longer make sense with remove_ui, and add a new tile if \
             something would be useful for the current time of day. If nothing needs to change, do nothing. Finish \
             with one short sentence, in {}, saying what you did.",
            i18n::lang_name()
        )
    }

    fn on_response(&mut self, kind: Pending, result: Option<Value>, error: Option<Value>) {
        if let Some(err) = error {
            let msg = err.get("message").and_then(|m| m.as_str()).unwrap_or("unknown error").to_string();
            match kind {
                Pending::LoadSession => {
                    self.sys(format!("could not load previous session ({msg}), opening a new one"));
                    self.loading = false;
                    self.new_session();
                }
                _ => {
                    self.sys(format!("agent error: {msg}"));
                    self.show_caption(i18n::t("error"), &msg, true, 8.0);
                    self.state = AgentState::Idle;
                }
            }
            return;
        }
        let result = result.unwrap_or(Value::Null);
        match kind {
            Pending::Initialize => {
                self.can_load = result.pointer("/agentCapabilities/loadSession").and_then(|v| v.as_bool()).unwrap_or(false);
                let saved = std::fs::read_to_string(session_file()).ok().map(|s| s.trim().to_string());
                match saved.filter(|s| !s.is_empty()) {
                    Some(sid) if self.can_load => {
                        self.sys("resuming the last session");
                        self.session_id = Some(sid.clone());
                        self.loading = true;
                        self.request(
                            "session/load",
                            json!({ "sessionId": sid, "cwd": Self::cwd(), "mcpServers": mcp_servers() }),
                            Pending::LoadSession,
                        );
                    }
                    _ => self.new_session(),
                }
            }
            Pending::SetConfig => {
                if let Some(opts) = result.get("configOptions") {
                    let parsed = settings::parse(opts);
                    if !parsed.is_empty() {
                        self.config = parsed;
                    }
                }
            }
            Pending::NewSession => {
                let sid = result.get("sessionId").and_then(|s| s.as_str()).unwrap_or_default().to_string();
                let _ = std::fs::write(session_file(), &sid);
                self.session_id = Some(sid);
                self.on_config_options(&result["configOptions"]);
                self.sys("new session opened");
                let boot = self.boot_prompt();
                self.send_prompt(PromptKind::Os, &boot);
            }
            Pending::LoadSession => {
                self.on_config_options(&result["configOptions"]);
                self.loading = false;
                self.replay_user = None;
                self.streaming = None;
                self.sys("session loaded");
                let text = format!(
                    "[OS event] The system restarted. The data on the desktop tiles may be stale; update what needs it. \
                     Greet the user again in one short sentence, in {}.",
                    i18n::lang_name()
                );
                self.send_prompt(PromptKind::Os, &text);
            }
            Pending::Prompt => {
                let reply = self.streaming.map(|i| self.messages[i].1.trim().to_string()).unwrap_or_default();
                log::info!("[agent] {reply}");
                let reason = result.get("stopReason").and_then(|r| r.as_str()).unwrap_or("?");
                log::info!("[prompt done] stopReason={reason}");
                let label = if self.current_kind == PromptKind::Heartbeat { i18n::t("heartbeat") } else { i18n::t("agent") };
                if self.current_kind == PromptKind::Heartbeat {
                    self.last_heartbeat_done = Some(Instant::now());
                }
                if !reply.is_empty() {
                    let secs = (4.0 + reply.chars().count() as f32 / 18.0).min(14.0);
                    self.show_caption(label, &reply.replace("**", ""), false, secs);
                } else if let Some(c) = self.caption.as_mut() {
                    c.until = Some(Instant::now() + Duration::from_secs(2));
                }
                self.state = AgentState::Idle;
                self.streaming = None;
                self.end_building();
            }
        }
    }

    fn append_agent(&mut self, text: &str) {
        match self.streaming {
            Some(i) if i < self.messages.len() => self.messages[i].1.push_str(text),
            _ => {
                self.messages.push((Role::Agent, text.to_string()));
                self.streaming = Some(self.messages.len() - 1);
            }
        }
        if !self.loading {
            if let Some(i) = self.streaming {
                let current = self.messages[i].1.replace("**", "");
                let label = if self.current_kind == PromptKind::Heartbeat { i18n::t("heartbeat") } else { i18n::t("agent") };
                self.show_caption(label, current.trim(), false, 0.0);
            }
        }
    }

    fn on_update(&mut self, params: &Value) {
        let Some(u) = params.get("update") else { return };
        let kind = u.get("sessionUpdate").and_then(|k| k.as_str()).unwrap_or("");
        let text = u.pointer("/content/text").and_then(|t| t.as_str()).unwrap_or("");
        if let Some(opts) = u.get("configOptions") {
            let parsed = settings::parse(opts);
            if !parsed.is_empty() {
                self.config = parsed;
            }
        }
        match kind {
            "agent_message_chunk" => {
                if self.streaming.is_none() && !self.loading {
                    // First words of the answer: the orb sends out one ring.
                    self.desk.orb.pulse_ring();
                }
                self.tool_until = None;
                self.append_agent(text)
            }
            "tool_call_update" => {
                let status = u.get("status").and_then(|s| s.as_str()).unwrap_or("");
                if status == "completed" || status == "failed" {
                    self.tool_until = None;
                }
                // The arguments often arrive with the update: rebuilding an existing tile needs no ghost.
                if let Some(id) = u.pointer("/rawInput/id").and_then(|v| v.as_str()) {
                    if self.canvas.views.contains_key(id) {
                        self.end_building();
                    }
                }
                if status == "failed" {
                    self.end_building();
                }
            }
            "user_message_chunk" => match self.replay_user {
                Some(i) if self.streaming.is_none() && i + 1 == self.messages.len() => self.messages[i].1.push_str(text),
                _ => {
                    self.messages.push((Role::User, text.to_string()));
                    self.replay_user = Some(self.messages.len() - 1);
                    self.streaming = None;
                }
            },
            "tool_call" => {
                let title = u.get("title").and_then(|t| t.as_str()).unwrap_or("tool").to_string();
                self.sys(format!("⚙ {title}"));
                self.tool_until = Some(Instant::now() + Duration::from_secs(4));
                // A tile is being built: a ghost module holds its place until the folder scan finds it.
                if !self.loading && title.to_lowercase().contains("render_ui") {
                    let id = u.pointer("/rawInput/id").and_then(|v| v.as_str());
                    if !id.map_or(false, |id| self.canvas.views.contains_key(id)) {
                        let size = u.pointer("/rawInput/size").and_then(|v| v.as_str()).map(canvas::parse_size).unwrap_or((2, 1));
                        self.desk.building = Some(desktop::Building { since: Instant::now(), size });
                    }
                }
                if !self.loading && self.streaming.is_none() {
                    let label = if self.current_kind == PromptKind::Heartbeat { i18n::t("heartbeat") } else { i18n::t("agent") };
                    // A verb, not the raw tool name (that is shown only with the debug overlay, Ctrl+Shift+D).
                    if self.show_stats {
                        self.show_caption(label, &format!("⚙ {title}"), false, 0.0);
                    } else {
                        self.show_progress(label, i18n::tool_verb(&title));
                    }
                }
            }
            _ => {}
        }
    }

    fn on_request(&mut self, id: Value, method: &str, params: &Value) {
        if method == "session/request_permission" {
            let title = params.pointer("/toolCall/title").and_then(|t| t.as_str()).unwrap_or("an action").to_string();
            let options = params.get("options").and_then(|o| o.as_array()).cloned().unwrap_or_default();
            let find = |prefix: &str| {
                options
                    .iter()
                    .find(|o| o.get("kind").and_then(|k| k.as_str()).map_or(false, |k| k.starts_with(prefix)))
                    .and_then(|o| o.get("optionId").and_then(|i| i.as_str()).map(str::to_string))
            };
            self.permission = Some(PermissionAsk { id, allow: find("allow"), reject: find("reject") });
            self.sys(format!("permission requested: {title}"));
            self.show_caption(i18n::t("permission"), &title, true, 0.0);
            self.state = AgentState::Permission;
        } else if let Some(agent) = self.agent.as_mut() {
            // Client capabilities we don't offer (fs, terminal): empty reply.
            agent.respond(id, Value::Null);
        }
    }

    fn answer_permission(&mut self, allow: bool) {
        let Some(ask) = self.permission.take() else { return };
        let option = if allow { ask.allow } else { ask.reject };
        let outcome = match option {
            Some(opt) => json!({ "outcome": { "outcome": "selected", "optionId": opt } }),
            None => json!({ "outcome": { "outcome": "cancelled" } }),
        };
        if let Some(agent) = self.agent.as_mut() {
            agent.respond(ask.id, outcome);
        }
        self.show_caption(if allow { i18n::t("allowed") } else { i18n::t("denied") }, "", !allow, 0.0);
        self.state = AgentState::Thinking;
    }

    /// Returns true when the agent sent anything (the desktop redraws on events, not on a clock).
    fn poll_agent(&mut self) -> bool {
        let mut any = false;
        loop {
            let Some(event) = self.agent.as_ref().and_then(|a| a.try_recv()) else { break };
            any = true;
            self.last_activity = Instant::now();
            match event {
                acp::Event::Response { id, result, error } => {
                    if let Some(kind) = self.pending.remove(&id) {
                        self.on_response(kind, result, error);
                    }
                }
                acp::Event::Notification { method, params } => {
                    if method == "session/update" {
                        self.on_update(&params);
                    }
                }
                acp::Event::Request { id, method, params } => self.on_request(id, &method, &params),
                acp::Event::Exited => {
                    self.agent = None;
                    self.state = AgentState::Offline;
                    self.end_building();
                    self.sys("agent process exited");
                    self.show_caption(i18n::t("offline"), i18n::t("agent_exited"), true, 0.0);
                }
            }
        }
        any
    }

    fn submit(&mut self) {
        let text = self.input.trim().to_string();
        self.input.clear();
        self.desk.typing = false;
        if text.is_empty() {
            return;
        }
        if !self.refs.is_empty() && !text.starts_with('/') {
            let ctx = self.refs_context();
            self.refs.clear();
            self.user_prompt(format!("{text}\n\n{ctx}"));
            return;
        }
        self.command_or_prompt(text);
    }

    /// Describes the referenced tiles for the agent (ids, titles, sizes, source and spec).
    fn refs_context(&self) -> String {
        let mut out = String::from("[Tiles the user is pointing at; use these ids with render_ui / remove_ui]");
        for id in &self.refs {
            let Some(v) = self.canvas.views.get(id) else { continue };
            let (w, h) = self.canvas.size_of(id);
            out.push_str(&format!("\n- id \"{id}\", title \"{}\", size {w}x{h}", v.title));
            if v.native {
                out.push_str(" (built-in OS tile)");
                continue;
            }
            if let Some(src) = &v.source {
                out.push_str(&format!(", live source {src}"));
            }
            let spec: String = v.spec.to_string().chars().take(1500).collect();
            out.push_str(&format!(", spec {spec}"));
        }
        out
    }

    /// "@query" being typed at the end of the input, if any.
    pub(crate) fn mention_query(&self) -> Option<String> {
        if !self.desk.typing {
            return None;
        }
        let last = self.input.rsplit(' ').next()?;
        last.strip_prefix('@').map(|q| q.to_lowercase())
    }

    /// Tiles matching the @query (title or id), best first, at most 6.
    pub(crate) fn mention_matches(&self) -> Vec<(String, String)> {
        let Some(q) = self.mention_query() else { return Vec::new() };
        self.canvas
            .order
            .iter()
            .filter(|id| !self.refs.contains(id))
            .filter_map(|id| self.canvas.views.get(id).map(|v| (id.clone(), v.title.clone())))
            .filter(|(id, title)| q.is_empty() || title.to_lowercase().contains(&q) || id.contains(&q))
            .take(6)
            .collect()
    }

    /// Replaces the "@query" with a reference chip.
    pub(crate) fn pick_mention(&mut self, id: &str) {
        if let Some(at) = self.input.rfind('@') {
            self.input.truncate(at);
        }
        self.refer(id);
    }

    pub(crate) fn refer(&mut self, id: &str) {
        if !self.refs.iter().any(|r| r == id) {
            self.refs.push(id.to_string());
        }
        self.desk.typing = true;
    }

    /// Handles slash commands; anything else is queued as a user message.
    fn command_or_prompt(&mut self, text: String) {
        match text.as_str() {
            "/new" | "/clear" => {
                self.messages.clear();
                let _ = std::fs::remove_file(session_file());
                self.show_caption(i18n::t("new_session"), i18n::t("new_session_text"), false, 4.0);
                self.new_session();
            }
            "/connect" => {
                self.agent = None;
                self.pending.clear();
                self.connect();
            }
            "/heartbeat" => self.queue.push_back((PromptKind::Heartbeat, Self::heartbeat_prompt())),
            "/settings" => {
                self.settings_open = !self.settings_open;
                self.settings_filter.clear();
            }
            "/prompt" => self.desk.typing = true,
            // "/open <tile-id>": opens a tile in the detail view (for scripts and the agent).
            _ if text.starts_with("/open ") => {
                let id = text["/open ".len()..].trim().to_string();
                if !self.open_tile(&id) {
                    log::info!("[open] {id}: nothing more to show, not expanded");
                }
            }
            // "/close": closes the focus view and any open menu (for scripts and the agent).
            "/close" => {
                if let Some(ex) = self.desk.expanded.as_mut() {
                    ex.closing = true;
                }
                self.desk.menu = None;
            }
            // "/refer <tile-id>": attaches a tile to the next message (same as right click > refer in chat).
            _ if text.starts_with("/refer ") => {
                let id = text["/refer ".len()..].trim().to_string();
                if self.canvas.views.contains_key(&id) {
                    self.refer(&id);
                }
            }
            // "/menu <tile-id>" or "/menu desktop": opens a context menu (scripts, tests, accessibility).
            _ if text.starts_with("/menu ") => {
                let target = text["/menu ".len()..].trim().to_string();
                if target == "desktop" {
                    self.desktop_menu(400.0, 300.0);
                } else if let Some((x, y)) = self.desk.tile_center(&target) {
                    self.tile_menu(&target, x, y);
                }
            }
            "/edit" => {
                self.desk.edit = !self.desk.edit;
                self.desk.selected = None;
            }
            _ => self.user_prompt(text),
        }
    }

    /// Sends a message from the user (typed, or a button in a generated tile) to the agent.
    pub(crate) fn user_prompt(&mut self, text: String) {
        // The QUEUED notice never covers an alert (a permission ask must stay visible until answered).
        let alert_up = self.caption.as_ref().map_or(false, |c| c.alert && c.visible());
        if (self.state != AgentState::Idle || self.session_id.is_none()) && !alert_up {
            self.show_caption(i18n::t("queued"), &text, false, 3.0);
        }
        self.queue.push_back((PromptKind::User, text));
    }

    /// Inbox, timeout and heartbeat; sends the next queued message when the agent is idle.
    /// Returns true when it changed something visible.
    fn tick_background(&mut self) -> bool {
        let mut changed = false;
        if self.last_inbox.elapsed().as_millis() >= 500 {
            self.last_inbox = Instant::now();
            let path = inbox_file();
            if let Ok(text) = std::fs::read_to_string(&path) {
                let _ = std::fs::remove_file(&path);
                for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
                    log::info!("[inbox] {line}");
                    self.command_or_prompt(line.to_string());
                    changed = true;
                }
            }
        }
        // Timeout: if the agent sends nothing for a long time, cancel the prompt and warn.
        if self.state == AgentState::Thinking && self.last_activity.elapsed() >= PROMPT_TIMEOUT {
            if let (Some(agent), Some(sid)) = (self.agent.as_mut(), self.session_id.clone()) {
                agent.notify("session/cancel", json!({ "sessionId": sid }));
            }
            self.pending.retain(|_, p| !matches!(p, Pending::Prompt));
            self.state = AgentState::Idle;
            self.streaming = None;
            self.end_building();
            self.show_caption(i18n::t("timeout_title"), i18n::t("timeout_text"), true, 0.0);
            changed = true;
        }
        if self.last_purge.elapsed() >= Duration::from_secs(3600) {
            self.last_purge = Instant::now();
            attic::purge();
        }
        if self.last_heartbeat.elapsed() >= self.heartbeat_every {
            self.last_heartbeat = Instant::now();
            if !self.queue.iter().any(|(k, _)| *k == PromptKind::Heartbeat) {
                self.queue.push_back((PromptKind::Heartbeat, Self::heartbeat_prompt()));
            }
        }
        if self.state == AgentState::Idle && self.session_id.is_some() {
            if let Some((kind, next)) = self.queue.pop_front() {
                if kind == PromptKind::User {
                    self.messages.push((Role::User, next.clone()));
                    let shown = next.split("\n\n[").next().unwrap_or(&next).to_string();
                    self.show_caption(i18n::t("you"), &shown, false, 0.0);
                }
                if kind == PromptKind::Heartbeat {
                    self.last_heartbeat = Instant::now();
                }
                self.send_prompt(kind, &next);
                changed = true;
            }
        }
        changed
    }

    fn on_key(&mut self, ev: &KeyDownEvent, cx: &mut Context<Self>) {
        let ks = &ev.keystroke;
        let m = &ks.modifiers;
        let key = ks.key.as_str();

        if key == "q" && m.control && m.shift {
            cx.quit();
            return;
        }
        if key == "d" && m.control && m.shift {
            self.show_stats = !self.show_stats;
            cx.notify();
            return;
        }
        if key == "," && m.control {
            self.settings_open = !self.settings_open;
            self.settings_filter.clear();
            cx.notify();
            return;
        }
        if self.settings_open && self.permission.is_none() {
            match key {
                "escape" => {
                    self.settings_open = false;
                    self.settings_filter.clear();
                }
                "backspace" => {
                    self.settings_filter.pop();
                }
                _ => {
                    if !(m.control || m.platform || m.alt) {
                        if let Some(ch) = &ks.key_char {
                            if !ch.chars().all(char::is_control) {
                                self.settings_filter.push_str(ch);
                            }
                        }
                    }
                }
            }
            cx.notify();
            return;
        }
        if key == "e" && m.control {
            self.desk.edit = !self.desk.edit;
            self.desk.selected = None;
            cx.notify();
            return;
        }
        if self.permission.is_some() {
            match key {
                "enter" => self.answer_permission(true),
                "escape" => self.answer_permission(false),
                _ => {}
            }
            cx.notify();
            return;
        }
        if key == "enter" && (m.platform || m.control) {
            self.desk.typing = !self.desk.typing;
            cx.notify();
            return;
        }
        if self.desk.menu.is_some() && key == "escape" {
            self.desk.menu = None;
            cx.notify();
            return;
        }
        if matches!(key, "tab" | "enter") {
            if let Some((id, _)) = self.mention_matches().into_iter().next() {
                self.pick_mention(&id);
                cx.notify();
                return;
            }
        }
        if key == "backspace" && self.desk.typing && self.input.is_empty() && !self.refs.is_empty() {
            // Two steps, so nothing disappears by accident: arm (red), then remove.
            if self.desk.armed_ref {
                self.refs.pop();
                self.desk.armed_ref = false;
            } else {
                self.desk.armed_ref = true;
            }
            cx.notify();
            return;
        }
        self.desk.armed_ref = false;
        match key {
            "escape" => {
                if let Some(ex) = self.desk.expanded.as_mut() {
                    ex.closing = true;
                } else if self.desk.typing {
                    self.desk.typing = false;
                    self.input.clear();
                    self.refs.clear();
                } else if self.desk.edit {
                    self.desk.edit = false;
                    self.desk.selected = None;
                } else {
                    self.caption = None;
                }
            }
            "enter" if self.desk.typing => self.submit(),
            "backspace" if self.desk.typing => {
                self.input.pop();
            }
            "up" | "pageup" => self.desk.target_scroll -= 300.0,
            "down" | "pagedown" => self.desk.target_scroll += 300.0,
            _ => {
                if !(m.control || m.platform || m.alt) {
                    if let Some(ch) = &ks.key_char {
                        if !ch.chars().all(char::is_control) {
                            self.desk.typing = true;
                            self.input.push_str(ch);
                        }
                    }
                }
            }
        }
        cx.notify();
    }
}

/// Frames per second for the dock while nothing moves except the idle orb (OS_IDLE_FPS).
/// Default 30; 12 when there is no GPU render node (e.g. a Hyper-V VM), where the shell and the
/// compositor both draw on the CPU and every dock frame also costs a compositor redraw.
fn idle_fps() -> u64 {
    static FPS: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *FPS.get_or_init(|| {
        if let Some(v) = std::env::var("OS_IDLE_FPS").ok().and_then(|s| s.parse::<u64>().ok()) {
            return v.clamp(1, 120);
        }
        let has_gpu = std::fs::read_dir("/dev/dri")
            .map(|d| d.flatten().any(|e| e.file_name().to_string_lossy().starts_with("renderD")))
            .unwrap_or(true);
        if has_gpu { 30 } else { 12 }
    })
}

/// The dock surface has its own view, so its animation frames redraw only the dock
/// and never the full-screen desktop (which matters a lot when rendering on the CPU).
pub struct DockView {
    shell: gpui::Entity<Shell>,
    tick_pending: bool,
}

impl Render for DockView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (root, busy) = self.shell.update(cx, |shell, cx| {
            let root = shell.render_root(Part::Dock, window, cx);
            (root, shell.dock_busy())
        });
        if busy {
            window.request_animation_frame();
        } else if !self.tick_pending {
            // Idle: a steady, lower frame rate is enough for the slowly turning orb (faster while a caption types out).
            self.tick_pending = true;
            let ms = self.shell.read(cx).dock_tick_ms();
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_millis(ms)).await;
                let _ = this.update(cx, |view, cx| {
                    view.tick_pending = false;
                    cx.notify();
                });
            })
            .detach();
        }
        root
    }
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // With layer-shell the dock is a DockView; this view only draws the desktop (or everything in one window).
        let part = if self.dock_window.is_some() { Part::Desktop } else { Part::All };
        self.stats.tick();
        let root = self.render_root(part, window, cx);
        // Redraw every frame only while something moves; otherwise the 20 Hz ticker refreshes it a few times a second.
        if part == Part::All || self.desk.busy {
            window.request_animation_frame();
        }
        root
    }
}

impl Shell {
    /// Shared state (agent, inbox, heartbeat, tiles, data sources). Driven by a 20 Hz ticker, not by frames.
    /// Returns true when something visible changed.
    fn tick_shared(&mut self) -> bool {
        let mut changed = self.poll_agent();
        changed |= self.tick_background();
        self.sys.tick();
        self.running.tick();
        let before = (self.canvas.views.len(), self.canvas.views.values().map(|v| v.changed_at).max());
        let added = self.canvas.scan();
        // The first scan reports everything on disk as "added": only later arrivals print in.
        let fresh = self.canvas.scans > 1;
        for id in added {
            log::info!("[canvas] new tile: {id}");
            changed = true;
            if fresh {
                self.desk.born.insert(id, Instant::now());
                self.end_building();
            }
        }
        if (self.canvas.views.len(), self.canvas.views.values().map(|v| v.changed_at).max()) != before {
            changed = true; // a tile was rewritten or removed
        }
        self.desk.born.retain(|_, t| t.elapsed().as_secs_f32() < 1.0);
        // Data-bound tiles refresh themselves; the agent is not involved.
        let sources: std::collections::BTreeMap<String, serde_json::Value> =
            self.canvas.views.iter().filter_map(|(id, v)| v.source.clone().map(|s| (id.clone(), s))).collect();
        for id in self.sources.tick(&sources) {
            if let Some(v) = self.canvas.views.get_mut(&id) {
                v.changed_at = std::time::Instant::now();
                changed = true;
            }
        }
        changed
    }

    /// Dock timer interval when it is not animating: the idle orb rate, 50 ms while a caption types out.
    pub(crate) fn dock_tick_ms(&self) -> u64 {
        let idle = 1000 / idle_fps();
        let typing_out = self.caption.as_ref().map_or(false, |c| c.visible() && c.revealed(self.desk.caption_window) < c.text.chars().count());
        if typing_out { idle.min(50) } else { idle }
    }

    fn render_root(&mut self, part: Part, window: &mut Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        match part {
            Part::Dock => self.desk.dock_focused = self.dock_focus.is_focused(window),
            _ => self.desk.desktop_focused = self.focus.is_focused(window),
        }
        let layers = self.render_part(part, window, cx);
        if part == Part::Dock {
            // Only the visible dock parts take pointer input; the rest clicks through.
            let region: Vec<Bounds<gpui::Pixels>> =
                self.desk.hit.iter().map(|(x, y, w, h)| Bounds::new(point(px(*x), px(*y)), size(px(*w), px(*h)))).collect();
            window.set_input_region(Some(&region));
        }

        let focus = if part == Part::Dock { &self.dock_focus } else { &self.focus };
        let mut root = div()
            .id("os-shell")
            .track_focus(focus)
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _window, cx| this.on_key(ev, cx)))
            .size_full()
            .relative()
            .overflow_hidden()
            .font_family(style::sans())
            .text_color(style::text())
            .children(layers);
        // A left click that nothing else took closes an open context menu.
        root = root.on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _e: &MouseDownEvent, _w, cx| {
                if this.desk.menu.take().is_some() {
                    cx.notify();
                }
            }),
        );
        if part != Part::Dock {
            root = root
                .bg(style::bg())
                .on_scroll_wheel(cx.listener(|this, ev: &ScrollWheelEvent, _window, cx| this.on_scroll(ev, cx)))
                .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _w, cx| {
                    let changed = if e.pressed_button == Some(MouseButton::Left) {
                        this.drag_move(desktop::pixels(e.position.x), desktop::pixels(e.position.y))
                    } else {
                        // Released outside the window.
                        this.drag_end()
                    };
                    if changed {
                        cx.notify();
                    }
                }))
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|this, _e: &MouseUpEvent, _w, cx| {
                        if this.drag_end() {
                            cx.notify();
                        }
                    }),
                )
                // Right click on empty desktop (tiles stop the event themselves).
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(|this, e: &MouseDownEvent, _w, cx| {
                        this.desktop_menu(desktop::pixels(e.position.x), desktop::pixels(e.position.y));
                        cx.notify();
                    }),
                );
        }
        if self.show_stats && part != Part::Dock {
            root = root.child(
                div()
                    .absolute()
                    .bottom(px(12.0))
                    .left(px(20.0))
                    .font_family(style::mono())
                    .text_size(px(10.0))
                    .text_color(style::faint())
                    .child(format!("{} · AGENT {}", self.stats.text, self.agent_cmd.to_uppercase())),
            );
        }
        root.into_any_element()
    }
}

/// Opens the desktop and the dock as layer-shell surfaces (Hyprland / wlroots compositors).
#[cfg(target_os = "linux")]
fn open_layer_windows(cx: &mut App, shell: gpui::Entity<Shell>) -> bool {
    use gpui::layer_shell::{Anchor, KeyboardInteractivity, Layer, LayerShellOptions};
    use gpui::WindowKind;

    if std::env::var("WAYLAND_DISPLAY").is_err() || std::env::var("OS_SINGLE_WINDOW").is_ok() {
        return false;
    }
    let screen = cx.primary_display().map(|d| d.bounds().size).unwrap_or(size(px(1920.0), px(1080.0)));
    const DOCK_H: f32 = 760.0;

    let desktop = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(point(px(0.0), px(0.0)), screen))),
        kind: WindowKind::LayerShell(LayerShellOptions {
            namespace: "os-desktop".into(),
            layer: Layer::Background,
            anchor: Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT,
            exclusive_zone: Some(px(-1.0)),
            keyboard_interactivity: KeyboardInteractivity::OnDemand,
            ..Default::default()
        }),
        ..Default::default()
    };
    let s = shell.clone();
    if cx
        .open_window(desktop, move |window, cx| {
            window.focus(&s.read(cx).focus.clone(), cx);
            s
        })
        .is_err()
    {
        log::warn!("layer-shell is not available; falling back to a single window");
        return false;
    }

    let dock = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(point(px(0.0), px(0.0)), size(screen.width, px(DOCK_H))))),
        kind: WindowKind::LayerShell(LayerShellOptions {
            namespace: "os-dock".into(),
            layer: Layer::Top,
            anchor: Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT,
            exclusive_zone: Some(px(112.0)),
            keyboard_interactivity: KeyboardInteractivity::OnDemand,
            ..Default::default()
        }),
        window_background: WindowBackgroundAppearance::Transparent,
        ..Default::default()
    };
    let s = shell.clone();
    let _ = cx.open_window(dock, move |window, cx| {
        let handle = window.window_handle();
        s.update(cx, |shell, _| shell.dock_window = Some(handle));
        cx.new(|_| DockView { shell: s, tick_pending: false })
    });
    true
}

#[cfg(not(target_os = "linux"))]
fn open_layer_windows(_cx: &mut App, _shell: gpui::Entity<Shell>) -> bool {
    false
}

fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    gpui_platform::application().run(|cx: &mut App| {
        let shell = cx.new(Shell::new);
        if open_layer_windows(cx, shell.clone()) {
            return;
        }
        let bounds = Bounds::centered(None, size(px(1440.0), px(900.0)), cx);
        let window_bounds =
            if std::env::var("OS_FULLSCREEN").is_ok() { WindowBounds::Fullscreen(bounds) } else { WindowBounds::Windowed(bounds) };
        cx.open_window(WindowOptions { window_bounds: Some(window_bounds), ..Default::default() }, move |window, cx| {
            window.focus(&shell.read(cx).focus.clone(), cx);
            shell
        })
        .unwrap();
    });
}
