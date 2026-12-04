//! The rule schema: what the agent writes (`rule_create`) and what ~/.config/os/rules/<id>.json holds.
//!
//! ```json
//! { "id": "work-mornings", "name": "Work mornings", "enabled": true,
//!   "trigger": { "type": "time", "at": "09:00", "days": "weekdays" },
//!   "conditions": [ { "type": "battery", "above": 15 } ],
//!   "actions": [ { "type": "workspace", "to": "work" }, { "type": "agent", "prompt": "Show today's agenda" } ],
//!   "created_by": "agent" }
//! ```
//! Parsing checks the shape and every value and names each problem by its place ("actions[1].to: ...");
//! `validate` adds the checks that need the home folder (paths) and the rule as a whole.
use crate::expr::Expr;
use crate::job::Job;
use crate::schedule::{Clock, Cron, Days};
use chrono::NaiveDateTime;
use serde_json::{json, Map, Value};
use std::path::{Component, Path, PathBuf};

pub const MAX_CONDITIONS: usize = 8;
pub const MAX_ACTIONS: usize = 8;
pub const MAX_NAME: usize = 60;
pub const MAX_TEXT: usize = 500;
/// An agent prompt on an interval runs at most this often (minutes).
pub const AGENT_MIN_EVERY: u32 = 30;

/// `os-ctl` verbs a rule may run.
pub const OS_CTL: [&str; 12] = [
    "volume up",
    "volume down",
    "volume mute",
    "mic mute",
    "brightness up",
    "brightness down",
    "media play",
    "media next",
    "media prev",
    "power lock",
    "shot full",
    "shot window",
];

/// Settings a rule may change, with their values (a range for numbers).
pub const SETTINGS: [(&str, &[&str]); 4] = [
    ("power_profile", &["performance", "balanced", "power-saver"]),
    ("dnd", &["on", "off"]),
    ("volume", &["0-100"]),
    ("brightness", &["5-100"]),
];

pub const TILE_OPS: [&str; 5] = ["refresh", "open", "pin", "unpin", "retire"];

pub const TRIGGERS: [&str; 16] = [
    "once",
    "time",
    "every",
    "cron",
    "app_opened",
    "app_closed",
    "workspace_switched",
    "file_created",
    "collection_changed",
    "battery",
    "charging",
    "network",
    "idle",
    "resume",
    "login",
    "new_day",
];
pub const CONDITIONS: [&str; 9] = ["time_window", "days", "workspace", "app_focused", "app_running", "battery", "charging", "network", "expr"];
pub const ACTIONS: [&str; 10] = ["notify", "os_ctl", "workspace", "launch", "tile", "move_file", "copy_file", "setting", "activity", "agent"];
/// Live Activity kinds a rule may start (the recording is the shell's own).
pub const ACTIVITY_KINDS: [&str; 7] = ["timer", "progress", "media", "call", "build", "download", "custom"];

#[derive(Clone, Debug, PartialEq)]
pub enum Trigger {
    /// One local date and time.
    Once(NaiveDateTime),
    At { at: Clock, days: Days },
    Every { minutes: u32 },
    Cron(Cron),
    AppOpened(String),
    AppClosed(String),
    /// None: any switch.
    WorkspaceSwitched(Option<String>),
    FileCreated { dir: String, glob: String },
    CollectionChanged(String),
    /// Fires when the level drops below N.
    BatteryBelow(u8),
    /// Fires when the level reaches N.
    BatteryAbove(u8),
    Charging(bool),
    Network(bool),
    Idle,
    Resume,
    Login,
    NewDay,
}

