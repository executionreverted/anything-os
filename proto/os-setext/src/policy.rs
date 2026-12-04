//! What an extension may touch.
//!
//! Files: inside the home folder only, under ~/.config, ~/.local/share or a plain (not hidden) home
//! folder; never a place os-protect guards, never a file that runs code at login or in the session
//! (shell profiles, autostart, systemd units, the Hyprland config, ~/.local/bin, desktop entries, git
//! config) and never the OS's own configuration (~/.config/os). Links are followed before the check.
//!
//! Programs: argv arrays only (nothing goes through a shell). The program must be installed by the
//! system (it resolves to /usr, /bin, /sbin, /opt or a flatpak/snap export, never the home folder or a
//! temporary folder) and must not be a shell, an interpreter, a privilege or process wrapper, a raw
//! file reader or a file destroyer: those would turn a fixed argv back into "run anything".
use std::path::{Path, PathBuf};

/// The machine an extension is checked against: the home folder and the program search path.
#[derive(Clone, Debug)]
pub struct Env {
    pub home: PathBuf,
    pub path: Vec<PathBuf>,
}

impl Env {
    pub fn current() -> Env {
        let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/"));
        let path = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_else(|| vec![PathBuf::from("/usr/bin")]);
        Env { home, path }
    }
}

/// Programs an extension may never run, by file name.
const DENY: &[&str] = &[
    // shells and wrappers that run another command
    "sh", "bash", "zsh", "dash", "fish", "ksh", "mksh", "csh", "tcsh", "nu", "xonsh", "elvish", "env", "sudo", "doas", "su", "pkexec", "run0", "systemd-run", "setsid", "nohup",
    "nice", "ionice", "timeout", "chroot", "unshare", "nsenter", "busybox", "toybox", "xargs", "parallel", "find", "flock", "script", "watch", "stdbuf",
    // interpreters
    "awk", "gawk", "mawk", "nawk", "deno", "bun", "node", "nodejs", "tclsh", "wish", "osascript",
    // raw readers (a status line would show any file)
    "cat", "tac", "head", "tail", "less", "more", "nl", "od", "xxd", "hexdump", "strings", "base64", "printenv",
    // destroyers and movers
    "rm", "rmdir", "shred", "dd", "wipefs", "truncate", "mv", "cp", "ln", "chmod", "chown",
];

/// Prefixes of program names an extension may never run (versions: python3.12, perl5.38, mkfs.ext4).
const DENY_PREFIX: &[&str] = &["python", "perl", "ruby", "lua", "php", "pip", "mkfs", "fdisk", "sfdisk", "parted", "pacman", "yay", "paru", "makepkg", "npm", "npx", "curl", "wget"];

/// More programs that fetch, install or reach other machines.
const DENY_NET: &[&str] = &["nc", "ncat", "socat", "telnet", "ssh", "scp", "sftp", "rsync", "git", "cargo", "crontab", "at"];

/// Where installed programs live.
const SYSTEM_BIN: &[&str] = &["/usr/", "/bin/", "/sbin/", "/opt/", "/var/lib/flatpak/exports/bin/", "/snap/bin/", "/run/current-system/sw/bin/"];

fn denied(name: &str) -> bool {
    DENY.contains(&name) || DENY_NET.contains(&name) || DENY_PREFIX.iter().any(|p| name.starts_with(p))
}

fn executable(p: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(p) else { return false };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.is_file() && meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        meta.is_file()
    }
}

