//! The notification center. The shell is the session's notification daemon (notifyd.rs); this file
//! keeps the history, triages what arrives and shows it:
//! - critical notifications always interrupt: an Island toast that stays until it is handled, and the
//!   notify sound;
//! - normal and low ones are held silently while do not disturb is on or a window is fullscreen (they
//!   wait in the history, and the bell's dropdown offers the agent's digest of them); otherwise they
//!   show as a toast (low ones without the sound);
//! - the top bar's bell shows the unread count and the history grouped by app (bar/bell.rs).
//!
//! History and do not disturb live in notifications.json next to the session file
//! (`{"dnd": bool, "history": [note]}`), which os-settings reads; it changes them through the inbox:
//! `/notify-dnd on|off|toggle`, `/notify-clear`, `/notify-digest`.
use crate::fx::Fx;
use crate::island::Target;
use crate::notifyd::{self, Bus, Closed, Event, Incoming, Urgency};
use crate::{apps, i18n, sense, style, Shell};
use gpui::{div, img, prelude::*, px, AnyElement, Context, MouseButton, StyledImage};
use os_ui::icons::{icon, tip, Icon};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// Notifications kept in the history.
const KEPT: usize = 100;
const TOAST_W: f32 = 520.0;
const TOAST_LOW: Duration = Duration::from_secs(4);
const TOAST_NORMAL: Duration = Duration::from_secs(6);
/// A sender's own timeout is kept within these bounds.
const TOAST_MIN: Duration = Duration::from_secs(3);
const TOAST_MAX: Duration = Duration::from_secs(30);
/// The toast stays this long after the pointer leaves it.
const TOAST_LINGER: Duration = Duration::from_secs(3);
/// Action keys shown on a toast at most.
const TOAST_ACTIONS: usize = 3;
/// Notification id ranges: senders on the bus get ids from 1 up (notifyd.rs), the shell's own lines and
/// the agent's notices take [OWN_IDS, REMINDER_IDS), reminders take [REMINDER_IDS, MAX] (reminders.rs).
pub(crate) const OWN_IDS: u32 = 1 << 30;
pub(crate) const REMINDER_IDS: u32 = 3 << 30;

