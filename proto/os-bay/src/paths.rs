//! Where bays live and the guards every destructive step goes through. A bay is
//! `<bays>/<name>/` holding `meta.json` and `tree/` (the working copy: a btrfs subvolume, or a plain
//! folder on other filesystems). Nothing outside the bays folder is ever deleted.
use std::ffi::CString;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

const BTRFS_MAGIC: i64 = 0x9123_683E;
/// The inode number of every btrfs subvolume's root directory.
const SUBVOL_INO: u64 = 256;

pub fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/"))
}

/// `$OS_BAYS_DIR` (absolute) when set, else `$XDG_DATA_HOME/os/bays`, else `~/.local/share/os/bays`.
pub fn bays_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("OS_BAYS_DIR").map(PathBuf::from).filter(|d| d.is_absolute()) {
        return d;
    }
    let data = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).filter(|d| d.is_absolute()).unwrap_or_else(|| home().join(".local/share"));
    data.join("os/bays")
}

#[derive(Clone, Debug, PartialEq)]
pub struct BayPaths {
    pub dir: PathBuf,
    pub tree: PathBuf,
    pub meta: PathBuf,
}

/// The paths of bay `name` under `root` (the name is validated; nothing is touched).
pub fn bay_in(root: &Path, name: &str) -> Result<BayPaths, String> {
    crate::name::validate(name)?;
    let dir = root.join(name);
    Ok(BayPaths { tree: dir.join("tree"), meta: dir.join("meta.json"), dir })
}

fn real_dir(p: &Path, what: &str) -> Result<(), String> {
    let m = std::fs::symlink_metadata(p).map_err(|_| format!("{what} {} does not exist", p.display()))?;
    if m.file_type().is_symlink() {
        return Err(format!("{what} {} is a symbolic link; refusing", p.display()));
    }
    if !m.is_dir() {
        return Err(format!("{what} {} is not a folder", p.display()));
    }
    Ok(())
}

/// An existing bay, checked: the bay folder and its tree are real folders (no symbolic links) and the bay
/// folder sits directly in the bays folder once every link is resolved.
pub fn guard_in(root: &Path, name: &str) -> Result<BayPaths, String> {
    let p = bay_in(root, name)?;
    real_dir(&p.dir, "bay folder")?;
    real_dir(&p.tree, "bay tree")?;
    let root_c = root.canonicalize().map_err(|e| format!("bays folder {}: {e}", root.display()))?;
    let dir_c = p.dir.canonicalize().map_err(|e| format!("{}: {e}", p.dir.display()))?;
    let tree_c = p.tree.canonicalize().map_err(|e| format!("{}: {e}", p.tree.display()))?;
    if dir_c.parent() != Some(root_c.as_path()) || dir_c.file_name() != Some(std::ffi::OsStr::new(name)) || tree_c != dir_c.join("tree") {
        return Err(format!("bay {name} is not inside {}; refusing", root.display()));
    }
    if let Ok(m) = std::fs::symlink_metadata(&p.meta) {
        if m.file_type().is_symlink() || !m.is_file() {
            return Err(format!("{} is not a plain file; refusing", p.meta.display()));
        }
    }
    Ok(p)
}

pub fn guard(name: &str) -> Result<BayPaths, String> {
    guard_in(&bays_dir(), name)
}

fn statfs(p: &Path) -> Option<libc::statfs> {
    let c = CString::new(p.as_os_str().as_bytes()).ok()?;
    let mut s: libc::statfs = unsafe { std::mem::zeroed() };
    (unsafe { libc::statfs(c.as_ptr(), &mut s) } == 0).then_some(s)
}

pub fn is_btrfs(p: &Path) -> bool {
    statfs(p).is_some_and(|s| s.f_type as i64 == BTRFS_MAGIC)
}

/// `p` is the root folder of a btrfs subvolume (not a symbolic link to one).
pub fn is_subvolume(p: &Path) -> bool {
    std::fs::symlink_metadata(p).is_ok_and(|m| m.is_dir() && m.ino() == SUBVOL_INO) && is_btrfs(p)
}

/// Bytes free for an unprivileged user on the filesystem holding `p`.
pub fn free_bytes(p: &Path) -> Option<u64> {
    let c = CString::new(p.as_os_str().as_bytes()).ok()?;
    let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
    (unsafe { libc::statvfs(c.as_ptr(), &mut s) } == 0).then(|| s.f_bavail as u64 * s.f_frsize as u64)
}

