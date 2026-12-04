//! Reminder delivery. os-mcp's `remind` writes ~/.local/state/os-shell/reminders.json, a list of
//! {id, at (unix s), text}, and sends /reminders-reload. A thread here sleeps until the next `at` (no
//! polling), wakes early on a reload or a snooze, and hands what came due to the UI thread, which files a
//! notification (SNOOZE 10 MIN and DONE keys), a short Island activity and a ledger line. Both sides
//! change the file only under the flock on reminders.lock beside it, re-reading it under the lock; a file
//! that is not a JSON list is never written over (a notice says so). Fired reminders leave the file at
//! once (temp file + rename) and fire once. Reminders that came due while the shell
//! was down fire once at start when they are less than 12 hours late; older ones only enter the
//! notification history as missed.
use crate::notifyd::{Incoming, Urgency};
use crate::{i18n, Shell};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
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

/// os-mcp takes the same lock (reminders.lock beside the list) around its own read-modify-writes.
fn lock(path: &Path) -> Result<os_collections::FileLock, String> {
    os_collections::FileLock::take(&path.with_extension("lock"))
}

/// The list as written: every entry, also one this side cannot read (it is kept, never dropped). A
/// missing or empty file is an empty list; a broken one is an error, and nothing may write over it.
fn load(path: &Path) -> Result<Vec<Value>, String> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    if text.trim().is_empty() {
        return Ok(Vec::new());
    }
    match serde_json::from_str::<Value>(&text) {
        Ok(Value::Array(list)) => Ok(list),
        _ => Err(format!("{} is not a JSON list", path.display())),
    }
}

/// The reminders still waiting (the ambient face and the lock screen show the next one, away.rs).
pub(crate) fn upcoming() -> Vec<Reminder> {
    load(&path()).unwrap_or_default().iter().filter_map(Reminder::from_json).collect()
}

/// Writes the list sorted by time, through a temp file and a rename.
fn save(path: &Path, list: &[Value]) -> Result<(), String> {
    let mut sorted = list.to_vec();
    sorted.sort_by_key(|v| v["at"].as_u64().unwrap_or(0));
    let body = serde_json::to_string_pretty(&Value::Array(sorted)).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, body).and_then(|_| std::fs::rename(&tmp, path)).map_err(|e| format!("{}: {e}", path.display()))
}

/// What a look at the list at `now` finds.
#[derive(Debug, PartialEq)]
struct Due {
    fire: Vec<Reminder>,
    missed: Vec<Reminder>,
    /// Everything that stays in the file: the reminders still ahead, and entries this side cannot read.
    rest: Vec<Value>,
}

/// Sorts the list out; reminders in `fired` (already shown, the file not rewritten since) are dropped.
fn split(list: Vec<Value>, now: u64, fired: &HashSet<String>) -> Due {
    let mut due = Due { fire: Vec::new(), missed: Vec::new(), rest: Vec::new() };
    for v in list {
        let Some(r) = Reminder::from_json(&v) else {
            due.rest.push(v);
            continue;
        };
        if fired.contains(&r.id) {
            continue;
        }
        match now.checked_sub(r.at) {
            None => due.rest.push(v),
            Some(late) if late <= CATCH_UP_S => due.fire.push(r),
            Some(_) => due.missed.push(r),
        }
    }
    due.fire.sort_by_key(|r| r.at);
    due.missed.sort_by_key(|r| r.at);
    due
}

fn next_due(rest: &[Value]) -> Option<u64> {
    rest.iter().filter_map(Reminder::from_json).map(|r| r.at).min()
}

fn snoozed(r: &Reminder, now: u64) -> Reminder {
    Reminder { at: now + SNOOZE_S, ..r.clone() }
}

