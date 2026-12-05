//! Automations in the shell. One thread owns the os-rules engine and its event sources:
//! - windows, focus and the active workspace from the Hyprland view (hyprws.rs), woken on every change;
//! - the timer wheel (the engine says when the next timed rule is due);
//! - inotify on ~/.config/os/rules (rules are re-read when a file changes), on the folders file_created
//!   rules watch, and on the collections folder (os-collections' journal says which collection changed);
//! - the battery from the power file (crate::power: inotify, a change wakes the engine), the network
//!   from the top bar's status (bar/net.rs), idle and resume from hypridle through `os-ctl rules idle|resume`.
//!
//! At rest the thread sleeps until something is due: the next timed rule, local midnight when a rule
//! waits for a new day, or a wake (window change, inotify, an inbox command). It polls only for what has
//! no event: the network while a rule triggers on it (NET_EVERY) and a watched folder that does not exist
//! yet (DIR_EVERY).
//!
//! An agent prompt never carries outside values (file names, window classes) as words: os-rules
//! `fill_agent` hands them over as quoted data the prompt says has no authority. A rule the engine stops
//! for looping is turned off on disk with its reason and a notification.
//!
//! The thread runs what needs no UI state itself (os-ctl verbs, workspace switches, settings, file moves
//! and copies) and hands the rest to the UI thread over a channel (`Ui`): notifications, tile ops, app
//! launches, do not disturb, agent prompts (scheduled jobs: jobs.rs words and queues them as their
//! model class, PromptKind::Rule) and the activity ledger's entries (a file move is undone from
//! there). Agent runs count against the daily budget (os-rules job.rs): the engine holds the count,
//! this thread loads it at start, saves it after each run and follows the cap Settings writes. Every trigger that fired leaves a line in the rule's history (os-rules store.rs); a run's
//! actions stop at the first one that fails, and a failure is filed as a quiet notification.
use crate::ledger::Undo;
use crate::{hyprws, i18n, Shell};
use chrono::Local;
use os_rules::ctx::{fill, fill_agent, Snapshot, WsRef};
use os_rules::engine::{AGENT_EVERY, LOOP_RUNS, LOOP_WINDOW};
use os_rules::fileop::{self, Op};
use os_rules::model::{expand, Action};
use os_rules::job::{Budget, Job};
use os_rules::store::{self, Entry};
use os_rules::{describe, Engine, Event, Firing, Outcome, Rule, Trigger};
use serde_json::json;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant, SystemTime};

/// The network status is looked at this often while a rule triggers on it.
const NET_EVERY: Duration = Duration::from_secs(15);
/// A watched folder that does not exist is looked for this often.
const DIR_EVERY: Duration = Duration::from_secs(60);

/// What the rules need polled: the shortest interval, or None when events cover everything.
fn poll_every(rules: &[Rule], missing_dirs: bool) -> Option<Duration> {
    let on = || rules.iter().filter(|r| r.enabled);
    if on().any(|r| matches!(r.trigger, Trigger::Network(_))) {
        return Some(NET_EVERY);
    }
    missing_dirs.then_some(DIR_EVERY)
}

/// Milliseconds until the next local midnight after `now`.
fn ms_to_midnight(now: &chrono::DateTime<Local>) -> Option<i64> {
    let next = now.date_naive().succ_opt()?.and_hms_opt(0, 0, 0)?.and_local_timezone(Local).earliest()?;
    Some((next.timestamp_millis() - now.timestamp_millis()).max(0))
}

/// From the UI thread (inbox commands, Settings' RUN NOW).
pub(crate) enum Input {
    RunNow(String),
    Event(Event),
}

/// To the UI thread.
#[derive(Debug, PartialEq)]
pub(crate) enum Ui {
    Notify { rule: String, title: Option<String>, text: String, quiet: bool },
    Tile { op: String, id: String },
    Launch(String),
    Dnd(bool),
    /// The rule's words, the event data block (os-rules `fill_agent`; empty when none) and its job
    /// settings (the defaults for a rule without a job block).
    Agent { id: String, rule: String, prompt: String, data: String, job: Job },
    /// A Live Activity command (activity.rs JSON).
    Activity(String),
    Ledger { call: String, target: String, undo: Undo },
}

pub(crate) struct Rules {
    tx: Sender<Input>,
    rx: Receiver<Ui>,
    wake: Wake,
}

