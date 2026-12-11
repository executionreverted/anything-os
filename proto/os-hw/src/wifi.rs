//! Wi-Fi through NetworkManager's nmcli: the link and the devices, the visible networks, and joining one.
//!
//! A password never goes on a command line (any user can read another's argv in /proc). A secured
//! network is joined in two calls: `nmcli connection add` makes its profile without the secret, then
//! `nmcli connection up … passwd-file F` activates it; F is a 0600 file in the user's runtime folder that
//! holds the one `setting.property:secret` line, created exclusively and removed the moment nmcli
//! returns. nmcli hands the secret to NetworkManager over the system bus, and NetworkManager keeps it in
//! the profile (a system-owned secret), so the network joins again by itself. A failed attempt deletes
//! the profile it made, so a wrong password leaves nothing behind.
use crate::cmd::{run, CmdErr};
use std::io::Write;
use std::path::PathBuf;

/// Splits one `nmcli -t` line: fields are ':'-separated, literal ':' and '\' are backslash-escaped.
pub fn split_terse(line: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                if let Some(n) = chars.next() {
                    out.last_mut().unwrap().push(n);
                }
            }
            ':' => out.push(String::new()),
            c => out.last_mut().unwrap().push(c),
        }
    }
    out
}

/// What a network asks for, from nmcli's SECURITY column.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sec {
    /// No password (also OWE, which encrypts without one).
    Open,
    Wep,
    /// WPA/WPA2 personal (a WPA3 network that also takes WPA2 joins as WPA2).
    Psk,
    /// WPA3 personal only.
    Sae,
    /// 802.1X: a user name and more than a password.
    Enterprise,
}

impl Sec {
    pub fn parse(field: &str) -> Sec {
        let f = field.trim();
        if f.contains("802.1X") {
            Sec::Enterprise
        } else if f.contains("WPA3") && !f.contains("WPA2") && !f.contains("WPA1") {
            Sec::Sae
        } else if f.contains("WPA") {
            Sec::Psk
        } else if f.contains("WEP") {
            Sec::Wep
        } else {
            Sec::Open
        }
    }

    pub fn secure(self) -> bool {
        self != Sec::Open
    }
}

/// A visible network (one row per SSID).
#[derive(Clone, Debug, PartialEq)]
pub struct Ap {
    pub ssid: String,
    pub signal: u32,
    pub sec: Sec,
    /// A saved profile has its name.
    pub saved: bool,
    pub in_use: bool,
}

impl Ap {
    pub fn secure(&self) -> bool {
        self.sec.secure()
    }
}

/// Networks from `nmcli -t -f IN-USE,SSID,SIGNAL,SECURITY device wifi list` and the saved profiles
/// (`nmcli -t -f NAME,TYPE connection show`): one row per SSID (the one in use, else the strongest of
/// its access points), hidden ones (no SSID) left out; in use first, then saved, then by signal.
pub fn parse_aps(list: &str, saved: &str) -> Vec<Ap> {
    let saved: Vec<String> = saved.lines().map(split_terse).filter(|f| f.len() >= 2 && (f[1] == "802-11-wireless" || f[1] == "wifi")).map(|f| f[0].clone()).collect();
    let mut aps: Vec<Ap> = Vec::new();
    for f in list.lines().map(split_terse) {
        if f.len() < 4 || f[1].trim().is_empty() {
            continue;
        }
        let ap = Ap { in_use: f[0].trim() == "*", ssid: f[1].clone(), signal: f[2].trim().parse().unwrap_or(0), sec: Sec::parse(&f[3]), saved: saved.contains(&f[1]) };
        match aps.iter_mut().find(|x| x.ssid == ap.ssid) {
            Some(x) => {
                if ap.in_use || (!x.in_use && ap.signal > x.signal) {
                    *x = ap;
                }
            }
            None => aps.push(ap),
        }
    }
    aps.sort_by(|a, b| b.in_use.cmp(&a.in_use).then(b.saved.cmp(&a.saved)).then(b.signal.cmp(&a.signal)));
    aps
}