/// Takes what is due out of the file, under the lock (so a reminder os-mcp adds or cancels meanwhile is
/// neither lost nor brought back). What it takes is remembered in `fired` until a rewrite without it
/// succeeds, so a reminder fires once even when the file cannot be written. A broken file is left as
/// it is: Err, and nothing fires.
fn take_due(path: &Path, now: u64, fired: &mut HashSet<String>) -> Result<(Due, Option<u64>), String> {
    let _lock = lock(path)?;
    let mut due = split(load(path)?, now, fired);
    let next = next_due(&due.rest);
    let taken = due.fire.iter().chain(&due.missed).map(|r| r.id.clone());
    if due.fire.is_empty() && due.missed.is_empty() && fired.is_empty() {
        return Ok((due, next));
    }
    fired.extend(taken);
    match save(path, &due.rest) {
        Ok(()) => fired.clear(),
        Err(e) => log::warn!("[reminders] could not rewrite the list: {e}"),
    }
    due.rest.clear();
    Ok((due, next))
}

/// SNOOZE 10 MIN: the reminder goes back in the list, under the lock and into the list as it is now.
fn snooze(path: &Path, r: &Reminder, now: u64, fired: &mut HashSet<String>) -> Result<(), String> {
    let _lock = lock(path)?;
    let mut list = load(path)?;
    list.retain(|v| v["id"].as_str() != Some(r.id.as_str()));
    list.push(snoozed(r, now).to_json());
    save(path, &list)?;
    fired.remove(&r.id);
    Ok(())
}

enum Input {
    Reload,
    Snooze(Reminder),
}

/// What the thread hands to the UI thread.
#[derive(Default)]
struct Fired {
    fire: Vec<Reminder>,
    missed: Vec<Reminder>,
    /// The list could not be read or written (it is left as it is): why.
    broken: Option<String>,
}

