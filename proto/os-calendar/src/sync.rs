//! One sync of every account, as the user timer runs it (`os-calendar-sync`), and the way the shell,
//! Settings and the agent's tools ask for one ([`request`]).
//!
//! Per account: `vdirsyncer discover <account>` the first time and then once a day (it finds calendars
//! made on the server; the local folders are created without asking), `vdirsyncer sync <account>` and
//! `vdirsyncer metasync <account>` (names and colours).
//!
//! Conflicts: the server wins (`conflict_resolution = "a wins"`), but a local change is never dropped
//! without a trace. After each good sync the helper records a fingerprint of every local event file (a
//! manifest). Before the next sync it copies the files that changed since then; after it, a copied file
//! that the sync replaced or removed is kept under `~/.local/share/os/calendar/conflicts/<account>/` and
//! listed in the status, which Settings shows.
use crate::account::Config;
use crate::status::{AccountStatus, Conflict, Status};
use crate::vdir::DELETED_MARK;
use crate::{now_secs, write_atomic, Paths};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// The user unit that runs one sync.
pub const UNIT: &str = "os-calendar-sync.service";
/// The timer that runs it every 10 minutes.
pub const TIMER: &str = "os-calendar-sync.timer";
/// Collections are discovered again after this long.
const DISCOVER_EVERY_S: u64 = 86_400;
/// One vdirsyncer run may take this long.
const RUN_TIMEOUT: Duration = Duration::from_secs(600);
/// The log is cut back to its newer half past this size.
const LOG_MAX: u64 = 256 * 1024;
/// Rounds one helper run does at most when more syncs are asked for while it runs.
const MAX_ROUNDS: usize = 3;

fn requested_mark(p: &Paths) -> PathBuf {
    p.state().join("sync-requested")
}

