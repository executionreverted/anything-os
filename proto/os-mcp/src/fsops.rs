//! File helpers: atomic writes, JSON reads, moves that work across filesystems.
use serde_json::Value;
use std::path::Path;

pub fn read_json(path: &Path) -> Option<Value> {
    std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str(&t).ok())
}

/// Writes through a temp file and a rename, so the shell never reads half a file.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let tmp = path.with_extension("tmp");
    // fsync before the rename, so a power loss leaves the old file or the new one, never an empty one.
    (|| {
        use std::io::Write;
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()
    })()
    .map_err(|e| format!("{}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, path).map_err(|e| format!("{}: {e}", path.display()))
}

pub fn write_json(path: &Path, value: &Value) -> Result<(), String> {
    write_atomic(path, &serde_json::to_vec_pretty(value).unwrap_or_default())
}

/// rename(), falling back to copy + delete across filesystems (e.g. /tmp is tmpfs).
pub fn move_path(from: &Path, to: &Path) -> std::io::Result<()> {
    match std::fs::rename(from, to) {
        Ok(()) => Ok(()),
        Err(e) if e.raw_os_error() == Some(18) => {
            copy_tree(from, to)?;
            if from.is_dir() { std::fs::remove_dir_all(from) } else { std::fs::remove_file(from) }
        }
        Err(e) => Err(e),
    }
}

pub fn copy_tree(from: &Path, to: &Path) -> std::io::Result<()> {
    if from.is_dir() {
        std::fs::create_dir_all(to)?;
        for e in std::fs::read_dir(from)? {
            let e = e?;
            copy_tree(&e.path(), &to.join(e.file_name()))?;
        }
        Ok(())
    } else {
        std::fs::copy(from, to).map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_truncated_json_reads_as_none_and_an_atomic_write_leaves_no_temp() {
        let dir = std::env::temp_dir().join(format!("os-mcp-fsops-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("a.json");
        std::fs::write(&p, "{\"x\": [1,").unwrap();
        assert!(read_json(&p).is_none());
        std::fs::write(&p, "").unwrap();
        assert!(read_json(&p).is_none());
        write_json(&p, &serde_json::json!({ "x": 1 })).unwrap();
        assert_eq!(read_json(&p).unwrap()["x"], 1);
        assert!(!dir.join("a.tmp").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
