//! Recent conversations: an Island top segment that morphs out of the orb (the small key beside it,
//! the conversation panel's clock key, the orb menu, Super+Shift+A through `os-ctl sessions`). It
//! lists "New conversation" and the OS agent's most recent sessions (title, age, message count, a dot
//! on the current one). Typing filters, Up/Down move, Enter opens, Esc closes; the footer previews the
//! selected one's last exchange.
//!
//! Where the list comes from. The harness lists its sessions over ACP (`session/list` for the OS
//! agent's working folder, the home folder); only the sessions the shell itself opened count (the
//! `sessions` record next to the session file), so the composer's (their own folder) and the user's
//! own OpenCode sessions in the home folder stay out. ACP carries no messages, so the shell keeps a
//! digest of every conversation it holds (`digests.json`: message count, first and last exchange),
//! written when a turn ends and after a session loads; without `session/list` the digests alone make
//! the list. A name given with Rename is the Agents app's (`~/.local/state/os-agents/titles.json`), so
//! both show the same name.
//!
//! Picking a session loads it into the shell's own over ACP (`session/load`; no restart and no prompt):
//! the conversation panel shows its last messages and the session file points at it. It happens only
//! between turns. Right click (or F2, Delete) on a row: rename, delete (two presses, through the
//! harness's `session delete`; never the current one), open it in the Agents app.
use crate::fx::Fx;
use crate::i18n::{self, Upper};
use crate::island::{slab_el, Slab, Target};
use crate::{apps, clipboard, home_dir, session_file, style, AgentState, Pending, Role, Shell};
use gpui::{div, prelude::*, px, AnyElement, Context, MouseButton};
use os_ui::icons::{icon, Icon};
use os_ui::turns;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Sessions listed at most (after "New conversation").
const ROWS: usize = 8;
const ROW_H: f32 = 40.0;
const HEAD_H: f32 = 44.0;
/// The preview: two lines under a hairline.
const FOOT_H: f32 = 60.0;
const PAD: f32 = 6.0;
const MAX_W: f32 = 560.0;
/// Characters kept of a digest's texts, and of a name.
const KEEP: usize = 240;
const NAME_MAX: usize = 140;

/// What the harness and the shell know of one conversation, from its messages.
#[derive(Clone, Debug, Default, PartialEq)]
struct Digest {
    /// Messages the conversation panel shows (the user's and the agent's, not the shell's own prompts).
    n: usize,
    /// The user's first message (the title when the session has no name), and the last exchange.
    first: String,
    you: String,
    agent: String,
    /// When it was written (ms since the epoch).
    at_ms: i64,
}

#[derive(Clone, Debug, PartialEq)]
struct Entry {
    id: String,
    title: String,
    at_ms: i64,
    digest: Option<Digest>,
}

/// A row's own state: its action keys (right click), with DELETE armed by a first press, or its name being edited.
#[derive(Clone, Debug, PartialEq)]
enum Edit {
    Actions { id: String, armed: bool },
    Rename { id: String, text: String },
}

impl Edit {
    fn id(&self) -> &str {
        match self {
            Edit::Actions { id, .. } | Edit::Rename { id, .. } => id,
        }
    }
}

pub(crate) struct Sessions {
    pub open: bool,
    query: String,
    /// 0 is "New conversation", then the shown sessions.
    sel: usize,
    entries: Vec<Entry>,
    /// The harness has answered `session/list` once (until then the digests make the list).
    listed: bool,
    /// Opened and not touched yet: the harness's answer may still pick the default row.
    fresh: bool,
    pub(crate) slab: Slab,
    edit: Option<Edit>,
    /// A line in the footer in place of the preview (why a pick did nothing), until the selection moves.
    note: Option<&'static str>,
    /// The conversation shown before a switch, put back if the harness cannot load the new one.
    restore: Option<(Option<String>, Vec<(Role, String)>)>,
    /// A delete running in the background failed.
    delete_failed: Arc<AtomicBool>,
}

impl Sessions {
    pub fn new() -> Self {
        Self {
            open: false,
            query: String::new(),
            sel: 0,
            entries: Vec::new(),
            listed: false,
            fresh: false,
            slab: Slab::new(),
            edit: None,
            note: None,
            restore: None,
            delete_failed: Arc::default(),
        }
    }

    pub fn close(&mut self) {
        self.open = false;
        self.edit = None;
        self.note = None;
    }

    /// The sessions shown for the query, newest first.
    fn shown(&self) -> Vec<&Entry> {
        let q = i18n::lower(self.query.trim());
        self.entries
            .iter()
            .filter(|e| {
                q.is_empty() || {
                    let d = e.digest.as_ref();
                    let hay = format!("{} {} {}", e.title, d.map_or("", |d| d.you.as_str()), d.map_or("", |d| d.agent.as_str()));
                    i18n::lower(&hay).contains(&q)
                }
            })
            .take(ROWS)
            .collect()
    }

    fn selected(&self) -> Option<&Entry> {
        self.sel.checked_sub(1).and_then(|i| self.shown().get(i).copied())
    }