/// Resolves the program of an argv: a bare name from PATH or an absolute path. Errors say why it may
/// not run.
pub fn program(arg0: &str, env: &Env) -> Result<PathBuf, String> {
    let name = Path::new(arg0).file_name().and_then(|n| n.to_str()).unwrap_or("");
    if name.is_empty() || arg0.starts_with('-') {
        return Err(format!("\"{arg0}\" is not a program"));
    }
    if denied(name) {
        return Err(format!("\"{name}\" may not run from Settings (shells, interpreters, wrappers, file readers, installers and file destroyers are refused)"));
    }
    let found = if arg0.contains('/') {
        if !arg0.starts_with('/') {
            return Err(format!("\"{arg0}\": a bare program name or an absolute path"));
        }
        Some(PathBuf::from(arg0)).filter(|p| executable(p))
    } else {
        env.path.iter().map(|d| d.join(arg0)).find(|p| executable(p))
    };
    let Some(found) = found else {
        return Err(format!("\"{arg0}\" is not installed (not found in PATH)"));
    };
    let real = std::fs::canonicalize(&found).unwrap_or(found.clone());
    let real_name = real.file_name().and_then(|n| n.to_str()).unwrap_or("");
    // A link may hide a refused program (sh -> bash) — except multi-call links like /usr/bin/[ -> coreutils.
    if real_name != name && denied(real_name) {
        return Err(format!("\"{arg0}\" is a link to {real_name}, which may not run from Settings"));
    }
    let shown = real.to_string_lossy();
    if !SYSTEM_BIN.iter().any(|p| shown.starts_with(p)) || real.starts_with(&env.home) {
        return Err(format!("\"{arg0}\" resolves to {shown}: only programs installed by the system (/usr, /opt, flatpak) may run"));
    }
    Ok(found)
}

/// Files under the home folder an extension may never bind to (relative to home). Prefix match.
const DENY_FILES: &[&str] = &[
    ".config/os", ".config/systemd", ".config/autostart", ".config/environment.d", ".config/hypr", ".config/fish", ".config/git", ".config/opencode", ".config/claude",
    ".local/bin", ".local/share/applications", ".local/share/systemd", ".local/share/keyrings", ".local/share/os", ".local/share/flatpak", ".local/share/Trash",
    ".config/user-dirs.dirs", ".config/mimeapps.list", ".config/gtk-3.0/bookmarks", ".config/pulse/cookie",
];

fn place_ok(path: &Path, home: &Path) -> Result<(), String> {
    let Ok(rest) = path.strip_prefix(home) else {
        return Err("must be inside the home folder".into());
    };
    if rest.as_os_str().is_empty() {
        return Err("a file, not the home folder".into());
    }
    if os_protect::is_protected(path, home) || DENY_FILES.iter().any(|d| path.starts_with(home.join(d))) {
        return Err(format!("~/{} is protected (keys, the OS's configuration or files that run code)", rest.display()));
    }
    let ok = path.starts_with(home.join(".config")) || path.starts_with(home.join(".local/share")) || os_protect::is_plain_home_path(path, home);
    if !ok {
        return Err("must be under ~/.config, ~/.local/share or a plain (not hidden) home folder".into());
    }
    Ok(())
}

/// The real path of a file the extension binds to ("~/..." or absolute), checked.
pub fn file(shown: &str, env: &Env) -> Result<PathBuf, String> {
    if shown.is_empty() || !line_ok(shown) {
        return Err("a path like ~/.config/app/config.toml".into());
    }
    let raw = match shown.strip_prefix("~/") {
        Some(rest) => env.home.join(rest),
        None if shown.starts_with('/') => PathBuf::from(shown),
        None => return Err("start with ~/ (or be absolute inside the home folder)".into()),
    };
    let path = os_protect::normalize(&raw);
    place_ok(&path, &env.home)?;
    real_place_ok(&path, &env.home)?;
    Ok(path)
}

fn line_ok(s: &str) -> bool {
    !s.chars().any(char::is_control)
}

/// Follows links: the nearest existing ancestor (or the file) must resolve to an allowed place too,
/// and the file itself may not be a link.
pub fn real_place_ok(path: &Path, home: &Path) -> Result<(), String> {
    if std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink()) {
        return Err(format!("{} is a link; bind to the real file", crate::tilde(path, home)));
    }
    let Ok(real_home) = std::fs::canonicalize(home) else { return Ok(()) };
    let mut probe = path.to_path_buf();
    let mut tail = Vec::new();
    while !probe.exists() {
        match (probe.file_name().map(|n| n.to_os_string()), probe.parent().map(Path::to_path_buf)) {
            (Some(n), Some(parent)) => {
                tail.push(n);
                probe = parent;
            }
            _ => return Ok(()),
        }
    }
    let mut real = std::fs::canonicalize(&probe).map_err(|e| format!("{}: {e}", probe.display()))?;
    for n in tail.into_iter().rev() {
        real.push(n);
    }
    place_ok(&real, &real_home).map_err(|why| format!("{} leads to {}: {why}", crate::tilde(path, home), real.display()))
}

