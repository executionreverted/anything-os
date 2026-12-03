//! Data-bound tiles: the agent sets up a tile once with a `source`; the OS keeps it fresh without the agent.
//!   source: {"url": "https://...", "every": 600, "headers": {"X-Key": "${MY_KEY}"}}
//!        or {"command": "os-health", "every": 60}
//! Spec strings bind to the fetched JSON with {{path|filter}} (e.g. {{current.temperature_2m|round}},
//! {{hourly|pluck:temp|take:24}}); a string that is exactly "{{path}}" becomes the raw value.
//! ${NAME} in urls, headers and commands is filled from the environment (secrets.env), never stored.
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant};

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
        let out = std::process::Command::new("sh").args(["-c", &expand_env(cmd)]).output().map_err(|e| e.to_string())?;
        if !out.status.success() {
            return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
        }
        Ok(parse_body(&String::from_utf8_lossy(&out.stdout)))
    } else {
        Err("source needs a url or a command".into())
    }
}

fn every(source: &Value) -> Duration {
    Duration::from_secs(source["every"].as_u64().unwrap_or(600).clamp(30, 86_400))
}

/// The last good data is older than 3x the source's refresh interval (or it never arrived).
pub fn is_stale(st: &SourceState, source: &Value) -> bool {
    match st.last_ok {
        Some(t) => t.elapsed() > every(source) * 3,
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

    /// Starts due fetches (each on its own thread) and collects finished ones.
    /// Returns ids whose data changed (so the tile can flash "refreshed").
    pub fn tick(&mut self, sources: &BTreeMap<String, Value>) -> Vec<String> {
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
            if !st.in_flight && now >= st.next_at {
                st.in_flight = true;
                st.next_at = now + every(source);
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
                    st.error = Some(e);
                }
            }
        }
        changed
    }
}

/// Returns the spec with {{...}} placeholders filled from `data` ("…" while there is no data yet).
/// The binding syntax and filters are os-genui's (see os_genui::bind).
pub fn bind(spec: &Value, data: Option<&Value>) -> Value {
    os_genui::bind::bind(spec, data, crate::canvas::genui_lang())
}

/// Short "time ago" label: 12S, 5M, 2H.
pub fn ago(since: Instant) -> String {
    let s = since.elapsed().as_secs();
    if s < 60 {
        format!("{s}S")
    } else if s < 3600 {
        format!("{}M", s / 60)
    } else {
        format!("{}H", s / 3600)
    }
}
