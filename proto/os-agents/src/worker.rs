//! Background poller: scans processes and the harnesses' session stores every 2 s while the window is
//! active (every 15 s otherwise) and sends a new Snapshot to the UI only when something visible changed.
//! Transcripts are summarized incrementally (a growing file costs only its appended bytes), OpenCode is
//! re-queried only when its db/WAL changed, and the usage per day rides on the same incremental passes.
//! Claude's plan windows are asked for at most every 5 minutes, and only while the window is active.
//! Every parser call is panic-isolated: a bad file drops out of the list, it never stops the poller.
//! Logs counts and file names only, never transcript content.
use crate::model::*;
use crate::usage::{self, Account, Days, Limits, SignIn};
use crate::{claude, codex, opencode, procs};
use std::collections::{HashMap, HashSet, VecDeque};
use std::os::unix::fs::MetadataExt;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// What the UI tells the poller: whether the window is active, and "refresh now".
#[derive(Default)]
pub struct Ctl {
    pub active: AtomicBool,
    refresh: Mutex<bool>,
    wake: Condvar,
}

impl Ctl {
    /// Rescans right away and asks for fresh plan windows.
    pub fn refresh(&self) {
        *self.refresh.lock().unwrap_or_else(|e| e.into_inner()) = true;
        self.wake.notify_all();
    }

    /// The window became active: the next scan runs now.
    pub fn poke(&self) {
        self.wake.notify_all();
    }

    /// Sleeps up to `d` or until poked; returns whether a refresh was asked for.
    fn sleep(&self, d: Duration) -> bool {
        let mut r = self.refresh.lock().unwrap_or_else(|e| e.into_inner());
        if !*r {
            r = self.wake.wait_timeout(r, d).map(|x| x.0).unwrap_or_else(|e| e.into_inner().0);
        }
        std::mem::take(&mut *r)
    }
}

const POLL: Duration = Duration::from_secs(2);
const POLL_IDLE: Duration = Duration::from_secs(15);
/// Claude's plan windows are asked for at most this often.
const LIMITS_EVERY: Duration = Duration::from_secs(300);
/// Newest transcripts parsed per harness (older ones are not listed).
const MAX_FILES: usize = 400;
/// The first snapshot only parses this many newest files per harness, so the list appears at once.
const FIRST_FILES: usize = 50;
const MAX_SESSIONS: usize = 600;
const HISTORY: usize = 14;
/// CPU ticks per poll that count as working (~3% of a core at CLK_TCK 100).
const WORK_TICKS: u64 = 6;
/// Descendants older than this (seconds) do not count toward WORKING (dev servers, watchers).
const HELPER_MAX_AGE_S: u64 = 600;

struct Entry<S> {
    mtime: i64,
    size: u64,
    ino: u64,
    state: Option<S>,
    session: Option<Session>,
}

type FileCache<S> = HashMap<PathBuf, Entry<S>>;
type Summarize<S> = fn(Option<S>, &Path, i64, u64) -> (Option<S>, Option<Session>);

struct State {
    claude_cache: FileCache<claude::Summ>,
    codex_cache: FileCache<codex::Summ>,
    oc_stamp: (i64, i64, u64),
    oc_os_ids: HashSet<String>,
    oc_sessions: Vec<Session>,
    prev_ticks: HashMap<i32, u64>,
    history: HashMap<i32, VecDeque<u32>>,
    agent_set: Vec<i32>,
    client_pids: HashSet<i32>,
    clients_at: Option<Instant>,
    /// OpenCode usage per day (OpenCode, OS agent), re-queried with the session list.
    oc_days: (Days, Days),
    claude_limits: Limits,
    claude_asked: Option<Instant>,
    titles: Titles,
}

/// The user's own session names (~/.local/state/os-agents/titles.json: {"claude:<id>": "name"}),
/// re-read when the file changes. Harness data is never written to rename a session.
#[derive(Default)]
struct Titles {
    mtime: i64,
    map: HashMap<String, String>,
}

pub fn titles_path() -> PathBuf {
    home().join(".local/state/os-agents/titles.json")
}

pub fn title_key(h: Harness, id: &str) -> String {
    format!("{}:{id}", h.slug())
}

impl Titles {
    fn refresh(&mut self) {
        let m = std::fs::metadata(titles_path()).map(|m| mtime_ms(&m)).unwrap_or(0);
        if m == self.mtime {
            return;
        }
        self.mtime = m;
        self.map = std::fs::read_to_string(titles_path())
            .ok()
            .and_then(|t| serde_json::from_str::<HashMap<String, String>>(&t).ok())
            .unwrap_or_default();
    }
}

