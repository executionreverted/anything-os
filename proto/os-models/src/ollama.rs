//! The Ollama HTTP API on the loopback address (default http://127.0.0.1:11434). Parsing is kept apart
//! from the requests so the tests read fixtures:
//!   GET  /api/version, /api/tags (installed), /api/ps (loaded)
//!   POST /api/pull (streamed progress), /api/show, /api/create (the os- settings variant),
//!        /api/generate (load and unload through keep_alive), /api/chat (streamed)
//!   DELETE /api/delete
use crate::names;
use crate::net;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

pub const DEFAULT_URL: &str = "http://127.0.0.1:11434";
const QUICK: Duration = Duration::from_secs(3);

/// The API base from OLLAMA_HOST's value ("0.0.0.0:11434", "127.0.0.1", "http://localhost:8080"):
/// always asked on the loopback address, whatever the server binds to.
pub fn base_from_host(host: Option<&str>) -> String {
    let Some(h) = host.map(str::trim).filter(|h| !h.is_empty()) else { return DEFAULT_URL.into() };
    let h = h.trim_start_matches("http://").trim_start_matches("https://").trim_end_matches('/');
    let port = h.rsplit_once(':').map(|(_, p)| p).filter(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit())).unwrap_or("11434");
    format!("http://127.0.0.1:{port}")
}

#[derive(Clone, Debug, PartialEq)]
pub struct Installed {
    pub name: String,
    pub size: u64,
    /// "3.2B".
    pub params: String,
    /// "Q4_K_M".
    pub quant: String,
    pub family: String,
    /// RFC 3339.
    pub modified: String,
}

pub fn parse_tags(v: &Value) -> Vec<Installed> {
    let mut out: Vec<Installed> = v["models"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| {
            let d = &m["details"];
            Some(Installed {
                name: m["name"].as_str().or(m["model"].as_str())?.to_string(),
                size: m["size"].as_u64().unwrap_or(0),
                params: d["parameter_size"].as_str().unwrap_or("").to_string(),
                quant: d["quantization_level"].as_str().unwrap_or("").to_string(),
                family: d["family"].as_str().unwrap_or("").to_string(),
                modified: m["modified_at"].as_str().unwrap_or("").to_string(),
            })
        })
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

#[derive(Clone, Debug, PartialEq)]
pub struct Loaded {
    pub name: String,
    /// Bytes in memory, all of it.
    pub size: u64,
    /// Of which in VRAM.
    pub vram: u64,
    /// RFC 3339; a year or more away means pinned (keep_alive -1).
    pub expires: String,
    pub context: Option<u64>,
}

impl Loaded {
    /// The share in VRAM, 0..1.
    pub fn gpu_share(&self) -> f32 {
        if self.size == 0 {
            0.0
        } else {
            (self.vram as f32 / self.size as f32).clamp(0.0, 1.0)
        }
    }

    /// keep_alive -1 makes Ollama set the expiry far in the future (year 2318).
    pub fn pinned(&self) -> bool {
        self.expires.get(..4).and_then(|y| y.parse::<u32>().ok()).is_some_and(|y| y >= 2100)
    }
}

pub fn parse_ps(v: &Value) -> Vec<Loaded> {
    v["models"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| {
            Some(Loaded {
                name: m["name"].as_str().or(m["model"].as_str())?.to_string(),
                size: m["size"].as_u64().unwrap_or(0),
                vram: m["size_vram"].as_u64().unwrap_or(0),
                expires: m["expires_at"].as_str().unwrap_or("").to_string(),
                context: m["context_length"].as_u64(),
            })
        })
        .collect()
}

/// Minutes and seconds until an RFC 3339 expiry, from a unix `now` (None: unparsable or pinned).
pub fn expires_in(expires: &str, now: i64) -> Option<i64> {
    let t = rfc3339(expires)?;
    (t < 4_102_444_800).then_some((t - now).max(0))
}

/// Seconds since the epoch of "2026-12-05T14:38:31.83753+03:00" (fraction ignored).
pub fn rfc3339(s: &str) -> Option<i64> {
    let (date, rest) = s.split_once('T')?;
    let d: Vec<i64> = date.split('-').map(|x| x.parse().ok()).collect::<Option<_>>()?;
    let (y, mo, da) = (*d.first()?, *d.get(1)?, *d.get(2)?);
    let time_end = rest.find(['Z', '+', '-']).unwrap_or(rest.len());
    let t: Vec<f64> = rest[..time_end].split(':').map(|x| x.parse().ok()).collect::<Option<_>>()?;
    let off = match &rest[time_end..] {
        "" | "Z" => 0,
        z => {
            let sign = if z.starts_with('-') { -1 } else { 1 };
            let (h, m) = z[1..].split_once(':').unwrap_or((&z[1..], "0"));
            sign * (h.parse::<i64>().ok()? * 3600 + m.parse::<i64>().ok()? * 60)
        }
    };
    // Days from civil (Howard Hinnant).
    let (y2, m2) = if mo <= 2 { (y - 1, mo + 9) } else { (y, mo - 3) };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let doy = (153 * m2 + 2) / 5 + da - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    Some(days * 86400 + (*t.first()? as i64) * 3600 + (*t.get(1)? as i64) * 60 + t.get(2).copied().unwrap_or(0.0) as i64 - off)
}

/// One line of a pull's progress stream.
#[derive(Clone, Debug, PartialEq)]
pub enum PullEvent {
    Status(String),
    /// A layer's bytes: digest, completed, total.
    Layer { digest: String, completed: u64, total: u64 },
    Success,
    Error(String),
}

pub fn parse_pull_line(line: &str) -> Option<PullEvent> {
    let v: Value = serde_json::from_str(line.trim()).ok()?;
    if let Some(e) = v["error"].as_str() {
        return Some(PullEvent::Error(e.to_string()));
    }
    let status = v["status"].as_str().unwrap_or("");
    if status == "success" {
        return Some(PullEvent::Success);
    }
    match (v["digest"].as_str(), v["total"].as_u64()) {
        (Some(d), Some(total)) => Some(PullEvent::Layer { digest: d.to_string(), completed: v["completed"].as_u64().unwrap_or(0), total }),
        _ => Some(PullEvent::Status(status.to_string())),
    }
}

/// A pull's running totals over all its layers, and its speed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Progress {
    pub status: String,
    /// (digest, completed, total) per layer seen.
    pub layers: Vec<(String, u64, u64)>,
    pub done: bool,
    pub error: Option<String>,
    /// Bytes per second, smoothed.
    pub speed: f64,
    last: Option<(f64, u64)>,
}

