//! The user account (name, administrator, whether it has a password) and system updates. The password
//! is set in Settings' own sheet (sections/user.rs) through the helper os-passwd (`sudo -n`, src/pwcode.rs):
//! it goes to the helper's stdin, is checked and set there, and is never kept or logged here. System
//! updates run in a terminal in front of Settings (`sudo pacman -Syu` shows the news, the list and asks).
//! The session signs in automatically (tty1 autologin); the password guards the lock screen (os-lock), so
//! a short PIN is fine. SSH never accepts it (keys only, /etc/ssh/sshd_config.d/10-os.conf).
use crate::sys::{run, CmdErr};
use std::process::{Command, Stdio};

#[derive(Clone, Debug, PartialEq)]
pub struct User {
    pub login: String,
    /// GECOS full name ("" when unset).
    pub full_name: String,
    /// Member of wheel (may use sudo).
    pub admin: bool,
    /// The account has a usable password (`passwd -S` status P). Without one the lock opens with Enter.
    pub has_password: bool,
}

pub fn user() -> Result<User, CmdErr> {
    let login = run("id", &["-un"])?.trim().to_string();
    let full_name = run("getent", &["passwd", &login]).map(|l| gecos_name(&l)).unwrap_or_default();
    let admin = run("id", &["-Gn"])?.split_whitespace().any(|g| g == "wheel");
    let has_password = run("passwd", &["-S", &login]).map(|l| passwd_status(&l) == "P").unwrap_or(false);
    Ok(User { login, full_name, admin, has_password })
}

/// The full name in a passwd line (first comma field of GECOS).
pub fn gecos_name(line: &str) -> String {
    line.trim().split(':').nth(4).unwrap_or("").split(',').next().unwrap_or("").trim().to_string()
}

/// `passwd -S` line: the status field (P usable, L locked / never set, NP empty).
pub fn passwd_status(line: &str) -> &str {
    line.split_whitespace().nth(1).unwrap_or("")
}

/// Sets the account's password through the helper (`current` is "" when it has none yet).
pub fn set_password(current: &str, new: &str, confirm: &str) -> crate::pwcode::Outcome {
    crate::pwcode::run(&crate::prefix::helper("os-passwd"), current, new, confirm)
}

/// os-update shows the Arch news, the list and asks first (keyring first, full upgrades only).
pub const UPDATE_SCRIPT: &str = "if command -v os-update >/dev/null; then os-update system apply; else sudo pacman -Syu; fi";

/// Pending updates from `checkupdates` (pacman-contrib), which syncs a private copy of the package
/// databases (never the system's). Exit 2 means none.
pub fn pending_updates() -> Result<usize, CmdErr> {
    let out = Command::new("checkupdates").stdin(Stdio::null()).output().map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            // Named by its package, so the reason says what to install.
            CmdErr::Missing("pacman-contrib".into())
        } else {
            CmdErr::Failed(format!("checkupdates: {e}"))
        }
    })?;
    match out.status.code() {
        Some(0) => Ok(String::from_utf8_lossy(&out.stdout).lines().filter(|l| !l.trim().is_empty()).count()),
        Some(2) => Ok(0),
        code => {
            let err = String::from_utf8_lossy(&out.stderr);
            Err(CmdErr::Failed(err.lines().map(str::trim).find(|l| !l.is_empty()).map(str::to_string).unwrap_or_else(|| format!("checkupdates: exit {}", code.unwrap_or(-1)))))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gecos() {
        assert_eq!(gecos_name("ada:x:1000:1000:Ada Lovelace,,,:/home/ada:/bin/bash"), "Ada Lovelace");
        assert_eq!(gecos_name("ada:x:1000:1000::/home/ada:/bin/bash"), "");
        assert_eq!(passwd_status("cnr L 2026-12-02 -1 -1 -1 -1"), "L");
        assert_eq!(passwd_status("cnr P 2026-12-11 0 99999 7 -1"), "P");
        assert_eq!(passwd_status("cnr NP 2026-12-11 0 99999 7 -1"), "NP");
        assert_eq!(passwd_status(""), "");
    }
}