/// Asks for a sync soon: marks the request (a sync already running does one more round) and starts the
/// user unit without waiting. Nothing happens when no account is connected.
pub fn request(p: &Paths) {
    if Config::load(p).accounts.is_empty() {
        return;
    }
    let _ = write_atomic(&requested_mark(p), now_secs().to_string().as_bytes());
    if let Ok(mut child) = Command::new("systemctl").args(["--user", "start", "--no-block", UNIT]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() {
        std::thread::spawn(move || child.wait());
    }
}

/// Turns the timer on (an account was connected) or off (the last one was removed).
pub fn enable_timer(on: bool) -> Result<(), String> {
    let args: &[&str] = if on { &["--user", "enable", "--now", TIMER] } else { &["--user", "disable", "--now", TIMER] };
    let out = Command::new("systemctl").args(args).stdin(Stdio::null()).output().map_err(|e| format!("systemctl: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

/// FNV-1a: a fingerprint that stays the same across builds (the manifest outlives the program).
fn fingerprint(bytes: &[u8]) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in bytes {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("{h:016x}-{}", bytes.len())
}

/// Every event file of an account by its path under the account folder ("work/abc.ics").
fn files_of(p: &Paths, account: &str) -> BTreeMap<String, PathBuf> {
    let root = p.account_dir(account);
    let mut out = BTreeMap::new();
    for coll in std::fs::read_dir(&root).into_iter().flatten().flatten() {
        if !coll.path().is_dir() {
            continue;
        }
        for f in std::fs::read_dir(coll.path()).into_iter().flatten().flatten() {
            let path = f.path();
            if path.extension().is_some_and(|e| e == "ics") && path.is_file() {
                if let Ok(rel) = path.strip_prefix(&root) {
                    out.insert(rel.to_string_lossy().into_owned(), path);
                }
            }
        }
    }
    out
}

fn manifest_path(p: &Paths, account: &str) -> PathBuf {
    p.state().join(format!("{account}.manifest.json"))
}

fn load_manifest(p: &Paths, account: &str) -> Option<BTreeMap<String, String>> {
    let v: Value = serde_json::from_str(&std::fs::read_to_string(manifest_path(p, account)).ok()?).ok()?;
    Some(v.as_object()?.iter().filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string()))).collect())
}

fn save_manifest(p: &Paths, account: &str) {
    let m: serde_json::Map<String, Value> = files_of(p, account).into_iter().filter_map(|(rel, path)| Some((rel, json!(fingerprint(&std::fs::read(path).ok()?))))).collect();
    let _ = write_atomic(&manifest_path(p, account), Value::Object(m).to_string().as_bytes());
}

/// The local files changed since the last good sync, with their text now. With no manifest yet (the
/// first sync), nothing local is a change.
fn local_changes(p: &Paths, account: &str) -> Vec<(String, Vec<u8>)> {
    let Some(manifest) = load_manifest(p, account) else { return Vec::new() };
    files_of(p, account)
        .into_iter()
        .filter_map(|(rel, path)| {
            let bytes = std::fs::read(&path).ok()?;
            (manifest.get(&rel) != Some(&fingerprint(&bytes))).then_some((rel, bytes))
        })
        .collect()
}

/// Keeps the local versions the sync replaced or removed; returns them as conflicts.
fn keep_overridden(p: &Paths, account: &str, before: Vec<(String, Vec<u8>)>, now: u64) -> Vec<Conflict> {
    let mut out = Vec::new();
    let stamp = chrono::DateTime::from_timestamp(now as i64, 0).map(|t| t.format("%Y%m%dT%H%M%S").to_string()).unwrap_or_default();
    for (rel, bytes) in before {
        let path = p.account_dir(account).join(&rel);
        if std::fs::read(&path).is_ok_and(|now| now == bytes) {
            continue;
        }
        let kept = p.conflicts().join(account).join(format!("{stamp}-{}", rel.replace('/', "-")));
        if write_atomic(&kept, &bytes).is_err() {
            continue;
        }
        let text = String::from_utf8_lossy(&bytes);
        let uid = crate::ics::uids(&text).into_iter().next().unwrap_or_default();
        let title = crate::ics::summary(&text, &uid).map(|s| s.0).unwrap_or_default();
        let calendar = format!("{account}/{}", rel.split('/').next().unwrap_or(""));
        out.push(Conflict { account: account.to_string(), calendar, uid, title, kept: kept.to_string_lossy().into_owned(), at: now });
    }
    out
}

/// What a vdirsyncer run printed and whether it succeeded.
struct Run {
    ok: bool,
    output: String,
}

/// Runs vdirsyncer with our config; `answer_yes` answers its questions (discover asks before it makes a
/// local folder for a calendar found on the server).
fn vdirsyncer(bin: &str, p: &Paths, args: &[&str], answer_yes: bool) -> Run {
    let out_path = p.state().join(format!("run-{}.out", std::process::id()));
    let Ok(out) = std::fs::File::create(&out_path) else { return Run { ok: false, output: "could not write the sync's output".into() } };
    let Ok(err) = out.try_clone() else { return Run { ok: false, output: "could not write the sync's output".into() } };
    let conf = p.vdirsyncer_conf();
    let mut cmd = Command::new(bin);
    cmd.arg("-c").arg(&conf).args(args).stdin(if answer_yes { Stdio::piped() } else { Stdio::null() }).stdout(out).stderr(err);
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            let _ = std::fs::remove_file(&out_path);
            let output = if e.kind() == std::io::ErrorKind::NotFound { "vdirsyncer is not installed".to_string() } else { format!("vdirsyncer: {e}") };
            return Run { ok: false, output };
        }
    };
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all("y\n".repeat(200).as_bytes());
    }
    let started = Instant::now();
    let ok = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status.success(),
            Ok(None) if started.elapsed() < RUN_TIMEOUT => std::thread::sleep(Duration::from_millis(100)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break false;
            }
        }
    };
    let output = std::fs::read_to_string(&out_path).unwrap_or_default();
    let _ = std::fs::remove_file(&out_path);
    Run { ok, output }
}

