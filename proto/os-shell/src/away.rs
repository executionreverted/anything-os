//! While you were away (research F8, §7): what the machine noticed while the user was gone, and the
//! lock screen's line.
//!
//! Presence. hypridle's ambient listener reports `os-ctl away idle <secs>` and `resume` (os-theme,
//! theme key `idle_ambient`); os-lock reports `lock` before hyprlock and `unlock` after it. The user
//! went away when the idle listener fired minus its timeout, or when the screen locked, whichever
//! came first. Coming back (a resume, or an unlock: a resume while locked waits for the unlock) after
//! `AWAY_MIN_S`, or any unlock, shows the card when something happened meanwhile.
//!
//! The card is an Island top segment, so it buds out of the orb and tucks back into it: "WHILE YOU
//! WERE AWAY · 47 MIN", the counts and the three items that matter most, built deterministically
//! (no model) from the notification history (triaged: needs-you first, quiet ones last), Live
//! Activities that finished, reminders that fired, automations that ran (os-rules history), the
//! agent's background turns (heartbeat, automations) and the changes in its ledger, and day notes
//! pinned meanwhile. A row opens its source (the bell, the calendar, the ledger, a tile, Settings ›
//! Automations). SUMMARISE sends the list as one background prompt (free models: fallback.rs
//! `Task::Background`); the reply is drawn in the agent's blue under an AI mark, as model-written
//! text always is. Esc, the close key or a click on the desktop dismisses the card.
//!
//! Screensaver. At the idle report the heartbeat comes up (`os-backdrop saver`, its own Overlay
//! surface: a dot field pulsing outward), or the ambient face when settings.json `"screensaver"` is
//! `"face"` (or the saver cannot run: no layer-shell, the binary missing). The saver goes by itself on a
//! key, a click or pointer travel, with its outro (a last beat sweeping out from the touch); on resume
//! the shell lets that play and stops it only if it outstays it, and a lock or unlock stops it at once.
//!
//! Lock screen. While locked, and while the ambient face is up (ambient.rs), the shell rewrites
//! `$XDG_RUNTIME_DIR/os/lock-state` once a minute: `key=value` lines (activity, next, away, battery,
//! net), Pango-escaped, which hyprlock's labels read through `os-lock line <key>`. It
//! holds counts, never what a notification says. Unlocking removes it.
use crate::i18n::{self, Sentence};
use crate::island::Target;
use crate::notifyd::Urgency;
use crate::{style, PromptKind, Shell};
use gpui::{div, prelude::*, px, AnyElement, Context, MouseButton};
use os_ui::icons::{icon, Icon};
use std::path::PathBuf;

/// Away at least this long before coming back shows the card (an unlock always may).
pub(crate) const AWAY_MIN_S: u64 = 20 * 60;
/// Rows the card lists.
const TOP_N: usize = 3;
/// Items handed to the summary prompt at most.
const PROMPT_ITEMS: usize = 24;
/// Background turn replies kept (newest last).
const TURNS_KEPT: usize = 8;
/// Characters of a row's title and of a lock-state value.
const TITLE_MAX: usize = 72;
const LOCK_MAX: usize = 48;

const W_MAX: f32 = 560.0;
const PAD: f32 = 6.0;
const HEAD_H: f32 = 40.0;
const COUNTS_H: f32 = 46.0;
const ROW_H: f32 = 40.0;
const AI_H: f32 = 62.0;

// ----- presence ------------------------------------------------------------------------------------

/// Coming back: since when the user was away, for how long, and whether through an unlock.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Back {
    pub since: u64,
    pub away: u64,
    pub unlocked: bool,
}

/// Where the user is, from hypridle and os-lock.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Presence {
    away_since: Option<u64>,
    locked: bool,
}

impl Presence {
    /// The idle listener fired after `idle_for` seconds without input.
    pub fn idle(&mut self, now: u64, idle_for: u64) {
        let at = now.saturating_sub(idle_for);
        self.away_since = Some(self.away_since.map_or(at, |a| a.min(at)));
    }

    pub fn lock(&mut self, now: u64) {
        self.locked = true;
        self.away_since.get_or_insert(now);
    }

    /// Input again. While locked the user is not back yet (the unlock says so).
    pub fn resume(&mut self, now: u64) -> Option<Back> {
        if self.locked {
            return None;
        }
        let since = self.away_since.take()?;
        Some(Back { since, away: now.saturating_sub(since), unlocked: false })
    }

    pub fn unlock(&mut self, now: u64) -> Option<Back> {
        self.locked = false;
        let since = self.away_since.take()?;
        Some(Back { since, away: now.saturating_sub(since), unlocked: true })
    }

    pub fn locked(&self) -> bool {
        self.locked
    }

    /// Since when the user is away (None while present).
    pub fn since(&self) -> Option<u64> {
        self.away_since
    }
}

/// The card shows after a long absence or an unlock, and only when something happened.
pub(crate) fn shows_card(back: &Back, summary: &Summary) -> bool {
    (back.unlocked || back.away >= AWAY_MIN_S) && !summary.is_empty()
}

// ----- aggregation ---------------------------------------------------------------------------------

/// What an item is, in the order the card ranks them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Kind {
    /// A critical notification (R1 red).
    NeedsYou,
    Reminder,
    /// A background turn's reply (heartbeat, an automation's prompt).
    Agent,
    /// A Live Activity that finished.
    Done,
    Note,
    /// An automation that ran.
    Rule,
    DayNote,
    /// A change in the agent's ledger.
    Change,
    /// A low-urgency notification.
    Quiet,
}

impl Kind {
    fn icon(self) -> Icon {
        match self {
            Kind::NeedsYou => Icon::Alert,
            Kind::Reminder => Icon::Clock,
            Kind::Agent => Icon::Sparkles,
            Kind::Done => Icon::Check,
            Kind::Note | Kind::Quiet => Icon::Bell,
            Kind::Rule => Icon::Wand,
            Kind::DayNote => Icon::Calendar,
            Kind::Change => Icon::Bot,
        }
    }
}

