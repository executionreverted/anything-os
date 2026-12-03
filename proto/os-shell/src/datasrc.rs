//! Data-bound tiles: the agent sets up a tile once with a `source`; the OS keeps it fresh without the agent.
//!   source: {"url": "https://...", "every": 600, "headers": {"X-Key": "${MY_KEY}"}}
//!        or {"command": "os-health", "every": 60}
//!        or {"media": true, "player": "spotify"}     (the now-playing state of an MPRIS player)
//!        or {"file": "~/notes/x.md", "every": 30}    (a text file under ~ as {text, lines, tail, count},
//!           a .json file as itself; no hidden folders but ~/.config/os/, see os_genui::ops::home_file)
//!        or {"clipboard": true}                      (the clipboard's text: {text, lines})
//!        or {"windows": true}                        (open windows: {windows: [{class, title, workspace}],
//!           count, active})
//! Spec strings bind to the fetched JSON with {{path|filter}} (e.g. {{current.temperature_2m|round}},
//! {{hourly|pluck:temp|take:24}}); a string that is exactly "{{path}}" becomes the raw value.
//! ${NAME} in urls, headers and commands is filled from the environment (secrets.env), never stored.
//!
//! Refresh intervals (`every`, seconds): urls 30..86400 (default 600); local sources (command, media)
//! 1..86400 (defaults 600 and 1). A source faster than [`SLOW`] polls only while its tile is on
//! screen and the desktop is not covered by windows, so a hidden media tile costs nothing. Runs
//! never overlap, and a command is killed after [`COMMAND_TIMEOUT`] (or its interval, if longer).
use crate::media;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant};

/// Sources at least this slow keep polling while hidden (they are cheap and should not go stale).
pub const SLOW: Duration = Duration::from_secs(30);
const COMMAND_TIMEOUT: Duration = Duration::from_secs(10);

pub struct SourceState {
    pub data: Option<Value>,
    pub last_ok: Option<Instant>,
    pub error: Option<String>,
    next_at: Instant,
    in_flight: bool,
    signature: String,
}

pub struct Sources {
    pub states: HashMap<String, SourceState>,
    tx: Sender<(String, Result<Value, String>)>,
    rx: Receiver<(String, Result<Value, String>)>,
}

