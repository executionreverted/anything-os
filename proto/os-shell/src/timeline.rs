//! The timeline collector (os-timeline): what the user did, kept on this machine. Three threads feed one
//! writer thread over a channel:
//! - Hyprland's event socket (its own connection to `.socket2.sock`): the focused window's class and title,
//!   title changes and the workspace become focus spans (os_timeline::track);
//! - inotify on the user's folders (Documents, Downloads, projects…, and their direct subfolders): a file
//!   written or moved in is "saved"; on ~/.local/share: a changed recently-used.xbel lists files desktop
//!   apps "opened";
//! - the shell itself: ledger entries (ledger.rs), notifications' app and title (notices.rs), and the
//!   user going away and coming back (away.rs: no span runs while idle or locked).
//!
//! The writer holds entries in memory and appends them in one batch (os_timeline::Journal): it blocks on
//! the channel while nothing waits, so at rest the collector costs no wake-ups. Privacy (pause,
//! exclusions, retention, deletes) is in ~/.config/os/timeline.json, set in Settings > Data.
use os_timeline::track::{self, Hypr, Tracker};
use os_timeline::{Entry, Journal};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

enum Msg {
    Hypr(Hypr),
    Entry(Entry),
    /// Away since the given moment (true) or back (false).
    Away(bool, i64),
    /// Write what waits now, then answer.
    Flush(Sender<()>),
}

static TX: OnceLock<Mutex<Sender<Msg>>> = OnceLock::new();

fn send(m: Msg) {
    if let Some(tx) = TX.get() {
        let _ = tx.lock().unwrap_or_else(|e| e.into_inner()).send(m);
    }
}

/// Starts the collector (once).
pub(crate) fn start() {
    let (tx, rx) = channel();
    if TX.set(Mutex::new(tx.clone())).is_err() {
        return;
    }
    let _ = std::thread::Builder::new().name("timeline".into()).spawn(move || writer(rx));
    #[cfg(unix)]
    if let Some(dir) = crate::hyprws::instance_dir() {
        let tx = tx.clone();
        let _ = std::thread::Builder::new().name("timeline-hypr".into()).spawn(move || hypr_events(dir.join(".socket2.sock"), tx));
    }
    #[cfg(target_os = "linux")]
    {
        let _ = std::thread::Builder::new().name("timeline-files".into()).spawn(move || files::watch(tx));
    }
}

/// A ledger entry: what the agent (or an automation, a tile) changed.
pub(crate) fn agent(line: &str) {
    send(Msg::Entry(Entry::agent(os_timeline::now(), line)));
}

/// A notification arrived: its app and title only.
pub(crate) fn notice(app: &str, title: &str) {
    send(Msg::Entry(Entry::notice(os_timeline::now(), app, title)));
}

/// Writes what the collector holds before the timeline is read (waits at most 300 ms).
pub(crate) fn flush() {
    let (tx, rx) = channel();
    send(Msg::Flush(tx));
    let _ = rx.recv_timeout(std::time::Duration::from_millis(300));
}

/// `/away …` (away.rs): `idle <secs>` and `lock` end the running span, `resume` and `unlock` start one.
pub(crate) fn presence(arg: &str, now: u64) {
    let now = now as i64;
    let mut w = arg.split_whitespace();
    match (w.next(), w.next().and_then(|s| s.parse::<i64>().ok())) {
        (Some("idle"), secs) => send(Msg::Away(true, now - secs.unwrap_or(0).clamp(0, 86_400))),
        (Some("lock"), _) => send(Msg::Away(true, now)),
        (Some("resume" | "unlock"), _) => send(Msg::Away(false, now)),
        _ => {}
    }
}

fn writer(rx: Receiver<Msg>) {
    let mut journal = Journal::open(os_timeline::dir(), os_timeline::prefs_path());
    let mut tracker = Tracker::default();
    loop {
        let msg = match journal.due() {
            None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
            Some(at) => rx.recv_timeout(at.saturating_duration_since(Instant::now())),
        };
        let mut flush = false;
        match msg {
            Ok(Msg::Hypr(ev)) => {
                if let Some(e) = tracker.event(ev, os_timeline::now()) {
                    journal.push(e);
                }
            }
            Ok(Msg::Entry(e)) => {
                journal.push(e);
            }
            Ok(Msg::Away(away, at)) => {
                if let Some(e) = tracker.away(away, at) {
                    journal.push(e);
                }
                // Stepping away is a quiet moment to write.
                flush = away;
            }
            Ok(Msg::Flush(done)) => {
                if let Err(e) = journal.flush() {
                    log::warn!("[timeline] could not write: {e}");
                }
                let _ = done.send(());
            }
            Err(RecvTimeoutError::Timeout) => flush = true,
            Err(RecvTimeoutError::Disconnected) => {
                if let Some(e) = tracker.open_span(os_timeline::now()) {
                    journal.push(e);
                }
                let _ = journal.flush();
                return;
            }
        }
        if flush || journal.due().is_some_and(|d| d <= Instant::now()) {
            if let Err(e) = journal.flush() {
                log::warn!("[timeline] could not write: {e}");
            }
        }
    }
}