/// The error lines of a run, said for the user.
pub fn explain(output: &str) -> String {
    let lower = output.to_ascii_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| lower.contains(w));
    if has(&["vdirsyncer is not installed"]) {
        return "vdirsyncer is not installed".into();
    }
    if has(&["no password is stored"]) {
        return "The password is missing. Connect the account again.".into();
    }
    if has(&["failed to execute command"]) {
        return "The password could not be fetched (os-calendar-sync is missing).".into();
    }
    if has(&["401", "unauthorized"]) {
        return "The server refused the username or password.".into();
    }
    if has(&["403", "forbidden"]) {
        return "The server did not allow this (403).".into();
    }
    if has(&["404", "not found"]) && !has(&["collection"]) {
        return "The server address was not found (404).".into();
    }
    if has(&["cannot connect", "clientconnectorerror", "name or service not known", "temporary failure in name resolution", "timed out", "timeouterror", "network is unreachable", "connection refused"]) {
        return "Could not reach the server.".into();
    }
    if has(&["ssl", "certificate"]) {
        return "The server's certificate was not accepted.".into();
    }
    let last = output.lines().rev().find(|l| l.starts_with("error:") || l.starts_with("critical:")).or_else(|| output.lines().rev().find(|l| !l.trim().is_empty())).unwrap_or("The sync failed.");
    let line = last.trim_start_matches("error:").trim_start_matches("critical:").trim();
    line.chars().take(240).collect()
}

/// Appends to the log (cut back when it grows), each line stamped. Never given a password: vdirsyncer
/// fetches it itself, and its output at the default verbosity does not hold it.
fn log(p: &Paths, text: &str) {
    let path = p.log();
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > LOG_MAX) {
        if let Ok(old) = std::fs::read(&path) {
            let keep = &old[old.len() - (LOG_MAX as usize / 2)..];
            let start = keep.iter().position(|b| *b == b'\n').map_or(0, |i| i + 1);
            let _ = std::fs::write(&path, &keep[start..]);
        }
    }
    let stamp = chrono::Local::now().format("%Y-%m-%d %H:%M:%S");
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        for line in text.lines().filter(|l| !l.trim().is_empty()) {
            let _ = writeln!(f, "{stamp} {line}");
        }
    }
}

/// The calendars whose last event was deleted here ([`DELETED_MARK`] in an otherwise empty folder): they
/// sync with --force-delete, so the server's copy empties too. A mark in a folder that has events again
/// is stale and goes.
fn emptied_here(p: &Paths, account: &str) -> Vec<String> {
    let mut out = Vec::new();
    for coll in std::fs::read_dir(p.account_dir(account)).into_iter().flatten().flatten() {
        let mark = coll.path().join(DELETED_MARK);
        if !mark.exists() {
            continue;
        }
        let has_events = std::fs::read_dir(coll.path()).into_iter().flatten().flatten().any(|f| f.path().extension().is_some_and(|e| e == "ics"));
        if has_events {
            let _ = std::fs::remove_file(&mark);
        } else {
            out.push(coll.file_name().to_string_lossy().into_owned());
        }
    }
    out
}

