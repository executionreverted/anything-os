//! The mount namespace a bay's command runs in (bubblewrap). The bay's tree is the only writable place
//! that lasts, besides the harnesses' own config folders. The rest of $HOME is read-only (with a
//! throwaway overlay where bwrap supports it, so tools that write caches or lock files there keep working
//! and nothing they write survives the run). Other bays and the origin repo are hidden, and so are keys
//! and credentials. /tmp is private.
//!
//! This is a namespace, not a VM: it raises the bar against mistakes and sloppy agents, it is not a
//! boundary against a determined attacker or a kernel exploit.
use std::path::{Path, PathBuf};
use std::process::Command;

/// Where the bay's traffic may go. Only `Open` exists today; a gated mode (`--unshare-net` plus the
/// bay's egress proxy on a socket bound into the namespace) plugs in at `net_args`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Net {
    Open,
}

/// How $HOME looks inside: read-only, or read-only with a throwaway writable overlay on top.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Home {
    ReadOnly,
    Overlay,
}

/// The harnesses' own state under $HOME: sessions, credentials, settings. These stay writable.
pub const AGENT_RW: &[&str] = &[".claude", ".codex", ".gemini", ".config/opencode", ".local/share/opencode", ".local/state/opencode", ".cache/opencode"];
/// Folders hidden behind an empty tmpfs.
pub const HIDDEN_DIRS: &[&str] = &[".ssh", ".gnupg", ".aws", ".azure", ".config/gcloud", ".kube", ".docker", ".password-store", ".local/share/keyrings", ".config/gh"];
/// Files hidden behind /dev/null.
pub const HIDDEN_FILES: &[&str] = &[".config/os/secrets.env", ".netrc", ".git-credentials", ".pgpass", ".npmrc"];

pub struct Policy<'a> {
    pub name: &'a str,
    pub home: &'a Path,
    pub tree: &'a Path,
    pub origin: &'a Path,
    pub bays: &'a Path,
    pub home_mode: Home,
    pub net: Net,
}

