//! The freedesktop trash (Trash spec): `~/.local/share/Trash/{files,info}` with one
//! `<name>.trashinfo` per item. Items on another filesystem go to that filesystem's
//! `$topdir/.Trash-$uid`, so trashing a file on a USB drive never copies it home.
use crate::fsops::{self, Entry};
use std::io::Write;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// One trashed item: where its trash is, its name there and where it came from.
#[derive(Clone, Debug)]
pub struct Trashed {
    pub root: PathBuf,
    pub id: String,
    pub original: PathBuf,
}

pub fn home_trash() -> PathBuf {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| fsops::home().join(".local/share"))
        .join("Trash")
}

/// The mount point holding `path`: the highest ancestor on the same device.
fn mount_root(path: &Path, dev: u64) -> PathBuf {
    let mut top = path.to_path_buf();
    let mut cur = path.parent();
    while let Some(p) = cur {
        match std::fs::metadata(p) {
            Ok(m) if m.dev() == dev => top = p.to_path_buf(),
            _ => break,
        }
        cur = p.parent();
    }
    top
}

/// The trash for `path`: the home trash on the home filesystem, else `$topdir/.Trash-$uid`.
fn trash_for(path: &Path) -> std::io::Result<PathBuf> {
    let home = home_trash();
    std::fs::create_dir_all(home.join("files"))?;
    std::fs::create_dir_all(home.join("info"))?;
    let dev = std::fs::symlink_metadata(path)?.dev();
    if std::fs::metadata(&home)?.dev() == dev {
        return Ok(home);
    }
    // SAFETY: getuid has no preconditions.
    let uid = unsafe { libc::getuid() };
    let top = mount_root(path, dev).join(format!(".Trash-{uid}"));
    std::fs::create_dir_all(top.join("files"))?;
    std::fs::create_dir_all(top.join("info"))?;
    Ok(top)
}

/// Moves `path` into the trash and writes its .trashinfo.
pub fn trash(path: &Path) -> std::io::Result<Trashed> {
    let original = std::fs::canonicalize(path.parent().unwrap_or(Path::new("/")))?.join(path.file_name().unwrap_or_default());
    let root = trash_for(path)?;
    let name = original.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "item".into());
    // Reserve the name by creating its info file exclusively (the spec's atomic step).
    let (id, mut info) = (1..)
        .map(|n| if n == 1 { name.clone() } else { format!("{name}.{n}") })
        .find_map(|id| {
            let f = std::fs::OpenOptions::new().write(true).create_new(true).open(root.join("info").join(format!("{id}.trashinfo")));
            match f {
                Ok(f) => Some(Ok((id, f))),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => None,
                Err(e) => Some(Err(e)),
            }
        })
        .expect("an unbounded range always finds a free name")?;
    let text = format!("[Trash Info]\nPath={}\nDeletionDate={}\n", fsops::uri_encode(&original), fsops::iso_time(SystemTime::now()));
    let info_path = root.join("info").join(format!("{id}.trashinfo"));
    if let Err(e) = info.write_all(text.as_bytes()).and_then(|_| crate::jobs::move_path(path, &root.join("files").join(&id))) {
        let _ = std::fs::remove_file(&info_path);
        return Err(e);
    }
    log::info!("[trash] {} -> {}", original.display(), id);
    Ok(Trashed { root, id, original })
}

/// The original path recorded in a .trashinfo.
fn read_info(root: &Path, id: &str) -> Option<(PathBuf, String)> {
    let text = std::fs::read_to_string(root.join("info").join(format!("{id}.trashinfo"))).ok()?;
    let path = text.lines().find_map(|l| l.strip_prefix("Path="))?;
    let date = text.lines().find_map(|l| l.strip_prefix("DeletionDate=")).unwrap_or("").replace('T', " ");
    let p = fsops::uri_decode(path);
    // Relative paths (topdir trashes) are relative to the trash's filesystem root.
    let p = if p.is_absolute() { p } else { root.parent().unwrap_or(Path::new("/")).join(p) };
    Some((p, date))
}