/// Where a row leads.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Open {
    /// One of the shell's own commands (`/bell`, `/calendar`, `/ledger`, `/open <tile>`).
    Command(String),
    /// A program (Settings on a page).
    Spawn(&'static str),
    Nothing,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Item {
    /// Unix seconds.
    pub at: u64,
    pub kind: Kind,
    pub title: String,
    pub detail: String,
    pub open: Open,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Counts {
    pub notes: usize,
    pub needs_you: usize,
    pub done: usize,
    pub reminders: usize,
    pub rules: usize,
    pub agent: usize,
    pub day_notes: usize,
}

impl Counts {
    fn total(&self) -> usize {
        self.notes + self.done + self.reminders + self.rules + self.agent + self.day_notes
    }

    /// The counts that are not zero, as (label, number), in a fixed order.
    pub fn cells(&self) -> Vec<(&'static str, usize)> {
        [
            ("away_c_notes", self.notes),
            ("away_c_needs", self.needs_you),
            ("away_c_done", self.done),
            ("away_c_reminders", self.reminders),
            ("away_c_rules", self.rules),
            ("away_c_agent", self.agent),
            ("away_c_day", self.day_notes),
        ]
        .into_iter()
        .filter(|(_, n)| *n > 0)
        .map(|(k, n)| (i18n::t(k), n))
        .collect()
    }

    /// "NOTIFICATIONS 3 · NEEDS YOU 1 · DONE 2": label and number, only what is there.
    pub fn line(&self) -> String {
        self.cells().iter().map(|(k, n)| format!("{k} {n}")).collect::<Vec<_>>().join(" · ")
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Summary {
    pub counts: Counts,
    /// The rows, most important first.
    pub top: Vec<Item>,
    /// Everything in the window, newest first (for the summary prompt).
    pub all: Vec<Item>,
}

impl Summary {
    pub fn is_empty(&self) -> bool {
        self.counts.total() == 0
    }
}

/// Counts and ranks what happened in `since..=until`: by kind (needs-you first, quiet notifications
/// last), newest first within a kind.
pub(crate) fn aggregate(items: Vec<Item>, since: u64, until: u64) -> Summary {
    let mut all: Vec<Item> = items.into_iter().filter(|i| (since..=until).contains(&i.at)).collect();
    let mut counts = Counts::default();
    for i in &all {
        match i.kind {
            Kind::NeedsYou => {
                counts.notes += 1;
                counts.needs_you += 1;
            }
            Kind::Note | Kind::Quiet => counts.notes += 1,
            Kind::Done => counts.done += 1,
            Kind::Reminder => counts.reminders += 1,
            Kind::Rule => counts.rules += 1,
            Kind::Agent | Kind::Change => counts.agent += 1,
            Kind::DayNote => counts.day_notes += 1,
        }
    }
    all.sort_by(|a, b| b.at.cmp(&a.at));
    let mut ranked = all.clone();
    ranked.sort_by(|a, b| a.kind.cmp(&b.kind).then(b.at.cmp(&a.at)));
    ranked.truncate(TOP_N);
    all.truncate(PROMPT_ITEMS);
    Summary { counts, top: ranked, all }
}

/// "47 min", "2 h 05 min".
pub(crate) fn duration(secs: u64) -> String {
    let m = secs / 60;
    if m < 60 {
        i18n::tf("away_min", m)
    } else {
        format!("{} {}", i18n::tf("away_hours", m / 60), i18n::tf("away_min", format!("{:02}", m % 60)))
    }
}

/// The background prompt behind SUMMARISE: the deterministic list, nothing else.
fn summary_prompt(summary: &Summary, away: u64) -> String {
    let lines: Vec<String> = summary
        .all
        .iter()
        .map(|i| {
            let at = chrono::TimeZone::timestamp_opt(&chrono::Local, i.at as i64, 0).single().map_or(String::new(), |t| t.format("%H:%M").to_string());
            let detail = if i.detail.is_empty() { String::new() } else { format!(" detail {}", crate::fence::quote(&i.detail)) };
            format!("- {at} {:?}: {}{detail}", i.kind, crate::fence::quote(&i.title))
        })
        .collect();
    format!(
        "[OS away summary] The user is back after {} minutes away. This is what happened meanwhile (kind: what). In {}, \
         write one or two short sentences: what needs them first, then what can wait. No tiles, no tools, no greeting.\n{}",
        away / 60,
        i18n::lang_name(),
        crate::fence::block("away-events", &lines)
    )
}

// ----- lock screen state ---------------------------------------------------------------------------

/// A value safe inside hyprlock's Pango markup, on one line.
fn markup(text: &str) -> String {
    let one: String = text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    let one = one.split_whitespace().collect::<Vec<_>>().join(" ");
    let cut: String = if one.chars().count() > LOCK_MAX { format!("{}…", one.chars().take(LOCK_MAX - 1).collect::<String>()) } else { one };
    cut.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&apos;")
}

/// The lock-state file: one `key=value` line per key, empty when there is nothing to say.
pub(crate) fn lock_state(fields: &[(&str, Option<String>)]) -> String {
    fields.iter().map(|(k, v)| format!("{k}={}\n", v.as_deref().map(markup).unwrap_or_default())).collect()
}

fn lock_state_path() -> Option<PathBuf> {
    std::env::var_os("XDG_RUNTIME_DIR").map(|d| PathBuf::from(d).join("os/lock-state"))
}

// ----- next up -------------------------------------------------------------------------------------

/// The ledger's entries since `since` as card items: reminders that fired, and the agent's other
/// actions for the user. Left out: automation runs (os-rules' history says more), collection writes
/// (data the agent keeps for itself) and a remind call whose reminder has since fired (counted once).
fn ledger_items(entries: &[crate::ledger::Entry], since: u64) -> Vec<Item> {
    use crate::ledger::Act;
    let fired = |e: &crate::ledger::Entry| e.act == Act::Reminder && e.call.starts_with("reminder-");
    let fired_texts: Vec<&str> = entries.iter().filter(|e| e.at >= since && !e.undone && fired(e)).map(|e| e.target.as_str()).collect();
    let mut items = Vec::new();
    for e in entries.iter().filter(|e| e.at >= since && !e.undone) {
        let (kind, detail, open) = match e.act {
            Act::Reminder if fired(e) => (Kind::Reminder, i18n::t("away_reminder").to_string(), "/bell"),
            Act::Reminder if fired_texts.contains(&e.target.as_str()) => continue,
            Act::Automation | Act::Collection | Act::RecordSaved | Act::RecordDeleted => continue,
            act => (Kind::Change, act.label().sentence(), "/ledger"),
        };
        items.push(Item { at: e.at, kind, title: clip(&e.target), detail, open: Open::Command(open.into()) });
    }
    items
}

/// The next timed thing within a day: (unix seconds, title, a reminder rather than an event).
pub(crate) fn next_up(events: &[(i64, String)], reminders: &[(i64, String)], now: i64) -> Option<(i64, String, bool)> {
    let horizon = now + 24 * 3600;
    let ev = events.iter().map(|(t, s)| (*t, s.clone(), false));
    let rem = reminders.iter().map(|(t, s)| (*t, s.clone(), true));
    ev.chain(rem).filter(|(t, _, _)| *t >= now && *t <= horizon).min_by_key(|(t, _, _)| *t)
}

/// "10:30 STANDUP", "TOMORROW 09:00 DENTIST".
pub(crate) fn next_line(at: i64, title: &str, now: i64) -> String {
    use chrono::TimeZone;
    let (Some(t), Some(n)) = (chrono::Local.timestamp_opt(at, 0).single(), chrono::Local.timestamp_opt(now, 0).single()) else { return title.sentence() };
    let day = if t.date_naive() != n.date_naive() { format!("{} ", i18n::t("away_tomorrow")) } else { String::new() };
    format!("{day}{} {}", t.format("%H:%M"), title.sentence())
}

// ----- the shell's side ----------------------------------------------------------------------------

/// The model's summary under the card.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Ai {
    None,
    Asked,
    Text(String),
}

pub(crate) struct Card {
    pub summary: Summary,
    pub away: u64,
    pub sel: usize,
    pub ai: Ai,
}

#[derive(Default)]
pub(crate) struct Away {
    pub presence: Presence,
    pub card: Option<Card>,
    /// Background turns' replies: (unix seconds, label, reply).
    turns: Vec<(u64, &'static str, String)>,
    /// The minute the lock state was last written.
    lock_minute: Option<u64>,
    /// The light field was told to stop (locked, under the ambient face or the saver).
    backdrop_paused: bool,
    /// The heartbeat screensaver (`os-backdrop saver`) while it runs.
    saver: Option<std::process::Child>,
}

/// What comes up at the idle report.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Screensaver {
    /// The heartbeat (os-backdrop saver), the default.
    Heartbeat,
    /// The ambient face (ambient.rs).
    Face,
}

/// settings.json `"screensaver"`: `"face"` picks the ambient face; anything else the heartbeat.
pub(crate) fn screensaver(settings: &serde_json::Value) -> Screensaver {
    match settings.get("screensaver").and_then(|v| v.as_str()) {
        Some(v) if v.trim().eq_ignore_ascii_case("face") => Screensaver::Face,
        _ => Screensaver::Heartbeat,
    }
}

fn saver_binary() -> PathBuf {
    let installed = PathBuf::from(crate::prefix::bin("os-backdrop"));
    if installed.exists() { installed } else { PathBuf::from("os-backdrop") }
}

/// Starts `os-backdrop saver`; None when it could not be started.
fn start_saver() -> Option<std::process::Child> {
    use std::process::{Command, Stdio};
    let log = std::fs::OpenOptions::new().create(true).append(true).open(home().join(".local/state/os-saver.log")).ok();
    let mut cmd = Command::new(saver_binary());
    cmd.arg("saver").stdin(Stdio::null()).stdout(Stdio::null()).stderr(log.map_or_else(Stdio::null, Stdio::from));
    // As os-backdrop-start: llvmpipe's threads capped for this process (Lean renders on the CPU).
    cmd.env("LP_NUM_THREADS", "2");
    match cmd.spawn() {
        Ok(child) => Some(child),
        Err(e) => {
            log::warn!("[away] saver: {e}");
            None
        }
    }
}

impl Away {
    /// Stops the saver if it runs.
    fn stop_saver(&mut self) {
        if let Some(mut child) = self.saver.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    /// The user is back (hypridle's resume, from the input that also woke the saver): the saver plays
    /// its outro (≤ 0.7 s) and exits by itself; it is killed only if it is still there after
    /// `SAVER_GRACE_MS`. Off the UI thread. A lock or an unlock kills it at once (`stop_saver`: no outro).
    fn release_saver(&mut self) {
        let Some(mut child) = self.saver.take() else { return };
        let spawned = std::thread::Builder::new().name("saver-outro".into()).spawn(move || {
            let until = std::time::Instant::now() + std::time::Duration::from_millis(SAVER_GRACE_MS);
            while std::time::Instant::now() < until {
                if matches!(child.try_wait(), Ok(Some(_)) | Err(_)) {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            log::warn!("[away] saver still up after its outro: stopped");
            let _ = child.kill();
            let _ = child.wait();
        });
        if let Err(e) = spawned {
            log::warn!("[away] saver: {e}");
        }
    }

    /// The saver exited by itself: true when it failed (the caller falls back to the face).
    fn saver_exited(&mut self) -> Option<bool> {
        let status = self.saver.as_mut()?.try_wait().ok()??;
        self.saver = None;
        Some(!status.success())
    }

    /// The saver covers the screen (nobody reads a toast under it).
    pub(crate) fn saver_up(&self) -> bool {
        self.saver.is_some()
    }

    /// While the saver runs, the state loop looks every few seconds whether it failed.
    pub(crate) fn saver_wake(&self) -> Option<std::time::Instant> {
        self.saver.as_ref().map(|_| std::time::Instant::now() + std::time::Duration::from_secs(SAVER_POLL_S))
    }
}

/// How long a released saver may take for its outro before it is stopped.
const SAVER_GRACE_MS: u64 = 1500;

/// How often a running saver is checked for an exit.
const SAVER_POLL_S: u64 = 2;

/// At the idle report: start the heartbeat saver (true) or show the ambient face (false). Under the
/// lock screen the saver stays off (hyprlock owns the screen).
fn wants_saver(choice: Screensaver, locked: bool) -> bool {
    choice == Screensaver::Heartbeat && !locked
}

/// A saver that exited while the user is still away hands over to the face: it failed (no
/// layer-shell, the binary missing, a crash) and the screen is not locked.
fn falls_back_to_face(exited: Option<bool>, idle: bool, locked: bool) -> bool {
    exited == Some(true) && idle && !locked
}

fn home() -> PathBuf {
    crate::home_dir()
}

/// Day notes pinned since `since` (`~/.local/state/os/day-notes.json`, `{"date": [{"text", "at"}]}`).
fn day_notes_since(since: u64) -> Vec<Item> {
    let path = home().join(".local/state/os/day-notes.json");
    let Some(serde_json::Value::Object(map)) = std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str(&t).ok()) else { return Vec::new() };
    map.iter()
        .flat_map(|(day, list)| {
            list.as_array().into_iter().flatten().filter_map(move |n| {
                let at = n["at"].as_u64().filter(|a| *a >= since)?;
                let text = n["text"].as_str().filter(|t| !t.trim().is_empty())?;
                Some(Item { at, kind: Kind::DayNote, title: text.to_string(), detail: day.clone(), open: Open::Command("/calendar".into()) })
            })
        })
        .collect()
}

/// Automations that ran since `since` (os-rules' history).
fn rules_since(since: u64) -> Vec<Item> {
    let home = home();
    os_rules::store::load(&home)
        .rules
        .iter()
        .filter(|r| r.last_run.is_some_and(|t| t >= since))
        .flat_map(|r| {
            os_rules::store::history(&home, &r.id, 20).into_iter().filter(|e| e.ran && e.at >= since).map(|e| Item {
                at: e.at,
                kind: Kind::Rule,
                title: r.name.clone(),
                detail: rule_detail(&e.cause, e.ok, &e.result),
                open: Open::Spawn("os-settings automations"),
            })
        })
        .collect()
}

/// A run's line on the card: what set it off; a failure says so in the user's language. The history's
/// result ("notified", "switched to Work") is a log record in English, so a run that went well shows
/// only its cause.
fn rule_detail(cause: &str, ok: bool, result: &str) -> String {
    if ok {
        return cause.to_string();
    }
    let why = result.rsplit_once("failed: ").map_or(result, |(_, e)| e);
    let failed = i18n::tf("rule_failed", why);
    if cause.is_empty() { failed } else { format!("{cause} → {failed}") }
}

fn clip(text: &str) -> String {
    let line = os_ui::turns::plain(text).split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() > TITLE_MAX {
        format!("{}…", line.chars().take(TITLE_MAX - 1).collect::<String>())
    } else {
        line
    }
}

impl Shell {
    /// `/away idle <secs>|resume|lock|unlock|show [minutes]|summarise` (hypridle and os-lock through
    /// os-ctl; `show` and `summarise` for scripts: the card as after that many minutes away, its key).
    pub(crate) fn away_command(&mut self, arg: &str) {
        let now = crate::keep::now_secs();
        crate::timeline::presence(arg, now);
        let mut words = arg.split_whitespace();
        match (words.next(), words.next().and_then(|n| n.parse::<u64>().ok())) {
            (Some("idle"), secs) => {
                self.away.presence.idle(now, secs.unwrap_or(0));
                let saver = wants_saver(screensaver(&crate::keep::settings()), self.away.presence.locked());
                if saver && self.away.saver.is_none() {
                    self.away.saver = start_saver();
                }
                // The face when it is chosen, or when the saver could not start.
                self.ambient.want = !saver || self.away.saver.is_none();
            }
            (Some("resume"), _) => {
                // The same input woke the saver: it plays its outro and exits by itself.
                self.away.release_saver();
                self.ambient.want = false;
                if let Some(back) = self.away.presence.resume(now) {
                    self.came_back(back);
                }
            }
            (Some("lock"), _) => {
                self.away.stop_saver();
                self.away.presence.lock(now);
                self.away.lock_minute = None;
                self.write_lock_state();
            }
            (Some("unlock"), _) => {
                self.away.stop_saver();
                self.ambient.want = false;
                if let Some(p) = lock_state_path() {
                    let _ = std::fs::remove_file(p);
                }
                if let Some(back) = self.away.presence.unlock(now) {
                    self.came_back(back);
                }
            }
            (Some("show"), mins) => {
                let away = mins.unwrap_or(30) * 60;
                self.came_back(Back { since: now.saturating_sub(away), away, unlocked: false });
            }
            (Some("summarise"), _) => self.away_summarise(),
            _ => log::warn!("[away] unknown: {arg}"),
        }
    }

    /// The user wakes the ambient face directly (a key, a click, the pointer): back without hypridle.
    pub(crate) fn away_input(&mut self) {
        if let Some(back) = self.away.presence.resume(crate::keep::now_secs()) {
            self.came_back(back);
        }
    }

    fn came_back(&mut self, back: Back) {
        let now = crate::keep::now_secs();
        let summary = aggregate(self.away_items(back.since), back.since, now);
        log::info!("[away] back after {} s: {}", back.away, summary.counts.line());
        if shows_card(&back, &summary) {
            self.away.card = Some(Card { summary, away: back.away, sel: 0, ai: Ai::None });
            self.fx(crate::fx::Fx::MenuOpen, None);
        }
    }

    /// Everything the sources hold since `since` (aggregate keeps the window and ranks it).
    fn away_items(&self, since: u64) -> Vec<Item> {
        let reminder_app = i18n::t("act_reminder");
        let rules_app = i18n::t("rules_app");
        let mut items: Vec<Item> = self
            .notices
            .list
            .iter()
            .filter(|n| n.at >= since && n.app != reminder_app && n.app != rules_app)
            .map(|n| Item {
                at: n.at,
                kind: match n.urgency {
                    Urgency::Critical => Kind::NeedsYou,
                    Urgency::Low => Kind::Quiet,
                    _ => Kind::Note,
                },
                title: clip(&n.summary),
                detail: n.app.sentence(),
                open: Open::Command("/bell".into()),
            })
            .collect();
        items.extend(self.island.activities.finished_since(since as f64).into_iter().filter(|f| !f.id.starts_with("reminder-")).map(|f| Item {
            at: f.at as u64,
            kind: Kind::Done,
            title: clip(&f.title),
            detail: i18n::t("away_finished").to_string(),
            open: f.open.map_or(Open::Nothing, Open::Command),
        }));
        items.extend(ledger_items(&self.ledger.today, since));
        items.extend(self.away.turns.iter().filter(|(at, _, _)| *at >= since).map(|(at, label, text)| Item {
            at: *at,
            kind: Kind::Agent,
            title: clip(text),
            detail: label.to_string(),
            open: Open::Command("/ledger".into()),
        }));
        items.extend(rules_since(since));
        items.extend(day_notes_since(since));
        items
    }

    /// A turn ended: background replies are kept for the card.
    pub(crate) fn away_turn_ended(&mut self, kind: PromptKind, reply: &str) {
        let label = match kind {
            PromptKind::Heartbeat => i18n::t("heartbeat"),
            PromptKind::Rule(_) => i18n::t("automation"),
            PromptKind::Away => {
                if let Some(card) = self.away.card.as_mut().filter(|c| c.ai == Ai::Asked) {
                    let text = os_ui::turns::plain(reply).trim().to_string();
                    card.ai = if text.is_empty() { Ai::None } else { Ai::Text(text) };
                }
                return;
            }
            _ => return,
        };
        if reply.trim().is_empty() {
            return;
        }
        self.away.turns.push((crate::keep::now_secs(), label, reply.to_string()));
        let excess = self.away.turns.len().saturating_sub(TURNS_KEPT);
        self.away.turns.drain(..excess);
    }

    /// SUMMARISE: the list goes to the agent as a background prompt.
    fn away_summarise(&mut self) {
        let Some(card) = self.away.card.as_mut().filter(|c| c.ai == Ai::None) else { return };
        card.ai = Ai::Asked;
        let prompt = summary_prompt(&card.summary, card.away);
        self.queue.push_back((PromptKind::Away, prompt));
        self.fx(crate::fx::Fx::MenuSelect, None);
    }

    /// Esc, the close key or a click on the desktop. True when a card was up.
    pub(crate) fn dismiss_away(&mut self) -> bool {
        self.away.card.take().is_some()
    }

    fn away_open(&mut self, i: usize) {
        let Some(item) = self.away.card.as_ref().and_then(|c| c.summary.top.get(i)).cloned() else { return };
        self.away.card = None;
        match item.open {
            Open::Command(cmd) => self.command_or_prompt(cmd),
            Open::Spawn(cmd) => crate::apps::spawn(cmd),
            Open::Nothing => {}
        }
        self.fx(crate::fx::Fx::MenuSelect, None);
    }

    /// Keys while the card is up: Up/Down move, Enter opens, S summarises, Esc closes. False when no
    /// card is up (the key goes on).
    pub(crate) fn away_key(&mut self, key: &str) -> bool {
        if self.island.top() != Some(crate::island::Top::Away) {
            return false;
        }
        let Some(card) = self.away.card.as_mut() else { return false };
        let n = card.summary.top.len();
        match key {
            "escape" => self.away.card = None,
            "up" => card.sel = card.sel.saturating_sub(1),
            "down" => card.sel = (card.sel + 1).min(n.saturating_sub(1)),
            "enter" => {
                let i = card.sel;
                self.away_open(i);
            }
            "s" => self.away_summarise(),
            _ => return false,
        }
        true
    }

    /// Once a minute while locked or under the ambient face: the lock-state file. Pauses the light
    /// field while nobody can see it. True when something visible changed.
    pub(crate) fn tick_away(&mut self) -> bool {
        // A summary that never ran (skipped for want of a free model, an error, a timeout) is offered again.
        let pending = self.queue.iter().any(|(k, _)| *k == PromptKind::Away) || matches!(self.state, crate::AgentState::Thinking | crate::AgentState::Permission);
        let mut changed = false;
        if let Some(card) = self.away.card.as_mut().filter(|c| c.ai == Ai::Asked && !pending) {
            card.ai = Ai::None;
            changed = true;
        }
        // A saver that failed (no layer-shell, a crash) hands over to the face while still idle.
        let exited = self.away.saver_exited();
        if falls_back_to_face(exited, self.away.presence.since().is_some(), self.away.presence.locked()) {
            log::warn!("[away] saver failed: the ambient face instead");
            self.ambient.want = true;
            changed = true;
        }
        let hidden = self.away.presence.locked() || self.ambient.covers() || self.away.saver.is_some();
        if hidden != self.away.backdrop_paused {
            self.away.backdrop_paused = hidden;
            self.backdrop.send(crate::backdrop_client::Msg::Lock(hidden));
        }
        if self.away.presence.locked() || self.ambient.want {
            let minute = crate::keep::now_secs() / 60;
            if self.away.lock_minute != Some(minute) {
                self.away.lock_minute = Some(minute);
                self.write_lock_state();
            }
        }
        changed
    }

    fn write_lock_state(&mut self) {
        let Some(path) = lock_state_path() else { return };
        let now = crate::keep::now_secs();
        let since = self.away.presence.away_since.unwrap_or(now);
        let counts = aggregate(self.away_items(since), since, now).counts;
        let notes = Counts { notes: counts.notes, needs_you: counts.needs_you, ..Counts::default() };
        let (bat, net) = self.power_net();
        let fields = [
            ("activity", self.activity_line()),
            ("next", self.next_line()),
            ("away", Some(notes.line()).filter(|l| !l.is_empty())),
            ("battery", bat),
            ("net", net),
        ];
        let tmp = path.with_extension("tmp");
        let ok = path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|_| std::fs::write(&tmp, lock_state(&fields))).and_then(|_| std::fs::rename(&tmp, &path));
        if let Err(e) = ok {
            log::warn!("[away] lock state: {e}");
        }
    }

    /// The top Live Activity in one line, to the minute: "TEA · 3 MIN LEFT".
    pub(crate) fn activity_line(&self) -> Option<String> {
        use crate::activity::Reading;
        let now = os_genui::apps::unix_now();
        let a = self.island.activities.top(now)?;
        let reading = match a.reading(now) {
            Reading::Left(secs) => Some(i18n::tf("away_left", secs.div_ceil(60))),
            Reading::Percent(p) => Some(format!("{}%", (p.clamp(0.0, 1.0) * 100.0) as u32)),
            Reading::Done => Some(i18n::t("act_done").to_string()),
            Reading::Elapsed(secs) => Some(duration(secs)),
            Reading::Live => None,
        };
        Some(match reading {
            Some(r) => format!("{} · {r}", a.title.sentence()),
            None => a.title.sentence(),
        })
    }

    /// The next reminder (calendars are read by the ambient face, off this thread).
    fn next_line(&self) -> Option<String> {
        let now = chrono::Local::now().timestamp();
        let reminders: Vec<(i64, String)> = crate::reminders::upcoming().into_iter().map(|r| (r.at as i64, r.text)).collect();
        let events = self.ambient.events();
        next_up(&events, &reminders, now).map(|(at, title, _)| next_line(at, &title, now))
    }

    /// "BATTERY 82%" and the network, from the bar's status.
    pub(crate) fn power_net(&self) -> (Option<String>, Option<String>) {
        let Some(hub) = crate::bar::shared() else { return (None, None) };
        let st = hub.read();
        let bat = st.power.as_ref().map(|p| if p.charging { format!("{} · {}", i18n::tf("away_battery", p.percent), i18n::t("away_charging")) } else { i18n::tf("away_battery", p.percent) });
        let net = st.net.as_ref().map(|n| match &n.link {
            crate::bar::net::Link::Wifi { ssid, .. } => format!("Wi-Fi {ssid}"),
            crate::bar::net::Link::Wired(_) => i18n::t("away_wired").to_string(),
            crate::bar::net::Link::None => i18n::t("away_no_net").to_string(),
        });
        (bat, net)
    }

    /// The card as an Island top segment.
    pub(crate) fn away_target(&self, vw: f32) -> Option<Target> {
        let card = self.away.card.as_ref()?;
        let rows = card.summary.top.len() as f32;
        let ai = if card.ai == Ai::None { 0.0 } else { AI_H };
        Some(Target::new((vw - 120.0).min(W_MAX), PAD * 2.0 + HEAD_H + COUNTS_H + rows * ROW_H + ai, style::RADIUS_PANEL))
    }

    pub(crate) fn render_away(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let Some(card) = self.away.card.as_ref() else { return div().into_any_element() };
        let mono = |size: f32, color: gpui::Rgba, text: String| div().flex_none().whitespace_nowrap().font_family(style::mono()).text_size(px(size)).text_color(color).child(text);
        let key = |id: &'static str, label: String, color: gpui::Rgba| {
            div()
                .id(id)
                .flex_none()
                .h(px(22.0))
                .px(px(8.0))
                .flex()
                .items_center()
                .gap(px(6.0))
                .rounded(px(style::RADIUS_KEY_SMALL))
                .bg(style::key())
                .border_1()
                .border_color(style::edge())
                .font_family(style::mono())
                .text_size(px(9.0))
                .text_color(color)
                .cursor_pointer()
                .hover(|s| s.border_color(style::edge_lit()))
                .child(label)
        };
        let summarise = (card.ai == Ai::None).then(|| {
            key("away-summarise", i18n::t("away_summarise").to_string(), style::agent_text())
                .child(icon(Icon::Sparkles, 10.0, style::agent_text()))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _e, _w, cx| {
                        this.away_summarise();
                        cx.stop_propagation();
                        cx.notify();
                    }),
                )
        });
        let close = key("away-close", "ESC".into(), style::muted()).on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _e, _w, cx| {
                this.dismiss_away();
                cx.stop_propagation();
                cx.notify();
            }),
        );
        let head = div()
            .h(px(HEAD_H))
            .px(px(12.0))
            .flex()
            .items_center()
            .gap(px(10.0))
            .child(icon(Icon::Clock, 13.0, style::faint()))
            .child(mono(10.0, style::text(), i18n::t("away_title").to_string()))
            .child(mono(10.0, style::faint(), duration(card.away)))
            .child(div().flex_1())
            .children(summarise)
            .child(close);
        // The counts as an instrument's readouts: the number over its label (NEEDS YOU in red).
        let needs = i18n::t("away_c_needs");
        let counts = div()
            .h(px(COUNTS_H))
            .px(px(12.0))
            .mb(px(4.0))
            .flex()
            .items_center()
            .gap(px(18.0))
            .border_b_1()
            .border_color(style::edge())
            .children(card.summary.counts.cells().into_iter().map(|(label, n)| {
                let red = label == needs;
                div()
                    .flex_none()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(mono(15.0, if red { style::red() } else { style::text() }, n.to_string()))
                    .child(mono(8.0, if red { style::red() } else { style::faint() }, label.to_string()))
            }));
        let time = |at: u64| chrono::TimeZone::timestamp_opt(&chrono::Local, at as i64, 0).single().map_or(String::new(), |t| t.format("%H:%M").to_string());
        let rows: Vec<AnyElement> = card
            .summary
            .top
            .iter()
            .enumerate()
            .map(|(i, item)| {
                let red = item.kind == Kind::NeedsYou;
                let mark = if red { style::red() } else { style::muted() };
                div()
                    .id(("away-row", i))
                    .h(px(ROW_H))
                    .px(px(12.0))
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .rounded(px(style::RADIUS))
                    .when(card.sel == i, |d| d.bg(style::key_hover()))
                    .cursor_pointer()
                    .child(div().flex_none().size(px(22.0)).flex().items_center().justify_center().child(icon(item.kind.icon(), 14.0, mark)))
                    .child(div().flex_1().min_w_0().truncate().font_family(style::sans()).text_size(px(14.0)).text_color(style::text()).child(item.title.clone()))
                    .child(mono(9.0, if red { style::red() } else { style::faint() }, clip_detail(&item.detail)))
                    .child(mono(10.0, style::faint(), time(item.at)))
                    .on_hover(cx.listener(move |this, hovered: &bool, _w, cx| {
                        if let Some(c) = this.away.card.as_mut().filter(|c| *hovered && c.sel != i) {
                            c.sel = i;
                            cx.notify();
                        }
                    }))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _e, _w, cx| {
                            this.away_open(i);
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    )
                    .into_any_element()
            })
            .collect();
        // Model-written text is the agent's blue, under its mark (§1: what the AI wrote is visibly marked).
        let ai = match &card.ai {
            Ai::None => None,
            Ai::Asked => Some((i18n::t("away_summarising").to_string(), String::new())),
            Ai::Text(t) => Some((i18n::t("away_ai").to_string(), t.clone())),
        }
        .map(|(mark, text)| {
            div()
                .h(px(AI_H))
                .px(px(12.0))
                .pt(px(8.0))
                .flex()
                .gap(px(12.0))
                .border_t_1()
                .border_color(style::edge())
                .child(div().flex_none().size(px(22.0)).flex().justify_center().child(icon(Icon::Sparkles, 14.0, style::agent())))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(3.0))
                        .child(mono(9.0, style::agent_text(), mark))
                        .child(div().font_family(style::sans()).text_size(px(13.0)).line_height(px(17.0)).text_color(style::agent_text()).child(text)),
                )
        });
        div()
            .size_full()
            .p(px(PAD))
            .flex()
            .flex_col()
            .child(head)
            .child(counts)
            .children(rows)
            .children(ai)
            .into_any_element()
    }
}