fn s(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

fn net_args(net: Net) -> Vec<String> {
    match net {
        Net::Open => Vec::new(),
    }
}

/// bwrap's arguments for `cmd`. `exists` says which of the optional paths are there (bwrap fails on a
/// missing bind source); `kind` tells folders from files for the hidden list.
pub fn bwrap_args(p: &Policy, exists: &dyn Fn(&Path) -> Option<bool>, cmd: &[String]) -> Vec<String> {
    let mut a: Vec<String> = Vec::new();
    let mut push = |v: &[&str]| a.extend(v.iter().map(|x| x.to_string()));
    push(&["--die-with-parent", "--ro-bind", "/", "/", "--dev-bind", "/dev", "/dev", "--proc", "/proc", "--tmpfs", "/tmp"]);
    let home = s(p.home);
    if p.home_mode == Home::Overlay {
        push(&["--overlay-src", &home, "--tmp-overlay", &home]);
    }
    // Other bays are hidden; this bay's tree comes back on top, writable.
    if exists(p.bays).is_some() {
        push(&["--tmpfs", &s(p.bays)]);
    }
    push(&["--bind", &s(p.tree), &s(p.tree)]);
    for d in AGENT_RW {
        let path = p.home.join(d);
        if exists(&path).is_some() {
            push(&["--bind", &s(&path), &s(&path)]);
        }
    }
    for d in HIDDEN_DIRS {
        let path = p.home.join(d);
        if exists(&path) == Some(true) {
            push(&["--tmpfs", &s(&path)]);
        }
    }
    for f in HIDDEN_FILES {
        let path = p.home.join(f);
        if exists(&path) == Some(false) {
            push(&["--ro-bind", "/dev/null", &s(&path)]);
        }
    }
    // The origin repo: hidden, so nothing in the bay can reach back into it.
    if exists(p.origin) == Some(true) && !p.tree.starts_with(p.origin) {
        push(&["--tmpfs", &s(p.origin)]);
    }
    for x in net_args(p.net) {
        push(&[&x]);
    }
    push(&["--setenv", "OS_BAY", p.name, "--chdir", &s(p.tree), "--"]);
    a.extend(cmd.iter().cloned());
    a
}

/// Some(true) for a folder, Some(false) for anything else that exists, None when missing.
pub fn path_kind(p: &Path) -> Option<bool> {
    std::fs::metadata(p).ok().map(|m| m.is_dir())
}

/// The bwrap binary, when installed.
pub fn bwrap() -> Option<PathBuf> {
    std::env::var_os("PATH")?.to_str()?.split(':').map(|d| Path::new(d).join("bwrap")).find(|p| p.is_file())
}

/// The installed bwrap can lay a throwaway overlay (bubblewrap 0.9+).
pub fn supports_overlay(bwrap: &Path) -> bool {
    Command::new(bwrap).arg("--help").output().is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains("--tmp-overlay"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn policy<'a>(home_mode: Home) -> Policy<'a> {
        Policy {
            name: "fix",
            home: Path::new("/home/u"),
            tree: Path::new("/home/u/.local/share/os/bays/fix/tree"),
            origin: Path::new("/home/u/code/app"),
            bays: Path::new("/home/u/.local/share/os/bays"),
            home_mode,
            net: Net::Open,
        }
    }

    fn pos(a: &[String], seq: &[&str]) -> Option<usize> {
        a.windows(seq.len()).position(|w| w.iter().zip(seq).all(|(x, y)| x == y))
    }

    #[test]
    fn layout_order_and_contents() {
        let present = |p: &Path| -> Option<bool> {
            match p.to_str().unwrap() {
                "/home/u/.claude" | "/home/u/.ssh" | "/home/u/code/app" | "/home/u/.local/share/os/bays" => Some(true),
                "/home/u/.config/os/secrets.env" => Some(false),
                _ => None,
            }
        };
        let a = bwrap_args(&policy(Home::Overlay), &present, &["claude".into()]);
        let root = pos(&a, &["--ro-bind", "/", "/"]).unwrap();
        let ov = pos(&a, &["--overlay-src", "/home/u", "--tmp-overlay", "/home/u"]).unwrap();
        let bays = pos(&a, &["--tmpfs", "/home/u/.local/share/os/bays"]).unwrap();
        let tree = pos(&a, &["--bind", "/home/u/.local/share/os/bays/fix/tree", "/home/u/.local/share/os/bays/fix/tree"]).unwrap();
        let claude = pos(&a, &["--bind", "/home/u/.claude", "/home/u/.claude"]).unwrap();
        let ssh = pos(&a, &["--tmpfs", "/home/u/.ssh"]).unwrap();
        let secrets = pos(&a, &["--ro-bind", "/dev/null", "/home/u/.config/os/secrets.env"]).unwrap();
        let origin = pos(&a, &["--tmpfs", "/home/u/code/app"]).unwrap();
        // Later mounts sit on top of earlier ones: root, overlay, hide bays, this tree, agent dirs, hidden, origin.
        assert!(root < ov && ov < bays && bays < tree && tree < claude && claude < ssh && ssh < secrets && secrets < origin);
        // Missing paths are not bound (bwrap would fail).
        assert!(pos(&a, &["--bind", "/home/u/.codex", "/home/u/.codex"]).is_none());
        assert!(pos(&a, &["--tmpfs", "/home/u/.gnupg"]).is_none());
        assert!(pos(&a, &["--chdir", "/home/u/.local/share/os/bays/fix/tree"]).is_some());
        assert!(pos(&a, &["--setenv", "OS_BAY", "fix"]).is_some());
        assert_eq!(a.last().unwrap(), "claude");
        assert_eq!(a[a.len() - 2], "--");
        // The network is not cut today (egress gating comes later).
        assert!(!a.iter().any(|x| x == "--unshare-net" || x == "--unshare-all"));
    }

    #[test]
    fn read_only_home_has_no_overlay() {
        let a = bwrap_args(&policy(Home::ReadOnly), &|_| None, &["sh".into()]);
        assert!(!a.iter().any(|x| x == "--tmp-overlay"));
        assert!(pos(&a, &["--ro-bind", "/", "/"]).is_some());
    }

    #[test]
    fn origin_holding_the_tree_is_not_hidden() {
        let mut p = policy(Home::ReadOnly);
        p.origin = Path::new("/home/u");
        let a = bwrap_args(&p, &|_| Some(true), &["sh".into()]);
        assert!(pos(&a, &["--tmpfs", "/home/u"]).is_none());
    }
}