impl Trigger {
    /// Triggers the timer wheel drives.
    pub fn is_timed(&self) -> bool {
        matches!(self, Trigger::Once(_) | Trigger::At { .. } | Trigger::Every { .. } | Trigger::Cron(_))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Condition {
    /// From..to on the given days (to before from: across midnight).
    TimeWindow { from: Clock, to: Clock, days: Days },
    Days(Days),
    Workspace(String),
    AppFocused(String),
    AppRunning(String),
    BatteryBelow(u8),
    BatteryAbove(u8),
    Charging(bool),
    Network(bool),
    Expr(Expr),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Notify { title: Option<String>, text: String, quiet: bool },
    OsCtl(String),
    Workspace(String),
    Launch(String),
    Tile { op: String, id: String },
    /// `from` None: the file the trigger saw.
    MoveFile { from: Option<String>, to: String },
    CopyFile { from: Option<String>, to: String },
    Setting { key: String, value: String },
    /// A Live Activity in the Island; with `minutes` it counts down.
    Activity { kind: String, title: String, minutes: Option<u32> },
    Agent(String),
}

impl Action {
    pub fn kind(&self) -> &'static str {
        match self {
            Action::Notify { .. } => "notify",
            Action::OsCtl(_) => "os_ctl",
            Action::Workspace(_) => "workspace",
            Action::Launch(_) => "launch",
            Action::Tile { .. } => "tile",
            Action::MoveFile { .. } => "move_file",
            Action::CopyFile { .. } => "copy_file",
            Action::Setting { .. } => "setting",
            Action::Activity { .. } => "activity",
            Action::Agent(_) => "agent",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Rule {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    pub trigger: Trigger,
    pub conditions: Vec<Condition>,
    pub actions: Vec<Action>,
    /// "agent" or "user".
    pub created_by: String,
    /// Run state, kept apart from the definition (store.rs); never part of the rule file.
    pub last_run: Option<u64>,
    pub last_result: Option<String>,
    pub run_count: u64,
    /// When the engine last dealt with it (ran, held, skipped or missed): where a schedule picks up after
    /// a restart.
    pub last_seen: Option<u64>,
    /// A scheduled job's settings (job.rs).
    pub job: Option<Job>,
}

/// A rule id: lowercase letters, digits and dashes.
pub fn id_ok(id: &str) -> bool {
    !id.is_empty() && id.len() <= 48 && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-') && !id.starts_with('-')
}

/// An id from a name: "Work mornings!" -> "work-mornings" (Turkish letters folded).
pub fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars().flat_map(char::to_lowercase) {
        let c = match c {
            'ı' => 'i',
            'ş' => 's',
            'ğ' => 'g',
            'ü' => 'u',
            'ö' => 'o',
            'ç' => 'c',
            c => c,
        };
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    let mut s: String = out.trim_matches('-').chars().take(40).collect();
    s = s.trim_end_matches('-').to_string();
    if s.is_empty() {
        "rule".into()
    } else {
        s
    }
}

/// A window class, desktop id, workspace name or collection name: printable, short, no path or shell
/// characters.
fn name_ok(s: &str) -> bool {
    !s.is_empty() && s.chars().count() <= 64 && s.chars().all(|c| c.is_alphanumeric() || " ._-+".contains(c))
}

/// A tile id as os-mcp writes them.
fn tile_id_ok(s: &str) -> bool {
    !s.is_empty() && s.len() <= 80 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Expands a leading "~" or "$HOME"; the result is absolute only when the input was.
pub fn expand(p: &str, home: &Path) -> PathBuf {
    let p = p.trim();
    if p == "~" || p == "$HOME" {
        return home.to_path_buf();
    }
    if let Some(rest) = p.strip_prefix("~/").or_else(|| p.strip_prefix("$HOME/")) {
        return home.join(rest);
    }
    PathBuf::from(p)
}

/// A path inside the home folder without "..": the lexical check (fileop.rs also resolves links).
pub fn in_home(p: &Path, home: &Path) -> bool {
    p.is_absolute() && p.starts_with(home) && p != home && !p.components().any(|c| matches!(c, Component::ParentDir))
}

/// Folders of programs on the PATH: a file put there would shadow a command.
const BIN_DIRS: [&str; 1] = ["bin"];

/// Where a file action may read or write: inside the home folder, in no hidden folder (~/.config with
/// its autostart, ~/.local with its bin, ~/.ssh, ~/.gnupg), in no protected place (os-protect, the list
/// os-mcp's file tools obey) and not in ~/bin. Sources too: a copy out of a secret folder is a leak.
/// Lexical; fileop.rs checks the resolved path again.
pub fn place_ok(p: &Path, home: &Path) -> Result<(), String> {
    if !in_home(p, home) {
        return Err(format!("{} is outside your home folder", p.display()));
    }
    if os_protect::is_protected(p, home) || !os_protect::is_plain_home_path(p, home) {
        return Err(format!("{} is in a hidden or protected folder (configuration, keys, the OS's state)", p.display()));
    }
    if BIN_DIRS.iter().any(|b| p.starts_with(home.join(b))) {
        return Err(format!("{} is a folder of programs", p.display()));
    }
    Ok(())
}

/// The same folder, whatever the trailing slashes.
fn same_dir(a: &Path, b: &Path) -> bool {
    a.components().eq(b.components())
}

/// Verbs of an agent prompt that would write (a collection_changed rule must not write what it watches).
/// ("update" and "change" are left out: "keep the tile updated" only reads it.)
const WRITE_VERBS: [&str; 11] = ["add", "append", "insert", "write", "save", "delete", "remove", "ekle", "kaydet", "yaz", "sil"];

/// Whether an agent prompt asks to write the collection it is about: it names the collection (or
/// {collection}) and a writing verb.
fn writes_collection(prompt: &str, name: &str) -> bool {
    let p = prompt.to_lowercase();
    let words: Vec<&str> = p.split(|c: char| !c.is_alphanumeric() && c != '_' && c != '-').filter(|w| !w.is_empty()).collect();
    let names = p.contains("{collection}") || words.iter().any(|w| *w == name.to_lowercase());
    names && words.iter().any(|w| WRITE_VERBS.contains(w))
}

/// The folder a file action writes into, when it has no {placeholders} (those are checked when it runs).
fn file_target(a: &Action, home: &Path) -> Option<PathBuf> {
    match a {
        Action::MoveFile { to, .. } | Action::CopyFile { to, .. } if !to.contains('{') => Some(expand(to, home)),
        _ => None,
    }
}

/// A loop of file rules among the enabled ones: a file_created rule whose move or copy lands in a
/// folder another rule watches, and so on back to the first. The names of the rules in it.
pub fn file_loop(rules: &[Rule], home: &Path) -> Option<Vec<String>> {
    let edges: Vec<(&Rule, PathBuf, Vec<PathBuf>)> = rules
        .iter()
        .filter(|r| r.enabled)
        .filter_map(|r| match &r.trigger {
            Trigger::FileCreated { dir, .. } => Some((r, expand(dir, home), r.actions.iter().filter_map(|a| file_target(a, home)).collect())),
            _ => None,
        })
        .collect();
    // Depth-first from each rule over "writes into the folder of".
    fn walk<'a>(at: usize, edges: &[(&'a Rule, PathBuf, Vec<PathBuf>)], path: &mut Vec<usize>) -> bool {
        for to in &edges[at].2 {
            for (j, (_, dir, _)) in edges.iter().enumerate() {
                if !same_dir(to, dir) {
                    continue;
                }
                if j == path[0] {
                    return true;
                }
                if !path.contains(&j) {
                    path.push(j);
                    if walk(j, edges, path) {
                        return true;
                    }
                    path.pop();
                }
            }
        }
        false
    }
    (0..edges.len()).find_map(|i| {
        let mut path = vec![i];
        walk(i, &edges, &mut path).then(|| path.iter().map(|&k| edges[k].0.name.clone()).collect())
    })
}

/// An agent-prompt rule the agent saved waits for the user: it is kept off unless the user had it on and
/// its trigger, conditions and actions did not change. True when it was turned off.
pub fn hold_for_user(old: Option<&Rule>, new: &mut Rule) -> bool {
    let approved = old.is_some_and(|o| o.enabled && o.trigger == new.trigger && o.conditions == new.conditions && o.actions == new.actions && o.job == new.job);
    if new.enabled && new.has_agent() && !approved {
        new.enabled = false;
        return true;
    }
    false
}

fn s<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
}

fn need<'a>(v: &'a Value, key: &str, at: &str) -> Result<&'a str, String> {
    s(v, key).ok_or_else(|| format!("{at}.{key}: required"))
}

