//! Background poller: every 2 s it scans processes and the harnesses' session stores (re-parsing only
//! files whose mtime/size changed, re-querying OpenCode only when its db/WAL changed) and sends a new
//! Snapshot to the UI only when something visible changed. Logs counts only, never transcript content.
use crate::model::*;
use crate::{claude, codex, opencode, procs};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

const POLL: Duration = Duration::from_secs(2);
/// Newest transcripts parsed per harness (older ones are not listed).
const MAX_FILES: usize = 400;
const MAX_SESSIONS: usize = 600;
const HISTORY: usize = 14;
/// CPU ticks per poll (agent + descendants) that count as working (~3% of a core at CLK_TCK 100).
const WORK_TICKS: u64 = 6;

type FileCache = HashMap<PathBuf, (i64, u64, Option<Session>)>;

struct State {
    claude_cache: FileCache,
    codex_cache: FileCache,
    oc_stamp: (i64, i64, u64),
    oc_os_id: Option<String>,
    oc_sessions: Vec<Session>,
    prev_ticks: HashMap<i32, u64>,
    history: HashMap<i32, VecDeque<u32>>,
    agent_set: Vec<i32>,
    client_pids: HashSet<i32>,
    clients_at: Option<Instant>,
}

/// Locates a program on PATH or in the usual per-user install folders.
pub fn which(name: &str) -> Option<PathBuf> {
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    let h = home();
    for d in [".npm-global/bin", ".local/bin", ".opencode/bin", ".claude/local", ".bun/bin", ".cargo/bin"] {
        dirs.push(h.join(d));
    }
    dirs.push(PathBuf::from("/usr/local/bin"));
    dirs.into_iter().map(|d| d.join(name)).find(|p| p.is_file())
}

fn refresh_files(cache: &mut FileCache, files: Vec<(PathBuf, i64, u64)>, parse: fn(&Path, i64, u64) -> Option<Session>) -> Vec<Session> {
    let mut files = files;
    files.sort_by(|a, b| b.1.cmp(&a.1));
    files.truncate(MAX_FILES);
    let keep: HashSet<&PathBuf> = files.iter().map(|f| &f.0).collect();
    cache.retain(|p, _| keep.contains(p));
    let mut parsed = 0;
    for (path, mtime, size) in &files {
        let fresh = cache.get(path).map_or(false, |(m, s, _)| m == mtime && s == size);
        if !fresh {
            let s = parse(path, *mtime, *size);
            cache.insert(path.clone(), (*mtime, *size, s));
            parsed += 1;
        }
    }
    if parsed > 0 {
        log::info!("[scan] parsed {parsed} transcripts ({} cached)", cache.len());
    }
    cache.values().filter_map(|(_, _, s)| s.clone()).collect()
}

impl State {
    fn sessions(&mut self) -> (Vec<Session>, Installed) {
        let croot = claude::root();
        let xroot = codex::root();
        let oc_db = opencode::db_path();
        let installed = Installed {
            claude: croot.join("projects").is_dir() || which("claude").is_some(),
            codex: xroot.join("sessions").is_dir() || which("codex").is_some(),
            opencode: oc_db.exists() || which("opencode").is_some(),
        };
        let mut all = refresh_files(&mut self.claude_cache, claude::transcripts(&croot), claude::summarize);
        all.extend(refresh_files(&mut self.codex_cache, codex::transcripts(&xroot), codex::summarize));
        let os_id = opencode::os_session_id();
        let stamp = opencode::stamp(&oc_db);
        if stamp != self.oc_stamp || os_id != self.oc_os_id {
            match opencode::sessions(&oc_db, os_id.as_deref()) {
                Ok(list) => {
                    log::info!("[scan] opencode sessions: {}", list.len());
                    self.oc_sessions = list;
                    self.oc_stamp = stamp;
                    self.oc_os_id = os_id;
                }
                // Busy or missing: keep the last good list and retry next poll.
                Err(e) if oc_db.exists() => log::warn!("[scan] opencode db: {e}"),
                Err(_) => {
                    self.oc_sessions.clear();
                    self.oc_stamp = stamp;
                }
            }
        }
        all.extend(self.oc_sessions.iter().cloned());
        all.sort_by(|a, b| b.updated_ms.cmp(&a.updated_ms));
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
            let ticks = procs::subtree_ticks(&ps, &children, pid);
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
                    let reg = regs.iter().find(|r| r.pid == pid || children.get(&pid).map_or(false, |c| c.contains(&r.pid)));
                    let from_reg = if let Some(r) = reg {
                        name = r.name.clone();
                        busy = r.status == "busy";
                        attention = !matches!(r.status.as_str(), "" | "busy" | "idle");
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
            if let Some((Harness::OpenCode | Harness::Os, id)) = &session {
                if let Some((running, failed)) = opencode::status(&oc_db, id) {
                    let recent = sessions.iter().find(|s| &s.id == id).map_or(false, |s| now - s.updated_ms < 5 * 60_000);
                    busy |= running && recent;
                    attention |= failed;
                }
            }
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
            out.push(Live {
                pid,
                harness,
                cwd,
                started_ms: boot + (p.start * 1000 / tck) as i64,
                activity,
                history: h.iter().copied().collect(),
                window_pid,
                session,
                name,
                in_mux,
            });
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

/// Runs forever on its own thread; exits when the UI side of the channel is gone.
pub fn run(tx: Sender<Snapshot>) {
    let mut st = State {
        claude_cache: HashMap::new(),
        codex_cache: HashMap::new(),
        oc_stamp: (-1, -1, 0),
        oc_os_id: None,
        oc_sessions: Vec::new(),
        prev_ticks: HashMap::new(),
        history: HashMap::new(),
        agent_set: Vec::new(),
        client_pids: HashSet::new(),
        clients_at: None,
    };
    let mut last: Option<Snapshot> = None;
    loop {
        let t0 = Instant::now();
        let (sessions, installed) = st.sessions();
        let live = st.live(&sessions);
        let snap = Snapshot { live, sessions, installed };
        if last.as_ref() != Some(&snap) {
            log::info!("[scan] {} live, {} sessions ({} ms)", snap.live.len(), snap.sessions.len(), t0.elapsed().as_millis());
            if tx.send(snap.clone()).is_err() {
                return;
            }
            last = Some(snap);
        }
        std::thread::sleep(POLL.saturating_sub(t0.elapsed()).max(Duration::from_millis(500)));
    }
}
