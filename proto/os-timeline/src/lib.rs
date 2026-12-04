//! The timeline: what the user did, kept on this machine only. One JSON lines file per local day,
//! `~/.local/share/os/timeline/<YYYY-MM-DD>.jsonl`, one entry per line:
//! `{t, dur?, kind, app?, title?, path?, ws?, act?}` (t in unix seconds, dur in seconds). Kinds: `app` (a
//! window that had the focus, with its workspace and how long), `file` (opened or saved), `agent` (a
//! ledger entry: what the agent changed) and `notice` (a notification's app and title, never its body).
//! There are no screenshots and no window contents.
//!
//! The shell writes it (os-shell timeline.rs) through a `Journal`: entries wait in memory and go to disk
//! in one append per day file when 64 are waiting or two minutes after the first one, so the write path
//! costs one syscall burst every few minutes and nothing at rest. Privacy lives in
//! `~/.config/os/timeline.json` (`Prefs`): pause, retention in days (30 by default), apps and window
//! titles that are never recorded (password managers and private browser windows by default), and the
//! moment of the last "delete" (entries still waiting from before it are dropped). Day files older than
//! the retention are removed when the journal opens and at the first flush of a new day.
//!
//! Search (search.rs) reads the day files into an in-memory index (no database, no C dependency) and
//! ranks with BM25 over titles, apps and file names inside a time range parsed from the query
//! ("the pdf I had open tuesday afternoon"). os-mcp's `timeline_search`, the launcher's timeline mode and
//! Settings > Data use it.
pub mod files;
pub mod search;
pub mod track;

use chrono::{Local, NaiveDate, TimeZone};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

/// Entries waiting in memory that make the journal write at once.
pub const FLUSH_AT: usize = 64;
/// The longest an entry waits in memory.
pub const FLUSH_AFTER: Duration = Duration::from_secs(120);
/// Retention in days: default and bounds.
pub const DAYS: u32 = 30;
pub const MAX_DAYS: u32 = 90;
/// The same file saved again within this many seconds is one entry.
const SAVE_GAP: i64 = 300;
/// The prefs file is looked at again at most this often while events arrive.
const PREFS_CHECK: Duration = Duration::from_secs(10);
/// Longest title and path kept.
const MAX_TEXT: usize = 200;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    App,
    File,
    Agent,
    Notice,
}

pub const KINDS: [Kind; 4] = [Kind::App, Kind::File, Kind::Agent, Kind::Notice];

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::App => "app",
            Kind::File => "file",
            Kind::Agent => "agent",
            Kind::Notice => "notice",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        KINDS.into_iter().find(|k| k.name() == s)
    }
}

/// One thing that happened.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    /// When it started (unix seconds).
    pub t: i64,
    /// How long it lasted in seconds (app spans; 0 for the rest).
    pub dur: u32,
    pub kind: Kind,
    /// The window class, the notifying app, the app that opened a file, or "" for the agent.
    pub app: String,
    /// The window title, the notification's title, the ledger line, or the file's name.
    pub title: String,
    /// The file's absolute path ("" for other kinds).
    pub path: String,
    /// The workspace of an app span (0 unknown).
    pub ws: i64,
    /// A file's "opened" or "saved" ("" for other kinds).
    pub act: String,
}

impl Entry {
    pub fn new(t: i64, kind: Kind) -> Self {
        Self { t, dur: 0, kind, app: String::new(), title: String::new(), path: String::new(), ws: 0, act: String::new() }
    }

    pub fn app(t: i64, dur: u32, class: &str, title: &str, ws: i64) -> Self {
        Self { dur, app: clip(class), title: clip(title), ws, ..Self::new(t, Kind::App) }
    }

