//! The Doorbell's shell side (docs F3; the bus, the payloads and the gate are in the os-bell crate).
//! Any coding agent on the machine (Claude Code hooks, Codex `notify`, the OpenCode plugin, os-term's
//! OSC 9 / 777 and idle guess) rings `$XDG_RUNTIME_DIR/os-bell.sock`; each ring becomes a Queue ticket:
//! NEEDS while it is blocked, DONE when it finished or failed. A ring plays a soft cue and pulses the
//! dial, and the dial shows how many outside agents wait (dock.rs).
//!
//! A ticket shows the harness's letter, the project (the folder's name), the state and its age. Its ↗
//! key focuses the window that runs the agent (its pid ancestry against `j/clients`, else a process of
//! that harness in that folder), ✕ dismisses it. The text in a ring is untrusted: capped and shown as
//! data, never run or opened.
//!
//! A std thread accepts (same uid only), parses one line and looks up the agent's window and whether it
//! has the focus; the UI thread runs the gate (dedupe, rate limit) and keeps the tickets.
use crate::i18n;
use crate::queue::{Lane, Source, Ticket};
use crate::wake::Sender;
use crate::{fx::Fx, Shell};
use os_bell::{Event, Gate, State, Verdict};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

/// Outside agents' tickets kept (the newest).
const KEPT: usize = 30;
/// A blocked ticket nobody answered for this long is gone (the agent most likely is too).
const BLOCKED_TTL: Duration = Duration::from_secs(6 * 3600);

/// A ring as the listener hands it over: the event, whether its window has the focus, that window.
pub(crate) struct Arrived {
    pub ev: Event,
    pub focused: bool,
    pub window: Option<String>,
}

#[derive(Clone, Debug)]
pub(crate) struct BellTicket {
    pub id: u64,
    pub key: String,
    pub lane: Lane,
    pub ev: Event,
    pub at: Instant,
    pub window: Option<String>,
}

pub(crate) struct Doorbell {
    rx: Receiver<Arrived>,
    gate: Gate,
    pub tickets: Vec<BellTicket>,
    next: u64,
    /// Focus sessions set this: finished turns still file their tickets, without a sound. Blocked
    /// agents always ring.
    pub quiet_done: bool,
    /// The kind of the last ring that filed a ticket (for focus sessions and other readers).
    pub last: Option<(State, Verdict)>,
}

/// The lane an outside agent's state goes to.
pub(crate) fn lane_of(s: State) -> Lane {
    match s {
        State::Blocked => Lane::Needs,
        State::Start | State::Done | State::Error => Lane::Done,
    }
}

/// The harness as one letter (codex is X: C is Claude's).
pub(crate) fn letter(harness: &str) -> String {
    match harness {
        "codex" => "X".into(),
        "term" | "agent" => "·".into(),
        h => h.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_default(),
    }
}

/// An age as the ticket prints it: now, 5m, 2h.
pub(crate) fn age(d: Duration) -> String {
    let m = d.as_secs() / 60;
    match m {
        0 => i18n::t("bell_now").to_string(),
        1..=59 => i18n::tf("bell_min", m),
        _ => i18n::tf("bell_hour", m / 60),
    }
}

/// A ticket as the Queue shows it: "C · os · needs you", then age and what the agent said.
pub(crate) fn ticket_of(t: &BellTicket, now: Instant) -> Ticket {
    let state = match t.ev.state {
        State::Blocked => "bell_blocked",
        State::Error => "bell_error",
        State::Start | State::Done => "bell_done",
    };
    let title = format!("{} · {} · {}", letter(&t.ev.harness), t.ev.project(), i18n::t(state));
    let said: Vec<&str> = [t.ev.title.as_str(), t.ev.detail.as_str()].into_iter().filter(|s| !s.is_empty()).collect();
    let mut detail = age(now.saturating_duration_since(t.at));
    if !said.is_empty() {
        detail = format!("{detail} · {}", said.join(": "));
    }
    Ticket { source: Source::Bell(t.id), lane: t.lane, title, detail, tool: format!("bell:{}", t.ev.harness), path: None }
}

impl Doorbell {
    fn new(rx: Receiver<Arrived>) -> Self {
        Doorbell { rx, gate: Gate::new(), tickets: Vec::new(), next: 0, quiet_done: false, last: None }
    }