/// Mount points at or below `p` (from /proc/self/mountinfo). A tree with a mount inside is never deleted.
pub fn mounts_under(p: &Path) -> Vec<PathBuf> {
    let Ok(text) = std::fs::read_to_string("/proc/self/mountinfo") else { return Vec::new() };
    text.lines().filter_map(|l| l.split(' ').nth(4)).map(unescape_mount).filter(|m| m.starts_with(p)).collect()
}

fn unescape_mount(s: &str) -> PathBuf {
    // mountinfo escapes space, tab, newline and backslash as \ooo.
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\\' && i + 3 < b.len() && b[i + 1..i + 4].iter().all(|c| (b'0'..=b'7').contains(c)) {
            out.push((b[i + 1] - b'0') * 64 + (b[i + 2] - b'0') * 8 + (b[i + 3] - b'0'));
            i += 4;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    PathBuf::from(std::ffi::OsStr::from_bytes(&out))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("os-bay-test-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn paths_follow_the_name() {
        let p = bay_in(Path::new("/b"), "x-1").unwrap();
        assert_eq!(p.dir, PathBuf::from("/b/x-1"));
        assert_eq!(p.tree, PathBuf::from("/b/x-1/tree"));
        assert_eq!(p.meta, PathBuf::from("/b/x-1/meta.json"));
        assert!(bay_in(Path::new("/b"), "../etc").is_err());
        assert!(bay_in(Path::new("/b"), "").is_err());
    }

    #[test]
    fn guard_accepts_a_real_bay() {
        let root = scratch("ok");
        std::fs::create_dir_all(root.join("good/tree")).unwrap();
        std::fs::write(root.join("good/meta.json"), "{}").unwrap();
        assert!(guard_in(&root, "good").is_ok());
        assert!(guard_in(&root, "missing").is_err());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn guard_refuses_symlinks() {
        let root = scratch("links");
        let outside = scratch("links-outside");
        std::fs::create_dir_all(outside.join("tree")).unwrap();
        // The bay folder is a link to a folder outside.
        std::os::unix::fs::symlink(&outside, root.join("linked")).unwrap();
        assert!(guard_in(&root, "linked").unwrap_err().contains("symbolic link"));
        // The tree is a link.
        std::fs::create_dir_all(root.join("tl")).unwrap();
        std::os::unix::fs::symlink(outside.join("tree"), root.join("tl/tree")).unwrap();
        assert!(guard_in(&root, "tl").unwrap_err().contains("symbolic link"));
        // meta.json is a link.
        std::fs::create_dir_all(root.join("ml/tree")).unwrap();
        std::fs::write(outside.join("m.json"), "{}").unwrap();
        std::os::unix::fs::symlink(outside.join("m.json"), root.join("ml/meta.json")).unwrap();
        assert!(guard_in(&root, "ml").unwrap_err().contains("plain file"));
        // A tree that is a file.
        std::fs::create_dir_all(root.join("tf")).unwrap();
        std::fs::write(root.join("tf/tree"), "x").unwrap();
        assert!(guard_in(&root, "tf").is_err());
        std::fs::remove_dir_all(&root).unwrap();
        std::fs::remove_dir_all(&outside).unwrap();
    }

    #[test]
    fn guard_through_a_linked_root_still_checks_containment() {
        let real = scratch("realroot");
        std::fs::create_dir_all(real.join("b/tree")).unwrap();
        let link = std::env::temp_dir().join(format!("os-bay-test-rootlink-{}", std::process::id()));
        let _ = std::fs::remove_file(&link);
        std::os::unix::fs::symlink(&real, &link).unwrap();
        assert!(guard_in(&link, "b").is_ok());
        std::fs::remove_file(&link).unwrap();
        std::fs::remove_dir_all(&real).unwrap();
    }

    #[test]
    fn mountinfo_unescapes() {
        assert_eq!(unescape_mount("/a\\040b"), PathBuf::from("/a b"));
        assert_eq!(unescape_mount("/plain"), PathBuf::from("/plain"));
    }

    #[test]
    fn subvolume_check_on_plain_folders() {
        let d = scratch("sv");
        // A plain folder is never a subvolume, whatever the filesystem.
        std::fs::create_dir_all(d.join("x")).unwrap();
        assert!(!is_subvolume(&d.join("x")));
        assert!(free_bytes(&d).is_some());
        std::fs::remove_dir_all(&d).unwrap();
    }
}
