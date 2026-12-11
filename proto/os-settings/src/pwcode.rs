//! The exit codes of the password helper (`/usr/lib/os/bin/os-passwd`, src/bin/os-passwd.rs) and the
//! one way to call it. Settings › User and setup (os-shell onboardpw.rs, which keeps a copy of the
//! numbers) run it as `sudo -n /usr/lib/os/bin/os-passwd`; sudo itself exits 1 when it may not run the
//! helper without asking for a password, so the helper's own codes start at 2.
//!
//! stdin carries three lines: the current password (empty when the account has none), the new one and
//! the new one again. Nothing goes through argv or the environment.
#![allow(dead_code)]

pub const OK: i32 = 0;
/// sudo refused to run the helper without a password (no sudoers rule for it).
pub const SUDO: i32 = 1;
/// Arguments were given (it takes none).
pub const USAGE: i32 = 2;
/// Not run as root through sudo, or for root, an unknown or an odd user name.
pub const REFUSED: i32 = 3;
/// stdin is not three lines, or the new password is empty, too long or holds a control character.
pub const INPUT: i32 = 4;
/// The new password and its confirmation differ.
pub const MISMATCH: i32 = 5;
/// The account has a password and the current one given is not it.
pub const WRONG_CURRENT: i32 = 6;
/// The password database could not be read, or chpasswd failed.
pub const FAILED: i32 = 7;

/// The longest password the helper takes (bytes).
pub const MAX_LEN: usize = 512;

/// What a run of the helper came to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Done,
    NoPermission,
    Mismatch,
    WrongCurrent,
    BadInput,
    Failed,
}

/// The outcome of an exit code (None: killed by a signal).
pub fn outcome(code: Option<i32>) -> Outcome {
    match code {
        Some(OK) => Outcome::Done,
        Some(SUDO) | Some(REFUSED) | Some(USAGE) => Outcome::NoPermission,
        Some(MISMATCH) => Outcome::Mismatch,
        Some(WRONG_CURRENT) => Outcome::WrongCurrent,
        Some(INPUT) => Outcome::BadInput,
        _ => Outcome::Failed,
    }
}

/// What the form can check before running the helper: the new password is set, short enough, free of
/// line breaks and control characters, and the confirmation matches.
pub fn precheck(new: &str, confirm: &str) -> Result<(), Outcome> {
    if new.is_empty() || new.len() > MAX_LEN || new.chars().any(char::is_control) {
        return Err(Outcome::BadInput);
    }
    if new != confirm {
        return Err(Outcome::Mismatch);
    }
    Ok(())
}

/// Runs the helper through `sudo -n` with the three lines on stdin. The buffer holding them is zeroed
/// once written.
#[cfg(unix)]
pub fn run(helper: &str, current: &str, new: &str, confirm: &str) -> Outcome {
    use std::io::Write;
    use std::process::{Command, Stdio};
    if let Err(o) = precheck(new, confirm) {
        return o;
    }
    if current.contains(['\n', '\r', '\0']) {
        return Outcome::WrongCurrent;
    }
    let Ok(mut child) = Command::new("sudo").args(["-n", helper]).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() else {
        return Outcome::Failed;
    };
    let mut buf = Vec::with_capacity(current.len() + new.len() + confirm.len() + 3);
    for part in [current, new, confirm] {
        buf.extend_from_slice(part.as_bytes());
        buf.push(b'\n');
    }
    let wrote = child.stdin.take().map(|mut s| s.write_all(&buf).is_ok()).unwrap_or(false);
    wipe(&mut buf);
    let code = child.wait().ok().and_then(|s| s.code());
    if !wrote && code == Some(OK) {
        return Outcome::Failed;
    }
    outcome(code)
}

/// Overwrites a buffer that held a password (volatile writes, so the compiler keeps them).
pub fn wipe(buf: &mut [u8]) {
    for b in buf.iter_mut() {
        // SAFETY: a valid, aligned &mut u8.
        unsafe { std::ptr::write_volatile(b, 0) };
    }
    std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
}

/// Clears a String that held a password, zeroing its bytes first.
pub fn wipe_string(s: &mut String) {
    // SAFETY: zero bytes are valid UTF-8; the string is cleared right after.
    wipe(unsafe { s.as_bytes_mut() });
    s.clear();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_map_to_outcomes() {
        assert_eq!(outcome(Some(0)), Outcome::Done);
        // sudo's own refusal (no rule for the helper) and the helper's refusals read the same.
        assert_eq!(outcome(Some(1)), Outcome::NoPermission);
        assert_eq!(outcome(Some(2)), Outcome::NoPermission);
        assert_eq!(outcome(Some(3)), Outcome::NoPermission);
        assert_eq!(outcome(Some(4)), Outcome::BadInput);
        assert_eq!(outcome(Some(5)), Outcome::Mismatch);
        assert_eq!(outcome(Some(6)), Outcome::WrongCurrent);
        assert_eq!(outcome(Some(7)), Outcome::Failed);
        assert_eq!(outcome(Some(127)), Outcome::Failed);
        assert_eq!(outcome(None), Outcome::Failed);
    }

    #[test]
    fn the_form_checks_first() {
        assert_eq!(precheck("1234", "1234"), Ok(()));
        assert_eq!(precheck("", ""), Err(Outcome::BadInput));
        assert_eq!(precheck("1234", "1235"), Err(Outcome::Mismatch));
        assert_eq!(precheck("12\n34", "12\n34"), Err(Outcome::BadInput));
        assert_eq!(precheck(&"x".repeat(MAX_LEN + 1), &"x".repeat(MAX_LEN + 1)), Err(Outcome::BadInput));
        assert_eq!(precheck("şifre ünlü", "şifre ünlü"), Ok(()));
    }

    #[test]
    fn wiping_zeroes_then_clears() {
        let mut s = String::from("hunter2");
        wipe_string(&mut s);
        assert!(s.is_empty());
        let mut b = *b"abc";
        wipe(&mut b);
        assert_eq!(b, [0, 0, 0]);
    }
}
