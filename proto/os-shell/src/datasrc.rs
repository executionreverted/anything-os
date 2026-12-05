//! Data-bound tiles: the agent sets up a tile once with a `source`; the OS keeps it fresh without the agent.
//!   source: {"url": "https://...", "every": 600, "headers": {"X-Key": "${MY_KEY}"}}
//!        or {"command": "os-health", "every": 60}
//!        or {"media": true, "player": "spotify"}     (the now-playing state of an MPRIS player)
//!        or {"file": "~/notes/x.md", "every": 30}    (a text file under ~ as {text, lines, tail, count},
//!           a .json file as itself; no hidden folders but ~/.config/os/, see os_genui::ops::home_file)
//!        or {"windows": true}                        (open windows: {windows: [{class, title, workspace}],
//!           count, active})
//!        or {"collection": "expenses", "where": "…", "sort": "-date", "limit": 20}   (os-collections: {records,
//!           count, total, sum}; read again as soon as anyone writes the collection while such a tile is on
//!           screen: [`CollectionWatch`] waits on inotify off the UI thread)
//!        or {"watch": "~/notes/todo.md"}             (a file as `file` reads it, read again the moment it
//!           changes: [`PathWatch`], inotify on its folder)
//!        or {"watch": "~/Downloads"}                 (a folder: {entries: [{name, dir, size, modified}],
//!           count, files, folders}, newest first, no hidden entries; also followed by inotify)
//!        or {"notes": "recent" | "daily" | "graph"} (the notes vault, os-notes tiles.rs; vault.rs keeps a
//!           daily note tile and its file in step)
//!        or {"calendar": "upcoming", "days": 14}   (the events of every calendar and the pending reminders
//!           of the next days, by time: {items: [{at, end, text, all_day, kind}]}, os-calendar sources.rs)
//!        or {"watch": ["df", "-h", "/"], "every": 10} (a read-only command's output, os-genui action.rs
//!           `check_read`; at least every 2 s, only while its tile is on screen)
//! Spec strings bind to the fetched JSON with {{path|filter}} (e.g. {{current.temperature_2m|round}},
//! {{hourly|pluck:temp|take:24}}); a string that is exactly "{{path}}" becomes the raw value.
//! ${NAME} in urls and headers is filled from the environment (secrets.env), never stored, and only for a
//! host the user allowed for that name on the tile (secretgate.rs: ALLOW names the secret and the host;
//! the values stay out of errors, logs and the tile's data). A command
//! runs as written (no ${NAME}), without the API keys in its environment and with no_new_privs, and
//! only a plain read-only argv or a command the user allowed on its tile runs at all (cmdgate.rs).
//! The clipboard is never a source: a tile reads it only when the user presses its key (the `paste`
//! operation, tileapps.rs), so nothing copied shows on the desktop by itself.
//!
//! Refresh intervals (`every`, seconds): urls 30..86400 (default 600); local sources (command, media)
//! 1..86400 (defaults 600 and 1). A tile is near when it is in the desktop's band (on screen or
//! within a screen of it, see deskmotion.rs `band`) and the desktop is not covered by windows. A
//! source faster than [`SLOW`] polls only while its tile is near, so a hidden media tile costs
//! nothing; a slower one keeps polling while its tile is not near, [`FAR_FACTOR`] times less often,
//! and catches up as soon as it comes near (a desktop of many tiles does not poll them all). Runs
//! never overlap, and a command is killed after [`COMMAND_TIMEOUT`] (or its interval, if longer).
use crate::media;
use crate::wake::{channel, Sender};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

/// Sources at least this slow keep polling while hidden (they are cheap and should not go stale).
pub const SLOW: Duration = Duration::from_secs(30);
/// A slow source whose tile is not near polls this many times less often.
pub const FAR_FACTOR: u32 = 8;
const COMMAND_TIMEOUT: Duration = Duration::from_secs(10);

pub struct SourceState {
    pub data: Option<Value>,
    /// The collection a `collection` source reads.
    collection: Option<String>,
    pub last_ok: Option<Instant>,
    pub error: Option<String>,
    next_at: Instant,
    in_flight: bool,
    signature: String,
}

pub struct Sources {
    pub states: HashMap<String, SourceState>,
    /// Notices collection writes by any process while a collection tile is on screen.
    watch: Option<CollectionWatch>,
    /// Where the collections are (os_collections::dir(); a scratch folder in tests).
    collections: std::path::PathBuf,
    tx: Sender<(String, Result<Value, String>)>,
    rx: Receiver<(String, Result<Value, String>)>,
    /// When the next fetch is due (a deadline of the state loop).
    next_due: Option<Instant>,
    /// The tiles on screen at the last tick, kept while a fast source waits for its tile to show: a
    /// frame that shows another set wakes the state loop (surfaces.rs).
    pub waiting_on: Option<HashSet<String>>,
    /// The folders `watch` path sources follow, by tile, and the tiles whose folder changed.
    paths: HashMap<String, PathWatch>,
    path_tx: Sender<String>,
    path_rx: Receiver<String>,
    /// Tiles whose new data replaced older data at the last tick (not a first load, not a failure):
    /// the change bloom's trigger (bloom.rs).
    pub updated: Vec<String>,
}