/// A systemd unit name: letters, digits, `@._:-`, a known suffix, not starting with '-'.
pub fn unit_ok(u: &str) -> bool {
    let stem_ok = |s: &str| !s.is_empty() && !s.starts_with('-') && s.chars().all(|c| c.is_ascii_alphanumeric() || "@._:-".contains(c));
    u.len() <= 120 && [".service", ".timer", ".socket", ".path"].iter().any(|suf| u.strip_suffix(suf).is_some_and(stem_ok))
}

/// A dconf key path: /a/b/key, no empty parts, no trailing slash.
pub fn dconf_ok(p: &str) -> bool {
    p.len() <= 200 && p.starts_with('/') && !p.ends_with('/') && p[1..].split('/').all(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env() -> Env {
        Env { home: PathBuf::from("/home/u"), path: vec![PathBuf::from("/usr/bin"), PathBuf::from("/bin")] }
    }

    #[test]
    fn programs() {
        assert!(program("echo", &env()).is_ok());
        assert!(program("/usr/bin/echo", &env()).is_ok());
        for p in ["sh", "bash", "/usr/bin/env", "python3", "python3.12", "sudo", "rm", "cat", "mkfs.ext4", "curl", "git", "-x", "bin/echo"] {
            assert!(program(p, &env()).is_err(), "{p}");
        }
        assert!(program("definitely-not-installed", &env()).unwrap_err().contains("not installed"));
    }

    #[test]
    fn programs_in_home_are_refused() {
        let dir = std::env::temp_dir().join(format!("setext-prog-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("tool");
        std::fs::copy("/usr/bin/echo", &exe).unwrap();
        let e = Env { home: dir.clone(), path: vec![dir.clone()] };
        assert!(program("tool", &e).unwrap_err().contains("installed by the system"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn files() {
        let e = env();
        assert_eq!(file("~/.config/mpv/mpv.conf", &e).unwrap(), PathBuf::from("/home/u/.config/mpv/mpv.conf"));
        assert!(file("~/Documents/app/settings.json", &e).is_ok());
        assert!(file("/home/u/.local/share/app/x.toml", &e).is_ok());
        for f in ["~/.bashrc", "~/.profile", "/etc/x.conf", "~/.config/os/settings.d/a.toml", "~/.ssh/config", "~/.config/hypr/a.conf", "~/.config/../.zshrc", "relative.toml", "~", "~/.mozilla/x.js"] {
            assert!(file(f, &e).is_err(), "{f}");
        }
    }

    #[test]
    fn links_are_followed() {
        let home = std::env::temp_dir().join(format!("setext-home-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(home.join(".config/os")).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(home.join(".config/os"), home.join(".config/sneaky")).unwrap();
        let e = Env { home: home.clone(), path: Vec::new() };
        let r = file("~/.config/sneaky/settings.json", &e);
        assert!(r.unwrap_err().contains("leads to"));
        assert!(file("~/.config/fine/a.toml", &e).is_ok());
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn names() {
        assert!(unit_ok("mpris-proxy.service") && unit_ok("os-update-check.timer") && unit_ok("app@1.service"));
        assert!(!unit_ok("-x.service") && !unit_ok("x.target") && !unit_ok("a b.service") && !unit_ok(".service"));
        assert!(dconf_ok("/org/gnome/desktop/interface/color-scheme"));
        assert!(!dconf_ok("/org//x") && !dconf_ok("/org/x/") && !dconf_ok("org/x") && !dconf_ok("/a b"));
    }
}
