//! Keeps the shell's picture caches (`~/.cache/os/img`, `~/.cache/thumbnails`) under a size cap on the
//! stick: at most once a day, the least recently used files go first. Runs on a background thread at start.
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// Each cache is pruned down to this many bytes.
const CAP_BYTES: u64 = 200 * 1024 * 1024;
const EVERY: Duration = Duration::from_secs(24 * 3600);

fn cache_home() -> PathBuf {
    std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| crate::home_dir().join(".cache"))
}

/// Starts the daily prune in the background (does nothing when it ran in the last day).
pub(crate) fn spawn() {
    std::thread::spawn(|| {
        let home = crate::home_dir().join(".cache/os");
        let stamp = home.join("prune-stamp");
        if std::fs::metadata(&stamp).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|age| age < EVERY) {
            return;
        }
        for dir in [home.join("img"), cache_home().join("thumbnails")] {
            let freed = prune(&dir, CAP_BYTES);
            if freed > 0 {
                log::info!("[cache] {}: pruned {} KB", dir.display(), freed / 1024);
            }
        }
        let _ = std::fs::create_dir_all(&home);
        let _ = std::fs::write(&stamp, "");
    });
}

/// Every file under `dir` with its size and last use (the later of read and write time).
fn files(dir: &Path, out: &mut Vec<(SystemTime, u64, PathBuf)>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let Ok(meta) = e.metadata() else { continue };
        if meta.is_dir() {
            files(&e.path(), out);
        } else if meta.is_file() {
            let used = [meta.accessed().ok(), meta.modified().ok()].into_iter().flatten().max().unwrap_or(SystemTime::UNIX_EPOCH);
            out.push((used, meta.len(), e.path()));
        }
    }
}

/// Deletes the least recently used files until `dir` holds at most `cap` bytes. Returns the bytes freed.
pub(crate) fn prune(dir: &Path, cap: u64) -> u64 {
    let mut list = Vec::new();
    files(dir, &mut list);
    let mut total: u64 = list.iter().map(|f| f.1).sum();
    if total <= cap {
        return 0;
    }
    list.sort_by_key(|f| f.0);
    let mut freed = 0;
    for (_, size, path) in list {
        if total <= cap {
            break;
        }
        if std::fs::remove_file(&path).is_ok() {
            total -= size;
            freed += size;
        }
    }
    freed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_oldest_files_go_until_the_cap_holds() {
        let dir = std::env::temp_dir().join(format!("os-cachecap-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        let now = SystemTime::now();
        for (i, name) in ["old", "sub/mid", "new"].iter().enumerate() {
            let p = dir.join(name);
            std::fs::write(&p, vec![0u8; 100]).unwrap();
            let t = now - Duration::from_secs(1000 - i as u64 * 100);
            std::fs::File::options().write(true).open(&p).unwrap().set_times(std::fs::FileTimes::new().set_accessed(t).set_modified(t)).unwrap();
        }
        assert_eq!(prune(&dir, 300), 0, "under the cap nothing goes");
        assert_eq!(prune(&dir, 150), 200);
        assert!(!dir.join("old").exists() && !dir.join("sub/mid").exists() && dir.join("new").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