    pub fn file(t: i64, path: &str, act: &str, app: &str) -> Self {
        let name = Path::new(path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        Self { path: clip(path), title: clip(&name), act: act.to_string(), app: clip(app), ..Self::new(t, Kind::File) }
    }

    pub fn agent(t: i64, line: &str) -> Self {
        Self { title: clip(line), ..Self::new(t, Kind::Agent) }
    }

    pub fn notice(t: i64, app: &str, title: &str) -> Self {
        Self { app: clip(app), title: clip(title), ..Self::new(t, Kind::Notice) }
    }

    /// When it ended.
    pub fn end(&self) -> i64 {
        self.t + self.dur as i64
    }

    pub fn to_json(&self) -> Value {
        let mut v = json!({ "t": self.t, "kind": self.kind.name() });
        let o = v.as_object_mut().expect("an object");
        if self.dur > 0 {
            o.insert("dur".into(), json!(self.dur));
        }
        for (k, s) in [("app", &self.app), ("title", &self.title), ("path", &self.path), ("act", &self.act)] {
            if !s.is_empty() {
                o.insert(k.into(), json!(s));
            }
        }
        if self.ws != 0 {
            o.insert("ws".into(), json!(self.ws));
        }
        v
    }

    pub fn from_json(v: &Value) -> Option<Self> {
        let s = |k: &str| v[k].as_str().unwrap_or_default().to_string();
        Some(Self {
            t: v["t"].as_i64()?,
            dur: v["dur"].as_u64().unwrap_or(0).min(u32::MAX as u64) as u32,
            kind: Kind::parse(v["kind"].as_str()?)?,
            app: s("app"),
            title: s("title"),
            path: s("path"),
            ws: v["ws"].as_i64().unwrap_or(0),
            act: s("act"),
        })
    }
}

fn clip(s: &str) -> String {
    let s = s.trim();
    match s.char_indices().nth(MAX_TEXT) {
        Some((i, _)) => s[..i].to_string(),
        None => s.to_string(),
    }
}

pub fn home_dir() -> PathBuf {
    std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."))
}

/// ~/.local/share/os/timeline
pub fn dir() -> PathBuf {
    home_dir().join(".local/share/os/timeline")
}

/// ~/.config/os/timeline.json
pub fn prefs_path() -> PathBuf {
    home_dir().join(".config/os/timeline.json")
}

pub fn now() -> i64 {
    SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// The local day of a moment, "YYYY-MM-DD".
pub fn day_of(t: i64) -> String {
    Local.timestamp_opt(t, 0).single().map(|d| d.format("%Y-%m-%d").to_string()).unwrap_or_default()
}

/// Local midnight at the start of a day ("YYYY-MM-DD") as unix seconds.
pub fn day_start(day: &str) -> Option<i64> {
    let d = NaiveDate::parse_from_str(day, "%Y-%m-%d").ok()?;
    Local.from_local_datetime(&d.and_hms_opt(0, 0, 0)?).earliest().map(|t| t.timestamp())
}

fn day_ok(day: &str) -> bool {
    NaiveDate::parse_from_str(day, "%Y-%m-%d").is_ok() && day.len() == 10
}

fn file_for(dir: &Path, day: &str) -> PathBuf {
    dir.join(format!("{day}.jsonl"))
}

/// The days that have a file, oldest first.
pub fn days(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().to_str()?.strip_suffix(".jsonl").filter(|d| day_ok(d)).map(str::to_string))
        .collect();
    v.sort();
    v
}

/// A day's entries in file order (lines that are not an entry are skipped).
pub fn read_day(dir: &Path, day: &str) -> Vec<Entry> {
    std::fs::read_to_string(file_for(dir, day))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter_map(|v| Entry::from_json(&v))
        .collect()
}

/// Removes the day files older than `days` days before `today`; returns the days removed.
pub fn prune(dir: &Path, days_kept: u32, today: &str) -> Vec<String> {
    let Ok(t) = NaiveDate::parse_from_str(today, "%Y-%m-%d") else { return Vec::new() };
    let oldest = (t - chrono::Duration::days(days_kept.max(1) as i64 - 1)).format("%Y-%m-%d").to_string();
    let old: Vec<String> = days(dir).into_iter().filter(|d| *d < oldest).collect();
    for d in &old {
        let _ = std::fs::remove_file(file_for(dir, d));
    }
    old
}

/// Deletes one day ("YYYY-MM-DD"). Entries of that day still waiting in a running journal are dropped
/// with it (the prefs file records when).
pub fn delete_day(dir: &Path, prefs: &Path, day: &str) -> std::io::Result<()> {
    if !day_ok(day) {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "not a day"));
    }
    match std::fs::remove_file(file_for(dir, day)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    if day == day_of(now()) {
        mark_forgotten(prefs)?;
    }
    Ok(())
}

