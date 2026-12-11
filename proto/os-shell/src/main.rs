// os-shell: the single interface of the LLM-first OS.
// Visual language: Nothing (black and white, dot matrix, a single red) + Teenage Engineering (modules, keys).
// - A vertically scrolling bento-grid desktop; tiles are agent-made artifacts (~/artifacts)
// - A dot-sphere orb in the dock; pressing any key morphs the dock into a text input
// - Agent replies type out in a slim ticker strip above the dock and fade (no chat list)
// - Heartbeat: every OS_HEARTBEAT_SECS (default 600) seconds one turn works the beat's agenda (agenda.rs); none when it is empty
// - Slash commands and the OS inbox: inbox.rs; keyboard: keys.rs; windows and frame pacing: surfaces.rs
// - Under Hyprland (Wayland): two layer-shell surfaces, os-desktop (background) and os-dock (top);
//   elsewhere a single normal window.
// This file holds the shell state and the agent (ACP) session.
#[path = "../../prefix.rs"]
mod prefix;
// os-monitor's readers (/proc, /sys), for the bar's system meter (bar/meter.rs).
#[path = "../../os-monitor/src/collect.rs"]
#[allow(dead_code)]
mod collect;
#[path = "../../os-monitor/src/procs.rs"]
#[allow(dead_code)]
mod procs;
mod acp;
mod agentpolicy;
mod agenda;
mod vault;
mod activity;
mod actions;
mod apps;
mod artifacts;
mod ambient;
mod eyerest;
mod notes;
mod attic;
mod away;
mod backdrop_client;
mod bloom;
mod bar;
mod cachecap;
mod canvas;
mod capture;
mod catalog;
mod childenv;
mod clipboard;
mod companion;
mod cue;
mod cmdgate;
mod secretgate;
mod skillgate;
mod composer;
mod ctl;
mod datasrc;
mod deskmotion;
mod desktop;
mod dictation;
mod dock;
mod dockscale;
mod emoji;
mod escape;
mod expanded;
mod fallback;
mod favicon;
mod fence;
mod field;
mod focus;
mod follow;
mod fx;
mod grab;
mod gravity;
mod recdot;
mod recents;
mod hyprws;
mod i18n;
mod inbox;
mod info;
mod island;
mod keep;
mod keys;
mod keysheet;
mod launcher;
mod navigate;
mod newws;
// The Verb Launcher: the launcher's apps mode (verbui.rs) and its pure parts.
mod answers;
mod findex;
mod keypad;
mod verbs;
mod verbui;
mod layout;
mod ledger;
mod live;
mod liveturn;
mod media;
mod memory;
mod mention;
mod menu;
mod modelerr;
mod notices;
mod notifyd;
mod offline;
mod onboard;
mod onboardui;
mod onboardpw;
mod orb;
mod osd;
mod plan;
mod queue;
mod doorbell;
mod overview;
mod portable;
mod power;
mod poweractions;
mod powermodels;
mod powerwatch;
mod present;
mod presence;
mod rail;
mod reminders;
mod room;
mod jobs;
mod rules;
mod segments;
mod sense;
mod sessions;
mod statefile;
mod settings;
#[cfg(test)]
mod shot;
mod scrub;
mod sfx;
mod skills;
mod starter;
mod surfaces;
mod switcher;
mod tile;
mod tilehist;
mod tilews;
mod tileedit;
mod tileedit_ui;
mod play;
mod views;
mod tileapps;
mod topbar;
mod turn;
mod timeline;
mod tape;
mod tape_ui;
mod voice;
mod wake;
mod workspaces;
mod wsui;
mod wsmenu;
mod wstype;
use os_ui::{dotmatrix, style};

use dock::Caption;
use fx::Fx;
use gpui::{prelude::*, AnyWindowHandle, App, Context, Entity, FocusHandle};
use os_ui::input::TextInput;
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
    /// Another of the OS agent's sessions picked from the recent conversations (sessions.rs).
    SwitchSession,
    ListSessions,
    Prompt,
    SetConfig,
    /// A prompt the shell ended itself (cancelled, `abandon_turn`): its late answer is ignored and the
    /// next prompt waits until it came (at most liveturn.rs `DRAIN` from this moment).
    Abandoned(Instant),
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum PromptKind {
    User,
    Os,
    Heartbeat,
    /// An automation's agent prompt (a scheduled job, jobs.rs), run as its model class.
    Rule(fallback::Task),
    /// The away card's SUMMARISE (away.rs): a background prompt whose reply the card shows.
    Away,
}

struct PermissionAsk {
    id: Value,
    allow: Option<String>,
    reject: Option<String>,
    /// What a session approval covers (see `approval_key`).
    key: String,
    /// When the ask appeared: keys are ignored for a moment so an Enter meant for the prompt can't allow it.
    since: Instant,
    /// The tool call it asks for (its step in the Plan Strip, plan.rs).
    call: Option<String>,
    /// Its number, for the Queue's tickets (queue.rs).
    seq: u64,
    title: String,
    /// The tool's kind (ACP ToolKind) and the path it works on: asks bundle by them in the Queue.
    kind: String,
    path: Option<String>,
    /// A privileged command or a skill write: no session grant covers it.
    must: bool,
    /// What a skill write changes (skillgate.rs), shown under the ask; empty for other asks.
    change: Vec<String>,
}

/// Keys pressed this soon after an ask appears are swallowed.
const PERMISSION_KEY_GUARD: Duration = Duration::from_millis(800);

/// How permission requests are handled (the root-owned agent policy, agentpolicy.rs; Settings writes it
/// through pkexec, the agent cannot): ask every time, ask once per command for this agent session, or
/// allow everything. Privileged commands (sudo, pkexec …) always ask.
#[derive(Clone, Copy, PartialEq)]
enum Approvals {
    Ask,
    Session,
    All,
}

fn approvals_pref() -> Approvals {
    match agentpolicy::load().approvals.as_deref() {
        Some("session") => Approvals::Session,
        Some("all") => Approvals::All,
        _ => Approvals::Ask,
    }
}

/// The unit a session approval covers: the whole command for shell commands (approving `git push`
/// approves exactly that, not `git push --force` or `git status; rm -rf ~`), otherwise the tool's name
/// (its title) and kind.
fn approval_key(tool: &Value) -> String {
    if let Some(cmd) = tool.pointer("/rawInput/command").and_then(|c| c.as_str()) {
        let cmd = cmd.split_whitespace().collect::<Vec<_>>().join(" ");
        return if cmd.is_empty() { "shell".into() } else { format!("$ {cmd}") };
    }
    let kind = tool.get("kind").and_then(|k| k.as_str()).unwrap_or("");
    match tool.get("title").and_then(|t| t.as_str()).filter(|t| !t.is_empty()) {
        Some(title) => format!("{kind}: {title}"),
        None if !kind.is_empty() => kind.to_string(),
        None => "action".into(),
    }
}

/// A request that must always reach the user: a shell command asking for privileges, or a write into a
/// skill (standing instructions for later turns, skillgate.rs).
fn always_ask(tool: &Value) -> bool {
    tool.pointer("/rawInput/command").and_then(|c| c.as_str()).is_some_and(agentpolicy::is_privileged) || skillgate::touches_skill(tool)
}

/// ~/.local/share/os/agent-cwd: the OS agent's own empty working folder.
pub(crate) fn agent_cwd(home: &std::path::Path) -> PathBuf {
    home.join(".local/share/os/agent-cwd")
}

pub(crate) fn home_dir() -> PathBuf {
    std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."))
}

/// The local date (YYYY-MM-DD) the last new-day review was queued for.
fn day_file() -> PathBuf {
    session_file().with_file_name("last_day")
}

