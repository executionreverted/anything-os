//! os-passwd: sets the password of the user who ran it, the one that unlocks the lock screen (a PIN is
//! fine). Settings › User and setup run it as `sudo -n /usr/lib/os/bin/os-passwd`;
//! /etc/sudoers.d/20-os-passwd lets the wheel group do that without a password.
//!
//! - No arguments. The user is the one sudo names (SUDO_USER, with SUDO_UID to match); never root,
//!   never anyone else, and nothing else is ever looked at.
//! - stdin: three lines, the current password (empty when the account has none), the new one and the
//!   new one again. Never argv or the environment, so no other process sees them.
//! - When the account has a usable password (`passwd -S` status P: a hash not starting with ! or *),
//!   the current one is checked first against /etc/shadow with crypt(3) from libxcrypt (it knows every
//!   hash the system writes: yescrypt, sha512 and the older ones). A wrong one waits two seconds.
//! - The new one is set with chpasswd (its stdin), which hashes it the way the system is configured to.
//! - Exit codes: src/pwcode.rs. Nothing is logged; the buffers that held passwords are zeroed.
#[path = "../pwcode.rs"]
mod pwcode;

use std::ffi::{CStr, CString};
use std::io::{Read, Write};
use std::os::raw::c_char;
use std::process::{Command, ExitCode, Stdio};

#[link(name = "crypt")]
extern "C" {
    fn crypt(key: *const c_char, setting: *const c_char) -> *mut c_char;
}
extern "C" {
    fn geteuid() -> u32;
}

/// Bytes that held a password: zeroed when dropped.
struct Secret(Vec<u8>);

impl Drop for Secret {
    fn drop(&mut self) {
        pwcode::wipe(&mut self.0);
    }
}

/// The three lines read from stdin.
struct Input {
    current: Secret,
    new: Secret,
}

/// Parses stdin: exactly three lines (the last line break optional), no NUL or carriage return; the new
/// password set and at most MAX_LEN bytes, the confirmation equal to it.
fn parse_input(raw: &[u8]) -> Result<Input, i32> {
    if raw.len() > 3 * (pwcode::MAX_LEN + 1) || raw.iter().any(|b| *b == 0 || *b == b'\r') {
        return Err(pwcode::INPUT);
    }
    let body = raw.strip_suffix(b"\n").unwrap_or(raw);
    let lines: Vec<&[u8]> = body.split(|b| *b == b'\n').collect();
    let [current, new, confirm] = lines[..] else { return Err(pwcode::INPUT) };
    if new.is_empty() || new.len() > pwcode::MAX_LEN || current.len() > pwcode::MAX_LEN || new.iter().any(|b| b.is_ascii_control()) {
        return Err(pwcode::INPUT);
    }
    if new != confirm {
        return Err(pwcode::MISMATCH);
    }
    Ok(Input { current: Secret(current.to_vec()), new: Secret(new.to_vec()) })
}

/// A plain login name: 1 to 32 of [A-Za-z0-9._-], not starting with '-'.
fn plain_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= 32 && !name.starts_with('-') && name.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
}

/// The user to act on: the one sudo ran this for, as /etc/passwd (`passwd`) knows them. Refuses a
/// missing or odd name, root (by name or uid 0), a name passwd does not have and a SUDO_UID that is not
/// that user's.
fn target_user(sudo_user: Option<&str>, sudo_uid: Option<&str>, passwd: &str) -> Result<String, i32> {
    let name = sudo_user.filter(|n| plain_name(n) && *n != "root").ok_or(pwcode::REFUSED)?;
    let uid: u32 = passwd
        .lines()
        .map(|l| l.split(':').collect::<Vec<_>>())
        .find(|f| f.len() >= 7 && f[0] == name)
        .and_then(|f| f[2].parse().ok())
        .ok_or(pwcode::REFUSED)?;
    if uid == 0 || sudo_uid.and_then(|u| u.parse::<u32>().ok()) != Some(uid) {
        return Err(pwcode::REFUSED);
    }
    Ok(name.to_string())
}