/// Reads Hyprland's events on a connection of its own; reconnects every 2 s when the compositor is gone.
#[cfg(unix)]
fn hypr_events(path: std::path::PathBuf, tx: Sender<Msg>) {
    use std::io::{BufRead, BufReader};
    loop {
        if let Ok(stream) = std::os::unix::net::UnixStream::connect(&path) {
            // The window focused now, before any event names it.
            if let Some(v) = crate::hyprws::request("j/activewindow").and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok()) {
                let s = |k: &str| v[k].as_str().unwrap_or_default().to_string();
                let _ = tx.send(Msg::Hypr(Hypr::Workspace(v["workspace"]["id"].as_i64().unwrap_or(0))));
                let _ = tx.send(Msg::Hypr(Hypr::ActiveAddr(s("address").trim_start_matches("0x").to_ascii_lowercase())));
                let _ = tx.send(Msg::Hypr(Hypr::Active { class: s("class"), title: s("title") }));
            }
            for line in BufReader::new(stream).lines() {
                let Ok(line) = line else { break };
                if let Some(ev) = track::parse(&line) {
                    if tx.send(Msg::Hypr(ev)).is_err() {
                        return;
                    }
                }
            }
        }
        std::thread::sleep(std::time::Duration::from_secs(2));
    }
}

#[cfg(target_os = "linux")]
mod files {
    use super::Msg;
    use os_timeline::files::{opened_since, watched_dirs};
    use os_timeline::Entry;
    use std::collections::HashMap;
    use std::ffi::{CStr, CString};
    use std::os::unix::ffi::OsStrExt;
    use std::path::{Path, PathBuf};
    use std::sync::mpsc::Sender;

    /// Watches at most this many folders.
    const MAX_DIRS: usize = 200;
    const XBEL: &str = "recently-used.xbel";

    fn newest(xbel: &Path) -> i64 {
        std::fs::read_to_string(xbel).map(|t| os_timeline::files::xbel(&t).iter().map(|o| o.t).max().unwrap_or(0)).unwrap_or(0)
    }

    pub(super) fn watch(tx: Sender<Msg>) {
        let home = os_timeline::home_dir();
        let share = home.join(".local/share");
        // SAFETY: plain inotify_init1 with no pointers.
        let fd = unsafe { libc::inotify_init1(libc::IN_CLOEXEC) };
        if fd < 0 {
            return;
        }
        let mut dirs: HashMap<i32, PathBuf> = HashMap::new();
        let mut add = |dir: &Path| {
            let Ok(c) = CString::new(dir.as_os_str().as_bytes()) else { return };
            // SAFETY: a valid C string; the descriptor is ours.
            let wd = unsafe { libc::inotify_add_watch(fd, c.as_ptr(), libc::IN_CLOSE_WRITE | libc::IN_MOVED_TO | libc::IN_ONLYDIR) };
            if wd >= 0 {
                dirs.insert(wd, dir.to_path_buf());
            }
        };
        for d in watched_dirs(&home, MAX_DIRS) {
            add(&d);
        }
        add(&share);
        let mut seen = newest(&share.join(XBEL));
        let head = std::mem::size_of::<libc::inotify_event>();
        let mut buf = [0u8; 4096];
        loop {
            // SAFETY: the buffer outlives the call and its length is passed.
            let n = unsafe { libc::read(fd, buf.as_mut_ptr().cast(), buf.len()) };
            if n < 0 {
                if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
                    continue;
                }
                break;
            }
            let now = os_timeline::now();
            let mut off = 0usize;
            while off + head <= n as usize {
                // SAFETY: the kernel wrote a whole event header at `off` (read_unaligned: the buffer is bytes).
                let ev: libc::inotify_event = unsafe { std::ptr::read_unaligned(buf.as_ptr().add(off).cast()) };
                let name_at = off + head;
                off = name_at + ev.len as usize;
                if ev.mask & libc::IN_ISDIR != 0 || ev.len == 0 || off > n as usize {
                    continue;
                }
                let Ok(name) = CStr::from_bytes_until_nul(&buf[name_at..off]) else { continue };
                let name = std::ffi::OsStr::from_bytes(name.to_bytes());
                let Some(dir) = dirs.get(&ev.wd) else { continue };
                let msgs: Vec<Msg> = if *dir == share {
                    if name.as_bytes() != XBEL.as_bytes() {
                        continue;
                    }
                    let text = std::fs::read_to_string(dir.join(name)).unwrap_or_default();
                    let opened = opened_since(&text, seen);
                    seen = opened.iter().map(|o| o.t).max().unwrap_or(seen);
                    opened.into_iter().map(|o| Msg::Entry(Entry::file(o.t, &o.path, "opened", &o.app))).collect()
                } else {
                    vec![Msg::Entry(Entry::file(now, &dir.join(name).to_string_lossy(), "saved", ""))]
                };
                for m in msgs {
                    if tx.send(m).is_err() {
                        return;
                    }
                }
            }
        }
    }
}
