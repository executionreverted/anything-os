//! Small helpers: clock (with the `OS_WS_NOW` test override), atomic private writes, flock, hashing, log.

use chrono::{DateTime, FixedOffset, Local};
use sha2::{Digest, Sha256};
use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::os::unix::io::AsRawFd;
use std::path::Path;

use crate::paths::Paths;

pub type Time = DateTime<FixedOffset>;

/// Current local time; `OS_WS_NOW` (RFC 3339) replaces it in tests.
pub fn now() -> Time {
    if let Ok(s) = std::env::var("OS_WS_NOW") {
        if let Ok(t) = DateTime::parse_from_rfc3339(&s) {
            return t;
        }
    }
    Local::now().fixed_offset()
}

pub fn fmt_time(t: &Time) -> String {
    t.to_rfc3339_opts(chrono::SecondsFormat::Secs, false)
}

pub fn parse_time(s: &str) -> Option<Time> {
    DateTime::parse_from_rfc3339(s).ok()
}

/// Local day `YYYY-MM-DD` of a time (in its own offset).
pub fn day(t: &Time) -> String {
    t.format("%Y-%m-%d").to_string()
}

pub fn epoch_secs(t: &Time) -> i64 {
    t.timestamp()
}

/// Creates a directory (and parents) and makes the leaf private.
pub fn ensure_dir(p: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(p)?;
    let _ = std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o700));
    Ok(())
}

/// Writes `data` to `path` atomically (tmp file in the same folder, fsync, rename), mode 0600.
pub fn write_atomic(path: &Path, data: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.exists() {
            ensure_dir(parent)?;
        }
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = std::path::PathBuf::from(tmp);
    {
        let mut f = OpenOptions::new().create(true).write(true).truncate(true).mode(0o600).open(&tmp)?;
        f.write_all(data)?;
        f.sync_all()?;
    }
    std::fs::rename(&tmp, path)
}

/// Keeps a corrupt state file as `<name>.corrupt` (the newest one) and logs a warning.
pub fn quarantine(path: &Path) {
    let mut to = path.as_os_str().to_owned();
    to.push(".corrupt");
    eprintln!("os-workspaces: {} is corrupt; kept as {}", path.display(), Path::new(&to).display());
    let _ = std::fs::rename(path, std::path::PathBuf::from(to));
}

/// Reads a small text file (refuses files above `max` bytes).
pub fn read_limited(path: &Path, max: u64) -> std::io::Result<String> {
    let f = File::open(path)?;
    let len = f.metadata()?.len();
    if len > max {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "file too large"));
    }
    let mut s = String::new();
    f.take(max).read_to_string(&mut s)?;
    Ok(s)
}

/// An exclusive flock, released when dropped.
pub struct FileLock(#[allow(dead_code)] File);

/// `Ok(None)` when `nonblock` and someone else holds the lock.
pub fn lock_file(path: &Path, nonblock: bool) -> std::io::Result<Option<FileLock>> {
    if let Some(parent) = path.parent() {
        if !parent.exists() {
            ensure_dir(parent)?;
        }
    }
    let f = OpenOptions::new().create(true).read(true).write(true).mode(0o600).open(path)?;
    let op = libc::LOCK_EX | if nonblock { libc::LOCK_NB } else { 0 };
    if unsafe { libc::flock(f.as_raw_fd(), op) } != 0 {
        let e = std::io::Error::last_os_error();
        if e.raw_os_error() == Some(libc::EWOULDBLOCK) {
            return Ok(None);
        }
        return Err(e);
    }
    Ok(Some(FileLock(f)))
}

pub fn sha256_hex(data: &[u8]) -> String {
    let d = Sha256::digest(data);
    let mut s = String::from("sha256:");
    for b in d {
        s.push_str(&format!("{b:02x}"));
    }
    s
}

/// 16 random hex characters.
pub fn nonce() -> String {
    let mut b = [0u8; 8];
    if let Ok(mut f) = File::open("/dev/urandom") {
        let _ = f.read_exact(&mut b);
    }
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// Appends one line to daemon.log (rotated at 1 MB, one `.1`). Callers log names, ids and codes only:
/// never prompt text, briefs, hints, URLs, argv, window titles or agent replies.
pub fn log(paths: &Paths, msg: &str) {
    let path = paths.log();
    if std::fs::metadata(&path).map(|m| m.len() > 1_000_000).unwrap_or(false) {
        let _ = std::fs::rename(&path, paths.state.join("daemon.log.1"));
    }
    if !paths.state.exists() {
        let _ = ensure_dir(&paths.state);
    }
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).mode(0o600).open(&path) {
        let _ = writeln!(f, "{} [{}] {}", fmt_time(&now()), std::process::id(), msg);
    }
}

pub fn mtime_secs(path: &Path) -> Option<i64> {
    let m = std::fs::metadata(path).ok()?;
    let t = m.modified().ok()?;
    Some(t.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs() as i64)
}

pub fn mtime_nanos(path: &Path) -> u128 {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0)
}