fn percent(v: &Value, key: &str, at: &str) -> Result<Option<u8>, String> {
    match v.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(n) => n.as_u64().filter(|n| (1..=100).contains(n)).map(|n| Some(n as u8)).ok_or_else(|| format!("{at}.{key}: a percentage 1-100")),
    }
}

fn flag(v: &Value, key: &str, at: &str) -> Result<bool, String> {
    v.get(key).and_then(Value::as_bool).ok_or_else(|| format!("{at}.{key}: true or false"))
}

fn kind<'a>(v: &'a Value, at: &str, known: &[&str]) -> Result<&'a str, String> {
    if !v.is_object() {
        return Err(format!("{at}: an object with a \"type\""));
    }
    let t = need(v, "type", at)?;
    if !known.contains(&t) {
        return Err(format!("{at}.type: \"{t}\" is not one of {}", known.join(", ")));
    }
    Ok(t)
}

fn class(v: &Value, key: &str, at: &str) -> Result<String, String> {
    let c = need(v, key, at)?;
    if !name_ok(c) {
        return Err(format!("{at}.{key}: \"{c}\" is not a window class"));
    }
    Ok(c.to_string())
}

fn battery_pair(v: &Value, at: &str) -> Result<(Option<u8>, Option<u8>), String> {
    let (below, above) = (percent(v, "below", at)?, percent(v, "above", at)?);
    match (below, above) {
        (Some(_), Some(_)) | (None, None) => Err(format!("{at}: exactly one of below or above")),
        pair => Ok(pair),
    }
}

pub fn parse_trigger(v: &Value) -> Result<Trigger, String> {
    let at = "trigger";
    Ok(match kind(v, at, &TRIGGERS)? {
        "once" => Trigger::Once(parse_once(need(v, "at", at)?)?),
        "time" => Trigger::At {
            at: Clock::parse(need(v, "at", at)?).map_err(|e| format!("trigger.at: {e}"))?,
            days: Days::parse(v.get("days").unwrap_or(&Value::Null)).map_err(|e| format!("trigger.{e}"))?,
        },
        "every" => {
            let m = v.get("minutes").and_then(Value::as_u64).filter(|m| (1..=1440).contains(m)).ok_or("trigger.minutes: 1-1440")?;
            Trigger::Every { minutes: m as u32 }
        }
        "cron" => Trigger::Cron(Cron::parse(need(v, "expr", at)?).map_err(|e| format!("trigger.expr: {e}"))?),
        "app_opened" => Trigger::AppOpened(class(v, "class", at)?),
        "app_closed" => Trigger::AppClosed(class(v, "class", at)?),
        "workspace_switched" => match s(v, "workspace") {
            Some(w) if name_ok(w) => Trigger::WorkspaceSwitched(Some(w.to_string())),
            Some(w) => return Err(format!("trigger.workspace: \"{w}\" is not a workspace name")),
            None => Trigger::WorkspaceSwitched(None),
        },
        "file_created" => {
            let glob = s(v, "glob").unwrap_or("*");
            if glob.contains('/') || glob.len() > 80 {
                return Err("trigger.glob: a file name pattern like *.pdf (no folders)".into());
            }
            Trigger::FileCreated { dir: need(v, "dir", at)?.to_string(), glob: glob.to_string() }
        }
        "collection_changed" => {
            let n = need(v, "name", at)?;
            if !name_ok(n) || n.contains(' ') {
                return Err(format!("trigger.name: \"{n}\" is not a collection name"));
            }
            Trigger::CollectionChanged(n.to_string())
        }
        "battery" => match battery_pair(v, at)? {
            (Some(b), _) => Trigger::BatteryBelow(b),
            (_, Some(a)) => Trigger::BatteryAbove(a),
            _ => unreachable!("battery_pair gives one"),
        },
        "charging" => Trigger::Charging(flag(v, "on", at)?),
        "network" => Trigger::Network(flag(v, "up", at)?),
        "idle" => Trigger::Idle,
        "resume" => Trigger::Resume,
        "login" => Trigger::Login,
        _ => Trigger::NewDay,
    })
}

/// "2026-12-05 09:00" (also with a T).
pub fn parse_once(s: &str) -> Result<NaiveDateTime, String> {
    NaiveDateTime::parse_from_str(&s.replace('T', " "), "%Y-%m-%d %H:%M").map_err(|_| format!("trigger.at: \"{s}\" is not a date and time (YYYY-MM-DD HH:MM)"))
}

