//! The providers the OS agent falls back through (Settings > Agent > PROVIDERS). One row per known
//! provider, in fallback order, each with the model it uses ("provider/model" as OpenCode's ACP `model`
//! option names it) and whether it is on. Saved to ~/.config/os/providers.json
//! (`{"chain": [{"model", "on"}], "local_url"}`); /etc/os/providers.json is the default. The shell
//! (fallback.rs) reads it before every switch, and writes each provider's cool-down to
//! ~/.local/state/os-shell/providers.json, shown here.
//! The same file keeps the models by task (`"tasks": {"chat": {"model", "free_only"}, …}`): which
//! model each kind of turn uses (none: the provider list) and whether only free ones.
//! Keys go where OpenCode reads them: the provider's environment variable in secrets.env (agent.rs),
//! loaded every time the agent starts. A key value is only ever read for TEST, inside the request
//! below; it is never shown, kept or logged.
//! Models come from OpenCode's models.dev cache (~/.cache/opencode/models.json); a local
//! OpenAI-compatible endpoint (Ollama on 11434, llama.cpp on 8080) lists its own.
use crate::agent::{key_names, secrets_path};
use crate::sys::{config_dir, home_dir, read_json, write_atomic};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub struct Provider {
    /// OpenCode's provider id (the prefix of its model values).
    pub id: &'static str,
    pub name: &'static str,
    /// The environment variable OpenCode reads its key from.
    pub env: Option<&'static str>,
}

/// The provider OpenCode knows the local endpoint by (the shell declares it, fallback.rs).
pub const LOCAL: &str = "ollama";
/// Where a local endpoint is looked for: Ollama, then llama.cpp's server.
pub const LOCAL_URLS: [&str; 2] = ["http://localhost:11434/v1", "http://localhost:8080/v1"];

pub const CATALOG: [Provider; 7] = [
    Provider { id: "opencode", name: "OpenCode Zen", env: Some("OPENCODE_API_KEY") },
    Provider { id: "opencode-go", name: "OpenCode Go", env: Some("OPENCODE_API_KEY") },
    Provider { id: "openrouter", name: "OpenRouter", env: Some("OPENROUTER_API_KEY") },
    Provider { id: "anthropic", name: "Anthropic", env: Some("ANTHROPIC_API_KEY") },
    Provider { id: "openai", name: "OpenAI", env: Some("OPENAI_API_KEY") },
    Provider { id: "google", name: "Google Gemini", env: Some("GOOGLE_GENERATIVE_AI_API_KEY") },
    Provider { id: LOCAL, name: "Local", env: None },
];

/// A kind of turn with a model rule (the shell's fallback.rs `Task`): id, i18n name and note keys, and
/// whether it runs on free models only by default.
pub struct TaskKind {
    pub id: &'static str,
    pub name: &'static str,
    pub note: &'static str,
    pub free_only: bool,
}

pub const TASKS: [TaskKind; 5] = [
    TaskKind { id: "chat", name: "task_chat", note: "task_chat_note", free_only: false },
    TaskKind { id: "system", name: "task_system", note: "task_system_note", free_only: true },
    TaskKind { id: "background", name: "task_background", note: "task_background_note", free_only: true },
    TaskKind { id: "composer", name: "task_composer", note: "task_composer_note", free_only: true },
    TaskKind { id: "automation", name: "task_automation", note: "task_automation_note", free_only: true },
];

/// The model rule of one task.
#[derive(Clone, Debug, PartialEq)]
pub struct TaskRule {
    /// "provider/model"; empty: follow the provider list.
    pub model: String,
    pub free_only: bool,
}

/// The saved rule of every TASKS entry, else its default.
pub fn task_rules(v: &Value) -> Vec<TaskRule> {
    TASKS
        .iter()
        .map(|t| {
            let r = &v["tasks"][t.id];
            TaskRule { model: r["model"].as_str().unwrap_or("").to_string(), free_only: r["free_only"].as_bool().unwrap_or(t.free_only) }
        })
        .collect()
}

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    /// Index in CATALOG.
    pub provider: usize,
    /// The model id without the provider ("deepseek-v4.1-flash-free"); empty: none picked yet.
    pub model: String,
    pub on: bool,
}