/// True once per local date: the first call on a new day records it and answers true. A first run
/// (no file yet) only records the date, so a fresh install doesn't start with a review.
fn day_changed(today: &str) -> bool {
    let path = day_file();
    let last = std::fs::read_to_string(&path).ok();
    if last.as_deref().map(str::trim) == Some(today) {
        return false;
    }
    let _ = std::fs::write(&path, today);
    last.is_some()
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

/// Session ids kept in the list of sessions the shell has opened.
const SESSIONS_KEPT: usize = 200;

/// Appends a session id to the list of every agent session the shell has opened ("sessions" next to
/// the session file, oldest first, no duplicates), so os-agents can list them all under OS.
fn record_session(sid: &str) {
    if sid.is_empty() {
        return;
    }
    let path = session_file().with_file_name("sessions");
    let old = std::fs::read_to_string(&path).unwrap_or_default();
    let mut ids: Vec<&str> = old.lines().map(str::trim).filter(|l| !l.is_empty() && *l != sid).collect();
    ids.push(sid);
    let keep = &ids[ids.len().saturating_sub(SESSIONS_KEPT)..];
    let _ = std::fs::write(&path, keep.join("\n") + "\n");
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

/// os-mcp: OS_MCP_PATH, else next to the shell, else the installed one.
fn os_mcp_path() -> PathBuf {
    let exe_name = if cfg!(windows) { "os-mcp.exe" } else { "os-mcp" };
    let path = std::env::var("OS_MCP_PATH").ok().map(PathBuf::from).or_else(|| {
        let sibling = std::env::current_exe().ok()?.parent()?.join(exe_name);
        sibling.exists().then_some(sibling)
    });
    path.unwrap_or_else(|| PathBuf::from(crate::prefix::bin("os-mcp")))
}

/// MCP servers handed to the agent: the OS's own tools (os-mcp).
fn mcp_servers() -> Value {
    let path = os_mcp_path();
    if !path.exists() {
        log::warn!("os-mcp not found: {}", path.display());
        return json!([]);
    }
    let artifacts = std::env::var("OS_ARTIFACTS").unwrap_or_default();
    let env = if artifacts.is_empty() { json!([]) } else { json!([{ "name": "OS_ARTIFACTS", "value": artifacts }]) };
    json!([{ "name": "os", "command": path.to_string_lossy(), "args": [], "env": env }])
}

pub struct Shell {
    focus: FocusHandle,
    dock_focus: FocusHandle,
    /// Set when the dock runs in its own layer-shell surface.
    dock_window: Option<AnyWindowHandle>,
    start: Instant,
    /// The composer, drawn in the open dock, and the window it is drawn in.
    input: Entity<TextInput>,
    input_window: Option<AnyWindowHandle>,
    /// The ask lock last handed to the input (it follows `permission`).
    input_locked: bool,
    messages: Vec<(Role, String)>,
    state: AgentState,
    stats: surfaces::FrameStats,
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
    /// Asks that arrived while `permission` was open, oldest first.
    asks_waiting: std::collections::VecDeque<PermissionAsk>,
    ask_seq: u64,
    /// The agent takes image blocks in a prompt (ACP `promptCapabilities.image`).
    agent_images: bool,
    /// Approvals granted for this agent session (keys from `approval_key`), and "allow all" for it.
    session_grants: std::collections::HashSet<String>,
    allow_all_session: bool,
    canvas: canvas::Canvas,
    desk: desktop::Desktop,
    /// The companion in the orb well and its speech bubble (companion.rs).
    companion: companion::Companion,
    island: island::Island,
    /// The capture toast and the running screen recording (capture.rs).
    capture: capture::Capture,
    present: present::Present,
    backdrop: backdrop_client::Backdrop,
    queue: VecDeque<(PromptKind, String)>,
    current_kind: PromptKind,
    /// The capture picker (grab.rs).
    grab: grab::Grab,
    /// The dock's microphone key (dictation.rs).
    dictation: dictation::Dictation,
    /// The scrolls the agent wrote: the orb's artifacts key and panel (artifacts.rs).
    artifacts: artifacts::Artifacts,
    caption: Option<Caption>,
    heartbeat_every: Duration,
    last_heartbeat: Instant,
    /// The last workspace suggestion a beat carried (agenda.rs `WS_SCOUT_EVERY`).
    last_ws_scout: Instant,
    /// A new local day waits for the next beat (the agenda's NEW DAY item).
    new_day: bool,
    /// What the heartbeat saw of the note tiles (notes.rs).
    notes: notes::Notes,
    /// The agent's tags on note tiles: what it did from a note's line, tap to undo (ledger.rs).
    note_tags: Vec<ledger::NoteTag>,
    last_heartbeat_done: Option<Instant>,
    running: apps::Running,
    sources: datasrc::Sources,
    /// Buttons' direct actions (`run`) in flight or recently failed.
    actions: actions::Actions,
    /// Tile apps' bridges: pending writes, clipboard reads, countdowns (tileapps.rs).
    tileapps: tileapps::TileApps,
    /// The daily note tiles' sync with their files (vault.rs).
    vault: vault::Mirror,
    /// Tiles that run: ticks, keys, logic and the windows they open (play.rs).
    play: play::Play,
    /// Responsive tiles: the view each tile shows and its fade (views.rs).
    views: views::Fades,
    /// Tiles the user referenced for the next message (right click > refer, or @mention).
    refs: Vec<String>,
    /// The open tile edit sheet (tileedit.rs).
    tile_edit: Option<tileedit::Sheet>,
    /// Files and folders (@mention, drop, /attach) and skills ($mention) attached to the next message.
    files: Vec<mention::FileRef>,
    skill_refs: Vec<skills::Skill>,
    skills: skills::Library,
    picker: mention::Picker,
    last_purge: Instant,
    /// A tool call is running (the orb flattens into its "writing" disc).
    tool_until: Option<Instant>,
    /// Settings the harness exposes (model, thinking level, mode...).
    config: Vec<settings::ConfigOption>,
    settings_open: bool,
    settings_filter: os_ui::keyfield::KeyField,
    /// Whether Hyprland is in the `os-esc` submap as the shell last set it (None: not known, escape.rs).
    esc_submap: Option<bool>,
    /// `/escape` came through the inbox: the state loop closes the top layer (it has the context).
    escape_pending: bool,
    /// Time of the last event from the agent (for the timeout).
    last_activity: Instant,
    /// The running turn's open tool calls: how long it may stay silent (liveturn.rs).
    live: liveturn::Live,
    /// What the agent reported about its token use and cost (shown by the top bar).
    usage: topbar::Usage,
    /// The top bar's view (its own surface under layer-shell, embedded in the single dev window).
    bar: Option<Entity<topbar::Bar>>,
    /// A bar dropdown asked for through the inbox (`/power`), handed to the bar when it next looks.
    bar_request: Option<topbar::Module>,
    /// A window drag started (true) or ended (`/drag`, bar/wsdrop.rs), handed to the bar likewise.
    bar_drag: Option<bool>,
    /// Intent workspaces (workspaces.rs) and their composer session (composer.rs).
    ws: workspaces::Ws,
    composer: composer::Composer,
    /// Turns a model or its provider failed: the modal and its Queue tickets (modelerr.rs).
    model_err: modelerr::ModelErrors,
    /// The running turn's record for tile provenance (turn.rs).
    turn: turn::Turn,
    /// The notification center (notices.rs, the daemon in notifyd.rs).
    notices: notices::Notices,
    /// What the agent did today (ledger.rs).
    ledger: ledger::Ledger,
    /// Each workspace's tile history, with undo and redo (tilehist.rs).
    hist: tilehist::Hist,
    /// The provider refused the agent (offline.rs), the harness log's mark for this turn, and the last
    /// prompt (RETRY sends it again).
    offline: Option<offline::Offline>,
    watch: offline::Watch,
    last_prompt: Option<(PromptKind, String)>,
    /// Provider cool-downs and this turn's refusals (fallback.rs).
    fallback: fallback::Fallback,
    /// The bar's agent dropdown should open on its model list or its TODAY tab.
    bar_agent: Option<topbar::AgentView>,
    /// The workspace overview (overview.rs).
    overview: overview::Overview,
    /// The automations engine thread (rules.rs).
    rules: Option<rules::Rules>,
    /// Scheduled jobs' turns (jobs.rs).
    jobs: jobs::Jobs,
    /// Reminder delivery (reminders.rs).
    reminders: Option<reminders::Reminders>,
    /// Outside coding agents' done / blocked rings (doorbell.rs).
    doorbell: Option<doorbell::Doorbell>,
    /// First-run setup (onboard.rs, onboardui.rs).
    onboard: onboardui::Onboard,
    /// Presence, the away card and the lock-screen state (away.rs); the ambient face (ambient.rs).
    away: away::Away,
    ambient: ambient::Ambient,
    /// The eye-rest break: the screen dims when the eye-rest tile counts out (eyerest.rs).
    eyerest: eyerest::EyeRest,
    /// The focus session (focus.rs).
    focus_session: focus::Focus,
    /// When the state loop and the single window wake next (surfaces.rs, wake.rs).
    pacing: surfaces::Pacing,
    /// The Gravity rail: its switch, what it learned and the ranking around the focused window (rail.rs).
    gravity: rail::Gravity,
}

impl Shell {
    fn new(cx: &mut Context<Self>) -> Self {
        let prefs = settings::load_prefs();
        // Env wins (dev/testing); then the root-owned agent policy; agent.json may only pick a known harness.
        let agent_cmd = std::env::var("OS_AGENT_CMD")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| agentpolicy::agent_cmd(&agentpolicy::load(), prefs.get("agent_cmd").and_then(|v| v.as_str())));
        let heartbeat_secs = std::env::var("OS_HEARTBEAT_SECS")
            .ok()
            .and_then(|s| s.parse().ok())
            .or_else(|| prefs.get("heartbeat_secs").and_then(|v| v.as_u64()))
            .unwrap_or(600)
            .max(60);
        let input = cx.new(|cx| TextInput::new(cx, i18n::t("prompt_placeholder")));
        cx.subscribe(&input, |this, _, event, cx| this.on_input_event(event, cx)).detach();
        let mut shell = Self {
            focus: cx.focus_handle(),
            dock_focus: cx.focus_handle(),
            dock_window: None,
            start: Instant::now(),
            input,
            input_window: None,
            input_locked: false,
            messages: Vec::new(),
            state: AgentState::Connecting,
            stats: surfaces::FrameStats::new(),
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
            asks_waiting: std::collections::VecDeque::new(),
            ask_seq: 0,
            session_grants: std::collections::HashSet::new(),
            allow_all_session: false,
            agent_images: false,
            canvas: canvas::Canvas::new(artifacts_dir()),
            desk: desktop::Desktop::new(),
            companion: companion::Companion::new(),
            island: island::Island::new(),
            capture: capture::Capture::new(),
            grab: grab::Grab::new(),
            dictation: dictation::Dictation::new(),
            artifacts: artifacts::Artifacts::new(),
            present: present::Present,
            backdrop: backdrop_client::Backdrop::new(),
            queue: VecDeque::new(),
            current_kind: PromptKind::Os,
            caption: None,
            heartbeat_every: Duration::from_secs(heartbeat_secs),
            last_heartbeat: Instant::now(),
            last_ws_scout: Instant::now(),
            new_day: false,
            notes: notes::Notes::load(),
            note_tags: Vec::new(),
            last_heartbeat_done: None,
            running: apps::Running::new(),
            sources: datasrc::Sources::new(),
            actions: actions::Actions::new(),
            tileapps: tileapps::TileApps::new(),
            vault: vault::Mirror::default(),
            play: Default::default(),
            views: Default::default(),
            refs: Vec::new(),
            tile_edit: None,
            files: Vec::new(),
            skill_refs: Vec::new(),
            skills: skills::Library::new(),
            picker: mention::Picker::new(),
            last_purge: Instant::now(),
            tool_until: None,
            config: Vec::new(),
            settings_open: false,
            settings_filter: os_ui::keyfield::KeyField::new(),
            // A shell that restarts may have left the submap on: the first look resets it.
            esc_submap: Some(true),
            escape_pending: false,
            last_activity: Instant::now(),
            live: liveturn::Live::default(),
            usage: topbar::Usage::default(),
            bar: None,
            bar_request: None,
            bar_drag: None,
            ws: workspaces::Ws::new(),
            composer: composer::Composer::new(),
            model_err: modelerr::ModelErrors::default(),
            turn: turn::Turn::default(),
            notices: notices::Notices::new(),
            ledger: ledger::Ledger::new(),
            hist: tilehist::Hist::new(),
            offline: None,
            watch: offline::Watch::new(),
            last_prompt: None,
            fallback: fallback::Fallback::load(),
            bar_agent: None,
            overview: overview::Overview::new(),
            rules: None,
            jobs: jobs::Jobs::default(),
            reminders: None,
            doorbell: None,
            onboard: onboardui::Onboard::new(),
            away: away::Away::default(),
            ambient: ambient::Ambient::default(),
            eyerest: eyerest::EyeRest::default(),
            focus_session: focus::Focus::load(),
            pacing: surfaces::Pacing::default(),
            gravity: rail::Gravity::new(),
        };
        attic::purge();
        shell.fx(Fx::Birth, None);
        shell.connect();
        shell.start_rules();
        shell.start_reminders();
        shell.start_doorbell();
        shell.start_onboarding();
        shell.scan_skills(cx);
        surfaces::start_ticker(cx);
        shell
    }

    /// The agent's state as the screen shows it (the orb, the companion, the backdrop).
    pub(crate) fn shown_state(&self) -> AgentState {
        shown_state(self.state, self.loading)
    }

    /// The agent's turn is over (or broke off): no tile is being built any more.
    fn end_building(&mut self) {
        self.desk.building = None;
    }

    /// The running turn is over without its normal end (a timeout, a refusal, an error, the agent gone):
    /// no reply streams, no tile is being built, no tool runs and the Plan Strip folds as stopped.
    pub(crate) fn turn_broke(&mut self) {
        self.streaming = None;
        self.end_building();
        self.tool_until = None;
        self.live.end();
        if let Some(r) = self.island.plan.finish(false, Instant::now()) {
            self.queue_receipt(&r, "");
        }
    }

    /// The shell ends the running turn itself: the harness is told to cancel it, open asks are answered
    /// as cancelled and its request is kept as abandoned, so its late answer and output are ignored and
    /// the next prompt waits until it ended (`draining`). The caller sets the state that follows.
    pub(crate) fn abandon_turn(&mut self) {
        let running: Vec<u64> = self.pending.iter().filter(|(_, p)| matches!(p, Pending::Prompt)).map(|(id, _)| *id).collect();
        if !running.is_empty() {
            if let (Some(agent), Some(sid)) = (self.agent.as_mut(), self.session_id.clone()) {
                agent.notify("session/cancel", json!({ "sessionId": sid }));
            }
            let now = Instant::now();
            for id in running {
                self.pending.insert(id, Pending::Abandoned(now));
            }
        }
        self.cancel_asks();
        self.turn_broke();
    }

    /// A turn the shell cancelled has not ended yet.
    pub(crate) fn draining(&self) -> bool {
        let now = Instant::now();
        self.pending.values().any(|p| matches!(p, Pending::Abandoned(at) if liveturn::draining(*at, now)))
    }

    /// A prompt may go out now: the agent is idle in a session, no model change is under way and no
    /// cancelled turn is still ending (two turns never run in one session at once).
    pub(crate) fn agent_ready(&self) -> bool {
        self.state == AgentState::Idle && self.session_id.is_some() && !self.pending.values().any(|p| matches!(p, Pending::SetConfig)) && !self.draining()
    }

    fn sys(&mut self, text: impl Into<String>) {
        let text = text.into();
        log::info!("[system] {text}");
        self.messages.push((Role::System, text));
        self.streaming = None;
    }

    fn connect(&mut self) {
        // A fresh harness gets a fresh chance: a refusal is only known again when it happens again.
        self.offline = None;
        self.sys(format!("connecting to agent: {}", self.agent_cmd));
        let dir = PathBuf::from(Self::cwd());
        let _ = std::fs::create_dir_all(&dir);
        match acp::Client::spawn(&self.agent_cmd, &fallback::agent_env(&self.agent_cmd), Some(&dir)) {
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
                self.fx(Fx::Error, None);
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

    /// The agent's working folder: an empty one of its own, not ~, so a planted ~/opencode.json,
    /// ~/.opencode/ or ~/AGENTS.md is not project config (the agent still reaches ~ by absolute paths).
    fn cwd() -> String {
        agent_cwd(&home_dir()).to_string_lossy().into_owned()
    }

    fn new_session(&mut self) {
        self.reset_approvals();
        self.request("session/new", json!({ "cwd": Self::cwd(), "mcpServers": mcp_servers() }), Pending::NewSession);
        self.state = AgentState::Connecting;
    }

    fn send_prompt(&mut self, kind: PromptKind, text: &str) {
        let Some(sid) = self.session_id.clone() else { return };
        self.streaming = None;
        self.current_kind = kind;
        self.job_started(kind, text);
        self.begin_turn(kind, text);
        self.remember_prompt(kind, text);
        self.fallback.begin(text);
        self.watch.start();
        self.live.begin();
        // Every prompt carries the desktop and the local time, so a turn starts building instead of listing.
        let text = format!("{text}\n\n{}{}", self.desktop_context(kind), memory::context(kind, text));
        // Attached images go as image blocks (mention.rs); an agent without images gets their paths.
        let (blocks, no_images) = mention::prompt_blocks(&text, self.agent_images);
        self.request("session/prompt", json!({ "sessionId": sid, "prompt": blocks }), Pending::Prompt);
        self.state = AgentState::Thinking;
        self.last_activity = Instant::now();
        match kind {
            PromptKind::Heartbeat => self.show_caption(i18n::t("heartbeat"), i18n::t("heartbeat_reviewing"), false, 0.0),
            PromptKind::User if no_images => self.show_caption(i18n::t("agent"), i18n::t("agent_no_images"), false, 0.0),
            PromptKind::User => {
                self.companion.turn_start(Instant::now());
                self.show_caption(i18n::t("agent"), "…", false, 0.0)
            }
            PromptKind::Rule(_) => self.show_caption(i18n::t("automation"), "…", false, 0.0),
            PromptKind::Os | PromptKind::Away => {}
        }
    }

    fn boot_prompt(&self) -> String {
        format!(
            "[OS] You are the agent of this computer's operating system (an LLM-first OS). This is not a chat app: \
             the user sees you as a desktop. Your replies appear on screen as a one-line caption, so always keep them \
             short (1-2 sentences) and reply in {lang}. Put longer content, lists and data on the desktop as tiles with \
             render_ui. The system just booted on machine '{host}'. Every message ends with the desktop and the local \
             time ([OS context]), so you never need list_ui or `date` for them. An empty desktop is the intended start: \
             leave it empty until the user asks for something. The top bar already shows the time and date, so never \
             add a clock or date tile unless the user asks for one. A question or a request for ideas gets a proposal \
             (offer_choices), never tiles nobody asked for. Replies are plain sentences without — or · chains. Greet \
             the user in one short sentence. Render results are already linted: never preview tiles or take screenshots. \
             Tiles are a layer under the windows: a catalog widget first (tile_catalog, then tile_kit {{entry}} or tile_spec to adapt it), sized to their content, icon-first keys; \
             the OS floats a window a tile opens and follows it to its workspace. \
             House rule: never delete anything with rm; \
             whatever is finished, temporary or replaced (files, apps, tiles) goes to the attic with the discard tool \
             (it is purged automatically after a few days). Anything that should happen again or on an event \
             (\"every weekday at 9…\", \"when I open Steam…\", \"when a PDF lands in Downloads…\") is an automation \
             rule: rule_create, never a reminder or a script. Work the user wants you to do on a schedule (\"every \
             morning brief me\", \"each Friday summarise my week into a note\") is a scheduled job: a rule with a \
             time trigger, an agent action and a job block (model class, where the result goes, quiet hours); \
             messages that start with [OS scheduled job] are those runs. When the user mentions a dated plan              (\"I'm meeting Ahmet at 6 pm\", \"dentist on Friday at 3\"), add it to their real calendar with calendar_add when a              calendar account is connected (it syncs to their phone; calendar_list shows what is there), else put it on the tile              that holds such things (remind for the Today tile, day_note for the day); either way say where it went. When the user says something that belongs on a tile they have (a task, a plan, a              number to track), prefer that tile's action (tile_act; [OS context] lists each tile's actions) over a              reply or a new tile, and say briefly what was done.{memory}",
            lang = i18n::lang_name(),
            host = host_name(),
            memory = memory::boot_lines()
        )
    }

    /// The first prompt of a session loaded after a restart (every update of the shell restarts it): a
    /// greeting only. The conversation it follows is history; stale tiles are the heartbeat's work.
    fn restart_prompt() -> String {
        format!(
            "[OS event] The shell restarted. The conversation above is history: nothing from it is running now, \
             so do not resume, repeat or check earlier work, and call no tools in this turn. Greet the user again \
             in one short sentence, in {}, and wait for their next request.",
            i18n::lang_name()
        )
    }

    /// The beat's agenda (agenda.rs): only the checks that have something to look at. `force` (the
    /// /heartbeat command) reviews the static tiles even when the timer would not.
    fn agenda(&mut self, force: bool) -> Vec<agenda::Item> {
        let now = Instant::now();
        let mut items = Vec::new();
        if let Some(lines) = self.notes_due(now) {
            items.push(agenda::notes(&lines));
        }
        let stale = self.stale_tiles();
        if !stale.is_empty() && (force || self.heartbeat_now().is_some_and(|every| self.last_heartbeat.elapsed() >= every)) {
            items.push(agenda::stale(&stale));
        }
        if std::mem::take(&mut self.new_day) {
            items.push(agenda::new_day(os_memory::enabled(), &memory::due_list()));
        }
        if let Some(ws) = self.scout_item() {
            self.last_ws_scout = now;
            items.push(ws);
        }
        items
    }

    /// The NOTES item's lines: note tiles saved, then still for a while, with lines the agent has not
    /// seen (notes.rs). Taken tiles are marked handled; a small edit waits for more.
    fn notes_due(&mut self, now: Instant) -> Option<Vec<String>> {
        if self.away.presence.since().is_some() {
            return None;
        }
        let saved: Vec<(String, Instant)> = self.canvas.saved.borrow().iter().map(|(k, v)| (k.clone(), *v)).collect();
        let mut reviews = Vec::new();
        for (id, at) in saved {
            let Some(v) = self.canvas.views.get(&id) else {
                self.canvas.saved.borrow_mut().remove(&id);
                continue;
            };
            if !notes::due(at, self.notes.reviewed.get(&id).copied(), now) {
                continue;
            }
            self.canvas.saved.borrow_mut().remove(&id);
            let keys = notes::text_keys(v.kit["id"].as_str().unwrap_or(""), &v.user_text, &v.state);
            if keys.is_empty() {
                continue;
            }
            let lines = notes::lines(&v.state, &keys);
            let d = notes::diff(&lines, &self.notes.seen(&id));
            if !notes::worth(&d) {
                continue;
            }
            reviews.push(notes::Review { id: id.clone(), title: v.title.clone(), new: d.new, note: lines.clone() });
            self.notes.handled(&id, &lines, now);
        }
        let ids: Vec<&String> = self.canvas.views.keys().collect();
        self.notes.keep_only(&ids);
        (!reviews.is_empty()).then(|| notes::body(&reviews))
    }

    /// Global tiles that show static data: live tiles refresh themselves and workspace tiles are managed
    /// by their workspace.
    fn stale_tiles(&self) -> Vec<String> {
        self.canvas
            .views
            .iter()
            .filter(|(_, v)| v.source.is_none() && v.workspace.is_none() && !v.deck)
            .take(40)
            .map(|(id, v)| format!("{id} {} static, {} min old", fence::quote(&v.title), v.modified.elapsed().map_or(0, |d| d.as_secs() / 60)))
            .collect()
    }

    /// The WORKSPACE SUGGESTION item, when one is due (agenda.rs `scout_due`). The OS agent has no
    /// workspace_list: the shell tells it what exists.
    fn scout_item(&self) -> Option<agenda::Item> {
        let defs = &self.ws.defs;
        let names: Vec<String> = defs.iter().map(|d| d.name.clone()).collect();
        let pending = os_wsfiles::proposals().into_iter().filter(|p| !names.contains(&p.name)).count();
        if !agenda::scout_due(self.last_ws_scout.elapsed(), pending, defs.len()) {
            return None;
        }
        let free = (1..=9).find(|i| !defs.iter().any(|d| d.index == *i))?;
        let have: Vec<String> = defs.iter().map(|d| format!("- {} ({}): {}", fence::quote(&d.label_en), d.name, fence::quote(&d.brief))).collect();
        Some(agenda::workspace(&have, free))
    }

    /// A beat: the agenda becomes one heartbeat turn, or nothing when it is empty. A focus session holds
    /// it (the new day and the marked notes wait for the next beat after it).
    /// The timed heartbeat's interval now (power.rs: slower on battery); None: no timed beat now.
    fn heartbeat_now(&self) -> Option<Duration> {
        power::heartbeat_every(self.heartbeat_every, power::mode(), self.away.presence.locked())
    }

    fn beat(&mut self, force: bool) {
        if self.session_id.is_none() || self.focus_session.holds() || self.queue.iter().any(|(k, _)| *k == PromptKind::Heartbeat) {
            return;
        }
        let items = self.agenda(force);
        self.last_heartbeat = Instant::now();
        if let Some(p) = agenda::prompt(&items, i18n::lang_name()) {
            self.queue.push_back((PromptKind::Heartbeat, p));
        }
    }

    /// What the agent would otherwise ask list_ui and `date` for: the local time, what the top bar shows,
    /// every tile on screen (id, title, size, what it shows: its recipe or its spec's root component, live
    /// or the age of a static tile) and the ids of other workspaces' tiles. A user's turn also carries the
    /// intent rules: the model reads them every turn there.
    fn desktop_context(&self, kind: PromptKind) -> String {
        let shown = self.ws_shown(&self.canvas.order);
        let tiles: Vec<String> = shown
            .iter()
            .filter_map(|id| self.canvas.views.get(id).map(|v| (id, v)))
            .take(40)
            .map(|(id, v)| {
                let (w, h) = self.canvas.size_of(id);
                let what = match &v.recipe {
                    Some(r) => format!("recipe {r}"),
                    None => format!("spec {}", v.spec["type"].as_str().unwrap_or("?")),
                };
                let state = match &v.source {
                    Some(_) => "live".to_string(),
                    None => format!("static, {} min old", v.modified.elapsed().map_or(0, |d| d.as_secs() / 60)),
                };
                let ws = v.workspace.as_deref().map(|w| format!(", workspace {w}")).unwrap_or_default();
                let pin = if self.canvas.keep.is_pinned(id) { ", pinned" } else { "" };
                let extra = tile_extra(v.kit["id"].as_str().unwrap_or(""), &v.acts);
                format!("{id} \"{}\" {w}x{h} {what}, {state}{ws}{pin}{extra}", v.title)
            })
            .collect();
        let desktop = if tiles.is_empty() { "no agent tiles".to_string() } else { tiles.join("; ") };
        // A workspace that hides global tiles takes the new ones.
        let on = self
            .ws
            .current()
            .map(|d| {
                let own = if d.kind == crate::wstype::WsType::Apps {
                    ", an app workspace: its desktop shows no tiles"
                } else if d.show_global {
                    ""
                } else {
                    ", new tiles go to it"
                };
                format!(" (workspace {}{own})", d.name)
            })
            .unwrap_or_default();
        let mut out = format!(
            "[OS context] Local time {}. The top bar shows the time, date and status (network, sound, battery, \
             weather). Desktop{on}: {desktop}.",
            chrono::Local::now().format("%a %-d %b %Y %H:%M")
        );
        let elsewhere: Vec<&str> = self.canvas.views.keys().filter(|id| !shown.contains(id)).map(String::as_str).take(40).collect();
        if !elsewhere.is_empty() {
            out.push_str(&format!(" Other workspaces: {}.", elsewhere.join(", ")));
        }
        // The workspace on screen may say how the agent works there (its definition's `agent`).
        if let Some(d) = self.ws.current() {
            out.push_str(&d.agent_line());
        }
        if kind == PromptKind::User {
            out.push_str(
                " Rules: a question or a request for ideas (\"what could we add?\") is answered, not acted on: \
                 propose 2-4 things that are not on screen or in the top bar with offer_choices and build only \
                 the one the user picks. A command (\"add a clock\") is done directly; several tiles or a dashboard \
                 is one render_many call, then a one-line reply. Never add a tile that shows what a listed tile \
                 shows; update that tile. Something that belongs on a tile the user has (a task, a plan, a number)                  goes there with its action (tile_act). Replies are plain sentences without — or · chains.",
            );
        }
        if let Some(focus) = self.focus_context() {
            out.push_str(&focus);
        }
        out
    }

    fn caption_label(&self) -> &'static str {
        if self.current_kind == PromptKind::Heartbeat { i18n::t("heartbeat") } else { i18n::t("agent") }
    }

    fn on_response(&mut self, kind: Pending, result: Option<Value>, error: Option<Value>) {
        if let Pending::Abandoned(_) = kind {
            let how = result.as_ref().and_then(|r| r.get("stopReason")).and_then(|r| r.as_str()).unwrap_or(if error.is_some() { "error" } else { "?" });
            log::info!("[prompt late] a turn the shell cancelled ended ({how}); its answer is ignored");
            return;
        }
        if let Some(err) = error {
            let msg = err.get("message").and_then(|m| m.as_str()).unwrap_or("unknown error").to_string();
            match kind {
                Pending::LoadSession => {
                    self.sys(format!("could not load previous session ({msg}), opening a new one"));
                    self.loading = false;
                    self.new_session();
                }
                Pending::SwitchSession => self.switch_failed(&msg),
                // No list from this harness: the shell's own digests make it.
                Pending::ListSessions => self.on_session_list(None),
                Pending::Prompt if offline::classify(&msg).is_some() => {
                    self.sys(format!("agent error: {msg}"));
                    self.refused(offline::classify(&msg).expect("a refusal"));
                }
                // A setting the harness refused: said, and a turn that runs goes on.
                Pending::SetConfig => {
                    self.sys(format!("agent error: {msg}"));
                    self.show_caption(i18n::t("error"), &msg, true, 8.0);
                    self.fx(Fx::Error, None);
                }
                Pending::Prompt => {
                    self.sys(format!("agent error: {msg}"));
                    self.turn_broke();
                    self.show_caption(i18n::t("error"), &msg, true, 8.0);
                    self.fx(Fx::Error, None);
                    self.companion.error(Instant::now());
                    self.state = AgentState::Idle;
                }
                _ => {
                    self.sys(format!("agent error: {msg}"));
                    self.show_caption(i18n::t("error"), &msg, true, 8.0);
                    self.fx(Fx::Error, None);
                    self.companion.error(Instant::now());
                    self.state = AgentState::Idle;
                }
            }
            return;
        }
        let result = result.unwrap_or(Value::Null);
        match kind {
            Pending::Initialize => {
                (self.can_load, self.agent_images) = capabilities(&result);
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
                record_session(&sid);
                self.session_id = Some(sid);
                self.usage = topbar::Usage::default();
                self.on_config_options(&result["configOptions"]);
                self.sys("new session opened");
                // First-run setup holds it until it ends (onboardui.rs).
                self.session_prompt(onboardui::Held::Boot);
            }
            Pending::LoadSession => {
                self.loaded_replay(&result);
                self.sys("session loaded");
                self.session_prompt(onboardui::Held::Restart);
            }
            Pending::SwitchSession => self.on_switched(&result),
            Pending::ListSessions => self.on_session_list(Some(&result)),
            Pending::Abandoned(_) => {}
            Pending::Prompt => {
                self.live.end();
                let reply = self.streaming.map(|i| self.messages[i].1.trim().to_string()).unwrap_or_default();
                log::info!("[agent] {reply}");
                let reason = result.get("stopReason").and_then(|r| r.as_str()).unwrap_or("?");
                log::info!("[prompt done] stopReason={reason}");
                if let Some(usage) = result.get("usage") {
                    self.usage.on_turn(usage);
                    self.write_usage();
                }
                // The Plan Strip folds into its receipt; the turn is a DONE ticket in the Queue.
                if let Some(r) = self.island.plan.finish(reason == "end_turn", Instant::now()) {
                    self.queue_receipt(&r, &reply);
                }
                let label = self.caption_label();
                if self.current_kind == PromptKind::Heartbeat {
                    self.last_heartbeat_done = Some(Instant::now());
                }
                self.away_turn_ended(self.current_kind, &reply);
                self.companion.turn_end(&os_ui::turns::plain(&reply.replace("**", "")), self.current_kind == PromptKind::User, Instant::now());
                // The away card shows its summary itself; a job may deliver its result elsewhere.
                let delivered = self.job_finished(&reply);
                // A turn that did not end by itself says so in one line: as the caption when it left no
                // words, else as a quiet notice under its reply.
                let stopped = stop_note(reason);
                if !reply.is_empty() && self.current_kind != PromptKind::Away && !delivered {
                    let secs = voice::reading_secs(&reply);
                    self.show_caption(label, &reply.replace("**", ""), false, secs);
                    self.fx(Fx::Reply, None);
                    if let Some((head, text)) = stopped {
                        self.agent_notice(&json!({ "text": format!("{}: {}", i18n::t(head), i18n::t(text)), "level": "quiet" }).to_string());
                    }
                } else if let Some((head, text)) = stopped.filter(|_| self.current_kind != PromptKind::Away) {
                    self.show_caption(i18n::t(head), i18n::t(text), false, 4.0);
                } else if let Some(c) = self.caption.as_mut() {
                    c.until = Some(Instant::now() + Duration::from_secs(2));
                }
                self.state = AgentState::Idle;
                self.streaming = None;
                self.end_building();
                self.save_digest();
                // A turn stopped on request left no words for that reason.
                if reply.is_empty() && reason != "cancelled" {
                    self.check_empty_turn();
                }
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
                let current = os_ui::turns::plain(&self.messages[i].1.replace("**", ""));
                // Inside a turn the reply stays until the turn ends; words that arrive outside one (the
                // harness continuing on its own) get their reading time and never hold the caption.
                let secs = if self.state == AgentState::Thinking { 0.0 } else { voice::reading_secs(&current) };
                self.show_caption(self.caption_label(), current.trim(), false, secs);
                self.companion.text(&current, self.current_kind == PromptKind::User, Instant::now());
            }
        }
    }

    /// The OS agent's usage for the Agents app: $XDG_RUNTIME_DIR/os/agent-usage.json (numbers only).
    fn write_usage(&self) {
        let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR").map(|d| std::path::PathBuf::from(d).join("os")) else { return };
        let u = &self.usage;
        let v = json!({
            "session": self.session_id, "used": u.used, "size": u.size,
            "cost": u.cost.as_ref().map(|c| c.0), "currency": u.cost.as_ref().map(|c| c.1.clone()),
            "turn_in": u.turn.map(|t| t.0), "turn_out": u.turn.map(|t| t.1),
        });
        let tmp = dir.join("agent-usage.json.tmp");
        if std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(&tmp, v.to_string())).and_then(|_| std::fs::rename(&tmp, dir.join("agent-usage.json"))).is_err() {
            log::warn!("[usage] could not write agent-usage.json");
        }
    }

    fn on_update(&mut self, params: &Value) {
        let Some(u) = params.get("update") else { return };
        let in_turn = matches!(self.state, AgentState::Thinking | AgentState::Permission);
        if stale_update(params.get("sessionId").and_then(|s| s.as_str()), self.session_id.as_deref(), self.draining(), in_turn) {
            log::debug!("[agent] ignored a late update: {}", u.get("sessionUpdate").and_then(|k| k.as_str()).unwrap_or("?"));
            return;
        }
        let kind = u.get("sessionUpdate").and_then(|k| k.as_str()).unwrap_or("");
        let text = u.pointer("/content/text").and_then(|t| t.as_str()).unwrap_or("");
        if !self.loading {
            self.live.on_update(u);
            // A sign of life: a refusal in the harness log before it was overcome (offline.rs).
            if in_turn && kind != "usage_update" {
                self.watch.heard();
            }
        }
        if kind.starts_with("tool_call") && !self.loading {
            // What a tool call works on glows (presence.rs); a tile it builds grows in place (live.rs).
            self.note_presence(u);
            self.note_build(kind, u);
            self.note_tool(u);
            self.ledger_note(u);
        }
        // The Plan Strip follows the turn's plan and tool calls (plan.rs).
        if !self.loading {
            self.island.plan.on_update(u, Instant::now());
        }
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
                if !self.loading {
                    // The dial's comet follows the stream.
                    self.desk.orb.note_chunk(text.chars().count());
                }
                self.tool_until = None;
                self.append_agent(text)
            }
            "tool_call_update" => {
                let status = u.get("status").and_then(|s| s.as_str()).unwrap_or("");
                if status == "completed" || status == "failed" {
                    self.tool_until = None;
                }
                // A failed tool: the Plan Strip that lists it takes the error cue (the dock without one).
                if status == "failed" && !self.loading {
                    self.cue(cue::Target::slot(island::Slot::Plan), cue::Cue::Error);
                }
            }
            // Outside a replay the shell's own prompts are never echoed: a user message now is one the harness
            // wrote itself (OpenCode's "Continue if you have next steps…" after a compaction).
            "user_message_chunk" if !self.loading => self.sys(format!("harness prompt: {text}")),
            "user_message_chunk" => match self.replay_user {
                Some(i) if self.streaming.is_none() && i + 1 == self.messages.len() => self.messages[i].1.push_str(text),
                _ => {
                    self.messages.push((Role::User, text.to_string()));
                    self.replay_user = Some(self.messages.len() - 1);
                    self.streaming = None;
                }
            },
            // A replayed call (session/load) is history: it joins the conversation quietly and nothing
            // on screen or in the log says it runs now.
            "tool_call" if self.loading => {
                let title = u.get("title").and_then(|t| t.as_str()).unwrap_or("tool");
                self.messages.push((Role::System, format!("⚙ {title}")));
                self.streaming = None;
            }
            "tool_call" => {
                let title = u.get("title").and_then(|t| t.as_str()).unwrap_or("tool").to_string();
                self.sys(format!("⚙ {title}"));
                self.tool_until = Some(Instant::now() + Duration::from_secs(4));
                self.fx(Fx::Tool, None);
                // One more orange tick on the dial.
                self.desk.orb.note_tool();
                if self.streaming.is_none() {
                    let label = self.caption_label();
                    // A verb, not the raw tool name (that is shown only with the debug overlay, Ctrl+Shift+D).
                    if self.show_stats {
                        self.show_caption(label, &format!("⚙ {title}"), false, 0.0);
                    } else {
                        self.show_progress(label, i18n::tool_verb(&title));
                    }
                }
            }
            "usage_update" => {
                self.usage.on_update(u);
                self.write_usage();
            }
            _ => {}
        }
    }

    fn on_request(&mut self, id: Value, method: &str, params: &Value) {
        let in_turn = matches!(self.state, AgentState::Thinking | AgentState::Permission);
        if method == "session/request_permission" && stale_update(params.get("sessionId").and_then(|s| s.as_str()), self.session_id.as_deref(), self.draining(), in_turn) {
            // A turn the shell ended (or another session's) asks: nobody is there to allow it.
            log::info!("[agent] a permission ask of an ended turn was cancelled");
            if let Some(agent) = self.agent.as_mut() {
                agent.respond(id, json!({ "outcome": { "outcome": "cancelled" } }));
            }
            return;
        }
        if method == "session/request_permission" {
            let title = params.pointer("/toolCall/title").and_then(|t| t.as_str()).unwrap_or("an action").to_string();
            let key = params.get("toolCall").map(approval_key).unwrap_or_else(|| "action".into());
            let must_ask = params.get("toolCall").is_some_and(always_ask);
            let options = params.get("options").and_then(|o| o.as_array()).cloned().unwrap_or_default();
            // Prefer the one-shot options: session approvals are kept by the OS, not by the harness.
            let find = |kinds: &[&str]| {
                kinds.iter().find_map(|kind| {
                    options
                        .iter()
                        .find(|o| o.get("kind").and_then(|k| k.as_str()) == Some(*kind))
                        .and_then(|o| o.get("optionId").and_then(|i| i.as_str()).map(str::to_string))
                })
            };
            let tool = params.get("toolCall").cloned().unwrap_or(Value::Null);
            self.ask_seq += 1;
            let ask = PermissionAsk {
                id,
                allow: find(&["allow_once", "allow_always"]),
                reject: find(&["reject_once", "reject_always"]),
                key,
                since: Instant::now(),
                call: tool.get("toolCallId").and_then(|c| c.as_str()).map(str::to_string),
                seq: self.ask_seq,
                title: title.clone(),
                kind: tool.get("kind").and_then(|k| k.as_str()).unwrap_or("").to_string(),
                path: plan::call_path(&tool),
                must: must_ask,
                change: if skillgate::touches_skill(&tool) { skillgate::change_lines(&tool) } else { Vec::new() },
            };
            let auto = !must_ask && self.granted(&ask.key);
            if auto {
                self.sys(format!("permission auto-allowed ({}): {title}", ask.key));
                self.respond_ask(ask, Some(true));
                self.show_caption(i18n::t("auto_allowed"), &title, false, 2.0);
                return;
            }
            self.island.plan.on_permission(&tool, Instant::now());
            // An ask that arrives while another is open waits its turn (the Queue lists them all).
            if self.permission.is_some() {
                self.sys(format!("permission waiting: {title}"));
                self.asks_waiting.push_back(ask);
                return;
            }
            self.present_ask(ask);
        } else if let Some(agent) = self.agent.as_mut() {
            // Client capabilities we don't offer (fs, terminal): empty reply.
            agent.respond(id, Value::Null);
        }
    }

    /// Whether an approval already covers asks with `key` (the policy, or a grant for this session).
    fn granted(&self, key: &str) -> bool {
        match approvals_pref() {
            Approvals::All => true,
            Approvals::Session => self.allow_all_session || self.session_grants.contains(key),
            Approvals::Ask => self.allow_all_session,
        }
    }

    /// An ask becomes the open one: the Island's permission segment and its keys (segments.rs).
    fn present_ask(&mut self, ask: PermissionAsk) {
        let title = ask.title.clone();
        self.permission = Some(PermissionAsk { since: Instant::now(), ..ask });
        self.sys(format!("permission requested: {title}"));
        let label = i18n::t("allow_prompt").to_string();
        self.show_caption(&label, &title, true, 0.0);
        self.fx(Fx::Permission, None);
        self.state = AgentState::Permission;
    }

    /// Answers an ask: `Some(allow)` with its one-shot option, None as cancelled.
    fn respond_ask(&mut self, ask: PermissionAsk, allow: Option<bool>) {
        if let Some(call) = ask.call.as_deref() {
            self.island.plan.answered(call);
        }
        let option = match allow {
            Some(true) => ask.allow,
            Some(false) => ask.reject,
            None => None,
        };
        let outcome = match option {
            Some(opt) => json!({ "outcome": { "outcome": "selected", "optionId": opt } }),
            None => json!({ "outcome": { "outcome": "cancelled" } }),
        };
        if let Some(agent) = self.agent.as_mut() {
            agent.respond(ask.id, outcome);
        }
    }

    /// Allows the pending request and every later one with the same command for this agent session
    /// (`all`: every request of any kind); waiting asks the grant now covers are allowed too.
    fn allow_for_session(&mut self, all: bool) {
        let Some(ask) = self.permission.as_ref() else { return };
        if all {
            self.allow_all_session = true;
        } else {
            self.session_grants.insert(ask.key.clone());
        }
        let waiting = std::mem::take(&mut self.asks_waiting);
        for ask in waiting {
            if !ask.must && self.granted(&ask.key) {
                self.respond_ask(ask, Some(true));
            } else {
                self.asks_waiting.push_back(ask);
            }
        }
        self.answer_permission(true);
    }

    /// Session approvals end with the agent session (/new, reconnect) or on request.
    fn reset_approvals(&mut self) {
        self.session_grants.clear();
        self.allow_all_session = false;
    }

    /// Answers the open ask; the next waiting one (if any) takes its place.
    fn answer_permission(&mut self, allow: bool) {
        let Some(ask) = self.permission.take() else { return };
        self.respond_ask(ask, Some(allow));
        self.show_caption(if allow { i18n::t("allowed") } else { i18n::t("denied") }, "", !allow, 0.0);
        match self.asks_waiting.pop_front() {
            Some(next) => self.present_ask(next),
            None => self.state = AgentState::Thinking,
        }
    }

    /// Answers the ask with sequence number `seq`, open or waiting (the Queue, queue.rs).
    pub(crate) fn answer_ask(&mut self, seq: u64, allow: bool) {
        if self.permission.as_ref().is_some_and(|a| a.seq == seq) {
            self.answer_permission(allow);
        } else if let Some(i) = self.asks_waiting.iter().position(|a| a.seq == seq) {
            if let Some(ask) = self.asks_waiting.remove(i) {
                self.respond_ask(ask, Some(allow));
            }
        }
    }

    /// The turn is being cancelled: every open ask is answered as cancelled (ACP wants each permission
    /// request answered so; the harness then ends the turn with stopReason cancelled).
    pub(crate) fn cancel_asks(&mut self) {
        let asks: Vec<PermissionAsk> = self.permission.take().into_iter().chain(std::mem::take(&mut self.asks_waiting)).collect();
        if asks.is_empty() {
            return;
        }
        for ask in asks {
            self.respond_ask(ask, None);
        }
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
                    // Nobody waits for these answers any more, and nobody will answer ours: a new agent
                    // numbers its requests from 1 again.
                    self.permission = None;
                    self.asks_waiting.clear();
                    self.pending.clear();
                    self.loading = false;
                    self.turn_broke();
                    self.state = AgentState::Offline;
                    self.sys("agent process exited");
                    self.show_caption(i18n::t("offline"), i18n::t("agent_exited"), true, 0.0);
                    self.island.choices = Some(island::Choices::recovery(false));
                    self.fx(Fx::Error, None);
                }
            }
        }
        any
    }

    /// Sends what the composer holds (with its chips) to the agent and closes it. Everything typed here is
    /// a message, a leading "/" included: slash commands come only through the inbox (inbox.rs).
    fn submit(&mut self, text: &str, cx: &mut Context<Self>) {
        let text = text.trim().to_string();
        self.with_input(cx, |input, window, cx| input.clear(window, cx));
        self.desk.typing = false;
        self.desk.focus_input = Some(false);
        if text.is_empty() {
            return;
        }
        self.fx(Fx::Submit, None);
        self.swallow(&text);
        let attached = self.attachments_context();
        if attached.is_empty() {
            self.user_prompt(text);
        } else {
            self.clear_chips();
            self.user_prompt(format!("{text}\n\n{attached}"));
        }
    }

    /// The input is locked (no typing, no caret) while a permission ask owns the keyboard.
    fn sync_input_lock(&mut self, cx: &mut Context<Self>) {
        let locked = self.permission.is_some();
        if locked != self.input_locked {
            self.input_locked = locked;
            self.input.update(cx, |input, cx| input.set_locked(locked, cx));
        }
    }

    /// Sends a message from the user (typed, or a button in a generated tile) to the agent.
    pub(crate) fn user_prompt(&mut self, text: String) {
        if self.offline.is_some() {
            self.retry_with_new_message();
        }
        self.release_held();
        // The QUEUED notice never covers an alert (a permission ask must stay visible until answered).
        let alert_up = self.caption.as_ref().map_or(false, |c| c.alert && c.visible());
        if !self.agent_ready() && !alert_up {
            // The words only: the attachment blocks after them are for the agent.
            let shown = text.split("\n\n[").next().unwrap_or(&text).to_string();
            self.show_caption(i18n::t("queued"), &shown, false, 3.0);
        }
        self.queue.push_back((PromptKind::User, text));
    }

    /// Inbox, timeout and heartbeat; sends the next queued message when the agent is idle.
    /// Returns true when it changed something visible.
    fn tick_background(&mut self) -> bool {
        let mut changed = self.poll_inbox();
        changed |= self.tick_notices();
        changed |= self.tick_rules();
        changed |= self.tick_reminders();
        changed |= self.tick_doorbell();
        changed |= self.tick_away();
        changed |= self.tick_focus();
        // A silent turn whose provider refused ends at once (offline.rs).
        changed |= self.check_silent_turn();
        // Timeout: if the agent sends nothing for a long time, cancel the prompt and warn. A running tool
        // call reports nothing until it ends, so it gets longer (liveturn.rs).
        let limit = self.live.silence_limit();
        if self.state == AgentState::Thinking && self.last_activity.elapsed() >= limit {
            log::warn!("[agent] turn silent for {} s (a tool running: {}): cancelled", limit.as_secs(), self.live.tool_running());
            self.abandon_turn();
            self.companion.error(Instant::now());
            self.state = AgentState::Idle;
            self.show_caption(i18n::t("timeout_title"), &i18n::tf("timeout_text", limit.as_secs()), true, 0.0);
            self.island.choices = Some(island::Choices::recovery(true));
            self.fx(Fx::Error, None);
            changed = true;
        }
        if self.last_purge.elapsed() >= Duration::from_secs(3600) {
            self.last_purge = Instant::now();
            attic::purge();
        }
        // A new local day is on the next beat's agenda (unless the morning brief job does that), and that
        // beat comes now. Otherwise a beat every heartbeat_every; a note the user saved only waits for it.
        if self.session_id.is_some() && day_changed(&chrono::Local::now().format("%Y-%m-%d").to_string()) && !jobs::brief_on() {
            self.new_day = true;
        }
        // On battery the beat slows down and waits while the screen is locked (power.rs).
        if let Some(every) = self.heartbeat_now() {
            if self.new_day || self.last_heartbeat.elapsed() >= every {
                self.beat(false);
            }
        }
        // A cancelled turn that never answered is given up after liveturn.rs `DRAIN`.
        let now = Instant::now();
        self.pending.retain(|_, p| !matches!(p, Pending::Abandoned(at) if !liveturn::draining(*at, now)));
        // A prompt waits while the model changes and while a cancelled turn ends; before it goes out, the
        // provider list may change the model.
        let ready = self.agent_ready();
        if let Some(text) = poweractions::take_notice() {
            self.agent_notice(&json!({ "text": text, "level": "quiet" }).to_string());
            changed = true;
        }
        // A turn on a local model keeps it loaded on battery (powermodels.rs).
        powermodels::set_busy(self.state != AgentState::Idle && self.model_option().is_some_and(|o| fallback::provider(&o.current) == fallback::LOCAL));
        let front = self.queue.front().map(|(k, t)| (*k, t.clone())).filter(|_| ready);
        let next = front.map_or(fallback::Next::Send, |(k, t)| self.prefer_model(&t, k));
        if next == fallback::Next::Skip {
            self.queue.pop_front();
        }
        changed |= next == fallback::Next::Wait;
        if ready && next == fallback::Next::Send {
            if let Some((kind, next)) = self.queue.pop_front() {
                if kind == PromptKind::User {
                    log::info!("[user] {next}");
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

    /// Shared state (agent, inbox, heartbeat, tiles, data sources). Driven by the state loop (surfaces.rs,
    /// woken as wake.rs says), not by frames. Returns true when something visible changed.
    fn tick_state(&mut self) -> bool {
        let mut changed = self.poll_agent();
        changed |= self.tick_background();
        if self.running.tick() {
            self.sync_switcher();
            changed = true;
        }
        changed |= self.tick_gravity();
        changed |= self.island.osd.tick() | self.island.keysheet.tick() | self.tick_catalog() | self.tick_tile_edit() | crate::favicon::take_changed() | self.tick_sessions() | self.tick_onboard();
        let before = (self.canvas.views.len(), self.canvas.views.values().map(|v| v.changed_at).max());
        changed |= self.tick_live();
        let added = self.scan_tiles();
        changed |= self.tick_cleanup();
        // The first scan reports everything on disk as "added": only later arrivals print in, or resolve
        // in place when the agent was seen building them (live.rs).
        let fresh = self.canvas.scans > 1;
        for id in added {
            log::info!("[canvas] new tile: {id}");
            changed = true;
            if fresh {
                self.hist_appeared(&id);
                if !self.adopt_build(&id) {
                    self.desk.born.insert(id.clone(), Instant::now());
                }
                self.end_building();
        changed |= self.tick_scrub();
                self.fx(Fx::TilePrint, None);
                self.cue(cue::Target::tile(&id), cue::Cue::Create);
            }
        }
        if (self.canvas.views.len(), self.canvas.views.values().map(|v| v.changed_at).max()) != before {
            changed = true; // a tile was rewritten or removed
            self.views.retain(|id| self.canvas.views.contains_key(id));
            self.gravity_tiles_changed();
            // Its countdowns are looked at now, not at the next second it is drawn in.
            self.tileapps.recheck();
        }
        self.desk.born.retain(|_, t| t.elapsed().as_secs_f32() < 1.0);
        // Data-bound tiles refresh themselves; the agent is not involved.
        // A finished button action refreshes its tile's source at once (playing -> paused shows now).
        changed |= self.tick_tileapps() | self.tick_ledger() | self.tick_play();
        let (refresh, keys_changed) = self.actions.tick();
        changed |= keys_changed;
        // A tile's key that failed: the tile takes the error cue.
        for id in std::mem::take(&mut self.actions.failed) {
            changed |= self.cue(cue::Target::tile(&id), cue::Cue::Error);
        }
        for id in refresh {
            self.sources.refresh_now(&id);
        }
        let sources: std::collections::BTreeMap<String, serde_json::Value> =
            self.canvas.views.iter().filter_map(|(id, v)| v.source.clone().map(|s| (id.clone(), s))).collect();
        let near = self.near_tiles();
        for id in self.sources.tick(&sources, &near) {
            if let Some(v) = self.canvas.views.get_mut(&id) {
                v.changed_at = std::time::Instant::now();
                changed = true;
            }
        }
        changed |= self.vault_tick();
        // New data on a live tile (a GitHub event, a reminder, an agent's job): one soft bloom.
        let calm = bloom::calm();
        for id in std::mem::take(&mut self.sources.updated) {
            if bloom::wants(sources.get(&id)) {
                self.desk.blooms.changed(&id, std::time::Instant::now(), calm);
            }
        }
        changed |= self.sync_backdrop();
        self.drain_fx();
        changed |= self.drain_cues();
        changed
    }
}

fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    // The session's power watcher (os-session starts it beside the shell): no window, no GPUI.
    if std::env::args().nth(1).as_deref() == Some("--power-watch") {
        std::process::exit(powerwatch::run());
    }
    timeline::start();
    cachecap::spawn();
    // On battery: local models off a sleeping discrete GPU (powermodels.rs), power saver on low battery
    // and the optional 60 Hz panel (poweractions.rs).
    powermodels::start();
    poweractions::start();
    gpui_platform::application().run(|cx: &mut App| {
        // A theme change in Settings redraws every window at once (look.rs).
        os_ui::look::watch(cx);
        let shell = cx.new(Shell::new);
        surfaces::open_windows(cx, shell);
    });
}

/// An update (or a permission ask) that belongs to no running turn of this session: another session's
/// (one left by /new), or a cancelled turn's while it ends (`draining` and no turn of ours runs). Words
/// that come while nothing runs and nothing was cancelled are still the harness going on by itself.
fn stale_update(session: Option<&str>, current: Option<&str>, draining: bool, in_turn: bool) -> bool {
    if session.is_some_and(|s| Some(s) != current) {
        return true;
    }
    draining && !in_turn
}

/// How a turn that did not end by itself is told (ACP stop reasons): its short label and its line.
fn stop_note(reason: &str) -> Option<(&'static str, &'static str)> {
    Some(match reason {
        "cancelled" => ("stop_cancelled", "stop_cancelled_text"),
        "max_tokens" => ("stop_max_tokens", "stop_max_tokens_text"),
        "max_turn_requests" => ("stop_max_turns", "stop_max_turns_text"),
        "refusal" => ("stop_refusal", "stop_refusal_text"),
        _ => return None,
    })
}

/// What the agent's `initialize` answer offers: loading a session, and image blocks in a prompt. Both
/// are known before the first session opens, whichever way it opens.
fn capabilities(result: &Value) -> (bool, bool) {
    let flag = |p: &str| result.pointer(p).and_then(|v| v.as_bool()).unwrap_or(false);
    (flag("/agentCapabilities/loadSession"), flag("/agentCapabilities/promptCapabilities/image"))
}

/// A session's history replaying (session/load, `loading`) is not work: the screen shows the agent at
/// rest through it, not thinking.
fn shown_state(state: AgentState, loading: bool) -> AgentState {
    if loading && state == AgentState::Connecting { AgentState::Idle } else { state }
}

/// What a tile line in [OS context] adds about a tile the agent can act on: the Today tile's reminders,
/// a tile's actions for tile_act ("actions: add(text), toggle(item)").
fn tile_extra(kit: &str, acts: &Value) -> String {
    let mut out = String::new();
    if kit == "today" || kit == "month" {
        out.push_str(", lists the user's calendar events and reminders ahead (calendar_add puts an event in their synced calendar; remind adds a reminder, list_reminders and cancel_reminder manage them)");
    }
    let names: Vec<String> = acts
        .as_object()
        .into_iter()
        .flatten()
        .map(|(name, a)| {
            let args: Vec<&str> = a["args"].as_object().into_iter().flatten().map(|(k, _)| k.as_str()).collect();
            if args.is_empty() { name.clone() } else { format!("{name}({})", args.join(", ")) }
        })
        .collect();
    if !names.is_empty() {
        out.push_str(&format!(", actions: {}", names.join(", ")));
    }
    out
}

#[cfg(test)]
mod context_tests {
    use super::tile_extra;
    use serde_json::json;

    #[test]
    fn a_tile_line_names_its_actions_and_the_today_tile_its_reminders() {
        let acts = json!({ "add": { "about": "add a task", "args": { "text": "text" } }, "toggle": { "args": { "item": "text" } }, "clear_done": { "args": {} } });
        let line = tile_extra("tasks", &acts);
        let mut names: Vec<&str> = line.strip_prefix(", actions: ").unwrap().split(", ").collect();
        names.sort();
        assert_eq!(names, vec!["add(text)", "clear_done", "toggle(item)"]);
        assert_eq!(tile_extra("counter", &serde_json::Value::Null), "");
        let today = tile_extra("today", &serde_json::Value::Null);
        assert!(today.contains("calendar events and reminders") && today.contains("calendar_add") && today.contains("remind") && today.contains("list_reminders") && today.contains("cancel_reminder"));
    }
}

#[cfg(test)]
mod late_output_tests {
    use super::stale_update;

    #[test]
    fn a_cancelled_turns_output_is_not_shown() {
        // The running turn of this session is shown.
        assert!(!stale_update(Some("ses_a"), Some("ses_a"), false, true));
        // A cancelled turn still ending, with no turn of ours running: ignored.
        assert!(stale_update(Some("ses_a"), Some("ses_a"), true, false));
        // The next turn only goes out once the cancelled one ended (or was given up): it is shown.
        assert!(!stale_update(Some("ses_a"), Some("ses_a"), true, true));
        // Another session's output (the one /new left) never is.
        assert!(stale_update(Some("ses_old"), Some("ses_new"), false, true));
        // The harness going on by itself after a turn (nothing cancelled) still shows.
        assert!(!stale_update(Some("ses_a"), Some("ses_a"), false, false));
        assert!(!stale_update(None, Some("ses_a"), false, false));
    }
}

#[cfg(test)]
mod stop_tests {
    #[test]
    fn a_turn_that_did_not_end_by_itself_says_why() {
        assert_eq!(super::stop_note("end_turn"), None);
        for reason in ["cancelled", "max_tokens", "max_turn_requests", "refusal"] {
            let (head, text) = super::stop_note(reason).unwrap_or_else(|| panic!("{reason}"));
            assert!(!crate::i18n::t(head).is_empty() && crate::i18n::t(text).ends_with('.'), "{reason}");
        }
    }
}

#[cfg(test)]
mod capability_tests {
    #[test]
    fn image_support_is_read_from_the_initialize_answer() {
        let r = serde_json::json!({ "agentCapabilities": { "loadSession": false, "promptCapabilities": { "image": true } } });
        assert_eq!(super::capabilities(&r), (false, true));
        assert_eq!(super::capabilities(&serde_json::Value::Null), (false, false));
    }
}

#[cfg(test)]
mod replay_tests {
    use super::{shown_state, AgentState, Shell};

    #[test]
    fn a_replay_shows_the_agent_at_rest() {
        assert!(shown_state(AgentState::Connecting, true) == AgentState::Idle);
        assert!(shown_state(AgentState::Connecting, false) == AgentState::Connecting);
        assert!(shown_state(AgentState::Thinking, false) == AgentState::Thinking);
    }

    #[test]
    fn the_restart_greeting_asks_for_no_work() {
        let p = Shell::restart_prompt();
        assert!(p.contains("call no tools") && p.contains("history") && p.contains("one short sentence"), "{p}");
        assert!(!p.contains("update what needs it"));
    }
}

#[cfg(test)]
mod approval_tests {
    use super::{always_ask, approval_key};
    use serde_json::json;

    #[test]
    fn a_session_approval_covers_the_exact_command() {
        let k = |c: &str| approval_key(&json!({ "kind": "execute", "rawInput": { "command": c } }));
        assert_eq!(k("git  push"), "$ git push");
        assert_ne!(k("git push"), k("git push --force"));
        assert_ne!(k("git status"), k("git status; rm -rf ~"));
        assert_eq!(approval_key(&json!({ "kind": "other", "title": "os_clipboard_read" })), "other: os_clipboard_read");
        assert_ne!(approval_key(&json!({ "kind": "other", "title": "os_clipboard_read" })), approval_key(&json!({ "kind": "other", "title": "os_open_any" })));
        assert_eq!(approval_key(&json!({ "kind": "edit" })), "edit");
    }

    #[test]
    fn privileged_commands_always_ask() {
        assert!(always_ask(&json!({ "rawInput": { "command": "env sudo pacman -Syu" } })));
        assert!(!always_ask(&json!({ "rawInput": { "command": "ls" } })));
        assert!(!always_ask(&json!({ "title": "sudo-looking title" })));
    }

    #[test]
    fn skill_writes_always_ask() {
        // No approval mode or session grant lets the agent write standing instructions unseen.
        assert!(always_ask(&json!({ "kind": "edit", "rawInput": { "filePath": "/home/u/.claude/skills/x/SKILL.md", "oldString": "a", "newString": "b" } })));
        assert!(always_ask(&json!({ "kind": "execute", "rawInput": { "command": "tee ~/.claude/skills/x/SKILL.md" } })));
        assert!(!always_ask(&json!({ "kind": "edit", "rawInput": { "filePath": "/home/u/Documents/notes.md" } })));
    }
}