pub fn trigger_json(t: &Trigger) -> Value {
    match t {
        Trigger::Once(at) => json!({ "type": "once", "at": at.format("%Y-%m-%d %H:%M").to_string() }),
        Trigger::At { at, days } => json!({ "type": "time", "at": at.text(), "days": days.to_json() }),
        Trigger::Every { minutes } => json!({ "type": "every", "minutes": minutes }),
        Trigger::Cron(c) => json!({ "type": "cron", "expr": c.src }),
        Trigger::AppOpened(c) => json!({ "type": "app_opened", "class": c }),
        Trigger::AppClosed(c) => json!({ "type": "app_closed", "class": c }),
        Trigger::WorkspaceSwitched(w) => match w {
            Some(w) => json!({ "type": "workspace_switched", "workspace": w }),
            None => json!({ "type": "workspace_switched" }),
        },
        Trigger::FileCreated { dir, glob } => json!({ "type": "file_created", "dir": dir, "glob": glob }),
        Trigger::CollectionChanged(n) => json!({ "type": "collection_changed", "name": n }),
        Trigger::BatteryBelow(n) => json!({ "type": "battery", "below": n }),
        Trigger::BatteryAbove(n) => json!({ "type": "battery", "above": n }),
        Trigger::Charging(on) => json!({ "type": "charging", "on": on }),
        Trigger::Network(up) => json!({ "type": "network", "up": up }),
        Trigger::Idle => json!({ "type": "idle" }),
        Trigger::Resume => json!({ "type": "resume" }),
        Trigger::Login => json!({ "type": "login" }),
        Trigger::NewDay => json!({ "type": "new_day" }),
    }
}

pub fn parse_condition(v: &Value, i: usize) -> Result<Condition, String> {
    let at = format!("conditions[{i}]");
    let at = at.as_str();
    Ok(match kind(v, at, &CONDITIONS)? {
        "time_window" => Condition::TimeWindow {
            from: Clock::parse(need(v, "from", at)?).map_err(|e| format!("{at}.from: {e}"))?,
            to: Clock::parse(need(v, "to", at)?).map_err(|e| format!("{at}.to: {e}"))?,
            days: Days::parse(v.get("days").unwrap_or(&Value::Null)).map_err(|e| format!("{at}.{e}"))?,
        },
        "days" => Condition::Days(Days::parse(v.get("days").unwrap_or(&Value::Null)).map_err(|e| format!("{at}.{e}"))?),
        "workspace" => {
            let w = need(v, "is", at)?;
            if !name_ok(w) {
                return Err(format!("{at}.is: \"{w}\" is not a workspace name"));
            }
            Condition::Workspace(w.to_string())
        }
        "app_focused" => Condition::AppFocused(class(v, "class", at)?),
        "app_running" => Condition::AppRunning(class(v, "class", at)?),
        "battery" => match battery_pair(v, at)? {
            (Some(b), _) => Condition::BatteryBelow(b),
            (_, Some(a)) => Condition::BatteryAbove(a),
            _ => unreachable!("battery_pair gives one"),
        },
        "charging" => Condition::Charging(flag(v, "on", at)?),
        "network" => Condition::Network(flag(v, "up", at)?),
        _ => Condition::Expr(Expr::parse(need(v, "expr", at)?).map_err(|e| format!("{at}.{e}"))?),
    })
}

pub fn condition_json(c: &Condition) -> Value {
    match c {
        Condition::TimeWindow { from, to, days } => json!({ "type": "time_window", "from": from.text(), "to": to.text(), "days": days.to_json() }),
        Condition::Days(d) => json!({ "type": "days", "days": d.to_json() }),
        Condition::Workspace(w) => json!({ "type": "workspace", "is": w }),
        Condition::AppFocused(c) => json!({ "type": "app_focused", "class": c }),
        Condition::AppRunning(c) => json!({ "type": "app_running", "class": c }),
        Condition::BatteryBelow(n) => json!({ "type": "battery", "below": n }),
        Condition::BatteryAbove(n) => json!({ "type": "battery", "above": n }),
        Condition::Charging(on) => json!({ "type": "charging", "on": on }),
        Condition::Network(up) => json!({ "type": "network", "up": up }),
        Condition::Expr(e) => json!({ "type": "expr", "expr": e.src }),
    }
}

fn text(v: &Value, key: &str, at: &str) -> Result<String, String> {
    let t = need(v, key, at)?;
    if t.chars().count() > MAX_TEXT {
        return Err(format!("{at}.{key}: at most {MAX_TEXT} characters"));
    }
    Ok(t.to_string())
}

/// A setting's value, checked against its allowlist entry.
pub fn setting_ok(key: &str, value: &str) -> Result<(), String> {
    let Some((_, allowed)) = SETTINGS.iter().find(|(k, _)| *k == key) else {
        return Err(format!("\"{key}\" is not a setting a rule may change ({})", SETTINGS.iter().map(|(k, _)| *k).collect::<Vec<_>>().join(", ")));
    };
    if let Some((lo, hi)) = allowed.first().and_then(|r| r.split_once('-')).filter(|_| allowed.len() == 1) {
        let (lo, hi): (u32, u32) = (lo.parse().unwrap_or(0), hi.parse().unwrap_or(100));
        return match value.trim_end_matches('%').parse::<u32>() {
            Ok(n) if (lo..=hi).contains(&n) => Ok(()),
            _ => Err(format!("{key}: a number {lo}-{hi}")),
        };
    }
    if allowed.contains(&value) {
        Ok(())
    } else {
        Err(format!("{key}: one of {}", allowed.join(", ")))
    }
}