/// Deletes every day.
pub fn delete_all(dir: &Path, prefs: &Path) -> std::io::Result<()> {
    for d in days(dir) {
        std::fs::remove_file(file_for(dir, &d))?;
    }
    mark_forgotten(prefs)
}

fn mark_forgotten(prefs: &Path) -> std::io::Result<()> {
    let mut p = Prefs::load(prefs);
    p.forgotten_at = now();
    p.save(prefs)
}

/// Entries per day and bytes on disk.
pub fn usage(dir: &Path) -> (usize, u64) {
    let days = days(dir);
    let bytes = days.iter().filter_map(|d| std::fs::metadata(file_for(dir, d)).ok()).map(|m| m.len()).sum();
    (days.len(), bytes)
}

/// Apps (window classes, notifying apps) never recorded by default: password managers, key prompts,
/// the lock screen.
pub const DEFAULT_APPS: &[&str] = &["keepassxc", "bitwarden", "1password", "enpass", "seahorse", "pinentry", "gcr-prompter", "polkit", "hyprlock", "os-lock"];
/// Window titles never recorded by default: private browser windows and password dialogs.
pub const DEFAULT_TITLES: &[&str] = &["private browsing", "incognito", "inprivate", "gizli pencere", "özel pencere", "password", "parola", "şifre"];

/// The user's timeline settings.
#[derive(Clone, Debug, PartialEq)]
pub struct Prefs {
    pub paused: bool,
    pub days: u32,
    /// Case-insensitive parts of window classes and app names that are never recorded.
    pub exclude_apps: Vec<String>,
    /// Case-insensitive parts of titles that are never recorded.
    pub exclude_titles: Vec<String>,
    /// The last "delete": waiting entries from before it are dropped.
    pub forgotten_at: i64,
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            paused: false,
            days: DAYS,
            exclude_apps: DEFAULT_APPS.iter().map(|s| s.to_string()).collect(),
            exclude_titles: DEFAULT_TITLES.iter().map(|s| s.to_string()).collect(),
            forgotten_at: 0,
        }
    }
}

impl Prefs {
    /// The file's settings over the defaults (a list in the file replaces the default list).
    pub fn load(path: &Path) -> Self {
        let v: Value = std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
        let d = Self::default();
        let list = |k: &str, def: Vec<String>| match v[k].as_array() {
            Some(a) => a.iter().filter_map(|x| x.as_str()).map(|s| s.trim().to_lowercase()).filter(|s| !s.is_empty()).collect(),
            None => def,
        };
        Self {
            paused: v["paused"].as_bool().unwrap_or(false),
            days: v["days"].as_u64().map_or(d.days, |n| (n as u32).clamp(1, MAX_DAYS)),
            exclude_apps: list("exclude_apps", d.exclude_apps),
            exclude_titles: list("exclude_titles", d.exclude_titles),
            forgotten_at: v["forgotten_at"].as_i64().unwrap_or(0),
        }
    }