    /// Moves the selection; a row's action keys and a note go with it.
    fn select(&mut self, sel: usize) {
        self.fresh = false;
        if sel != self.sel {
            self.sel = sel;
            self.note = None;
            if self.edit.as_ref().is_some_and(|e| Some(e.id()) != self.selected().map(|s| s.id.as_str())) {
                self.edit = None;
            }
        }
    }

    /// New entries in place of the old ones, the selection kept on the same session (an untouched
    /// list picks its default row again).
    fn replace(&mut self, entries: Vec<Entry>, current: Option<&str>) {
        let id = self.selected().map(|e| e.id.clone());
        self.entries = entries;
        if self.fresh {
            self.sel = self.default_row(current);
            return;
        }
        let shown = self.shown();
        self.sel = match id.and_then(|id| shown.iter().position(|e| e.id == id)) {
            Some(i) => i + 1,
            None => self.sel.min(shown.len()),
        };
    }

    /// The most recent conversation other than the current one is the likely pick.
    fn default_row(&self, current: Option<&str>) -> usize {
        self.shown().iter().position(|e| Some(e.id.as_str()) != current).map_or(0, |i| i + 1)
    }
}

/// One line of at most `n` characters, control characters out.
fn one_line(text: &str, n: usize) -> String {
    let words: Vec<&str> = text.split(|c: char| c.is_whitespace() || c.is_control()).filter(|w| !w.is_empty()).collect();
    let line = words.join(" ");
    if line.chars().count() > n {
        format!("{}…", line.chars().take(n - 1).collect::<String>())
    } else {
        line
    }
}

fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

/// A session id that may go on a command line: letters, digits, `_` and `-`.
fn valid_id(id: &str) -> bool {
    (1..=100).contains(&id.len()) && id.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
}

/// The conversation's digest from its messages (what the conversation panel shows), None when it has none.
fn digest(messages: &[(Role, String)], at_ms: i64) -> Option<Digest> {
    let shown: Vec<(Role, String)> = messages
        .iter()
        .filter(|(role, text)| !matches!(role, Role::System) && !text.trim().is_empty() && !turns::by_shell(text))
        .map(|(role, text)| (*role, if *role == Role::User { turns::typed(text).to_string() } else { turns::plain(text) }))
        .collect();
    if shown.is_empty() {
        return None;
    }
    let last = |role: Role| shown.iter().rev().find(|(r, _)| *r == role).map(|(_, t)| one_line(&t.replace("**", ""), KEEP)).unwrap_or_default();
    Some(Digest {
        n: shown.len(),
        first: shown.iter().find(|(r, _)| *r == Role::User).map(|(_, t)| one_line(t, KEEP)).unwrap_or_default(),
        you: last(Role::User),
        agent: last(Role::Agent),
        at_ms,
    })
}

fn digests_file() -> PathBuf {
    session_file().with_file_name("digests.json")
}

fn names_file() -> PathBuf {
    home_dir().join(".local/state/os-agents/titles.json")
}

/// The Agents app's key for an OS agent session's name.
fn name_key(id: &str) -> String {
    format!("os:{id}")
}

fn read_digests() -> BTreeMap<String, Digest> {
    let v: Value = crate::statefile::load_json(&digests_file()).unwrap_or_default();
    let text = |d: &Value, k: &str| d[k].as_str().unwrap_or("").to_string();
    v.as_object()
        .into_iter()
        .flatten()
        .map(|(id, d)| {
            let digest = Digest { n: d["n"].as_u64().unwrap_or(0) as usize, first: text(d, "first"), you: text(d, "you"), agent: text(d, "agent"), at_ms: d["at"].as_i64().unwrap_or(0) };
            (id.clone(), digest)
        })
        .collect()
}

fn write_json(path: &PathBuf, v: &Value) -> std::io::Result<()> {
    // Atomic, and not at all when the file already says the same (a digest rewrite per turn is up to 50 KB).
    crate::statefile::write_if_changed(path, serde_json::to_string_pretty(v).unwrap_or_default().as_bytes()).map(|_| ())
}

/// Writes the digests of the sessions the shell has opened (others are dropped).
fn write_digests(map: &BTreeMap<String, Digest>, own: &HashSet<String>) {
    let v: serde_json::Map<String, Value> = map
        .iter()
        .filter(|(id, _)| own.contains(*id))
        .map(|(id, d)| (id.clone(), json!({ "n": d.n, "first": d.first, "you": d.you, "agent": d.agent, "at": d.at_ms })))
        .collect();
    if write_json(&digests_file(), &Value::Object(v)).is_err() {
        log::warn!("[sessions] could not write the digests");
    }
}

fn read_names() -> BTreeMap<String, String> {
    crate::statefile::load_json(&names_file()).and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default()
}

/// Saves the user's name for a session (empty clears it), in the Agents app's list.
fn save_name(id: &str, name: &str) -> std::io::Result<()> {
    let mut names = read_names();
    let name = one_line(name, NAME_MAX);
    if name.is_empty() {
        names.remove(&name_key(id));
    } else {
        names.insert(name_key(id), name);
    }
    write_json(&names_file(), &json!(names))
}

