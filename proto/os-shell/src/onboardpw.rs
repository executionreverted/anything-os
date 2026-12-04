//! Setup's optional password step (onboard.rs Step::Password): whether the account has a password,
//! and the terminal that sets one. The password goes from the keyboard to `passwd` (PAM) in os-term;
//! the shell never sees, stores or logs it. A first password is set as root (`sudo passwd LOGIN`:
//! `passwd` asks for the old password, which a never-set account does not have), a later change with
//! plain `passwd`; Settings > User does the same (os-settings account.rs).
use std::process::{Command, Stdio};

/// The login name (only plain names: anything else is never put in a command line).
fn login() -> Option<String> {
    let name = std::env::var("USER").ok().or_else(|| {
        let o = Command::new("id").arg("-un").stderr(Stdio::null()).output().ok()?;
        Some(String::from_utf8_lossy(&o.stdout).trim().to_string())
    })?;
    plain(&name).then_some(name)
}

fn plain(name: &str) -> bool {
    !name.is_empty() && name.len() <= 32 && !name.starts_with('-') && name.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
}

/// `passwd -S` status field: P = a usable password; L (locked, never set) and NP (empty) are not.
fn status_has_password(line: &str) -> bool {
    line.split_whitespace().nth(1) == Some("P")
}

/// The account has a usable password now.
pub fn has_password() -> bool {
    let Some(name) = login() else { return false };
    Command::new("passwd")
        .args(["-S", &name])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map(|o| status_has_password(&String::from_utf8_lossy(&o.stdout)))
        .unwrap_or(false)
}

/// The terminal script: a first password as root, a change with plain passwd; then a pause so the
/// outcome can be read.
fn script(login: &str, has: bool, press_enter: &str) -> String {
    let cmd = if has { "passwd".to_string() } else { format!("sudo passwd {login}") };
    let hint = press_enter.replace('\'', "");
    format!("{cmd}; printf '\\n%s' '{hint}'; read -r _")
}

/// Opens os-term running passwd.
pub fn open_terminal(has: bool, title: &str, press_enter: &str) -> Result<(), String> {
    let name = login().ok_or("no login name")?;
    let mut c = Command::new("os-term");
    c.args(["--title", title, "-e", "sh", "-c", &script(&name, has, press_enter)]);
    crate::childenv::for_app(&mut c).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    let mut child = c.spawn().map_err(|e| format!("os-term: {e}"))?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn password_status_and_script() {
        assert!(status_has_password("ada P 2026-12-02 0 99999 7 -1"));
        assert!(!status_has_password("ada L 2026-12-02 -1 -1 -1 -1"));
        assert!(!status_has_password("ada NP 2026-12-02 0 99999 7 -1"));
        assert_eq!(script("ada", false, "Press Enter"), "sudo passwd ada; printf '\\n%s' 'Press Enter'; read -r _");
        assert!(script("ada", true, "it's done").starts_with("passwd; printf '\\n%s' 'its done'"));
        assert!(plain("ada") && plain("a.b-c_1"));
        assert!(!plain("ada; rm -rf ~") && !plain("-x") && !plain(""));
    }
}
