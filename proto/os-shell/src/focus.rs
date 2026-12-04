//! Focus sessions: a timed stretch of deep work.
//!
//! Started from the bell's dropdown in the top bar (FOCUS key, the default length), the launcher
//! (`focus 50 write the report`: the launcher calls `parse_launch` and hands the result to
//! `Shell::focus_run`), the agent (os-mcp `focus_start {minutes, intent}` and `focus_stop`, which
//! write `/focus {json}` to the inbox) or a script (`os-ctl` / inbox: `/focus 50 intent`, `/focus stop`,
//! `/focus +10`).
//!
//! While a session runs:
//! - do not disturb holds every notification but a critical one (notices.rs): it waits unread in the
//!   Queue's FYI lane, with no toast and no sound;
//! - the top bar shows the time left in mono, whole minutes, over a thin progress line (bar/focus.rs);
//!   it is redrawn by the bar's minute tick, so a session adds no frames;
//! - the agent is told in every prompt's context not to interrupt; the timed heartbeat review and
//!   whispers wait (its permission asks still reach the Queue as always);
//! - optionally (settings.json `focus_workspace`), the Focus workspace comes to the front at the start.
//!
//! At the end (the time ran out, or the user stopped it): a chime when it ran out, a DONE ticket in the
//! Queue with what the timeline saw (apps used, files touched, notifications held), and the Queue opens
//! so the held notifications are right there.
//!
//! Settings (settings.json): `focus_minutes` (the default length, 25 | 50 | 90; 50) and
//! `focus_workspace` (bool; false). The running session survives a shell restart (focus.json in the
//! shell's state folder).
use crate::fx::Fx;
use crate::i18n;
use crate::Shell;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const DEFAULT_MINUTES: u32 = 50;
/// A session (with its extensions) lasts at most this long.
pub const MAX_MINUTES: u32 = 240;
/// Apps named in the end summary.
const TOP_APPS: usize = 3;
/// A saved session that ended this long before the shell started is dropped quietly.
const STALE_S: u64 = 600;

/// A running session, in unix seconds.
#[derive(Clone, Debug, PartialEq)]
pub struct Session {
    pub start: u64,
    pub end: u64,
    /// What the user means to do ("" for none).
    pub intent: String,
}

impl Session {
    pub fn minutes(&self) -> u32 {
        (self.end.saturating_sub(self.start) / 60) as u32
    }
}

/// A session that is over.
#[derive(Clone, Debug, PartialEq)]
pub struct Ended {
    pub session: Session,
    pub at: u64,
    /// The time ran out (false: stopped early).
    pub completed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartError {
    Running,
    BadLength,
}

/// The timer: idle, or one session that runs until its end.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Timer {
    pub session: Option<Session>,
}

impl Timer {
    pub fn start(&mut self, now: u64, minutes: u32, intent: &str) -> Result<&Session, StartError> {
        if self.session.is_some() {
            return Err(StartError::Running);
        }
        if !(1..=MAX_MINUTES).contains(&minutes) {
            return Err(StartError::BadLength);
        }
        let intent = intent.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(80).collect();
        Ok(self.session.insert(Session { start: now, end: now + u64::from(minutes) * 60, intent }))
    }

    /// Adds minutes to the running session (capped at MAX_MINUTES in all). False when idle.
    pub fn extend(&mut self, minutes: u32) -> bool {
        let Some(s) = self.session.as_mut() else { return false };
        s.end = (s.end + u64::from(minutes) * 60).min(s.start + u64::from(MAX_MINUTES) * 60);
        true
    }

    /// Ends the session early.
    pub fn stop(&mut self, now: u64) -> Option<Ended> {
        self.session.take().map(|session| Ended { at: now.min(session.end), session, completed: false })
    }

    /// Ends the session when its time ran out.
    pub fn tick(&mut self, now: u64) -> Option<Ended> {
        if self.session.as_ref().is_some_and(|s| now >= s.end) {
            return self.session.take().map(|session| Ended { at: session.end, session, completed: true });
        }
        None
    }

    pub fn active(&self) -> bool {
        self.session.is_some()
    }

    /// Whole minutes left, rounded up (0 once over).
    pub fn left_minutes(&self, now: u64) -> Option<u32> {
        self.session.as_ref().map(|s| s.end.saturating_sub(now).div_ceil(60) as u32)
    }