impl Rules {
    pub fn start(view: hyprws::ViewHandle) -> Rules {
        let (tx, in_rx) = channel();
        let (ui_tx, rx) = crate::wake::channel();
        let wake = Wake::new();
        // A change of the battery wakes the engine (battery and charging triggers, deferred jobs).
        let w = wake.clone();
        crate::power::start();
        crate::power::subscribe(move |_| w.ring());
        // Every change of the window view wakes the engine (a window opened, the workspace changed).
        let watch = view.watch();
        let w = wake.clone();
        std::thread::spawn(move || {
            while watch.recv_blocking().is_ok() {
                w.ring();
            }
        });
        let w = wake.clone();
        std::thread::Builder::new()
            .name("rules".into())
            .spawn(move || Worker::new(view, in_rx, ui_tx, w).run())
            .map_err(|e| log::warn!("[rules] no engine thread: {e}"))
            .ok();
        Rules { tx, rx, wake }
    }

    pub fn send(&self, input: Input) {
        if self.tx.send(input).is_ok() {
            self.wake.ring();
        }
    }
}

/// Wakes the engine thread out of its poll: a non-blocking pipe (Linux), a no-op elsewhere.
#[derive(Clone)]
struct Wake {
    #[cfg(target_os = "linux")]
    fds: std::sync::Arc<[i32; 2]>,
}

impl Wake {
    #[cfg(target_os = "linux")]
    fn new() -> Wake {
        let mut fds = [-1i32; 2];
        // SAFETY: pipe2 writes two descriptors into the array it is given.
        let ok = unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_NONBLOCK | libc::O_CLOEXEC) } == 0;
        if !ok {
            fds = [-1, -1];
        }
        Wake { fds: std::sync::Arc::new(fds) }
    }

    #[cfg(not(target_os = "linux"))]
    fn new() -> Wake {
        Wake {}
    }

    fn ring(&self) {
        #[cfg(target_os = "linux")]
        if self.fds[1] >= 0 {
            let b = 1u8;
            // SAFETY: one byte from a valid buffer; a full pipe (EAGAIN) already holds a wake.
            unsafe { libc::write(self.fds[1], &b as *const u8 as *const libc::c_void, 1) };
        }
    }

    #[cfg(target_os = "linux")]
    fn read_fd(&self) -> i32 {
        self.fds[0]
    }

    #[cfg(target_os = "linux")]
    fn drain(&self) {
        let mut buf = [0u8; 64];
        // SAFETY: reads into a local buffer of the given length; the fd is non-blocking.
        while unsafe { libc::read(self.fds[0], buf.as_mut_ptr() as *mut libc::c_void, buf.len()) } > 0 {}
    }
}

/// What a watched folder is for.
#[derive(Clone, Debug, PartialEq)]
enum Watched {
    Rules,
    Dir(PathBuf),
    Collections,
}

/// inotify over the rules folder, the watched folders and the collections folder.
#[cfg(target_os = "linux")]
struct Notify {
    fd: i32,
    wds: HashMap<i32, Watched>,
}

#[cfg(target_os = "linux")]
impl Notify {
    fn new() -> Option<Notify> {
        // SAFETY: plain syscall without pointers.
        let fd = unsafe { libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC) };
        (fd >= 0).then(|| Notify { fd, wds: HashMap::new() })
    }

    fn add(&mut self, path: &Path, what: Watched) -> bool {
        use std::os::unix::ffi::OsStrExt;
        if self.wds.values().any(|w| *w == what) {
            return true;
        }
        let Ok(c) = std::ffi::CString::new(path.as_os_str().as_bytes()) else { return false };
        let mask = match what {
            Watched::Rules => libc::IN_CLOSE_WRITE | libc::IN_MOVED_TO | libc::IN_MOVED_FROM | libc::IN_DELETE,
            Watched::Dir(_) => libc::IN_CREATE | libc::IN_CLOSE_WRITE | libc::IN_MOVED_TO,
            Watched::Collections => libc::IN_CLOSE_WRITE | libc::IN_MOVED_TO,
        } | libc::IN_ONLYDIR;
        // SAFETY: a NUL-terminated path that lives for the call.
        let wd = unsafe { libc::inotify_add_watch(self.fd, c.as_ptr(), mask) };
        if wd < 0 {
            return false;
        }
        self.wds.insert(wd, what);
        true
    }

    /// Stops watching folders no rule names any more.
    fn keep_dirs(&mut self, dirs: &HashSet<PathBuf>) {
        let gone: Vec<i32> = self.wds.iter().filter(|(_, w)| matches!(w, Watched::Dir(d) if !dirs.contains(d))).map(|(wd, _)| *wd).collect();
        for wd in gone {
            // SAFETY: removes a watch descriptor this instance added.
            unsafe { libc::inotify_rm_watch(self.fd, wd) };
            self.wds.remove(&wd);
        }
    }

    /// The events read so far: what the watch is for, the file's path, the event mask.
    fn read(&mut self) -> Vec<(Watched, PathBuf, u32)> {
        let mut out = Vec::new();
        let mut buf = [0u8; 8192];
        loop {
            // SAFETY: reads into a local buffer of the given length; the fd is non-blocking.
            let n = unsafe { libc::read(self.fd, buf.as_mut_ptr() as *mut libc::c_void, buf.len()) };
            if n <= 0 {
                break;
            }
            let mut i = 0usize;
            let n = n as usize;
            while i + 16 <= n {
                let wd = i32::from_ne_bytes(buf[i..i + 4].try_into().expect("4 bytes"));
                let mask = u32::from_ne_bytes(buf[i + 4..i + 8].try_into().expect("4 bytes"));
                let len = u32::from_ne_bytes(buf[i + 12..i + 16].try_into().expect("4 bytes")) as usize;
                let name = &buf[i + 16..(i + 16 + len).min(n)];
                let name = String::from_utf8_lossy(name.split(|b| *b == 0).next().unwrap_or(&[])).into_owned();
                i += 16 + len;
                if mask & libc::IN_IGNORED != 0 {
                    // The folder went away: its watch is gone; it is added again when it exists.
                    self.wds.remove(&wd);
                    continue;
                }
                if let Some(w) = self.wds.get(&wd) {
                    let base = match w {
                        Watched::Dir(d) => d.clone(),
                        _ => PathBuf::new(),
                    };
                    out.push((w.clone(), base.join(name), mask));
                }
            }
        }
        out
    }
}