impl Progress {
    pub fn completed(&self) -> u64 {
        self.layers.iter().map(|l| l.1).sum()
    }

    pub fn total(&self) -> u64 {
        self.layers.iter().map(|l| l.2).sum()
    }

    pub fn fraction(&self) -> f32 {
        let t = self.total();
        if self.done {
            1.0
        } else if t == 0 {
            0.0
        } else {
            (self.completed() as f64 / t as f64) as f32
        }
    }

    /// Seconds left at the current speed.
    pub fn eta(&self) -> Option<u64> {
        (self.speed > 1.0 && !self.done).then(|| (self.total().saturating_sub(self.completed()) as f64 / self.speed) as u64)
    }

    /// Takes in one event at `secs` (a monotonic clock).
    pub fn apply(&mut self, ev: PullEvent, secs: f64) {
        match ev {
            PullEvent::Status(s) => self.status = s,
            PullEvent::Layer { digest, completed, total } => {
                self.status = "downloading".into();
                match self.layers.iter_mut().find(|l| l.0 == digest) {
                    Some(l) => {
                        l.1 = completed;
                        l.2 = total;
                    }
                    None => self.layers.push((digest, completed, total)),
                }
                let now = self.completed();
                if let Some((t0, b0)) = self.last {
                    let dt = secs - t0;
                    if dt >= 0.5 {
                        let inst = now.saturating_sub(b0) as f64 / dt;
                        self.speed = if self.speed == 0.0 { inst } else { self.speed * 0.7 + inst * 0.3 };
                        self.last = Some((secs, now));
                    }
                } else {
                    self.last = Some((secs, now));
                }
            }
            PullEvent::Success => {
                self.done = true;
                self.status = "success".into();
            }
            PullEvent::Error(e) => self.error = Some(e),
        }
    }
}

/// A chat stream line: the text piece, and on the last line the speed figures.
#[derive(Clone, Debug, PartialEq)]
pub struct ChatChunk {
    pub text: String,
    pub done: bool,
    /// Tokens out and the nanoseconds they took.
    pub eval: Option<(u64, u64)>,
    pub error: Option<String>,
}

pub fn parse_chat_line(line: &str) -> Option<ChatChunk> {
    let v: Value = serde_json::from_str(line.trim()).ok()?;
    if let Some(e) = v["error"].as_str() {
        return Some(ChatChunk { text: String::new(), done: true, eval: None, error: Some(e.to_string()) });
    }
    let done = v["done"].as_bool().unwrap_or(false);
    let eval = match (v["eval_count"].as_u64(), v["eval_duration"].as_u64()) {
        (Some(n), Some(d)) if d > 0 => Some((n, d)),
        _ => None,
    };
    Some(ChatChunk { text: v["message"]["content"].as_str().unwrap_or("").to_string(), done, eval, error: None })
}

/// Tokens per second from eval_count and eval_duration (ns).
pub fn tokens_per_sec(eval: (u64, u64)) -> f64 {
    eval.0 as f64 / (eval.1 as f64 / 1e9)
}

/// What /api/show says about a model: its parameters, system prompt and architecture, and the facts
/// the details pane shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shown {
    /// (name, value) from the Modelfile's PARAMETER lines.
    pub params: Vec<(String, String)>,
    pub system: String,
    pub context_max: Option<u64>,
    pub arch: Option<crate::fit::Arch>,
    pub param_count: Option<f64>,
    /// "completion", "tools", "vision", "thinking", "embedding", "insert" (newer servers).
    pub capabilities: Vec<String>,
    pub license: String,
    pub modelfile: String,
    pub family: String,
    /// "gguf".
    pub format: String,
    pub quant: String,
    /// "8.2B".
    pub param_size: String,
    /// The architecture's name ("qwen3").
    pub architecture: String,
    /// RFC 3339.
    pub modified: String,
}