impl Entry {
    pub fn info(&self) -> &'static Provider {
        &CATALOG[self.provider]
    }

    /// The value OpenCode's model option uses.
    pub fn value(&self) -> String {
        format!("{}/{}", self.info().id, self.model)
    }
}

/// A provider resting after a refusal (the shell's record).
#[derive(Clone, Debug, PartialEq)]
pub struct Cool {
    /// "quota", "balance", "auth" or "server".
    pub cause: String,
    pub detail: String,
    /// Seconds from now.
    pub left: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Providers {
    /// Every CATALOG provider once, in fallback order.
    pub entries: Vec<Entry>,
    pub local_url: String,
    /// Per entry: its key is in secrets.env (always true without a key).
    pub keyed: Vec<bool>,
    /// Per entry: its model costs nothing (background prompts only run on these).
    pub free: Vec<bool>,
    /// Per entry: its cool-down, if it rests.
    pub cool: Vec<Option<Cool>>,
    /// The local endpoint's models, or why there are none.
    pub local: Result<Vec<String>, String>,
    /// Per TASKS entry: its model rule.
    pub tasks: Vec<TaskRule>,
}

fn user_path() -> PathBuf {
    config_dir().join("providers.json")
}

fn state_path() -> PathBuf {
    home_dir().join(".local/state/os-shell/providers.json")
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// The saved chain merged with the catalog: saved entries in their order (the first per provider),
/// then every other provider, off.
pub fn entries(v: &Value) -> Vec<Entry> {
    let mut out: Vec<Entry> = Vec::new();
    for e in v["chain"].as_array().into_iter().flatten() {
        let Some((pid, model)) = e["model"].as_str().and_then(|m| m.split_once('/')) else { continue };
        let Some(i) = CATALOG.iter().position(|p| p.id == pid) else { continue };
        if out.iter().all(|x| x.provider != i) {
            out.push(Entry { provider: i, model: model.to_string(), on: e["on"].as_bool().unwrap_or(true) && !model.is_empty() });
        }
    }
    for i in 0..CATALOG.len() {
        if out.iter().all(|x| x.provider != i) {
            out.push(Entry { provider: i, model: String::new(), on: false });
        }
    }
    out
}

fn saved() -> Value {
    let user = user_path();
    let path = if user.exists() { user } else { PathBuf::from("/etc/os/providers.json") };
    read_json(&path).unwrap_or(Value::Null)
}

pub fn load() -> Providers {
    let v = saved();
    let entries = entries(&v);
    let names = std::fs::read_to_string(secrets_path()).map(|t| key_names(&t)).unwrap_or_default();
    let keyed = entries.iter().map(|e| e.info().env.map_or(true, |n| names.iter().any(|(k, set)| k == n && *set))).collect();
    let models = cache();
    let free = entries.iter().map(|e| is_free(&models, e.info().id, &e.model)).collect();
    let state = read_json(&state_path()).unwrap_or(Value::Null);
    let at = now();
    let cool = entries
        .iter()
        .map(|e| {
            let c = &state["cool"][e.info().id];
            let until = c["until"].as_u64().filter(|u| *u > at)?;
            Some(Cool { cause: c["cause"].as_str().unwrap_or("").to_string(), detail: c["detail"].as_str().unwrap_or("").to_string(), left: until - at })
        })
        .collect();
    let (local_url, local) = detect_local(v["local_url"].as_str());
    Providers { entries, local_url, keyed, free, cool, local, tasks: task_rules(&v) }
}

/// Writes the chain (entries without a model are left out, each marked free or not for the shell's
/// "free only" turns), the local endpoint and the models by task.
pub fn save(entries: &[Entry], local_url: &str, rules: &[TaskRule]) -> Result<(), String> {
    let models = cache();
    let chain: Vec<Value> = entries
        .iter()
        .filter(|e| !e.model.is_empty())
        .map(|e| json!({ "model": e.value(), "on": e.on, "free": is_free(&models, e.info().id, &e.model) }))
        .collect();
    let tasks: serde_json::Map<String, Value> = TASKS
        .iter()
        .zip(rules)
        .map(|(t, r)| (t.id.to_string(), json!({ "model": (!r.model.is_empty()).then_some(&r.model), "free_only": r.free_only })))
        .collect();
    let text = serde_json::to_string_pretty(&json!({ "chain": chain, "local_url": local_url, "tasks": tasks })).unwrap_or_default();
    write_atomic(&user_path(), &(text + "\n"))
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new().timeout_connect(Duration::from_millis(800)).timeout(Duration::from_secs(20)).build()
}

/// The model ids an OpenAI-compatible endpoint lists (`GET /models`).
fn list_models(url: &str) -> Result<Vec<String>, String> {
    let v: Value = agent().get(&format!("{url}/models")).timeout(Duration::from_secs(2)).call().map_err(short_err)?.into_json().map_err(|e| e.to_string())?;
    Ok(v["data"].as_array().into_iter().flatten().filter_map(|m| m["id"].as_str().map(str::to_string)).collect())
}

/// A typed endpoint as the OpenAI-compatible base URL: `host:port`, `http(s)://host:port` and the same
/// with `/v1` all become `http(s)://host:port/v1` (http when no scheme is typed).
pub fn normalize_url(typed: &str) -> Result<String, String> {
    let t = typed.trim();
    if t.is_empty() || t.chars().any(char::is_whitespace) {
        return Err(crate::i18n::t("local_url_bad").to_string());
    }
    let (scheme, rest) = match t.split_once("://") {
        Some((s, r)) if s.eq_ignore_ascii_case("http") || s.eq_ignore_ascii_case("https") => (s.to_ascii_lowercase(), r),
        Some(_) => return Err(crate::i18n::t("local_url_bad").to_string()),
        None => ("http".to_string(), t),
    };
    let rest = rest.trim_end_matches('/');
    let host = rest.split('/').next().unwrap_or("");
    if host.is_empty() || host.starts_with(':') || host.contains('@') {
        return Err(crate::i18n::t("local_url_bad").to_string());
    }
    let path = rest[host.len()..].trim_end_matches('/');
    let path = path.strip_suffix("/v1").unwrap_or(path);
    Ok(format!("{scheme}://{host}{path}/v1"))
}

/// The local endpoint as saved ("" when none).
pub fn saved_local_url() -> String {
    saved()["local_url"].as_str().unwrap_or("").to_string()
}

/// Saves a typed endpoint through the same file as the provider list (chain and task rules kept);
/// returns the normalised URL.
pub fn save_local_url(typed: &str) -> Result<String, String> {
    let url = normalize_url(typed)?;
    let v = saved();
    save(&entries(&v), &url, &task_rules(&v))?;
    Ok(url)
}

/// The models a typed endpoint lists, for the Test key: how many, or why not.
pub fn probe(typed: &str) -> Result<usize, String> {
    list_models(&normalize_url(typed)?).map(|m| m.len())
}

/// The local endpoint: the saved one (and only it), else the first of LOCAL_URLS that answers. Nothing is installed.
fn detect_local(saved: Option<&str>) -> (String, Result<Vec<String>, String>) {
    let saved = saved.map(str::trim).filter(|s| !s.is_empty());
    let urls: Vec<&str> = match saved {
        Some(s) => vec![s],
        None => LOCAL_URLS.to_vec(),
    };
    let mut first_err = None;
    for url in &urls {
        match list_models(url) {
            Ok(models) => return (url.to_string(), Ok(models)),
            Err(e) => {
                first_err.get_or_insert(e);
            }
        }
    }
    (urls[0].to_string(), Err(first_err.unwrap_or_default()))
}

fn cache_path() -> PathBuf {
    std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from).unwrap_or_else(|| home_dir().join(".cache")).join("opencode/models.json")
}

/// OpenCode's models.dev cache (Null when missing).
pub fn cache() -> Value {
    std::fs::read_to_string(cache_path()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null)
}

/// Free: a local model, one the cache prices at zero, or a free tier id ("-free", ":free").
pub fn is_free(cache: &Value, provider: &str, model: &str) -> bool {
    let cost = &cache[provider]["models"][model]["cost"];
    provider == LOCAL || model.ends_with("-free") || model.ends_with(":free") || (cost["input"].as_f64() == Some(0.0) && cost["output"].as_f64() == Some(0.0))
}

/// A provider's models from OpenCode's models.dev cache that can drive the agent (tool calls, text
/// out), free ones first: (model id, label).
pub fn models(provider: &str) -> Result<Vec<(String, String)>, String> {
    let path = cache_path();
    let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let v: Value = serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(models_of(&v, provider))
}

/// Every model a task can be set to: those of the providers with a key (and the local endpoint's),
/// as (provider/model, label), after "follow the provider list" (an empty value).
pub fn task_models(p: &Providers) -> Vec<(String, String)> {
    let cache = cache();
    let mut out = vec![(String::new(), crate::i18n::t("follow_list").to_string())];
    for (e, keyed) in p.entries.iter().zip(&p.keyed) {
        let info = e.info();
        if info.id == LOCAL {
            out.extend(p.local.iter().flatten().map(|m| (format!("{LOCAL}/{m}"), format!("{} · {m}", info.name))));
        } else if *keyed {
            out.extend(models_of(&cache, info.id).into_iter().map(|(id, label)| (format!("{}/{id}", info.id), format!("{} · {label}", info.name))));
        }
    }
    out
}

pub fn models_of(v: &Value, provider: &str) -> Vec<(String, String)> {
    let mut out: Vec<(bool, String, String)> = v[provider]["models"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(_, m)| m["tool_call"].as_bool().unwrap_or(false))
        .filter(|(_, m)| m["modalities"]["output"].as_array().map_or(true, |o| o.iter().any(|x| x == "text")))
        .map(|(id, m)| {
            let free = m["cost"]["input"].as_f64() == Some(0.0) && m["cost"]["output"].as_f64() == Some(0.0);
            let name = m["name"].as_str().unwrap_or(id);
            let label = if free { format!("{name} · {id} · {}", crate::i18n::t("free")) } else { format!("{name} · {id}") };
            (!free, id.clone(), label)
        })
        .collect();
    out.sort();
    out.into_iter().map(|(_, id, label)| (id, label)).collect()
}

/// A provider's models that can drive the agent, newest first (models.dev `release_date`), without the
/// deprecated ones: the order a new key picks its model in.
pub fn newest_first(v: &Value, provider: &str) -> Vec<String> {
    let mut out: Vec<(String, String)> = v[provider]["models"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(_, m)| m["tool_call"].as_bool().unwrap_or(false))
        .filter(|(_, m)| m["modalities"]["output"].as_array().map_or(true, |o| o.iter().any(|x| x == "text")))
        .filter(|(_, m)| m["status"].as_str() != Some("deprecated"))
        .map(|(id, m)| (m["release_date"].as_str().unwrap_or("").to_string(), id.clone()))
        .collect();
    out.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    out.into_iter().map(|(_, id)| id).collect()
}

/// Where OpenCode's model list comes from.
pub const MODELS_URL: &str = "https://models.dev/api.json";

/// Fetches the model list OpenCode caches and writes it where OpenCode keeps it (an atomic replace, the
/// same file OpenCode's own refresh writes). For a key pasted before OpenCode ever reached the network
/// (first-run setup right after connecting): without the list the key would get no model.
pub fn refresh_cache() -> Result<Value, String> {
    let v: Value = agent().get(MODELS_URL).timeout(Duration::from_secs(15)).call().map_err(short_err)?.into_json().map_err(|e| e.to_string())?;
    if !v.as_object().is_some_and(|m| m.values().any(|p| p["models"].is_object())) {
        return Err(format!("{MODELS_URL}: unexpected answer"));
    }
    let path = cache_path();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    write_atomic(&path, &v.to_string())?;
    Ok(v)
}

/// The value of `name` in secrets.env (sh quoting undone), else in this process's environment.
fn key_value(text: &str, name: &str) -> Option<String> {
    let line = text.lines().filter(|l| !l.trim_start().starts_with('#')).filter_map(|l| {
        let l = l.trim();
        let l = l.strip_prefix("export ").map(str::trim_start).unwrap_or(l);
        l.split_once('=').filter(|(n, _)| *n == name).map(|(_, v)| v.trim())
    });
    let raw = line.last()?;
    let v = if let Some(inner) = raw.strip_prefix('\'').and_then(|r| r.strip_suffix('\'')) {
        inner.replace(r"'\''", "'")
    } else {
        raw.trim_matches('"').to_string()
    };
    (!v.is_empty()).then_some(v)
}

fn key_for(env: &str) -> Option<String> {
    std::fs::read_to_string(secrets_path()).ok().and_then(|t| key_value(&t, env)).or_else(|| std::env::var(env).ok().filter(|v| !v.is_empty()))
}

/// How a test request is made, from the model's SDK in the models.dev cache.
#[derive(Debug, PartialEq)]
pub enum Wire {
    Anthropic,
    Google,
    OpenAi,
    /// OpenAI-compatible chat completions (OpenRouter, OpenCode's own, local endpoints).
    Chat,
}

/// (wire, base URL) of a model: its own override, else its provider's, else the SDK's default.
pub fn route(cache: &Value, provider: &str, model: &str) -> Option<(Wire, String)> {
    let p = &cache[provider];
    let m = &p["models"][model];
    let npm = m["provider"]["npm"].as_str().or(p["npm"].as_str()).unwrap_or(match provider {
        "anthropic" => "@ai-sdk/anthropic",
        "google" => "@ai-sdk/google",
        "openai" => "@ai-sdk/openai",
        _ => "",
    });
    let api = m["provider"]["api"].as_str().or(p["api"].as_str()).map(|s| s.trim_end_matches('/').to_string());
    let (wire, default) = match npm {
        "@ai-sdk/anthropic" => (Wire::Anthropic, Some("https://api.anthropic.com/v1")),
        "@ai-sdk/google" => (Wire::Google, Some("https://generativelanguage.googleapis.com/v1beta")),
        "@ai-sdk/openai" => (Wire::OpenAi, Some("https://api.openai.com/v1")),
        "@openrouter/ai-sdk-provider" => (Wire::Chat, Some("https://openrouter.ai/api/v1")),
        _ => (Wire::Chat, None),
    };
    Some((wire, api.or(default.map(str::to_string))?))
}

/// One tiny request ("Say OK", at most 16 tokens out) to the entry's model: its round trip in ms, or
/// the provider's error.
pub fn test(entry: &Entry, local_url: &str) -> Result<u64, String> {
    let p = entry.info();
    let (wire, base) = if p.id == LOCAL {
        (Wire::Chat, local_url.trim_end_matches('/').to_string())
    } else {
        route(&cache(), p.id, &entry.model).ok_or_else(|| crate::i18n::t("test_no_route").to_string())?
    };
    let key = match p.env {
        Some(env) => Some(key_for(env).ok_or_else(|| crate::i18n::tf("test_no_key", env))?),
        None => None,
    };
    let ask = "Say OK";
    let (url, body) = match wire {
        Wire::Anthropic => (format!("{base}/messages"), json!({ "model": entry.model, "max_tokens": 16, "messages": [{ "role": "user", "content": ask }] })),
        Wire::Google => (format!("{base}/models/{}:generateContent", entry.model), json!({ "contents": [{ "parts": [{ "text": ask }] }], "generationConfig": { "maxOutputTokens": 16 } })),
        Wire::OpenAi => (format!("{base}/chat/completions"), json!({ "model": entry.model, "max_completion_tokens": 16, "messages": [{ "role": "user", "content": ask }] })),
        Wire::Chat => (format!("{base}/chat/completions"), json!({ "model": entry.model, "max_tokens": 16, "messages": [{ "role": "user", "content": ask }] })),
    };
    let mut req = agent().post(&url).set("content-type", "application/json");
    if let Some(k) = &key {
        req = match wire {
            Wire::Anthropic => {
                let r = req.set("x-api-key", k).set("anthropic-version", "2023-06-01");
                // OpenCode's own Anthropic route takes its key as a bearer token too.
                if base.contains("api.anthropic.com") { r } else { r.set("authorization", &format!("Bearer {k}")) }
            }
            Wire::Google => req.set("x-goog-api-key", k),
            Wire::OpenAi | Wire::Chat => req.set("authorization", &format!("Bearer {k}")),
        };
    }
    let started = Instant::now();
    req.send_json(body).map_err(short_err)?;
    Ok(started.elapsed().as_millis() as u64)
}

/// "429 · Free usage limit reached": the status and the provider's message, short.
fn short_err(e: ureq::Error) -> String {
    match e {
        ureq::Error::Status(code, resp) => {
            let body = resp.into_string().unwrap_or_default();
            let v: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
            let msg = v["error"]["message"].as_str().or(v["error"].as_str()).or(v["message"].as_str()).map(str::to_string).unwrap_or(body);
            let msg: String = msg.split(". ").next().unwrap_or("").chars().take(90).collect();
            if msg.trim().is_empty() { code.to_string() } else { format!("{code} · {}", msg.trim()) }
        }
        ureq::Error::Transport(t) => t.message().map(str::to_string).unwrap_or_else(|| t.kind().to_string()).chars().take(90).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chain_merges_with_catalog() {
        let v: Value = serde_json::from_str(r#"{"chain":[{"model":"opencode-go/glm-5.3","on":true},{"model":"opencode/deepseek-v4.1-flash-free","on":false},{"model":"opencode-go/other"},{"model":"nobody/x"},{"model":"ollama/llama3.2:3b"}]}"#).unwrap();
        let e = entries(&v);
        assert_eq!(e.len(), CATALOG.len());
        assert_eq!(e[0].value(), "opencode-go/glm-5.3");
        assert!(e[0].on && !e[1].on);
        assert_eq!(e[2].value(), "ollama/llama3.2:3b");
        assert!(e[2].on);
        assert!(e[3..].iter().all(|x| !x.on && x.model.is_empty()));
        assert_eq!(entries(&Value::Null).len(), CATALOG.len());
    }

    #[test]
    fn urls_normalise() {
        let n = |t: &str| normalize_url(t).unwrap();
        assert_eq!(n("localhost:11434"), "http://localhost:11434/v1");
        assert_eq!(n("  192.168.1.20:1234/v1/ "), "http://192.168.1.20:1234/v1");
        assert_eq!(n("http://box.lan:8080"), "http://box.lan:8080/v1");
        assert_eq!(n("HTTPS://host.example/v1"), "https://host.example/v1");
        assert_eq!(n("http://host:9/openai"), "http://host:9/openai/v1");
        assert_eq!(n("http://host:9/openai/v1"), "http://host:9/openai/v1");
        for bad in ["", "  ", "ftp://host:1", "http://", ":8080", "a b:1", "http://u:p@host:1"] {
            assert!(normalize_url(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn model_ids_with_slash_and_at_keep_their_value() {
        for id in ["zai-org/glm-4.7-flash", "qwen3.8-27b@q4_k_m", "llama3.2:3b"] {
            let text = format!(r#"{{"chain":[{{"model":"ollama/{id}","on":true}}]}}"#);
            let e = entries(&serde_json::from_str(&text).unwrap());
            assert_eq!((e[0].model.as_str(), e[0].value()), (id, format!("ollama/{id}")));
        }
    }

    #[test]
    fn task_rules_and_defaults() {
        let v: Value = serde_json::from_str(r#"{"tasks":{"chat":{"model":"anthropic/x","free_only":false},"background":{"model":null,"free_only":false}}}"#).unwrap();
        let r = task_rules(&v);
        assert_eq!(r[0], TaskRule { model: "anthropic/x".into(), free_only: false });
        assert_eq!(r[1], TaskRule { model: String::new(), free_only: true });
        assert_eq!(r[2], TaskRule { model: String::new(), free_only: false });
        assert_eq!(task_rules(&Value::Null).iter().map(|t| t.free_only).collect::<Vec<_>>(), vec![false, true, true, true, true]);
    }

    #[test]
    fn models_and_routes() {
        let cache: Value = serde_json::from_str(
            r#"{"opencode":{"npm":"@ai-sdk/openai-compatible","api":"https://opencode.ai/inference/openai/v1","models":{
                "b-free":{"name":"B Free","tool_call":true,"cost":{"input":0,"output":0}},
                "a-paid":{"name":"A","tool_call":true,"cost":{"input":1,"output":2},"provider":{"npm":"@ai-sdk/anthropic","api":"https://opencode.ai/inference/anthropic/v1"}},
                "img":{"name":"Img","tool_call":true,"modalities":{"output":["image"]}},
                "notools":{"name":"N","tool_call":false}}},
              "anthropic":{"npm":"@ai-sdk/anthropic","models":{"claude-x":{"tool_call":true}}}}"#,
        )
        .unwrap();
        let m = models_of(&cache, "opencode");
        assert_eq!(m.iter().map(|(id, _)| id.as_str()).collect::<Vec<_>>(), vec!["b-free", "a-paid"]);
        assert_eq!(route(&cache, "opencode", "b-free"), Some((Wire::Chat, "https://opencode.ai/inference/openai/v1".to_string())));
        assert_eq!(route(&cache, "opencode", "a-paid"), Some((Wire::Anthropic, "https://opencode.ai/inference/anthropic/v1".to_string())));
        assert_eq!(route(&cache, "anthropic", "claude-x"), Some((Wire::Anthropic, "https://api.anthropic.com/v1".to_string())));
        assert_eq!(route(&Value::Null, "google", "g"), Some((Wire::Google, "https://generativelanguage.googleapis.com/v1beta".to_string())));
        assert_eq!(route(&Value::Null, "opencode-go", "g"), None);
        assert!(is_free(&cache, "opencode", "b-free") && !is_free(&cache, "opencode", "a-paid"));
        assert!(is_free(&Value::Null, LOCAL, "llama3.2") && is_free(&Value::Null, "openrouter", "x/y:free") && !is_free(&Value::Null, "openai", "gpt"));
    }

    #[test]
    fn a_new_key_starts_on_a_current_model() {
        let cache: Value = serde_json::from_str(
            r#"{"anthropic":{"models":{
                "claude-3-haiku":{"tool_call":true,"release_date":"2024-03-07","status":"deprecated"},
                "claude-a":{"tool_call":true,"release_date":"2025-05-22"},
                "claude-b":{"tool_call":true,"release_date":"2026-02-01"},
                "embed":{"tool_call":false,"release_date":"2026-06-01"},
                "undated":{"tool_call":true}}}}"#,
        )
        .unwrap();
        assert_eq!(newest_first(&cache, "anthropic"), vec!["claude-b", "claude-a", "undated"], "newest first, no retired or toolless model");
        assert!(newest_first(&Value::Null, "anthropic").is_empty(), "no cache, no models");
    }

    #[test]
    fn key_values() {
        let text = "# k\nexport OPENAI_API_KEY='it'\\''s'\nOPENROUTER_API_KEY=\"sk-or\"\nEMPTY_KEY=\nOPENROUTER_API_KEY=plain\n";
        assert_eq!(key_value(text, "OPENAI_API_KEY").as_deref(), Some("it's"));
        assert_eq!(key_value(text, "OPENROUTER_API_KEY").as_deref(), Some("plain"));
        assert_eq!(key_value(text, "EMPTY_KEY"), None);
        assert_eq!(key_value(text, "MISSING"), None);
    }
}
