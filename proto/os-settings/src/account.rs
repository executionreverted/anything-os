//! The user account (name, administrator) and system updates. Password changes and updates run in a
//! terminal: `passwd` and `sudo pacman -Syu` ask for passwords themselves (PAM, sudo), so no password
//! ever passes through Settings, and nothing is updated without the user watching.
use crate::sys::{run, CmdErr};
use std::process::{Command, Stdio};

#[derive(Clone, Debug, PartialEq)]
pub struct User {
    pub login: String,
    /// GECOS full name ("" when unset).
    pub full_name: String,
    /// Member of wheel (may use sudo).
    pub admin: bool,
}

pub fn user() -> Result<User, CmdErr> {
    let login = run("id", &["-un"])?.trim().to_string();
    let full_name = run("getent", &["passwd", &login]).map(|l| gecos_name(&l)).unwrap_or_default();
    let admin = run("id", &["-Gn"])?.split_whitespace().any(|g| g == "wheel");
    Ok(User { login, full_name, admin })
}

/// The full name in a passwd line (first comma field of GECOS).
pub fn gecos_name(line: &str) -> String {
    line.trim().split(':').nth(4).unwrap_or("").split(',').next().unwrap_or("").trim().to_string()
}

pub const PASSWD_SCRIPT: &str = "passwd";
pub const UPDATE_SCRIPT: &str = "sudo pacman -Syu";

/// Pending updates from `checkupdates` (pacman-contrib), which syncs a private copy of the package
/// databases (never the system's). Exit 2 means none.
pub fn pending_updates() -> Result<usize, CmdErr> {
    let out = Command::new("checkupdates").stdin(Stdio::null()).output().map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            CmdErr::Missing("checkupdates".into())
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
    }
}