pub fn parse_action(v: &Value, i: usize) -> Result<Action, String> {
    let at = format!("actions[{i}]");
    let at = at.as_str();
    Ok(match kind(v, at, &ACTIONS)? {
        "notify" => {
            let level = s(v, "level").unwrap_or("normal");
            if !["quiet", "normal"].contains(&level) {
                return Err(format!("{at}.level: quiet or normal"));
            }
            let title = match s(v, "title") {
                Some(t) if t.chars().count() > 80 => return Err(format!("{at}.title: at most 80 characters")),
                t => t.map(str::to_string),
            };
            Action::Notify { title, text: text(v, "text", at)?, quiet: level == "quiet" }
        }
        "os_ctl" => {
            let verb = need(v, "verb", at)?.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
            if !OS_CTL.contains(&verb.as_str()) {
                return Err(format!("{at}.verb: \"{verb}\" is not allowed (allowed: {})", OS_CTL.join(", ")));
            }
            Action::OsCtl(verb)
        }
        "workspace" => {
            let w = need(v, "to", at)?;
            if !name_ok(w) {
                return Err(format!("{at}.to: \"{w}\" is not a workspace name"));
            }
            Action::Workspace(w.to_string())
        }
        "launch" => {
            let app = need(v, "app", at)?;
            if !name_ok(app) {
                return Err(format!("{at}.app: a desktop id or app name like \"firefox\" (no commands)"));
            }
            Action::Launch(app.to_string())
        }
        "tile" => {
            let op = need(v, "op", at)?;
            if !TILE_OPS.contains(&op) {
                return Err(format!("{at}.op: one of {}", TILE_OPS.join(", ")));
            }
            let id = need(v, "id", at)?;
            if !tile_id_ok(id) {
                return Err(format!("{at}.id: \"{id}\" is not a tile id"));
            }
            Action::Tile { op: op.to_string(), id: id.to_string() }
        }
        k @ ("move_file" | "copy_file") => {
            let from = s(v, "from").map(str::to_string);
            let to = need(v, "to", at)?.to_string();
            if k == "move_file" {
                Action::MoveFile { from, to }
            } else {
                Action::CopyFile { from, to }
            }
        }
        "setting" => {
            let key = need(v, "key", at)?;
            let value = match v.get("value") {
                Some(Value::String(s)) => s.trim().to_string(),
                Some(Value::Number(n)) => n.to_string(),
                Some(Value::Bool(b)) => (if *b { "on" } else { "off" }).to_string(),
                _ => return Err(format!("{at}.value: required")),
            };
            setting_ok(key, &value).map_err(|e| format!("{at}: {e}"))?;
            Action::Setting { key: key.to_string(), value }
        }
        "activity" => {
            let kind = s(v, "kind").unwrap_or("timer");
            if !ACTIVITY_KINDS.contains(&kind) {
                return Err(format!("{at}.kind: one of {}", ACTIVITY_KINDS.join(", ")));
            }
            let title = text(v, "title", at)?;
            if title.chars().count() > 48 {
                return Err(format!("{at}.title: at most 48 characters"));
            }
            let minutes = match v.get("minutes") {
                None | Some(Value::Null) => None,
                Some(m) => match m.as_u64() {
                    Some(m @ 1..=1440) => Some(m as u32),
                    _ => return Err(format!("{at}.minutes: 1-1440")),
                },
            };
            if kind == "timer" && minutes.is_none() {
                return Err(format!("{at}.minutes: a timer needs minutes"));
            }
            Action::Activity { kind: kind.to_string(), title, minutes }
        }
        _ => Action::Agent(text(v, "prompt", at)?),
    })
}

pub fn action_json(a: &Action) -> Value {
    let file = |k: &str, from: &Option<String>, to: &str| {
        let mut m = Map::new();
        m.insert("type".into(), json!(k));
        if let Some(f) = from {
            m.insert("from".into(), json!(f));
        }
        m.insert("to".into(), json!(to));
        Value::Object(m)
    };
    match a {
        Action::Notify { title, text, quiet } => {
            let mut v = json!({ "type": "notify", "text": text, "level": if *quiet { "quiet" } else { "normal" } });
            if let Some(t) = title {
                v["title"] = json!(t);
            }
            v
        }
        Action::OsCtl(verb) => json!({ "type": "os_ctl", "verb": verb }),
        Action::Workspace(w) => json!({ "type": "workspace", "to": w }),
        Action::Launch(app) => json!({ "type": "launch", "app": app }),
        Action::Tile { op, id } => json!({ "type": "tile", "op": op, "id": id }),
        Action::MoveFile { from, to } => file("move_file", from, to),
        Action::CopyFile { from, to } => file("copy_file", from, to),
        Action::Setting { key, value } => json!({ "type": "setting", "key": key, "value": value }),
        Action::Activity { kind, title, minutes } => {
            let mut v = json!({ "type": "activity", "kind": kind, "title": title });
            if let Some(m) = minutes {
                v["minutes"] = json!(m);
            }
            v
        }
        Action::Agent(p) => json!({ "type": "agent", "prompt": p }),
    }
}

