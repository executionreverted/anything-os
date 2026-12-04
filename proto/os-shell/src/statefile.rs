//! Small helpers for the shell's state files, which live on a USB stick: atomic writes (tmp, fsync,
//! rename), writes that are skipped when nothing changed, a debounce for bursts of changes, and loading
//! that survives a truncated or corrupt file (a pulled stick leaves those).
use serde_json::Value;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Writes `bytes` to `path` so a reader sees the old file or the new one, never half of it.
pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    let done = (|| {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        std::fs::rename(&tmp, path)
    })();
    if done.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    done
}

/// Like `write_atomic`, but does nothing when the file already holds exactly these bytes.
/// Returns whether it wrote.
pub(crate) fn write_if_changed(path: &Path, bytes: &[u8]) -> std::io::Result<bool> {
    if std::fs::metadata(path).is_ok_and(|m| m.len() == bytes.len() as u64) && std::fs::read(path).is_ok_and(|old| old == bytes) {
        return Ok(false);
    }
    write_atomic(path, bytes).map(|_| true)
}

/// Keeps a broken state file as `<name>.corrupt` (the newest one) so it can be looked at later.
pub(crate) fn quarantine(path: &Path) {
    let mut to = path.as_os_str().to_owned();
    to.push(".corrupt");
    log::warn!("[state] {} is corrupt; kept as {} and starting from defaults", path.display(), Path::new(&to).display());
    let _ = std::fs::rename(path, PathBuf::from(to));
}

/// Parses a state file. Missing: None. Zero-length or not JSON: the file is quarantined and None.
pub(crate) fn load_json(path: &Path) -> Option<Value> {
    let text = match std::fs::read(path) {
        Ok(t) => t,
        Err(_) => return None,
    };
    match serde_json::from_slice::<Value>(&text) {
        Ok(v) => Some(v),
        Err(_) => {
            quarantine(path);
            None
        }
    }
}

/// Coalesces bursts of changes into one write per `every`.
#[derive(Default)]
pub(crate) struct Debounce {
    since: Option<Instant>,
}

impl Debounce {
    /// Something changed; the first change of a burst starts the clock.
    pub fn mark(&mut self, now: Instant) {
        self.since.get_or_insert(now);
    }
    pub fn dirty(&self) -> bool {
        self.since.is_some()
    }
    /// True once, when a change has waited `every`; the burst is then over.
    pub fn take_due(&mut self, now: Instant, every: Duration) -> bool {
        match self.since {
            Some(s) if now.saturating_duration_since(s) >= every => {
                self.since = None;
                true
            }
            _ => false,
        }
    }
    /// Takes the pending change regardless of time (a flush at shutdown).
    pub fn take(&mut self) -> bool {
        self.since.take().is_some()
    }
    /// When the pending change is due.
    pub fn due_at(&self, every: Duration) -> Option<Instant> {
        self.since.map(|s| s + every)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("os-statefile-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn write_if_changed_skips_identical_bytes() {
        let d = dir("wic");
        let p = d.join("a.json");
        assert!(write_if_changed(&p, b"{}").unwrap());
        assert!(!write_if_changed(&p, b"{}").unwrap());
        assert!(write_if_changed(&p, b"{\"a\":1}").unwrap());
        assert!(!d.join("a.json.tmp").exists());
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn corrupt_and_empty_files_are_quarantined() {
        let d = dir("corrupt");
        let p = d.join("s.json");
        std::fs::write(&p, "").unwrap();
        assert!(load_json(&p).is_none());
        assert!(!p.exists() && d.join("s.json.corrupt").exists());
        std::fs::write(&p, "{\"a\": [1, 2").unwrap();
        assert!(load_json(&p).is_none());
        std::fs::write(&p, "{\"a\":1}").unwrap();
        assert_eq!(load_json(&p).unwrap()["a"], 1);
        assert!(load_json(&d.join("missing.json")).is_none());
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn debounce_coalesces_a_burst() {
        let every = Duration::from_secs(2);
        let t0 = Instant::now();
        let mut d = Debounce::default();
        assert!(!d.take_due(t0, every));
        d.mark(t0);
        d.mark(t0 + Duration::from_millis(900));
        assert!(!d.take_due(t0 + Duration::from_secs(1), every));
        assert_eq!(d.due_at(every), Some(t0 + every));
        assert!(d.take_due(t0 + every, every));
        assert!(!d.dirty() && !d.take_due(t0 + every * 2, every));
        d.mark(t0);
        assert!(d.take() && !d.take());
    }
}
