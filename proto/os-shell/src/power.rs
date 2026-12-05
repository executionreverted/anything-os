//! The power mode inside the shell: one reader of `$XDG_RUNTIME_DIR/os/power` (os_ui::powermode,
//! kept by `os-shell --power-watch`, powerwatch.rs), woken by inotify, never polled. The top bar's
//! battery key, the rules engine, the heartbeat and the battery actions (60 Hz, low battery, local
//! models) read it from here or subscribe to its changes.
use os_ui::powermode::{Mode, Reading};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

/// On battery the timed heartbeat comes at most this often.
pub(crate) const BATTERY_HEARTBEAT: Duration = Duration::from_secs(30 * 60);

/// How often the timed heartbeat comes under `mode`; None: not now (on battery while the screen is
/// locked, on low battery at all; the beat that was due comes when that ends). The /heartbeat command
/// and the user's own turns never wait.
pub(crate) fn heartbeat_every(base: Duration, mode: Mode, locked: bool) -> Option<Duration> {
    match mode {
        Mode::Ac => Some(base),
        Mode::Battery if locked => None,
        Mode::Battery => Some(base.max(BATTERY_HEARTBEAT)),
        Mode::Low => None,
    }
}

type Listener = Box<dyn Fn(&Option<Reading>) + Send>;

struct Hub {
    now: Mutex<Option<Reading>>,
    listeners: Mutex<Vec<Listener>>,
}

fn hub() -> &'static Hub {
    static HUB: OnceLock<Hub> = OnceLock::new();
    HUB.get_or_init(|| Hub { now: Mutex::new(None), listeners: Mutex::new(Vec::new()) })
}

/// Reads the file and watches it (once; later calls do nothing).
pub(crate) fn start() {
    static STARTED: OnceLock<()> = OnceLock::new();
    if STARTED.set(()).is_err() {
        return;
    }
    let Some(path) = os_ui::powermode::path() else { return };
    if let Err(e) = watch(path, store) {
        log::warn!("[power] no watch on the power file: {e}");
    }
}

fn read_at(path: &Path) -> Option<Reading> {
    std::fs::read_to_string(path).ok().map(|l| Reading::parse(&l))
}

/// Reads `path` now and after every write or replace of it (`on` runs on the watcher's thread).
fn watch(path: PathBuf, on: impl Fn(Option<Reading>) + Send + 'static) -> std::io::Result<()> {
    on(read_at(&path));
    let p = path.clone();
    os_ui::fswatch::spawn(vec![path], move || on(read_at(&p)))
}

/// Keeps a reading; listeners run when it changed.
fn store(next: Option<Reading>) {
    {
        let mut now = hub().now.lock().unwrap_or_else(|e| e.into_inner());
        if *now == next {
            return;
        }
        *now = next.clone();
    }
    for l in hub().listeners.lock().unwrap_or_else(|e| e.into_inner()).iter() {
        l(&next);
    }
    crate::wake::poke();
}

/// The reading now; None without a writer (or before it wrote).
pub(crate) fn reading() -> Option<Reading> {
    hub().now.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// The mode now (AC when nothing is known).
pub(crate) fn mode() -> Mode {
    reading().map_or(Mode::Ac, |r| r.mode)
}

/// Runs `f` with the reading now and after every change (on the watcher's thread: keep it short).
pub(crate) fn subscribe(f: impl Fn(&Option<Reading>) + Send + 'static) {
    f(&reading());
    hub().listeners.lock().unwrap_or_else(|e| e.into_inner()).push(Box::new(f));
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;

    #[test]
    fn the_heartbeat_slows_on_battery_and_waits_while_locked_or_low() {
        let ten = Duration::from_secs(600);
        assert_eq!(heartbeat_every(ten, Mode::Ac, false), Some(ten));
        assert_eq!(heartbeat_every(ten, Mode::Ac, true), Some(ten), "plugged in: as before");
        assert_eq!(heartbeat_every(ten, Mode::Battery, false), Some(BATTERY_HEARTBEAT));
        assert_eq!(heartbeat_every(Duration::from_secs(3600), Mode::Battery, false), Some(Duration::from_secs(3600)), "a slower setting stays");
        assert_eq!(heartbeat_every(ten, Mode::Battery, true), None, "none while locked");
        assert_eq!(heartbeat_every(ten, Mode::Low, false), None, "none on low battery");
    }

    #[test]
    fn a_reader_follows_the_file() {
        let dir = std::env::temp_dir().join(format!("os-shell-power-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let file = dir.join("os/power");
        let (tx, rx) = channel();
        watch(file.clone(), move |r| {
            let _ = tx.send(r.map(|r| r.mode));
        })
        .unwrap();
        assert_eq!(rx.recv_timeout(Duration::from_secs(1)).unwrap(), None, "no writer yet");
        // The watcher arms on its own thread; under a loaded parallel test run the folder could appear
        // before it does, and a change made before the arm is not an event.
        std::thread::sleep(Duration::from_millis(300));
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        // Written as the watcher does: a temp file renamed over it.
        let put = |line: &str| {
            let tmp = file.with_extension("tmp");
            std::fs::write(&tmp, line).unwrap();
            std::fs::rename(&tmp, &file).unwrap();
        };
        put("ac=0 battery=50 charging=0 mode=battery since=1\n");
        let mut seen = Vec::new();
        while let Ok(m) = rx.recv_timeout(Duration::from_secs(2)) {
            seen.push(m);
            if m == Some(Mode::Battery) {
                break;
            }
        }
        assert_eq!(seen.last(), Some(&Some(Mode::Battery)), "{seen:?}");
        put("ac=0 battery=19 charging=0 mode=low since=2\n");
        let low = (0..5).filter_map(|_| rx.recv_timeout(Duration::from_secs(2)).ok()).find(|m| *m == Some(Mode::Low));
        assert_eq!(low, Some(Some(Mode::Low)));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