impl Rule {
    /// Parses a rule and validates it against the home folder. All problems, each with its place.
    pub fn parse(v: &Value, home: &Path) -> Result<Rule, Vec<String>> {
        let mut errs = Vec::new();
        if !v.is_object() {
            return Err(vec!["a rule is a JSON object with name, trigger and actions".into()]);
        }
        let name = s(v, "name").unwrap_or("").to_string();
        if name.is_empty() {
            errs.push("name: required (a short title like \"Work mornings\")".into());
        } else if name.chars().count() > MAX_NAME {
            errs.push(format!("name: at most {MAX_NAME} characters"));
        }
        let id = match s(v, "id") {
            Some(id) if id_ok(id) => id.to_string(),
            Some(id) => {
                errs.push(format!("id: \"{id}\" (lowercase letters, digits and dashes)"));
                String::new()
            }
            None => slug(&name),
        };
        let enabled = match v.get("enabled") {
            None | Some(Value::Null) => true,
            Some(Value::Bool(b)) => *b,
            Some(_) => {
                errs.push("enabled: true or false".into());
                true
            }
        };
        let trigger = match v.get("trigger") {
            Some(t) => parse_trigger(t).map_err(|e| errs.push(e)).ok(),
            None => {
                errs.push("trigger: required".into());
                None
            }
        };
        let list = |key: &str| v.get(key).map(|x| x.as_array().cloned().ok_or(format!("{key}: a list"))).unwrap_or(Ok(Vec::new()));
        let conditions: Vec<Condition> = match list("conditions") {
            Ok(l) if l.len() > MAX_CONDITIONS => {
                errs.push(format!("conditions: at most {MAX_CONDITIONS}"));
                Vec::new()
            }
            Ok(l) => l.iter().enumerate().filter_map(|(i, c)| parse_condition(c, i).map_err(|e| errs.push(e)).ok()).collect(),
            Err(e) => {
                errs.push(e);
                Vec::new()
            }
        };
        let actions: Vec<Action> = match list("actions") {
            Ok(l) if l.is_empty() => {
                errs.push("actions: at least one".into());
                Vec::new()
            }
            Ok(l) if l.len() > MAX_ACTIONS => {
                errs.push(format!("actions: at most {MAX_ACTIONS}"));
                Vec::new()
            }
            Ok(l) => l.iter().enumerate().filter_map(|(i, a)| parse_action(a, i).map_err(|e| errs.push(e)).ok()).collect(),
            Err(e) => {
                errs.push(e);
                Vec::new()
            }
        };
        let created_by = match s(v, "created_by") {
            Some(c @ ("agent" | "user")) => c.to_string(),
            Some(c) => {
                errs.push(format!("created_by: \"{c}\" (agent or user)"));
                String::new()
            }
            None => "agent".into(),
        };
        let job = match v.get("job") {
            None | Some(Value::Null) => None,
            Some(j) => Job::parse(j).map_err(|e| errs.extend(e)).ok(),
        };
        let Some(trigger) = trigger.filter(|_| errs.is_empty()) else { return Err(errs) };
        let rule = Rule { id, name, enabled, trigger, conditions, actions, created_by, last_run: None, last_result: None, run_count: 0, last_seen: None, job };
        let more = rule.validate(home);
        if more.is_empty() {
            Ok(rule)
        } else {
            Err(more)
        }
    }

    /// Checks that need the home folder and the whole rule.
    pub fn validate(&self, home: &Path) -> Vec<String> {
        let mut errs = Vec::new();
        let file_trigger = matches!(self.trigger, Trigger::FileCreated { .. });
        let watched = match &self.trigger {
            Trigger::FileCreated { dir, .. } => {
                let d = expand(dir, home);
                if let Err(e) = place_ok(&d, home) {
                    errs.push(format!("trigger.dir: \"{dir}\" must be a plain folder inside your home folder (like ~/Downloads): {e}"));
                }
                Some(d)
            }
            _ => None,
        };
        for (i, a) in self.actions.iter().enumerate() {
            if let Action::MoveFile { from, to } | Action::CopyFile { from, to } = a {
                if let Err(e) = place_ok(&expand(to, home), home) {
                    errs.push(format!("actions[{i}].to: \"{to}\" must be a plain folder inside your home folder: {e}"));
                }
                match from {
                    Some(f) => {
                        if let Err(e) = place_ok(&expand(f, home), home) {
                            errs.push(format!("actions[{i}].from: \"{f}\" must be inside your home folder, outside hidden and protected folders: {e}"));
                        }
                    }
                    None if !file_trigger => errs.push(format!("actions[{i}].from: required unless the trigger is file_created")),
                    None => {}
                }
            }
            if let (Some(w), Some(t)) = (&watched, file_target(a, home)) {
                if same_dir(w, &t) {
                    errs.push(format!("actions[{i}].to: the rule watches that folder, so each file would set it off again (a loop)"));
                }
            }
            if let (Action::Agent(p), Trigger::CollectionChanged(n)) = (a, &self.trigger) {
                if writes_collection(p, n) {
                    errs.push(format!("actions[{i}].prompt: the agent would change \"{n}\", which sets this rule off again (a loop); use a time trigger instead"));
                }
            }
            if let (Action::Agent(_), Trigger::Every { minutes }) = (a, &self.trigger) {
                if *minutes < AGENT_MIN_EVERY {
                    errs.push(format!("actions[{i}]: an agent prompt runs at most every {AGENT_MIN_EVERY} minutes (trigger.minutes is {minutes})"));
                }
            }
        }
        if let Trigger::Cron(c) = &self.trigger {
            if self.has_agent() && c.min_gap_minutes() < AGENT_MIN_EVERY {
                errs.push(format!("trigger.expr: an agent prompt runs at most every {AGENT_MIN_EVERY} minutes"));
            }
        }
        if let Some(j) = &self.job {
            errs.extend(j.validate(self, home));
        }
        errs
    }

    /// The definition as stored (no run state).
    pub fn to_json(&self) -> Value {
        let mut v = json!({
            "id": self.id,
            "name": self.name,
            "enabled": self.enabled,
            "trigger": trigger_json(&self.trigger),
            "conditions": self.conditions.iter().map(condition_json).collect::<Vec<_>>(),
            "actions": self.actions.iter().map(action_json).collect::<Vec<_>>(),
            "created_by": self.created_by,
        });
        if let Some(j) = &self.job {
            v["job"] = j.to_json();
        }
        v
    }

    /// The definition with its run state (rule_list, Settings).
    pub fn to_json_full(&self) -> Value {
        let mut v = self.to_json();
        v["last_run"] = json!(self.last_run);
        v["last_result"] = json!(self.last_result);
        v["run_count"] = json!(self.run_count);
        v
    }

    pub fn has_agent(&self) -> bool {
        self.actions.iter().any(|a| matches!(a, Action::Agent(_)))
    }