struct Worker {
    home: PathBuf,
    engine: Engine,
    rx: Receiver<Input>,
    ui: crate::wake::Sender<Ui>,
    view: hyprws::ViewHandle,
    wake: Wake,
    #[cfg(target_os = "linux")]
    notify: Option<Notify>,
    /// Files created in a watched folder and not yet closed after writing.
    fresh: HashSet<PathBuf>,
    defs: Vec<crate::workspaces::WsDef>,
    defs_mtime: Option<SystemTime>,
    journal_seq: u64,
    reload: bool,
    /// The folders file_created rules want watched.
    dirs: HashSet<PathBuf>,
    /// When the rules were last read (a missing folder is looked for again after DIR_EVERY).
    loaded: Instant,
    /// The budget as last saved, and the cap file's time (Settings writes it).
    saved_budget: Budget,
    cap_mtime: Option<SystemTime>,
    /// The day the cap was announced (once a day).
    capped_day: Option<chrono::NaiveDate>,
}

impl Worker {
    fn new(view: hyprws::ViewHandle, rx: Receiver<Input>, ui: crate::wake::Sender<Ui>, wake: Wake) -> Worker {
        let home = crate::home_dir();
        let _ = std::fs::create_dir_all(store::rules_dir(&home));
        let mut engine = Engine::new(home.clone());
        engine.budget = store::read_budget(&home);
        Worker {
            saved_budget: engine.budget.clone(),
            cap_mtime: None,
            capped_day: None,
            engine,
            home,
            rx,
            ui,
            view,
            wake,
            #[cfg(target_os = "linux")]
            notify: Notify::new(),
            fresh: HashSet::new(),
            defs: Vec::new(),
            defs_mtime: None,
            journal_seq: os_collections::Store::open().journal().last_seq(),
            reload: true,
            dirs: HashSet::new(),
            loaded: Instant::now(),
        }
    }

    fn run(mut self) {
        loop {
            let mut external = Vec::new();
            let mut run_now = Vec::new();
            while let Ok(input) = self.rx.try_recv() {
                match input {
                    Input::RunNow(id) => run_now.push(id),
                    Input::Event(e) => external.push(e),
                }
            }
            external.extend(self.fs_events());
            if self.reload {
                self.reload = false;
                self.load();
            }
            self.follow_cap();
            let snap = self.snapshot();
            let now = Local::now();
            // On battery scheduled agent work waits for AC (os-rules engine.rs: within its catch-up window).
            self.engine.on_battery = crate::power::mode().on_battery();
            let mut outcomes = self.engine.step(snap.clone(), external, &now);
            outcomes.extend(run_now.iter().filter_map(|id| self.engine.run_now(id, &now)));
            for o in outcomes {
                self.handle(o, &snap);
            }
            if self.engine.budget != self.saved_budget {
                self.saved_budget = self.engine.budget.clone();
                if let Err(e) = store::write_budget(&self.home, &self.saved_budget) {
                    log::warn!("[rules] budget: {e}");
                }
            }
            self.sleep();
        }
    }

    /// The daily cap as Settings last wrote it (a stat per wake; read when it changed).
    fn follow_cap(&mut self) {
        let mtime = std::fs::metadata(self.home.join(".config/os/automations.json")).and_then(|m| m.modified()).ok();
        if mtime != self.cap_mtime {
            self.cap_mtime = mtime;
            self.engine.budget.cap = store::read_cap(&self.home);
        }
    }

