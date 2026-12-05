//! Account passwords. They stay on this machine and are never logged, printed (but to vdirsyncer's
//! pipe, see `os-calendar-sync password`) or put in a config file.
//!
//! First choice is the session keyring through the Secret Service (`secret-tool`, from libsecret; the
//! image runs gnome-keyring). When no keyring answers (no daemon, or it is locked and nobody is there to
//! unlock it), the password goes to a file readable by the user alone:
//! `~/.local/share/os/calendar/secrets/<account>` (0600, its folder 0700). That file is as safe as the
//! user's home folder is, which Settings says when it falls back to it.
use crate::account::SecretStore;
use crate::Paths;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// The Secret Service attributes our passwords are stored under.
const SERVICE: &str = "os-calendar";
/// A keyring that does not answer within this long counts as missing (it may be waiting for an unlock
/// prompt nobody sees).
const KEYRING_TIMEOUT: Duration = Duration::from_secs(8);

fn file(p: &Paths, account: &str) -> PathBuf {
    p.secrets().join(account)
}

/// Runs secret-tool with `input` on stdin; its stdout, or None when it fails or hangs.
fn secret_tool(args: &[&str], input: Option<&str>) -> Option<String> {
    let mut child = Command::new("secret-tool").args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    if let Some(mut stdin) = child.stdin.take() {
        if let Some(text) = input {
            let _ = stdin.write_all(text.as_bytes());
        }
    }
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let mut out = String::new();
                if let Some(mut so) = child.stdout.take() {
                    let _ = std::io::Read::read_to_string(&mut so, &mut out);
                }
                return status.success().then_some(out);
            }
            Ok(None) if started.elapsed() < KEYRING_TIMEOUT => std::thread::sleep(Duration::from_millis(50)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

/// Stores `password` for `account`: in the keyring when it answers, else in the 0600 file. Returns
/// where it went. A password stored before for the account in the other place is removed.
pub fn store(p: &Paths, account: &str, password: &str) -> Result<SecretStore, String> {
    if !crate::account::valid_id(account) {
        return Err("not an account id".into());
    }
    if password.is_empty() || password.contains(['\n', '\r']) {
        return Err("the password is empty or has a line break".into());
    }
    let label = format!("Calendar account {account}");
    if secret_tool(&["store", "--label", &label, "service", SERVICE, "account", account], Some(password)).is_some() {
        let _ = std::fs::remove_file(file(p, account));
        return Ok(SecretStore::Keyring);
    }
    store_file(p, account, password)?;
    Ok(SecretStore::File)
}

/// The fallback: the password alone in a file only the user can read.
fn store_file(p: &Paths, account: &str, password: &str) -> Result<(), String> {
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    let dir = p.secrets();
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).map_err(|e| e.to_string())?;
    let path = file(p, account);
    let tmp = dir.join(format!(".{account}.tmp"));
    let _ = std::fs::remove_file(&tmp);
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&tmp).map_err(|e| e.to_string())?;
    f.write_all(password.as_bytes()).and_then(|_| f.sync_all()).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &path).map_err(|e| e.to_string())
}

/// The password of `account`, from where it was stored (the keyring first, then the file).
pub fn fetch(p: &Paths, account: &str) -> Result<String, String> {
    if !crate::account::valid_id(account) {
        return Err("not an account id".into());
    }
    let from_file = || std::fs::read_to_string(file(p, account)).ok().filter(|s| !s.is_empty());
    let from_keyring = || secret_tool(&["lookup", "service", SERVICE, "account", account], None).filter(|s| !s.is_empty());
    let found = match crate::account::Config::load(p).account(account).map(|a| a.secret) {
        Some(SecretStore::File) => from_file().or_else(from_keyring),
        _ => from_keyring().or_else(from_file),
    };
    found.map(|s| s.trim_end_matches(['\n', '\r']).to_string()).ok_or_else(|| format!("no password is stored for {account}"))
}

/// Forgets the password of `account` (both places).
pub fn remove(p: &Paths, account: &str) {
    if !crate::account::valid_id(account) {
        return;
    }
    let _ = secret_tool(&["clear", "service", SERVICE, "account", account], None);
    let _ = std::fs::remove_file(file(p, account));
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn the_file_fallback_is_private() {
        let home = std::env::temp_dir().join(format!("os-calendar-secret-{}", std::process::id()));
        let p = Paths::new(&home);
        store_file(&p, "acct", "s3cret pass").unwrap();
        let path = file(&p, "acct");
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(std::fs::metadata(p.secrets()).unwrap().permissions().mode() & 0o777, 0o700);
        // The account says "file": read from there (no keyring is asked first).
        let cfg = crate::account::Config {
            accounts: vec![crate::account::Account {
                id: "acct".into(),
                provider: crate::account::Provider::CalDav,
                url: "https://x".into(),
                username: "u".into(),
                secret: SecretStore::File,
            }],
            ..Default::default()
        };
        cfg.save(&p).unwrap();
        assert_eq!(fetch(&p, "acct").unwrap(), "s3cret pass");
        assert!(!std::fs::read_to_string(p.vdirsyncer_conf()).unwrap().contains("s3cret"));
        store_file(&p, "acct", "new").unwrap();
        assert_eq!(fetch(&p, "acct").unwrap(), "new", "stored again over the old one");
        assert!(store(&p, "../x", "p").is_err() && fetch(&p, "../x").is_err());
        assert!(store(&p, "acct", "two\nlines").is_err());
        std::fs::remove_dir_all(&home).unwrap();
    }
}
