//! `os-bell`: rings the OS Doorbell. Harness hooks call it; it never fails the caller (it always exits
//! 0 and prints nothing on stdout, which some hooks read as a decision).
//!
//! As a hook it reads the harness's JSON from stdin (Claude Code) or from its last argument (Codex
//! `notify`); flags fill in or override what the JSON leaves out. `OS_BELL_OFF=1` silences it (the
//! shell's own agent runs with it: ACP already tells the shell).
use os_bell::{ancestry, from_json, harness_ok, send, Event, Hooked, State};
use std::io::Read;
use std::time::Duration;

const USAGE: &str = "usage: os-bell [--harness NAME] [--state start|done|blocked|error] [--title TEXT] [--detail TEXT] \
[--cwd DIR] [--session ID] [--elapsed SECS] [--via hook|term] [JSON]\n\
Reads a Claude Code hook payload on stdin, or a Codex notify payload as the last argument.";
/// A hook payload larger than this is not read further (the fields used come first anyway).
const STDIN_MAX: u64 = 256 * 1024;

#[derive(Default)]
struct Args {
    harness: Option<String>,
    state: Option<State>,
    title: Option<String>,
    detail: Option<String>,
    cwd: Option<String>,
    session: Option<String>,
    elapsed: Option<u64>,
    term: bool,
    json: Option<String>,
    verbose: bool,
}

fn parse_args(argv: impl Iterator<Item = String>) -> Result<Args, String> {
    let mut a = Args::default();
    let mut it = argv.peekable();
    while let Some(arg) = it.next() {
        let mut value = |name: &str| it.next().ok_or_else(|| format!("{name} needs a value"));
        match arg.as_str() {
            "--harness" => a.harness = Some(value("--harness")?),
            "--state" => {
                let v = value("--state")?;
                a.state = Some(State::parse(&v).ok_or_else(|| format!("unknown state {v}"))?);
            }
            "--title" => a.title = Some(value("--title")?),
            "--detail" => a.detail = Some(value("--detail")?),
            "--cwd" => a.cwd = Some(value("--cwd")?),
            "--session" => a.session = Some(value("--session")?),
            "--elapsed" => a.elapsed = value("--elapsed")?.parse().ok(),
            "--via" => a.term = value("--via")? == "term",
            "-v" | "--verbose" => a.verbose = true,
            "-h" | "--help" => return Err(String::new()),
            s if s.trim_start().starts_with('{') => a.json = Some(arg),
            s => return Err(format!("unknown argument {s}")),
        }
    }
    Ok(a)
}

/// Stdin, when it is a pipe that ends: given up after a moment so a harness that leaves it open
/// never hangs us.
fn read_stdin() -> Option<String> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = std::io::stdin().take(STDIN_MAX).read_to_end(&mut buf);
        let _ = tx.send(buf);
    });
    let buf = rx.recv_timeout(Duration::from_millis(1500)).ok()?;
    let s = String::from_utf8_lossy(&buf).into_owned();
    (!s.trim().is_empty()).then_some(s)
}

/// The event to send, or None when the payload says to stay quiet.
fn build(a: Args, stdin: Option<String>, cwd_now: Option<String>, parent: Option<u32>) -> Result<Option<Event>, String> {
    let payload = a.json.clone().or(stdin).and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok());
    let (implied, hooked) = payload.as_ref().map(from_json).unwrap_or((None, Hooked::Unknown));
    let harness = a.harness.clone().or(implied.map(String::from)).unwrap_or_else(|| "agent".into());
    if !harness_ok(&harness) {
        return Err(format!("bad harness name {harness:?}"));
    }
    let (state, title, detail, session, cwd) = match hooked {
        Hooked::Ignore if a.state.is_none() => return Ok(None),
        Hooked::Ring { state, title, detail, session, cwd } => (Some(state), title, detail, session, cwd),
        _ => (None, String::new(), String::new(), String::new(), String::new()),
    };
    let state = a.state.or(state).ok_or("no --state and no known payload")?;
    let mut ev = Event::new(&harness, state);
    ev.title = a.title.unwrap_or(title);
    ev.detail = a.detail.unwrap_or(detail);
    ev.session = a.session.unwrap_or(session);
    ev.cwd = a.cwd.filter(|c| !c.is_empty()).or((!cwd.is_empty()).then_some(cwd)).or(cwd_now).unwrap_or_default();
    ev.elapsed = a.elapsed;
    ev.via = if a.term { os_bell::Via::Term } else { os_bell::Via::Hook };
    ev.pids = parent.map(ancestry).unwrap_or_default();
    Ok(Some(ev.sanitized()))
}

fn main() {
    if std::env::var_os("OS_BELL_OFF").is_some_and(|v| !v.is_empty()) {
        return;
    }
    let args = match parse_args(std::env::args().skip(1)) {
        Ok(a) => a,
        Err(e) => {
            if !e.is_empty() {
                eprintln!("os-bell: {e}");
            }
            eprintln!("{USAGE}");
            return;
        }
    };
    let verbose = args.verbose;
    let stdin = if args.json.is_none() { read_stdin() } else { None };
    let cwd_now = std::env::current_dir().ok().map(|p| p.to_string_lossy().into_owned());
    #[cfg(unix)]
    let parent = Some(std::os::unix::process::parent_id());
    #[cfg(not(unix))]
    let parent = None;
    match build(args, stdin, cwd_now, parent) {
        Ok(Some(ev)) => {
            if let Err(e) = send(&ev) {
                if verbose {
                    eprintln!("os-bell: the shell is not listening: {e}");
                }
            }
        }
        Ok(None) => {}
        Err(e) => eprintln!("os-bell: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(v: &[&str]) -> Args {
        parse_args(v.iter().map(|s| s.to_string())).unwrap()
    }

    #[test]
    fn a_claude_hook_on_stdin_needs_no_flags() {
        let stdin = include_str!("../tests/fixtures/claude-permission-request.json").to_string();
        let ev = build(args(&["--harness", "claude"]), Some(stdin), Some("/elsewhere".into()), None).unwrap().unwrap();
        assert_eq!((ev.harness.as_str(), ev.state, ev.title.as_str(), ev.cwd.as_str(), ev.session.as_str()), ("claude", State::Blocked, "Bash", "/home/u/os", "abc123"));
    }

    #[test]
    fn a_codex_payload_comes_as_the_last_argument() {
        let json = include_str!("../tests/fixtures/codex-notify.json");
        let ev = build(args(&["--harness", "codex", json]), None, None, None).unwrap().unwrap();
        assert_eq!((ev.state, ev.cwd.as_str()), (State::Done, "/home/u/proj"));
    }

    #[test]
    fn flags_alone_ring_and_ignored_payloads_stay_quiet() {
        let ev = build(args(&["--harness", "opencode", "--state", "done", "--session", "ses_1", "--cwd", "/home/u/x"]), None, Some("/tmp".into()), None).unwrap().unwrap();
        assert_eq!((ev.state, ev.cwd.as_str(), ev.session.as_str()), (State::Done, "/home/u/x", "ses_1"));
        let idle = r#"{"session_id":"a","cwd":"/x","hook_event_name":"Notification","message":"waiting","notification_type":"idle_prompt"}"#;
        assert_eq!(build(args(&[]), Some(idle.into()), None, None), Ok(None));
        assert!(build(args(&[]), None, None, None).is_err());
        assert!(build(args(&["--harness", "Bad Name", "--state", "done"]), None, None, None).is_err());
        assert!(parse_args(["--state", "maybe"].iter().map(|s| s.to_string())).is_err());
    }
}