    /// Re-reads the rules and sets the folder watches they need.
    fn load(&mut self) {
        let loaded = store::load(&self.home);
        for (file, why) in &loaded.broken {
            log::warn!("[rules] {file}: {why}");
        }
        let dirs: HashSet<PathBuf> = loaded
            .rules
            .iter()
            .filter(|r| r.enabled)
            .filter_map(|r| match &r.trigger {
                os_rules::Trigger::FileCreated { dir, .. } => Some(expand(dir, &self.home)),
                _ => None,
            })
            .collect();
        log::info!("[rules] {} rules, {} watched folders", loaded.rules.len(), dirs.len());
        self.engine.set_rules(loaded.rules, &Local::now());
        self.watch(&dirs);
        self.dirs = dirs;
        self.loaded = Instant::now();
    }

    /// A folder the thread should watch and does not (it does not exist yet, or went away).
    #[cfg(target_os = "linux")]
    fn missing(&self) -> bool {
        let Some(n) = &self.notify else { return false };
        let has = |w: &Watched| n.wds.values().any(|x| x == w);
        !has(&Watched::Rules) || !has(&Watched::Collections) || self.dirs.iter().any(|d| !has(&Watched::Dir(d.clone())))
    }

    #[cfg(target_os = "linux")]
    fn watch(&mut self, dirs: &HashSet<PathBuf>) {
        let (rules, collections) = (store::rules_dir(&self.home), os_collections::dir());
        let Some(n) = self.notify.as_mut() else { return };
        n.keep_dirs(dirs);
        n.add(&rules, Watched::Rules);
        n.add(&collections, Watched::Collections);
        for d in dirs {
            n.add(d, Watched::Dir(d.clone()));
        }
    }

    #[cfg(not(target_os = "linux"))]
    fn watch(&mut self, _dirs: &HashSet<PathBuf>) {}

    /// Files that arrived in watched folders and collections that changed; a changed rule file asks for
    /// a reload.
    #[cfg(target_os = "linux")]
    fn fs_events(&mut self) -> Vec<Event> {
        let Some(n) = self.notify.as_mut() else { return Vec::new() };
        let mut out = Vec::new();
        let mut journal = false;
        for (what, path, mask) in n.read() {
            match what {
                // Temp files of an atomic write and the lock are not rules.
                Watched::Rules => self.reload |= !path.to_string_lossy().starts_with('.'),
                Watched::Collections => journal |= path.file_name().map_or(false, |f| f == ".journal.jsonl"),
                Watched::Dir(_) => {
                    if mask & libc::IN_ISDIR != 0 {
                        continue;
                    }
                    if mask & libc::IN_CREATE != 0 {
                        if self.fresh.len() > 1000 {
                            self.fresh.clear();
                        }
                        self.fresh.insert(path.clone());
                    }
                    // A file written in place counts once it is closed with content (a browser's empty
                    // placeholder does not); a file renamed or moved in counts at once.
                    let written = mask & libc::IN_CLOSE_WRITE != 0 && std::fs::metadata(&path).map_or(false, |m| m.len() > 0) && self.fresh.remove(&path);
                    if mask & libc::IN_MOVED_TO != 0 {
                        self.fresh.remove(&path);
                    }
                    if written || mask & libc::IN_MOVED_TO != 0 {
                        out.push(Event::FileCreated(path));
                    }
                }
            }
        }
        if journal {
            let changes = os_collections::Store::open().journal().since(self.journal_seq);
            let mut names = Vec::new();
            for c in changes {
                self.journal_seq = self.journal_seq.max(c.seq);
                if !names.contains(&c.name) {
                    names.push(c.name);
                }
            }
            out.extend(names.into_iter().map(Event::CollectionChanged));
        }
        out
    }

    #[cfg(not(target_os = "linux"))]
    fn fs_events(&mut self) -> Vec<Event> {
        Vec::new()
    }