/// nmcli's `--rescan`: a fresh scan, NetworkManager's last one, or a scan when that one is old.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rescan {
    Yes,
    No,
    Auto,
}

/// Lists the networks (scanning first as `rescan` says).
pub fn list(rescan: Rescan) -> Result<Vec<Ap>, CmdErr> {
    let arg = match rescan {
        Rescan::Yes => "yes",
        Rescan::No => "no",
        Rescan::Auto => "auto",
    };
    let list = run("nmcli", &["-t", "-f", "IN-USE,SSID,SIGNAL,SECURITY", "device", "wifi", "list", "--rescan", arg])?;
    let saved = run("nmcli", &["-t", "-f", "NAME,TYPE", "connection", "show"]).unwrap_or_default();
    Ok(parse_aps(&list, &saved))
}

#[derive(Clone, Debug, PartialEq, Default)]
pub enum Link {
    #[default]
    None,
    Wired(String),
    Wifi { ssid: String, signal: u32 },
}

/// The link from `nmcli -t -f TYPE,STATE,CONNECTION device`: a connected Wi-Fi first, then a wired one.
/// Also says whether there is a Wi-Fi device at all.
pub fn parse_devices(text: &str) -> (Link, bool) {
    let mut wired = None;
    let mut wifi = None;
    let mut has_wifi = false;
    for f in text.lines().map(split_terse) {
        if f.len() < 3 {
            continue;
        }
        let up = f[1].starts_with("connected") && !f[2].is_empty();
        match f[0].as_str() {
            "wifi" => {
                has_wifi = true;
                if up && wifi.is_none() {
                    wifi = Some(f[2].clone());
                }
            }
            "ethernet" if up && wired.is_none() => wired = Some(f[2].clone()),
            _ => {}
        }
    }
    let link = match (wifi, wired) {
        (Some(ssid), _) => Link::Wifi { ssid, signal: 0 },
        (None, Some(name)) => Link::Wired(name),
        _ => Link::None,
    };
    (link, has_wifi)
}

/// `nmcli -t -f TYPE,STATE,CONNECTION device`.
pub fn devices() -> Result<String, CmdErr> {
    run("nmcli", &["-t", "-f", "TYPE,STATE,CONNECTION", "device"])
}

/// Why joining failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fail {
    /// Not a password this kind of network takes (WPA: 8 to 63 characters, or 64 hex digits).
    BadPassword,
    /// NetworkManager wanted the secret again: the password is wrong.
    WrongPassword,
    Timeout,
    /// 802.1X networks need a user name and more.
    Enterprise,
    /// nmcli is not installed.
    Missing,
    Other(String),
}

impl std::fmt::Display for Fail {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Fail::BadPassword => "Wi-Fi passwords have 8 to 63 characters.",
            Fail::WrongPassword => "Wrong password.",
            Fail::Timeout => "The network did not answer.",
            Fail::Enterprise => "This network needs a user name; it is not supported yet.",
            Fail::Missing => "nmcli is not installed.",
            Fail::Other(s) => s,
        })
    }
}

impl From<CmdErr> for Fail {
    fn from(e: CmdErr) -> Self {
        match e {
            CmdErr::Missing(_) => Fail::Missing,
            CmdErr::Failed(s) => classify(&s),
        }
    }
}

/// nmcli's error line, sorted: a secret asked for again is a wrong password.
pub fn classify(err: &str) -> Fail {
    let l = err.to_lowercase();
    if l.contains("secrets were required") || l.contains("no secrets") || l.contains("4-way handshake") || l.contains("supplicant") || l.contains("psk") {
        Fail::WrongPassword
    } else if l.contains("timeout") || l.contains("timed out") {
        Fail::Timeout
    } else {
        Fail::Other(err.trim().strip_prefix("Error: ").unwrap_or(err.trim()).to_string())
    }
}