impl Shown {
    pub fn param(&self, name: &str) -> Option<&str> {
        self.params.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }
}

pub fn parse_show(v: &Value) -> Shown {
    let params = v["parameters"]
        .as_str()
        .unwrap_or("")
        .lines()
        .filter_map(|l| {
            let mut it = l.split_whitespace();
            let k = it.next()?;
            let rest = it.collect::<Vec<_>>().join(" ");
            Some((k.to_string(), rest.trim_matches('"').to_string()))
        })
        .collect();
    let info = &v["model_info"];
    let arch_name = info["general.architecture"].as_str().unwrap_or("");
    let key = |k: &str| info[format!("{arch_name}.{k}")].as_u64();
    let arch = match (key("block_count"), key("attention.head_count_kv").or(key("attention.head_count")), key("embedding_length"), key("attention.head_count"), key("attention.key_length")) {
        (Some(layers), Some(kv_heads), emb, heads, keylen) => {
            let head_dim = keylen.or_else(|| Some(emb? / heads.filter(|h| *h > 0)?));
            head_dim.map(|head_dim| crate::fit::Arch { layers, kv_heads, head_dim })
        }
        _ => None,
    };
    let system = v["system"].as_str().map(str::to_string).unwrap_or_else(|| {
        // Older servers only give the Modelfile: its SYSTEM line, quoted or """ quoted.
        let mf = v["modelfile"].as_str().unwrap_or("");
        mf.split_once("\nSYSTEM ").map(|(_, r)| r.trim_start().trim_start_matches("\"\"\"").split("\"\"\"").next().unwrap_or("").trim().trim_matches('"').to_string()).unwrap_or_default()
    });
    let d = &v["details"];
    let s = |x: &Value| x.as_str().unwrap_or("").to_string();
    Shown {
        params,
        system,
        context_max: key("context_length"),
        arch,
        param_count: info["general.parameter_count"].as_f64().map(|n| n / 1e9),
        capabilities: v["capabilities"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect(),
        license: s(&v["license"]),
        modelfile: s(&v["modelfile"]),
        family: s(&d["family"]),
        format: s(&d["format"]),
        quant: s(&d["quantization_level"]),
        param_size: s(&d["parameter_size"]),
        architecture: arch_name.to_string(),
        modified: s(&v["modified_at"]),
    }
}

/// The licence's first meaningful line ("Apache License", "LLAMA 3.2 COMMUNITY LICENSE AGREEMENT").
pub fn license_title(text: &str) -> String {
    text.lines().map(str::trim).find(|l| !l.is_empty()).map(|l| l.chars().take(80).collect()).unwrap_or_default()
}

/// "2026-11-30 10:00" from RFC 3339 (as written, in the server's offset).
pub fn date_text(rfc: &str) -> String {
    match rfc.split_once('T') {
        Some((d, t)) => format!("{d} {}", t.get(..5).unwrap_or("")),
        None => String::new(),
    }
}

/// A settings variant only exists here: it cannot be pulled again (an import cannot either, but
/// nothing in its name says so; its update fails with "no such model").
pub fn pullable(name: &str) -> bool {
    !name.starts_with("os-")
}

/// The settings saved in a variant (empty fields: the base model's default).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Settings {
    pub num_ctx: Option<u64>,
    pub num_gpu: Option<i64>,
    pub temperature: Option<f64>,
    pub top_p: Option<f64>,
    pub repeat_penalty: Option<f64>,
    pub system: String,
}

impl Settings {
    pub fn from_shown(s: &Shown) -> Self {
        Settings {
            num_ctx: s.param("num_ctx").and_then(|v| v.parse().ok()),
            num_gpu: s.param("num_gpu").and_then(|v| v.parse().ok()),
            temperature: s.param("temperature").and_then(|v| v.parse().ok()),
            top_p: s.param("top_p").and_then(|v| v.parse().ok()),
            repeat_penalty: s.param("repeat_penalty").and_then(|v| v.parse().ok()),
            system: s.system.clone(),
        }
    }