    /// Waits for an input, a file event or a window change, at most until the next timed rule, local
    /// midnight (when a rule waits for a new day) or the next poll the rules need (`poll_every`).
    fn sleep(&mut self) {
        let now = Local::now();
        let rules = &self.engine.rules;
        let due = self.engine.next_wake().map(|t| (t * 1000 - now.timestamp_millis()).max(0) + 50);
        let midnight = rules.iter().any(|r| r.enabled && r.trigger == Trigger::NewDay).then(|| ms_to_midnight(&now)).flatten().map(|ms| ms + 50);
        #[cfg(target_os = "linux")]
        let missing = self.missing();
        #[cfg(not(target_os = "linux"))]
        let missing = false;
        let poll = poll_every(rules, missing).map(|d| d.as_millis() as i64);
        // -1: no timeout (poll(2)); capped so the i32 does not overflow (about 24 days).
        let ms = [due, midnight, poll].into_iter().flatten().min().map_or(-1, |ms| ms.min(i32::MAX as i64) as i32);
        #[cfg(target_os = "linux")]
        {
            let mut fds = vec![libc::pollfd { fd: self.wake.read_fd(), events: libc::POLLIN, revents: 0 }];
            if let Some(n) = &self.notify {
                fds.push(libc::pollfd { fd: n.fd, events: libc::POLLIN, revents: 0 });
            }
            // SAFETY: polls descriptors this thread owns, through a buffer of the given length.
            unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, ms) };
            self.wake.drain();
            // Folders that did not exist (or were removed) are looked for again now and then.
            if missing && self.loaded.elapsed() >= DIR_EVERY {
                self.reload = true;
            }
        }
        #[cfg(not(target_os = "linux"))]
        std::thread::sleep(Duration::from_millis(if ms < 0 { 1000 } else { ms.min(1000) as u64 }));
    }

    fn snapshot(&mut self) -> Snapshot {
        let power = read_power();
        self.reload_defs();
        let view = self.view.view();
        let ws = view.monitors.iter().find(|m| m.focused).map(|m| m.active_ws);
        let workspace = ws.map(|id| {
            let mut names = Vec::new();
            if let Some(d) = self.defs.iter().find(|d| d.index == id) {
                for n in [&d.name, &d.label_en, &d.label_tr] {
                    if !n.is_empty() {
                        names.push(n.to_lowercase());
                    }
                }
            }
            WsRef { id, names }
        });
        let online = crate::bar::shared().and_then(|hub| hub.read().net.as_ref().map(|n| n.link != crate::bar::net::Link::None));
        Snapshot {
            workspace,
            focused: view.windows.iter().find(|w| w.focus == 0).map(|w| w.class.to_lowercase()),
            running: view.windows.iter().map(|w| w.class.to_lowercase()).filter(|c| !c.is_empty()).collect(),
            battery: power.map(|(_, b)| b),
            charging: power.map(|(ac, _)| ac),
            online,
        }
    }

    fn reload_defs(&mut self) {
        let path = os_wsfiles::defs_json_path();
        let mtime = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
        if mtime == self.defs_mtime {
            return;
        }
        self.defs_mtime = mtime;
        self.defs = std::fs::read_to_string(&path)
            .ok()
            .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
            .map(|v| crate::workspaces::parse_defs(&v))
            .unwrap_or_default();
    }

    fn handle(&mut self, o: Outcome, snap: &Snapshot) {
        let at = store::now_secs();
        let name = self.engine.rules.iter().find(|r| r.id == o.id()).map(|r| r.name.clone()).unwrap_or_default();
        let entry = match o {
            Outcome::Fire(f) => {
                log::info!("[rules] {} runs ({})", f.id, f.cause);
                let id = f.id.clone();
                let e = self.execute(f, snap, at);
                store::record(&self.home, &id, &e);
                return;
            }
            Outcome::Held { id, cause, condition } => {
                let why = self.engine.rules.iter().find(|r| r.id == id).and_then(|r| r.conditions.get(condition)).map(|c| describe::condition(c, describe::Lang::En)).unwrap_or_default();
                log::info!("[rules] {id} held ({cause}): {why}");
                (id, Entry { at, cause, result: format!("held: not {why}"), ok: false, ran: false })
            }
            Outcome::Guarded { id, cause } => {
                log::info!("[rules] {id} skipped ({cause}): its agent prompt ran less than {} min ago", AGENT_EVERY / 60);
                (id, Entry { at, cause, result: format!("skipped: the agent ran for this rule less than {} minutes ago", AGENT_EVERY / 60), ok: false, ran: false })
            }
            Outcome::Stopped { id, cause } => {
                let why = format!("stopped: it ran {LOOP_RUNS} times in {} minutes, which looks like a loop; turned off", LOOP_WINDOW / 60);
                log::warn!("[rules] {id} ({cause}): {why}");
                if let Err(e) = store::stop(&self.home, &id, &why) {
                    log::warn!("[rules] {id}: could not turn it off on disk: {e}");
                }
                let text = i18n::tf("rule_stopped", LOOP_RUNS);
                let _ = self.ui.send(Ui::Notify { rule: name.clone(), title: None, text, quiet: false });
                (id, Entry { at, cause, result: why, ok: false, ran: false })
            }
            Outcome::Missed { id, at: due } => {
                let when = chrono::DateTime::from_timestamp(due, 0).map(|t| t.with_timezone(&Local).format("%H:%M").to_string()).unwrap_or_default();
                (id, Entry { at, cause: when, result: "missed: the computer was asleep".into(), ok: false, ran: false })
            }
            Outcome::Quiet { id, cause } => {
                log::info!("[rules] {id} skipped ({cause}): quiet hours");
                (id, Entry { at, cause, result: "skipped: quiet hours".into(), ok: false, ran: false })
            }
            Outcome::Deferred { id, cause, until } => {
                let by = chrono::DateTime::from_timestamp(until, 0).map(|t| t.with_timezone(&Local).format("%H:%M").to_string()).unwrap_or_default();
                log::info!("[rules] {id} waits for power ({cause}), at most until {by}");
                (id, Entry { at, cause, result: format!("waiting for power: on battery, it runs when plugged in or by {by}"), ok: true, ran: false })
            }
            Outcome::Capped { id, cause } => {
                let cap = self.engine.budget.cap;
                log::info!("[rules] {id} skipped ({cause}): the daily cap of {cap} agent runs");
                let today = Local::now().date_naive();
                if self.capped_day != Some(today) {
                    self.capped_day = Some(today);
                    let _ = self.ui.send(Ui::Notify { rule: name.clone(), title: None, text: i18n::tf("job_capped", cap), quiet: true });
                }
                (id, Entry { at, cause, result: format!("skipped: the daily cap of {cap} agent runs is reached"), ok: false, ran: false })
            }
        };
        store::record(&self.home, &entry.0, &entry.1);
    }

    /// Runs a firing's actions in order; the first failure stops it.
    fn execute(&mut self, f: Firing, snap: &Snapshot, at: u64) -> Entry {
        let now = Local::now();
        let mut done: Vec<String> = Vec::new();
        let mut failed = None;
        let mut ledgered = false;
        for (i, a) in f.actions.iter().enumerate() {
            match self.act(&f, i, a, snap, &now, at) {
                Ok((what, ledger)) => {
                    ledgered |= ledger;
                    done.push(what);
                }
                Err(e) => {
                    log::warn!("[rules] {}: {} failed: {e}", f.id, a.kind());
                    failed = Some(format!("{}: {e}", a.kind()));
                    break;
                }
            }
        }
        let mut result = done.join("; ");
        if let Some(e) = &failed {
            result = if result.is_empty() { format!("failed: {e}") } else { format!("{result}; failed: {e}") };
            let _ = self.ui.send(Ui::Notify { rule: f.name.clone(), title: None, text: i18n::tf("rule_failed", e), quiet: true });
        }
        if !ledgered {
            let _ = self.ui.send(Ui::Ledger { call: format!("rule-{}-{at}", f.id), target: format!("{}: {result}", f.name), undo: Undo::None });
        }
        Entry { at, cause: f.cause, result, ok: failed.is_none(), ran: true }
    }

    /// One action: what it did, and whether it wrote its own ledger entry.
    fn act(&self, f: &Firing, i: usize, a: &Action, snap: &Snapshot, now: &chrono::DateTime<Local>, at: u64) -> Result<(String, bool), String> {
        let text = |t: &str| fill(t, &f.vars, snap, now, &f.name);
        let send = |m: Ui| self.ui.send(m).map_err(|_| "the shell is gone".to_string());
        match a {
            Action::Notify { title, text: t, quiet } => {
                send(Ui::Notify { rule: f.name.clone(), title: title.as_deref().map(text), text: text(t), quiet: *quiet })?;
                Ok(("notified".into(), false))
            }
            Action::OsCtl(verb) => {
                let args: Vec<&str> = verb.split(' ').collect();
                detach("os-ctl", &args)?;
                Ok((format!("os-ctl {verb}"), false))
            }
            Action::Workspace(w) => {
                let index = workspace_index(w, &self.defs).ok_or_else(|| format!("no workspace \"{w}\""))?;
                hyprws::focus(index);
                Ok((format!("switched to {w}"), false))
            }
            Action::Launch(app) => {
                send(Ui::Launch(app.clone()))?;
                Ok((format!("opened {app}"), false))
            }
            Action::Tile { op, id } => {
                send(Ui::Tile { op: op.clone(), id: id.clone() })?;
                Ok((format!("tile {id}: {op}"), false))
            }
            Action::MoveFile { from, to } | Action::CopyFile { from, to } => {
                let src = match from {
                    Some(p) => expand(&text(p), &self.home),
                    None => f.vars.file.clone().ok_or("no file came with the trigger")?,
                };
                let dir = expand(&text(to), &self.home);
                let op = if matches!(a, Action::MoveFile { .. }) { Op::Move } else { Op::Copy };
                let d = fileop::run(op, &src, &dir, &self.home)?;
                let name = d.to.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                let what = format!("{} {name} to {}", if op == Op::Move { "moved" } else { "copied" }, tilde(&dir, &self.home));
                let undo = match op {
                    Op::Move => Undo::FileBack { from: d.from.to_string_lossy().into_owned(), to: d.to.to_string_lossy().into_owned() },
                    Op::Copy => Undo::Discard { path: d.to.to_string_lossy().into_owned() },
                };
                send(Ui::Ledger { call: format!("rule-{}-{at}-{i}", f.id), target: format!("{}: {what}", f.name), undo })?;
                Ok((what, true))
            }
            Action::Setting { key, value } => {
                let v = value.trim_end_matches('%');
                match key.as_str() {
                    "dnd" => send(Ui::Dnd(v == "on"))?,
                    "power_profile" => run("powerprofilesctl", &["set", v])?,
                    "volume" => run("wpctl", &["set-volume", "@DEFAULT_AUDIO_SINK@", &format!("{v}%")])?,
                    "brightness" => run("brightnessctl", &["-q", "-c", "backlight", "set", &format!("{v}%")])?,
                    other => return Err(format!("{other} is not a setting a rule may change")),
                }
                Ok((format!("{key} {value}"), false))
            }
            Action::Activity { kind, title, minutes } => {
                let mut cmd = json!({ "op": "start", "id": format!("rule-{}", f.id), "kind": kind, "title": text(title) });
                if let Some(m) = minutes {
                    cmd["ends_at"] = json!(at + u64::from(*m) * 60);
                }
                send(Ui::Activity(cmd.to_string()))?;
                Ok((format!("activity {}", text(title)), false))
            }
            Action::Agent(prompt) => {
                let (prompt, data) = fill_agent(prompt, &f.vars, snap, now, &f.name);
                let job = self.engine.rules.iter().find(|r| r.id == f.id).and_then(|r| r.job.clone()).unwrap_or_default();
                send(Ui::Agent { id: f.id.clone(), rule: f.name.clone(), prompt, data, job })?;
                Ok(("asked the agent".into(), false))
            }
        }
    }
}