/// The user's hash in /etc/shadow (`shadow`).
fn shadow_hash<'a>(shadow: &'a str, user: &str) -> Option<&'a str> {
    shadow.lines().map(|l| l.split(':').collect::<Vec<_>>()).find(|f| f.len() >= 2 && f[0] == user).map(|f| f[1])
}

/// A hash that opens: `passwd -S` status P (not locked with ! or *, not empty).
fn usable(hash: &str) -> bool {
    !hash.is_empty() && !hash.starts_with('!') && !hash.starts_with('*')
}

/// The password matches the hash (crypt(3) with the hash as its setting, compared in constant time).
fn verify(password: &[u8], hash: &str) -> bool {
    let (Ok(key), Ok(setting)) = (CString::new(password.to_vec()), CString::new(hash)) else { return false };
    let mut key = Secret(key.into_bytes_with_nul());
    // SAFETY: both are NUL-terminated; crypt returns NULL or a pointer to its own static buffer, read
    // right away (this program has one thread).
    let out = unsafe { crypt(key.0.as_ptr().cast(), setting.as_ptr()) };
    key.0.clear();
    if out.is_null() {
        return false;
    }
    // SAFETY: a NUL-terminated string crypt owns.
    let got = unsafe { CStr::from_ptr(out) }.to_bytes();
    // libxcrypt's failure tokens start with '*'; a real hash never does.
    if got.first() == Some(&b'*') || got.len() != hash.len() {
        return false;
    }
    got.iter().zip(hash.as_bytes()).fold(0u8, |acc, (a, b)| acc | (a ^ b)) == 0
}

/// Sets the password with chpasswd (`user:password` on its stdin, a clean environment).
fn set_password(user: &str, new: &Secret) -> Result<(), i32> {
    let mut child = Command::new("/usr/bin/chpasswd")
        .env_clear()
        .env("PATH", "/usr/bin")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| pwcode::FAILED)?;
    let mut line = Secret(Vec::with_capacity(user.len() + new.0.len() + 2));
    line.0.extend_from_slice(user.as_bytes());
    line.0.push(b':');
    line.0.extend_from_slice(&new.0);
    line.0.push(b'\n');
    let wrote = child.stdin.take().map(|mut s| s.write_all(&line.0).is_ok()).unwrap_or(false);
    drop(line);
    let ok = child.wait().map(|s| s.success()).unwrap_or(false);
    if wrote && ok {
        Ok(())
    } else {
        Err(pwcode::FAILED)
    }
}