    /// Applies a gated ring to the tickets; the cue to play, if any.
    fn apply(&mut self, a: Arrived, now: Instant) -> Option<Fx> {
        let verdict = self.gate.admit(&a.ev, a.focused, now);
        let key = a.ev.key();
        match verdict {
            Verdict::Drop => return None,
            Verdict::Clear => {
                self.tickets.retain(|t| t.key != key);
                return None;
            }
            Verdict::Ring | Verdict::Quiet => {}
        }
        let lane = lane_of(a.ev.state);
        let window = a.window.or_else(|| self.tickets.iter().find(|t| t.key == key).and_then(|t| t.window.clone()));
        // A finished turn no longer waits.
        if lane == Lane::Done {
            self.tickets.retain(|t| !(t.key == key && t.lane == Lane::Needs));
        }
        match self.tickets.iter_mut().find(|t| t.key == key && t.lane == lane) {
            Some(t) => {
                t.ev = a.ev.clone();
                t.at = now;
                t.window = window;
            }
            None => {
                self.next += 1;
                self.tickets.insert(0, BellTicket { id: self.next, key, lane, ev: a.ev.clone(), at: now, window });
            }
        }
        self.tickets.retain(|t| t.lane != Lane::Needs || now.saturating_duration_since(t.at) < BLOCKED_TTL);
        self.tickets.truncate(KEPT);
        self.last = Some((a.ev.state, verdict));
        if verdict != Verdict::Ring || (self.quiet_done && a.ev.state != State::Blocked) {
            return None;
        }
        Some(if a.ev.state == State::Blocked { Fx::Permission } else { Fx::Notify })
    }

    /// Outside agents waiting for the user (the dial's count).
    pub(crate) fn waiting(&self) -> usize {
        self.tickets.iter().filter(|t| t.lane == Lane::Needs).count()
    }
}

impl Shell {
    pub(crate) fn start_doorbell(&mut self) {
        let (tx, rx) = crate::wake::channel();
        if listen(tx) {
            self.doorbell = Some(Doorbell::new(rx));
        }
    }

    /// Files what rang. True when something visible changed.
    pub(crate) fn tick_doorbell(&mut self) -> bool {
        let Some(bell) = self.doorbell.as_mut() else { return false };
        let now = Instant::now();
        let mut cues = Vec::new();
        let mut changed = false;
        while let Ok(a) = bell.rx.try_recv() {
            changed = true;
            cues.extend(bell.apply(a, now));
        }
        for cue in cues {
            self.fx(cue, None);
            self.desk.orb.pulse_ring();
            // The dock takes the ring's cue: a blocked agent asks for the user (cue.rs).
            let prism = if cue == Fx::Permission { crate::cue::Cue::Attention } else { crate::cue::Cue::Notify };
            self.cue(crate::cue::Target::slot(crate::island::Slot::Dock), prism);
        }
        changed
    }

    /// The outside agents' tickets for the Queue.
    pub(crate) fn bell_tickets(&self) -> Vec<Ticket> {
        let now = Instant::now();
        self.doorbell.iter().flat_map(|b| b.tickets.iter().map(move |t| ticket_of(t, now))).collect()
    }

    pub(crate) fn bell_waiting(&self) -> usize {
        self.doorbell.as_ref().map_or(0, |b| b.waiting())
    }

    pub(crate) fn bell_dismiss(&mut self, id: u64) {
        if let Some(b) = self.doorbell.as_mut() {
            b.tickets.retain(|t| t.id != id);
        }
    }

    /// ↗: focuses the agent's window (off the UI thread); the ticket is done with.
    pub(crate) fn bell_jump(&mut self, id: u64) {
        let Some(t) = self.doorbell.as_ref().and_then(|b| b.tickets.iter().find(|t| t.id == id)).cloned() else { return };
        self.bell_dismiss(id);
        let spawned = std::thread::Builder::new().name("doorbell-jump".into()).spawn(move || {
            let clients = read_clients();
            let address = t
                .window
                .filter(|w| clients.iter().any(|(_, a)| a == w))
                .or_else(|| owner(&t.ev.pids, &clients))
                .or_else(|| owner(&agent_pids(&t.ev), &clients));
            match address {
                Some(a) => focus(&a),
                None => log::info!("[doorbell] no window for {} in {}", t.ev.harness, t.ev.project()),
            }
        });
        if let Err(e) = spawned {
            log::warn!("[doorbell] jump: {e}");
        }
    }
}