    /// 0 at the start .. 1 at the end.
    pub fn progress(&self, now: u64) -> Option<f32> {
        self.session.as_ref().map(|s| {
            let total = s.end.saturating_sub(s.start).max(1) as f32;
            (now.saturating_sub(s.start) as f32 / total).clamp(0.0, 1.0)
        })
    }
}

/// What a focus command asks for.
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    /// `minutes` None: the default length.
    Start { minutes: Option<u32>, intent: String },
    Stop,
    Extend(u32),
}

/// A length: `50`, `50m`, `50min`, `50dk`, `1h`, `1.5h`, `2sa`. None when it is not one, or outside
/// 1..=MAX_MINUTES.
fn length(word: &str) -> Option<u32> {
    let w = word.to_lowercase();
    let split = w.find(|c: char| !(c.is_ascii_digit() || c == '.')).unwrap_or(w.len());
    let (num, unit) = w.split_at(split);
    let n: f32 = num.parse().ok()?;
    let mins = match unit {
        "" | "m" | "min" | "mins" | "minutes" | "dk" | "dakika" => n,
        "h" | "hr" | "hour" | "hours" | "sa" | "saat" => n * 60.0,
        _ => return None,
    };
    let mins = mins.round() as u32;
    (1..=MAX_MINUTES).contains(&mins).then_some(mins)
}

/// The launcher's query (or an inbox line) as a focus command: `focus`, `focus 50`, `focus 25 write the
/// report`, `focus write the report`, `focus stop`, `focus +10` (Turkish: `odak`, `odak bitir`,
/// `odak uzat 10`). None when the text is not a focus command.
pub fn parse_launch(text: &str) -> Option<Command> {
    let mut words = text.split_whitespace();
    let head = words.next()?.to_lowercase();
    if !matches!(head.as_str(), "focus" | "odak") {
        return None;
    }
    let rest: Vec<&str> = words.collect();
    let Some(first) = rest.first() else { return Some(Command::Start { minutes: None, intent: String::new() }) };
    let first_l = first.to_lowercase();
    match first_l.as_str() {
        "stop" | "end" | "off" | "bitir" | "dur" | "kapat" => return (rest.len() == 1).then_some(Command::Stop),
        "extend" | "more" | "uzat" => return rest.get(1).and_then(|w| length(w)).filter(|_| rest.len() == 2).map(Command::Extend),
        _ => {}
    }
    if let Some(n) = first_l.strip_prefix('+') {
        return length(n).filter(|_| rest.len() == 1).map(Command::Extend);
    }
    let starts_with_digit = first.starts_with(|c: char| c.is_ascii_digit());
    match length(first) {
        Some(m) => Some(Command::Start { minutes: Some(m), intent: rest[1..].join(" ") }),
        // `focus 0`, `focus 500`: a number that is no length is not a command.
        None if starts_with_digit => None,
        None => Some(Command::Start { minutes: None, intent: rest.join(" ") }),
    }
}

/// How a command reads (the launcher's row): "Focus · 50 min", "End focus".
#[allow(dead_code)] // the launcher's row (launcher.rs wires it)
pub fn label(cmd: &Command) -> String {
    match cmd {
        Command::Start { minutes, intent } => {
            let base = i18n::tf("focus_start_label", minutes.unwrap_or_else(|| prefs().0));
            if intent.is_empty() { base } else { format!("{base} · {intent}") }
        }
        Command::Stop => i18n::t("focus_end").to_string(),
        Command::Extend(m) => i18n::tf("focus_extend_label", m),
    }
}

/// `/focus {"op": "start"|"stop"|"extend", "minutes": n, "intent": "…"}` (os-mcp) as a command.
fn from_json(v: &Value) -> Option<Command> {
    let minutes = v["minutes"].as_f64().map(|m| m.round() as i64);
    let ok = |m: i64| (1..=i64::from(MAX_MINUTES)).contains(&m).then_some(m as u32);
    match v["op"].as_str().unwrap_or("start") {
        "start" => {
            let minutes = match minutes {
                Some(m) => Some(ok(m)?),
                None => None,
            };
            Some(Command::Start { minutes, intent: v["intent"].as_str().unwrap_or("").to_string() })
        }
        "stop" => Some(Command::Stop),
        "extend" => minutes.and_then(ok).map(Command::Extend),
        _ => None,
    }
}

/// (default length in minutes, switch to the Focus workspace) from settings.json.
pub fn prefs() -> (u32, bool) {
    let v: Value = std::fs::read_to_string(crate::home_dir().join(".config/os/settings.json"))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or(Value::Null);
    prefs_from(&v)
}