/// A url source: its secrets only to the hosts allowed for them (secretgate.rs).
fn fetch_url(source: &Value, url: &str) -> Result<Value, String> {
    let refs = crate::secretgate::refs_of(source)?;
    if !crate::secretgate::pending(source)?.is_empty() {
        return Err(crate::secretgate::NEEDS_APPROVAL.into());
    }
    let mut names: Vec<&str> = refs.iter().map(|r| r.name.as_str()).collect();
    names.dedup();
    let values: Vec<(String, String)> = names.iter().map(|n| (n.to_string(), std::env::var(n).unwrap_or_default())).collect();
    let fill = |s: &str| crate::secretgate::fill(s, &values);
    let full = fill(url);
    if !(full.starts_with("https://") || full.starts_with("http://")) {
        return Err("url must be http(s)".into());
    }
    // A redirect would take the secret on to a host nobody allowed.
    let agent = if refs.is_empty() { ureq::agent() } else { ureq::AgentBuilder::new().redirects(0).build() };
    let mut req = agent.get(&full).timeout(Duration::from_secs(15)).set("User-Agent", "llm-first-os/0.1");
    if !refs.is_empty() {
        // The host ureq connects to must be the one the pair names (the policy read it from the text).
        let host = req.request_url().map(|u| u.host().to_string()).map_err(|_| "the url cannot be read".to_string())?;
        if !refs.iter().all(|r| crate::secretgate::same_host(&r.host, &host)) {
            return Err("the url's host is not the one its secret is allowed for".into());
        }
    }
    if let Some(h) = source["headers"].as_object() {
        for (k, v) in h {
            req = req.set(k, &fill(v.as_str().unwrap_or("")));
        }
    }
    let resp = req.call().map_err(|e| match e {
        // Only the status or the kind of failure: ureq's message carries the url, values and all.
        ureq::Error::Status(code, _) if !refs.is_empty() => format!("HTTP {code}"),
        ureq::Error::Transport(t) if !refs.is_empty() => t.kind().to_string(),
        e => e.to_string(),
    })?;
    let body = resp.into_string().map_err(|e| crate::secretgate::scrub(&e.to_string(), &values))?;
    let mut data = parse_body(&body);
    crate::secretgate::scrub_value(&mut data, &values);
    Ok(data)
}

fn parse_body(body: &str) -> Value {
    serde_json::from_str(body).unwrap_or_else(|_| serde_json::json!({ "text": body.trim() }))
}

fn fetch(source: &Value, collections: &std::path::Path) -> Result<Value, String> {
    if let Some(url) = source["url"].as_str() {
        fetch_url(source, url)
    } else if let Some(cmd) = source["command"].as_str() {
        let mut run = match crate::cmdgate::gate(cmd) {
            crate::cmdgate::Gate::Read(argv) => {
                let mut c = std::process::Command::new(&argv[0]);
                c.args(&argv[1..]);
                c
            }
            crate::cmdgate::Gate::Approved => {
                let mut c = std::process::Command::new("sh");
                c.args(["-c", cmd]);
                c
            }
            crate::cmdgate::Gate::Ask => return Err(crate::cmdgate::NEEDS_APPROVAL.into()),
        };
        crate::childenv::for_agent(&mut run);
        #[cfg(unix)]
        crate::childenv::no_new_privs(&mut run);
        let out = crate::actions::run_with_timeout(run, COMMAND_TIMEOUT.max(every(source)))?;
        Ok(parse_body(&String::from_utf8_lossy(&out)))
    } else if is_media(source) {
        media::now_playing(source["player"].as_str())
    } else if let Some(f) = source["file"].as_str() {
        read_file(f)
    } else if source["windows"].as_bool() == Some(true) {
        windows()
    } else if source.get("notes").is_some_and(Value::is_string) {
        os_notes::tiles::data(&os_notes::Vault::open(), source, chrono::Local::now().date_naive())
    } else if source.get("calendar").is_some_and(Value::is_string) {
        Ok(calendar(source, &crate::home_dir(), chrono::Local::now().naive_local()))
    } else if let Some(w) = source.get("watch").filter(|w| !w.is_null()) {
        watch(w)
    } else if let Some(name) = source["collection"].as_str() {
        let q = os_collections::Query::from_json(source)?;
        os_collections::Store::at(collections).query(name, &q, os_collections::Clock::now())
    } else {
        Err("source needs a url, a command, media, a file, the windows, a collection or the calendar".into())
    }
}

