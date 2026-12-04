//! Reminder delivery. os-mcp's `remind` writes ~/.local/state/os-shell/reminders.json, a list of
//! {id, at (unix s), text}, and sends /reminders-reload. One thread owns the file: it sleeps until the
//! next `at` (no polling), wakes early on a reload or a snooze, and hands what came due to the UI thread,
//! which files a notification (SNOOZE 10 MIN and DONE keys), a short Island activity and a ledger line.
//! Fired reminders leave the file at once (temp file + rename). Reminders that came due while the shell
//! was down fire once at start when they are less than 12 hours late; older ones only enter the
//! notification history as missed.
use crate::notifyd::{Incoming, Urgency};
use crate::{i18n, Shell};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::time::Duration;

/// A reminder this late or less still fires; a later one is only filed as missed.
const CATCH_UP_S: u64 = 12 * 3600;
const SNOOZE_S: u64 = 10 * 60;
/// Longest sleep: the wall clock may have jumped (suspend), so the thread looks again now and then.
const MAX_SLEEP: Duration = Duration::from_secs(10 * 60);

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Reminder {
    pub id: String,
    pub at: u64,
    pub text: String,
}

impl Reminder {
    fn from_json(v: &Value) -> Option<Self> {
        let text = v["text"].as_str()?.trim();
        if text.is_empty() {
            return None;
        }
        Some(Reminder { id: v["id"].as_str()?.to_string(), at: v["at"].as_u64()?, text: text.to_string() })
    }

    fn to_json(&self) -> Value {
        json!({ "id": self.id, "at": self.at, "text": self.text })
    }
}

fn path() -> PathBuf {
    crate::session_file().with_file_name("reminders.json")
}

fn load(path: &Path) -> Vec<Reminder> {
    let Ok(text) = std::fs::read_to_string(path) else { return Vec::new() };
    let Ok(Value::Array(list)) = serde_json::from_str::<Value>(&text) else { return Vec::new() };
    list.iter().filter_map(Reminder::from_json).collect()
}

/// Writes the list sorted by time, through a temp file and a rename.
/// The reminders still waiting (the ambient face and the lock screen show the next one, away.rs).
pub(crate) fn upcoming() -> Vec<Reminder> {
    load(&path())
}

fn save(path: &Path, list: &[Reminder]) -> std::io::Result<()> {
    let mut sorted = list.to_vec();
    sorted.sort_by_key(|r| r.at);
    let body = serde_json::to_string_pretty(&Value::Array(sorted.iter().map(Reminder::to_json).collect()))?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, body)?;
    std::fs::rename(&tmp, path)
}

/// What a look at the list at `now` finds.
#[derive(Debug, PartialEq)]
struct Due {
    fire: Vec<Reminder>,
    missed: Vec<Reminder>,
    rest: Vec<Reminder>,
}

fn split(list: Vec<Reminder>, now: u64) -> Due {
    let mut due = Due { fire: Vec::new(), missed: Vec::new(), rest: Vec::new() };
    for r in list {
        match now.checked_sub(r.at) {
            None => due.rest.push(r),
            Some(late) if late <= CATCH_UP_S => due.fire.push(r),
            Some(_) => due.missed.push(r),
        }
    }
    due.fire.sort_by_key(|r| r.at);
    due.missed.sort_by_key(|r| r.at);
    due
}

fn next_due(rest: &[Reminder]) -> Option<u64> {
    rest.iter().map(|r| r.at).min()
}

fn snoozed(r: &Reminder, now: u64) -> Reminder {
    Reminder { at: now + SNOOZE_S, ..r.clone() }
}

/// Takes what is due out of the file (re-read just now, so a reminder os-mcp added meanwhile stays).
fn take_due(path: &Path, now: u64) -> (Due, Option<u64>) {
    let mut due = split(load(path), now);
    if !due.fire.is_empty() || !due.missed.is_empty() {
        if let Err(e) = save(path, &due.rest) {
            log::warn!("[reminders] could not rewrite the list: {e}");
        }
    }
    let next = next_due(&due.rest);
    due.rest.clear();
    (due, next)
}

enum Input {
    Reload,
    Snooze(Reminder),
}

/// What the thread hands to the UI thread.
struct Fired {
    fire: Vec<Reminder>,
    missed: Vec<Reminder>,
}

fn run(path: PathBuf, rx: Receiver<Input>, ui: Sender<Fired>) {
    loop {
        let (due, next) = take_due(&path, crate::keep::now_secs());
        if !(due.fire.is_empty() && due.missed.is_empty()) && ui.send(Fired { fire: due.fire, missed: due.missed }).is_err() {
            return;
        }
        let input = match next {
            Some(at) => match rx.recv_timeout(Duration::from_secs(at.saturating_sub(crate::keep::now_secs())).min(MAX_SLEEP)) {
                Ok(i) => Some(i),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => return,
            },
            None => match rx.recv() {
                Ok(i) => Some(i),
                Err(_) => return,
            },
        };
        if let Some(Input::Snooze(r)) = input {
            let mut list = load(&path);
            list.retain(|x| x.id != r.id);
            list.push(snoozed(&r, crate::keep::now_secs()));
            if let Err(e) = save(&path, &list) {
                log::warn!("[reminders] could not snooze: {e}");
            }
        }
    }
}

pub(crate) struct Reminders {
    tx: Sender<Input>,
    rx: Receiver<Fired>,
    /// Notification id -> the reminder it shows (its keys snooze it).
    notes: HashMap<u32, Reminder>,
}

