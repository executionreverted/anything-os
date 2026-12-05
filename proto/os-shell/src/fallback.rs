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
//! Models by task (`"tasks"` in the same file, Settings > Agent > MODELS BY TASK): each kind of turn
//! (the user's conversation, the shell's own messages, background reviews, the workspace composer) has
//! a rule: a model of its own or the provider list, and "free only". A free model is one marked
//! `"free"` in the list (Settings writes it), else a local model or an id ending in "-free" / ":free".
//! Before each turn the session moves to the model its rule wants (only when it differs); a turn that
//! is not the user's moves back before the next user turn. With "free only", the fallback for that
//! turn only goes through free models, and a turn other than the user's with no free model left is
//! skipped.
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
    /// The listed models (on or off) that cost nothing.
    pub free: Vec<String>,
    pub local_url: Option<String>,
    /// Rules saved per task id; a task without one has its default.
    pub tasks: BTreeMap<String, Rule>,
}

/// The kinds of turn a rule can be set for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Task {
    /// The user's messages.
    Chat,
    /// The shell's own messages (the greeting at boot and after a restart).
    System,
    /// Heartbeat and the new-day review.
    Background,
    /// The workspace composer's sessions.
    Composer,
    /// Automations' agent prompts (rules.rs).
    Automation,
}

impl Task {
    pub fn of(kind: crate::PromptKind) -> Task {
        match kind {
            crate::PromptKind::User => Task::Chat,
            crate::PromptKind::Os => Task::System,
            crate::PromptKind::Heartbeat | crate::PromptKind::Away => Task::Background,
            crate::PromptKind::Rule(task) => task,
        }
    }

    /// How the history names a skipped turn of this task.
    fn title(self) -> &'static str {
        i18n::t(match self {
            Task::Chat => "task_name_chat",
            Task::System => "task_name_system",
            Task::Background => "task_name_background",
            Task::Composer => "task_name_composer",
            Task::Automation => "task_name_automation",
        })
    }

    pub(crate) fn id(self) -> &'static str {
        match self {
            Task::Chat => "chat",
            Task::System => "system",
            Task::Background => "background",
            Task::Composer => "composer",
            Task::Automation => "automation",
        }
    }
}

/// Which model a kind of turn uses: its own (None: the provider list), and whether only free models.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Rule {
    pub model: Option<String>,
    pub free_only: bool,
}

/// Free by its name when the list doesn't say: a local model, or a free tier id.
fn free_by_name(model: &str) -> bool {
    provider(model) == LOCAL || model.ends_with("-free") || model.ends_with(":free")
}

impl Chain {
    pub fn is_free(&self, model: &str) -> bool {
        let listed = self.models.iter().chain(&self.off).any(|m| m == model);
        if listed { self.free.iter().any(|m| m == model) } else { free_by_name(model) }
    }

    /// The list a background prompt falls back through: the free models that are on.
    fn free_only(&self) -> Chain {
        let (models, paid): (Vec<String>, Vec<String>) = self.models.iter().cloned().partition(|m| self.is_free(m));
        Chain { models, off: self.off.iter().cloned().chain(paid).collect(), free: self.free.clone(), local_url: self.local_url.clone(), tasks: BTreeMap::new() }
    }

    /// The rule of a task: saved, else the provider list, free only for everything but the user's turns.
    pub fn rule(&self, task: Task) -> Rule {
        self.tasks.get(task.id()).cloned().unwrap_or(Rule { model: None, free_only: task != Task::Chat })
    }
}