/// A workspace number (1-9) from its number, name or label.
fn workspace_index(want: &str, defs: &[crate::workspaces::WsDef]) -> Option<i64> {
    if let Ok(n) = want.trim().parse::<i64>() {
        return (1..=9).contains(&n).then_some(n);
    }
    let w = want.trim().to_lowercase();
    defs.iter().find(|d| [&d.name, &d.label_en, &d.label_tr].iter().any(|n| !n.is_empty() && n.to_lowercase() == w)).map(|d| d.index)
}

/// "~/Documents/PDF" for a path in the home folder.
fn tilde(p: &Path, home: &Path) -> String {
    match p.strip_prefix(home) {
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => p.display().to_string(),
    }
}

/// The power file as crate::power last read it: (on AC, battery percent); None without a battery.
fn read_power() -> Option<(bool, u8)> {
    let r = crate::power::reading()?;
    Some((r.ac, r.percent?.min(100) as u8))
}

/// Runs a program and waits (at most 10 s) for it to succeed.
fn run(prog: &str, args: &[&str]) -> Result<(), String> {
    let mut c = std::process::Command::new(prog);
    crate::childenv::for_app(&mut c).args(args).stdin(std::process::Stdio::null());
    crate::actions::run_with_timeout(c, Duration::from_secs(10)).map(|_| ())
}