/// Calendar events this many days ahead at most, and items listed at most.
const CALENDAR_DAYS_MAX: u64 = 60;
const CALENDAR_ITEMS: usize = 20;

/// A `calendar` source: what is coming up (os_calendar::sources::upcoming).
fn calendar(source: &Value, home: &std::path::Path, now: chrono::NaiveDateTime) -> Value {
    let days = source["days"].as_u64().unwrap_or(14).clamp(1, CALENDAR_DAYS_MAX);
    os_calendar::sources::upcoming(home, now, days, CALENDAR_ITEMS)
}

/// A `watch` source: a file or a folder under ~, or a read-only command's output.
fn watch(w: &Value) -> Result<Value, String> {
    if let Some(path) = w.as_str() {
        let rest = os_genui::ops::home_file(path.trim_end_matches('/'))?;
        let full = crate::home_dir().join(&rest);
        if !full.is_dir() {
            return read_file(path);
        }
        let entries = std::fs::read_dir(&full).map_err(|e| e.to_string())?;
        let list = entries
            .flatten()
            .take(5000)
            .filter_map(|e| {
                let meta = e.metadata().ok()?;
                let modified = meta.modified().ok()?.duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
                Some((e.file_name().to_string_lossy().into_owned(), meta.is_dir(), meta.len(), modified))
            })
            .collect();
        return Ok(os_genui::ops::dir_data(list));
    }
    let argv: Vec<String> = w.as_array().into_iter().flatten().filter_map(|a| a.as_str().map(str::to_string)).collect();
    let run = os_genui::action::check_read(&argv)?;
    let mut cmd = std::process::Command::new(&run.argv[0]);
    crate::childenv::for_app(&mut cmd).args(run.argv[1..].iter().map(|a| match a.strip_prefix("~/") {
        Some(rest) => crate::home_dir().join(rest).to_string_lossy().into_owned(),
        None if a == "~" => crate::home_dir().to_string_lossy().into_owned(),
        None => a.clone(),
    }));
    if os_genui::action::is_gh(&run.argv) {
        // A gh read that fails is data, not an error: the tile says gh is missing, signed out or rate limited.
        let out = crate::actions::run_with_timeout(cmd, Duration::from_secs(os_genui::action::GH_TIMEOUT_S));
        return Ok(out.map_or_else(|why| os_genui::action::gh_error_data(&why), |o| parse_body(&String::from_utf8_lossy(&o))));
    }
    let out = crate::actions::run_with_timeout(cmd, Duration::from_secs(3))?;
    Ok(parse_body(&String::from_utf8_lossy(&out)))
}

/// The folder whose changes a `watch` path source follows: the folder itself, or a file's folder.
fn watched_dir(source: &Value) -> Option<std::path::PathBuf> {
    let path = source.get("watch")?.as_str()?;
    let full = crate::home_dir().join(os_genui::ops::home_file(path.trim_end_matches('/')).ok()?);
    if full.is_dir() {
        Some(full)
    } else {
        full.parent().filter(|p| p.is_dir()).map(std::path::Path::to_path_buf)
    }
}

/// Runs a local program (argv) for a source, with a short timeout.
fn local(argv: &[&str]) -> Result<Vec<u8>, String> {
    let mut cmd = std::process::Command::new(argv[0]);
    crate::childenv::for_app(&mut cmd).args(&argv[1..]);
    crate::actions::run_with_timeout(cmd, Duration::from_secs(2))
}

/// The open windows (Hyprland), and the focused one's class.
fn windows() -> Result<Value, String> {
    let clients: Value = serde_json::from_slice(&local(&["hyprctl", "clients", "-j"])?).map_err(|e| e.to_string())?;
    let active: Value = local(&["hyprctl", "activewindow", "-j"]).ok().and_then(|o| serde_json::from_slice(&o).ok()).unwrap_or(Value::Null);
    let windows: Vec<Value> = clients
        .as_array()
        .into_iter()
        .flatten()
        .filter(|c| c["mapped"].as_bool() != Some(false) && c["class"].as_str().is_some_and(|s| !s.is_empty()))
        .map(|c| serde_json::json!({ "class": c["class"], "title": c["title"], "workspace": c["workspace"]["name"] }))
        .collect();
    Ok(serde_json::json!({ "count": windows.len(), "windows": windows, "active": active["class"].as_str().unwrap_or("") }))
}

