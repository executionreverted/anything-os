//! The active Hyprland workspace (docs/workspaces.md 2.6), without the os-ws daemon: `j/activeworkspace`
//! on `.socket.sock` at start, then a thread reads `.socket2.sock` and forwards `workspacev2>>ID,NAME` over
//! a channel that the shared ticker drains, and flags windows that open, close or move (the window read
//! in apps.rs then runs at once). The socket error path retries every 2 s.
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::Duration;

/// This instance's socket folder (`$XDG_RUNTIME_DIR/hypr/<signature>`), if we run under Hyprland.
fn instance_dir() -> Option<PathBuf> {
    let sig = std::env::var("HYPRLAND_INSTANCE_SIGNATURE").ok()?;
    if sig.is_empty() || sig.len() > 128 || !sig.bytes().all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b)) {
        return None;
    }
    Some(PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?).join("hypr").join(sig))
}

#[cfg(unix)]
fn request(cmd: &str) -> Option<String> {
    use std::io::{Read, Write};
    let mut s = std::os::unix::net::UnixStream::connect(instance_dir()?.join(".socket.sock")).ok()?;
    s.set_read_timeout(Some(Duration::from_secs(2))).ok();
    s.write_all(cmd.as_bytes()).ok()?;
    let mut out = String::new();
    s.read_to_string(&mut out).ok()?;
    Some(out)
}

#[cfg(not(unix))]
fn request(_cmd: &str) -> Option<String> {
    None
}

/// Parses an event line `workspacev2>>ID,NAME` into the workspace id.
pub fn parse_event(line: &str) -> Option<i64> {
    let rest = line.strip_prefix("workspacev2>>")?;
    rest.split(',').next()?.trim().parse().ok()
}

/// A window opened, closed or moved to another workspace.
fn window_event(line: &str) -> bool {
    ["openwindow>>", "closewindow>>", "movewindowv2>>"].iter().any(|p| line.starts_with(p))
}

pub struct ActiveWs {
    /// None without Hyprland (every tile shows).
    pub id: Option<i64>,
    rx: Option<Receiver<i64>>,
    windows: Arc<AtomicBool>,
}

impl ActiveWs {
    pub fn start() -> Self {
        let windows = Arc::new(AtomicBool::new(false));
        let Some(dir) = instance_dir() else { return Self { id: None, rx: None, windows } };
        let id = request("j/activeworkspace")
            .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
            .and_then(|v| v["id"].as_i64());
        let (tx, rx) = channel();
        let flag = windows.clone();
        std::thread::spawn(move || events(dir.join(".socket2.sock"), tx, flag));
        Self { id, rx: Some(rx), windows }
    }

    /// A window opened, closed or moved since the last call.
    pub fn windows_changed(&self) -> bool {
        self.windows.swap(false, Ordering::AcqRel)
    }

    /// Takes queued switches; true when the active workspace changed.
    pub fn poll(&mut self) -> bool {
        let Some(rx) = &self.rx else { return false };
        let mut changed = false;
        while let Ok(id) = rx.try_recv() {
            if self.id != Some(id) {
                self.id = Some(id);
                changed = true;
            }
        }
        changed
    }
}

#[cfg(unix)]
fn events(path: PathBuf, tx: std::sync::mpsc::Sender<i64>, windows: Arc<AtomicBool>) {
    use std::io::{BufRead, BufReader};
    loop {
        if let Ok(stream) = std::os::unix::net::UnixStream::connect(&path) {
            for line in BufReader::new(stream).lines() {
                let Ok(line) = line else { break };
                if window_event(&line) {
                    windows.store(true, Ordering::Release);
                }
                if let Some(id) = parse_event(&line) {
                    if tx.send(id).is_err() {
                        return;
                    }
                }
            }
        }
        // The compositor went away (or restarts its socket): try again.
        std::thread::sleep(Duration::from_secs(2));
    }
}

#[cfg(not(unix))]
fn events(_path: PathBuf, _tx: std::sync::mpsc::Sender<i64>, _windows: Arc<AtomicBool>) {}

/// Switches to an intent workspace by id (names would create a second workspace, section 2.3).
pub fn focus(index: i64) {
    if !(1..=9).contains(&index) {
        return;
    }
    std::thread::spawn(move || {
        if request(&format!("dispatch hl.dsp.focus({{ workspace = {index} }})")).map(|r| r.trim() == "ok") != Some(true) {
            log::warn!("[ws] focus workspace {index} failed");
        }
    });
}

#[cfg(test)]
mod tests {
    use super::{parse_event, window_event};

    #[test]
    fn workspace_events() {
        assert_eq!(parse_event("workspacev2>>3,fun"), Some(3));
        assert_eq!(parse_event("workspacev2>>1,work,extra"), Some(1));
        assert_eq!(parse_event("workspace>>3"), None);
        assert_eq!(parse_event("workspacev2>>x,fun"), None);
        assert_eq!(parse_event("activewindowv2>>55d0"), None);
        assert!(window_event("openwindow>>55d0,1,foot,foot") && window_event("closewindow>>55d0"));
        assert!(!window_event("activewindowv2>>55d0") && !window_event("workspacev2>>1,work"));
    }
}