/// Syncs one account; its status after.
fn sync_account(bin: &str, p: &Paths, id: &str, mut st: AccountStatus, conflicts: &mut Vec<Conflict>) -> AccountStatus {
    let now = now_secs();
    st.last_try = Some(now);
    let before = local_changes(p, id);
    let mut out = String::new();
    let mut fail: Option<String> = None;
    let discover_due = st.discovered.is_none_or(|d| now.saturating_sub(d) > DISCOVER_EVERY_S) || !p.account_dir(id).exists();
    if discover_due {
        let r = vdirsyncer(bin, p, &["discover", id], true);
        out.push_str(&r.output);
        if r.ok {
            st.discovered = Some(now);
        } else {
            fail = Some(explain(&r.output));
        }
    }
    if fail.is_none() {
        for coll in emptied_here(p, id) {
            let r = vdirsyncer(bin, p, &["sync", "--force-delete", &format!("{id}/{coll}")], false);
            out.push_str(&r.output);
            if r.ok {
                let _ = std::fs::remove_file(p.account_dir(id).join(&coll).join(DELETED_MARK));
            }
        }
        let mut r = vdirsyncer(bin, p, &["sync", id], false);
        if !r.ok && r.output.contains("discover") {
            // A calendar appeared or went since the last discovery.
            let d = vdirsyncer(bin, p, &["discover", id], true);
            out.push_str(&d.output);
            if d.ok {
                st.discovered = Some(now);
                r = vdirsyncer(bin, p, &["sync", id], false);
            }
        }
        out.push_str(&r.output);
        if r.ok {
            let m = vdirsyncer(bin, p, &["metasync", id], false);
            out.push_str(&m.output);
        } else {
            fail = Some(explain(&r.output));
        }
    }
    log(p, &format!("[{id}]\n{out}"));
    conflicts.extend(keep_overridden(p, id, before, now));
    match fail {
        None => {
            st.last_ok = Some(now);
            st.error = None;
            save_manifest(p, id);
        }
        // The manifest stays as it was: changes not yet on the server stay protected.
        Some(e) => {
            log(p, &format!("[{id}] failed: {e}"));
            st.error = Some(e);
        }
    }
    st
}

/// One run of the helper: every account, again while more syncs were asked for meanwhile (at most
/// [`MAX_ROUNDS`]). Another run holding the lock means this one has nothing to do: that run sees the
/// request mark and goes round once more.
pub fn run(p: &Paths, bin: &str) -> Result<Status, String> {
    std::fs::create_dir_all(p.state()).map_err(|e| e.to_string())?;
    let lock = std::fs::File::create(p.state().join("sync.lock")).map_err(|e| e.to_string())?;
    if lock.try_lock().is_err() {
        return Ok(Status::load(p));
    }
    let cfg = Config::load(p);
    // The configs follow accounts.json (a newer build may write them differently).
    let conf = crate::account::vdirsyncer_conf(p, &cfg, &crate::helper());
    if std::fs::read_to_string(p.vdirsyncer_conf()).ok().as_deref() != Some(conf.as_str()) {
        write_atomic(&p.vdirsyncer_conf(), conf.as_bytes())?;
    }
    let mut status = Status::load(p);
    status.accounts.retain(|id, _| cfg.account(id).is_some());
    for round in 0..MAX_ROUNDS {
        let started = std::time::SystemTime::now();
        status.running = true;
        status.save(p)?;
        for a in &cfg.accounts {
            let st = status.accounts.remove(&a.id).unwrap_or_default();
            let st = sync_account(bin, p, &a.id, st, &mut status.conflicts);
            status.accounts.insert(a.id.clone(), st);
        }
        status.running = false;
        status.at = Some(now_secs());
        status.save(p)?;
        let again = std::fs::metadata(requested_mark(p)).and_then(|m| m.modified()).is_ok_and(|t| t > started);
        if !again || round + 1 == MAX_ROUNDS {
            break;
        }
    }
    drop(lock);
    Ok(status)
}

/// The vdirsyncer to run: `$OS_CALENDAR_VDIRSYNCER` (tests), else the one on PATH.
pub fn vdirsyncer_bin() -> String {
    std::env::var("OS_CALENDAR_VDIRSYNCER").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "vdirsyncer".into())
}

