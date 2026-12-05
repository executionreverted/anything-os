//! Shell control socket client (docs/workspaces.md section 7.2) and the test sink of section 16.2.
//! Every message carries only enums, validated names and integers, never prompt text, briefs, URLs or
//! paths. os-ws never writes to the shell inbox.

use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::time::Duration;

use crate::paths::Paths;
use crate::state::Consent;
use crate::util;

pub const REASONS: &[&str] = &["entry", "refresh", "definition_changed", "user_request", "background"];

fn send_raw(paths: &Paths, msg: &Value, want_reply: bool) -> Result<Option<Value>, String> {
    let line = msg.to_string();
    if line.len() > 1024 {
        return Err("ctl message too large".into());
    }
    let mut s = UnixStream::connect(&paths.ctl).map_err(|e| format!("shell control socket: {e}"))?;
    s.set_write_timeout(Some(Duration::from_secs(1))).ok();
    s.set_read_timeout(Some(Duration::from_secs(2))).ok();
    s.write_all(format!("{line}\n").as_bytes()).map_err(|e| e.to_string())?;
    if !want_reply {
        // Stay until the shell has taken the message: it checks the sender's /proc/<pid>/exe after
        // accepting, and a sender already gone is dropped ("peer exe: No such file"), which lost the
        // `state pending:false` of mark-composed. The shell closes the connection after one line.
        let _ = s.shutdown(std::net::Shutdown::Write);
        let _ = std::io::Read::read_to_end(&mut s, &mut Vec::new());
        return Ok(None);
    }
    let mut r = BufReader::new(s);
    let mut reply = String::new();
    r.read_line(&mut reply).map_err(|e| e.to_string())?;
    serde_json::from_str(reply.trim()).map(Some).map_err(|_| "invalid ctl reply".into())
}

/// Best effort; returns false when the shell is not reachable.
pub fn send(paths: &Paths, msg: Value) -> bool {
    send_raw(paths, &msg, false).is_ok()
}

pub struct Hello {
    pub caps: Vec<String>,
    pub consent: Option<Consent>,
}

pub fn hello(paths: &Paths) -> Option<Hello> {
    let v = send_raw(paths, &json!({ "op": "hello" }), true).ok()??;
    let caps = v
        .get("caps")?
        .as_array()?
        .iter()
        .filter_map(|c| c.as_str())
        .filter(|c| c.len() <= 32 && c.bytes().all(|b| b.is_ascii_lowercase() || b == b'_'))
        .map(String::from)
        .collect();
    let consent = v.get("consent").and_then(Consent::from_json);
    Some(Hello { caps, consent })
}

pub fn notice(paths: &Paths, kind: &str, ws: Option<&str>) -> bool {
    let mut m = json!({ "op": "notice", "kind": kind });
    if let Some(w) = ws {
        m["ws"] = json!(w);
    }
    send(paths, m)
}

// ---------------------------------------------------------------------------------------------------
// Test sink: `os-ws test-ctl-sink SOCK [--caps a,b] [--consent k=v,...] [--log FILE] [--inbox FILE]
//            [--mark STOP_REASON]`
// Stands in for os-shell in tests: records every message, answers hello, and for each compose does
// what the shell does at dequeue: runs `os-ws prompt compose` and appends the prompt to a TEST inbox
// file (never the real inbox). With --mark it also simulates the turn end (`mark-composed`).

pub fn sink(args: &[String]) -> i32 {
    let Some(sock) = args.first() else {
        eprintln!("usage: os-ws test-ctl-sink SOCK [--caps a,b] [--consent k=v,...] [--log FILE] [--inbox FILE] [--mark STOP]");
        return 2;
    };
    let mut caps: Vec<String> = Vec::new();
    let mut consent = json!({ "enabled": "on", "background": "off", "browser": "off", "learning": "off" });
    let (mut log, mut inbox, mut mark) = (None, None, None);
    let mut it = args[1..].iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--caps" => caps = it.next().map(|c| c.split(',').filter(|x| !x.is_empty()).map(String::from).collect()).unwrap_or_default(),
            "--consent" => {
                for kv in it.next().map(|s| s.as_str()).unwrap_or("").split(',') {
                    if let Some((k, v)) = kv.split_once('=') {
                        consent[k] = json!(v);
                    }
                }
            }
            "--log" => log = it.next().cloned(),
            "--inbox" => inbox = it.next().cloned(),
            "--mark" => mark = it.next().cloned(),
            _ => {
                eprintln!("unknown option {a}");
                return 2;
            }
        }
    }
    let _ = std::fs::remove_file(sock);
    let listener = match UnixListener::bind(sock) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("bind {sock}: {e}");
            return 1;
        }
    };
    let exe = std::env::current_exe().unwrap_or_else(|_| crate::paths::installed_exe().into());
    let append = |file: &Option<String>, text: &str| {
        if let Some(f) = file {
            if let Ok(mut fh) = std::fs::OpenOptions::new().create(true).append(true).open(f) {
                let _ = fh.write_all(text.as_bytes());
            }
        }
    };
    for conn in listener.incoming() {
        let Ok(conn) = conn else { continue };
        conn.set_read_timeout(Some(Duration::from_secs(2))).ok();
        let mut w = match conn.try_clone() {
            Ok(w) => w,
            Err(_) => continue,
        };
        let reader = BufReader::new(conn);
        for line in reader.lines() {
            let Ok(line) = line else { break };
            if line.len() > 1024 {
                append(&log, &format!("{} DROPPED oversized message\n", util::fmt_time(&util::now())));
                continue;
            }
            append(&log, &format!("{} {line}\n", util::fmt_time(&util::now())));
            let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };
            match v["op"].as_str() {
                Some("hello") => {
                    let reply = json!({ "caps": caps, "consent": consent });
                    let _ = w.write_all(format!("{reply}\n").as_bytes());
                }
                Some("compose") => {
                    let ws = v["ws"].as_str().unwrap_or("");
                    let reason = v["reason"].as_str().unwrap_or("");
                    if !crate::defs::name_ok(ws) || !REASONS.contains(&reason) {
                        continue;
                    }
                    let out = std::process::Command::new(&exe)
                        .args(["prompt", "compose", ws, "--reason", reason])
                        .stdin(std::process::Stdio::null())
                        .output();
                    let (code, text) = match out {
                        Ok(o) => (o.status.code().unwrap_or(-1), String::from_utf8_lossy(&o.stdout).into_owned()),
                        Err(e) => (-1, format!("(failed: {e})")),
                    };
                    append(&inbox, &format!("### compose {ws} {reason} exit={code}\n{text}\n"));
                    if code == 0 {
                        if let Some(stop) = &mark {
                            let _ = std::process::Command::new(&exe)
                                .args(["mark-composed", ws, "--by-shell", "--stop", stop])
                                .stdin(std::process::Stdio::null())
                                .output();
                        }
                    }
                }
                _ => {}
            }
        }
    }
    0
}