/// A small file under ~ (os_genui::ops::file_data). A file not made yet reads as empty, so a notes
/// tile works before its first line.
fn read_file(path: &str) -> Result<Value, String> {
    let rest = os_genui::ops::home_file(path)?;
    let full = crate::home_dir().join(&rest);
    let text = match std::fs::metadata(&full) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e.to_string()),
        Ok(meta) if !meta.is_file() || meta.len() > os_genui::ops::FILE_MAX => return Err("not a small file".into()),
        Ok(_) => std::fs::read_to_string(&full).map_err(|e| e.to_string())?,
    };
    Ok(os_genui::ops::file_data(&rest, &text))
}

fn is_media(source: &Value) -> bool {
    source["media"].as_bool() == Some(true)
}

/// The refresh interval: urls at least 30 s, local sources (command, media) at least 1 s.
pub fn every(source: &Value) -> Duration {
    let (min, default) = if source.get("url").is_some() {
        (30, 600)
    } else if is_media(source) {
        (1, 1)
    } else if source.get("file").is_some() {
        (5, 30)
    } else if source.get("windows").is_some() {
        (2, 5)
    } else if source.get("notes").is_some() {
        // Today's note follows Obsidian's saves within seconds; the vault walks are slower.
        (5, if source["notes"] == "daily" { 5 } else { 60 })
    } else if source.get("collection").is_some() {
        // Writes are noticed at once (the watcher); this only re-reads now and then.
        (60, 3600)
    } else if source.get("calendar").is_some() {
        // Local files: the sync brings changes every 10 minutes, the dropdown and the agent write at once.
        (30, 300)
    } else if source.get("watch").is_some_and(Value::is_string) {
        // inotify reads it again as it changes; this is the safety net.
        (60, 600)
    } else if source.get("watch").is_some_and(|w| w.get(0).is_some_and(|p| p == "gh")) {
        // GitHub's rate limit: never faster than every two minutes.
        (os_genui::action::GH_MIN_EVERY, 300)
    } else if source.get("watch").is_some() {
        (2, 10)
    } else {
        (1, 600)
    };
    Duration::from_secs(source["every"].as_u64().unwrap_or(default).clamp(min, 86_400))
}

/// The last good data is older than 3x the source's refresh interval (or it never arrived).
pub fn is_stale(st: &SourceState, source: &Value) -> bool {
    match st.last_ok {
        Some(t) => t.elapsed() > (every(source) * 3).max(SLOW),
        None => st.error.is_some(),
    }
}

impl Sources {
    pub fn new() -> Self {
        Self::with_collections(os_collections::dir())
    }

    fn with_collections(collections: std::path::PathBuf) -> Self {
        let (tx, rx) = channel();
        let (path_tx, path_rx) = channel();
        Self { states: HashMap::new(), watch: None, collections, tx, rx, next_due: None, waiting_on: None, paths: HashMap::new(), path_tx, path_rx, updated: Vec::new() }
    }

    /// Re-reads every tile bound to this collection now (a tile wrote it).
    pub fn refresh_collection(&mut self, name: &str) {
        for st in self.states.values_mut().filter(|st| st.collection.as_deref() == Some(name)) {
            st.next_at = Instant::now();
            self.next_due = Some(st.next_at);
        }
    }

    /// Follows collection writes while a collection tile is on screen: the watch starts (its first
    /// report names every collection, so what was written while none showed is read again) and stops
    /// with them. Tiles of a collection someone changed read it again.
    fn watch_collections(&mut self, sources: &BTreeMap<String, Value>, visible: &HashSet<String>) {
        let wanted = sources.iter().any(|(id, s)| s["collection"].is_string() && visible.contains(id));
        if wanted != self.watch.is_some() {
            self.watch = wanted.then(|| CollectionWatch::start(self.collections.clone()));
        }
        let names: Vec<String> = self.watch.iter().flat_map(|w| w.rx.try_iter()).flatten().collect();
        for name in names {
            self.refresh_collection(&name);
        }
    }

    /// Follows the folders of `watch` path sources (on screen or not: a local read is cheap), and reads
    /// a tile again when its folder changed.
    fn watch_paths(&mut self, sources: &BTreeMap<String, Value>) {
        let wanted: HashMap<&String, std::path::PathBuf> = sources.iter().filter_map(|(id, s)| Some((id, watched_dir(s)?))).collect();
        self.paths.retain(|id, w| wanted.get(id) == Some(&w.dir));
        for (id, dir) in wanted {
            if !self.paths.contains_key(id) {
                if let Some(w) = PathWatch::start(id.clone(), dir, self.path_tx.clone()) {
                    self.paths.insert(id.clone(), w);
                }
            }
        }
        let ids: Vec<String> = self.path_rx.try_iter().collect();
        for id in ids {
            self.refresh_now(&id);
        }
    }

