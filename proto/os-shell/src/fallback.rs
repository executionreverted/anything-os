//! Provider fallback. Settings > Agent keeps an ordered list of models the user enabled
//! (~/.config/os/providers.json, else the image's /etc/os/providers.json; `{"chain": [{"model": "opencode/deepseek-v4.1-flash-free", "on": true}, …],
//! "local_url": "http://localhost:11434/v1"}`); a model is "provider/model" as the harness's ACP
//! `model` option names it. When a turn is refused (quota, rate limit, balance, key, 5xx: offline.rs),
//! the provider cools down (until the reset the error names, else an hour; five minutes for a server
//! error) and the session switches to the first enabled model whose provider is neither cooling down nor
//! already refused this turn, and the same prompt goes out again. Each provider gets at most one try per
//! turn, so the chain ends; when it is exhausted the agent is offline (offline.rs) and the bar lists
//! every provider tried. Before a new prompt, a preferred model whose cool-down ended takes over again.
//! A model the user picked by hand that is not in the list stays until it is refused.
//! Cool-downs survive restarts (~/.local/state/os-shell/providers.json) and Settings shows them.
//! A local OpenAI-compatible endpoint (Ollama, llama.cpp) in the list is declared to OpenCode as the
//! `ollama` provider through OPENCODE_CONFIG_CONTENT when the agent starts.
use crate::offline::{Cause, Offline};
use crate::{home_dir, i18n, Shell};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// The provider id OpenCode knows the local endpoint by.
pub(crate) const LOCAL: &str = "ollama";
const LOCAL_URL: &str = "http://localhost:11434/v1";
/// Cool-down when the error names no reset time.
const COOL: Duration = Duration::from_secs(3600);
const COOL_SERVER: Duration = Duration::from_secs(300);

fn chain_path() -> PathBuf {
    home_dir().join(".config/os/providers.json")
}

fn state_path() -> PathBuf {
    home_dir().join(".local/state/os-shell/providers.json")
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// The provider part of a model value ("openrouter/deepseek/x" → "openrouter").
pub(crate) fn provider(model: &str) -> &str {
    model.split_once('/').map_or(model, |(p, _)| p)
}

/// The list Settings saved: the enabled models in order and the local endpoint.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Chain {
    /// The models that are on, in order.
    pub models: Vec<String>,
    /// The models the user turned off (one in use moves to the list's choice).
    pub off: Vec<String>,
    pub local_url: Option<String>,
}

pub(crate) fn parse_chain(v: &Value) -> Chain {
    let (mut models, mut off) = (Vec::new(), Vec::new());
    for e in v["chain"].as_array().into_iter().flatten() {
        if let Some(m) = e["model"].as_str().filter(|m| m.contains('/')) {
            if e["on"].as_bool().unwrap_or(true) { &mut models } else { &mut off }.push(m.to_string());
        }
    }
    Chain { models, off, local_url: v["local_url"].as_str().map(str::to_string) }
}

pub(crate) fn load_chain() -> Chain {
    let read = |p: PathBuf| std::fs::read_to_string(p).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok());
    read(chain_path()).or_else(|| read(PathBuf::from("/etc/os/providers.json"))).map(|v| parse_chain(&v)).unwrap_or_default()
}

/// OPENCODE_CONFIG_CONTENT declaring the local endpoint's models in the list, if any.
pub(crate) fn local_config(chain: &Chain) -> Option<String> {
    let models: Map<String, Value> = chain
        .models
        .iter()
        .filter(|m| provider(m) == LOCAL)
        .map(|m| {
            let id = &m[LOCAL.len() + 1..];
            (id.to_string(), json!({ "name": id, "tool_call": true }))
        })
        .collect();
    if models.is_empty() {
        return None;
    }
    let url = chain.local_url.clone().unwrap_or_else(|| LOCAL_URL.to_string());
    let cfg = json!({ "provider": { LOCAL: { "npm": "@ai-sdk/openai-compatible", "name": "Local", "options": { "baseURL": url }, "models": models } } });
    Some(cfg.to_string())
}

/// The agent's extra environment: the local provider for OpenCode.
pub(crate) fn agent_env(agent_cmd: &str) -> Vec<(&'static str, String)> {
    if !agent_cmd.contains("opencode") {
        return Vec::new();
    }
    local_config(&load_chain()).map(|c| vec![("OPENCODE_CONFIG_CONTENT", c)]).unwrap_or_default()
}