/// The next free id in the range starting at `base` (it ends where the next range starts): one past
/// the highest taken there, back at the start when that runs out.
pub(crate) fn next_id(taken: impl Iterator<Item = u32>, base: u32) -> u32 {
    let end = if base >= REMINDER_IDS { u32::MAX } else { REMINDER_IDS - 1 };
    let top = taken.filter(|id| (base..=end).contains(id)).max().unwrap_or(base);
    if top >= end { base + 1 } else { top + 1 }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Note {
    pub id: u32,
    pub app: String,
    pub icon: Option<PathBuf>,
    pub summary: String,
    pub body: String,
    pub actions: Vec<(String, String)>,
    pub urgency: Urgency,
    /// Unix seconds when it arrived.
    pub at: u64,
    pub read: bool,
    /// Arrived during do not disturb or a fullscreen window: never shown, waiting for the digest.
    pub held: bool,
    /// The sender can still be told about it (actions work); false once closed and after a restart.
    pub live: bool,
}

impl Note {
    fn from_incoming(n: Incoming, held: bool) -> Self {
        Note {
            id: n.id,
            app: n.app,
            icon: n.icon,
            summary: n.summary,
            body: n.body,
            actions: n.actions,
            urgency: n.urgency,
            at: crate::keep::now_secs(),
            read: false,
            held,
            live: true,
        }
    }

    fn to_json(&self) -> Value {
        json!({
            "id": self.id, "app": self.app, "icon": self.icon, "summary": self.summary, "body": self.body,
            "urgency": self.urgency.byte(), "at": self.at, "read": self.read, "held": self.held,
        })
    }

    fn from_json(v: &Value) -> Option<Self> {
        let s = |k: &str| v[k].as_str().unwrap_or_default().to_string();
        Some(Note {
            id: v["id"].as_u64()? as u32,
            app: s("app"),
            icon: v["icon"].as_str().map(PathBuf::from),
            summary: s("summary"),
            body: s("body"),
            actions: Vec::new(),
            urgency: Urgency::from_byte(v["urgency"].as_u64().unwrap_or(1) as u8),
            at: v["at"].as_u64().unwrap_or(0),
            read: v["read"].as_bool().unwrap_or(true),
            held: v["held"].as_bool().unwrap_or(false),
            live: false,
        })
    }

    /// The default action (a click on the notification), when the sender still listens.
    fn default_action(&self) -> bool {
        self.live && self.actions.iter().any(|(k, _)| k == "default")
    }

    /// The actions shown as keys, a labelled default one included (live notifications only).
    fn keys(&self) -> Vec<(String, String)> {
        if !self.live {
            return Vec::new();
        }
        self.actions.iter().filter(|(_, l)| !l.is_empty()).cloned().collect()
    }
}

/// The toast on screen: which notification, and when it hides (None: while the pointer is on it or
/// for a critical one, until it is handled).
struct Toast {
    id: u32,
    until: Option<Instant>,
}

pub(crate) struct Notices {
    bus: Option<Bus>,
    /// Oldest first.
    pub list: Vec<Note>,
    pub dnd: bool,
    toast: Option<Toast>,
    /// Changes wait here and are written at most once per SAVE_EVERY (the stick is not written per event).
    pending: crate::statefile::Debounce,
}

/// The history is written at most this often, and on shutdown.
const SAVE_EVERY: Duration = Duration::from_secs(2);

fn state_file() -> PathBuf {
    crate::session_file().with_file_name("notifications.json")
}

/// The saved history and do not disturb.
fn load() -> (Vec<Note>, bool) {
    let v: Value = crate::statefile::load_json(&state_file()).unwrap_or_default();
    let list = v["history"].as_array().map(|a| a.iter().filter_map(Note::from_json).collect()).unwrap_or_default();
    (list, v["dnd"].as_bool().unwrap_or(false))
}

impl Drop for Notices {
    fn drop(&mut self) {
        if self.pending.dirty() {
            self.write_now();
        }
    }
}

impl Notices {
    pub fn new() -> Self {
        let (list, dnd) = load();
        Self { bus: Some(notifyd::start()), list, dnd, toast: None, pending: Default::default() }
    }

    /// The history changed: it is written soon (see `flush_due`).
    fn save(&mut self) {
        self.pending.mark(Instant::now());
    }

    fn write_now(&mut self) {
        self.pending.take();
        let v = json!({ "dnd": self.dnd, "history": self.list.iter().map(Note::to_json).collect::<Vec<_>>() });
        let path = state_file();
        if crate::statefile::write_if_changed(&path, v.to_string().as_bytes()).is_err() {
            log::warn!("[notify] could not write {}", path.display());
        }
    }

    /// Writes the history when a change has waited long enough.
    fn flush_due(&mut self) {
        if self.pending.take_due(Instant::now(), SAVE_EVERY) {
            self.write_now();
        }
    }

    fn find(&mut self, id: u32) -> Option<&mut Note> {
        self.list.iter_mut().find(|n| n.id == id)
    }

    /// Tells the sender a live notification closed; it stays in the history.
    fn close(&mut self, id: u32, why: Closed) {
        let Some(n) = self.list.iter_mut().find(|n| n.id == id && n.live) else { return };
        n.live = false;
        if let Some(bus) = &self.bus {
            bus.closed(id, why);
        }
    }

    /// When the toast runs out (a deadline of the state loop).
    pub(crate) fn wake_at(&self) -> Option<Instant> {
        [self.toast.as_ref().and_then(|t| t.until), self.pending.due_at(SAVE_EVERY)].into_iter().flatten().min()
    }

    fn toast_note(&self) -> Option<&Note> {
        let t = self.toast.as_ref().filter(|t| t.until.map_or(true, |u| Instant::now() < u))?;
        self.list.iter().find(|n| n.id == t.id)
    }
}

/// How long a toast stays: critical ones until handled, others by urgency or the sender's timeout.
fn toast_ttl(n: &Incoming) -> Option<Duration> {
    match n.urgency {
        Urgency::Critical => None,
        _ if n.expire_ms > 0 => Some(Duration::from_millis(n.expire_ms as u64).clamp(TOAST_MIN, TOAST_MAX)),
        Urgency::Low => Some(TOAST_LOW),
        Urgency::Normal => Some(TOAST_NORMAL),
    }
}

/// Is it held back? Critical ones never are; the rest wait during do not disturb or a fullscreen window.
pub(crate) fn held(urgency: Urgency, dnd: bool, fullscreen: bool) -> bool {
    urgency != Urgency::Critical && (dnd || fullscreen)
}

/// What the bar's bell shows.
#[derive(Clone, PartialEq, Debug, Default)]
pub(crate) struct BellView {
    pub unread: usize,
    /// An unread critical notification (the dot turns red).
    pub critical: bool,
    pub dnd: bool,
    pub held: usize,
    /// A focus session runs (its key ends it); otherwise the key starts one of `focus_min` minutes.
    pub focus: bool,
    pub focus_min: u32,
    pub groups: Vec<BellGroup>,
}

#[derive(Clone, PartialEq, Debug)]
pub(crate) struct BellGroup {
    pub app: String,
    pub icon: Option<PathBuf>,
    pub rows: Vec<BellRow>,
}

#[derive(Clone, PartialEq, Debug)]
pub(crate) struct BellRow {
    pub id: u32,
    pub summary: String,
    pub body: String,
    /// "14:05" today, "02.12" before.
    pub at: String,
    pub unread: bool,
    pub critical: bool,
    /// Clicking the row runs the sender's default action.
    pub default: bool,
    pub keys: Vec<(String, String)>,
}

/// The history grouped by app: the group with the newest notification first, newest first inside.
pub(crate) fn group(list: &[Note], now: chrono::DateTime<chrono::Local>) -> Vec<BellGroup> {
    use chrono::TimeZone;
    let mut groups: Vec<BellGroup> = Vec::new();
    for n in list.iter().rev() {
        let at = chrono::Local.timestamp_opt(n.at as i64, 0).single().unwrap_or(now);
        let row = BellRow {
            id: n.id,
            summary: n.summary.clone(),
            body: n.body.clone(),
            at: if at.date_naive() == now.date_naive() { at.format("%H:%M").to_string() } else { at.format("%d.%m").to_string() },
            unread: !n.read,
            critical: n.urgency == Urgency::Critical,
            default: n.default_action(),
            keys: n.keys(),
        };
        match groups.iter_mut().find(|g| g.app == n.app) {
            Some(g) => g.rows.push(row),
            None => groups.push(BellGroup { app: n.app.clone(), icon: n.icon.clone(), rows: vec![row] }),
        }
    }
    groups
}

/// The prompt that asks the agent for a digest of the given notifications.
fn digest_prompt(notes: &[&Note]) -> String {
    let lines: Vec<String> = notes
        .iter()
        .map(|n| {
            let app = if n.app.is_empty() { "unknown app" } else { n.app.as_str() };
            let body = if n.body.is_empty() { String::new() } else { format!(" body {}", crate::fence::quote(&n.body)) };
            let at = chrono::TimeZone::timestamp_opt(&chrono::Local, n.at as i64, 0).single().map_or(String::new(), |t| t.format("%H:%M").to_string());
            format!("- {at} app {} title {}{body}", crate::fence::quote(app), crate::fence::quote(&n.summary))
        })
        .collect();
    format!(
        "[OS notifications] These notifications were held while I was busy. Give me a short digest in {}: what \
         needs me, what can wait, what is noise. One or two sentences; no tiles unless something needs a follow-up.\n{}",
        i18n::lang_name(),
        crate::fence::block("notifications", &lines)
    )
}

impl Shell {
    /// Drains the daemon's events and hides a toast that ran out. True when something visible changed.
    pub(crate) fn tick_notices(&mut self) -> bool {
        let mut events = Vec::new();
        if let Some(bus) = &self.notices.bus {
            while let Ok(e) = bus.rx.try_recv() {
                events.push(e);
            }
        }
        self.notices.flush_due();
        let mut changed = !events.is_empty();
        for e in events {
            match e {
                Event::Notify(n) => self.on_notification(n),
                Event::Close(id) => {
                    self.notices.close(id, Closed::ByCall);
                    self.notices.list.retain(|n| n.id != id);
                    if self.notices.toast.as_ref().map_or(false, |t| t.id == id) {
                        self.notices.toast = None;
                    }
                    self.notices.save();
                }
            }
        }
        // A toast that ran out: the sender hears "expired" unless it waits for an action.
        if let Some(t) = self.notices.toast.as_ref().filter(|t| t.until.map_or(false, |u| Instant::now() >= u)) {
            let id = t.id;
            self.notices.toast = None;
            if self.notices.list.iter().any(|n| n.id == id && n.actions.is_empty()) {
                self.notices.close(id, Closed::Expired);
            }
            changed = true;
        }
        changed
    }

    pub(crate) fn on_notification(&mut self, n: Incoming) {
        // Under the ambient face nobody reads a toast: it waits like during do not disturb (away.rs counts it).
        // A focus session is do not disturb too (focus.rs).
        let held = held(n.urgency, self.notices.dnd || self.ambient.want || self.away.saver_up() || self.focus_session.holds(), self.running.fullscreen());
        log::info!("[notify] {} \"{}\" urgency {:?}{}", n.app, n.summary, n.urgency, if held { ", held" } else { "" });
        let ttl = toast_ttl(&n);
        let (id, urgency) = (n.id, n.urgency);
        crate::timeline::notice(&n.app, &n.summary);
        self.keep_note(Note::from_incoming(n, held));
        // A critical toast on screen is not pushed away by a lesser one (that one waits in the history).
        let critical_up = self.notices.toast_note().map_or(false, |t| t.urgency == Urgency::Critical && t.id != id);
        if held || (critical_up && urgency != Urgency::Critical) {
            return;
        }
        self.notices.toast = Some(Toast { id, until: ttl.map(|d| Instant::now() + d) });
        if urgency != Urgency::Low {
            self.fx(Fx::Notify, None);
        }
    }

    /// Files a note in the history (newest last, at most KEPT); one with the same id gives way.
    fn keep_note(&mut self, note: Note) {
        self.notices.list.retain(|x| x.id != note.id);
        self.notices.list.push(note);
        let excess = self.notices.list.len().saturating_sub(KEPT);
        self.notices.list.drain(..excess);
        self.notices.save();
    }

    /// One of the shell's own lines in the history only: no toast, no sound (the bell counts it).
    pub(crate) fn file_quiet(&mut self, summary: String) {
        let id = next_id(self.notices.list.iter().map(|n| n.id), OWN_IDS);
        let n = Incoming { id, app: i18n::t("agent_app").to_string(), icon: None, summary, body: String::new(), actions: Vec::new(), urgency: Urgency::Low, expire_ms: -1 };
        log::info!("[notify] filed quietly: {}", n.summary);
        let mut note = Note::from_incoming(n, false);
        note.live = false;
        self.keep_note(note);
    }

    /// `/notify {"title"?, "text", "level", "app"?}` from os-mcp: the agent's own notification, filed like any
    /// other (an automation names itself as the app, rules.rs).
    pub(crate) fn agent_notice(&mut self, arg: &str) {
        let v: Value = serde_json::from_str(arg.trim()).unwrap_or_else(|_| json!({ "text": arg.trim() }));
        let text = v["text"].as_str().unwrap_or("").trim().to_string();
        if text.is_empty() {
            return;
        }
        if v["kind"].as_str() == Some("copied") {
            self.show_caption(i18n::t("copied"), &text, false, 4.0);
            return;
        }
        let urgency = match v["level"].as_str() {
            Some("quiet") => Urgency::Low,
            Some("urgent") => Urgency::Critical,
            _ => Urgency::Normal,
        };
        let title = v["title"].as_str().map(str::trim).filter(|t| !t.is_empty());
        let id = next_id(self.notices.list.iter().map(|n| n.id), OWN_IDS);
        let (summary, body) = match title {
            Some(t) => (t.to_string(), text),
            None => (text, String::new()),
        };
        let app = v["app"].as_str().filter(|a| !a.trim().is_empty()).unwrap_or(i18n::t("agent_app")).to_string();
        self.on_notification(Incoming { id, app, icon: None, summary, body, actions: Vec::new(), urgency, expire_ms: -1 });
    }

    /// Runs a notification's action (the sender is told), which also closes it.
    pub(crate) fn note_action(&mut self, id: u32, key: &str) {
        if self.reminder_action(id, key) {
            return;
        }
        let live = self.notices.list.iter().any(|n| n.id == id && n.live);
        if live {
            if let Some(bus) = &self.notices.bus {
                bus.action(id, key);
            }
            self.notices.close(id, Closed::Dismissed);
        }
        if let Some(n) = self.notices.find(id) {
            n.read = true;
        }
        if self.notices.toast.as_ref().map_or(false, |t| t.id == id) {
            self.notices.toast = None;
        }
        self.notices.save();
        self.fx(Fx::MenuSelect, None);
    }

    /// COPY CODE on a toast: the code from the notification goes to the clipboard and the toast leaves.
    fn copy_note_code(&mut self, id: u32, code: &str) {
        apps::spawn(&format!("wl-copy -- {}", crate::launcher::quote(code)));
        self.dismiss_toast(id);
        self.fx(Fx::MenuSelect, None);
        self.show_caption(i18n::t("copied"), "", false, 1.5);
    }

    /// Hides the toast; the notification stays in the history.
    fn dismiss_toast(&mut self, id: u32) {
        self.notices.toast = None;
        self.notices.close(id, Closed::Dismissed);
        if let Some(n) = self.notices.find(id) {
            n.read = true;
        }
        self.notices.save();
    }

    /// A notification was seen in the Queue: read, and its toast leaves.
    pub(crate) fn note_read(&mut self, id: u32) {
        if let Some(n) = self.notices.find(id) {
            n.read = true;
        }
        if self.notices.toast.as_ref().map_or(false, |t| t.id == id) {
            self.notices.toast = None;
        }
        self.notices.save();
    }

    /// ✓ on a notification's ticket: its first action (else its default one) runs while the sender
    /// listens; otherwise it is only read.
    pub(crate) fn note_accept(&mut self, id: u32) {
        let action = self.notices.list.iter().find(|n| n.id == id && n.live).and_then(|n| {
            n.actions.iter().find(|(k, l)| k != "default" && !l.is_empty()).or_else(|| n.actions.iter().find(|(k, _)| k == "default")).map(|(k, _)| k.clone())
        });
        match action {
            Some(key) => self.note_action(id, &key),
            None => self.note_read(id),
        }
    }

    /// Removes one notification from the history.
    pub(crate) fn note_remove(&mut self, id: u32) {
        self.notices.close(id, Closed::Dismissed);
        self.notices.list.retain(|n| n.id != id);
        if self.notices.toast.as_ref().map_or(false, |t| t.id == id) {
            self.notices.toast = None;
        }
        self.notices.save();
    }

    pub(crate) fn notes_clear(&mut self) {
        let ids: Vec<u32> = self.notices.list.iter().map(|n| n.id).collect();
        for id in ids {
            self.notices.close(id, Closed::Dismissed);
        }
        self.notices.list.clear();
        self.notices.toast = None;
        self.notices.save();
    }

    /// Everything in the history has been seen (the bell's dropdown closed).
    pub(crate) fn notes_read(&mut self) {
        if self.notices.list.iter().any(|n| !n.read) {
            self.notices.list.iter_mut().for_each(|n| n.read = true);
            self.notices.save();
        }
    }

    pub(crate) fn set_dnd(&mut self, on: bool) {
        self.notices.dnd = on;
        self.notices.save();
    }

    /// `/notify-dnd on|off|toggle`.
    pub(crate) fn dnd_command(&mut self, arg: &str) {
        let on = match arg.trim() {
            "on" => true,
            "off" => false,
            _ => !self.notices.dnd,
        };
        self.set_dnd(on);
    }

    /// The held notifications (or, with none held, the unread ones) go to the agent for a digest.
    pub(crate) fn notes_digest(&mut self) {
        let any_held = self.notices.list.iter().any(|n| n.held);
        let picked: Vec<&Note> = self.notices.list.iter().filter(|n| if any_held { n.held } else { !n.read }).collect();
        if picked.is_empty() {
            return;
        }
        let prompt = digest_prompt(&picked);
        for n in self.notices.list.iter_mut() {
            n.held = false;
            n.read = true;
        }
        self.notices.save();
        self.user_prompt(prompt);
    }

    pub(crate) fn bell_view(&self) -> BellView {
        let list = &self.notices.list;
        BellView {
            unread: list.iter().filter(|n| !n.read).count(),
            critical: list.iter().any(|n| !n.read && n.urgency == Urgency::Critical),
            dnd: self.notices.dnd,
            held: list.iter().filter(|n| n.held).count(),
            focus: self.focus_session.holds(),
            focus_min: self.focus_session.default_minutes(),
            groups: group(list, chrono::Local::now()),
        }
    }

    pub(crate) fn note_toast_target(&self) -> Option<Target> {
        // The open Queue lists it as a ticket.
        if self.island.queue.open {
            return None;
        }
        let n = self.notices.toast_note()?;
        let keys = n.keys().len().min(TOAST_ACTIONS) as f32 * 90.0;
        Some(Target::new(TOAST_W + keys, crate::capture::TOAST_H, style::RADIUS))
    }

    pub(crate) fn note_toast_wake(&self) -> Option<Instant> {
        self.notices.toast.as_ref().and_then(|t| t.until)
    }

    /// The toast: the app's icon, its name, the summary and body, the action keys and a close key.
    pub(crate) fn render_note_toast(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(n) = self.notices.toast_note() else { return div().into_any_element() };
        let id = n.id;
        let critical = n.urgency == Urgency::Critical;
        let fallback = || div().size_full().flex().items_center().justify_center().child(icon(Icon::Bell, 16.0, style::muted())).into_any_element();
        let app_icon = match &n.icon {
            Some(p) => img(p.clone()).size_full().with_fallback(fallback).into_any_element(),
            None => fallback(),
        };
        let app = if n.app.is_empty() { i18n::t("notif_system").to_string() } else { i18n::Sentence::sentence(n.app.as_str()) };
        let pill = |i: usize, label: String| {
            div()
                .id(("note-key", i))
                .flex_none()
                .h(px(26.0))
                .px(px(10.0))
                .flex()
                .items_center()
                .rounded(px(8.0))
                .bg(style::key())
                .border_1()
                .border_color(style::edge())
                .cursor_pointer()
                .hover(|s| s.border_color(style::edge_lit()))
                .font_family(style::mono())
                .text_size(px(10.0))
                .text_color(style::text())
                .child(crate::topbar::short(&i18n::Sentence::sentence(label.as_str()), 14))
        };
        let small = |i: usize, label: String, key: String| {
            pill(i, label).on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _e, _w, cx| {
                    this.note_action(id, &key);
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
        };
        let keys = n.keys().into_iter().take(TOAST_ACTIONS).enumerate().map(|(i, (k, l))| small(i, l, k));
        // A one-time code in the text gets its own key, first.
        let code = n.live.then(|| sense::otp_code(&n.summary, &n.body)).flatten();
        let copy_key = code.map(|code| {
            pill(TOAST_ACTIONS, i18n::t("sense.action.copy_code").to_string()).on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _e, _w, cx| {
                    this.copy_note_code(id, &code);
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
        });
        let default = n.default_action();
        div()
            .id("note-toast")
            .size_full()
            .px(px(12.0))
            .flex()
            .items_center()
            .gap(px(12.0))
            .when(default, |d| d.cursor_pointer())
            .on_hover(cx.listener(move |this, hovered: &bool, _w, cx| {
                if let Some(t) = this.notices.toast.as_mut().filter(|t| t.id == id && !critical) {
                    t.until = if *hovered { None } else { Some(Instant::now() + TOAST_LINGER) };
                    cx.notify();
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _e, _w, cx| {
                    if default {
                        this.note_action(id, "default");
                    }
                    cx.notify();
                }),
            )
            .child(div().flex_none().size(px(32.0)).rounded(px(8.0)).overflow_hidden().child(app_icon))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(3.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            // red: NEEDS-YOU (a critical notification)
                            .when(critical, |d| d.child(div().size(px(6.0)).rounded_full().bg(style::red())))
                            .child(div().font_family(style::mono()).text_size(px(10.0)).text_color(style::muted()).child(app)),
                    )
                    .child(div().truncate().font_family(style::sans()).text_size(px(13.0)).text_color(style::text()).child(n.summary.clone()))
                    .when(!n.body.is_empty(), |d| d.child(div().truncate().font_family(style::sans()).text_size(px(11.0)).text_color(style::faint()).child(n.body.clone()))),
            )
            .child(div().flex_none().flex().items_center().gap(px(6.0)).children(copy_key).children(keys))
            .child(
                div()
                    .id("note-close")
                    .flex_none()
                    .size(px(26.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(8.0))
                    .cursor_pointer()
                    .hover(|s| s.bg(style::key_hover()))
                    .tooltip(tip(i18n::t("close")))
                    .child(icon(Icon::Close, 14.0, style::muted()))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _e, _w, cx| {
                            this.dismiss_toast(id);
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    ),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn note(id: u32, app: &str, at: u64, urgency: Urgency) -> Note {
        Note { id, app: app.into(), icon: None, summary: format!("s{id}"), body: String::new(), actions: Vec::new(), urgency, at, read: false, held: false, live: true }
    }

    #[test]
    fn own_and_reminder_ids_never_meet() {
        // A reminder's id does not pull the next agent notice into the reminder range, nor the reverse.
        let ids = [3, OWN_IDS + 4, REMINDER_IDS + 9];
        assert_eq!(next_id(ids.into_iter(), OWN_IDS), OWN_IDS + 5);
        assert_eq!(next_id(ids.into_iter(), REMINDER_IDS), REMINDER_IDS + 10);
        assert_eq!(next_id([7].into_iter(), OWN_IDS), OWN_IDS + 1);
        assert_eq!(next_id([7].into_iter(), REMINDER_IDS), REMINDER_IDS + 1);
        // A range that ran out starts again.
        assert_eq!(next_id([REMINDER_IDS - 1].into_iter(), OWN_IDS), OWN_IDS + 1);
        assert_eq!(next_id([u32::MAX].into_iter(), REMINDER_IDS), REMINDER_IDS + 1);
    }

    #[test]
    fn triage_holds_all_but_critical() {
        assert!(!held(Urgency::Normal, false, false));
        assert!(held(Urgency::Normal, true, false));
        assert!(held(Urgency::Low, false, true));
        assert!(!held(Urgency::Critical, true, true));
    }

    #[test]
    fn history_groups_by_app_newest_first() {
        let now = chrono::Local.with_ymd_and_hms(2026, 12, 3, 15, 0, 0).unwrap();
        let t = |h: u32| chrono::Local.with_ymd_and_hms(2026, 12, 3, h, 0, 0).unwrap().timestamp() as u64;
        let yesterday = chrono::Local.with_ymd_and_hms(2026, 12, 2, 9, 30, 0).unwrap().timestamp() as u64;
        let list = vec![note(1, "mail", yesterday, Urgency::Normal), note(2, "chat", t(10), Urgency::Low), note(3, "mail", t(14), Urgency::Critical)];
        let g = group(&list, now);
        assert_eq!(g.iter().map(|g| g.app.as_str()).collect::<Vec<_>>(), ["mail", "chat"]);
        assert_eq!(g[0].rows.iter().map(|r| r.id).collect::<Vec<_>>(), [3, 1]);
        assert_eq!(g[0].rows[0].at, "14:00");
        assert_eq!(g[0].rows[1].at, "02.12");
        assert!(g[0].rows[0].critical);
    }

    #[test]
    fn saved_notes_lose_their_actions() {
        let mut n = note(7, "x", 5, Urgency::Normal);
        n.actions = vec![("default".into(), String::new()), ("reply".into(), "Reply".into())];
        assert!(n.default_action());
        assert_eq!(n.keys(), vec![("reply".to_string(), "Reply".to_string())]);
        let back = Note::from_json(&n.to_json()).unwrap();
        assert!(!back.live && back.keys().is_empty() && !back.default_action());
        assert_eq!(back.summary, "s7");
    }

    #[test]
    fn toast_times() {
        let inc = |urgency, expire_ms| Incoming { id: 1, app: String::new(), icon: None, summary: String::new(), body: String::new(), actions: Vec::new(), urgency, expire_ms };
        assert_eq!(toast_ttl(&inc(Urgency::Critical, 2000)), None);
        assert_eq!(toast_ttl(&inc(Urgency::Normal, -1)), Some(TOAST_NORMAL));
        assert_eq!(toast_ttl(&inc(Urgency::Normal, 100)), Some(TOAST_MIN));
        assert_eq!(toast_ttl(&inc(Urgency::Low, 0)), Some(TOAST_LOW));
    }
}