/// Locates a program on PATH or in the usual per-user install folders.
pub fn which(name: &str) -> Option<PathBuf> {
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    let h = home();
    for d in [".npm-global/bin", ".local/bin", ".opencode/bin", ".claude/local", ".bun/bin", ".cargo/bin"] {
        dirs.push(h.join(d));
    }
    dirs.push(PathBuf::from("/usr/local/bin")); // prefix-ok: where npm -g and hand installs put agent CLIs
    dirs.into_iter().map(|d| d.join(name)).find(|p| p.is_file())
}

fn file_name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

fn refresh_files<S: Clone>(cache: &mut FileCache<S>, files: Vec<(PathBuf, i64, u64)>, limit: usize, tag: &str, parse: Summarize<S>) -> Vec<Session> {
    let mut files = files;
    files.sort_by(|a, b| b.1.cmp(&a.1));
    files.truncate(limit);
    let keep: HashSet<&PathBuf> = files.iter().map(|f| &f.0).collect();
    cache.retain(|p, _| keep.contains(p));
    let (mut full, mut inc) = (0, 0);
    for (path, mtime, size) in &files {
        let ino = std::fs::metadata(path).map(|m| m.ino()).unwrap_or(0);
        let prev = cache.get(path);
        if prev.map_or(false, |e| e.mtime == *mtime && e.size == *size && e.ino == ino) {
            continue;
        }
        // Continue from the cached offset only when the same file grew; otherwise parse from scratch.
        let state = prev.filter(|e| e.ino == ino && *size >= e.size).and_then(|e| e.state.clone());
        if state.is_some() {
            inc += 1;
        } else {
            full += 1;
        }
        let (state, session) = match catch_unwind(AssertUnwindSafe(|| parse(state, path, *mtime, *size))) {
            Ok(r) => r,
            Err(_) => {
                log::warn!("[scan] {tag} parser failed on {}", file_name(path));
                (None, None)
            }
        };
        cache.insert(path.clone(), Entry { mtime: *mtime, size: *size, ino, state, session });
    }
    if full > 0 {
        log::info!("[scan] {tag}: parsed {full} transcripts, {inc} appended ({} cached)", cache.len());
    }
    cache.values().filter_map(|e| e.session.clone()).collect()
}

impl State {
    fn sessions(&mut self, limit: usize) -> (Vec<Session>, Installed) {
        let croot = claude::root();
        let xroot = codex::root();
        let oc_db = opencode::db_path();
        let installed = Installed {
            claude: croot.join("projects").is_dir() || which("claude").is_some(),
            codex: xroot.join("sessions").is_dir() || which("codex").is_some(),
            opencode: oc_db.exists() || which("opencode").is_some(),
        };
        let mut all = refresh_files(&mut self.claude_cache, claude::transcripts(&croot), limit, "claude", claude::summarize_inc);
        all.extend(refresh_files(&mut self.codex_cache, codex::transcripts(&xroot), limit, "codex", codex::summarize_inc));
        let os_ids = opencode::os_session_ids();
        let stamp = opencode::stamp(&oc_db);
        if stamp != self.oc_stamp || os_ids != self.oc_os_ids {
            let since = now_ms() - (usage::DAYS + 1) * 86_400_000;
            if let Ok(Ok(days)) = catch_unwind(AssertUnwindSafe(|| opencode::usage_days(&oc_db, since, &os_ids))) {
                self.oc_days = days;
            }
            match catch_unwind(AssertUnwindSafe(|| opencode::sessions(&oc_db, &os_ids))) {
                Ok(Ok(list)) => {
                    log::info!("[scan] opencode sessions: {}", list.len());
                    self.oc_sessions = list;
                    self.oc_stamp = stamp;
                    self.oc_os_ids = os_ids;
                }
                // Busy or missing: keep the last good list and retry next poll.
                Ok(Err(e)) if oc_db.exists() => log::warn!("[scan] opencode db: {e}"),
                Ok(Err(_)) => {
                    self.oc_sessions.clear();
                    self.oc_stamp = stamp;
                }
                Err(_) => {
                    log::warn!("[scan] opencode reader failed");
                    self.oc_stamp = stamp;
                }
            }
        }
        all.extend(self.oc_sessions.iter().cloned());
        self.titles.refresh();
        for s in all.iter_mut() {
            if let Some(t) = self.titles.map.get(&title_key(s.harness, &s.id)).filter(|t| !t.trim().is_empty()) {
                s.title = one_line(t, 140);
            }
        }
        sort_dedup(&mut all);
        all.truncate(MAX_SESSIONS);
        (all, installed)
    }