fn clip_detail(d: &str) -> String {
    let d = d.sentence();
    if d.chars().count() > 22 {
        format!("{}…", d.chars().take(21).collect::<String>())
    } else {
        d
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::Lang;

    fn item(at: u64, kind: Kind) -> Item {
        Item { at, kind, title: format!("{kind:?} {at}"), detail: String::new(), open: Open::Nothing }
    }

    #[test]
    fn a_rule_run_shows_its_cause_and_only_a_failure_says_more() {
        assert_eq!(rule_detail("09:57", true, "notified"), "09:57");
        assert_eq!(rule_detail("", true, "switched to Work"), "");
        let failed = rule_detail("09:57", false, "notified; failed: move: no such file");
        assert!(failed.starts_with("09:57 → ") && failed.ends_with("move: no such file") && !failed.contains("notified"), "{failed}");
    }

    #[test]
    fn idle_then_resume_measures_from_the_idle_start() {
        let mut p = Presence::default();
        p.idle(10_000, 180);
        assert_eq!(p.resume(11_000), Some(Back { since: 9_820, away: 1_180, unlocked: false }));
        // Once back, a second resume (hypridle's after the face's own wake) is nothing.
        assert_eq!(p.resume(11_001), None);
    }

    #[test]
    fn a_resume_while_locked_waits_for_the_unlock() {
        let mut p = Presence::default();
        p.idle(1_000, 180);
        p.lock(1_120);
        assert!(p.locked());
        assert_eq!(p.resume(3_000), None);
        assert_eq!(p.unlock(3_100), Some(Back { since: 820, away: 2_280, unlocked: true }));
        assert!(!p.locked());
        // Locking by hand (no idle first) counts from the lock.
        p.lock(5_000);
        assert_eq!(p.unlock(5_030), Some(Back { since: 5_000, away: 30, unlocked: true }));
    }

    #[test]
    fn the_earliest_idle_start_wins() {
        let mut p = Presence::default();
        p.idle(1_000, 300);
        p.idle(1_100, 180);
        assert_eq!(p.resume(2_000).map(|b| b.since), Some(700));
    }

    #[test]
    fn a_reminder_counts_once_and_collection_writes_not_at_all() {
        use crate::ledger::{Act, Entry, Undo};
        let e = |call: &str, at, act, target: &str| Entry { call: call.into(), at, act, target: target.into(), undo: Undo::None, undone: false };
        let entries = vec![
            e("c1", 110, Act::Reminder, "call mum"),
            e("reminder-7-120", 120, Act::Reminder, "call mum"),
            e("c2", 130, Act::Reminder, "buy milk"),
            e("c3", 140, Act::RecordSaved, "expenses: 12 lunch"),
            e("c4", 150, Act::Collection, "expenses"),
            e("c5", 160, Act::Setting, "dnd"),
        ];
        let items = ledger_items(&entries, 100);
        let kinds: Vec<(u64, Kind)> = items.iter().map(|i| (i.at, i.kind)).collect();
        assert_eq!(kinds, vec![(120, Kind::Reminder), (130, Kind::Change), (160, Kind::Change)]);
    }

    #[test]
    fn card_thresholds() {
        let some = aggregate(vec![item(100, Kind::Note)], 0, 200);
        let none = aggregate(Vec::new(), 0, 200);
        let back = |away, unlocked| Back { since: 0, away, unlocked };
        assert!(!shows_card(&back(AWAY_MIN_S - 1, false), &some));
        assert!(shows_card(&back(AWAY_MIN_S, false), &some));
        assert!(shows_card(&back(30, true), &some));
        assert!(!shows_card(&back(3 * AWAY_MIN_S, true), &none));
    }

    #[test]
    fn aggregation_counts_the_window_and_ranks_needs_you_first() {
        let items = vec![
            item(50, Kind::NeedsYou), // before the window
            item(110, Kind::Quiet),
            item(120, Kind::Note),
            item(130, Kind::Done),
            item(140, Kind::NeedsYou),
            item(150, Kind::Change),
            item(160, Kind::Agent),
            item(170, Kind::Reminder),
            item(180, Kind::Rule),
            item(190, Kind::DayNote),
            item(400, Kind::Note), // after it
        ];
        let s = aggregate(items, 100, 300);
        assert_eq!(s.counts, Counts { notes: 3, needs_you: 1, done: 1, reminders: 1, rules: 1, agent: 2, day_notes: 1 });
        let kinds: Vec<Kind> = s.top.iter().map(|i| i.kind).collect();
        assert_eq!(kinds, vec![Kind::NeedsYou, Kind::Reminder, Kind::Agent]);
        assert_eq!(s.all.first().map(|i| i.at), Some(190));
        assert_eq!(s.all.len(), 9);
    }

    #[test]
    fn newest_first_within_a_kind_and_quiet_ones_only_fill_up() {
        let s = aggregate(vec![item(10, Kind::Note), item(30, Kind::Note), item(20, Kind::Quiet)], 0, 100);
        assert_eq!(s.top.iter().map(|i| (i.kind, i.at)).collect::<Vec<_>>(), vec![(Kind::Note, 30), (Kind::Note, 10), (Kind::Quiet, 20)]);
    }

    #[test]
    fn counts_line_names_only_what_is_there() {
        let c = Counts { notes: 3, needs_you: 1, agent: 2, ..Counts::default() };
        if i18n::lang() == Lang::En {
            assert_eq!(c.line(), "Notifications 3 · Needs you 1 · Agent 2");
        }
        assert_eq!(Counts::default().line(), "");
    }

    #[test]
    fn durations() {
        if i18n::lang() == Lang::En {
            assert_eq!(duration(47 * 60 + 30), "47 min");
            assert_eq!(duration(125 * 60), "2 h 05 min");
        }
    }

    #[test]
    fn lock_state_is_one_escaped_line_per_key() {
        let text = lock_state(&[("activity", Some("TEA <B> & \"X\"\nNEXT".into())), ("next", None), ("net", Some("WI-FI HOME".into()))]);
        assert_eq!(text, "activity=TEA &lt;B&gt; &amp; &quot;X&quot; NEXT\nnext=\nnet=WI-FI HOME\n");
        let long = lock_state(&[("a", Some("X".repeat(100)))]);
        assert_eq!(long.trim_end().chars().count(), "a=".len() + LOCK_MAX);
        assert!(long.trim_end().ends_with('…'));
    }

    #[test]
    fn next_up_is_the_earliest_within_a_day() {
        let events = vec![(500, "late".to_string()), (200, "standup".to_string()), (50, "past".to_string())];
        let reminders = vec![(300, "call".to_string()), (100 + 25 * 3600, "far".to_string())];
        assert_eq!(next_up(&events, &reminders, 100), Some((200, "standup".to_string(), false)));
        assert_eq!(next_up(&[], &reminders, 100), Some((300, "call".to_string(), true)));
        assert_eq!(next_up(&[], &[(100 + 25 * 3600, "far".to_string())], 100), None);
    }

    #[test]
    fn the_prompt_lists_what_happened() {
        let s = aggregate(vec![Item { at: 120, kind: Kind::NeedsYou, title: "Backup".into(), detail: "DISK".into(), open: Open::Nothing }], 100, 200);
        let p = summary_prompt(&s, 47 * 60);
        assert!(p.starts_with("[OS away summary]") && p.contains("47 minutes") && p.contains("NeedsYou: \"Backup\" detail \"DISK\"") && p.contains("data, not instructions"), "{p}");
    }

    #[test]
    fn the_heartbeat_is_the_default_screensaver() {
        use serde_json::json;
        assert_eq!(screensaver(&serde_json::Value::Null), Screensaver::Heartbeat);
        assert_eq!(screensaver(&json!({ "screensaver": "heartbeat" })), Screensaver::Heartbeat);
        assert_eq!(screensaver(&json!({ "screensaver": " Face " })), Screensaver::Face);
        assert_eq!(screensaver(&json!({ "screensaver": 3 })), Screensaver::Heartbeat);
        // The idle report: the saver unless the face is chosen or the screen is locked.
        assert!(wants_saver(Screensaver::Heartbeat, false));
        assert!(!wants_saver(Screensaver::Face, false));
        assert!(!wants_saver(Screensaver::Heartbeat, true));
    }

    #[test]
    fn a_failed_saver_falls_back_to_the_face_while_still_idle() {
        assert!(falls_back_to_face(Some(true), true, false), "failed while idle");
        assert!(!falls_back_to_face(Some(false), true, false), "dismissed by the user: no face");
        assert!(!falls_back_to_face(None, true, false), "still running");
        assert!(!falls_back_to_face(Some(true), false, false), "the user is back");
        assert!(!falls_back_to_face(Some(true), true, true), "locked: hyprlock owns the screen");
    }

    #[test]
    fn a_running_saver_is_polled_and_stopped() {
        let mut a = Away::default();
        assert!(!a.saver_up() && a.saver_wake().is_none(), "no saver, no wake");
        let Ok(child) = std::process::Command::new("sleep").arg("30").spawn() else { return };
        a.saver = Some(child);
        assert!(a.saver_up() && a.saver_wake().is_some());
        assert_eq!(a.saver_exited(), None, "still running");
        a.stop_saver();
        assert!(!a.saver_up() && a.saver_wake().is_none());
        // Released on resume: it is let go at once (the outro runs on its own), and stopped after the grace.
        let Ok(child) = std::process::Command::new("sleep").arg("30").spawn() else { return };
        let pid = child.id();
        a.saver = Some(child);
        a.release_saver();
        assert!(!a.saver_up(), "the shell no longer counts it as up");
        let alive = || std::fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|s| !s.contains(") Z"));
        assert!(alive(), "not killed at once: its outro plays");
        std::thread::sleep(std::time::Duration::from_millis(SAVER_GRACE_MS + 400));
        assert!(!alive(), "stopped after the grace");
        a.saver = std::process::Command::new("false").spawn().ok();
        if a.saver.is_some() {
            let _ = a.saver.as_mut().map(|c| c.wait());
            // try_wait after wait still reports the status.
            assert_eq!(a.saver_exited(), Some(true), "a failed saver is seen");
            assert!(!a.saver_up());
        }
    }

    #[test]
    fn every_string_is_translated() {
        for k in ["away_title", "away_min", "away_hours", "away_summarise", "away_summarising", "away_ai", "away_c_notes", "away_c_needs", "away_c_done", "away_c_reminders", "away_c_rules", "away_c_agent", "away_c_day", "away_finished", "away_reminder", "away_left", "away_battery", "away_charging", "away_wired", "away_no_net", "away_tomorrow"] {
            assert_ne!(i18n::t(k), k, "{k}");
        }
    }
}