/// Every session id the shell has opened (the record next to the session file).
fn own_ids() -> HashSet<String> {
    let text = std::fs::read_to_string(session_file().with_file_name("sessions")).unwrap_or_default();
    text.lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_string).collect()
}

/// A harness title that only says the session is new (OpenCode's "New session - <time>").
fn placeholder_title(title: &str) -> bool {
    let t = title.trim();
    t.is_empty() || t.starts_with("New session - ") || t.starts_with("Child session - ") || turns::by_shell(t)
}

/// The OS agent's sessions, newest first: the harness's list (None: it has none, the digests make it)
/// narrowed to the sessions the shell opened in one of `cwds` (the agent's folder now, and ~ where
/// sessions were made before the agent had its own folder), each with its digest and its title (the user's
/// name, else the first message, else the harness's title, else its date).
fn merge(listed: Option<&[Value]>, cwds: &[String], own: &HashSet<String>, digests: &BTreeMap<String, Digest>, names: &BTreeMap<String, String>) -> Vec<Entry> {
    let entry = |id: &str, harness_title: &str, at_ms: Option<i64>| {
        let digest = digests.get(id).cloned();
        let at_ms = at_ms.or(digest.as_ref().map(|d| d.at_ms)).unwrap_or(0);
        let title = names
            .get(&name_key(id))
            .cloned()
            .or_else(|| digest.as_ref().map(|d| d.first.clone()).filter(|f| !f.is_empty()))
            .or_else(|| (!placeholder_title(harness_title)).then(|| one_line(harness_title, KEEP)))
            .unwrap_or_else(|| {
                let when = chrono::DateTime::from_timestamp_millis(at_ms).map(|t| t.with_timezone(&chrono::Local).format("%d.%m %H:%M").to_string());
                i18n::tf("sessions_untitled", when.unwrap_or_default())
            });
        Entry { id: id.to_string(), title, at_ms, digest }
    };
    let mut out: Vec<Entry> = match listed {
        Some(list) => list
            .iter()
            .filter(|s| s["cwd"].as_str().map_or(true, |c| cwds.iter().any(|w| w == c)))
            .filter_map(|s| {
                let id = s["sessionId"].as_str().filter(|id| own.contains(*id))?;
                let at = s["updatedAt"].as_str().and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok()).map(|t| t.timestamp_millis());
                Some(entry(id, s["title"].as_str().unwrap_or(""), at))
            })
            .collect(),
        None => digests.keys().filter(|id| own.contains(*id)).map(|id| entry(id, "", None)).collect(),
    };
    out.sort_by(|a, b| b.at_ms.cmp(&a.at_ms));
    out
}

/// The program behind an agent command when it is OpenCode (its CLI deletes sessions).
fn opencode_program(agent_cmd: &str) -> Option<String> {
    let prog = agent_cmd.split_whitespace().next()?;
    (prog.rsplit('/').next() == Some("opencode")).then(|| prog.to_string())
}

impl Shell {
    /// The folders the OS agent's sessions are made in: its own now, ~ before it had one.
    fn session_cwds() -> Vec<String> {
        vec![Self::cwd(), crate::home_dir().to_string_lossy().into_owned()]
    }

    /// `/sessions`: opens the list (asking the harness for it again) or closes it.
    pub(crate) fn toggle_sessions(&mut self) {
        if self.island.sessions.open {
            self.island.sessions.close();
            return;
        }
        self.close_launcher();
        self.island.keysheet.open = false;
        self.island.catalog.open = false;
        self.settings_open = false;
        self.desk.menu = None;
        self.close_input();
        self.desk.focus_input = Some(false);
        let current = self.session_id.clone();
        let s = &mut self.island.sessions;
        s.open = true;
        s.query.clear();
        s.edit = None;
        s.note = None;
        if !s.listed {
            s.entries = merge(None, &Self::session_cwds(), &own_ids(), &read_digests(), &read_names());
        }
        s.sel = s.default_row(current.as_deref());
        s.fresh = true;
        if self.agent.is_some() && !self.pending.values().any(|p| matches!(p, Pending::ListSessions)) {
            self.request("session/list", json!({}), Pending::ListSessions);
        }
        self.fx(Fx::MenuOpen, None);
    }

    /// The harness's answer to `session/list`, or None when it has no list (the digests make it).
    pub(crate) fn on_session_list(&mut self, result: Option<&Value>) {
        let listed = result.and_then(|r| r["sessions"].as_array()).map(Vec::as_slice);
        let mut own = own_ids();
        own.extend(self.session_id.clone());
        let entries = merge(listed, &Self::session_cwds(), &own, &read_digests(), &read_names());
        let current = self.session_id.clone();
        let s = &mut self.island.sessions;
        s.listed = listed.is_some();
        s.replace(entries, current.as_deref());
    }