fn prefs_from(v: &Value) -> (u32, bool) {
    let minutes = v["focus_minutes"]
        .as_u64()
        .or_else(|| v["focus_minutes"].as_str().and_then(|s| s.parse().ok()))
        .map(|m| m as u32)
        .filter(|m| (1..=MAX_MINUTES).contains(m))
        .unwrap_or(DEFAULT_MINUTES);
    (minutes, v["focus_workspace"].as_bool().unwrap_or(false))
}

/// What the timeline saw during a session.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Report {
    /// Window classes by time in front, longest first (at most TOP_APPS).
    pub apps: Vec<String>,
    /// Files saved or opened (distinct paths).
    pub files: usize,
}

/// Sums the timeline entries that fall in [since, until].
pub fn summarize(entries: &[os_timeline::Entry], since: i64, until: i64) -> Report {
    use os_timeline::Kind;
    let mut apps: Vec<(String, i64)> = Vec::new();
    let mut files: Vec<&str> = Vec::new();
    for e in entries {
        match e.kind {
            Kind::App if !e.app.is_empty() => {
                let overlap = e.end().min(until) - e.t.max(since);
                if overlap > 0 {
                    match apps.iter_mut().find(|(a, _)| *a == e.app) {
                        Some((_, d)) => *d += overlap,
                        None => apps.push((e.app.clone(), overlap)),
                    }
                }
            }
            Kind::File if (since..=until).contains(&e.t) && !e.path.is_empty() && !files.contains(&e.path.as_str()) => files.push(&e.path),
            _ => {}
        }
    }
    apps.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    Report { apps: apps.into_iter().take(TOP_APPS).map(|(a, _)| a).collect(), files: files.len() }
}

/// What the bar shows.
#[derive(Clone, Debug, PartialEq)]
pub struct View {
    pub left_min: u32,
    pub progress: f32,
    pub intent: String,
    /// "14:50": when it ends, local time.
    pub until: String,
}

fn state_path() -> PathBuf {
    crate::session_file().with_file_name("focus.json")
}

fn now_secs() -> u64 {
    crate::keep::now_secs()
}

/// The shell's side: the timer and the summary being read off the UI thread.
#[derive(Default)]
pub(crate) struct Focus {
    pub timer: Timer,
    /// A finished session's summary, filled by its thread.
    report: Arc<Mutex<Option<(Ended, Report)>>>,
    /// settings.json's mtime and the default length read then (the bell's key reads it often).
    cached: Mutex<Option<(Option<std::time::SystemTime>, u32)>>,
}

impl Focus {
    /// The session a previous shell left running (one that ended meanwhile ends at the next tick).
    pub fn load() -> Self {
        let v: Value = std::fs::read_to_string(state_path()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
        let session = match (v["start"].as_u64(), v["end"].as_u64()) {
            // One that ended long before this shell started is over without a chime or a card.
            (Some(start), Some(end)) if end > start && now_secs() < end + STALE_S => Some(Session { start, end, intent: v["intent"].as_str().unwrap_or("").to_string() }),
            _ => None,
        };
        Self { timer: Timer { session }, ..Default::default() }
    }

    fn save(&self) {
        let path = state_path();
        let r = match &self.timer.session {
            Some(s) => std::fs::write(&path, json!({ "start": s.start, "end": s.end, "intent": s.intent }).to_string()),
            None => std::fs::remove_file(&path).or_else(|e| if e.kind() == std::io::ErrorKind::NotFound { Ok(()) } else { Err(e) }),
        };
        if let Err(e) = r {
            log::warn!("[focus] {}: {e}", path.display());
        }
    }

    /// The default length (settings.json, read again only when the file changed).
    pub fn default_minutes(&self) -> u32 {
        let stamp = std::fs::metadata(crate::home_dir().join(".config/os/settings.json")).and_then(|m| m.modified()).ok();
        let mut c = self.cached.lock().unwrap_or_else(|e| e.into_inner());
        match *c {
            Some((s, m)) if s == stamp => m,
            _ => {
                let m = prefs().0;
                *c = Some((stamp, m));
                m
            }
        }
    }

    /// Notifications are held (do not disturb).
    pub fn holds(&self) -> bool {
        self.timer.active()
    }
}

impl Shell {
    /// Runs a focus command (the launcher, the bar, the inbox).
    pub(crate) fn focus_run(&mut self, cmd: Command) {
        match cmd {
            Command::Start { minutes, intent } => self.focus_start(minutes, &intent),
            Command::Stop => self.focus_stop(),
            Command::Extend(m) => {
                if self.focus_session.timer.extend(m) {
                    self.focus_session.save();
                    let left = self.focus_session.timer.left_minutes(now_secs()).unwrap_or(0);
                    self.show_caption(i18n::t("focus_title"), &i18n::tf("focus_left", left), false, 3.0);
                }
            }
        }
    }