    fn live(&mut self, sessions: &[Session]) -> Vec<Live> {
        let ps = procs::all();
        let children = procs::children_map(&ps);
        let mut candidates: Vec<(i32, Harness)> = ps.values().filter_map(|p| procs::classify(p).map(|h| (p.pid, h))).collect();
        let cand_pids: HashSet<i32> = candidates.iter().map(|c| c.0).collect();
        // Only the top-most agent of each process chain (drops helpers and npm wrappers' children).
        candidates.retain(|(pid, _)| !procs::ancestors(&ps, *pid).iter().any(|a| cand_pids.contains(a)));
        candidates.sort_by_key(|c| c.0);

        let set: Vec<i32> = candidates.iter().map(|c| c.0).collect();
        let stale = self.clients_at.map_or(true, |t| t.elapsed() > Duration::from_secs(10));
        if set != self.agent_set || (stale && !set.is_empty()) {
            self.client_pids = if set.is_empty() { HashSet::new() } else { procs::client_pids() };
            self.clients_at = Some(Instant::now());
            self.agent_set = set.clone();
        }

        let tck = procs::clk_tck();
        let boot = procs::boot_ms();
        let now_ticks = procs::uptime_ticks(tck);
        let now = now_ms();
        let regs = claude::registry(&claude::root());
        let oc_db = opencode::db_path();
        let os_id = opencode::os_session_id();
        let mut out = Vec::new();
        let mut alive = HashSet::new();
        for (pid, mut harness) in candidates {
            alive.insert(pid);
            let anc = procs::ancestors(&ps, pid);
            if harness == Harness::OpenCode && anc.iter().any(|a| ps.get(a).map_or(false, |p| p.comm == "os-shell")) {
                harness = Harness::Os;
            }
            let cwd = procs::cwd(pid).unwrap_or_default();
            let p = &ps[&pid];
            let started_ms = boot + (p.start * 1000 / tck) as i64;
            let ticks = procs::work_ticks(&ps, &children, pid, now_ticks, HELPER_MAX_AGE_S * tck);
            let delta = self.prev_ticks.insert(pid, ticks).map_or(0, |prev| ticks.saturating_sub(prev));
            let level = match delta {
                0..=1 => 0,
                2..=5 => 1,
                6..=24 => 2,
                _ => 3,
            };
            let h = self.history.entry(pid).or_insert_with(|| VecDeque::from(vec![0; HISTORY]));
            h.push_back(level);
            while h.len() > HISTORY {
                h.pop_front();
            }
            let window_pid = std::iter::once(pid).chain(anc.iter().copied()).find(|a| self.client_pids.contains(a));
            let in_mux = anc.iter().any(|a| ps.get(a).map_or(false, |p| p.comm.starts_with("tmux") || p.comm == "screen" || p.comm == "zellij"));

            // Session match + harness-specific status.
            let mut name = None;
            let mut busy = false;
            let mut attention = false;
            let session = match harness {
                Harness::Claude => {
                    // A registry file left by a crashed claude whose pid was reused must not match.
                    let reg = regs.iter().find(|r| {
                        let owner = if r.pid == pid {
                            Some(started_ms)
                        } else if children.get(&pid).map_or(false, |c| c.contains(&r.pid)) {
                            ps.get(&r.pid).map(|c| boot + (c.start * 1000 / tck) as i64)
                        } else {
                            None
                        };
                        owner.map_or(false, |s| r.belongs_to(s))
                    });
                    let from_reg = if let Some(r) = reg {
                        name = r.name.clone();
                        busy = r.status == "busy";
                        // Red only for states known to wait on the user; unknown future states read as idle.
                        attention = matches!(r.status.as_str(), "waiting" | "needs_permission" | "permission" | "waiting_for_input" | "error");
                        Some((Harness::Claude, r.session_id.clone())).filter(|s| !s.1.is_empty())
                    } else {
                        None
                    };
                    from_reg.or_else(|| newest(sessions, Harness::Claude, &cwd))
                }
                Harness::Codex => {
                    let mut files = Vec::new();
                    for q in std::iter::once(pid).chain(children.get(&pid).into_iter().flatten().copied()) {
                        files.extend(procs::open_files(q, |t| t.contains("rollout-") && t.ends_with(".jsonl")));
                    }
                    files
                        .iter()
                        .find_map(|f| sessions.iter().find(|s| s.harness == Harness::Codex && &s.source == f).map(Session::key))
                        .or_else(|| newest(sessions, Harness::Codex, &cwd))
                }
                Harness::OpenCode => newest(sessions, Harness::OpenCode, &cwd),
                Harness::Os => os_id.clone().map(|id| (Harness::Os, id)),
            };
            let mut tool = None;
            if let Some((Harness::OpenCode | Harness::Os, id)) = &session {
                if let Ok(Some((running, failed))) = catch_unwind(AssertUnwindSafe(|| opencode::status(&oc_db, id))) {
                    let recent = sessions.iter().find(|s| &s.id == id).map_or(false, |s| now - s.updated_ms < 5 * 60_000);
                    busy |= running && recent;
                    attention |= failed;
                    if running && recent {
                        tool = catch_unwind(AssertUnwindSafe(|| opencode::running_tool(&oc_db, id))).ok().flatten();
                    }
                }
            }
            if let Some(src) = session.as_ref().and_then(|k| sessions.iter().find(|s| &s.key() == k)).map(|s| &s.source) {
                match harness {
                    Harness::Claude => tool = self.claude_cache.get(src).and_then(|e| e.state.as_ref()).and_then(|st| st.tool()).map(str::to_string),
                    Harness::Codex => tool = self.codex_cache.get(src).and_then(|e| e.state.as_ref()).and_then(|st| st.tool()).map(str::to_string),
                    _ => {}
                }
            }
            let in_app = anc.contains(&(std::process::id() as i32));
            let recent_write = session
                .as_ref()
                .and_then(|k| sessions.iter().find(|s| &s.key() == k))
                .map_or(false, |s| now - s.updated_ms < 10_000);
            let activity = if attention {
                Activity::Attention
            } else if busy || delta >= WORK_TICKS || recent_write {
                Activity::Working
            } else {
                Activity::Idle
            };
            // A tool call left open by an idle agent is not "running" (an interrupted turn).
            let tool = tool.filter(|_| activity != Activity::Idle);
            out.push(Live { pid, harness, cwd, started_ms, activity, history: h.iter().copied().collect(), window_pid, session, name, in_mux, tool, in_app });
        }
        self.prev_ticks.retain(|p, _| alive.contains(p));
        self.history.retain(|p, _| alive.contains(p));
        // OS agent first, then by start time (newest first).
        out.sort_by(|a, b| (b.harness == Harness::Os).cmp(&(a.harness == Harness::Os)).then(b.started_ms.cmp(&a.started_ms)));
        out
    }
}