    /// Schedules an immediate refetch. Returns false if the tile has no source.
    pub fn refresh_now(&mut self, id: &str) -> bool {
        match self.states.get_mut(id) {
            Some(st) => {
                st.next_at = Instant::now();
                self.next_due = Some(st.next_at);
                true
            }
            None => false,
        }
    }

    /// When the next fetch is due.
    pub fn wake_at(&self) -> Option<Instant> {
        self.next_due
    }

    /// Starts due fetches (each on its own thread) and collects finished ones. Fast sources start
    /// only when their tile is in `visible` (near), slow ones far less often when it is not. Returns
    /// ids whose data changed (the tile redraws).
    pub fn tick(&mut self, sources: &BTreeMap<String, Value>, visible: &HashSet<String>) -> Vec<String> {
        let now = Instant::now();
        self.states.retain(|id, _| sources.contains_key(id));
        for (id, source) in sources {
            let signature = source.to_string();
            let st = self.states.entry(id.clone()).or_insert(SourceState {
                data: None,
                collection: None,
                last_ok: None,
                error: None,
                next_at: now,
                in_flight: false,
                signature: signature.clone(),
            });
            if st.signature != signature {
                // The agent changed the source: refetch right away.
                st.signature = signature;
                st.next_at = now;
            }
            st.collection = source["collection"].as_str().map(str::to_string);
            let interval = every(source);
            if due(st, now, interval, visible.contains(id)) {
                st.in_flight = true;
                st.next_at = now + interval;
                let (tx, id, source, root) = (self.tx.clone(), id.clone(), source.clone(), self.collections.clone());
                std::thread::spawn(move || {
                    let _ = tx.send((id, fetch(&source, &root)));
                });
            }
        }
        self.watch_collections(sources, visible);
        self.watch_paths(sources);
        let mut changed = Vec::new();
        self.updated.clear();
        while let Ok((id, result)) = self.rx.try_recv() {
            let Some(st) = self.states.get_mut(&id) else { continue };
            st.in_flight = false;
            match result {
                Ok(data) => {
                    if st.data.as_ref() != Some(&data) {
                        changed.push(id.clone());
                        if st.data.is_some() {
                            self.updated.push(id.clone());
                        }
                    }
                    st.data = Some(data);
                    st.last_ok = Some(Instant::now());
                    st.error = None;
                }
                Err(e) => {
                    log::warn!("[source] {id}: {e}");
                    if st.error.is_none() {
                        changed.push(id.clone());
                    }
                    st.error = Some(e);
                }
            }
        }
        // What is due next (a fetch in flight wakes the loop when it ends); a source whose tile is not
        // near waits for it to come near (a fast one) or polls slowly until then.
        let mut waiting = false;
        self.next_due = None;
        for (id, st) in self.states.iter().filter(|(_, st)| !st.in_flight) {
            match sources.get(id) {
                Some(source) if visible.contains(id) || every(source) >= SLOW => {
                    let near = visible.contains(id);
                    let at = due_at(st, every(source), near);
                    self.next_due = Some(self.next_due.map_or(at, |t| t.min(at)));
                    // A slow source polling slowly catches up when its tile comes near.
                    waiting |= !near;
                }
                _ => waiting = true,
            }
        }
        self.waiting_on = waiting.then(|| visible.clone());
        changed
    }
}

/// A thread that waits for writes to the collections folder (inotify; a slow poll where there is none)
/// and sends the names of the collections that changed. It stops when this is dropped.
pub struct CollectionWatch {
    rx: Receiver<Vec<String>>,
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    waiter: std::sync::Arc<Waiter>,
}

impl CollectionWatch {
    fn start(root: std::path::PathBuf) -> Self {
        let (tx, rx) = channel();
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let waiter = std::sync::Arc::new(Waiter::new());
        let (flag, wait) = (stop.clone(), waiter.clone());
        std::thread::spawn(move || {
            let _ = std::fs::create_dir_all(&root);
            wait.watch(&root);
            // Made first: a write after this is seen; the first report re-reads every collection.
            let mut watcher = os_collections::Watcher::new(&root);
            if tx.send(os_collections::Store::at(&root).names()).is_err() {
                return;
            }
            loop {
                wait.next();
                if flag.load(std::sync::atomic::Ordering::Relaxed) {
                    break;
                }
                let names = watcher.changed();
                if !names.is_empty() && tx.send(names).is_err() {
                    break;
                }
            }
        });
        Self { rx, stop, waiter }
    }
}

impl Drop for CollectionWatch {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
        self.waiter.wake();
    }
}

/// A thread that waits for changes in one folder (a `watch` source's) and sends its tile's id. Only
/// where inotify is: elsewhere the source's interval reads it again. It stops when this is dropped.
pub struct PathWatch {
    dir: std::path::PathBuf,
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    waiter: std::sync::Arc<Waiter>,
}