pub(crate) fn parse_chain(v: &Value) -> Chain {
    let (mut models, mut off, mut free) = (Vec::new(), Vec::new(), Vec::new());
    for e in v["chain"].as_array().into_iter().flatten() {
        if let Some(m) = e["model"].as_str().filter(|m| m.contains('/')) {
            if e["free"].as_bool().unwrap_or_else(|| free_by_name(m)) {
                free.push(m.to_string());
            }
            if e["on"].as_bool().unwrap_or(true) { &mut models } else { &mut off }.push(m.to_string());
        }
    }
    let tasks = v["tasks"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(id, r)| (id.clone(), Rule { model: r["model"].as_str().filter(|m| m.contains('/')).map(str::to_string), free_only: r["free_only"].as_bool().unwrap_or(false) }))
        .collect();
    Chain { models, off, free, local_url: v["local_url"].as_str().map(str::to_string), tasks }
}

/// `providers.json` with the rule of `task` set to `model` ("free only" when the model is free, so a
/// free pick keeps the rule's money guard and a paid pick is allowed). Other keys stay as they are.
pub(crate) fn with_task_model(mut v: Value, task: Task, model: &str, free: bool) -> Value {
    if !v.is_object() {
        v = json!({});
    }
    if !v["tasks"].is_object() {
        v["tasks"] = json!({});
    }
    v["tasks"][task.id()] = json!({ "model": model, "free_only": free });
    v
}

/// Saves the model a kind of turn (not the user's conversation) runs on, from the model-error modal
/// (modelerr.rs): the user's providers.json, started from the image's when the user has none.
pub(crate) fn save_task_model(task: Task, model: &str) -> Result<(), String> {
    let read = |p: PathBuf| std::fs::read_to_string(p).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok());
    let base = read(chain_path()).or_else(|| read(PathBuf::from("/etc/os/providers.json"))).unwrap_or_else(|| json!({}));
    let free = parse_chain(&base).is_free(model);
    let out = with_task_model(base, task, model, free);
    let path = chain_path();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_string_pretty(&out).unwrap_or_default()).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &path).map_err(|e| e.to_string())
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
    /// The model a turn other than the user's moved away from, back before the next user turn.
    restore: Option<String>,
}

