//! The top bar's status sources: network, sound, power, weather and the contextual modules
//! (bar/context.rs). Each one lives on its own threads and prefers an event stream to polling
//! (`nmcli monitor`, `pactl subscribe`, the power file's mtime); when its data changes it writes into the shared `Status` and wakes the bar, and
//! only the bar redraws. Nothing here runs on the UI thread.
pub mod agentkey;
pub mod bell;
pub mod bt;
pub mod cartridge;
pub mod dotlogo;
pub mod calendar;
pub mod context;
pub mod focus;
pub mod history;
pub mod ledger;
pub mod media;
pub mod meter;
pub mod more;
pub mod net;
pub mod panels;
pub mod power;
pub mod scrim;
pub mod sound;
pub mod ui;
pub mod weather;
pub mod wsdrop;
pub mod wsorder;
pub mod wstabs;
pub mod wsthumbs;

use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, MutexGuard};

#[derive(Default, Clone)]
pub struct Status {
    pub net: Option<net::Net>,
    pub sound: Option<sound::Sound>,
    pub power: Option<power::Power>,
    pub weather: Option<weather::Weather>,
    /// What a player plays (bar/media.rs); None when nothing plays or is paused.
    pub media: Option<media::Media>,
    /// The calendar dropdown's days, read when it opens (bar/calendar.rs).
    pub calendar: calendar::Agenda,
    /// Mic, camera, screen share, keyboard layout, keep awake (bar/context.rs).
    pub signals: context::Signals,
    /// Bluetooth; None without an adapter (bar/bt.rs).
    pub bt: Option<bt::Bt>,
    /// CPU and memory, read only while the meter is shown (bar/meter.rs).
    pub meter: Option<meter::Meter>,
}

/// The bar's status for readers off the UI thread (the rules engine reads the network from it).
static SHARED: std::sync::OnceLock<Hub> = std::sync::OnceLock::new();

/// The bar's status once the bar started.
pub fn shared() -> Option<Hub> {
    SHARED.get().cloned()
}

/// The shared status and the bar's wake-up line (one pending wake is enough: the bar reads everything).
#[derive(Clone)]
pub struct Hub {
    status: Arc<Mutex<Status>>,
    wake: async_channel::Sender<()>,
}

impl Hub {
    /// Starts every source; the receiver fires when something the bar shows changed.
    pub fn start() -> (Self, async_channel::Receiver<()>) {
        let (wake, rx) = async_channel::bounded(1);
        let hub = Self { status: Arc::new(Mutex::new(Status::default())), wake };
        let _ = SHARED.set(hub.clone());
        // The offscreen shots (shot.rs) set the status each scene shows.
        if cfg!(test) && std::env::var_os("OS_SHELL_SHOT").is_some() {
            return (hub, rx);
        }
        net::start(hub.clone());
        sound::start(hub.clone());
        power::start(hub.clone());
        weather::start(hub.clone());
        media::start(hub.clone());
        context::start(hub.clone());
        bt::start(hub.clone());
        meter::start(hub.clone());
        (hub, rx)
    }

    pub fn read(&self) -> MutexGuard<'_, Status> {
        self.status.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Applies a change; `f` returns whether anything visible changed (then the bar is woken).
    pub fn update(&self, f: impl FnOnce(&mut Status) -> bool) {
        if f(&mut self.read()) {
            let _ = self.wake.try_send(());
        }
    }
}

/// Runs a program and returns its stdout, or the first line of its error output.
pub fn run(prog: &str, args: &[&str]) -> Result<String, String> {
    let out = Command::new(prog).args(args).stdin(Stdio::null()).output().map_err(|e| format!("{prog}: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        let err = String::from_utf8_lossy(&out.stderr);
        let line = err.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("failed");
        Err(line.strip_prefix("Error: ").unwrap_or(line).to_string())
    }
}

/// Is the program on PATH?
pub fn has(prog: &str) -> bool {
    std::env::var_os("PATH").map_or(false, |p| std::env::split_paths(&p).any(|d| d.join(prog).is_file()))
}

/// Splits one `nmcli -t` line: fields are ':'-separated, literal ':' and '\' are backslash-escaped.
pub fn split_terse(line: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                if let Some(n) = chars.next() {
                    out.last_mut().unwrap().push(n);
                }
            }
            ':' => out.push(String::new()),
            c => out.last_mut().unwrap().push(c),
        }
    }
    out
}

/// Starts `prog args` and calls `on_line` for each line it prints, restarting it 5 s after it exits
/// (a daemon restart). Returns at once if the program is missing; stops when `on_line` returns false.
pub fn follow(prog: &'static str, args: &'static [&'static str], mut on_line: impl FnMut(&str) -> bool + Send + 'static) {
    use std::io::{BufRead, BufReader};
    std::thread::spawn(move || loop {
        let Ok(mut child) = Command::new(prog).args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn() else {
            return;
        };
        let stdout = child.stdout.take().expect("stdout");
        for line in BufReader::new(stdout).lines() {
            let Ok(line) = line else { break };
            if !on_line(&line) {
                let _ = child.kill();
                let _ = child.wait();
                return;
            }
        }
        let _ = child.wait();
        std::thread::sleep(std::time::Duration::from_secs(5));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terse_fields() {
        assert_eq!(split_terse("*:Cafe\\:5:40"), vec!["*", "Cafe:5", "40"]);
        assert_eq!(split_terse(""), vec![""]);
    }
}