fn expand_env(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(start) = rest.find("${") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        match after.find('}') {
            Some(end) => {
                out.push_str(&std::env::var(&after[..end]).unwrap_or_default());
                rest = &after[end + 1..];
            }
            None => {
                out.push_str(&rest[start..]);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

fn parse_body(body: &str) -> Value {
    serde_json::from_str(body).unwrap_or_else(|_| serde_json::json!({ "text": body.trim() }))
}

fn fetch(source: &Value) -> Result<Value, String> {
    if let Some(url) = source["url"].as_str() {
        let url = expand_env(url);
        if !(url.starts_with("https://") || url.starts_with("http://")) {
            return Err("url must be http(s)".into());
        }
        let mut req = ureq::get(&url).timeout(Duration::from_secs(15)).set("User-Agent", "llm-first-os/0.1");
        if let Some(h) = source["headers"].as_object() {
            for (k, v) in h {
                req = req.set(k, &expand_env(v.as_str().unwrap_or("")));
            }
        }
        let resp = req.call().map_err(|e| e.to_string())?;
        let body = resp.into_string().map_err(|e| e.to_string())?;
        Ok(parse_body(&body))
    } else if let Some(cmd) = source["command"].as_str() {
        let mut sh = std::process::Command::new("sh");
        sh.args(["-c", &expand_env(cmd)]);
        let out = crate::actions::run_with_timeout(sh, COMMAND_TIMEOUT.max(every(source)))?;
        Ok(parse_body(&String::from_utf8_lossy(&out)))
    } else if is_media(source) {
        media::now_playing(source["player"].as_str())
    } else if let Some(f) = source["file"].as_str() {
        read_file(f)
    } else if source["clipboard"].as_bool() == Some(true) {
        clipboard()
    } else if source["windows"].as_bool() == Some(true) {
        windows()
    } else {
        Err("source needs a url, a command, media, a file, the clipboard or the windows".into())
    }
}

/// Runs a local program (argv) for a source, with a short timeout.
fn local(argv: &[&str]) -> Result<Vec<u8>, String> {
    let mut cmd = std::process::Command::new(argv[0]);
    crate::childenv::for_app(&mut cmd).args(&argv[1..]);
    crate::actions::run_with_timeout(cmd, Duration::from_secs(2))
}

/// The clipboard's text as {text, lines} (at most 2000 characters, 40 lines).
fn clipboard() -> Result<Value, String> {
    let text: String = String::from_utf8_lossy(&local(&["wl-paste", "-n", "-t", "text"]).unwrap_or_default()).chars().take(2000).collect();
    let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty()).take(40).collect();
    Ok(serde_json::json!({ "text": text.trim(), "lines": lines }))
}

/// The open windows (Hyprland), and the focused one's class.
fn windows() -> Result<Value, String> {
    let clients: Value = serde_json::from_slice(&local(&["hyprctl", "clients", "-j"])?).map_err(|e| e.to_string())?;
    let active: Value = local(&["hyprctl", "activewindow", "-j"]).ok().and_then(|o| serde_json::from_slice(&o).ok()).unwrap_or(Value::Null);
    let windows: Vec<Value> = clients
        .as_array()
        .into_iter()
        .flatten()
        .filter(|c| c["mapped"].as_bool() != Some(false) && c["class"].as_str().is_some_and(|s| !s.is_empty()))
        .map(|c| serde_json::json!({ "class": c["class"], "title": c["title"], "workspace": c["workspace"]["name"] }))
        .collect();
    Ok(serde_json::json!({ "count": windows.len(), "windows": windows, "active": active["class"].as_str().unwrap_or("") }))
}

/// A small file under ~ (os_genui::ops::file_data). A file not made yet reads as empty, so a notes
/// tile works before its first line.
fn read_file(path: &str) -> Result<Value, String> {
    let rest = os_genui::ops::home_file(path)?;
    let full = crate::home_dir().join(&rest);
    let text = match std::fs::metadata(&full) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e.to_string()),
        Ok(meta) if !meta.is_file() || meta.len() > os_genui::ops::FILE_MAX => return Err("not a small file".into()),
        Ok(_) => std::fs::read_to_string(&full).map_err(|e| e.to_string())?,
    };
    Ok(os_genui::ops::file_data(&rest, &text))
}

fn is_media(source: &Value) -> bool {
    source["media"].as_bool() == Some(true)
}

/// The refresh interval: urls at least 30 s, local sources (command, media) at least 1 s.
pub fn every(source: &Value) -> Duration {
    let (min, default) = if source.get("url").is_some() {
        (30, 600)
    } else if is_media(source) {
        (1, 1)
    } else if source.get("file").is_some() {
        (5, 30)
    } else if source.get("clipboard").is_some() || source.get("windows").is_some() {
        (2, 5)
    } else {
        (1, 600)
    };
    Duration::from_secs(source["every"].as_u64().unwrap_or(default).clamp(min, 86_400))
}

/// The last good data is older than 3x the source's refresh interval (or it never arrived).
pub fn is_stale(st: &SourceState, source: &Value) -> bool {
    match st.last_ok {
        Some(t) => t.elapsed() > (every(source) * 3).max(SLOW),
        None => st.error.is_some(),
    }
}

impl Sources {
    pub fn new() -> Self {
        let (tx, rx) = channel();
        Self { states: HashMap::new(), tx, rx }
    }

    /// Schedules an immediate refetch. Returns false if the tile has no source.
    pub fn refresh_now(&mut self, id: &str) -> bool {
        match self.states.get_mut(id) {
            Some(st) => {
                st.next_at = Instant::now();
                true
            }
            None => false,
        }
    }