/// Whether `pw` is a password a `sec` network takes.
pub fn check_password(sec: Sec, pw: &str) -> Result<(), Fail> {
    if pw.chars().any(char::is_control) {
        return Err(Fail::BadPassword);
    }
    let hex = |n: usize| pw.len() == n && pw.bytes().all(|b| b.is_ascii_hexdigit());
    let ok = match sec {
        Sec::Open => true,
        Sec::Psk | Sec::Sae => (8..=63).contains(&pw.chars().count()) || hex(64),
        Sec::Wep => !pw.is_empty() && pw.len() <= 64,
        Sec::Enterprise => return Err(Fail::Enterprise),
    };
    if ok {
        Ok(())
    } else {
        Err(Fail::BadPassword)
    }
}

/// An SSID nmcli can be given (1 to 32 bytes, no control characters).
pub fn plain_ssid(ssid: &str) -> bool {
    !ssid.is_empty() && ssid.len() <= 32 && !ssid.chars().any(char::is_control)
}

/// WEP: a 5 or 13 character key or 10 or 26 hex digits is a key (1), anything else a passphrase (2).
fn wep_key_type(pw: &str) -> &'static str {
    let hex = pw.bytes().all(|b| b.is_ascii_hexdigit());
    match pw.len() {
        5 | 13 => "1",
        10 | 26 if hex => "1",
        _ => "2",
    }
}

/// The UUID in "Connection 'Home (5G)' (0b1c…) successfully added.".
pub fn added_uuid(out: &str) -> Option<String> {
    let at = out.rfind(") successfully added")?;
    let open = out[..at].rfind('(')?;
    let uuid = &out[open + 1..at];
    (uuid.len() == 36 && uuid.chars().all(|c| c.is_ascii_hexdigit() || c == '-')).then(|| uuid.to_string())
}

/// What `nmcli connection add` gets for a new secured network (no secret in it). Autoconnect is off until
/// it has joined once.
fn add_args<'a>(ssid: &'a str, sec: Sec, wep_type: &'a str, hidden: bool) -> Vec<&'a str> {
    let mgmt = match sec {
        Sec::Sae => "sae",
        Sec::Wep => "none",
        _ => "wpa-psk",
    };
    let mut a = vec!["connection", "add", "type", "wifi", "con-name", ssid, "ssid", ssid, "connection.autoconnect", "no", "wifi-sec.key-mgmt", mgmt];
    if sec == Sec::Wep {
        a.extend(["wifi-sec.wep-key-type", wep_type]);
    }
    if hidden {
        a.extend(["wifi.hidden", "yes"]);
    }
    a
}

/// The line of the passwd-file for `sec`'s secret.
fn secret_line(sec: Sec, pw: &str) -> String {
    let prop = if sec == Sec::Wep { "802-11-wireless-security.wep-key0" } else { "802-11-wireless-security.psk" };
    format!("{prop}:{pw}\n")
}

/// How long nmcli waits for the network.
const WAIT_SECS: &str = "45";