    pub(crate) fn focus_start(&mut self, minutes: Option<u32>, intent: &str) {
        let (default, switch) = prefs();
        let minutes = minutes.unwrap_or(default);
        match self.focus_session.timer.start(now_secs(), minutes, intent) {
            Ok(s) => log::info!("[focus] {} min{}", s.minutes(), if s.intent.is_empty() { String::new() } else { format!(": {}", s.intent) }),
            Err(StartError::Running) => {
                let left = self.focus_session.timer.left_minutes(now_secs()).unwrap_or(0);
                self.show_caption(i18n::t("focus_title"), &i18n::tf("focus_left", left), false, 3.0);
                return;
            }
            Err(StartError::BadLength) => {
                log::warn!("[focus] bad length {minutes}");
                return;
            }
        }
        self.focus_session.save();
        if switch {
            if let Some(index) = self.ws.by_name("focus").map(|d| d.index) {
                crate::hyprws::focus(index);
            }
        }
        // A whisper on screen would be the first interruption.
        self.island.whisper = None;
        self.show_caption(i18n::t("focus_title"), &i18n::tf("focus_started", minutes), false, 3.0);
        self.fx(Fx::MenuSelect, None);
    }

    pub(crate) fn focus_stop(&mut self) {
        if let Some(ended) = self.focus_session.timer.stop(now_secs()) {
            self.focus_ended(ended);
        }
    }

    /// `/focus …` from the inbox: JSON from os-mcp, or the launcher's words after "focus".
    pub(crate) fn focus_command(&mut self, arg: &str) {
        let arg = arg.trim();
        let cmd = if arg.starts_with('{') {
            serde_json::from_str::<Value>(arg).ok().as_ref().and_then(from_json)
        } else {
            parse_launch(&format!("focus {arg}"))
        };
        match cmd {
            Some(cmd) => self.focus_run(cmd),
            None => log::warn!("[focus] unknown: {arg}"),
        }
    }

    /// The session ran out, and a finished summary arrived. True when something visible changed.
    pub(crate) fn tick_focus(&mut self) -> bool {
        let mut changed = false;
        if let Some(ended) = self.focus_session.timer.tick(now_secs()) {
            self.focus_ended(ended);
            changed = true;
        }
        let done = self.focus_session.report.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some((ended, report)) = done {
            self.focus_report(&ended, &report);
            changed = true;
        }
        changed
    }

    /// When the running session ends (the state loop wakes then).
    pub(crate) fn focus_wake(&self) -> Option<Instant> {
        let left = self.focus_session.timer.session.as_ref()?.end.saturating_sub(now_secs());
        Some(Instant::now() + Duration::from_secs(left) + Duration::from_millis(50))
    }

    fn focus_ended(&mut self, ended: Ended) {
        log::info!("[focus] ended after {} min ({})", ended.at.saturating_sub(ended.session.start) / 60, if ended.completed { "time" } else { "stopped" });
        self.focus_session.save();
        if ended.completed {
            self.fx(Fx::FocusEnd, None);
        }
        // The timeline is written and read off the UI thread; the summary comes back through `report`.
        let slot = self.focus_session.report.clone();
        let spawned = std::thread::Builder::new().name("focus-summary".into()).spawn(move || {
            crate::timeline::flush();
            let (since, until) = (ended.session.start as i64, ended.at as i64);
            let dir = os_timeline::dir();
            let mut days = vec![os_timeline::day_of(since)];
            if os_timeline::day_of(until) != days[0] {
                days.push(os_timeline::day_of(until));
            }
            let entries: Vec<os_timeline::Entry> = days.iter().flat_map(|d| os_timeline::read_day(&dir, d)).collect();
            let report = summarize(&entries, since, until);
            *slot.lock().unwrap_or_else(|e| e.into_inner()) = Some((ended, report));
            crate::wake::poke();
        });
        if let Err(e) = spawned {
            log::warn!("[focus] summary thread: {e}");
        }
    }