/// How long a provider rests after a refusal: until the reset the error names, else an hour; five
/// minutes after a server error.
pub(crate) fn rest(off: &Offline) -> Duration {
    // A rate limit, a network failure or a server error passes soon; a spent quota, an empty balance, a
    // refused key or an unknown model does not.
    off.reset.unwrap_or(if matches!(off.cause, Cause::Server | Cause::RateLimit | Cause::Network) { COOL_SERVER } else { COOL })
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

/// The model a turn under `rule` runs on: Ok(None) keeps `current`, Ok(Some) switches, Err: "free
/// only" and no free model is available. The rule's own model when the harness offers it, it is not
/// resting and it fits "free only"; else the provider list (only its free models with "free only",
/// where a free `current` that is not resting stays).
pub(crate) fn route(chain: &Chain, rule: &Rule, offered: &[String], current: &str, blocked: &dyn Fn(&str) -> bool) -> Result<Option<String>, ()> {
    let usable = |m: &str| offered.iter().any(|o| o == m) && !blocked(provider(m)) && (!rule.free_only || chain.is_free(m));
    if let Some(m) = rule.model.as_deref().filter(|m| usable(m)) {
        return Ok((m != current).then(|| m.to_string()));
    }
    if !rule.free_only {
        return Ok(pick(chain, offered, current, blocked));
    }
    if usable(current) {
        return Ok(None);
    }
    chain.free_only().models.into_iter().find(|m| usable(m)).map(Some).ok_or(())
}

/// The history's line for a skipped turn: why, and when the first free model is back (local time).
pub(crate) fn skipped_line(task: Task, rest: Option<(&str, &str)>) -> String {
    match rest {
        Some((detail, at)) => i18n::t("skipped_resting").replacen("{}", task.title(), 1).replacen("{}", detail, 1).replacen("{}", at, 1),
        None => i18n::tf("skipped_none", task.title()),
    }
}

/// What the queue does with its next prompt.
#[derive(Debug, PartialEq)]
pub(crate) enum Next {
    Send,
    /// The model is changing; the prompt waits for it.
    Wait,
    /// A turn other than the user's with no free model while its rule says free only: dropped.
    Skip,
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

    pub(crate) fn cooling(&self, p: &str, at: u64) -> bool {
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
    pub(crate) fn model_option(&self) -> Option<&crate::settings::ConfigOption> {
        self.config.iter().find(|o| o.id == "model")
    }

    pub(crate) fn model_display(&self, value: &str) -> String {
        self.model_option().and_then(|o| o.options.iter().find(|(v, _)| v == value)).map_or_else(|| value.to_string(), |(_, n)| n.clone())
    }

    pub(crate) fn offered(&self) -> Vec<String> {
        self.model_option().map(|o| o.options.iter().map(|(v, _)| v.clone()).collect()).unwrap_or_default()
    }

    /// The model a refused turn falls back to instead of `current` (None: none left); with "free only"
    /// through free models alone.
    pub(crate) fn chain_model(&self, current: &str, text: Option<&str>, free_only: bool) -> Option<String> {
        let at = now();
        let chain = if free_only { load_chain().free_only() } else { load_chain() };
        pick(&chain, &self.offered(), current, &|p| self.fallback.blocked(p, text, at))
    }

    /// The model a new session starts on (None: keep `current`). Its first turn is the shell's greeting,
    /// so the system messages' rule applies; the model the user's turns want comes back before the
    /// first of them.
    pub(crate) fn session_model(&mut self, current: &str) -> Option<String> {
        let chain = load_chain();
        let at = now();
        let offered = self.offered();
        let blocked = |p: &str| self.fallback.cooling(p, at);
        let chat = route(&chain, &chain.rule(Task::Chat), &offered, current, &blocked).ok().flatten().unwrap_or_else(|| current.to_string());
        let system = route(&chain, &chain.rule(Task::System), &offered, &chat, &blocked).ok().flatten();
        self.fallback.restore = system.is_some().then(|| chat.clone());
        let start = system.unwrap_or(chat);
        (start != current).then_some(start)
    }

    /// Before the next queued prompt: the session moves to the model the turn's task wants (a user turn
    /// first gets back the model another task moved away from); a turn other than the user's with no
    /// free model allowed is skipped.
    pub(crate) fn prefer_model(&mut self, text: &str, kind: crate::PromptKind) -> Next {
        let Some(current) = self.model_option().map(|o| o.current.clone()) else { return Next::Send };
        let task = Task::of(kind);
        let chain = load_chain();
        let rule = chain.rule(task);
        let at = now();
        let offered = self.offered();
        let back = match task {
            Task::Chat if rule.model.is_none() => self.fallback.restore.take().filter(|m| *m != current && offered.contains(m) && !self.fallback.cooling(provider(m), at)),
            Task::Chat => {
                self.fallback.restore = None;
                None
            }
            _ => None,
        };
        // Moving back after other work is silent; a preferred model whose rest ended is announced.
        let announce = task == Task::Chat && back.is_none();
        // On battery background work stays off a local model on the discrete GPU (powermodels.rs).
        let local_off = crate::powermodels::local_blocked_now(task);
        let blocked = |p: &str| self.fallback.blocked(p, Some(text), at) || (local_off && p == LOCAL);
        let next = match back.map(|m| Ok(Some(m))).unwrap_or_else(|| route(&chain, &rule, &offered, &current, &blocked)) {
            Ok(next) => next,
            Err(()) if task == Task::Chat => None,
            Err(()) => {
                log::info!("[fallback] {:?} turn skipped: free only and no free model available (on {current})", task);
                self.turn_skipped(task);
                return Next::Skip;
            }
        };
        let Some(next) = next else { return Next::Send };
        self.fallback.begin(text);
        if self.fallback.preferred.as_deref() == Some(next.as_str()) {
            return Next::Send;
        }
        self.fallback.preferred = Some(next.clone());
        if task != Task::Chat && self.fallback.restore.is_none() {
            self.fallback.restore = Some(current.clone());
        }
        log::info!("[fallback] {current} -> {next} before a {:?} turn", task);
        self.set_config("model", &next, false);
        if announce {
            self.quiet_notice(&i18n::tf("fallback_back", self.model_display(&next)));
        }
        Next::Wait
    }

    /// The model a workspace composer session uses under its rule, starting from `want` (the user's
    /// model); None: free only and no free model, the turn does not run.
    pub(crate) fn composer_model(&self, options: &[crate::settings::ConfigOption], want: Option<&str>) -> Option<String> {
        let model = options.iter().find(|o| o.id == "model")?;
        let offered: Vec<String> = model.options.iter().map(|(v, _)| v.clone()).collect();
        let current = want.filter(|w| offered.iter().any(|o| o == w)).unwrap_or(&model.current);
        let chain = load_chain();
        let at = now();
        // A provider that refused the composer rests for the composer (composer.rs) even while it still
        // serves the user's own turns.
        let blocked = |p: &str| self.fallback.cooling(p, at) || self.composer.resting(p, at);
        match route(&chain, &chain.rule(Task::Composer), &offered, current, &blocked) {
            Ok(next) => Some(next.unwrap_or_else(|| current.to_string())),
            Err(()) => None,
        }
    }

    /// The provider refused the turn: the next one in the list takes the same prompt, or, with none
    /// left, a user turn leaves the agent offline with what each provider said.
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
        let task = self.last_prompt.as_ref().map_or(Task::Chat, |(k, _)| Task::of(*k));
        let free_only = load_chain().rule(task).free_only;
        let next = (!current.is_empty()).then(|| self.chain_model(&current, text.as_deref(), free_only)).flatten();
        match (next, self.last_prompt.clone()) {
            (Some(next), Some((kind, text))) => {
                // A turn that ran tools may have changed things: the same prompt again would do them
                // twice, so the next model only takes the next prompt and the user is told.
                let resend = !self.live.acted;
                log::warn!("[fallback] {current} refused ({:?}: {}), switching to {next}{}", off.cause, off.detail, if resend { "" } else { "; the turn had run tools, not sent again" });
                self.end_refused_turn();
                self.set_config("model", &next, false);
                if resend && !self.queue.iter().any(|(_, t)| *t == text) {
                    self.queue.push_front((kind, text));
                }
                let line = refusal_line(off.cause, &self.model_display(&next), &self.model_display(&current), !resend);
                self.quiet_notice(&line);
            }
            // Work other than the user's that found no model ends quietly: the user's model may still work.
            _ if task != Task::Chat => {
                log::warn!("[fallback] {task:?} turn dropped: {current} refused ({:?}: {}) and no other model is allowed", off.cause, off.detail);
                self.end_refused_turn();
                self.turn_skipped(task);
                // An automation's or a review's turn the model failed: the modal (or a Queue ticket)
                // says what was affected and offers another model for that kind of turn.
                self.raise_model_error(task, &current, &off, None, None);
            }
            _ => {
                off.tried = self.fallback.failures(now());
                self.go_offline(off);
            }
        }
    }

    /// A turn other than the user's did not run for want of a free model: a quiet line in the history,
    /// with the reason of the free provider back first and when.
    pub(crate) fn turn_skipped(&mut self, task: Task) {
        let chain = load_chain();
        let at = now();
        let rest = self
            .fallback
            .cool
            .iter()
            .filter(|(p, c)| c.until > at && chain.free.iter().any(|m| provider(m) == p.as_str()))
            .min_by_key(|(_, c)| c.until)
            .map(|(_, c)| (c.detail.clone(), chrono::DateTime::from_timestamp(c.until as i64, 0).map(|t| t.with_timezone(&chrono::Local).format("%H:%M").to_string()).unwrap_or_default()));
        let line = skipped_line(task, rest.as_ref().map(|(d, t)| (d.as_str(), t.as_str())));
        self.file_quiet(line);
    }

    /// A low notification: a toast without a sound, kept in the history.
    fn quiet_notice(&mut self, text: &str) {
        self.agent_notice(&json!({ "text": text, "level": "quiet" }).to_string());
    }

    /// The refused turn ends quietly: cancelled, and a prompt sent again on the next model waits until
    /// the harness ended it (main.rs `abandon_turn`).
    fn end_refused_turn(&mut self) {
        self.abandon_turn();
        self.state = crate::AgentState::Idle;
    }
}

/// The notice of a refused turn: the model it switched to and why; `partway`: the turn had run tools
/// and is not sent again.
fn refusal_line(cause: Cause, next: &str, current: &str, partway: bool) -> String {
    let verb = i18n::t(match cause {
        Cause::Quota => "fallback_quota",
        Cause::RateLimit => "fallback_rate",
        Cause::Balance => "fallback_balance",
        Cause::Auth => "fallback_auth",
        Cause::NotFound => "fallback_not_found",
        Cause::Network => "fallback_network",
        Cause::Server => "fallback_server",
    });
    let line = verb.replacen("{}", next, 1).replacen("{}", current, 1);
    if partway { format!("{line}. {}", i18n::t("fallback_partway")) } else { line }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn local_model_ids_keep_slash_and_at() {
        let v: Value = serde_json::from_str(
            r#"{"chain":[{"model":"ollama/zai-org/glm-4.7-flash","on":true},{"model":"ollama/qwen3.8-27b@q4_k_m","on":true}],"local_url":"http://box.lan:1234/v1"}"#,
        )
        .unwrap();
        let c = parse_chain(&v);
        assert_eq!(c.models, s(&["ollama/zai-org/glm-4.7-flash", "ollama/qwen3.8-27b@q4_k_m"]));
        assert!(c.models.iter().all(|m| provider(m) == LOCAL), "the provider is cut at the first slash");
        let cfg: Value = serde_json::from_str(&local_config(&c).unwrap()).unwrap();
        let models = &cfg["provider"]["ollama"]["models"];
        assert_eq!(models["zai-org/glm-4.7-flash"]["name"], "zai-org/glm-4.7-flash");
        assert!(models["qwen3.8-27b@q4_k_m"].is_object());
        assert_eq!(cfg["provider"]["ollama"]["options"]["baseURL"], "http://box.lan:1234/v1");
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
        assert_eq!(c.free, s(&["opencode/a-free", "ollama/llama3.2:3b"]));
        let cfg: Value = serde_json::from_str(&local_config(&c).unwrap()).unwrap();
        assert_eq!(cfg["provider"]["ollama"]["options"]["baseURL"], "http://127.0.0.1:8080/v1");
        assert!(cfg["provider"]["ollama"]["models"]["llama3.2:3b"].is_object());
        assert_eq!(local_config(&Chain { models: s(&["opencode/a"]), ..Default::default() }), None);
        assert_eq!(provider("openrouter/x/y"), "openrouter");
    }

    #[test]
    fn picks_next_unblocked() {
        let chain = Chain { models: s(&["opencode/a", "opencode-go/b", "openrouter/c", "ollama/d"]), off: s(&["anthropic/off"]), ..Default::default() };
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
    fn routes_by_task() {
        let v: Value = serde_json::from_str(
            r#"{"chain":[{"model":"anthropic/sonnet","on":true},{"model":"opencode/big-pickle","on":true,"free":true},{"model":"opencode-go/b-free","on":true,"free":false},{"model":"ollama/d","on":true}],
                "tasks":{"chat":{"model":"openai/gpt","free_only":false},"composer":{"model":null,"free_only":false}}}"#,
        )
        .unwrap();
        let chain = parse_chain(&v);
        // The file's mark wins over the name; unlisted models go by their name.
        assert!(chain.is_free("opencode/big-pickle") && !chain.is_free("opencode-go/b-free") && !chain.is_free("anthropic/sonnet"));
        assert!(chain.is_free("openrouter/x:free") && !chain.is_free("openai/gpt"));
        // Saved rules, and the defaults: the list, free only for everything but the user's turns.
        assert_eq!(chain.rule(Task::Chat), Rule { model: Some("openai/gpt".into()), free_only: false });
        assert_eq!(chain.rule(Task::Composer), Rule { model: None, free_only: false });
        assert_eq!(chain.rule(Task::Background), Rule { model: None, free_only: true });
        assert_eq!(parse_chain(&Value::Null).rule(Task::Chat), Rule { model: None, free_only: false });
        let offered = s(&["anthropic/sonnet", "opencode/big-pickle", "opencode-go/b-free", "ollama/d", "openai/gpt"]);
        let none = |_: &str| false;
        let free = Rule { model: None, free_only: true };
        // Free only on a paid model (listed or picked by hand): the first free one; a free one stays.
        assert_eq!(route(&chain, &free, &offered, "anthropic/sonnet", &none), Ok(Some("opencode/big-pickle".into())));
        assert_eq!(route(&chain, &free, &offered, "openai/gpt", &none), Ok(Some("opencode/big-pickle".into())));
        assert_eq!(route(&chain, &free, &offered, "ollama/d", &none), Ok(None));
        assert_eq!(route(&chain, &free, &offered, "opencode/big-pickle", &|p| p == "opencode"), Ok(Some("ollama/d".into())));
        assert_eq!(route(&chain, &free, &offered, "anthropic/sonnet", &|p| p != "anthropic"), Err(()));
        // A rule's own model, unless it rests (then the list) or is paid under free only.
        let chat = chain.rule(Task::Chat);
        assert_eq!(route(&chain, &chat, &offered, "anthropic/sonnet", &none), Ok(Some("openai/gpt".into())));
        assert_eq!(route(&chain, &chat, &offered, "openai/gpt", &none), Ok(None));
        assert_eq!(route(&chain, &chat, &offered, "openai/gpt", &|p| p == "openai"), Ok(Some("anthropic/sonnet".into())));
        let paid_free_only = Rule { model: Some("openai/gpt".into()), free_only: true };
        assert_eq!(route(&chain, &paid_free_only, &offered, "openai/gpt", &none), Ok(Some("opencode/big-pickle".into())));
        // The list without free only keeps a hand-picked model that works.
        assert_eq!(route(&chain, &Rule { model: None, free_only: false }, &offered, "openai/gpt", &none), Ok(None));
        // A refused free-only turn falls back through free models only.
        assert_eq!(pick(&chain.free_only(), &offered, "opencode/big-pickle", &|p| p == "opencode"), Some("ollama/d".into()));
        assert_eq!(pick(&chain.free_only(), &offered, "ollama/d", &|p| p == "ollama" || p == "opencode"), None);
    }

    #[test]
    fn a_refusal_after_tools_says_the_turn_stopped_partway() {
        let resent = refusal_line(Cause::Quota, "B", "A", false);
        assert_eq!(resent, i18n::t("fallback_quota").replacen("{}", "B", 1).replacen("{}", "A", 1));
        let partway = refusal_line(Cause::Quota, "B", "A", true);
        assert!(partway.starts_with(&resent) && partway.ends_with(i18n::t("fallback_partway")), "{partway}");
    }

    #[test]
    fn skipped_lines() {
        let t = i18n::t;
        assert_eq!(skipped_line(Task::Background, None), t("skipped_none").replacen("{}", t("task_name_background"), 1));
        let line = skipped_line(Task::Composer, Some(("Free usage limit reached", "06:17")));
        assert!(line.contains(t("task_name_composer")) && line.contains("Free usage limit reached") && line.contains("06:17"), "{line}");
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
