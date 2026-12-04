//! The Doorbell from the terminal (the os-bell crate): an agent harness that has no hooks still rings
//! the OS when it says so with an OSC 9 / OSC 777 notification, or when it goes quiet waiting for
//! input after a burst of output.
//!
//! `Tee` wraps the PTY so the bytes alacritty reads pass through `os_bell::Scan` first (it finds the
//! notifications, which alacritty ignores, and keeps the last plain text). A watcher thread looks once
//! a second at the foreground process: a known harness (claude, codex, aider, gemini...) sleeping, its
//! output stopped 3 s ago after at least `BURST` bytes since the user's last key, is one ring per burst:
//! "blocked" when the last text reads like a question, else "done". The shell's gate keeps these
//! quiet where the harness's own hooks report from the same folder.
use alacritty_terminal::event::{OnResize, WindowSize};
use alacritty_terminal::tty::{ChildEvent, EventedPty, EventedReadWrite, Pty};
use os_bell::{Event, Notice, Scan, State, Via};
use polling::{Event as PollEvent, PollMode, Poller};
use std::fs::File;
use std::io::{self, Read};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Output since the last key that counts as a turn's answer.
const BURST: usize = 512;
/// Quiet this long after a burst: the program waits.
const QUIET: Duration = Duration::from_secs(3);

#[derive(Default)]
struct Inner {
    scan: Scan,
    burst: usize,
    burst_start: Option<Instant>,
    last_out: Option<Instant>,
    notices: Vec<Notice>,
    reported: bool,
}

/// What the reader saw, shared with the watcher.
#[derive(Default)]
pub struct Seen(Mutex<Inner>);

impl Seen {
    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn output(&self, bytes: &[u8]) {
        let now = Instant::now();
        let mut s = self.lock();
        let found = s.scan.feed(bytes);
        s.notices.extend(found);
        s.notices.truncate(8);
        s.burst += bytes.len();
        s.burst_start.get_or_insert(now);
        s.last_out = Some(now);
    }

    /// The user typed or pasted: whatever comes next is a new turn.
    pub fn input(&self) {
        let mut s = self.lock();
        s.burst = 0;
        s.burst_start = None;
        s.reported = false;
    }
}

pub struct TeeReader {
    file: File,
    seen: Arc<Seen>,
}

impl Read for TeeReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.file.read(buf)?;
        if n > 0 {
            self.seen.output(&buf[..n]);
        }
        Ok(n)
    }
}

/// The PTY, with its reads passing through the scanner (the same open file: a dup of its fd).
pub struct Tee {
    pty: Pty,
    reader: TeeReader,
}

impl Tee {
    pub fn new(pty: Pty, seen: Arc<Seen>) -> io::Result<Tee> {
        let file = pty.file().try_clone()?;
        Ok(Tee { pty, reader: TeeReader { file, seen } })
    }
}

impl EventedReadWrite for Tee {
    type Reader = TeeReader;
    type Writer = File;

    unsafe fn register(&mut self, poll: &Arc<Poller>, interest: PollEvent, mode: PollMode) -> io::Result<()> {
        // SAFETY: the PTY outlives its registration, as the caller guarantees for this wrapper.
        unsafe { self.pty.register(poll, interest, mode) }
    }

    fn reregister(&mut self, poll: &Arc<Poller>, interest: PollEvent, mode: PollMode) -> io::Result<()> {
        self.pty.reregister(poll, interest, mode)
    }

    fn deregister(&mut self, poll: &Arc<Poller>) -> io::Result<()> {
        self.pty.deregister(poll)
    }

    fn reader(&mut self) -> &mut TeeReader {
        &mut self.reader
    }

    fn writer(&mut self) -> &mut File {
        self.pty.writer()
    }
}

impl EventedPty for Tee {
    fn next_child_event(&mut self) -> Option<ChildEvent> {
        self.pty.next_child_event()
    }
}

impl OnResize for Tee {
    fn on_resize(&mut self, size: WindowSize) {
        self.pty.on_resize(size)
    }
}

/// The foreground process of the terminal (its process group leader).
fn foreground(master: &File) -> Option<u32> {
    use std::os::fd::AsRawFd;
    // SAFETY: tcgetpgrp only reads the terminal's foreground group from a valid open fd.
    let pg = unsafe { libc::tcgetpgrp(master.as_raw_fd()) };
    (pg > 1).then_some(pg as u32)
}

fn argv(pid: u32) -> Vec<String> {
    let raw = std::fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
    raw.split(|b| *b == 0).filter(|a| !a.is_empty()).map(|a| String::from_utf8_lossy(a).into_owned()).collect()
}

/// Sleeping (waiting on a read, most likely the terminal).
fn sleeping(pid: u32) -> bool {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
    stat.rfind(')').and_then(|i| stat[i + 1..].split_whitespace().next()).is_some_and(|s| s == "S")
}

/// One ring per program: the session is this terminal and the foreground process.
fn ring(harness: &str, pid: u32, state: State, title: &str, detail: &str, elapsed: Option<u64>) {
    let mut ev = Event::new(harness, state);
    ev.title = title.into();
    ev.detail = detail.into();
    ev.cwd = std::fs::read_link(format!("/proc/{pid}/cwd")).map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
    ev.session = format!("term-{}-{pid}", std::process::id());
    ev.pids = os_bell::ancestry(pid);
    ev.elapsed = elapsed;
    ev.via = Via::Term;
    if let Err(e) = os_bell::send(&ev.sanitized()) {
        log::debug!("os-bell: {e}");
    }
}

/// Starts the watcher. `master` is the PTY's master side (for its foreground group).
pub fn spawn(seen: Arc<Seen>, master: File) {
    if std::env::var_os("OS_BELL_OFF").is_some_and(|v| !v.is_empty()) {
        return;
    }
    let _ = std::thread::Builder::new().name("bellwatch".into()).spawn(move || loop {
        std::thread::sleep(Duration::from_secs(1));
        let Some(fg) = foreground(&master) else { continue };
        let args = argv(fg);
        let harness = os_bell::harness_of(&args.iter().map(String::as_str).collect::<Vec<_>>());
        let (notices, idle) = {
            let mut s = seen.lock();
            let notices = std::mem::take(&mut s.notices);
            if !notices.is_empty() {
                s.reported = true;
            }
            let quiet = s.last_out.is_some_and(|t| t.elapsed() >= QUIET);
            let idle = harness.is_some() && !s.reported && s.burst >= BURST && quiet && sleeping(fg);
            let found = idle.then(|| (s.scan.tail(), s.burst_start.zip(s.last_out).map(|(a, b)| b.duration_since(a).as_secs())));
            if idle {
                s.reported = true;
            }
            (notices, found)
        };
        for n in notices {
            let state = if os_bell::prompt_like(&format!("{} {}", n.title, n.body)) { State::Blocked } else { State::Done };
            ring(harness.unwrap_or("term"), fg, state, &n.title, &n.body, None);
        }
        if let (Some(h), Some((tail, elapsed))) = (harness, idle) {
            let state = if os_bell::prompt_like(&tail) { State::Blocked } else { State::Done };
            let last = tail.lines().map(str::trim).filter(|l| !l.is_empty()).last().unwrap_or("").to_string();
            ring(h, fg, state, "", &last, elapsed);
        }
    });
}