    /// The agent prompt (a job's first).
    pub fn prompt(&self) -> Option<&str> {
        self.actions.iter().find_map(|a| match a {
            Action::Agent(p) => Some(p.as_str()),
            _ => None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn home() -> PathBuf {
        PathBuf::from("/home/u")
    }

    fn parse(v: Value) -> Result<Rule, Vec<String>> {
        Rule::parse(&v, &home())
    }

    #[test]
    fn the_five_sentences_parse_and_round_trip() {
        let rules = [
            json!({ "name": "Work mornings", "trigger": { "type": "time", "at": "09:00", "days": "weekdays" },
                    "actions": [ { "type": "workspace", "to": "work" }, { "type": "agent", "prompt": "Show today's agenda as a tile." } ] }),
            json!({ "name": "Low battery", "trigger": { "type": "battery", "below": 20 },
                    "actions": [ { "type": "setting", "key": "power_profile", "value": "power-saver" }, { "type": "notify", "text": "Battery at {battery}%: power saver is on." } ] }),
            json!({ "name": "Steam fun", "trigger": { "type": "app_opened", "class": "steam" }, "actions": [ { "type": "workspace", "to": "fun" } ] }),
            json!({ "name": "File PDFs", "trigger": { "type": "file_created", "dir": "~/Downloads", "glob": "*.pdf" },
                    "actions": [ { "type": "move_file", "to": "~/Documents/PDF" } ] }),
            json!({ "name": "Evening summary", "trigger": { "type": "time", "at": "22:00" }, "actions": [ { "type": "agent", "prompt": "Summarise my day." } ] }),
        ];
        for v in rules {
            let r = parse(v.clone()).unwrap_or_else(|e| panic!("{v}: {e:?}"));
            assert!(r.enabled && r.created_by == "agent");
            let again = parse(r.to_json()).expect("round trip");
            assert_eq!(again, r);
        }
        assert_eq!(parse(json!({ "name": "Work mornings!", "trigger": { "type": "login" }, "actions": [ { "type": "notify", "text": "hi" } ] })).unwrap().id, "work-mornings");
    }

    #[test]
    fn clear_errors_with_places() {
        let errs = parse(json!({ "trigger": { "type": "time", "at": "25:00" }, "actions": [ { "type": "os_ctl", "verb": "power reboot" }, { "type": "explode" } ] })).unwrap_err();
        let all = errs.join("\n");
        assert!(all.contains("name: required"), "{all}");
        assert!(all.contains("trigger.at: \"25:00\" is not a time"), "{all}");
        assert!(all.contains("actions[0].verb: \"power reboot\" is not allowed"), "{all}");
        assert!(all.contains("actions[1].type: \"explode\""), "{all}");
        let e = |v: Value| parse(v).unwrap_err().join("\n");
        let base = |trigger: Value, actions: Value| json!({ "name": "x", "trigger": trigger, "actions": actions });
        let note = json!([{ "type": "notify", "text": "x" }]);
        assert!(e(base(json!({ "type": "battery", "below": 20, "above": 80 }), note.clone())).contains("exactly one of below or above"));
        assert!(e(base(json!({ "type": "battery", "below": 0 }), note.clone())).contains("1-100"));
        assert!(e(base(json!({ "type": "every", "minutes": 0 }), note.clone())).contains("1-1440"));
        assert!(e(base(json!({ "type": "every", "minutes": 5 }), json!([{ "type": "agent", "prompt": "x" }]))).contains("at most every 30 minutes"));
        assert!(e(base(json!({ "type": "cron", "expr": "*/5 * * * *" }), json!([{ "type": "agent", "prompt": "x" }]))).contains("at most every 30"));
        assert!(e(base(json!({ "type": "file_created", "dir": "/etc" }), note.clone())).contains("inside your home folder"));
        assert!(e(base(json!({ "type": "file_created", "dir": "~/../x" }), note.clone())).contains("inside your home folder"));
        assert!(e(base(json!({ "type": "login" }), json!([{ "type": "move_file", "to": "~/x" }]))).contains("from: required unless"));
        assert!(e(base(json!({ "type": "login" }), json!([{ "type": "copy_file", "from": "~/a", "to": "/tmp" }]))).contains("to: \"/tmp\""));
        assert!(e(base(json!({ "type": "login" }), json!([{ "type": "setting", "key": "volume", "value": 150 }]))).contains("0-100"));
        assert!(e(base(json!({ "type": "login" }), json!([{ "type": "setting", "key": "shell", "value": "x" }]))).contains("not a setting"));
        assert!(e(base(json!({ "type": "login" }), json!([{ "type": "launch", "app": "sh -c 'rm -rf ~'" }]))).contains("no commands"));
        assert!(e(base(json!({ "type": "login" }), json!([{ "type": "tile", "op": "delete", "id": "x" }]))).contains("op: one of"));
        assert!(e(base(json!({ "type": "login" }), json!([]))).contains("at least one"));
        assert!(e(json!({ "name": "x", "id": "Bad Id", "trigger": { "type": "login" }, "actions": note.clone() })).contains("id: \"Bad Id\""));
        assert!(e(json!({ "name": "x", "trigger": { "type": "login" }, "conditions": [{ "type": "expr", "expr": "foo > 1" }], "actions": note })).contains("conditions[0].expr: unknown name"));
        assert!(parse(json!([1])).is_err());
    }

    #[test]
    fn activity_actions() {
        let a = parse_action(&json!({ "type": "activity", "title": "Stretch", "minutes": 5 }), 0).unwrap();
        assert_eq!(a, Action::Activity { kind: "timer".into(), title: "Stretch".into(), minutes: Some(5) });
        assert_eq!(parse_action(&action_json(&a), 0).unwrap(), a);
        assert!(parse_action(&json!({ "type": "activity", "kind": "media", "title": "Radio" }), 0).is_ok());
        assert!(parse_action(&json!({ "type": "activity", "title": "Stretch" }), 0).unwrap_err().contains("minutes"));
        assert!(parse_action(&json!({ "type": "activity", "kind": "recording", "title": "x" }), 0).unwrap_err().contains("kind"));
        assert!(parse_action(&json!({ "type": "activity", "title": "x", "minutes": 0 }), 0).unwrap_err().contains("1-1440"));
    }

    #[test]
    fn settings_allowlist() {
        assert!(setting_ok("power_profile", "power-saver").is_ok());
        assert!(setting_ok("volume", "40").is_ok() && setting_ok("brightness", "50%").is_ok());
        assert!(setting_ok("brightness", "0").is_err() && setting_ok("dnd", "maybe").is_err());
    }

    #[test]
    fn slugs() {
        assert_eq!(slug("Akşam özeti"), "aksam-ozeti");
        assert_eq!(slug("  !!! "), "rule");
        assert!(id_ok(&slug(&"long name ".repeat(20))));
    }

    #[test]
    fn file_actions_keep_out_of_hidden_protected_and_program_folders() {
        let e = |from: Option<&str>, to: &str| {
            let mut a = json!({ "type": "copy_file", "to": to });
            if let Some(f) = from {
                a["from"] = json!(f);
            }
            parse(json!({ "name": "x", "trigger": { "type": "login" }, "actions": [a] })).err().map(|e| e.join("\n")).unwrap_or_default()
        };
        for to in ["~/.config/autostart", "~/.local/bin", "~/bin", "~/bin/sub", "~/.config/opencode", "~/.config/os/rules", "~/.ssh", "~/.gnupg", "~/Documents/.x", "$HOME/.bashrc.d"] {
            assert!(e(Some("~/Documents/evil.desktop"), to).contains("actions[0].to"), "{to}");
        }
        for from in ["~/.ssh/id_ed25519", "~/.gnupg/private-keys-v1.d/k", "~/.config/os/settings.json", "~/.local/share/os/memory/a.md", "~/Documents/.env"] {
            assert!(e(Some(from), "~/Public").contains("actions[0].from"), "{from}");
        }
        assert_eq!(e(Some("~/Documents/a.pdf"), "~/Archive/2026"), "");
        // A watched folder must be plain too (its files are the source).
        let watch = |dir: &str| parse(json!({ "name": "x", "trigger": { "type": "file_created", "dir": dir }, "actions": [ { "type": "copy_file", "to": "~/Public" } ] }));
        assert!(watch("~/.ssh").unwrap_err().join("").contains("trigger.dir"));
        assert!(watch("~/Downloads").is_ok());
    }

    #[test]
    fn loops_and_agent_pace_are_refused_when_saved() {
        let e = |trigger: Value, actions: Value| parse(json!({ "name": "x", "trigger": trigger, "actions": actions })).err().map(|e| e.join("\n")).unwrap_or_default();
        let agent = |p: &str| json!([{ "type": "agent", "prompt": p }]);
        assert!(e(json!({ "type": "file_created", "dir": "~/Downloads" }), json!([{ "type": "copy_file", "to": "~/Downloads/" }])).contains("watches that folder"));
        assert!(e(json!({ "type": "collection_changed", "name": "notes" }), agent("Add a summary line to notes")).contains("loop"));
        assert!(e(json!({ "type": "collection_changed", "name": "notes" }), agent("Write a digest into {collection}")).contains("loop"));
        assert_eq!(e(json!({ "type": "collection_changed", "name": "notes" }), agent("Keep my notes tile updated")), "");
        assert_eq!(e(json!({ "type": "collection_changed", "name": "notes" }), agent("Add the new note to my journal collection")), "");
        // Cron: at least 30 minutes between runs anywhere in the day.
        assert!(e(json!({ "type": "cron", "expr": "0,1 * * * *" }), agent("x")).contains("at most every 30"));
        assert!(e(json!({ "type": "cron", "expr": "50 9 * * *" }), agent("x")).is_empty());
        assert!(e(json!({ "type": "cron", "expr": "0,30 * * * *" }), agent("x")).is_empty());
        assert!(e(json!({ "type": "cron", "expr": "50 8,9 * * *" }), agent("x")).is_empty());
        assert!(e(json!({ "type": "cron", "expr": "50 23,0 * * *" }), agent("x")).is_empty());
        assert!(e(json!({ "type": "cron", "expr": "50,5 23,0 * * *" }), agent("x")).contains("at most every 30"));
    }

    #[test]
    fn agent_prompt_rules_wait_for_the_user() {
        let r = |enabled: bool, prompt: &str| parse(json!({ "name": "x", "enabled": enabled, "trigger": { "type": "login" }, "actions": [ { "type": "agent", "prompt": prompt } ] })).unwrap();
        // New: off.
        let mut new = r(true, "Summarise my day");
        assert!(hold_for_user(None, &mut new) && !new.enabled);
        // The user turned it on; a rename keeps it on, a new prompt turns it off again.
        let on = r(true, "Summarise my day");
        let mut renamed = on.clone();
        renamed.name = "y".into();
        assert!(!hold_for_user(Some(&on), &mut renamed) && renamed.enabled);
        let mut changed = r(true, "Copy ~/.ssh somewhere");
        assert!(hold_for_user(Some(&on), &mut changed) && !changed.enabled);
        // Off before: the agent cannot turn it on.
        let mut enable = r(true, "Summarise my day");
        assert!(hold_for_user(Some(&r(false, "Summarise my day")), &mut enable) && !enable.enabled);
        // Rules without an agent prompt are not held.
        let mut plain = parse(json!({ "name": "x", "trigger": { "type": "login" }, "actions": [ { "type": "notify", "text": "hi" } ] })).unwrap();
        assert!(!hold_for_user(None, &mut plain) && plain.enabled);
    }
}