/// Joins `ssid`. `sec` from the scan (a hidden network: Psk with a password, Open without). Blocks for
/// up to 45 s; the password is wiped from memory when this returns.
pub fn connect(ssid: &str, sec: Sec, mut password: String, hidden: bool) -> Result<(), Fail> {
    let checked = if plain_ssid(ssid) { check_password(sec, &password) } else { Err(Fail::Other(format!("{ssid}: not a network name"))) };
    if let Err(e) = checked {
        wipe(&mut password);
        return Err(e);
    }
    if sec == Sec::Open {
        let mut args = vec!["--wait", WAIT_SECS, "device", "wifi", "connect", ssid];
        if hidden {
            args.extend(["hidden", "yes"]);
        }
        return run("nmcli", &args).map(drop).map_err(Fail::from);
    }
    let wep_type = wep_key_type(&password);
    let added = match run("nmcli", &add_args(ssid, sec, wep_type, hidden)) {
        Ok(out) => out,
        Err(e) => {
            wipe(&mut password);
            return Err(e.into());
        }
    };
    let Some(uuid) = added_uuid(&added) else {
        wipe(&mut password);
        return Err(Fail::Other(added.trim().to_string()));
    };
    let mut line = secret_line(sec, &password);
    wipe(&mut password);
    let file = SecretFile::new(&line);
    wipe(&mut line);
    let up = match &file {
        Ok(f) => run("nmcli", &["--wait", WAIT_SECS, "connection", "up", "uuid", &uuid, "passwd-file", &f.path()]).map(drop).map_err(Fail::from),
        Err(e) => Err(Fail::Other(format!("passwd-file: {e}"))),
    };
    drop(file);
    match up {
        Ok(()) => {
            let _ = run("nmcli", &["connection", "modify", "uuid", &uuid, "connection.autoconnect", "yes"]);
            // The new password replaces a profile saved before under the same name.
            let saved = run("nmcli", &["-t", "-f", "NAME,UUID,TYPE", "connection", "show"]).unwrap_or_default();
            for old in older_profiles(&saved, ssid, &uuid) {
                let _ = run("nmcli", &["connection", "delete", "uuid", &old]);
            }
            Ok(())
        }
        Err(e) => {
            let _ = run("nmcli", &["connection", "delete", "uuid", &uuid]);
            Err(e)
        }
    }
}

/// The Wi-Fi profiles named `name` other than `keep` (`nmcli -t -f NAME,UUID,TYPE connection show`).
pub fn older_profiles(text: &str, name: &str, keep: &str) -> Vec<String> {
    text.lines()
        .map(split_terse)
        .filter(|f| f.len() >= 3 && f[0] == name && f[1] != keep && (f[2] == "802-11-wireless" || f[2] == "wifi"))
        .map(|f| f[1].clone())
        .collect()
}

/// Joins a network with a saved profile (its secret is in NetworkManager already).
pub fn connect_saved(name: &str) -> Result<(), Fail> {
    run("nmcli", &["--wait", WAIT_SECS, "connection", "up", "id", name]).map(drop).map_err(Fail::from)
}

/// A file only this user can read, holding a secret for one nmcli call; zeroed and removed on drop.
struct SecretFile(PathBuf, usize);

impl SecretFile {
    /// In the runtime folder (tmpfs, 0700) when it is a private one, else the temp folder.
    fn new(text: &str) -> std::io::Result<SecretFile> {
        use std::os::unix::fs::MetadataExt;
        let dir = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).filter(|d| std::fs::metadata(d).is_ok_and(|m| m.is_dir() && m.mode() & 0o077 == 0)).unwrap_or_else(std::env::temp_dir);
        Self::new_in(&dir, text)
    }

    /// Made exclusively (never through a link someone left there), mode 0600 from the start.
    fn new_in(dir: &std::path::Path, text: &str) -> std::io::Result<SecretFile> {
        use std::os::unix::fs::OpenOptionsExt;
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        let mut last = None;
        for n in 0..8 {
            let path = dir.join(format!(".os-wifi-{}-{stamp:x}-{n}", std::process::id()));
            match std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&path) {
                Ok(mut f) => {
                    let file = SecretFile(path, text.len());
                    f.write_all(text.as_bytes())?;
                    return Ok(file);
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => last = Some(e),
                Err(e) => return Err(e),
            }
        }
        Err(last.unwrap_or_else(|| std::io::Error::other("no free name")))
    }

    fn path(&self) -> String {
        self.0.to_string_lossy().into_owned()
    }
}