/// Whether `path` is inside the synced calendars (the shell's khal reader skips them: they are read once).
pub fn is_synced_dir(p: &Paths, path: &Path) -> bool {
    path.starts_with(p.calendars())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_in_words() {
        assert_eq!(explain("error: Unknown error occured for icloud/home: 401, message='Unauthorized'"), "The server refused the username or password.");
        assert_eq!(explain("error: Cannot connect to host caldav.example.org:443"), "Could not reach the server.");
        assert_eq!(explain("critical: no password is stored for x"), "The password is missing. Connect the account again.");
        assert_eq!(explain("Syncing a/b\nerror: a/b: something odd\n"), "a/b: something odd");
        assert_eq!(explain("vdirsyncer is not installed"), "vdirsyncer is not installed");
        assert!(explain("critical: Failed to execute command: /usr/lib/os/bin/os-calendar-sync password a\ncritical: [Errno 2] No such file").contains("could not be fetched"));
    }

    #[test]
    fn fingerprints_are_stable() {
        assert_eq!(fingerprint(b"BEGIN:VCALENDAR"), fingerprint(b"BEGIN:VCALENDAR"));
        assert_ne!(fingerprint(b"a"), fingerprint(b"b"));
        assert_eq!(fingerprint(b""), "cbf29ce484222325-0");
    }

    #[test]
    fn overridden_local_changes_are_kept() {
        let (home, p) = crate::vdir::tests::home("keep");
        let work = p.account_dir("acct").join("work");
        std::fs::write(work.join("a.ics"), "BEGIN:VEVENT\nUID:a\nDTSTART;VALUE=DATE:20261210\nSUMMARY:Synced\nEND:VEVENT\n").unwrap();
        std::fs::write(work.join("b.ics"), "BEGIN:VEVENT\nUID:b\nDTSTART;VALUE=DATE:20261211\nSUMMARY:Untouched\nEND:VEVENT\n").unwrap();
        assert!(local_changes(&p, "acct").is_empty(), "no manifest yet: nothing counts as a local change");
        save_manifest(&p, "acct");
        std::fs::write(work.join("a.ics"), "BEGIN:VEVENT\nUID:a\nDTSTART;VALUE=DATE:20261210\nSUMMARY:Local edit\nEND:VEVENT\n").unwrap();
        std::fs::write(work.join("c.ics"), "BEGIN:VEVENT\nUID:c\nDTSTART;VALUE=DATE:20261212\nSUMMARY:New here\nEND:VEVENT\n").unwrap();
        let before = local_changes(&p, "acct");
        assert_eq!(before.iter().map(|(r, _)| r.as_str()).collect::<Vec<_>>(), vec!["work/a.ics", "work/c.ics"]);
        // The sync: the server's version of a replaces the local edit; c went up as it was.
        std::fs::write(work.join("a.ics"), "BEGIN:VEVENT\nUID:a\nDTSTART;VALUE=DATE:20261210\nSUMMARY:Server edit\nEND:VEVENT\n").unwrap();
        let kept = keep_overridden(&p, "acct", before, 1_765_000_000);
        assert_eq!(kept.len(), 1);
        assert_eq!((kept[0].uid.as_str(), kept[0].title.as_str(), kept[0].calendar.as_str()), ("a", "Local edit", "acct/work"));
        assert!(std::fs::read_to_string(&kept[0].kept).unwrap().contains("Local edit"));
        assert!(kept[0].kept.contains("/conflicts/acct/"));
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn deletion_marks() {
        let (home, p) = crate::vdir::tests::home("marks");
        let work = p.account_dir("acct").join("work");
        std::fs::write(work.join(DELETED_MARK), "").unwrap();
        assert_eq!(emptied_here(&p, "acct"), vec!["work".to_string()]);
        std::fs::write(work.join("x.ics"), "BEGIN:VEVENT\nEND:VEVENT\n").unwrap();
        assert!(emptied_here(&p, "acct").is_empty());
        assert!(!work.join(DELETED_MARK).exists(), "a stale mark goes");
        std::fs::remove_dir_all(&home).unwrap();
    }

    /// A real vdirsyncer between two folders (the "server" is a folder too): set OS_CALENDAR_VDIRSYNCER
    /// to run it; skipped otherwise.
    #[test]
    fn file_pair_with_vdirsyncer() {
        let Ok(bin) = std::env::var("OS_CALENDAR_VDIRSYNCER") else {
            eprintln!("skipped: OS_CALENDAR_VDIRSYNCER is not set");
            return;
        };
        let home = std::env::temp_dir().join(format!("os-calendar-vds-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let p = Paths::new(&home);
        let server = home.join("server");
        std::fs::create_dir_all(server.join("work")).unwrap();
        std::fs::write(server.join("work/displayname"), "Work").unwrap();
        std::fs::write(server.join("work/r1.ics"), "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:x\r\nBEGIN:VEVENT\r\nUID:r1\r\nDTSTAMP:20261201T000000Z\r\nDTSTART:20261210T090000Z\r\nSUMMARY:Remote one\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n").unwrap();
        let cfg = Config {
            accounts: vec![crate::account::Account {
                id: "acct".into(),
                provider: crate::account::Provider::CalDav,
                url: format!("file://{}/", server.display()),
                username: String::new(),
                secret: crate::account::SecretStore::File,
            }],
            default: None,
            hidden: vec![],
        };
        cfg.save(&p).unwrap();
        // First sync: discover makes the local folder, the event comes down, the name too.
        let st = run(&p, &bin).unwrap();
        assert_eq!(st.accounts["acct"].error, None, "{}", std::fs::read_to_string(p.log()).unwrap_or_default());
        let cals = crate::vdir::calendars(&p);
        assert_eq!(cals.iter().map(|c| (c.id.as_str(), c.name.as_str())).collect::<Vec<_>>(), vec![("acct/work", "Work")]);
        let d = |m, day| chrono::NaiveDate::from_ymd_opt(2026, m, day).unwrap();
        assert_eq!(crate::vdir::events(&p, d(12, 1), d(12, 31)).len(), 1);

        // A local add goes up.
        let ev = crate::ics::NewEvent { title: "Local add".into(), start: crate::Time::Day(d(12, 20)), end: None, place: String::new(), notes: String::new() };
        let (_, uid) = crate::vdir::add(&p, None, &ev, d(12, 6).and_hms_opt(12, 0, 0).unwrap()).unwrap();
        run(&p, &bin).unwrap();
        let on_server = std::fs::read_dir(server.join("work")).unwrap().flatten().filter(|f| std::fs::read_to_string(f.path()).is_ok_and(|t| t.contains(&uid))).count();
        assert_eq!(on_server, 1);

        // Both sides change r1: the server wins and the local edit is kept.
        let r1 = p.account_dir("acct").join("work/r1.ics");
        std::fs::write(&r1, std::fs::read_to_string(&r1).unwrap().replace("Remote one", "Local edit")).unwrap();
        let s1 = server.join("work/r1.ics");
        std::fs::write(&s1, std::fs::read_to_string(&s1).unwrap().replace("Remote one", "Server edit")).unwrap();
        let st = run(&p, &bin).unwrap();
        assert!(std::fs::read_to_string(&r1).unwrap().contains("Server edit"));
        let c = st.conflicts.last().expect("a conflict is reported");
        assert_eq!((c.uid.as_str(), c.title.as_str()), ("r1", "Local edit"));
        assert!(std::fs::read_to_string(&c.kept).unwrap().contains("Local edit"));

        // Deleting every event here empties the server's calendar too.
        crate::vdir::delete(&p, &uid).unwrap();
        crate::vdir::delete(&p, "r1").unwrap();
        let st = run(&p, &bin).unwrap();
        assert_eq!(st.accounts["acct"].error, None, "{}", std::fs::read_to_string(p.log()).unwrap_or_default());
        let left = std::fs::read_dir(server.join("work")).unwrap().flatten().filter(|f| f.path().extension().is_some_and(|e| e == "ics")).count();
        assert_eq!(left, 0);
        assert!(!p.account_dir("acct").join("work").join(DELETED_MARK).exists());
        assert!(!std::fs::read_to_string(p.log()).unwrap().is_empty());
        std::fs::remove_dir_all(&home).unwrap();
    }
}
