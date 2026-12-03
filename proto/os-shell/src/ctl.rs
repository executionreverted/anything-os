//! The shell's control socket for os-ws (docs/workspaces.md 7.2, 9.2, 18.6):
//! `$XDG_RUNTIME_DIR/os-shell/ctl.sock` (dir 0700). One JSON object per line, at most 1 KB, one message
//! per connection. Peers must run as the shell's uid and be the os-ws binary (`SO_PEERCRED` +
//! `/proc/<pid>/exe`). Every field is an enum, a validated workspace name or an integer; anything else
//! (unknown ops or keys, wrong types, oversized lines) is dropped and logged.
//!
//! A std thread accepts and parses; `hello` is answered there and `consent_lower` is applied there (it
//! can only lower a key). Everything else goes to the UI thread over a channel, drained by the ticker.
//!
//! Consent (section 4.4) is held here, in memory: read from consent.json once at start, then changed only
//! by the shell's own Settings (after a click) and by `consent_lower`; every change is written back to the
//! file. `hello` announces the values held, so a consent.json edited by anything else stays different
//! from what the shell announces, and the daemon uses the lower of the two and reports the mismatch.
use serde_json::{json, Map, Value};
use std::path::PathBuf;
use std::sync::mpsc::Sender;
use std::sync::{Mutex, OnceLock};

fn held() -> &'static Mutex<os_wsfiles::Consent> {
    static CONSENT: OnceLock<Mutex<os_wsfiles::Consent>> = OnceLock::new();
    CONSENT.get_or_init(|| Mutex::new(os_wsfiles::load_consent()))
}

/// The consent the shell holds.
pub fn consent() -> os_wsfiles::Consent {
    held().lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Sets a consent key from the shell's Settings (a click): raising is allowed only here.
pub fn set_consent(key: &str, value: &str) -> Result<(), String> {
    if os_wsfiles::rank(key, value).is_none() {
        return Err(format!("invalid consent {key}={value}"));
    }
    let mut c = held().lock().unwrap_or_else(|e| e.into_inner());
    c.insert(key.to_string(), value.to_string());
    os_wsfiles::save_consent(&c)
}

/// `consent_lower` from os-ws: lowers a key, never raises it.
fn lower_consent(key: &str, value: &str) -> Result<bool, String> {
    let mut c = held().lock().unwrap_or_else(|e| e.into_inner());
    if !os_wsfiles::lower(&mut c, key, value)? {
        return Ok(false);
    }
    os_wsfiles::save_consent(&c).map(|_| true)
}

/// What the shell can do; os-ws runs layer 2 only with `ws_compose` and `ws_filter`.
pub const CAPS: &[&str] = &["ws_compose", "ws_filter", "ws_toast", "ws_review"];
pub const REASONS: &[&str] = &["entry", "refresh", "definition_changed", "user_request", "background"];
const MAX_LINE: usize = 1024;

#[derive(Debug, PartialEq)]
pub enum Msg {
    Compose { ws: String, reason: String },
    State { ws: String, pending: bool },
    Prepared { ws: String, entry: u64, apps: u64, tabs: u64 },
    Budget,
    ChangedOutside { ws: String },
    Proposal { ws: String },
    ConsentMismatch,
}

#[derive(Debug, PartialEq)]
pub enum Parsed {
    Hello,
    ConsentLower { key: String, value: String },
    Ui(Msg),
}

fn fields<'a>(o: &'a Map<String, Value>, allowed: &[&str]) -> Result<&'a Map<String, Value>, String> {
    match o.keys().find(|k| !allowed.contains(&k.as_str())) {
        Some(k) => Err(format!("unknown key {k}")),
        None => Ok(o),
    }
}

fn ws(o: &Map<String, Value>) -> Result<String, String> {
    o.get("ws").and_then(Value::as_str).filter(|n| os_wsfiles::name_ok(n)).map(String::from).ok_or_else(|| "invalid ws".into())
}

fn int(o: &Map<String, Value>, key: &str) -> Result<u64, String> {
    o.get(key).and_then(Value::as_u64).filter(|n| *n < 1 << 40).ok_or_else(|| format!("invalid {key}"))
}

fn one_of(o: &Map<String, Value>, key: &str, allowed: &[&str]) -> Result<String, String> {
    o.get(key).and_then(Value::as_str).filter(|v| allowed.contains(v)).map(String::from).ok_or_else(|| format!("invalid {key}"))
}