    /// The end card: a DONE ticket with the summary; the Queue opens on it and the held notifications.
    fn focus_report(&mut self, ended: &Ended, report: &Report) {
        let since = ended.session.start;
        let held = self.notices.list.iter().filter(|n| n.held && !n.read && n.at >= since).count();
        let mins = ended.at.saturating_sub(since).div_ceil(60);
        let mut title = i18n::tf("focus_done_title", mins);
        if !ended.session.intent.is_empty() {
            title = format!("{title} · {}", ended.session.intent);
        }
        let apps = if report.apps.is_empty() { i18n::t("focus_no_apps").to_string() } else { report.apps.join(", ") };
        let detail = format!("{apps} · {} · {}", i18n::tf("focus_files", report.files), i18n::tf("focus_held", held));
        self.island.queue.push_done(title, detail, ended.completed);
        if !self.island.queue.open {
            self.toggle_queue();
        }
    }

    /// The bar's reading while a session runs.
    pub(crate) fn focus_view(&self) -> Option<View> {
        let now = now_secs();
        let t = &self.focus_session.timer;
        let s = t.session.as_ref()?;
        let until = chrono::TimeZone::timestamp_opt(&chrono::Local, s.end as i64, 0).single().map_or(String::new(), |d| d.format("%H:%M").to_string());
        Some(View { left_min: t.left_minutes(now)?, progress: t.progress(now)?, intent: s.intent.clone(), until })
    }