/// A provider resting after a refusal.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Cool {
    /// The model's display name when it was refused.
    pub name: String,
    /// Unix seconds.
    pub until: u64,
    pub cause: Cause,
    pub detail: String,
}

/// A provider the fallback tried in this turn and why it failed.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Tried {
    /// The model's display name as the harness offers it.
    pub name: String,
    pub cause: Cause,
    pub detail: String,
    /// Unix seconds the provider rests until.
    pub until: u64,
}

impl Tried {
    /// "UNTIL 14:20": when it is tried again.
    pub fn rest(&self) -> String {
        let at = chrono::DateTime::from_timestamp(self.until as i64, 0).map(|t| t.with_timezone(&chrono::Local).format("%H:%M").to_string()).unwrap_or_default();
        i18n::tf("cool_until", at)
    }
}

#[derive(Default)]
pub(crate) struct Fallback {
    cool: BTreeMap<String, Cool>,
    /// The prompt the tries belong to, and the providers that refused it.
    prompt: Option<String>,
    tried: Vec<(String, Tried)>,
    /// The model last switched to before that prompt: a harness that keeps its old model is not asked
    /// again for the same prompt.
    preferred: Option<String>,
}

/// How long a provider rests after a refusal: until the reset the error names, else an hour; five
/// minutes after a server error.
fn rest(off: &Offline) -> Duration {
    off.reset.unwrap_or(if off.cause == Cause::Server { COOL_SERVER } else { COOL })
}

/// The model the session should use, if not `current`: the first that is on in the chain, offered by the
/// harness, whose provider is not blocked. Only when `current` is listed (on or off) or its provider is
/// blocked: a model the user picked by hand that is not listed stays while it works.
pub(crate) fn pick(chain: &Chain, offered: &[String], current: &str, blocked: &dyn Fn(&str) -> bool) -> Option<String> {
    let listed = chain.models.iter().chain(&chain.off).any(|m| m == current);
    if !listed && !blocked(provider(current)) {
        return None;
    }
    chain.models.iter().find(|m| offered.contains(m) && !blocked(provider(m))).filter(|m| *m != current).cloned()
}

impl Fallback {
    pub fn load() -> Self {
        let v: Value = std::fs::read_to_string(state_path()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
        let cool = v["cool"]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(p, c)| {
                let text = |k: &str| c[k].as_str().unwrap_or("").to_string();
                let cool = Cool { name: text("name"), until: c["until"].as_u64()?, cause: Cause::from_id(c["cause"].as_str()?)?, detail: text("detail") };
                Some((p.clone(), cool))
            })
            .collect();
        Self { cool, ..Default::default() }
    }

    fn save(&self) {
        let cool: Map<String, Value> = self.cool.iter().map(|(p, c)| (p.clone(), json!({ "name": c.name, "until": c.until, "cause": c.cause.id(), "detail": c.detail }))).collect();
        let path = state_path();
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(path, serde_json::to_string_pretty(&json!({ "cool": cool })).unwrap_or_default());
    }

    /// A prompt goes out: tries of another prompt are forgotten.
    pub fn begin(&mut self, text: &str) {
        if self.prompt.as_deref() != Some(text) {
            self.prompt = Some(text.to_string());
            self.tried.clear();
            self.preferred = None;
        }
    }

    /// RETRY: the same prompt, every provider may try it again (cool-downs still apply to the order).
    pub fn new_chance(&mut self) {
        self.tried.clear();
        self.cool.clear();
        self.save();
    }

    fn cooling(&self, p: &str, at: u64) -> bool {
        self.cool.get(p).map_or(false, |c| c.until > at)
    }

    /// Is the provider out for `text`: cooling down, or already refused that prompt?
    fn blocked(&self, p: &str, text: Option<&str>, at: u64) -> bool {
        self.cooling(p, at) || (text.is_some() && text == self.prompt.as_deref() && self.tried.iter().any(|(tp, _)| tp == p))
    }

    /// The provider of `model` refused at `at`: it rests and it is out for this turn.
    fn note(&mut self, model: &str, name: &str, off: &Offline, at: u64) {
        let p = provider(model).to_string();
        let until = at + rest(off).as_secs().max(1);
        self.cool.insert(p.clone(), Cool { name: name.to_string(), until, cause: off.cause, detail: off.detail.clone() });
        self.tried.retain(|(tp, _)| *tp != p);
        self.tried.push((p, Tried { name: name.to_string(), cause: off.cause, detail: off.detail.clone(), until }));
    }