    /// Writes the current conversation's digest (a turn ended, or a session was loaded).
    pub(crate) fn save_digest(&mut self) {
        let Some(sid) = self.session_id.clone() else { return };
        let Some(d) = digest(&self.messages, now_ms()) else { return };
        let mut map = read_digests();
        if map.get(&sid).is_some_and(|old| old.n == d.n && old.you == d.you && old.agent == d.agent) {
            return;
        }
        map.insert(sid, d);
        write_digests(&map, &own_ids());
    }

    /// A session's history has been replayed (at start or after a switch): it is recorded as the
    /// shell's, the replayed prompts the shell wrote are marked as its own, and its digest is saved.
    pub(crate) fn loaded_replay(&mut self, result: &Value) {
        crate::record_session(self.session_id.as_deref().unwrap_or_default());
        self.on_config_options(&result["configOptions"]);
        self.loading = false;
        self.replay_user = None;
        self.streaming = None;
        // Every prompt the shell sends carries [OS context]: a replayed user message without it was
        // written by the harness, and the shell's own prompts ([OS], [OS heartbeat]…) are not the user's.
        for (role, text) in self.messages.iter_mut().filter(|(r, _)| matches!(r, Role::User)) {
            if !text.contains("[OS context]") || turns::by_shell(text) {
                *role = Role::System;
            }
        }
        self.save_digest();
    }