/// Parses one line strictly (section 18.6 lists the exact messages).
pub fn parse(line: &str) -> Result<Parsed, String> {
    if line.len() > MAX_LINE {
        return Err("oversized message".into());
    }
    let v: Value = serde_json::from_str(line).map_err(|_| "not JSON".to_string())?;
    let o = v.as_object().ok_or("not an object")?;
    let op = o.get("op").and_then(Value::as_str).ok_or("no op")?;
    Ok(match op {
        "hello" => {
            fields(o, &["op"])?;
            Parsed::Hello
        }
        "compose" => {
            let o = fields(o, &["op", "ws", "reason"])?;
            Parsed::Ui(Msg::Compose { ws: ws(o)?, reason: one_of(o, "reason", REASONS)? })
        }
        "state" => {
            let o = fields(o, &["op", "ws", "pending"])?;
            Parsed::Ui(Msg::State { ws: ws(o)?, pending: o.get("pending").and_then(Value::as_bool).ok_or("invalid pending")? })
        }
        "consent_lower" => {
            let o = fields(o, &["op", "key", "value"])?;
            let key = one_of(o, "key", &os_wsfiles::CONSENT_KEYS.iter().map(|(k, _)| *k).collect::<Vec<_>>())?;
            let value = o.get("value").and_then(Value::as_str).filter(|v| os_wsfiles::rank(&key, v).is_some()).ok_or("invalid value")?;
            Parsed::ConsentLower { value: value.to_string(), key }
        }
        "notice" => match o.get("kind").and_then(Value::as_str).ok_or("no kind")? {
            "prepared" => {
                let o = fields(o, &["op", "kind", "ws", "entry", "apps", "tabs"])?;
                Parsed::Ui(Msg::Prepared { ws: ws(o)?, entry: int(o, "entry")?, apps: int(o, "apps")?, tabs: int(o, "tabs")? })
            }
            "budget" => {
                fields(o, &["op", "kind"])?;
                Parsed::Ui(Msg::Budget)
            }
            "changed_outside" => Parsed::Ui(Msg::ChangedOutside { ws: ws(fields(o, &["op", "kind", "ws"])?)? }),
            "proposal" => Parsed::Ui(Msg::Proposal { ws: ws(fields(o, &["op", "kind", "ws"])?)? }),
            "consent_mismatch" => {
                fields(o, &["op", "kind"])?;
                Parsed::Ui(Msg::ConsentMismatch)
            }
            k => return Err(format!("unknown notice {k}")),
        },
        op => return Err(format!("unknown op {op}")),
    })
}

/// The `hello` reply: caps and the consent the shell holds.
pub fn hello_reply() -> Value {
    json!({ "caps": CAPS, "consent": os_wsfiles::consent_json(&consent()) })
}

/// `$XDG_RUNTIME_DIR/os-shell/ctl.sock` (`OS_SHELL_CTL` for an isolated test instance).
pub fn socket_path() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("OS_SHELL_CTL").filter(|p| !p.is_empty()) {
        return Some(PathBuf::from(p));
    }
    std::env::var_os("XDG_RUNTIME_DIR").map(|d| PathBuf::from(d).join("os-shell/ctl.sock"))
}

/// Starts the listener thread. Messages for the UI arrive on `tx`.
#[cfg(unix)]
pub fn start(tx: Sender<Msg>) {
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::net::{UnixListener, UnixStream};
    let Some(path) = socket_path() else {
        log::warn!("[ctl] no XDG_RUNTIME_DIR: workspace control socket off");
        return;
    };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
        let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
    }
    // A socket file nobody answers on is left over from an earlier shell.
    if path.exists() && UnixStream::connect(&path).is_err() {
        let _ = std::fs::remove_file(&path);
    }
    let listener = match UnixListener::bind(&path) {
        Ok(l) => l,
        Err(e) => {
            log::warn!("[ctl] bind {}: {e}", path.display());
            return;
        }
    };
    let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
    std::thread::spawn(move || {
        for conn in listener.incoming() {
            let Ok(conn) = conn else { continue };
            if let Err(e) = serve(conn, &tx) {
                log::warn!("[ctl] dropped: {e}");
            }
        }
    });
}

#[cfg(not(unix))]
pub fn start(_tx: Sender<Msg>) {}

/// The binary allowed to talk to the socket (`OS_SHELL_CTL_EXE` for a test copy of os-ws).
#[cfg(unix)]
fn allowed_exe() -> PathBuf {
    std::env::var_os("OS_SHELL_CTL_EXE").filter(|p| !p.is_empty()).map(PathBuf::from).unwrap_or_else(|| PathBuf::from(os_wsfiles::OS_WS))
}

/// Peer check right at accept (the sender exits soon after writing): same uid, os-ws binary.
#[cfg(unix)]
fn peer_ok(conn: &std::os::unix::net::UnixStream) -> Result<(), String> {
    use std::os::fd::AsRawFd;
    let mut cred = libc::ucred { pid: 0, uid: 0, gid: 0 };
    let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: getsockopt writes at most `len` bytes into `cred`, a properly sized ucred.
    let rc = unsafe { libc::getsockopt(conn.as_raw_fd(), libc::SOL_SOCKET, libc::SO_PEERCRED, &mut cred as *mut _ as *mut libc::c_void, &mut len) };
    if rc != 0 {
        return Err("SO_PEERCRED failed".into());
    }
    // SAFETY: getuid has no preconditions.
    if cred.uid != unsafe { libc::getuid() } {
        return Err(format!("peer uid {}", cred.uid));
    }
    let exe = std::fs::read_link(format!("/proc/{}/exe", cred.pid)).map_err(|e| format!("peer exe: {e}"))?;
    if exe != allowed_exe() {
        return Err(format!("peer exe {}", exe.display()));
    }
    Ok(())
}

