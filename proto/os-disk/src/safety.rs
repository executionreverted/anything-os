//! What os-disk never trashes or deletes: "/", a filesystem's own mount point, the home folder (and
//! what holds it) and the system's own places. Checked when the confirm is asked and again when it
//! is carried out, so no route (list, map, menu, clean-up) gets around it.
//!
//! A path is judged as written (`..` folded away) and as it really is (its folder's symlinks
//! resolved). The last part is never followed: trashing or deleting a symlink takes the link, not
//! what it points to, so a link to /etc may go while a path *through* that link may not.
use std::collections::HashSet;
use std::path::{Component, Path, PathBuf};

/// Folders (and everything under them) that belong to the system. (/run is not here: removable
/// drives are mounted under /run/media, and what is on them is the user's.)
const SYSTEM: &[&str] = &["/bin", "/boot", "/dev", "/etc", "/lib", "/lib32", "/lib64", "/proc", "/root", "/sbin", "/sys", "/usr", "/var/lib"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    Root,
    MountRoot,
    Home,
    System,
    Relative,
}

impl Refusal {
    /// The i18n key of the message.
    pub fn key(self) -> &'static str {
        match self {
            Refusal::Root => "r_root",
            Refusal::MountRoot => "r_mount",
            Refusal::Home => "r_home",
            Refusal::System => "r_system",
            Refusal::Relative => "r_relative",
        }
    }
}

pub struct Guard {
    home: PathBuf,
    mounts: HashSet<PathBuf>,
}

/// `.` and `..` folded away, without touching the disk.
pub fn normalize(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::ParentDir => {
                if !matches!(out.components().next_back(), Some(Component::RootDir) | None) {
                    out.pop();
                }
            }
            Component::CurDir => {}
            c => out.push(c),
        }
    }
    out
}

impl Guard {
    pub fn new(home: PathBuf, mounts: HashSet<PathBuf>) -> Guard {
        Guard { home: normalize(&home), mounts }
    }

    /// The machine's: $HOME and every mount point in /proc/self/mountinfo.
    pub fn system() -> Guard {
        let text = std::fs::read_to_string("/proc/self/mountinfo").unwrap_or_default();
        Guard::new(crate::fsops::home(), crate::mounts::points(&text))
    }

    pub fn check(&self, path: &Path) -> Result<(), Refusal> {
        if !path.is_absolute() {
            return Err(Refusal::Relative);
        }
        let written = normalize(path);
        // Where it really is: its folder resolved, its own name kept (a link is not followed).
        let real = written.parent().and_then(|p| std::fs::canonicalize(p).ok()).zip(written.file_name()).map(|(p, n)| p.join(n));
        for p in std::iter::once(&written).chain(real.as_ref()) {
            self.judge(p)?;
        }
        Ok(())
    }

    fn judge(&self, p: &Path) -> Result<(), Refusal> {
        if p == Path::new("/") {
            return Err(Refusal::Root);
        }
        if self.mounts.contains(p) {
            return Err(Refusal::MountRoot);
        }
        // The home folder and every folder that holds it.
        if self.home.starts_with(p) {
            return Err(Refusal::Home);
        }
        if SYSTEM.iter().any(|s| p.starts_with(s)) {
            return Err(Refusal::System);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn guard() -> Guard {
        Guard::new(PathBuf::from("/home/cnr"), ["/", "/home", "/boot/efi", "/run/media/cnr/Archive"].iter().map(PathBuf::from).collect())
    }

    #[test]
    fn the_root_a_mount_root_and_home_are_never_touched() {
        let g = guard();
        assert_eq!(g.check(Path::new("/")), Err(Refusal::Root));
        assert_eq!(g.check(Path::new("/run/media/cnr/Archive")), Err(Refusal::MountRoot));
        assert_eq!(g.check(Path::new("/run/media/cnr/Archive/")), Err(Refusal::MountRoot), "a trailing slash changes nothing");
        assert_eq!(g.check(Path::new("/home")), Err(Refusal::MountRoot));
        assert_eq!(g.check(Path::new("/home/cnr")), Err(Refusal::Home));
        assert_eq!(g.check(Path::new("/home/cnr/../cnr/.")), Err(Refusal::Home));
        let h = Guard::new(PathBuf::from("/home/cnr"), HashSet::new());
        assert_eq!(h.check(Path::new("/home")), Err(Refusal::Home), "what holds the home folder");
    }

    #[test]
    fn system_places_are_refused() {
        let g = guard();
        for p in ["/usr", "/usr/lib/libc.so.6", "/etc/fstab", "/boot/vmlinuz-linux", "/var/lib/pacman/local", "/bin/sh", "/root/.ssh"] {
            assert_eq!(g.check(Path::new(p)), Err(Refusal::System), "{p}");
        }
        // Folding `..` first: the way in through a friendly folder is the same place.
        assert_eq!(g.check(Path::new("/home/cnr/../../usr/lib")), Err(Refusal::System));
        assert_eq!(g.check(Path::new("/tmp/../etc/passwd")), Err(Refusal::System));
        assert_eq!(g.check(Path::new("relative/path")), Err(Refusal::Relative));
    }

    #[test]
    fn ordinary_user_files_pass() {
        let g = guard();
        for p in ["/home/cnr/Videos/clip.mkv", "/home/cnr/.cache/mozilla", "/var/cache/thing", "/run/media/cnr/Archive/old.iso", "/opt/google/chrome", "/tmp/x", "/usrlocal/x"] {
            assert_eq!(g.check(Path::new(p)), Ok(()), "{p}");
        }
    }

    #[test]
    fn a_link_is_judged_by_itself_and_never_followed_out() {
        let dir = std::env::temp_dir().join(format!("os-disk-safety-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("mine")).unwrap();
        std::os::unix::fs::symlink("/etc", dir.join("mine/etc-link")).unwrap();
        let dir = std::fs::canonicalize(&dir).unwrap();
        let g = Guard::new(PathBuf::from("/nonexistent-home"), HashSet::new());
        // The link itself may go (only the link is removed)...
        assert_eq!(g.check(&dir.join("mine/etc-link")), Ok(()));
        // ...but nothing reached through it may.
        assert_eq!(g.check(&dir.join("mine/etc-link/fstab")), Err(Refusal::System));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