    /// Out-of-range values are refused, not clamped (a typo should not become a setting).
    pub fn check(&self) -> Result<(), &'static str> {
        if self.num_ctx.is_some_and(|c| !(256..=1_048_576).contains(&c)) {
            return Err("bad_ctx");
        }
        if self.num_gpu.is_some_and(|g| !(0..=999).contains(&g)) {
            return Err("bad_gpu");
        }
        if self.temperature.is_some_and(|t| !(0.0..=2.0).contains(&t)) {
            return Err("bad_temp");
        }
        if self.top_p.is_some_and(|t| !(0.0..=1.0).contains(&t)) {
            return Err("bad_top_p");
        }
        if self.repeat_penalty.is_some_and(|t| !(0.5..=2.0).contains(&t)) {
            return Err("bad_repeat");
        }
        if self.system.chars().count() > 8000 {
            return Err("bad_system");
        }
        Ok(())
    }

    fn parameters(&self) -> serde_json::Map<String, Value> {
        let mut p = serde_json::Map::new();
        if let Some(v) = self.num_ctx {
            p.insert("num_ctx".into(), json!(v));
        }
        if let Some(v) = self.num_gpu {
            p.insert("num_gpu".into(), json!(v));
        }
        if let Some(v) = self.temperature {
            p.insert("temperature".into(), json!(v));
        }
        if let Some(v) = self.top_p {
            p.insert("top_p".into(), json!(v));
        }
        if let Some(v) = self.repeat_penalty {
            p.insert("repeat_penalty".into(), json!(v));
        }
        p
    }
}

/// The /api/create body that saves `s` as the variant `os-<name>` of `from`.
pub fn create_body(from: &str, s: &Settings) -> Result<Value, String> {
    custom_body(&names::variant_of(from), from, s)
}

/// The /api/create body of a custom model `name`: the model `from` with a system prompt and
/// parameters (a Modelfile's FROM, SYSTEM and PARAMETER lines, as the API takes them).
pub fn custom_body(name: &str, from: &str, s: &Settings) -> Result<Value, String> {
    if !names::model_ok(from) {
        return Err(format!("not a model name: {from}"));
    }
    if !names::model_ok(name) {
        return Err(format!("not a model name: {name}"));
    }
    s.check().map_err(|e| e.to_string())?;
    let mut body = json!({ "model": name, "from": from, "stream": false });
    let params = s.parameters();
    if !params.is_empty() {
        body["parameters"] = Value::Object(params);
    }
    if !s.system.trim().is_empty() {
        body["system"] = json!(s.system.trim());
    }
    Ok(body)
}

/// The /api/generate body that loads (`keep_alive` "5m" or -1 to pin) or unloads (0) a model.
pub fn keep_alive_body(model: &str, keep: Value) -> Result<Value, String> {
    if !names::model_ok(model) {
        return Err(format!("not a model name: {model}"));
    }
    Ok(json!({ "model": model, "keep_alive": keep, "stream": false }))
}

// ---------------------------------------------------------------------------------------------
// Requests

pub fn version(base: &str) -> Result<String, String> {
    let v = net::get_json(&format!("{base}/api/version"), QUICK)?;
    v["version"].as_str().map(str::to_string).ok_or_else(|| "no version".into())
}

pub fn tags(base: &str) -> Result<Vec<Installed>, String> {
    Ok(parse_tags(&net::get_json(&format!("{base}/api/tags"), QUICK)?))
}

pub fn ps(base: &str) -> Result<Vec<Loaded>, String> {
    Ok(parse_ps(&net::get_json(&format!("{base}/api/ps"), QUICK)?))
}

pub fn show(base: &str, model: &str) -> Result<Shown, String> {
    if !names::model_ok(model) {
        return Err(format!("not a model name: {model}"));
    }
    let text = net::send_json("POST", &format!("{base}/api/show"), &json!({ "model": model }), Duration::from_secs(10))?;
    Ok(parse_show(&serde_json::from_str(&text).map_err(|e| e.to_string())?))
}

/// The /api/copy body (both names checked).
pub fn copy_body(from: &str, to: &str) -> Result<Value, String> {
    for m in [from, to] {
        if !names::model_ok(m) {
            return Err(format!("not a model name: {m}"));
        }
    }
    if from == to {
        return Err("the same name".into());
    }
    Ok(json!({ "source": from, "destination": to }))
}

/// Copies a model under a new name (the layers are shared, nothing is downloaded or duplicated).
pub fn copy(base: &str, from: &str, to: &str) -> Result<(), String> {
    net::send_json("POST", &format!("{base}/api/copy"), &copy_body(from, to)?, Duration::from_secs(30)).map(|_| ())
}

/// Renames: a copy under the new name, then the old name deleted.
pub fn rename(base: &str, from: &str, to: &str) -> Result<(), String> {
    copy(base, from, to)?;
    delete(base, from)
}

pub fn delete(base: &str, model: &str) -> Result<(), String> {
    if !names::model_ok(model) {
        return Err(format!("not a model name: {model}"));
    }
    net::send_json("DELETE", &format!("{base}/api/delete"), &json!({ "model": model }), Duration::from_secs(30)).map(|_| ())
}

/// Loads, pins or unloads; a load waits until the model is in memory (up to five minutes).
pub fn keep_alive(base: &str, model: &str, keep: Value) -> Result<(), String> {
    net::send_json("POST", &format!("{base}/api/generate"), &keep_alive_body(model, keep)?, Duration::from_secs(300)).map(|_| ())
}

pub fn create(base: &str, from: &str, s: &Settings) -> Result<String, String> {
    post_create(base, create_body(from, s)?)
}