    /// Why a pick can't run now: the agent is away, a turn is running, or something is loading.
    fn switch_blocked(&self) -> Option<&'static str> {
        if self.agent.is_none() || matches!(self.state, AgentState::Offline | AgentState::Connecting) {
            return Some("sessions_offline");
        }
        let busy = self.state != AgentState::Idle
            || self.permission.is_some()
            || self.loading
            || self.pending.values().any(|p| matches!(p, Pending::Prompt | Pending::NewSession | Pending::LoadSession | Pending::SwitchSession));
        busy.then_some("sessions_busy")
    }

    /// Row `i`: 0 starts a new conversation, the others load their session.
    fn pick_session(&mut self, i: usize) {
        let id = match i {
            0 => None,
            _ => match self.island.sessions.selected_at(i) {
                Some(id) => Some(id),
                None => return,
            },
        };
        if id.is_some() && id == self.session_id {
            self.island.sessions.close();
            return;
        }
        if let Some(why) = self.switch_blocked().or_else(|| (id.is_some() && !self.can_load).then_some("sessions_no_load")) {
            self.island.sessions.note = Some(why);
            self.fx(Fx::Error, None);
            return;
        }
        self.island.sessions.close();
        self.fx(Fx::MenuSelect, None);
        match id {
            None => self.command_or_prompt("/new".into()),
            Some(id) => self.switch_session(id),
        }
    }

    /// The OS agent's other sessions, newest first, as the list shows them before the harness answers:
    /// (id, title, last used in ms). The launcher's recents.
    pub(crate) fn recent_sessions(&self) -> Vec<(String, String, i64)> {
        let current = self.session_id.clone();
        merge(None, &Self::session_cwds(), &own_ids(), &read_digests(), &read_names())
            .into_iter()
            .filter(|e| Some(&e.id) != current.as_ref())
            .map(|e| (e.id, e.title, e.at_ms))
            .collect()
    }

    /// Opens a session from elsewhere (the launcher's recents): loads it like a pick in the list, or says
    /// why it cannot. True when it loads.
    pub(crate) fn open_session(&mut self, id: String) -> bool {
        if Some(&id) == self.session_id.as_ref() {
            return true;
        }
        if let Some(why) = self.switch_blocked().or_else(|| (!self.can_load).then_some("sessions_no_load")) {
            self.show_caption(i18n::t(why), "", false, 1.8);
            self.fx(Fx::Error, None);
            return false;
        }
        self.switch_session(id);
        true
    }

    /// Loads another session into the shell's: its history replays into the conversation panel.
    fn switch_session(&mut self, id: String) {
        let previous = std::mem::take(&mut self.messages);
        self.island.sessions.restore = Some((self.session_id.replace(id.clone()), previous));
        self.loading = true;
        self.replay_user = None;
        self.streaming = None;
        self.reset_approvals();
        self.usage = crate::topbar::Usage::default();
        self.state = AgentState::Connecting;
        self.request("session/load", json!({ "sessionId": id, "cwd": Self::cwd(), "mcpServers": crate::mcp_servers() }), Pending::SwitchSession);
    }

    /// The switch is done: the session file points at it and the panel shows where the user is.
    pub(crate) fn on_switched(&mut self, result: &Value) {
        self.loaded_replay(result);
        self.island.sessions.restore = None;
        let sid = self.session_id.clone().unwrap_or_default();
        let _ = std::fs::write(session_file(), &sid);
        self.state = AgentState::Idle;
        let title = self.island.sessions.entries.iter().find(|e| e.id == sid).map(|e| e.title.clone()).unwrap_or_default();
        self.show_caption(i18n::t("sessions_switched"), &title, false, 4.0);
        self.write_usage();
    }

    /// The harness could not load it: the previous conversation comes back.
    pub(crate) fn switch_failed(&mut self, msg: &str) {
        if let Some((sid, messages)) = self.island.sessions.restore.take() {
            self.session_id = sid;
            self.messages = messages;
        }
        self.loading = false;
        self.state = AgentState::Idle;
        self.sys(format!("could not load the session ({msg})"));
        self.show_caption(i18n::t("error"), &i18n::tf("sessions_load_failed", msg), true, 6.0);
        self.fx(Fx::Error, None);
    }

    /// A background delete failed: the note says so and the list is asked for again.
    pub(crate) fn tick_sessions(&mut self) -> bool {
        if !self.island.sessions.delete_failed.swap(false, Ordering::Relaxed) {
            return false;
        }
        self.island.sessions.note = Some("sessions_delete_failed");
        self.island.sessions.listed = false;
        if self.island.sessions.open && self.agent.is_some() {
            self.request("session/list", json!({}), Pending::ListSessions);
        }
        true
    }

    /// Saves a name (empty: the session's own title comes back with the next list).
    fn rename_session(&mut self, id: &str, name: &str) {
        if save_name(id, name).is_err() {
            log::warn!("[sessions] could not save a name");
            return;
        }
        let name = one_line(name, NAME_MAX);
        if name.is_empty() {
            if self.agent.is_some() {
                self.request("session/list", json!({}), Pending::ListSessions);
            }
            return;
        }
        for e in self.island.sessions.entries.iter_mut().filter(|e| e.id == id) {
            e.title = name.clone();
        }
    }

    /// Deletes a session for good through the harness's CLI (never the current one); the row goes at once.
    fn delete_session(&mut self, id: &str) {
        if Some(id) == self.session_id.as_deref() || !valid_id(id) {
            return;
        }
        let Some(prog) = opencode_program(&self.agent_cmd) else {
            self.island.sessions.note = Some("sessions_no_delete");
            return;
        };
        let s = &mut self.island.sessions;
        s.entries.retain(|e| e.id != id);
        s.edit = None;
        s.note = None;
        s.sel = s.sel.min(s.shown().len());
        let mut map = read_digests();
        if map.remove(id).is_some() {
            write_digests(&map, &own_ids());
        }
        log::info!("[sessions] delete {id}");
        let failed = s.delete_failed.clone();
        let id = id.to_string();
        std::thread::spawn(move || {
            let mut c = Command::new("sh");
            // The program and the id are the script's $0 and $1, never parsed as shell text.
            c.args(["-c", "export PATH=\"$HOME/.npm-global/bin:$PATH\"; exec \"$0\" session delete \"$1\"", &prog, &id]);
            crate::childenv::for_app(&mut c).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
            if !c.status().is_ok_and(|s| s.success()) {
                failed.store(true, Ordering::Relaxed);
                crate::wake::poke();
            }
        });
    }

    /// Keys while the list is open (it takes every key).
    pub(crate) fn sessions_key(&mut self, key: &str, typed: Option<&str>) {
        let s = &mut self.island.sessions;
        if let Some(Edit::Rename { id, text }) = s.edit.as_mut() {
            match key {
                "escape" => s.edit = None,
                "enter" => {
                    let (id, text) = (id.clone(), text.clone());
                    s.edit = None;
                    self.rename_session(&id, &text);
                }
                "backspace" => {
                    text.pop();
                }
                _ => {
                    if let Some(ch) = typed.filter(|_| text.chars().count() < NAME_MAX) {
                        text.push_str(ch);
                    }
                }
            }
            return;
        }
        let rows = s.shown().len() + 1;
        let sel = s.sel.min(rows - 1);
        match key {
            "escape" if s.edit.is_some() => s.edit = None,
            "escape" => s.close(),
            "enter" => self.pick_session(sel),
            "up" => s.select((sel + rows - 1) % rows),
            "down" | "tab" => s.select((sel + 1) % rows),
            "f2" => self.edit_row(sel, true),
            "delete" => match s.edit.clone() {
                Some(Edit::Actions { id, armed: true }) => self.delete_session(&id),
                _ => self.arm_delete(sel),
            },
            "backspace" => {
                if s.query.pop().is_some() {
                    s.refilter();
                }
            }
            _ => {
                if let Some(ch) = typed {
                    s.query.push_str(ch);
                    s.refilter();
                    self.fx(if ch == " " { Fx::KeySpace } else { Fx::Key }, None);
                }
            }
        }
    }

    /// Row `i`'s action keys (right click), or its name in edit (`rename`). Only session rows have them.
    fn edit_row(&mut self, i: usize, rename: bool) {
        let s = &mut self.island.sessions;
        let Some(e) = s.selected_at(i).and_then(|id| s.entries.iter().find(|e| e.id == id)) else { return };
        let id = e.id.clone();
        s.edit = Some(if rename { Edit::Rename { text: e.title.clone(), id } } else { Edit::Actions { id, armed: false } });
        s.sel = i;
        s.fresh = false;
        s.note = None;
    }

    /// The first press of DELETE: the row's key turns red and waits for the second.
    fn arm_delete(&mut self, i: usize) {
        let s = &mut self.island.sessions;
        let Some(id) = s.selected_at(i) else { return };
        if Some(&id) == self.session_id.as_ref() {
            return;
        }
        s.edit = Some(Edit::Actions { id, armed: true });
        s.sel = i;
        s.fresh = false;
        s.note = Some("sessions_armed");
    }

    /// The list's size in the Island: wider than the dock under it, like the launcher.
    pub(crate) fn sessions_target(&self, vw: f32) -> Option<Target> {
        let s = &self.island.sessions;
        if !s.open {
            return None;
        }
        let lines = 1 + s.shown().len().max(1);
        Some(Target::new((vw - 120.0).min(MAX_W), PAD * 2.0 + HEAD_H + lines as f32 * ROW_H + FOOT_H, style::RADIUS_PANEL))
    }

    /// The query line, "New conversation", the sessions and the preview of the selected one.
    pub(crate) fn render_sessions(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let s = &mut self.island.sessions;
        let rows = s.shown().len() + 1;
        s.sel = s.sel.min(rows - 1);
        if s.slab.to(Some(s.sel), PAD + HEAD_H + s.sel as f32 * ROW_H) {
            self.island.wake();
        }
        let s = &self.island.sessions;
        let current = self.session_id.clone();
        let mono = |size: f32, color: gpui::Rgba, text: String| div().flex_none().whitespace_nowrap().font_family(style::mono()).text_size(px(size)).text_color(color).child(text);
        let caret = || div().flex_none().w(px(2.0)).h(px(16.0)).bg(style::text());
        let head = div()
            .h(px(HEAD_H))
            .px(px(14.0))
            .flex()
            .items_center()
            .gap(px(10.0))
            .child(icon(Icon::Clock, 13.0, style::faint()))
            .child(if s.query.is_empty() {
                div().flex_1().flex().items_center().gap(px(6.0)).child(caret()).child(mono(11.0, style::muted(), i18n::t("sessions_find").to_string()))
            } else {
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(1.0))
                    .child(div().truncate().font_family(style::sans()).text_size(px(15.0)).text_color(style::text()).child(s.query.clone()))
                    .child(caret())
            })
            .child(mono(10.0, style::faint(), i18n::t("esc_close").to_string()));

        let mut list = div().relative().flex().flex_col().child(
            self.session_row(0, cx)
                .child(div().flex_none().size(px(22.0)).flex().items_center().justify_center().child(icon(Icon::Plus, 14.0, style::text())))
                .child(div().flex_1().min_w_0().truncate().font_family(style::sans()).text_size(px(14.0)).text_color(style::text()).child(i18n::t("sessions_new")))
                .child(mono(10.0, style::faint(), "↵".into())),
        );
        let shown = s.shown();
        if shown.is_empty() {
            let why = if s.query.trim().is_empty() { "sessions_none" } else { "launcher_no_match" };
            list = list.child(div().h(px(ROW_H)).px(px(12.0)).flex().items_center().font_family(style::sans()).text_size(px(13.0)).text_color(style::muted()).child(i18n::t(why)));
        }
        for (k, e) in shown.iter().enumerate() {
            let i = k + 1;
            let here = Some(&e.id) == current.as_ref();
            let dot = div().flex_none().size(px(22.0)).flex().items_center().justify_center().when(here, |d| d.child(div().size(px(6.0)).rounded_full().bg(style::text())));
            let edit = s.edit.as_ref().filter(|ed| ed.id() == e.id);
            let title = match edit {
                Some(Edit::Rename { text, .. }) => div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(1.0))
                    .child(div().truncate().font_family(style::sans()).text_size(px(14.0)).text_color(style::text()).child(text.clone()))
                    .child(caret()),
                _ => div().flex_1().min_w_0().truncate().font_family(style::sans()).text_size(px(14.0)).text_color(if here { style::text() } else { style::muted() }).child(e.title.clone()),
            };
            let meta = match edit {
                Some(Edit::Actions { id, armed }) => self.action_keys(id, *armed, here, cx).into_any_element(),
                Some(Edit::Rename { .. }) => mono(10.0, style::faint(), "↵".into()).into_any_element(),
                None => {
                    let count = e.digest.as_ref().map(|d| i18n::tf("sessions_msgs", d.n));
                    let age = (e.at_ms > 0).then(|| clipboard::age(UNIX_EPOCH + Duration::from_millis(e.at_ms as u64)).upper());
                    div().flex_none().flex().items_center().gap(px(12.0)).children(count.map(|c| mono(10.0, style::faint(), c))).children(age.map(|a| mono(10.0, style::faint(), a))).into_any_element()
                }
            };
            let id = e.id.clone();
            list = list.child(
                self.session_row(i, cx)
                    .child(dot)
                    .child(title)
                    .child(meta)
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, _e, _w, cx| {
                            let s = &this.island.sessions;
                            if s.edit.as_ref().is_some_and(|ed| ed.id() == id) {
                                this.island.sessions.edit = None;
                            } else {
                                this.edit_row(i, false);
                            }
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    ),
            );
        }
        let foot = self.sessions_footer();
        let slab_y = s.slab.y();
        div()
            .size_full()
            .relative()
            .p(px(PAD))
            // Edged like the window switcher's slab: the fill alone fades into the glass while the agent thinks.
            .child(slab_el(PAD, PAD, slab_y, ROW_H, false).border_1().border_color(style::edge_lit()))
            .child(head)
            .child(list)
            .child(foot)
            .into_any_element()
    }

    /// A row: hovering selects it, a click picks it (a row whose name is in edit keeps the click).
    fn session_row(&self, i: usize, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        div()
            .id(("session", i))
            .h(px(ROW_H))
            .px(px(12.0))
            .flex()
            .items_center()
            .gap(px(12.0))
            .cursor_pointer()
            .on_hover(cx.listener(move |this, hovered: &bool, _w, cx| {
                let s = &mut this.island.sessions;
                if *hovered && s.sel != i && !matches!(s.edit, Some(Edit::Rename { .. })) {
                    s.select(i);
                    cx.notify();
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _e, _w, cx| {
                    if !matches!(this.island.sessions.edit, Some(Edit::Rename { .. })) {
                        this.pick_session(i);
                    }
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
    }

    /// A row's action keys: RENAME, DELETE (red while hovered or armed; not on the current session) and AGENTS.
    fn action_keys(&self, id: &str, armed: bool, current: bool, cx: &mut Context<Self>) -> gpui::Div {
        let key = |name: &'static str, label: &'static str| {
            div()
                .id(name)
                .flex_none()
                .h(px(22.0))
                .px(px(8.0))
                .flex()
                .items_center()
                .rounded(px(style::RADIUS_KEY_SMALL))
                .bg(style::key())
                .border_1()
                .border_color(style::edge())
                .font_family(style::mono())
                .text_size(px(9.0))
                .text_color(style::text())
                .cursor_pointer()
                .hover(|s| s.border_color(style::edge_lit()))
                .child(i18n::t(label))
        };
        let (rename, agents, delete) = (id.to_string(), id.to_string(), id.to_string());
        let stop = |cx: &mut Context<Self>| {
            cx.stop_propagation();
            cx.notify();
        };
        div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(6.0))
            .child(key("session-rename", "sessions_rename").on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _e, _w, cx| {
                    let s = &mut this.island.sessions;
                    let text = s.entries.iter().find(|e| e.id == rename).map(|e| e.title.clone()).unwrap_or_default();
                    s.edit = Some(Edit::Rename { id: rename.clone(), text });
                    stop(cx);
                }),
            ))
            .when(!current, |d| {
                d.child(
                    key("session-delete", if armed { "sessions_delete_again" } else { "sessions_delete" })
                        .when(armed, |k| k.text_color(style::red()).border_color(style::red())) // red: DESTRUCTIVE
                        .hover(|s| s.text_color(style::red())) // red: DESTRUCTIVE
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _e, _w, cx| {
                                match this.island.sessions.edit {
                                    Some(Edit::Actions { armed: true, .. }) => this.delete_session(&delete),
                                    _ => {
                                        this.island.sessions.edit = Some(Edit::Actions { id: delete.clone(), armed: true });
                                        this.island.sessions.note = Some("sessions_armed");
                                    }
                                }
                                stop(cx);
                            }),
                        ),
                )
            })
            .child(key("session-agents", "sessions_agents").on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _e, _w, cx| {
                    if valid_id(&agents) {
                        apps::spawn(&format!("os-agents --session {agents}"));
                    }
                    this.island.sessions.close();
                    stop(cx);
                }),
            ))
    }

    /// Under a hairline: a note, the hint of the row in edit, or the selected row's last exchange.
    fn sessions_footer(&self) -> gpui::Div {
        let s = &self.island.sessions;
        let line = |glyph: Icon, ink: gpui::Rgba, text: String| {
            div()
                .h(px(20.0))
                .flex()
                .items_center()
                .gap(px(10.0))
                .child(div().flex_none().w(px(22.0)).flex().justify_center().child(icon(glyph, 12.0, style::faint())))
                .child(div().flex_1().min_w_0().truncate().font_family(style::sans()).text_size(px(12.0)).text_color(ink).child(text))
        };
        let body: Vec<gpui::Div> = match (s.note, s.edit.as_ref(), s.selected()) {
            (Some(note), _, _) => vec![line(Icon::Info, style::text(), i18n::t(note).to_string())],
            (None, Some(Edit::Rename { .. }), _) => vec![line(Icon::Rename, style::muted(), i18n::t("sessions_rename_hint").to_string())],
            (None, _, None) => vec![line(Icon::Plus, style::muted(), i18n::t("sessions_new_hint").to_string())],
            (None, _, Some(e)) => match e.digest.as_ref() {
                Some(d) => {
                    let mut lines = Vec::new();
                    if !d.you.is_empty() {
                        lines.push(line(Icon::User, style::muted(), d.you.clone()));
                    }
                    if !d.agent.is_empty() {
                        lines.push(line(Icon::Sparkles, style::text(), d.agent.clone()));
                    }
                    lines
                }
                None => vec![line(Icon::Info, style::faint(), i18n::t("sessions_no_preview").to_string())],
            },
        };
        div()
            .h(px(FOOT_H))
            .mt(px(4.0))
            .mx(px(12.0))
            .pt(px(8.0))
            .border_t_1()
            .border_color(style::edge())
            .flex()
            .flex_col()
            .children(body)
    }
}