impl PathWatch {
    fn start(id: String, dir: std::path::PathBuf, tx: Sender<String>) -> Option<Self> {
        if !cfg!(target_os = "linux") {
            return None;
        }
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let waiter = std::sync::Arc::new(Waiter::new());
        waiter.watch(&dir);
        let (flag, wait) = (stop.clone(), waiter.clone());
        std::thread::spawn(move || loop {
            wait.next();
            if flag.load(std::sync::atomic::Ordering::Relaxed) || tx.send(id.clone()).is_err() {
                break;
            }
        });
        Some(Self { dir, stop, waiter })
    }
}

impl Drop for PathWatch {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
        self.waiter.wake();
    }
}

/// What the watch thread sleeps on: inotify on the collections folder and a pipe that wakes it to stop.
#[cfg(target_os = "linux")]
struct Waiter {
    notify: i32,
    /// The pipe's (read, write) ends.
    pipe: [i32; 2],
}

#[cfg(target_os = "linux")]
impl Waiter {
    fn new() -> Self {
        let mut pipe = [-1i32; 2];
        // SAFETY: plain syscalls; pipe2 fills a two-int array.
        unsafe {
            if libc::pipe2(pipe.as_mut_ptr(), libc::O_CLOEXEC) != 0 {
                pipe = [-1, -1];
            }
            Waiter { notify: libc::inotify_init1(libc::IN_CLOEXEC), pipe }
        }
    }

    /// Watches the folder: record and schema replacements, journal appends, removals.
    fn watch(&self, root: &std::path::Path) {
        use std::os::unix::ffi::OsStrExt;
        let Ok(path) = std::ffi::CString::new(root.as_os_str().as_bytes()) else { return };
        let mask = libc::IN_CLOSE_WRITE | libc::IN_MOVED_TO | libc::IN_DELETE | libc::IN_ONLYDIR;
        // SAFETY: a NUL-terminated path that lives for the call.
        unsafe { libc::inotify_add_watch(self.notify, path.as_ptr(), mask) };
    }

    /// Blocks until the folder changed (a burst of events is read at once) or `wake`; without inotify
    /// it sleeps a while instead.
    fn next(&self) {
        let mut fds = [libc::pollfd { fd: self.notify, events: libc::POLLIN, revents: 0 }, libc::pollfd { fd: self.pipe[0], events: libc::POLLIN, revents: 0 }];
        // SAFETY: polls two descriptors this owns, with no timeout.
        if self.notify < 0 || self.pipe[0] < 0 || unsafe { libc::poll(fds.as_mut_ptr(), 2, -1) } < 0 {
            std::thread::sleep(Duration::from_secs(2));
            return;
        }
        if fds[0].revents & libc::POLLIN != 0 {
            let mut buf = [0u8; 4096];
            // SAFETY: one read into a local buffer of its length.
            unsafe { libc::read(self.notify, buf.as_mut_ptr() as *mut libc::c_void, buf.len()) };
        }
    }

    fn wake(&self) {
        // SAFETY: writes one byte to the pipe this owns.
        unsafe { libc::write(self.pipe[1], [1u8].as_ptr() as *const libc::c_void, 1) };
    }
}

#[cfg(target_os = "linux")]
impl Drop for Waiter {
    fn drop(&mut self) {
        for fd in [self.notify, self.pipe[0], self.pipe[1]] {
            if fd >= 0 {
                // SAFETY: closes descriptors this owns, once.
                unsafe { libc::close(fd) };
            }
        }
    }
}

/// Where there is no inotify, the watch thread looks every half second.
#[cfg(not(target_os = "linux"))]
struct Waiter;

#[cfg(not(target_os = "linux"))]
impl Waiter {
    fn new() -> Self {
        Waiter
    }
    fn watch(&self, _root: &std::path::Path) {}
    fn next(&self) {
        std::thread::sleep(Duration::from_millis(500));
    }
    fn wake(&self) {}
}

/// Should a fetch start now? Never while one runs; fast sources only while their tile is near; slow
/// ones at their pace while it is near, `FAR_FACTOR` times slower while it is not (a source that has
/// never answered fetches at once either way).
fn due(st: &SourceState, now: Instant, interval: Duration, visible: bool) -> bool {
    !st.in_flight && (visible || interval >= SLOW) && now >= due_at(st, interval, visible)
}

/// When a source's next fetch is due (for a fast one whose tile is not near: when it comes near).
fn due_at(st: &SourceState, interval: Duration, near: bool) -> Instant {
    let fresh = st.data.is_none() && st.error.is_none();
    if near || fresh {
        st.next_at
    } else {
        st.next_at + interval * (FAR_FACTOR - 1)
    }
}