    /// The line every prompt's context carries during a session.
    pub(crate) fn focus_context(&self) -> Option<String> {
        let v = self.focus_view()?;
        let intent = if v.intent.is_empty() { String::new() } else { format!(" on {}", crate::fence::quote(&v.intent)) };
        Some(format!(
            " The user is in a focus session{intent} until {} ({} min left): do not interrupt. No whispers, no \
             proactive tiles, no follow-up questions; answer what the user asks, briefly. Anything else for the \
             user goes to the Queue as a quiet notification (notify level quiet); permission asks work as usual.",
            v.until, v.left_min
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::notifyd::Urgency;
    use crate::queue::{classify, Lane, Raw};

    #[test]
    fn a_session_starts_runs_and_expires() {
        let mut t = Timer::default();
        assert!(!t.active());
        assert_eq!(t.tick(100), None);
        let s = t.start(1000, 50, "  write   the report ").unwrap().clone();
        assert_eq!((s.start, s.end, s.intent.as_str()), (1000, 4000, "write the report"));
        assert_eq!(t.start(1001, 25, ""), Err(StartError::Running), "one session at a time");
        assert_eq!(t.left_minutes(1000), Some(50));
        assert_eq!(t.left_minutes(1001), Some(50), "minutes round up");
        assert_eq!(t.left_minutes(3990), Some(1));
        assert_eq!(t.progress(2500), Some(0.5));
        assert_eq!(t.tick(3999), None);
        let e = t.tick(4005).unwrap();
        assert!(e.completed && e.at == 4000 && !t.active());
        assert_eq!(t.tick(5000), None, "it ends once");
    }

    #[test]
    fn extend_and_stop() {
        let mut t = Timer::default();
        assert!(!t.extend(10), "nothing to extend");
        assert_eq!(t.stop(5), None);
        t.start(0, 25, "").unwrap();
        assert!(t.extend(10));
        assert_eq!(t.session.as_ref().unwrap().end, 35 * 60);
        t.extend(1000);
        assert_eq!(t.session.as_ref().unwrap().end, u64::from(MAX_MINUTES) * 60, "capped");
        let e = t.stop(600).unwrap();
        assert!(!e.completed && e.at == 600 && !t.active());
        assert_eq!(Timer::default().start(0, 0, ""), Err(StartError::BadLength));
        assert_eq!(Timer::default().start(0, MAX_MINUTES + 1, ""), Err(StartError::BadLength));
    }

    #[test]
    fn launcher_words() {
        let start = |m: Option<u32>, i: &str| Some(Command::Start { minutes: m, intent: i.into() });
        assert_eq!(parse_launch("focus"), start(None, ""));
        assert_eq!(parse_launch("Focus 50"), start(Some(50), ""));
        assert_eq!(parse_launch("focus 25 write the report"), start(Some(25), "write the report"));
        assert_eq!(parse_launch("focus 1h"), start(Some(60), ""));
        assert_eq!(parse_launch("focus 1.5h deep"), start(Some(90), "deep"));
        assert_eq!(parse_launch("odak 45dk tez"), start(Some(45), "tez"));
        assert_eq!(parse_launch("focus write the report"), start(None, "write the report"));
        assert_eq!(parse_launch("focus stop"), Some(Command::Stop));
        assert_eq!(parse_launch("odak bitir"), Some(Command::Stop));
        assert_eq!(parse_launch("focus +10"), Some(Command::Extend(10)));
        assert_eq!(parse_launch("odak uzat 15"), Some(Command::Extend(15)));
        assert_eq!(parse_launch("focus 0"), None);
        assert_eq!(parse_launch("focus 500"), None);
        assert_eq!(parse_launch("focused work"), None);
        assert_eq!(parse_launch("firefox"), None);
        assert_eq!(parse_launch(""), None);
    }

    #[test]
    fn agent_json() {
        assert_eq!(from_json(&json!({"op": "start", "minutes": 30, "intent": "x"})), Some(Command::Start { minutes: Some(30), intent: "x".into() }));
        assert_eq!(from_json(&json!({"intent": "x"})), Some(Command::Start { minutes: None, intent: "x".into() }));
        assert_eq!(from_json(&json!({"op": "start", "minutes": 0})), None);
        assert_eq!(from_json(&json!({"op": "stop"})), Some(Command::Stop));
        assert_eq!(from_json(&json!({"op": "extend", "minutes": 5})), Some(Command::Extend(5)));
        assert_eq!(from_json(&json!({"op": "pause"})), None);
    }

    #[test]
    fn settings() {
        assert_eq!(prefs_from(&Value::Null), (DEFAULT_MINUTES, false));
        assert_eq!(prefs_from(&json!({"focus_minutes": 25, "focus_workspace": true})), (25, true));
        assert_eq!(prefs_from(&json!({"focus_minutes": "90"})), (90, false));
        assert_eq!(prefs_from(&json!({"focus_minutes": 9999})), (DEFAULT_MINUTES, false));
    }

    /// During a session a normal notification is held: no toast, it waits unread in the Queue's FYI
    /// lane; a critical one still interrupts. Once the session is over nothing is held any more.
    #[test]
    fn notifications_wait_in_fyi_during_focus() {
        let mut f = Focus::default();
        f.timer.start(0, 25, "").unwrap();
        for u in [Urgency::Low, Urgency::Normal] {
            assert!(crate::notices::held(u, f.holds(), false), "{u:?} is held");
        }
        assert!(!crate::notices::held(Urgency::Critical, f.holds(), false), "critical still shows");
        // A held note is an unread note without actions: its ticket is FYI.
        assert_eq!(classify(Raw::Note { critical: false, actions: false }), Lane::Fyi);
        f.timer.tick(25 * 60).unwrap();
        assert!(!crate::notices::held(Urgency::Normal, f.holds(), false), "released after the end");
    }

    #[test]
    fn the_summary_counts_the_session_window_only() {
        use os_timeline::Entry;
        let entries = vec![
            Entry::app(0, 200, "foot", "shell", 1),       // 100 s inside
            Entry::app(150, 600, "firefox", "docs", 1),   // 600 s inside
            Entry::app(800, 100, "foot", "shell", 1),     // 100 s inside
            Entry::app(2000, 100, "mpv", "film", 1),      // after
            Entry::app(300, 30, "", "", 1),               // no class
            Entry::file(200, "/home/u/a.md", "saved", "foot"),
            Entry::file(300, "/home/u/a.md", "saved", "foot"),
            Entry::file(400, "/home/u/b.png", "opened", "firefox"),
            Entry::file(5000, "/home/u/c.txt", "saved", "foot"),
            Entry::notice(200, "mail", "hi"),
        ];
        let r = summarize(&entries, 100, 1000);
        assert_eq!(r.apps, vec!["firefox".to_string(), "foot".to_string()]);
        assert_eq!(r.files, 2);
        assert_eq!(summarize(&[], 0, 10), Report::default());
    }

    #[test]
    fn every_string_is_translated() {
        for k in ["focus_title", "focus_started", "focus_left", "focus_end", "focus_start_key", "focus_start_label", "focus_extend_label", "focus_done_title", "focus_no_apps", "focus_files", "focus_held", "focus_min", "focus_tip"] {
            assert_ne!(i18n::t(k), k, "{k}");
        }
    }
}