/// Makes the custom model `name` from `from` (see `custom_body`).
pub fn create_custom(base: &str, name: &str, from: &str, s: &Settings) -> Result<String, String> {
    post_create(base, custom_body(name, from, s)?)
}

/// The Modelfile the custom model amounts to, shown before it is made.
pub fn modelfile_text(from: &str, s: &Settings) -> String {
    let mut out = format!("FROM {from}\n");
    if !s.system.trim().is_empty() {
        out.push_str(&format!("SYSTEM \"\"\"{}\"\"\"\n", s.system.trim()));
    }
    for (k, v) in s.parameters() {
        out.push_str(&format!("PARAMETER {k} {v}\n"));
    }
    out
}

fn post_create(base: &str, body: Value) -> Result<String, String> {
    let text = net::send_json("POST", &format!("{base}/api/create"), &body, Duration::from_secs(120))?;
    let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
    if let Some(e) = v["error"].as_str() {
        return Err(e.to_string());
    }
    Ok(body["model"].as_str().unwrap_or("").to_string())
}

/// Reads a newline-delimited JSON stream, one call per line, until the callback says stop or
/// `cancel` is set (the connection is then dropped, which stops the server's work too).
pub fn read_lines(reader: impl std::io::Read, cancel: &AtomicBool, mut each: impl FnMut(&str) -> bool) -> Result<(), String> {
    let mut r = BufReader::new(reader);
    let mut line = String::new();
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err("cancelled".into());
        }
        line.clear();
        match r.read_line(&mut line) {
            Ok(0) => return Ok(()),
            Ok(_) => {
                if !line.trim().is_empty() && !each(&line) {
                    return Ok(());
                }
            }
            Err(e) => return Err(e.to_string()),
        }
    }
}

/// Streams a pull; `each` gets every event.
pub fn pull(base: &str, model: &str, cancel: &AtomicBool, mut each: impl FnMut(PullEvent)) -> Result<(), String> {
    if !names::model_ok(model) {
        return Err(format!("not a model name: {model}"));
    }
    let reader = net::stream(&format!("{base}/api/pull"), &json!({ "model": model, "stream": true }), Duration::from_secs(24 * 3600))?;
    read_lines(reader, cancel, |l| {
        if let Some(ev) = parse_pull_line(l) {
            let stop = matches!(ev, PullEvent::Success | PullEvent::Error(_));
            each(ev);
            !stop
        } else {
            true
        }
    })
}