    /// Writes the file (atomically: a temporary file renamed over it); other keys in it are kept.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let mut v: Value = std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str(&t).ok()).filter(Value::is_object).unwrap_or_else(|| json!({}));
        let o = v.as_object_mut().expect("an object");
        o.insert("paused".into(), json!(self.paused));
        o.insert("days".into(), json!(self.days));
        o.insert("exclude_apps".into(), json!(self.exclude_apps));
        o.insert("exclude_titles".into(), json!(self.exclude_titles));
        o.insert("forgotten_at".into(), json!(self.forgotten_at));
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_string_pretty(&v).unwrap_or_default())?;
        std::fs::rename(tmp, path)
    }

    /// The entry must not be recorded: its app or title is excluded, or it is a private file.
    pub fn excludes(&self, e: &Entry) -> bool {
        let app = e.app.to_lowercase();
        let title = e.title.to_lowercase();
        let hit = |list: &[String], s: &str| !s.is_empty() && list.iter().any(|x| !x.is_empty() && s.contains(x.as_str()));
        hit(&self.exclude_apps, &app) || hit(&self.exclude_titles, &title) || (e.kind == Kind::File && files::private_path(Path::new(&e.path), &home_dir()))
    }
}

/// The writer: entries wait in memory and go to their day files in batches.
pub struct Journal {
    dir: PathBuf,
    prefs_path: PathBuf,
    prefs: Prefs,
    prefs_stamp: Option<SystemTime>,
    prefs_checked: Instant,
    buf: Vec<Entry>,
    since: Option<Instant>,
    /// Files saved recently, and when (one entry per SAVE_GAP).
    saved: HashMap<String, i64>,
    /// The day the retention last ran.
    pruned: String,
}

impl Journal {
    pub fn open(dir: PathBuf, prefs_path: PathBuf) -> Self {
        let prefs = Prefs::load(&prefs_path);
        let mut j = Self {
            prefs_stamp: mtime(&prefs_path),
            dir,
            prefs_path,
            prefs,
            prefs_checked: Instant::now(),
            buf: Vec::new(),
            since: None,
            saved: HashMap::new(),
            pruned: String::new(),
        };
        j.retain(&day_of(now()));
        j
    }

    pub fn prefs(&self) -> &Prefs {
        &self.prefs
    }

    fn reload_prefs(&mut self) {
        self.prefs_checked = Instant::now();
        let stamp = mtime(&self.prefs_path);
        if stamp != self.prefs_stamp {
            self.prefs_stamp = stamp;
            self.prefs = Prefs::load(&self.prefs_path);
        }
    }

    fn retain(&mut self, today: &str) {
        if self.pruned != today {
            self.pruned = today.to_string();
            prune(&self.dir, self.prefs.days, today);
        }
    }

    /// Takes an entry; false when it is not recorded (paused, excluded, a repeated save).
    pub fn push(&mut self, e: Entry) -> bool {
        if self.prefs_checked.elapsed() >= PREFS_CHECK {
            self.reload_prefs();
        }
        if self.prefs.paused || self.prefs.excludes(&e) {
            return false;
        }
        if e.kind == Kind::File && e.act == "saved" {
            if self.saved.get(&e.path).is_some_and(|t| e.t - t < SAVE_GAP) {
                return false;
            }
            self.saved.retain(|_, t| e.t - *t < SAVE_GAP);
            self.saved.insert(e.path.clone(), e.t);
        }
        self.since.get_or_insert_with(Instant::now);
        self.buf.push(e);
        true
    }

    /// Entries waiting.
    pub fn waiting(&self) -> usize {
        self.buf.len()
    }

    /// When the waiting entries must be written (None: nothing waits).
    pub fn due(&self) -> Option<Instant> {
        self.since.map(|s| if self.buf.len() >= FLUSH_AT { Instant::now() } else { s + FLUSH_AFTER })
    }

    /// Writes the waiting entries, one append per day file. Entries from before the last "delete" and
    /// ones recorded while the user since paused or excluded them are dropped.
    pub fn flush(&mut self) -> std::io::Result<()> {
        self.since = None;
        self.reload_prefs();
        let p = self.prefs.clone();
        let waiting = std::mem::take(&mut self.buf);
        let mut by_day: BTreeMap<String, String> = BTreeMap::new();
        for e in waiting.iter().filter(|e| e.t >= p.forgotten_at && !p.paused && !p.excludes(e)) {
            let lines = by_day.entry(day_of(e.t)).or_default();
            lines.push_str(&e.to_json().to_string());
            lines.push('\n');
        }
        self.retain(&day_of(now()));
        if by_day.is_empty() {
            return Ok(());
        }
        std::fs::create_dir_all(&self.dir)?;
        for (day, lines) in by_day {
            std::fs::OpenOptions::new().create(true).append(true).open(file_for(&self.dir, &day))?.write_all(lines.as_bytes())?;
        }
        Ok(())
    }
}