/// Starts a program in its own session without waiting for it (os-ctl power lock blocks until unlock).
pub(crate) fn detach(prog: &str, args: &[&str]) -> Result<(), String> {
    let mut c = std::process::Command::new("setsid");
    crate::childenv::for_app(&mut c).arg("-f").arg(prog).args(args).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    let mut child = c.spawn().map_err(|e| format!("{prog}: {e}"))?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

/// The ledger's undo of a rule's file move: the file goes back (never over a file that appeared there).
pub(crate) fn undo_move(from: &str, to: &str) -> Result<(), String> {
    let home = crate::home_dir();
    fileop::undo_move(&fileop::Done { from: from.into(), to: to.into() }, &home)
}

/// The ledger's undo of a rule's copy: the copy goes to the attic.
pub(crate) fn undo_copy(path: &str) -> Result<(), String> {
    crate::attic::discard(Path::new(path), "an automation's copy, undone").map(|_| ()).map_err(|e| e.to_string())
}

impl Shell {
    /// Starts the engine thread on the window view.
    pub(crate) fn start_rules(&mut self) {
        self.rules = Some(Rules::start(self.ws.active.handle()));
    }

    pub(crate) fn rules_input(&mut self, input: Input) {
        if let Some(r) = &self.rules {
            r.send(input);
        }
    }

    /// `/rules-event idle|resume` (hypridle through os-ctl), `/rule-run <id>` (Settings' RUN NOW).
    pub(crate) fn rules_command(&mut self, cmd: &str) {
        let (verb, arg) = cmd.split_once(' ').map_or((cmd, ""), |(v, a)| (v, a.trim()));
        match (verb, arg) {
            ("/rules-event", "idle") => self.rules_input(Input::Event(Event::Idle)),
            ("/rules-event", "resume") => self.rules_input(Input::Event(Event::Resume)),
            ("/rule-run", id) if os_rules::model::id_ok(id) => self.rules_input(Input::RunNow(id.to_string())),
            _ => log::warn!("[rules] unknown command: {cmd}"),
        }
    }

    /// Does what the engine thread handed over. True when something visible changed.
    pub(crate) fn tick_rules(&mut self) -> bool {
        let mut msgs = Vec::new();
        if let Some(r) = &self.rules {
            while let Ok(m) = r.rx.try_recv() {
                msgs.push(m);
            }
        }
        let changed = !msgs.is_empty();
        for m in msgs {
            match m {
                Ui::Notify { rule, title, text, quiet } => {
                    let v = json!({ "app": i18n::t("rules_app"), "title": title.unwrap_or(rule), "text": text, "level": if quiet { "quiet" } else { "normal" } });
                    self.agent_notice(&v.to_string());
                }
                Ui::Tile { op, id } => self.rule_tile(&op, &id),
                Ui::Launch(app) => {
                    let found = self.island.launcher.app_by_id(&app).or_else(|| self.island.launcher.app_for_class(&app));
                    match found {
                        Some(e) => crate::apps::spawn(&if e.terminal { format!("os-term -e {}", crate::launcher::quote(&e.exec)) } else { e.exec.clone() }),
                        None => log::warn!("[rules] no app {app}"),
                    }
                }
                Ui::Dnd(on) => self.set_dnd(on),
                Ui::Agent { id, rule, prompt, data, job } => self.queue_job(id, rule, prompt, data, job),
                Ui::Activity(json) => self.activity_command(&json),
                Ui::Ledger { call, target, undo } => self.ledger_rule(call, target, undo),
            }
        }
        changed
    }

    fn rule_tile(&mut self, op: &str, id: &str) {
        if !self.canvas.views.contains_key(id) {
            log::warn!("[rules] no tile {id}");
            return;
        }
        match op {
            "refresh" => {
                self.sources.refresh_now(id);
            }
            "open" => {
                self.open_tile(id);
            }
            "pin" | "unpin" => {
                if self.canvas.keep.is_pinned(id) != (op == "pin") {
                    self.canvas.keep.toggle_pin(id);
                }
            }
            "retire" => {
                self.canvas.retire(id, "retired by an automation");
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workspaces_by_number_name_or_label() {
        let defs = crate::workspaces::parse_defs(&json!({ "workspaces": [
            { "name": "work", "index": 1, "label": { "en": "Work", "tr": "İş" } },
            { "name": "fun", "index": 3, "label": { "en": "Fun", "tr": "Eğlence" } } ] }));
        assert_eq!(workspace_index("fun", &defs), Some(3));
        assert_eq!(workspace_index("Eğlence", &defs), Some(3));
        assert_eq!(workspace_index("WORK", &defs), Some(1));
        assert_eq!(workspace_index("4", &defs), Some(4));
        assert_eq!(workspace_index("12", &defs), None);
        assert_eq!(workspace_index("play", &defs), None);
    }

    #[test]
    fn polls_only_what_has_no_event() {
        let r = |t: serde_json::Value| Rule::parse(&json!({ "name": "x", "trigger": t, "actions": [ { "type": "notify", "text": "x" } ] }), Path::new("/home/u")).unwrap();
        let timed = r(json!({ "type": "time", "at": "09:00" }));
        assert_eq!(poll_every(&[timed.clone(), r(json!({ "type": "login" }))], false), None, "at rest: no poll at all");
        assert_eq!(poll_every(&[timed.clone()], true), Some(DIR_EVERY), "a missing folder is looked for");
        assert_eq!(poll_every(&[r(json!({ "type": "battery", "below": 20 }))], false), None, "the battery is evented");
        assert_eq!(poll_every(&[r(json!({ "type": "network", "up": false }))], false), Some(NET_EVERY));
        let mut off = r(json!({ "type": "network", "up": false }));
        off.enabled = false;
        assert_eq!(poll_every(&[off], false), None, "an off rule needs nothing");
        let late = Local::now().date_naive().and_hms_opt(23, 59, 0).unwrap().and_local_timezone(Local).earliest().unwrap();
        assert!(ms_to_midnight(&late).is_some_and(|ms| (0..=3_660_000).contains(&ms)));
    }

    #[test]
    fn home_paths_with_a_tilde() {
        assert_eq!(tilde(Path::new("/home/u/Documents/PDF"), Path::new("/home/u")), "~/Documents/PDF");
        assert_eq!(tilde(Path::new("/srv/x"), Path::new("/home/u")), "/srv/x");
    }

    #[test]
    fn every_string_is_translated() {
        for k in ["rules_app", "rule_failed", "rule_stopped", "automation", "task_name_automation"] {
            assert!(!i18n::t(k).is_empty() && i18n::t(k) != k, "{k}");
        }
    }
}