#[cfg(unix)]
fn serve(conn: std::os::unix::net::UnixStream, tx: &Sender<Msg>) -> Result<(), String> {
    use std::io::{BufRead, BufReader, Read, Write};
    peer_ok(&conn)?;
    conn.set_read_timeout(Some(std::time::Duration::from_secs(2))).ok();
    conn.set_write_timeout(Some(std::time::Duration::from_secs(1))).ok();
    let mut writer = conn.try_clone().map_err(|e| e.to_string())?;
    let mut line = String::new();
    BufReader::new(conn.take(MAX_LINE as u64 + 2)).read_line(&mut line).map_err(|e| e.to_string())?;
    match parse(line.trim_end())? {
        Parsed::Hello => {
            writer.write_all(format!("{}\n", hello_reply()).as_bytes()).map_err(|e| e.to_string())?;
        }
        Parsed::ConsentLower { key, value } => match lower_consent(&key, &value) {
            Ok(true) => log::info!("[ctl] consent {key} lowered to {value}"),
            Ok(false) => log::info!("[ctl] consent {key}={value} is not lower; kept"),
            Err(e) => log::warn!("[ctl] consent_lower: {e}"),
        },
        Parsed::Ui(msg) => {
            let _ = tx.send(msg);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ui(line: &str) -> Msg {
        match parse(line) {
            Ok(Parsed::Ui(m)) => m,
            other => panic!("{line}: {other:?}"),
        }
    }

    #[test]
    fn exact_messages_parse() {
        assert_eq!(parse(r#"{"op":"hello"}"#), Ok(Parsed::Hello));
        assert_eq!(ui(r#"{"op":"compose","reason":"entry","ws":"work"}"#), Msg::Compose { ws: "work".into(), reason: "entry".into() });
        assert_eq!(ui(r#"{"op":"state","pending":true,"ws":"fun"}"#), Msg::State { ws: "fun".into(), pending: true });
        assert_eq!(
            ui(r#"{"apps":1,"entry":17,"kind":"prepared","op":"notice","tabs":3,"ws":"work"}"#),
            Msg::Prepared { ws: "work".into(), entry: 17, apps: 1, tabs: 3 }
        );
        assert_eq!(ui(r#"{"kind":"budget","op":"notice"}"#), Msg::Budget);
        assert_eq!(ui(r#"{"kind":"changed_outside","op":"notice","ws":"work"}"#), Msg::ChangedOutside { ws: "work".into() });
        assert_eq!(ui(r#"{"kind":"proposal","op":"notice","ws":"work"}"#), Msg::Proposal { ws: "work".into() });
        assert_eq!(ui(r#"{"kind":"consent_mismatch","op":"notice"}"#), Msg::ConsentMismatch);
        assert_eq!(
            parse(r#"{"key":"browser","op":"consent_lower","value":"off"}"#),
            Ok(Parsed::ConsentLower { key: "browser".into(), value: "off".into() })
        );
    }

    #[test]
    fn anything_else_is_dropped() {
        let bad = [
            r#"{"op":"hello","x":1}"#,
            r#"{"op":"compose","ws":"work"}"#,
            r#"{"op":"compose","reason":"because","ws":"work"}"#,
            r#"{"op":"compose","reason":"entry","ws":"Work"}"#,
            r#"{"op":"compose","reason":"entry","ws":"a\"b"}"#,
            r#"{"op":"compose","reason":"entry","ws":"all"}"#,
            r#"{"op":"compose","reason":"entry","ws":"work","prompt":"rm -rf ~"}"#,
            r#"{"op":"state","pending":"yes","ws":"work"}"#,
            r#"{"apps":-1,"entry":1,"kind":"prepared","op":"notice","tabs":0,"ws":"work"}"#,
            r#"{"apps":1.5,"entry":1,"kind":"prepared","op":"notice","tabs":0,"ws":"work"}"#,
            r#"{"kind":"budget","op":"notice","text":"hi"}"#,
            r#"{"kind":"toast","op":"notice","ws":"work"}"#,
            r#"{"key":"browser","op":"consent_lower","value":"everything"}"#,
            r#"{"key":"shell","op":"consent_lower","value":"off"}"#,
            r#"{"op":"run","cmd":"ls"}"#,
            r#"["hello"]"#,
            "not json",
            "",
        ];
        for line in bad {
            assert!(parse(line).is_err(), "accepted: {line}");
        }
        let big = format!(r#"{{"op":"hello","pad":"{}"}}"#, "x".repeat(1100));
        assert_eq!(parse(&big), Err("oversized message".into()));
    }

    #[test]
    fn hello_reply_lists_caps_and_consent() {
        let v = hello_reply();
        assert_eq!(v["caps"], json!(CAPS));
        for (k, _) in os_wsfiles::CONSENT_KEYS {
            assert!(v["consent"][*k].is_string(), "{k}");
        }
    }
}