    /// Starts due fetches (each on its own thread) and collects finished ones. Fast sources start
    /// only when their tile is in `visible`. Returns ids whose data changed (the tile redraws).
    pub fn tick(&mut self, sources: &BTreeMap<String, Value>, visible: &HashSet<String>) -> Vec<String> {
        let now = Instant::now();
        self.states.retain(|id, _| sources.contains_key(id));
        for (id, source) in sources {
            let signature = source.to_string();
            let st = self.states.entry(id.clone()).or_insert(SourceState {
                data: None,
                last_ok: None,
                error: None,
                next_at: now,
                in_flight: false,
                signature: signature.clone(),
            });
            if st.signature != signature {
                // The agent changed the source: refetch right away.
                st.signature = signature;
                st.next_at = now;
            }
            let interval = every(source);
            if due(st, now, interval, visible.contains(id)) {
                st.in_flight = true;
                st.next_at = now + interval;
                let (tx, id, source) = (self.tx.clone(), id.clone(), source.clone());
                std::thread::spawn(move || {
                    let _ = tx.send((id, fetch(&source)));
                });
            }
        }
        let mut changed = Vec::new();
        while let Ok((id, result)) = self.rx.try_recv() {
            let Some(st) = self.states.get_mut(&id) else { continue };
            st.in_flight = false;
            match result {
                Ok(data) => {
                    if st.data.as_ref() != Some(&data) {
                        changed.push(id.clone());
                    }
                    st.data = Some(data);
                    st.last_ok = Some(Instant::now());
                    st.error = None;
                }
                Err(e) => {
                    log::warn!("[source] {id}: {e}");
                    if st.error.is_none() {
                        changed.push(id.clone());
                    }
                    st.error = Some(e);
                }
            }
        }
        changed
    }
}

/// Should a fetch start now? Never while one runs; fast sources only while their tile is visible.
fn due(st: &SourceState, now: Instant, interval: Duration, visible: bool) -> bool {
    !st.in_flight && now >= st.next_at && (visible || interval >= SLOW)
}

/// Returns the spec with {{...}} placeholders filled from `data` ("…" while there is no data yet), the
/// tile's `state` and the clock. The binding syntax and filters are os-genui's (see os_genui::bind).
pub fn bind(spec: &Value, data: Option<&Value>, state: Option<&Value>) -> Value {
    os_genui::bind::bind(spec, data, state, crate::canvas::genui_lang())
}

/// Short "time ago" label in whole minutes (5M, 2H); None under a minute. Minutes only, so the
/// desktop needs no per-second redraw to keep it true.
pub fn ago(since: Instant) -> Option<String> {
    let s = since.elapsed().as_secs();
    if s < 60 {
        None
    } else if s < 3600 {
        Some(format!("{}M", s / 60))
    } else {
        Some(format!("{}H", s / 3600))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn urls_stay_slow_local_sources_may_be_fast() {
        assert_eq!(every(&json!({ "url": "https://x", "every": 1 })), Duration::from_secs(30));
        assert_eq!(every(&json!({ "url": "https://x" })), Duration::from_secs(600));
        assert_eq!(every(&json!({ "command": "date", "every": 1 })), Duration::from_secs(1));
        assert_eq!(every(&json!({ "command": "date", "every": 0 })), Duration::from_secs(1));
        assert_eq!(every(&json!({ "command": "date" })), Duration::from_secs(600));
        assert_eq!(every(&json!({ "media": true })), Duration::from_secs(1));
        assert_eq!(every(&json!({ "media": true, "every": 5 })), Duration::from_secs(5));
        assert_eq!(every(&json!({ "command": "x", "every": 999_999 })), Duration::from_secs(86_400));
        assert_eq!(every(&json!({ "clipboard": true, "every": 1 })), Duration::from_secs(2));
        assert_eq!(every(&json!({ "windows": true })), Duration::from_secs(5));
    }

    #[test]
    fn fast_sources_poll_only_when_visible_and_never_overlap() {
        let now = Instant::now();
        let mut st = SourceState { data: None, last_ok: None, error: None, next_at: now, in_flight: false, signature: String::new() };
        let fast = Duration::from_secs(1);
        assert!(due(&st, now, fast, true));
        assert!(!due(&st, now, fast, false));
        assert!(due(&st, now, SLOW, false), "slow sources keep polling while hidden");
        st.in_flight = true;
        assert!(!due(&st, now, fast, true));
        st.in_flight = false;
        st.next_at = now + fast;
        assert!(!due(&st, now, fast, true));
    }

    #[test]
    fn a_hidden_fast_tile_does_not_spawn() {
        let mut s = Sources::new();
        let sources = BTreeMap::from([("m".to_string(), json!({ "command": "echo '{\"a\":1}'", "every": 1 }))]);
        s.tick(&sources, &HashSet::new());
        assert!(!s.states["m"].in_flight);
        s.tick(&sources, &HashSet::from(["m".to_string()]));
        assert!(s.states["m"].in_flight);
    }
}