fn run() -> Result<(), i32> {
    if std::env::args_os().len() > 1 {
        return Err(pwcode::USAGE);
    }
    // SAFETY: geteuid has no preconditions.
    if unsafe { geteuid() } != 0 {
        return Err(pwcode::REFUSED);
    }
    let passwd = std::fs::read_to_string("/etc/passwd").map_err(|_| pwcode::FAILED)?;
    let user = target_user(std::env::var("SUDO_USER").ok().as_deref(), std::env::var("SUDO_UID").ok().as_deref(), &passwd)?;
    let mut raw = Secret(Vec::new());
    std::io::stdin().take(3 * (pwcode::MAX_LEN as u64 + 1) + 1).read_to_end(&mut raw.0).map_err(|_| pwcode::INPUT)?;
    let input = parse_input(&raw.0)?;
    drop(raw);
    let shadow = Secret(std::fs::read("/etc/shadow").map_err(|_| pwcode::FAILED)?);
    let text = std::str::from_utf8(&shadow.0).map_err(|_| pwcode::FAILED)?;
    let hash = shadow_hash(text, &user).ok_or(pwcode::FAILED)?;
    if usable(hash) && !verify(&input.current.0, hash) {
        std::thread::sleep(std::time::Duration::from_secs(2));
        return Err(pwcode::WRONG_CURRENT);
    }
    drop(shadow);
    set_password(&user, &input.new)
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(code) => ExitCode::from(code as u8),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PASSWD: &str = "root:x:0:0::/root:/bin/bash\nada:x:1000:1000:Ada:/home/ada:/bin/bash\nbob:x:1001:1001::/home/bob:/bin/bash\ntoor:x:0:0::/root:/bin/bash\n";

    #[test]
    fn only_the_sudo_user_and_never_root() {
        assert_eq!(target_user(Some("ada"), Some("1000"), PASSWD), Ok("ada".into()));
        // root by name, or an account with uid 0 under another name.
        assert_eq!(target_user(Some("root"), Some("0"), PASSWD), Err(pwcode::REFUSED));
        assert_eq!(target_user(Some("toor"), Some("0"), PASSWD), Err(pwcode::REFUSED));
        // Not run through sudo, a uid that is not the user's, a user passwd does not have, odd names.
        assert_eq!(target_user(None, None, PASSWD), Err(pwcode::REFUSED));
        assert_eq!(target_user(Some("ada"), None, PASSWD), Err(pwcode::REFUSED));
        assert_eq!(target_user(Some("ada"), Some("1001"), PASSWD), Err(pwcode::REFUSED));
        assert_eq!(target_user(Some("eve"), Some("1002"), PASSWD), Err(pwcode::REFUSED));
        for bad in ["", "-ada", "ada:x", "ada bob", "a/b", "ada\n", &"a".repeat(33)] {
            assert_eq!(target_user(Some(bad), Some("1000"), PASSWD), Err(pwcode::REFUSED), "{bad:?}");
        }
    }

    #[test]
    fn stdin_is_three_lines() {
        let i = parse_input(b"old\n1234\n1234\n").unwrap();
        assert_eq!((i.current.0.as_slice(), i.new.0.as_slice()), (&b"old"[..], &b"1234"[..]));
        // No current password, and no final line break.
        let i = parse_input(b"\nnew pw\nnew pw").unwrap();
        assert!(i.current.0.is_empty());
        assert_eq!(parse_input(b"\n1234\n1235\n").err(), Some(pwcode::MISMATCH));
        for bad in [&b""[..], b"\n\n\n", b"old\n1234\n", b"a\nb\nb\nextra\n", b"\n12\r\n12\r\n", b"\n1\x002\n1\x002\n", b"\n1\x1b2\n1\x1b2\n"] {
            assert_eq!(parse_input(bad).err(), Some(pwcode::INPUT), "{bad:?}");
        }
        let long = "x".repeat(pwcode::MAX_LEN + 1);
        assert_eq!(parse_input(format!("\n{long}\n{long}\n").as_bytes()).err(), Some(pwcode::INPUT));
    }

    #[test]
    fn the_hash_and_whether_it_opens() {
        let shadow = "root:!*:20000::::::\nada:$y$j9T$abc$def:20000:0:99999:7:::\nbob:!:20000::::::\n";
        assert_eq!(shadow_hash(shadow, "ada"), Some("$y$j9T$abc$def"));
        assert_eq!(shadow_hash(shadow, "eve"), None);
        assert!(usable("$y$j9T$abc$def"));
        assert!(!usable("!") && !usable("!$6$x$y") && !usable("*") && !usable(""));
    }

    #[test]
    fn crypt_checks_a_password() {
        // A hash made here (libxcrypt's sha512 method), never the system's.
        let setting = CString::new("$6$fixedsalt$").unwrap();
        let key = CString::new("1234").unwrap();
        // SAFETY: as in verify.
        let hash = unsafe { CStr::from_ptr(crypt(key.as_ptr(), setting.as_ptr())) }.to_str().unwrap().to_string();
        assert!(hash.starts_with("$6$fixedsalt$"));
        assert!(verify(b"1234", &hash));
        assert!(!verify(b"1235", &hash));
        assert!(!verify(b"", &hash));
        assert!(!verify(b"1234", "*0"));
        assert!(!verify(b"12\x0034", &hash));
    }
}