/// Returns the spec with {{...}} placeholders filled from `data` ("…" while there is no data yet), the
/// tile's `state` and the clock. The binding syntax and filters are os-genui's (see os_genui::bind).
pub fn bind(spec: &Value, data: Option<&Value>, state: Option<&Value>) -> Value {
    os_genui::bind::bind(spec, data, state, crate::canvas::genui_lang())
}

/// Short "time ago" label in whole minutes (5m, 2h); None under a minute. Minutes only, so the
/// desktop needs no per-second redraw to keep it true.
pub fn ago(since: Instant) -> Option<String> {
    let s = since.elapsed().as_secs();
    if s < 60 {
        None
    } else if s < 3600 {
        Some(format!("{}m", s / 60))
    } else {
        Some(format!("{}h", s / 3600))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn urls_stay_slow_local_sources_may_be_fast() {
        assert_eq!(every(&json!({ "url": "https://x", "every": 1 })), Duration::from_secs(30));
        assert_eq!(every(&json!({ "url": "https://x" })), Duration::from_secs(600));
        assert_eq!(every(&json!({ "command": "date", "every": 1 })), Duration::from_secs(1));
        assert_eq!(every(&json!({ "command": "date", "every": 0 })), Duration::from_secs(1));
        assert_eq!(every(&json!({ "command": "date" })), Duration::from_secs(600));
        assert_eq!(every(&json!({ "media": true })), Duration::from_secs(1));
        assert_eq!(every(&json!({ "media": true, "every": 5 })), Duration::from_secs(5));
        assert_eq!(every(&json!({ "command": "x", "every": 999_999 })), Duration::from_secs(86_400));
        assert_eq!(every(&json!({ "windows": true, "every": 1 })), Duration::from_secs(2));
        assert_eq!(every(&json!({ "windows": true })), Duration::from_secs(5));
        assert_eq!(every(&json!({ "watch": ["df", "-h"], "every": 1 })), Duration::from_secs(2));
        assert_eq!(every(&json!({ "watch": "~/notes" })), Duration::from_secs(600));
        // GitHub's rate limit: a gh source is never faster than every two minutes.
        assert_eq!(every(&json!({ "watch": ["gh", "api", "/notifications"], "every": 5 })), Duration::from_secs(120));
        assert_eq!(every(&json!({ "watch": ["gh", "api", "/notifications"] })), Duration::from_secs(300));
        assert_eq!(every(&json!({ "calendar": "upcoming", "every": 1 })), Duration::from_secs(30));
        assert_eq!(every(&json!({ "calendar": "upcoming" })), Duration::from_secs(300));
    }

    #[test]
    fn the_calendar_source_lists_what_is_coming_up() {
        let home = std::env::temp_dir().join(format!("os-datasrc-cal-{}", std::process::id()));
        std::fs::create_dir_all(home.join(".local/share/os")).unwrap();
        std::fs::write(home.join(".local/share/os/calendar.ics"), "BEGIN:VEVENT\nDTSTART;VALUE=DATE:20261210\nSUMMARY:Far\nEND:VEVENT\nBEGIN:VEVENT\nDTSTART;VALUE=DATE:20261205\nSUMMARY:Soon\nEND:VEVENT\n").unwrap();
        let now = chrono::NaiveDate::from_ymd_opt(2026, 12, 4).unwrap().and_hms_opt(9, 0, 0).unwrap();
        let texts = |v: Value| v["items"].as_array().unwrap().iter().map(|i| i["text"].as_str().unwrap().to_string()).collect::<Vec<_>>();
        assert_eq!(texts(calendar(&json!({ "calendar": "upcoming" }), &home, now)), ["Soon", "Far"]);
        assert_eq!(texts(calendar(&json!({ "calendar": "upcoming", "days": 3 }), &home, now)), ["Soon"], "only the days asked for");
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn fast_sources_poll_only_when_visible_and_never_overlap() {
        let now = Instant::now();
        let mut st = SourceState { data: None, collection: None, last_ok: None, error: None, next_at: now, in_flight: false, signature: String::new() };
        let fast = Duration::from_secs(1);
        assert!(due(&st, now, fast, true));
        assert!(!due(&st, now, fast, false));
        assert!(due(&st, now, SLOW, false), "slow sources keep polling while hidden (the first fetch at once)");
        st.in_flight = true;
        assert!(!due(&st, now, fast, true));
        st.in_flight = false;
        st.next_at = now + fast;
        assert!(!due(&st, now, fast, true));
    }

    #[test]
    fn slow_sources_far_from_the_viewport_poll_far_less_and_catch_up_when_near() {
        let now = Instant::now();
        let mut st = SourceState { data: Some(Value::Null), collection: None, last_ok: None, error: None, next_at: now, in_flight: false, signature: String::new() };
        let url = Duration::from_secs(600);
        assert!(due(&st, now, url, true), "near: at its own pace");
        assert!(!due(&st, now, url, false), "not near: waits");
        assert!(!due(&st, now + url * (FAR_FACTOR - 2), url, false));
        assert!(due(&st, now + url * (FAR_FACTOR - 1), url, false), "{FAR_FACTOR} times less often");
        // Scrolled near again after its interval: at once.
        assert!(due(&st, now + url, url, true));
        // An error is an answer too: it waits like data.
        st.data = None;
        st.error = Some("down".into());
        assert!(!due(&st, now, url, false));
    }

    #[test]
    fn a_collection_tile_follows_writes_from_anywhere() {
        let root = std::env::temp_dir().join(format!("os-shell-coll-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let store = os_collections::Store::at(&root);
        store.create("expenses", &os_collections::schema::parse_fields(&json!([{ "name": "amount", "type": "number" }])).unwrap()).unwrap();
        let mut s = Sources::with_collections(root.clone());
        let sources = BTreeMap::from([("month".to_string(), json!({ "collection": "expenses" }))]);
        let spec = json!({ "type": "Metric", "props": { "value": "{{sum.amount}}", "label": "{{count}} records" } });
        let lang = os_genui::Lang::En;
        // Ticks until the source's data changes (each tick is one 50 ms frame of the shell).
        let settle = |s: &mut Sources| {
            for _ in 0..100 {
                if s.tick(&sources, &HashSet::from(["month".to_string()])).contains(&"month".to_string()) {
                    return true;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            false
        };
        assert!(settle(&mut s), "the first read");
        assert_eq!(os_genui::bind::bind(&spec, s.states["month"].data.as_ref(), None, lang)["props"], json!({ "value": 0, "label": "0 records" }));
        // Another process (os-mcp, Settings) writes the collection: the tile reads it again by itself.
        let mut f = serde_json::Map::new();
        f.insert("amount".into(), json!(12.5));
        store.upsert("expenses", None, &f).unwrap();
        assert!(settle(&mut s), "the write is noticed");
        assert_eq!(os_genui::bind::bind(&spec, s.states["month"].data.as_ref(), None, lang)["props"], json!({ "value": 12.5, "label": "1 records" }));
        // Off screen, nothing watches the collection.
        s.tick(&sources, &HashSet::new());
        assert!(s.watch.is_none());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_watched_folder_reports_its_changes() {
        let dir = std::env::temp_dir().join(format!("os-shell-watch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (tx, rx) = channel();
        let w = PathWatch::start("notes".into(), dir.clone(), tx).unwrap();
        std::fs::write(dir.join("todo.md"), "milk\n").unwrap();
        assert_eq!(rx.recv_timeout(Duration::from_secs(3)).as_deref(), Ok("notes"));
        drop(w);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// New data that replaces older data is an update (the change bloom's trigger); the first load and
    /// the same data again are not.
    #[test]
    fn only_new_data_over_old_is_an_update() {
        let mut s = Sources::new();
        // A hidden fast source: nothing is spawned, the reads below are handed in as if they ended.
        let sources = BTreeMap::from([("gh".to_string(), json!({ "command": "gh-events", "every": 1 }))]);
        let hidden = HashSet::new();
        let read = |s: &mut Sources, r: Result<Value, String>| {
            s.tx.send(("gh".to_string(), r)).unwrap();
            let changed = s.tick(&sources, &hidden);
            (changed, s.updated.clone())
        };
        let gh = vec!["gh".to_string()];
        assert_eq!(read(&mut s, Ok(json!({ "n": 1 }))), (gh.clone(), vec![]), "the first load is not an update");
        assert_eq!(read(&mut s, Ok(json!({ "n": 1 }))), (vec![], vec![]), "the same data again");
        assert_eq!(read(&mut s, Ok(json!({ "n": 2 }))), (gh.clone(), gh.clone()), "new data over old");
        assert_eq!(read(&mut s, Err("offline".into())), (gh.clone(), vec![]), "a failure is not an update");
        assert_eq!(s.tick(&sources, &hidden), Vec::<String>::new());
        assert!(s.updated.is_empty(), "an update is reported once");
    }

    #[test]
    fn a_hidden_fast_tile_does_not_spawn() {
        let mut s = Sources::new();
        let sources = BTreeMap::from([("m".to_string(), json!({ "command": "echo '{\"a\":1}'", "every": 1 }))]);
        s.tick(&sources, &HashSet::new());
        assert!(!s.states["m"].in_flight);
        s.tick(&sources, &HashSet::from(["m".to_string()]));
        assert!(s.states["m"].in_flight);
    }
}