impl Sessions {
    /// The id of shown row `i` (1 and up).
    fn selected_at(&self, i: usize) -> Option<String> {
        i.checked_sub(1).and_then(|k| self.shown().get(k).map(|e| e.id.clone()))
    }

    /// The query changed: the first session that matches is selected (else "New conversation").
    fn refilter(&mut self) {
        self.fresh = false;
        self.edit = None;
        self.note = None;
        self.sel = usize::from(!self.query.trim().is_empty() && !self.shown().is_empty());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listed(id: &str, cwd: &str, title: &str, at: &str) -> Value {
        json!({ "sessionId": id, "cwd": cwd, "title": title, "updatedAt": at })
    }

    #[test]
    fn digest_counts_what_the_panel_shows() {
        let messages = vec![
            (Role::System, "connecting".to_string()),
            (Role::User, "[OS] You are the agent".to_string()),
            (Role::Agent, "Hello.".to_string()),
            (Role::User, "what is the weather\n\n[OS context] Local time".to_string()),
            (Role::Agent, "Sunny — **14** degrees.".to_string()),
        ];
        let d = digest(&messages, 5).unwrap();
        assert_eq!((d.n, d.first.as_str(), d.you.as_str(), d.agent.as_str(), d.at_ms), (3, "what is the weather", "what is the weather", "Sunny, 14 degrees.", 5));
        assert!(digest(&messages[..2], 0).is_none());
    }

    #[test]
    fn the_list_is_the_shells_own_sessions_in_its_folder() {
        let own: HashSet<String> = ["ses_a", "ses_b", "ses_c"].map(String::from).into();
        let mut digests = BTreeMap::new();
        digests.insert("ses_b".to_string(), Digest { n: 4, first: "plan my week".into(), you: "and friday?".into(), agent: "Done.".into(), at_ms: 1 });
        let mut names = BTreeMap::new();
        names.insert("os:ses_c".to_string(), "Taxes".to_string());
        let list = vec![
            listed("ses_a", "/home/u", "New session - 2026-12-01T10:00:00.000Z", "2026-12-01T10:00:00.000Z"),
            listed("ses_b", "/home/u", "OS agent greeting", "2026-12-03T10:00:00.000Z"),
            listed("ses_c", "/home/u", "Something", "2026-12-02T10:00:00.000Z"),
            // Not the shell's (the user's own OpenCode session), and the composer's folder.
            listed("ses_x", "/home/u", "Mine", "2026-12-04T10:00:00.000Z"),
            listed("ses_b2", "/home/u/.local/state/os/workspaces/composer-cwd", "Compose", "2026-12-04T10:00:00.000Z"),
        ];
        let out = merge(Some(&list), &["/home/u".to_string()], &own, &digests, &names);
        let ids: Vec<&str> = out.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(ids, ["ses_b", "ses_c", "ses_a"]);
        // The first message names it, then the user's name; a placeholder title gives way to the date.
        assert_eq!(out[0].title, "plan my week");
        assert_eq!(out[1].title, "Taxes");
        assert!(out[2].title.contains("01.12"));
        // Without a harness list the digests make it.
        let out = merge(None, &["/home/u".to_string()], &own, &digests, &names);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].digest.as_ref().map(|d| d.n), Some(4));
    }

    #[test]
    fn filtering_selection_and_ids() {
        let mut s = Sessions::new();
        s.entries = ["alpha plan", "beta", "gamma plan"]
            .iter()
            .enumerate()
            .map(|(i, t)| Entry { id: format!("ses_{i}"), title: t.to_string(), at_ms: 0, digest: None })
            .collect();
        s.query = "plan".into();
        s.refilter();
        assert_eq!((s.shown().len(), s.sel), (2, 1));
        assert_eq!(s.selected_at(2).as_deref(), Some("ses_2"));
        s.query = "zzz".into();
        s.refilter();
        assert_eq!(s.sel, 0);
        s.query.clear();
        s.sel = 3;
        s.replace(s.entries[1..].to_vec(), None);
        // The selected session (ses_2) moved up one row.
        assert_eq!(s.sel, 2);
        assert!(valid_id("ses_ABC123") && !valid_id("ses x") && !valid_id("$(rm)") && !valid_id(""));
        assert_eq!(opencode_program("opencode acp").as_deref(), Some("opencode"));
        assert_eq!(opencode_program("/usr/bin/opencode acp").as_deref(), Some("/usr/bin/opencode"));
        assert_eq!(opencode_program("python3 fake.py"), None);
        assert_eq!(one_line("a\n b\t\u{7}c", 10), "a b c");
        assert_eq!(one_line("abcdef", 4), "abc…");
    }
}