fn newest(sessions: &[Session], h: Harness, cwd: &str) -> Option<(Harness, String)> {
    if cwd.is_empty() {
        return None;
    }
    sessions.iter().filter(|s| s.harness == h && s.cwd == cwd).max_by_key(|s| s.updated_ms).map(Session::key)
}

fn merge_days<'a>(all: impl Iterator<Item = &'a Days>) -> Days {
    let mut out = Days::new();
    for d in all {
        for (day, c) in d {
            out.entry(*day).or_default().add(c);
        }
    }
    out
}

impl State {
    /// Asks for Claude's plan windows when they are due (or `force`), signed in and the window active.
    fn claude_limits(&mut self, signin: SignIn, force: bool, active: bool) {
        if signin != SignIn::Yes {
            self.claude_limits = Limits::Unknown(if signin == SignIn::Expired { "limits_expired" } else { "limits_signin" });
            self.claude_asked = None;
            return;
        }
        let due = self.claude_asked.map_or(true, |t| t.elapsed() >= LIMITS_EVERY);
        if !(force || (due && active)) {
            return;
        }
        self.claude_asked = Some(Instant::now());
        self.claude_limits = match catch_unwind(usage::claude_limits) {
            Ok(Ok(list)) => Limits::Windows { list, at_ms: now_ms() },
            // Keep the last good numbers through a network blip.
            Ok(Err(e)) => match &self.claude_limits {
                Limits::Windows { .. } if e == "limits_offline" => self.claude_limits.clone(),
                _ => Limits::Unknown(e),
            },
            Err(_) => Limits::Unknown("limits_unknown"),
        };
    }

