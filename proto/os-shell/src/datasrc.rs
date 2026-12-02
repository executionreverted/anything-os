//! Data-bound tiles: the agent sets up a tile once with a `source`; the OS keeps it fresh without the agent.
//!   source: {"url": "https://...", "every": 600, "headers": {"X-Key": "${MY_KEY}"}}
//!        or {"command": "os-health", "every": 60}
//! Spec strings bind to the fetched JSON with {{path}} (e.g. {{current.temperature_2m|round}}).
//! A string that is exactly "{{path}}" is replaced by the raw value (arrays for List items, numbers...).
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

/// Looks up "a.b[0].c" in a JSON value.
fn get_path<'a>(data: &'a Value, path: &str) -> Option<&'a Value> {
    let mut cur = data;
    for part in path.split('.').filter(|p| !p.is_empty()) {
        let (name, indexes) = match part.find('[') {
            Some(i) => (&part[..i], &part[i..]),
            None => (part, ""),
        };
        if !name.is_empty() {
            cur = cur.get(name)?;
        }
        for idx in indexes.split('[').filter(|s| !s.is_empty()) {
            let n: usize = idx.trim_end_matches(']').parse().ok()?;
            cur = cur.get(n)?;
        }
    }
    Some(cur)
}

fn as_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => "…".into(),
        other => other.to_string(),
    }
}

/// Resolves "path|filter" against the data. Filters: round, upper, time (HH:MM from an ISO timestamp).
fn resolve(expr: &str, data: Option<&Value>) -> Value {
    let mut parts = expr.split('|').map(str::trim);
    let path = parts.next().unwrap_or("");
    let Some(mut v) = data.and_then(|d| get_path(d, path)).cloned() else { return Value::Null };
    for filter in parts {
        v = match (filter, &v) {
            ("round", Value::Number(n)) => Value::from(n.as_f64().unwrap_or(0.0).round() as i64),
            ("upper", Value::String(s)) => Value::from(s.to_uppercase()),
            ("time", Value::String(s)) => Value::from(s.split('T').nth(1).map(|t| t.chars().take(5).collect::<String>()).unwrap_or_else(|| s.clone())),
            _ => v,
        };
    }
    v
}

/// Returns the spec with {{...}} placeholders filled from `data` ("…" while there is no data yet).
pub fn bind(spec: &Value, data: Option<&Value>) -> Value {
    match spec {
        Value::String(s) if s.contains("{{") => {
            let t = s.trim();
            if t.starts_with("{{") && t.ends_with("}}") && t.matches("{{").count() == 1 {
                let v = resolve(&t[2..t.len() - 2], data);
                return if v.is_null() { Value::from("…") } else { v };
            }
            let mut out = String::new();
            let mut rest = s.as_str();
            while let Some(start) = rest.find("{{") {
                out.push_str(&rest[..start]);
                match rest[start + 2..].find("}}") {
                    Some(end) => {
                        out.push_str(&as_text(&resolve(&rest[start + 2..start + 2 + end], data)));
                        rest = &rest[start + 2 + end + 2..];
                    }
                    None => {
                        out.push_str(&rest[start..]);
                        rest = "";
                    }
                }
            }
            out.push_str(rest);
            Value::from(out)
        }
        Value::Array(a) => Value::Array(a.iter().map(|x| bind(x, data)).collect()),
        Value::Object(m) => Value::Object(m.iter().map(|(k, x)| (k.clone(), bind(x, data))).collect()),
        other => other.clone(),
    }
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