impl Drop for SecretFile {
    fn drop(&mut self) {
        if let Ok(mut f) = std::fs::OpenOptions::new().write(true).open(&self.0) {
            let _ = f.write_all(&vec![0u8; self.1]);
            let _ = f.sync_all();
        }
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Overwrites the bytes of a String that held a secret, then clears it.
pub fn wipe(s: &mut String) {
    // SAFETY: zero bytes are valid UTF-8; the string is cleared right after.
    for b in unsafe { s.as_bytes_mut() } {
        // SAFETY: a valid, aligned &mut u8.
        unsafe { std::ptr::write_volatile(b, 0) };
    }
    std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
    s.clear();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terse_fields() {
        assert_eq!(split_terse(r"*:My\:Net:80:WPA2"), vec!["*", "My:Net", "80", "WPA2"]);
        assert_eq!(split_terse(":a\\\\b::"), vec!["", "a\\b", "", ""]);
        assert_eq!(split_terse(""), vec![""]);
    }

    #[test]
    fn security_kinds() {
        assert_eq!(Sec::parse("WPA2"), Sec::Psk);
        assert_eq!(Sec::parse("WPA1 WPA2"), Sec::Psk);
        assert_eq!(Sec::parse("WPA2 WPA3"), Sec::Psk, "a mixed network joins as WPA2");
        assert_eq!(Sec::parse("WPA3"), Sec::Sae);
        assert_eq!(Sec::parse("WPA2 802.1X"), Sec::Enterprise);
        assert_eq!(Sec::parse("WEP"), Sec::Wep);
        assert_eq!(Sec::parse("OWE"), Sec::Open);
        assert_eq!(Sec::parse(""), Sec::Open);
        assert_eq!(Sec::parse("--"), Sec::Open);
    }

    #[test]
    fn access_points() {
        let saved = "Home:802-11-wireless\nWired connection 1:802-3-ethernet\n";
        // nmcli escapes ':' and '\' in an SSID; a hidden network has an empty SSID.
        let list = " :Cafe\\:5:40:WPA2\n*:Home:70:WPA2 WPA3\n :Home:90:WPA2\n :Open:95:\n :Free:20:--\n ::88:WPA2\n :Back\\\\slash:30:WPA3\n";
        let aps = parse_aps(list, saved);
        assert_eq!(aps.iter().map(|a| a.ssid.as_str()).collect::<Vec<_>>(), vec!["Home", "Open", "Cafe:5", "Back\\slash", "Free"]);
        assert!(aps[0].in_use && aps[0].saved && aps[0].signal == 70, "the access point in use, not the stronger one");
        assert!(!aps[1].secure() && !aps[4].secure() && aps[2].secure());
        assert_eq!(aps[3].sec, Sec::Sae);
        assert!(parse_aps("", "").is_empty());
        assert!(parse_aps("garbage\n", "").is_empty());
    }

    #[test]
    fn devices_and_links() {
        let t = "ethernet:connected:Wired connection 1\nloopback:connected (externally):lo\n";
        assert_eq!(parse_devices(t), (Link::Wired("Wired connection 1".into()), false));
        let t = "wifi:connected:Home\nethernet:unavailable:\n";
        assert_eq!(parse_devices(t), (Link::Wifi { ssid: "Home".into(), signal: 0 }, true));
        assert_eq!(parse_devices("wifi:disconnected:\n"), (Link::None, true));
        assert_eq!(parse_devices("wifi:connecting (getting IP configuration):Cafe\\:5\n"), (Link::None, true));
        assert_eq!(parse_devices(""), (Link::None, false));
    }

    #[test]
    fn passwords_and_names() {
        assert_eq!(check_password(Sec::Psk, "12345678"), Ok(()));
        assert_eq!(check_password(Sec::Psk, "1234567"), Err(Fail::BadPassword));
        assert_eq!(check_password(Sec::Sae, &"z".repeat(64)), Err(Fail::BadPassword), "64 characters only as hex");
        assert_eq!(check_password(Sec::Psk, &"a".repeat(63)), Ok(()));
        assert_eq!(check_password(Sec::Psk, &"0f".repeat(32)), Ok(()));
        assert_eq!(check_password(Sec::Psk, "line\nbreak1"), Err(Fail::BadPassword), "a line break would end the passwd-file line");
        assert_eq!(check_password(Sec::Psk, "çok:gizli şifre"), Ok(()), "colons and non-ASCII are fine");
        assert_eq!(check_password(Sec::Wep, "abcde"), Ok(()));
        assert_eq!(check_password(Sec::Open, ""), Ok(()));
        assert_eq!(check_password(Sec::Enterprise, "whatever1"), Err(Fail::Enterprise));
        assert!(plain_ssid("Cafe:5") && !plain_ssid("") && !plain_ssid(&"x".repeat(33)) && !plain_ssid("a\nb"));
        assert_eq!((wep_key_type("abcde"), wep_key_type("0123456789"), wep_key_type("a longer phrase")), ("1", "1", "2"));
        assert_eq!(connect("", Sec::Psk, "12345678".into(), false), Err(Fail::Other(": not a network name".into())), "refused before any process starts");
        assert_eq!(connect("Home", Sec::Psk, "short".into(), false), Err(Fail::BadPassword));
    }

    #[test]
    fn nothing_secret_on_the_command_line() {
        let a = add_args("Home", Sec::Psk, "2", false);
        assert_eq!(a, ["connection", "add", "type", "wifi", "con-name", "Home", "ssid", "Home", "connection.autoconnect", "no", "wifi-sec.key-mgmt", "wpa-psk"]);
        assert!(!a.iter().any(|x| x.contains("psk ") || *x == "wifi-sec.psk" || *x == "password"));
        assert_eq!(add_args("Hid", Sec::Sae, "2", true)[11..], ["sae", "wifi.hidden", "yes"]);
        assert_eq!(add_args("Old", Sec::Wep, "1", false)[11..], ["none", "wifi-sec.wep-key-type", "1"]);
        assert_eq!(secret_line(Sec::Psk, "pa:ss"), "802-11-wireless-security.psk:pa:ss\n");
        assert_eq!(secret_line(Sec::Wep, "abcde"), "802-11-wireless-security.wep-key0:abcde\n");
        assert_eq!(added_uuid("Connection 'Home (5G)' (0b1c2d3e-4f50-6172-8394-a5b6c7d8e9f0) successfully added.\n").as_deref(), Some("0b1c2d3e-4f50-6172-8394-a5b6c7d8e9f0"));
        assert_eq!(added_uuid("Warning: something\n"), None);
        let saved = "Home:aaaa:802-11-wireless\nHome:bbbb:802-11-wireless\nHome:cccc:802-3-ethernet\nHome 2:dddd:802-11-wireless\n";
        assert_eq!(older_profiles(saved, "Home", "bbbb"), vec!["aaaa"], "only the other Wi-Fi profiles of that name");
    }

    #[test]
    fn errors_say_what_went_wrong() {
        assert_eq!(classify("Connection activation failed: (7) Secrets were required, but not provided."), Fail::WrongPassword);
        assert_eq!(classify("Timeout expired (45 seconds)"), Fail::Timeout);
        assert_eq!(classify("Error: No network with SSID 'x' found."), Fail::Other("No network with SSID 'x' found.".into()));
        assert_eq!(Fail::from(CmdErr::Missing("nmcli".into())), Fail::Missing);
    }

    #[test]
    fn the_secret_file_is_private_and_goes_away() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("os-hw-secret-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = SecretFile::new_in(&dir, "802-11-wireless-security.psk:hunter22\n").unwrap();
        let path = f.0.clone();
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "802-11-wireless-security.psk:hunter22\n");
        drop(f);
        assert!(!path.exists());
        std::fs::remove_dir_all(&dir).unwrap();
        let mut s = String::from("secret");
        wipe(&mut s);
        assert!(s.is_empty());
    }
}