/// Streams a chat answer; `each` gets every piece.
pub fn chat(base: &str, model: &str, messages: &[(String, String)], opts: &crate::playground::Options, cancel: &AtomicBool, mut each: impl FnMut(ChatChunk)) -> Result<(), String> {
    let body = crate::playground::chat_body(model, messages, opts)?;
    let reader = net::stream(&format!("{base}/api/chat"), &body, Duration::from_secs(600))?;
    read_lines(reader, cancel, |l| {
        if let Some(c) = parse_chat_line(l) {
            let done = c.done;
            each(c);
            !done
        } else {
            true
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const TAGS: &str = r#"{"models":[
      {"name":"qwen2.5:7b","model":"qwen2.5:7b","modified_at":"2026-11-30T10:00:00.1+03:00","size":4683087332,"digest":"845dbda0ea48","details":{"parent_model":"","format":"gguf","family":"qwen2","families":["qwen2"],"parameter_size":"7.6B","quantization_level":"Q4_K_M"}},
      {"name":"llama3.2:3b","model":"llama3.2:3b","modified_at":"2026-12-01T09:12:44.5+03:00","size":2019393189,"digest":"a80c4f17acd5","details":{"format":"gguf","family":"llama","parameter_size":"3.2B","quantization_level":"Q4_K_M"}},
      {"model":"nameless-but-model:latest","size":1}
    ]}"#;

    const PS: &str = r#"{"models":[
      {"name":"llama3.2:3b","model":"llama3.2:3b","size":3528068096,"digest":"a80c4f17","details":{"parameter_size":"3.2B","quantization_level":"Q4_K_M"},"expires_at":"2026-12-05T14:43:31.83753+03:00","size_vram":3528068096,"context_length":8192},
      {"name":"qwen2.5:7b","model":"qwen2.5:7b","size":6000000000,"size_vram":1500000000,"expires_at":"2318-01-01T00:00:00Z"}
    ]}"#;

    #[test]
    fn tags_fixture() {
        let t = parse_tags(&serde_json::from_str(TAGS).unwrap());
        assert_eq!(t.len(), 3);
        assert_eq!(t[0].name, "llama3.2:3b");
        assert_eq!((t[0].size, t[0].params.as_str(), t[0].quant.as_str(), t[0].family.as_str()), (2019393189, "3.2B", "Q4_K_M", "llama"));
        assert_eq!(t[1].name, "nameless-but-model:latest");
        assert!(parse_tags(&json!({})).is_empty());
    }

    #[test]
    fn ps_fixture() {
        let p = parse_ps(&serde_json::from_str(PS).unwrap());
        assert_eq!(p.len(), 2);
        assert_eq!(p[0].gpu_share(), 1.0);
        assert_eq!(p[0].context, Some(8192));
        assert!(!p[0].pinned() && p[1].pinned());
        assert!((p[1].gpu_share() - 0.25).abs() < 0.01);
        let now = rfc3339("2026-12-05T14:40:31+03:00").unwrap();
        assert_eq!(expires_in(&p[0].expires, now), Some(180));
        assert_eq!(expires_in(&p[1].expires, now), None);
    }

    #[test]
    fn rfc3339_times() {
        assert_eq!(rfc3339("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(rfc3339("2026-12-05T12:00:00Z"), Some(1796472000));
        assert_eq!(rfc3339("2026-12-05T15:00:00+03:00"), Some(1796472000));
        assert_eq!(rfc3339("2026-12-05T07:00:00.123-05:00"), Some(1796472000));
        assert_eq!(rfc3339("garbage"), None);
    }

    #[test]
    fn pull_stream_fixture() {
        let stream = r#"{"status":"pulling manifest"}
{"status":"pulling dde5aa3fc5ff","digest":"sha256:dde5aa3fc5ff","total":2019377376,"completed":0}
{"status":"pulling dde5aa3fc5ff","digest":"sha256:dde5aa3fc5ff","total":2019377376,"completed":1009688688}
{"status":"pulling 966de95ca8a6","digest":"sha256:966de95ca8a6","total":1429}
{"status":"pulling dde5aa3fc5ff","digest":"sha256:dde5aa3fc5ff","total":2019377376,"completed":2019377376}
{"status":"verifying sha256 digest"}
{"status":"writing manifest"}
{"status":"success"}
"#;
        let mut p = Progress::default();
        let mut events = Vec::new();
        let cancel = AtomicBool::new(false);
        let mut t = 0.0;
        read_lines(stream.as_bytes(), &cancel, |l| {
            let ev = parse_pull_line(l).unwrap();
            events.push(ev.clone());
            t += 1.0;
            p.apply(ev, t);
            if t == 3.0 {
                assert!((p.fraction() - 0.5).abs() < 0.01);
                assert!(p.speed > 1e9, "{}", p.speed);
                assert_eq!(p.eta(), Some(1));
            }
            true
        })
        .unwrap();
        assert_eq!(events.first(), Some(&PullEvent::Status("pulling manifest".into())));
        assert_eq!(events.last(), Some(&PullEvent::Success));
        assert_eq!(p.layers.len(), 2);
        assert_eq!(p.total(), 2019377376 + 1429);
        assert!(p.done && p.fraction() == 1.0 && p.eta().is_none());
        assert_eq!(parse_pull_line(r#"{"error":"pull model manifest: file does not exist"}"#), Some(PullEvent::Error("pull model manifest: file does not exist".into())));
        assert_eq!(parse_pull_line("not json"), None);
    }

    #[test]
    fn a_cancelled_stream_stops() {
        let cancel = AtomicBool::new(true);
        assert_eq!(read_lines("{}\n{}\n".as_bytes(), &cancel, |_| true), Err("cancelled".into()));
    }

    #[test]
    fn chat_stream_fixture() {
        let lines = [
            r#"{"model":"llama3.2:3b","created_at":"2026-12-05T11:00:00Z","message":{"role":"assistant","content":"Hel"},"done":false}"#,
            r#"{"model":"llama3.2:3b","created_at":"2026-12-05T11:00:00Z","message":{"role":"assistant","content":"lo"},"done":false}"#,
            r#"{"model":"llama3.2:3b","message":{"role":"assistant","content":""},"done":true,"done_reason":"stop","total_duration":5191566416,"load_duration":2154458,"prompt_eval_count":26,"prompt_eval_duration":383809000,"eval_count":298,"eval_duration":4799921000}"#,
        ];
        let chunks: Vec<ChatChunk> = lines.iter().filter_map(|l| parse_chat_line(l)).collect();
        assert_eq!(chunks.iter().map(|c| c.text.as_str()).collect::<String>(), "Hello");
        let last = chunks.last().unwrap();
        assert!(last.done);
        let tps = tokens_per_sec(last.eval.unwrap());
        assert!((tps - 62.08).abs() < 0.1, "{tps}");
        assert_eq!(parse_chat_line(r#"{"error":"model not found"}"#).unwrap().error.as_deref(), Some("model not found"));
    }

    #[test]
    fn show_fixture() {
        let v = json!({
            "modelfile": "FROM llama3.2:3b\nSYSTEM \"\"\"You are terse.\"\"\"\nPARAMETER num_ctx 16384\n",
            "parameters": "num_ctx                        16384\ntemperature                    0.4\nstop                           \"<|eot_id|>\"",
            "model_info": {"general.architecture": "llama", "general.parameter_count": 3212749888u64, "llama.block_count": 28, "llama.attention.head_count": 24, "llama.attention.head_count_kv": 8, "llama.embedding_length": 3072, "llama.context_length": 131072}
        });
        let s = parse_show(&v);
        assert_eq!(s.param("num_ctx"), Some("16384"));
        assert_eq!(s.param("stop"), Some("<|eot_id|>"));
        assert_eq!(s.system, "You are terse.");
        assert_eq!(s.context_max, Some(131072));
        assert_eq!(s.arch, Some(crate::fit::Arch { layers: 28, kv_heads: 8, head_dim: 128 }));
        assert!((s.param_count.unwrap() - 3.21).abs() < 0.01);
        let st = Settings::from_shown(&s);
        assert_eq!((st.num_ctx, st.temperature, st.top_p), (Some(16384), Some(0.4), None));
        assert_eq!(parse_show(&json!({"system": "Hi"})).system, "Hi");
    }

    #[test]
    fn the_settings_variant_body() {
        let s = Settings { num_ctx: Some(16384), num_gpu: Some(99), temperature: Some(0.3), top_p: None, repeat_penalty: Some(1.1), system: "  Be brief. ".into() };
        let b = create_body("llama3.2:3b", &s).unwrap();
        assert_eq!(b["model"], "os-llama3.2-3b");
        assert_eq!(b["from"], "llama3.2:3b");
        assert_eq!(b["parameters"], json!({ "num_ctx": 16384, "num_gpu": 99, "temperature": 0.3, "repeat_penalty": 1.1 }));
        assert_eq!(b["system"], "Be brief.");
        // A variant's settings are saved over the same variant.
        assert_eq!(create_body("os-llama3.2-3b:latest", &Settings::default()).unwrap()["model"], "os-llama3.2-3b");
        assert!(create_body("llama3.2:3b", &Settings { num_ctx: Some(10), ..Default::default() }).is_err());
        assert!(create_body("llama3.2:3b", &Settings { temperature: Some(3.0), ..Default::default() }).is_err());
        assert!(create_body("bad name", &Settings::default()).is_err());
    }

    #[test]
    fn a_custom_model() {
        let s = Settings { num_ctx: Some(8192), temperature: Some(0.2), system: " You review code. ".into(), ..Default::default() };
        let b = custom_body("reviewer:v1", "qwen2.5:7b", &s).unwrap();
        assert_eq!(b, json!({ "model": "reviewer:v1", "from": "qwen2.5:7b", "stream": false, "parameters": { "num_ctx": 8192, "temperature": 0.2 }, "system": "You review code." }));
        assert_eq!(modelfile_text("qwen2.5:7b", &s), "FROM qwen2.5:7b\nSYSTEM \"\"\"You review code.\"\"\"\nPARAMETER num_ctx 8192\nPARAMETER temperature 0.2\n");
        assert_eq!(modelfile_text("qwen2.5:7b", &Settings::default()), "FROM qwen2.5:7b\n");
        assert!(custom_body("bad name", "qwen2.5:7b", &s).is_err());
        assert!(custom_body("ok", "qwen2.5:7b", &Settings { top_p: Some(2.0), ..Default::default() }).is_err());

        // Against the mock engine: one /api/create with that body; its error comes back.
        let m = crate::mock::serve(vec![crate::mock::route("POST", "/api/create", 200, r#"{"status":"success"}"#)]);
        assert_eq!(create_custom(&m.base, "reviewer:v1", "qwen2.5:7b", &s), Ok("reviewer:v1".to_string()));
        assert_eq!(m.requests(), vec![("POST".to_string(), "/api/create".to_string())]);
        assert_eq!(serde_json::from_str::<Value>(&m.body_of("/api/create").unwrap()).unwrap(), b);
        let m = crate::mock::serve(vec![crate::mock::route("POST", "/api/create", 404, r#"{"error":"model 'nope' not found"}"#)]);
        assert!(create_custom(&m.base, "x", "nope", &Settings::default()).unwrap_err().contains("not found"));
    }

    #[test]
    fn keep_alive_bodies() {
        assert_eq!(keep_alive_body("llama3.2:3b", json!(-1)).unwrap(), json!({ "model": "llama3.2:3b", "keep_alive": -1, "stream": false }));
        assert_eq!(keep_alive_body("llama3.2:3b", json!(0)).unwrap()["keep_alive"], 0);
        assert!(keep_alive_body("x;y", json!(0)).is_err());
    }

    #[test]
    fn show_details_for_the_pane() {
        let v = json!({
            "license": "\n  Apache License\nVersion 2.0, January 2004\n",
            "modelfile": "# Modelfile generated by \"ollama show\"\nFROM /var/lib/ollama/blobs/sha256-a3de86\n",
            "details": {"parent_model": "", "format": "gguf", "family": "qwen3", "families": ["qwen3"], "parameter_size": "8.2B", "quantization_level": "Q4_K_M"},
            "model_info": {"general.architecture": "qwen3", "qwen3.context_length": 40960},
            "capabilities": ["completion", "tools", "thinking"],
            "modified_at": "2026-11-30T10:00:00.1+03:00"
        });
        let s = parse_show(&v);
        assert_eq!(s.capabilities, vec!["completion", "tools", "thinking"]);
        assert_eq!((s.family.as_str(), s.format.as_str(), s.quant.as_str(), s.param_size.as_str(), s.architecture.as_str()), ("qwen3", "gguf", "Q4_K_M", "8.2B", "qwen3"));
        assert_eq!(license_title(&s.license), "Apache License");
        assert!(s.modelfile.starts_with("# Modelfile"));
        assert_eq!(date_text(&s.modified), "2026-11-30 10:00");
        assert_eq!(s.context_max, Some(40960));
        // Older servers: no capabilities, no licence.
        let old = parse_show(&json!({ "modelfile": "FROM x" }));
        assert!(old.capabilities.is_empty() && old.license.is_empty() && license_title("") == "");
        assert!(pullable("qwen3:8b") && pullable("hf.co/u/r:Q4_K_M") && !pullable("os-qwen3-8b:latest"));
    }

    #[test]
    fn copy_bodies() {
        assert_eq!(copy_body("llama3.2:3b", "my-llama:latest").unwrap(), json!({ "source": "llama3.2:3b", "destination": "my-llama:latest" }));
        assert!(copy_body("a:1", "a:1").is_err());
        assert!(copy_body("a:1", "bad name").is_err() && copy_body("../x", "y").is_err());
    }

    #[test]
    fn against_a_mock_server() {
        use crate::mock::{route, serve};
        let stream = "{\"status\":\"pulling manifest\"}\n{\"status\":\"pulling aa\",\"digest\":\"sha256:aa\",\"total\":100,\"completed\":40}\n{\"status\":\"pulling aa\",\"digest\":\"sha256:aa\",\"total\":100,\"completed\":100}\n{\"status\":\"success\"}\n";
        let m = serve(vec![
            route("GET", "/api/version", 200, r#"{"version":"0.13.1"}"#),
            route("GET", "/api/tags", 200, TAGS),
            route("GET", "/api/ps", 200, PS),
            route("POST", "/api/pull", 200, stream),
            route("POST", "/api/show", 200, r#"{"details":{"family":"llama","parameter_size":"3.2B"},"capabilities":["completion","tools"]}"#),
            route("POST", "/api/copy", 200, ""),
            route("DELETE", "/api/delete", 200, ""),
            route("POST", "/api/chat", 200, "{\"message\":{\"content\":\"Hi\"},\"done\":false}\n{\"message\":{\"content\":\"\"},\"done\":true,\"eval_count\":10,\"eval_duration\":500000000}\n"),
        ]);
        assert_eq!(version(&m.base).unwrap(), "0.13.1");
        assert_eq!(tags(&m.base).unwrap().len(), 3);
        assert_eq!(ps(&m.base).unwrap().len(), 2);
        // A pull streams its progress to the end.
        let cancel = AtomicBool::new(false);
        let mut p = Progress::default();
        pull(&m.base, "llama3.2:3b", &cancel, |ev| p.apply(ev, 0.0)).unwrap();
        assert!(p.done && p.completed() == 100);
        assert_eq!(serde_json::from_str::<Value>(&m.body_of("/api/pull").unwrap()).unwrap(), json!({ "model": "llama3.2:3b", "stream": true }));
        // Show, copy, rename (copy then delete).
        assert_eq!(show(&m.base, "llama3.2:3b").unwrap().capabilities, vec!["completion", "tools"]);
        rename(&m.base, "llama3.2:3b", "mine:latest").unwrap();
        let reqs = m.requests();
        assert!(reqs.ends_with(&[("POST".into(), "/api/copy".into()), ("DELETE".into(), "/api/delete".into())]), "{reqs:?}");
        assert_eq!(serde_json::from_str::<Value>(&m.body_of("/api/delete").unwrap()).unwrap(), json!({ "model": "llama3.2:3b" }));
        // A chat streams its pieces and its speed.
        let mut text = String::new();
        let mut eval = None;
        chat(&m.base, "llama3.2:3b", &[("user".into(), "Hello".into())], &crate::playground::Options::default(), &cancel, |c| {
            text.push_str(&c.text);
            eval = eval.or(c.eval);
        })
        .unwrap();
        assert_eq!((text.as_str(), eval.map(tokens_per_sec)), ("Hi", Some(20.0)));
        // Errors carry the server's words; a name is checked before any request.
        assert_eq!(show(&m.base, "missing:1").map(|_| ()), Ok(()), "the mock answers every show");
        assert!(net::get_json(&format!("{}/api/nothing", m.base), QUICK).unwrap_err().contains("404 · not found"));
        let before = m.requests().len();
        assert!(pull(&m.base, "bad name", &cancel, |_| {}).is_err());
        assert_eq!(m.requests().len(), before);
    }

    #[test]
    fn the_api_base_is_always_loopback() {
        assert_eq!(base_from_host(None), "http://127.0.0.1:11434");
        assert_eq!(base_from_host(Some("0.0.0.0:11434")), "http://127.0.0.1:11434");
        assert_eq!(base_from_host(Some("http://0.0.0.0:8081/")), "http://127.0.0.1:8081");
        assert_eq!(base_from_host(Some("127.0.0.1")), "http://127.0.0.1:11434");
    }
}