fn mtime(p: &Path) -> Option<SystemTime> {
    std::fs::metadata(p).and_then(|m| m.modified()).ok()
}

#[cfg(test)]
pub(crate) mod testutil {
    use std::path::PathBuf;

    /// A fresh scratch folder for one test.
    pub fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("os-timeline-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// Unix seconds of a local time.
    pub fn at(y: i32, m: u32, d: u32, h: u32, min: u32) -> i64 {
        use chrono::TimeZone;
        chrono::Local.with_ymd_and_hms(y, m, d, h, min, 0).earliest().unwrap().timestamp()
    }
}

#[cfg(test)]
mod tests {
    use super::testutil::scratch;
    use super::*;

    #[test]
    fn entries_round_trip_and_skip_empty_fields() {
        let e = Entry::app(100, 42, "firefox", "Docs — Mozilla Firefox", 2);
        let v = e.to_json();
        assert_eq!(v, json!({ "t": 100, "dur": 42, "kind": "app", "app": "firefox", "title": "Docs — Mozilla Firefox", "ws": 2 }));
        assert_eq!(Entry::from_json(&v), Some(e));
        let f = Entry::file(5, "/home/u/Documents/report.pdf", "opened", "Evince");
        assert_eq!(f.title, "report.pdf");
        assert_eq!(Entry::from_json(&f.to_json()), Some(f));
        assert_eq!(Entry::from_json(&json!({ "t": 1, "kind": "screenshot" })), None, "unknown kinds are skipped");
        assert_eq!(Entry::notice(1, "Mail", &"x".repeat(500)).title.chars().count(), MAX_TEXT);
    }

    #[test]
    fn journal_batches_writes_by_day() {
        let d = scratch("batch");
        let mut j = Journal::open(d.join("tl"), d.join("prefs.json"));
        assert_eq!(j.due(), None, "nothing waits: no wake-up");
        // Two days ago at 10:00 (inside the retention, whatever today is).
        let mon = day_start(&day_of(now())).unwrap() - 2 * 86_400 + 10 * 3600;
        assert!(j.push(Entry::app(mon, 60, "foot", "vim notes.md", 1)));
        assert!(j.push(Entry::agent(mon + 70, "Made the weather tile")));
        assert!(j.push(Entry::notice(mon + 86_400, "Mail", "Lunch?")));
        assert!(j.due().is_some());
        assert!(!d.join("tl").exists(), "nothing is written before the flush");
        j.flush().unwrap();
        assert_eq!(j.due(), None);
        assert_eq!(days(&d.join("tl")), [day_of(mon), day_of(mon + 86_400)]);
        let mon_entries = read_day(&d.join("tl"), &day_of(mon));
        assert_eq!(mon_entries.len(), 2);
        assert_eq!(mon_entries[1].kind, Kind::Agent);
        for i in 0..FLUSH_AT {
            j.push(Entry::agent(mon + i as i64, "x"));
        }
        assert!(j.due().unwrap() <= Instant::now(), "a full buffer is due at once");
    }