    /// What the offline state lists: the providers this turn tried, then the others still resting.
    fn failures(&self, at: u64) -> Vec<Tried> {
        let rest = self.cool.iter().filter(|(p, c)| c.until > at && !self.tried.iter().any(|(tp, _)| tp == *p));
        self.tried.iter().map(|(_, t)| t.clone()).chain(rest.map(|(_, c)| Tried { name: c.name.clone(), cause: c.cause, detail: c.detail.clone(), until: c.until })).collect()
    }

    fn refused(&mut self, model: &str, name: &str, off: &Offline) {
        self.note(model, name, off, now());
        self.save();
    }
}

impl Shell {
    fn model_option(&self) -> Option<&crate::settings::ConfigOption> {
        self.config.iter().find(|o| o.id == "model")
    }

    fn model_display(&self, value: &str) -> String {
        self.model_option().and_then(|o| o.options.iter().find(|(v, _)| v == value)).map_or_else(|| value.to_string(), |(_, n)| n.clone())
    }

    /// The model the chain wants instead of `current` for the prompt `text` (None: keep it).
    pub(crate) fn chain_model(&self, current: &str, text: Option<&str>) -> Option<String> {
        let offered: Vec<String> = self.model_option()?.options.iter().map(|(v, _)| v.clone()).collect();
        let at = now();
        pick(&load_chain(), &offered, current, &|p| self.fallback.blocked(p, text, at))
    }

    /// Before the next queued prompt: a preferred provider whose cool-down ended takes over again, and a
    /// cooling one hands over. True when the model is changing (the prompt waits for it).
    pub(crate) fn prefer_model(&mut self, text: &str) -> bool {
        let Some(current) = self.model_option().map(|o| o.current.clone()) else { return false };
        let Some(next) = self.chain_model(&current, Some(text)) else { return false };
        self.fallback.begin(text);
        if self.fallback.preferred.as_deref() == Some(next.as_str()) {
            return false;
        }
        self.fallback.preferred = Some(next.clone());
        log::info!("[fallback] {current} -> {next} before the prompt");
        self.set_config("model", &next, false);
        self.quiet_notice(&i18n::tf("fallback_back", self.model_display(&next)));
        true
    }

    /// The provider refused the turn: the next one in the list takes the same prompt, or, with none
    /// left, the agent goes offline with what each provider said.
    pub(crate) fn refused(&mut self, mut off: Offline) {
        let text = self.last_prompt.as_ref().map(|(_, t)| t.clone());
        if let Some(t) = &text {
            self.fallback.begin(t);
        }
        let current = self.model_option().map(|o| o.current.clone()).unwrap_or_default();
        if !current.is_empty() {
            let name = self.model_display(&current);
            self.fallback.refused(&current, &name, &off);
        }
        let next = (!current.is_empty()).then(|| self.chain_model(&current, text.as_deref())).flatten();
        match (next, self.last_prompt.clone()) {
            (Some(next), Some((kind, text))) => {
                log::warn!("[fallback] {current} refused ({:?}: {}), switching to {next}", off.cause, off.detail);
                self.end_refused_turn();
                self.set_config("model", &next, false);
                if !self.queue.iter().any(|(_, t)| *t == text) {
                    self.queue.push_front((kind, text));
                }
                let verb = i18n::t(match off.cause {
                    Cause::Quota => "fallback_quota",
                    Cause::Balance => "fallback_balance",
                    Cause::Auth => "fallback_auth",
                    Cause::Server => "fallback_server",
                });
                let line = verb.replacen("{}", &self.model_display(&next), 1).replacen("{}", &self.model_display(&current), 1);
                self.quiet_notice(&line);
            }
            _ => {
                off.tried = self.fallback.failures(now());
                self.go_offline(off);
            }
        }
    }

    /// A low notification: a toast without a sound, kept in the history.
    fn quiet_notice(&mut self, text: &str) {
        self.agent_notice(&json!({ "text": text, "level": "quiet" }).to_string());
    }

