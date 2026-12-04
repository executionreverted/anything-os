//! Places the agent and automations must not touch. One policy, shared by os-mcp (its file tools) and
//! os-rules (move_file/copy_file actions), so the two can never drift apart. Pure path logic: callers pass
//! the home folder, and resolve links themselves when they need the real place.
use std::path::{Path, PathBuf};

/// Folders under the home folder that hold keys, the agent's and the OS's configuration, the shell's
/// state (inbox, reminders) and the memory store.
const PROTECTED_DIRS: [&str; 5] = [".config/opencode", ".ssh", ".gnupg", ".local/state/os-shell", ".local/share/os/memory"];
/// Single files: the user's settings and grants.
const PROTECTED_FILES: [&str; 2] = [".config/os/settings.json", ".config/os/grants.json"];
/// The system-wide OS configuration.
const SYSTEM_DIR: &str = "/etc/os";

/// Files the agent must never write through os-mcp: its own config, the OS config, the user's grants and
/// settings, keys, the shell's state (inbox, reminders) and the memory store (only the memory tools write it).
pub fn is_protected(path: &Path, home: &Path) -> bool {
    path.starts_with(SYSTEM_DIR)
        || PROTECTED_DIRS.iter().any(|d| path.starts_with(home.join(d)))
        || PROTECTED_FILES.iter().any(|f| path == home.join(f))
}

/// The part of `path` under `home`, or None when it is not under it.
fn under<'a>(path: &'a Path, home: &Path) -> Option<&'a Path> {
    path.strip_prefix(home).ok()
}

/// A user-visible place in the home folder: under it, not the folder itself, and with no hidden (dot)
/// component on the way, the last one included (~/.config, ~/.local, ~/.ssh, ~/Documents/.x).
pub fn is_plain_home_path(path: &Path, home: &Path) -> bool {
    let Some(rest) = under(path, home) else { return false };
    rest.components().next().is_some() && rest.components().all(|c| !c.as_os_str().to_string_lossy().starts_with('.'))
}

/// Normalizes "a/b/../c" without touching the disk (the path may not exist yet).
pub fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            std::path::Component::ParentDir => {
                out.pop();
            }
            std::path::Component::CurDir => {}
            other => out.push(other),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protected_places() {
        let home = Path::new("/home/u");
        for p in ["/home/u/.ssh/id_ed25519", "/home/u/.gnupg", "/home/u/.config/opencode/x.json", "/home/u/.local/state/os-shell/inbox", "/home/u/.local/share/os/memory/a.md", "/etc/os/x", "/home/u/.config/os/settings.json", "/home/u/.config/os/grants.json"] {
            assert!(is_protected(Path::new(p), home), "{p}");
        }
        for p in ["/home/u/Documents/a.md", "/home/u/.config/os/rules/x.json", "/home/u/.sshx", "/etc/hostname"] {
            assert!(!is_protected(Path::new(p), home), "{p}");
        }
    }

    #[test]
    fn plain_home_paths() {
        let home = Path::new("/home/u");
        assert!(is_plain_home_path(Path::new("/home/u/Documents/a.md"), home));
        for p in ["/home/u", "/home/u/.config/autostart/x.desktop", "/home/u/Documents/.hidden", "/home/u/.local/bin/ls", "/srv/a"] {
            assert!(!is_plain_home_path(Path::new(p), home), "{p}");
        }
        assert_eq!(normalize(Path::new("/home/u/a/../.ssh/./k")), PathBuf::from("/home/u/.ssh/k"));
    }
}