    #[test]
    fn exclusions_and_pause() {
        let d = scratch("exclude");
        let prefs = d.join("prefs.json");
        let mut j = Journal::open(d.join("tl"), prefs.clone());
        assert!(!j.push(Entry::app(1, 9, "org.keepassxc.KeePassXC", "Passwords.kdbx", 1)), "password managers by default");
        assert!(!j.push(Entry::app(1, 9, "firefox", "Mozilla Firefox Private Browsing", 1)), "private windows by default");
        assert!(!j.push(Entry::notice(1, "Bitwarden", "Vault unlocked")));
        assert!(!j.push(Entry::file(1, &home_dir().join(".ssh/id_ed25519").to_string_lossy(), "saved", "")), "hidden folders");
        assert!(j.push(Entry::app(1, 9, "firefox", "Rust docs", 1)));
        let mut p = Prefs::load(&prefs);
        p.exclude_apps.push("slack".into());
        p.paused = true;
        p.save(&prefs).unwrap();
        assert!(Prefs::load(&prefs).excludes(&Entry::app(1, 9, "Slack", "general", 1)), "case-insensitive");
        j.reload_prefs();
        assert!(!j.push(Entry::app(2, 9, "foot", "zsh", 1)), "paused");
        j.flush().unwrap();
        assert!(days(&d.join("tl")).is_empty(), "pausing drops what was waiting too");
    }

    #[test]
    fn saves_of_one_file_are_coalesced() {
        let d = scratch("saves");
        let mut j = Journal::open(d.join("tl"), d.join("p.json"));
        let p = &home_dir().join("Documents/plan.md").to_string_lossy().into_owned();
        assert!(j.push(Entry::file(1000, p, "saved", "")));
        assert!(!j.push(Entry::file(1100, p, "saved", "")));
        assert!(j.push(Entry::file(1000 + SAVE_GAP, p, "saved", "")));
        assert!(j.push(Entry::file(1101, p, "opened", "")), "opening is not a save");
    }

    #[test]
    fn retention_and_deletes() {
        let d = scratch("retention");
        let tl = d.join("tl");
        std::fs::create_dir_all(&tl).unwrap();
        for day in ["2026-10-01", "2026-11-04", "2026-11-05", "2026-12-04", "notes"] {
            std::fs::write(tl.join(format!("{day}.jsonl")), "{\"t\":1,\"kind\":\"agent\"}\n").unwrap();
        }
        assert_eq!(prune(&tl, 30, "2026-12-04"), ["2026-10-01", "2026-11-04"], "30 days: Nov 5 to Dec 4");
        assert_eq!(days(&tl), ["2026-11-05", "2026-12-04"]);
        assert!(delete_day(&tl, &d.join("p.json"), "../x").is_err());
        delete_day(&tl, &d.join("p.json"), "2026-11-05").unwrap();
        assert_eq!(days(&tl), ["2026-12-04"]);
        delete_all(&tl, &d.join("p.json")).unwrap();
        assert!(days(&tl).is_empty());
        assert!(Prefs::load(&d.join("p.json")).forgotten_at > 0);
    }

    #[test]
    fn delete_drops_waiting_entries() {
        let d = scratch("forget");
        let (tl, prefs) = (d.join("tl"), d.join("p.json"));
        let mut j = Journal::open(tl.clone(), prefs.clone());
        j.push(Entry::agent(now() - 5, "before the delete"));
        delete_all(&tl, &prefs).unwrap();
        j.push(Entry::agent(now() + 1, "after"));
        j.flush().unwrap();
        let all: Vec<Entry> = days(&tl).iter().flat_map(|day| read_day(&tl, day)).collect();
        assert_eq!(all.iter().map(|e| e.title.as_str()).collect::<Vec<_>>(), ["after"]);
    }

    #[test]
    fn prefs_defaults_and_bounds() {
        let d = scratch("prefs");
        let p = d.join("p.json");
        assert_eq!(Prefs::load(&p), Prefs::default());
        std::fs::write(&p, r#"{"days": 500, "exclude_titles": [], "other": 1}"#).unwrap();
        let mut prefs = Prefs::load(&p);
        assert_eq!(prefs.days, MAX_DAYS);
        assert!(prefs.exclude_titles.is_empty(), "the user's list replaces the defaults");
        assert!(!prefs.exclude_apps.is_empty());
        prefs.paused = true;
        prefs.save(&p).unwrap();
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
        assert_eq!(v["other"], 1, "unknown keys survive a save");
        assert!(Prefs::load(&p).paused);
    }
}
