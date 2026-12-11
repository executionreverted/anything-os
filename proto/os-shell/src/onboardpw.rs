//! Setup's optional password step (onboard.rs Step::Password): whether the account has a password, and
//! setting the first one right in setup. The two fields go to the helper os-passwd on its stdin
//! (`sudo -n /usr/lib/os/bin/os-passwd`, the same helper Settings › User uses; its exit codes are
//! os-settings' src/pwcode.rs, copied below). The shell never stores or logs the password; setup clears
//! its fields once they are handed over or the step is left.
use std::io::Write;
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

/// What setting it came to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Done,
    /// sudo may not run the helper without a password, or the helper refused the caller.
    NoPermission,
    Mismatch,
    /// Empty, too long, or a control character.
    BadInput,
    /// The account got a password meanwhile (the helper wants the current one).
    HasOne,
    Failed,
}

/// The helper's exit code (os-settings src/pwcode.rs; sudo itself exits 1).
fn outcome(code: Option<i32>) -> Outcome {
    match code {
        Some(0) => Outcome::Done,
        Some(1..=3) => Outcome::NoPermission,
        Some(4) => Outcome::BadInput,
        Some(5) => Outcome::Mismatch,
        Some(6) => Outcome::HasOne,
        _ => Outcome::Failed,
    }
}

/// The longest password the helper takes (bytes).
const MAX_LEN: usize = 512;

/// What setup checks before running the helper.
pub fn precheck(new: &str, again: &str) -> Result<(), Outcome> {
    if new.is_empty() || new.len() > MAX_LEN || new.chars().any(char::is_control) {
        return Err(Outcome::BadInput);
    }
    if new != again {
        return Err(Outcome::Mismatch);
    }
    Ok(())
}

/// Overwrites the bytes of a String that held a password, then clears it.
pub fn wipe(s: &mut String) {
    // SAFETY: zero bytes are valid UTF-8; the string is cleared right after.
    for b in unsafe { s.as_bytes_mut() } {
        // SAFETY: a valid, aligned &mut u8.
        unsafe { std::ptr::write_volatile(b, 0) };
    }
    std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
    s.clear();
}

/// Sets the first password: no current one, the new one twice on the helper's stdin. Blocks (run it
/// off the UI thread).
pub fn set(mut new: String, mut again: String) -> Outcome {
    let checked = precheck(&new, &again);
    let mut lines = format!("\n{new}\n{again}\n");
    wipe(&mut new);
    wipe(&mut again);
    if let Err(o) = checked {
        wipe(&mut lines);
        return o;
    }
    let child = Command::new("sudo").args(["-n", &crate::prefix::helper("os-passwd")]).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
    let Ok(mut child) = child else {
        wipe(&mut lines);
        return Outcome::Failed;
    };
    let wrote = child.stdin.take().map(|mut s| s.write_all(lines.as_bytes()).is_ok()).unwrap_or(false);
    wipe(&mut lines);
    let code = child.wait().ok().and_then(|s| s.code());
    if !wrote && code == Some(0) {
        return Outcome::Failed;
    }
    outcome(code)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn password_status_and_names() {
        assert!(status_has_password("ada P 2026-12-02 0 99999 7 -1"));
        assert!(!status_has_password("ada L 2026-12-02 -1 -1 -1 -1"));
        assert!(!status_has_password("ada NP 2026-12-02 0 99999 7 -1"));
        assert!(!status_has_password(""));
        assert!(plain("ada") && plain("a.b-c_1"));
        assert!(!plain("ada; rm -rf ~") && !plain("-x") && !plain(""));
    }

    #[test]
    fn helper_codes() {
        assert_eq!(outcome(Some(0)), Outcome::Done);
        for c in 1..=3 {
            assert_eq!(outcome(Some(c)), Outcome::NoPermission);
        }
        assert_eq!(outcome(Some(4)), Outcome::BadInput);
        assert_eq!(outcome(Some(5)), Outcome::Mismatch);
        assert_eq!(outcome(Some(6)), Outcome::HasOne);
        assert_eq!(outcome(Some(7)), Outcome::Failed);
        assert_eq!(outcome(None), Outcome::Failed);
    }

    #[test]
    fn checks_before_the_helper() {
        assert_eq!(precheck("1234", "1234"), Ok(()));
        assert_eq!(precheck("", ""), Err(Outcome::BadInput));
        assert_eq!(precheck("1234", "4321"), Err(Outcome::Mismatch));
        assert_eq!(precheck("12\n34", "12\n34"), Err(Outcome::BadInput));
        // Refused before any process starts.
        assert_eq!(set("1234".into(), "1243".into()), Outcome::Mismatch);
        let mut s = String::from("secret");
        wipe(&mut s);
        assert!(s.is_empty());
    }
}