    fn accounts(&mut self, installed: Installed, os_current: Option<&str>, force: bool, active: bool) -> Vec<Account> {
        let today = local(now_ms()).5;
        let auth = usage::claude_auth();
        self.claude_limits(auth.signin, force, active);
        let claude_days = merge_days(self.claude_cache.values().filter_map(|e| e.state.as_ref()).map(|s| s.days()));
        let codex_days = merge_days(self.codex_cache.values().filter_map(|e| e.state.as_ref()).map(|s| s.days()));
        let codex_rl = self.codex_cache.values().filter_map(|e| e.state.as_ref()).filter_map(|s| s.limits()).max_by_key(|(t, _)| *t);
        let (codex_limits, codex_plan) = match codex_rl {
            Some((at, rl)) => {
                let (list, plan) = usage::codex_limits(rl, *at);
                (Limits::Windows { list, at_ms: *at }, plan)
            }
            None => (Limits::Unknown("limits_codex_none"), None),
        };
        let oc_signed = opencode::data_dir().join("auth.json").is_file();
        let live = usage::os_live().filter(|u| Some(u.session.as_str()) == os_current);
        vec![
            Account {
                harness: Harness::Claude,
                installed: installed.claude,
                signin: auth.signin,
                plan: auth.plan,
                limits: self.claude_limits.clone(),
                days: usage::window(&claude_days, today),
                has_cost: false,
                live: None,
            },
            Account {
                harness: Harness::Codex,
                installed: installed.codex,
                signin: usage::codex_signin(),
                plan: codex_plan,
                limits: codex_limits,
                days: usage::window(&codex_days, today),
                has_cost: false,
                live: None,
            },
            Account {
                harness: Harness::OpenCode,
                installed: installed.opencode,
                signin: if oc_signed { SignIn::Yes } else { SignIn::No },
                plan: None,
                limits: Limits::None,
                days: usage::window(&self.oc_days.0, today),
                has_cost: true,
                live: None,
            },
            Account {
                harness: Harness::Os,
                installed: installed.opencode,
                signin: if oc_signed { SignIn::Yes } else { SignIn::No },
                plan: None,
                limits: Limits::None,
                days: usage::window(&self.oc_days.1, today),
                has_cost: true,
                live,
            },
        ]
    }
}

/// Runs forever on its own thread; exits when the UI side of the channel is gone.
pub fn run(tx: async_channel::Sender<Snapshot>, ctl: Arc<Ctl>) {
    let mut st = State {
        claude_cache: HashMap::new(),
        codex_cache: HashMap::new(),
        oc_stamp: (-1, -1, 0),
        oc_os_ids: HashSet::new(),
        oc_sessions: Vec::new(),
        prev_ticks: HashMap::new(),
        history: HashMap::new(),
        agent_set: Vec::new(),
        client_pids: HashSet::new(),
        clients_at: None,
        oc_days: Default::default(),
        claude_limits: Limits::Unknown("limits_wait"),
        claude_asked: None,
        titles: Titles::default(),
    };
    let mut last: Option<Snapshot> = None;
    let mut first = true;
    let mut force = false;
    loop {
        let t0 = Instant::now();
        let limit = if first { FIRST_FILES } else { MAX_FILES };
        let active = ctl.active.load(Ordering::Relaxed);
        // One bad poll (a panic anywhere in scanning) is logged and skipped; the next one runs normally.
        let snap = catch_unwind(AssertUnwindSafe(|| {
            let (sessions, installed) = st.sessions(limit);
            let live = st.live(&sessions);
            let os_current = opencode::os_session_id();
            let accounts = st.accounts(installed, os_current.as_deref(), force, active);
            let bays = crate::bays::scan();
            Snapshot { live, sessions, installed, os_current, accounts, bays }
        }));
        force = false;
        match snap {
            Ok(snap) => {
                if last.as_ref() != Some(&snap) {
                    log::info!("[scan] {} live, {} sessions ({} ms)", snap.live.len(), snap.sessions.len(), t0.elapsed().as_millis());
                    if tx.send_blocking(snap.clone()).is_err() {
                        return;
                    }
                    last = Some(snap);
                }
            }
            Err(_) => log::warn!("[scan] poll failed; retrying"),
        }
        if tx.is_closed() {
            return;
        }
        if first {
            // The partial first snapshot is out; fill in the rest right away.
            first = false;
            continue;
        }
        let every = if ctl.active.load(Ordering::Relaxed) { POLL } else { POLL_IDLE };
        force = ctl.sleep(every.saturating_sub(t0.elapsed()).max(Duration::from_millis(500)));
    }
}