fn run(path: PathBuf, rx: Receiver<Input>, ui: crate::wake::Sender<Fired>) {
    let mut fired = HashSet::new();
    // The last trouble told, so a broken file is reported once, not on every look.
    let mut told: Option<String> = None;
    loop {
        let (out, next) = match take_due(&path, crate::keep::now_secs(), &mut fired) {
            Ok((due, next)) => {
                told = None;
                (Fired { fire: due.fire, missed: due.missed, broken: None }, next)
            }
            Err(e) => {
                let broken = (told.as_ref() != Some(&e)).then(|| e.clone());
                told = Some(e);
                (Fired { broken, ..Fired::default() }, None)
            }
        };
        if !(out.fire.is_empty() && out.missed.is_empty() && out.broken.is_none()) && ui.send(out).is_err() {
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
            if let Err(e) = snooze(&path, &r, crate::keep::now_secs(), &mut fired) {
                log::warn!("[reminders] could not snooze: {e}");
                if ui.send(Fired { broken: Some(e), ..Fired::default() }).is_err() {
                    return;
                }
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
        let (ui_tx, rx) = crate::wake::channel();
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
            if let Some(why) = f.broken {
                log::warn!("[reminders] {why}");
                self.file_quiet(i18n::t("reminders_broken").to_string());
            }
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
        // Reminders have their own id range, so an agent notice never lands on a reminder's keys.
        let taken = self.notices.list.iter().map(|n| n.id).chain(self.reminders.iter().flat_map(|s| s.notes.keys().copied()));
        let id = crate::notices::next_id(taken, crate::notices::REMINDER_IDS);
        let title = i18n::t("act_reminder");
        let actions = vec![("snooze".to_string(), i18n::t("reminder_snooze").to_string()), ("done".to_string(), i18n::t("done").to_string())];
        self.on_notification(Incoming { id, app: title.to_string(), icon: None, summary: title.to_string(), body: r.text.clone(), actions, urgency: Urgency::Normal, expire_ms: 0 });
        let activity = json!({ "id": format!("reminder-{}", r.id), "kind": "custom", "title": r.text, "glyph": "bell", "progress": 1.0 });
        self.activity_command(&activity.to_string());
        self.ledger_reminder(format!("reminder-{}-{}", r.id, r.at), r.text.clone());
        if let Some(state) = &mut self.reminders {
            // Notifications closed or cleared meanwhile let go of their reminders.
            let shown: HashSet<u32> = self.notices.list.iter().map(|n| n.id).collect();
            state.notes.retain(|id, _| shown.contains(id));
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

    fn v(id: &str, at: u64) -> Value {
        r(id, at).to_json()
    }

    fn none() -> HashSet<String> {
        HashSet::new()
    }

    #[test]
    fn next_due_is_the_earliest() {
        assert_eq!(next_due(&[v("a", 300), v("b", 100), v("c", 200)]), Some(100));
        assert_eq!(next_due(&[]), None);
    }

    #[test]
    fn due_ones_fire_future_ones_wait() {
        let due = split(vec![v("late", 5000), v("now", 1000), v("soon", 1001)], 1000, &none());
        assert_eq!(due.fire, vec![r("now", 1000)]);
        assert_eq!(due.rest, vec![v("late", 5000), v("soon", 1001)]);
        assert!(due.missed.is_empty());
    }

    #[test]
    fn catch_up_fires_within_twelve_hours_and_misses_older() {
        let now = 100_000;
        let due = split(vec![v("old", now - CATCH_UP_S - 1), v("edge", now - CATCH_UP_S), v("recent", now - 60)], now, &none());
        assert_eq!(due.fire, vec![r("edge", now - CATCH_UP_S), r("recent", now - 60)]);
        assert_eq!(due.missed, vec![r("old", now - CATCH_UP_S - 1)]);
        assert!(due.rest.is_empty());
    }

    #[test]
    fn entries_this_side_cannot_read_stay() {
        let odd = json!({ "id": "x", "at": 10, "text": "", "future_field": 1 });
        let due = split(vec![odd.clone(), v("a", 10)], 50, &none());
        assert_eq!(due.rest, vec![odd]);
        assert_eq!(due.fire, vec![r("a", 10)]);
    }

    #[test]
    fn snooze_moves_at_ten_minutes_ahead() {
        let s = snoozed(&r("a", 10), 1000);
        assert_eq!((s.id.as_str(), s.at, s.text.as_str()), ("a", 1600, "text a"));
    }

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("os-shell-reminders-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir.join("reminders.json")
    }

    fn ids(p: &Path) -> Vec<String> {
        load(p).unwrap().iter().filter_map(Reminder::from_json).map(|r| r.id).collect()
    }

    #[test]
    fn file_round_trip_keeps_the_format_and_leaves_no_temp() {
        let p = temp("trip");
        save(&p, &[v("b", 200), v("a", 100)]).unwrap();
        let raw: Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
        assert_eq!(raw, json!([{ "id": "a", "at": 100, "text": "text a" }, { "id": "b", "at": 200, "text": "text b" }]));
        assert_eq!(upcoming_in(&p), vec![r("a", 100), r("b", 200)]);
        assert!(!p.with_extension("json.tmp").exists());
        std::fs::remove_dir_all(p.parent().unwrap()).unwrap();
    }

    fn upcoming_in(p: &Path) -> Vec<Reminder> {
        load(p).unwrap().iter().filter_map(Reminder::from_json).collect()
    }

    #[test]
    fn take_due_rewrites_the_file_without_fired_ones() {
        let p = temp("take");
        save(&p, &[v("fired", 100), v("later", 900)]).unwrap();
        let mut fired = none();
        let (due, next) = take_due(&p, 500, &mut fired).unwrap();
        assert_eq!(due.fire, vec![r("fired", 100)]);
        assert_eq!(next, Some(900));
        assert_eq!(ids(&p), ["later"]);
        assert!(fired.is_empty());
        std::fs::remove_dir_all(p.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_fired_one_never_fires_again_even_when_the_file_stays() {
        let p = temp("once");
        save(&p, &[v("a", 100)]).unwrap();
        // An earlier look showed "a" but could not rewrite the list.
        let mut fired = none();
        fired.insert("a".to_string());
        let (due, _) = take_due(&p, 500, &mut fired).unwrap();
        assert!(due.fire.is_empty(), "an id already shown is not shown again");
        assert!(ids(&p).is_empty(), "and the next rewrite lets it go");
        assert!(fired.is_empty());
        std::fs::remove_dir_all(p.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_missing_file_is_empty_and_a_broken_one_is_never_written_over() {
        let p = temp("broken");
        assert!(load(&p).unwrap().is_empty());
        std::fs::write(&p, "[{\"id\": \"a\", \"at\": 1").unwrap();
        assert!(load(&p).is_err());
        let mut fired = none();
        assert!(take_due(&p, 500, &mut fired).is_err());
        assert!(snooze(&p, &r("b", 10), 500, &mut fired).is_err());
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "[{\"id\": \"a\", \"at\": 1", "left as it was");
        std::fs::write(&p, "{}").unwrap();
        assert!(load(&p).is_err(), "an object is not a list");
        std::fs::remove_dir_all(p.parent().unwrap()).unwrap();
    }

    #[test]
    fn snooze_goes_into_the_list_as_it_is_now() {
        let p = temp("snooze");
        // The list changed since the reminder fired: b was cancelled, c was added.
        save(&p, &[v("c", 5000)]).unwrap();
        let mut fired = none();
        fired.insert("a".to_string());
        snooze(&p, &r("a", 100), 1000, &mut fired).unwrap();
        assert_eq!(upcoming_in(&p), vec![r("a", 1600), r("c", 5000)]);
        assert!(fired.is_empty(), "a snoozed reminder may fire again");
        std::fs::remove_dir_all(p.parent().unwrap()).unwrap();
    }

    /// os-mcp's side of the protocol (ostools/reminders.rs): add or cancel under the same lock.
    fn other_writer(p: &Path, add: Option<Value>, cancel: Option<&str>) {
        let _lock = lock(p).unwrap();
        let mut list = load(p).unwrap();
        list.retain(|x| x["id"].as_str() != cancel);
        list.extend(add);
        save(p, &list).unwrap();
    }

    #[test]
    fn concurrent_writers_lose_nothing_and_fire_each_once() {
        let p = temp("race");
        let now = 1_000_000;
        let adder = {
            let p = p.clone();
            std::thread::spawn(move || {
                for i in 0..200u64 {
                    // Even ones are due at once, odd ones far ahead; every tenth gets cancelled again.
                    let at = if i % 2 == 0 { now - 1 } else { now + 10_000 + i };
                    other_writer(&p, Some(v(&format!("r{i}"), at)), None);
                    if i % 10 == 9 {
                        other_writer(&p, None, Some(&format!("r{i}")));
                    }
                }
            })
        };
        let mut fired = none();
        let mut shown = Vec::new();
        while !adder.is_finished() {
            shown.extend(take_due(&p, now, &mut fired).unwrap().0.fire.into_iter().map(|r| r.id));
        }
        adder.join().unwrap();
        shown.extend(take_due(&p, now, &mut fired).unwrap().0.fire.into_iter().map(|r| r.id));
        let mut want: Vec<String> = (0..200).filter(|i| i % 2 == 0).map(|i| format!("r{i}")).collect();
        let mut got = shown.clone();
        got.sort();
        want.sort();
        assert_eq!(got, want, "every due one fired exactly once");
        let waiting = ids(&p);
        let expect: Vec<String> = (0..200).filter(|i| i % 2 == 1 && i % 10 != 9).map(|i| format!("r{i}")).collect();
        assert_eq!(waiting, expect, "nothing added was lost, nothing cancelled came back");
        std::fs::remove_dir_all(p.parent().unwrap()).unwrap();
    }
}