impl Shell {
    pub(crate) fn start_reminders(&mut self) {
        let (tx, in_rx) = channel();
        let (ui_tx, rx) = channel();
        let file = path();
        let spawned = std::thread::Builder::new().name("reminders".into()).spawn(move || run(file, in_rx, ui_tx));
        match spawned {
            Ok(_) => self.reminders = Some(Reminders { tx, rx, notes: HashMap::new() }),
            Err(e) => log::warn!("[reminders] no thread: {e}"),
        }
    }

    /// `/reminders-reload`: os-mcp changed the list.
    pub(crate) fn reminders_reload(&mut self) {
        if let Some(r) = &self.reminders {
            let _ = r.tx.send(Input::Reload);
        }
    }

    /// Files what the thread found due. True when something visible changed.
    pub(crate) fn tick_reminders(&mut self) -> bool {
        let mut batches = Vec::new();
        if let Some(r) = &self.reminders {
            while let Ok(f) = r.rx.try_recv() {
                batches.push(f);
            }
        }
        let changed = !batches.is_empty();
        for f in batches {
            for r in f.missed {
                self.file_quiet(i18n::tf("reminder_missed", &r.text));
            }
            for r in f.fire {
                self.deliver_reminder(r);
            }
        }
        changed
    }

    fn deliver_reminder(&mut self, r: Reminder) {
        let id = self.notices.list.iter().map(|n| n.id).max().unwrap_or(0).max(1 << 30) + 1;
        let title = i18n::t("act_reminder");
        let actions = vec![("snooze".to_string(), i18n::t("reminder_snooze").to_string()), ("done".to_string(), i18n::t("done").to_string())];
        self.on_notification(Incoming { id, app: title.to_string(), icon: None, summary: title.to_string(), body: r.text.clone(), actions, urgency: Urgency::Normal, expire_ms: 0 });
        let activity = json!({ "id": format!("reminder-{}", r.id), "kind": "custom", "title": r.text, "glyph": "bell", "progress": 1.0 });
        self.activity_command(&activity.to_string());
        self.ledger_reminder(format!("reminder-{}-{}", r.id, r.at), r.text.clone());
        if let Some(state) = &mut self.reminders {
            state.notes.insert(id, r);
        }
    }

    /// A key on a reminder's notification: SNOOZE 10 MIN puts it back in the list, DONE lets it go.
    /// False when the notification is not a reminder's.
    pub(crate) fn reminder_action(&mut self, id: u32, key: &str) -> bool {
        let Some(r) = self.reminders.as_mut().and_then(|s| s.notes.remove(&id)) else { return false };
        if key == "snooze" {
            if let Some(s) = &self.reminders {
                let _ = s.tx.send(Input::Snooze(r));
            }
        }
        self.note_remove(id);
        self.fx(crate::fx::Fx::MenuSelect, None);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(id: &str, at: u64) -> Reminder {
        Reminder { id: id.into(), at, text: format!("text {id}") }
    }

    #[test]
    fn next_due_is_the_earliest() {
        assert_eq!(next_due(&[r("a", 300), r("b", 100), r("c", 200)]), Some(100));
        assert_eq!(next_due(&[]), None);
    }

    #[test]
    fn due_ones_fire_future_ones_wait() {
        let due = split(vec![r("late", 5000), r("now", 1000), r("soon", 1001)], 1000);
        assert_eq!(due.fire, vec![r("now", 1000)]);
        assert_eq!(due.rest, vec![r("late", 5000), r("soon", 1001)]);
        assert!(due.missed.is_empty());
    }

    #[test]
    fn catch_up_fires_within_twelve_hours_and_misses_older() {
        let now = 100_000;
        let due = split(vec![r("old", now - CATCH_UP_S - 1), r("edge", now - CATCH_UP_S), r("recent", now - 60)], now);
        assert_eq!(due.fire, vec![r("edge", now - CATCH_UP_S), r("recent", now - 60)]);
        assert_eq!(due.missed, vec![r("old", now - CATCH_UP_S - 1)]);
        assert!(due.rest.is_empty());
    }

    #[test]
    fn snooze_moves_at_ten_minutes_ahead() {
        let s = snoozed(&r("a", 10), 1000);
        assert_eq!((s.id.as_str(), s.at, s.text.as_str()), ("a", 1600, "text a"));
    }

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("os-shell-reminders-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir.join("reminders.json")
    }

    #[test]
    fn file_round_trip_keeps_the_format_and_leaves_no_temp() {
        let p = temp("trip");
        save(&p, &[r("b", 200), r("a", 100)]).unwrap();
        let raw: Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
        assert_eq!(raw, json!([{ "id": "a", "at": 100, "text": "text a" }, { "id": "b", "at": 200, "text": "text b" }]));
        assert_eq!(load(&p), vec![r("a", 100), r("b", 200)]);
        assert!(!p.with_extension("json.tmp").exists());
        std::fs::remove_dir_all(p.parent().unwrap()).unwrap();
    }

    #[test]
    fn take_due_rewrites_the_file_without_fired_ones() {
        let p = temp("take");
        save(&p, &[r("fired", 100), r("later", 900)]).unwrap();
        let (due, next) = take_due(&p, 500);
        assert_eq!(due.fire, vec![r("fired", 100)]);
        assert_eq!(next, Some(900));
        assert_eq!(load(&p), vec![r("later", 900)]);
        std::fs::remove_dir_all(p.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_missing_or_broken_file_is_an_empty_list() {
        let p = temp("broken");
        assert!(load(&p).is_empty());
        std::fs::write(&p, "not json").unwrap();
        assert!(load(&p).is_empty());
        std::fs::remove_dir_all(p.parent().unwrap()).unwrap();
    }
}