    /// The refused turn ends quietly (its prompt goes out again on the next model).
    fn end_refused_turn(&mut self) {
        if self.state == crate::AgentState::Thinking {
            if let (Some(agent), Some(sid)) = (self.agent.as_mut(), self.session_id.clone()) {
                agent.notify("session/cancel", json!({ "sessionId": sid }));
            }
        }
        self.pending.retain(|_, p| !matches!(p, crate::Pending::Prompt));
        self.streaming = None;
        self.end_building();
        self.state = crate::AgentState::Idle;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn chain_file() {
        let v: Value = serde_json::from_str(
            r#"{"chain":[{"model":"opencode/a-free","on":true},{"model":"openrouter/x/y","on":false},{"model":"ollama/llama3.2:3b"},{"model":"bad"}],"local_url":"http://127.0.0.1:8080/v1"}"#,
        )
        .unwrap();
        let c = parse_chain(&v);
        assert_eq!(c.models, s(&["opencode/a-free", "ollama/llama3.2:3b"]));
        assert_eq!(c.off, s(&["openrouter/x/y"]));
        let cfg: Value = serde_json::from_str(&local_config(&c).unwrap()).unwrap();
        assert_eq!(cfg["provider"]["ollama"]["options"]["baseURL"], "http://127.0.0.1:8080/v1");
        assert!(cfg["provider"]["ollama"]["models"]["llama3.2:3b"].is_object());
        assert_eq!(local_config(&Chain { models: s(&["opencode/a"]), ..Default::default() }), None);
        assert_eq!(provider("openrouter/x/y"), "openrouter");
    }

    #[test]
    fn picks_next_unblocked() {
        let chain = Chain { models: s(&["opencode/a", "opencode-go/b", "openrouter/c", "ollama/d"]), off: s(&["anthropic/off"]), local_url: None };
        let offered = s(&["opencode/a", "opencode-go/b", "ollama/d", "anthropic/manual", "anthropic/off"]);
        let none = |_: &str| false;
        // Healthy and first: stay.
        assert_eq!(pick(&chain, &offered, "opencode/a", &none), None);
        // A is out: B. B out too: openrouter is not offered (no key), so the local model.
        assert_eq!(pick(&chain, &offered, "opencode/a", &|p| p == "opencode"), Some("opencode-go/b".into()));
        assert_eq!(pick(&chain, &offered, "opencode-go/b", &|p| p != "ollama"), Some("ollama/d".into()));
        // All out: nothing left.
        assert_eq!(pick(&chain, &offered, "ollama/d", &|_| true), None);
        // Back to the preferred one when its cool-down ended.
        assert_eq!(pick(&chain, &offered, "ollama/d", &none), Some("opencode/a".into()));
        // A hand-picked model outside the list stays while it works, falls back when refused.
        assert_eq!(pick(&chain, &offered, "anthropic/manual", &none), None);
        assert_eq!(pick(&chain, &offered, "anthropic/manual", &|p| p == "anthropic"), Some("opencode/a".into()));
        // A model the user turned off hands over.
        assert_eq!(pick(&chain, &offered, "anthropic/off", &none), Some("opencode/a".into()));
        // No list: nothing to fall back to.
        assert_eq!(pick(&Chain::default(), &offered, "opencode/a", &|_| true), None);
    }

    #[test]
    fn one_try_per_provider_per_turn() {
        let off = |cause, reset| Offline { cause, detail: "Free usage limit reached".into(), reset, tried: Vec::new() };
        let mut f = Fallback::default();
        f.begin("hello");
        f.note("opencode/a", "A", &off(Cause::Quota, Some(Duration::from_secs(120))), 1_000);
        assert!(f.cooling("opencode", 1_119) && !f.cooling("opencode", 1_120));
        // Refused this prompt: out for it even after its rest; the next prompt may use it again.
        assert!(f.blocked("opencode", Some("hello"), 2_000));
        assert!(!f.blocked("opencode", Some("next"), 2_000));
        f.begin("hello");
        assert_eq!(f.tried.len(), 1);
        assert_eq!(f.tried[0].1.until, 1_120);
        // Offline lists this turn's refusals, then the providers still resting from earlier turns.
        f.begin("next");
        assert!(f.tried.is_empty());
        f.note("ollama/d", "D", &off(Cause::Server, None), 1_000);
        let names: Vec<String> = f.failures(1_100).into_iter().map(|t| t.name).collect();
        assert_eq!(names, vec!["D".to_string(), "A".to_string()]);
        assert_eq!(f.failures(5_000).len(), 1);
        // No reset in the error: an hour; a server error: five minutes.
        assert_eq!(rest(&off(Cause::Quota, None)).as_secs(), 3600);
        assert_eq!(rest(&off(Cause::Auth, None)).as_secs(), 3600);
        assert_eq!(rest(&off(Cause::Server, None)).as_secs(), 300);
    }
}