/// Puts a trashed item back (next to a same-named item if the place is taken); returns where.
pub fn restore(t: &Trashed) -> std::io::Result<PathBuf> {
    let parent = t.original.parent().unwrap_or(Path::new("/"));
    std::fs::create_dir_all(parent)?;
    let name = t.original.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| t.id.clone());
    let to = fsops::free_name(parent, &name);
    crate::jobs::move_path(&t.root.join("files").join(&t.id), &to)?;
    let _ = std::fs::remove_file(t.root.join("info").join(format!("{}.trashinfo", t.id)));
    Ok(to)
}

/// The record for an item listed in the home trash.
pub fn record(id: &str) -> Option<Trashed> {
    let root = home_trash();
    let (original, _) = read_info(&root, id)?;
    Some(Trashed { root, id: id.to_string(), original })
}

/// The home trash as entries: `note` is the original folder and deletion time.
pub fn list() -> Vec<Entry> {
    let root = home_trash();
    let Ok(rd) = std::fs::read_dir(root.join("files")) else { return Vec::new() };
    rd.flatten()
        .filter_map(|d| {
            let id = d.file_name().to_string_lossy().into_owned();
            let mut e = fsops::entry_of(&d.path())?;
            if let Some((original, date)) = read_info(&root, &id) {
                e.name = original.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or(e.name);
                e.note = Some(format!("{}, {date}", fsops::display_path(original.parent().unwrap_or(Path::new("/")))));
            }
            e.hidden = false;
            e.trash_id = Some(id);
            Some(e)
        })
        .collect()
}

pub fn is_empty() -> bool {
    std::fs::read_dir(home_trash().join("files")).map(|mut rd| rd.next().is_none()).unwrap_or(true)
}

/// Deletes a path for good (no trash).
pub fn delete_forever(path: &Path) -> std::io::Result<()> {
    let meta = std::fs::symlink_metadata(path)?;
    if meta.is_dir() {
        std::fs::remove_dir_all(path)
    } else {
        std::fs::remove_file(path)
    }
}

/// Empties the home trash.
pub fn empty() -> std::io::Result<()> {
    let root = home_trash();
    for sub in ["files", "info"] {
        if let Ok(rd) = std::fs::read_dir(root.join(sub)) {
            for d in rd.flatten() {
                delete_forever(&d.path())?;
            }
        }
    }
    let _ = std::fs::remove_file(root.join("directorysizes"));
    Ok(())
}

/// Tests that point XDG_DATA_HOME somewhere (process-wide) hold this, here and in the apps that
/// share this file.
#[cfg(test)]
pub static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trash_and_restore_round_trip() {
        let _env = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let base = std::env::temp_dir().join(format!("os-files-trash-{}", std::process::id()));
        let data = base.join("data");
        std::fs::create_dir_all(&data).unwrap();
        std::env::set_var("XDG_DATA_HOME", base.join("share"));
        // The temp dir and the fake data home share one filesystem, so the home trash is used.
        let f = data.join("a b.txt");
        std::fs::write(&f, "x").unwrap();
        let t = trash(&f).unwrap();
        assert!(!f.exists());
        assert_eq!(t.id, "a b.txt");
        let info = std::fs::read_to_string(t.root.join("info/a b.txt.trashinfo")).unwrap();
        assert!(info.contains("Path=") && info.contains("a%20b.txt"), "{info}");
        std::fs::write(&f, "y").unwrap();
        let t2 = trash(&f).unwrap();
        assert_eq!(t2.id, "a b.txt.2");
        assert_eq!(list().len(), 2);
        let back = restore(&t).unwrap();
        assert_eq!(back, f);
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "x");
        empty().unwrap();
        assert!(is_empty());
        std::fs::remove_dir_all(&base).unwrap();
    }
}
