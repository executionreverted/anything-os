//! Hyprland IPC: request socket (`.socket.sock`) and event socket (`.socket2.sock`) of ONE instance,
//! the one named by `HYPRLAND_INSTANCE_SIGNATURE` (never "the newest instance dir").

use serde_json::Value;
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::Duration;

pub struct Hypr {
    pub dir: PathBuf,
    pub sig: String,
}

impl Hypr {
    pub fn from_env() -> Result<Hypr, String> {
        let sig = std::env::var("HYPRLAND_INSTANCE_SIGNATURE").map_err(|_| "HYPRLAND_INSTANCE_SIGNATURE is not set")?;
        if sig.is_empty() || sig.len() > 128 || !sig.bytes().all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b)) {
            return Err("invalid HYPRLAND_INSTANCE_SIGNATURE".into());
        }
        let rt = std::env::var_os("XDG_RUNTIME_DIR").ok_or("XDG_RUNTIME_DIR is not set")?;
        Ok(Hypr { dir: PathBuf::from(rt).join("hypr").join(&sig), sig })
    }

    pub fn request(&self, cmd: &str) -> Result<String, String> {
        let mut s = UnixStream::connect(self.dir.join(".socket.sock")).map_err(|e| format!("hyprland socket: {e}"))?;
        s.set_read_timeout(Some(Duration::from_secs(3))).ok();
        s.set_write_timeout(Some(Duration::from_secs(3))).ok();
        s.write_all(cmd.as_bytes()).map_err(|e| format!("hyprland socket write: {e}"))?;
        let mut out = Vec::new();
        s.read_to_end(&mut out).map_err(|e| format!("hyprland socket read: {e}"))?;
        Ok(String::from_utf8_lossy(&out).into_owned())
    }

    pub fn json(&self, cmd: &str) -> Result<Value, String> {
        let r = self.request(cmd)?;
        serde_json::from_str(&r).map_err(|_| format!("hyprland: unexpected reply to {cmd}"))
    }

    /// Sends one dispatch built by `dsp` (validated tokens only).
    pub fn dispatch(&self, expr: &str) -> Result<(), String> {
        let r = self.request(&format!("dispatch {expr}"))?;
        if r.trim() == "ok" {
            Ok(())
        } else {
            Err("hyprland refused the dispatch".into())
        }
    }

    pub fn reload(&self) -> Result<(), String> {
        let r = self.request("reload")?;
        if r.trim() == "ok" {
            Ok(())
        } else {
            Err("hyprland reload failed".into())
        }
    }

    /// Compositor pid from the first line of `hyprland.lock`.
    pub fn compositor_pid(&self) -> Option<i32> {
        let text = std::fs::read_to_string(self.dir.join("hyprland.lock")).ok()?;
        text.lines().next()?.trim().parse().ok()
    }

    /// The compositor pid, waiting up to `wait` for `hyprland.lock` to appear (it is written after the
    /// config's `hyprland.start` hook runs).
    pub fn wait_compositor_pid(&self, wait: Duration) -> Option<i32> {
        let until = std::time::Instant::now() + wait;
        loop {
            if let Some(pid) = self.compositor_pid() {
                return Some(pid);
            }
            if std::time::Instant::now() >= until {
                return None;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    pub fn connect_events(&self) -> std::io::Result<UnixStream> {
        UnixStream::connect(self.dir.join(".socket2.sock"))
    }

    pub fn active_workspace(&self) -> Option<i64> {
        self.json("j/activeworkspace").ok()?.get("id")?.as_i64()
    }

    /// `(address, class, pid, workspace id, floating)` of every client.
    pub fn clients(&self) -> Result<Vec<Client>, String> {
        let v = self.json("j/clients")?;
        let mut out = Vec::new();
        for c in v.as_array().cloned().unwrap_or_default() {
            out.push(Client {
                address: norm_addr(c["address"].as_str().unwrap_or("")),
                class: c["class"].as_str().unwrap_or("").to_string(),
                pid: c["pid"].as_i64().unwrap_or(-1),
                ws: c["workspace"]["id"].as_i64().unwrap_or(0),
                floating: c["floating"].as_bool().unwrap_or(false),
            });
        }
        Ok(out)
    }
}

#[derive(Clone, Debug)]
pub struct Client {
    pub address: String,
    pub class: String,
    pub pid: i64,
    pub ws: i64,
    #[allow(dead_code)]
    pub floating: bool,
}

/// Event-socket addresses come without `0x`; `j/clients` has it. Normalise to `0x...` lowercase.
pub fn norm_addr(s: &str) -> String {
    let s = s.trim().to_ascii_lowercase();
    if s.starts_with("0x") {
        s
    } else {
        format!("0x{s}")
    }
}

pub fn pid_alive(pid: i32) -> bool {
    if pid <= 0 {
        return false;
    }
    let r = unsafe { libc::kill(pid, 0) };
    r == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

/// True if `/proc/<pid>/environ` carries `OS_WS_SPAWN=<ws>` (set by `os-ws spawn`).
pub fn spawned_by_os_ws(pid: i64) -> Option<String> {
    if pid <= 0 {
        return None;
    }
    let env = std::fs::read(format!("/proc/{pid}/environ")).ok()?;
    for item in env.split(|b| *b == 0) {
        if let Some(v) = item.strip_prefix(b"OS_WS_SPAWN=") {
            return String::from_utf8(v.to_vec()).ok();
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::Hypr;
    use std::time::{Duration, Instant};

    #[test]
    fn waits_for_the_lock_written_after_start() {
        let dir = std::env::temp_dir().join(format!("os-ws-lock-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let _ = std::fs::remove_file(dir.join("hyprland.lock"));
        let h = Hypr { dir: dir.clone(), sig: "t".into() };
        assert_eq!(h.wait_compositor_pid(Duration::from_millis(150)), None, "no lock: gives up after the wait");
        let lock = dir.join("hyprland.lock");
        let writer = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            std::fs::write(lock, "4242
wayland-1
").unwrap();
        });
        let t = Instant::now();
        assert_eq!(h.wait_compositor_pid(Duration::from_secs(5)), Some(4242));
        assert!(t.elapsed() < Duration::from_secs(2));
        writer.join().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