/// (pid, address) of every mapped window (`j/clients`).
fn read_clients() -> Vec<(u32, String)> {
    let Some(v) = crate::hyprws::request("j/clients").and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok()) else { return Vec::new() };
    v.as_array()
        .into_iter()
        .flatten()
        .filter(|c| c["mapped"].as_bool() != Some(false))
        .filter_map(|c| Some((c["pid"].as_u64()? as u32, c["address"].as_str()?.to_string())))
        .collect()
}

/// The window whose process is the nearest one in `pids` (an ancestry, nearest first).
fn owner(pids: &[u32], clients: &[(u32, String)]) -> Option<String> {
    pids.iter().find_map(|p| clients.iter().find(|(c, _)| c == p).map(|(_, a)| a.clone()))
}

/// The ancestry of a process of the event's harness running in its folder (when its own pids found
/// no window: Codex runs `notify` detached, a ticket outlives its hook).
fn agent_pids(ev: &Event) -> Vec<u32> {
    if ev.cwd.is_empty() {
        return Vec::new();
    }
    let Ok(dir) = std::fs::read_dir("/proc") else { return Vec::new() };
    for e in dir.flatten() {
        let Some(pid) = e.file_name().to_str().and_then(|s| s.parse::<u32>().ok()) else { continue };
        if std::fs::read_link(format!("/proc/{pid}/cwd")).ok().and_then(|p| p.to_str().map(String::from)).as_deref() != Some(ev.cwd.as_str()) {
            continue;
        }
        let cmdline = std::fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
        let argv: Vec<&str> = cmdline.split(|b| *b == 0).filter_map(|a| std::str::from_utf8(a).ok()).filter(|a| !a.is_empty()).collect();
        if os_bell::harness_of(&argv) == Some(ev.harness.as_str()) || ev.via == os_bell::Via::Term && os_bell::harness_of(&argv).is_some() {
            return os_bell::ancestry(pid);
        }
    }
    Vec::new()
}

/// Goes to the agent's window as every other navigation does (navigate.rs: no warp, the bloom).
fn focus(address: &str) {
    crate::navigate::go(address);
}

/// Starts the listener on the bus. False when there is no socket.
#[cfg(unix)]
fn listen(tx: Sender<Arrived>) -> bool {
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::net::{UnixListener, UnixStream};
    let Some(path) = os_bell::socket_path() else {
        log::warn!("[doorbell] no XDG_RUNTIME_DIR: the bus is off");
        return false;
    };
    // A socket file nobody answers on is left over from an earlier shell.
    if path.exists() && UnixStream::connect(&path).is_err() {
        let _ = std::fs::remove_file(&path);
    }
    let listener = match UnixListener::bind(&path) {
        Ok(l) => l,
        Err(e) => {
            log::warn!("[doorbell] bind {}: {e}", path.display());
            return false;
        }
    };
    let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
    let spawned = std::thread::Builder::new().name("doorbell".into()).spawn(move || {
        for conn in listener.incoming() {
            let Ok(conn) = conn else { continue };
            match serve(conn) {
                Ok(a) => {
                    if tx.send(a).is_err() {
                        return;
                    }
                }
                Err(e) => log::warn!("[doorbell] dropped: {e}"),
            }
        }
    });
    spawned.is_ok()
}

#[cfg(not(unix))]
fn listen(_tx: Sender<Arrived>) -> bool {
    false
}

#[cfg(unix)]
fn serve(conn: std::os::unix::net::UnixStream) -> Result<Arrived, String> {
    use std::io::{BufRead, BufReader, Read};
    use std::os::fd::AsRawFd;
    let mut cred = libc::ucred { pid: 0, uid: 0, gid: 0 };
    let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: getsockopt writes at most `len` bytes into `cred`, a properly sized ucred.
    let rc = unsafe { libc::getsockopt(conn.as_raw_fd(), libc::SOL_SOCKET, libc::SO_PEERCRED, &mut cred as *mut _ as *mut libc::c_void, &mut len) };
    // SAFETY: getuid has no preconditions.
    if rc != 0 || cred.uid != unsafe { libc::getuid() } {
        return Err(format!("peer uid {}", cred.uid));
    }
    conn.set_read_timeout(Some(Duration::from_secs(1))).ok();
    let mut line = String::new();
    BufReader::new(conn.take(os_bell::MAX_LINE as u64 + 2)).read_line(&mut line).map_err(|e| e.to_string())?;
    let ev = Event::parse_line(&line)?;
    let clients = read_clients();
    let window = owner(&ev.pids, &clients);
    let active = crate::hyprws::request("j/activewindow").and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok()).and_then(|v| v["address"].as_str().map(String::from));
    let focused = window.is_some() && window == active;
    Ok(Arrived { ev, focused, window })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn arrived(state: State, session: &str, focused: bool) -> Arrived {
        let mut ev = Event::new("claude", state);
        ev.session = session.into();
        ev.cwd = "/home/u/os".into();
        ev.title = "Bash".into();
        ev.detail = "cargo test".into();
        Arrived { ev, focused, window: Some("0x55d0".into()) }
    }

    fn bell() -> Doorbell {
        Doorbell::new(std::sync::mpsc::channel().1)
    }

    #[test]
    fn rings_map_to_tickets() {
        let mut b = bell();
        let t0 = Instant::now();
        assert_eq!(b.apply(arrived(State::Blocked, "a", false), t0), Some(Fx::Permission));
        assert_eq!(b.waiting(), 1);
        let t = ticket_of(&b.tickets[0], t0 + Duration::from_secs(125));
        assert_eq!(t.lane, Lane::Needs);
        assert_eq!(t.source, Source::Bell(1));
        assert_eq!(t.title, format!("C · os · {}", i18n::t("bell_blocked")));
        assert_eq!(t.detail, format!("{} · Bash: cargo test", i18n::tf("bell_min", 2)));
        // The same ask again refreshes the one ticket, quietly.
        assert_eq!(b.apply(arrived(State::Blocked, "a", false), t0 + Duration::from_secs(6)), None);
        assert_eq!(b.tickets.len(), 1);
        // Done: the ask goes, a DONE ticket comes (the window is remembered).
        let mut done = arrived(State::Done, "a", false);
        done.window = None;
        done.ev.title.clear();
        done.ev.detail = "All tests pass.".into();
        assert_eq!(b.apply(done, t0 + Duration::from_secs(60)), Some(Fx::Notify));
        assert_eq!(b.waiting(), 0);
        assert_eq!((b.tickets[0].lane, b.tickets[0].window.as_deref()), (Lane::Done, Some("0x55d0")));
        assert_eq!(ticket_of(&b.tickets[0], t0 + Duration::from_secs(60)).detail, format!("{} · All tests pass.", i18n::t("bell_now")));
        // A new prompt in that session clears it.
        b.apply(arrived(State::Start, "a", true), t0 + Duration::from_secs(70));
        assert!(b.tickets.is_empty());
    }

    #[test]
    fn focus_sessions_silence_done_but_not_blocked() {
        let mut b = bell();
        b.quiet_done = true;
        let t0 = Instant::now();
        assert_eq!(b.apply(arrived(State::Done, "a", false), t0), None);
        assert_eq!(b.tickets.len(), 1);
        assert_eq!(b.last, Some((State::Done, Verdict::Ring)));
        assert_eq!(b.apply(arrived(State::Blocked, "b", false), t0), Some(Fx::Permission));
    }

    #[test]
    fn letters_ages_and_lanes() {
        assert_eq!(letter("claude"), "C");
        assert_eq!(letter("codex"), "X");
        assert_eq!(letter("opencode"), "O");
        assert_eq!(lane_of(State::Error), Lane::Done);
        assert_eq!(age(Duration::from_secs(20)), i18n::t("bell_now"));
        assert_eq!(age(Duration::from_secs(7200)), i18n::tf("bell_hour", 2));
        let clients = vec![(700, "0xa".to_string()), (812, "0xb".to_string())];
        assert_eq!(owner(&[900, 812, 700], &clients), Some("0xb".into()));
        assert_eq!(owner(&[1], &clients), None);
        for k in ["bell_blocked", "bell_done", "bell_error", "bell_now", "bell_min", "bell_hour", "bell_dial_tip"] {
            assert!(!i18n::t(k).is_empty() && i18n::t(k) != k, "{k}");
        }
    }
}
