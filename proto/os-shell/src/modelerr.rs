//! The model-error modal: one place that says a model or its provider failed a turn, why, what it
//! affected, and what can be done about it. Every kind of turn lands here when its provider refuses
//! (offline.rs `Cause`): the user's conversation once the provider fallback has nothing left
//! (offline.rs `go_offline`), the shell's own and background turns and automations that found no other
//! model (fallback.rs `refused`), and the workspace composer (composer.rs).
//!
//! It is an Island top segment, drawn like the permission ask: the title "<model> couldn't answer", the
//! cause in plain words ("Free usage limit reached on OpenCode Zen"), what was affected ("Preparing
//! the Fun workspace"), a DETAILS disclosure with the provider's own words (redacted: no ids, keys or
//! URL paths), then icon-first keys that fit the cause:
//! - another model: up to three listed models (providers.json) the harness offers whose provider is not
//!   resting, and for every turn but the user's own, "Use the main agent's model". A pick is saved for
//!   that kind of turn (the user's model for the conversation, the task's rule otherwise) and the turn
//!   runs again;
//! - RETRY (Enter): the same turn again, every provider gets a new chance;
//! - SIGN IN (the Agents app's accounts) for a refused key, BILLING (the provider's page) for an empty
//!   balance; the shell never handles a key itself;
//! - NOT NOW (Esc): closes it.
//!
//! It pops at most once per cause and kind of turn in `QUIET`, and only while the user is there (not
//! away, locked, under the screensaver or the ambient face, nor in a focus session). Otherwise, and
//! after NOT NOW, the failure waits as a NEEDS ticket in the Queue (queue.rs), whose ↗ opens the modal.
use crate::fallback::Task;
use crate::i18n::{self, Sentence};
use crate::island::Target;
use crate::offline::{Cause, Offline};
use crate::segments::keycap;
use crate::{style, Shell};
use gpui::{div, prelude::*, px, AnyElement, Context, MouseButton};
use os_ui::icons::{icon, Icon};
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// The same cause for the same kind of turn pops again only after this.
pub(crate) const QUIET: Duration = Duration::from_secs(30 * 60);
/// Other models offered at most.
const MODELS_MAX: usize = 3;
const PAD_X: f32 = 16.0;
const PAD_Y: f32 = 10.0;
const ROW_GAP: f32 = 6.0;
const TITLE_H: f32 = 20.0;
const LINE_H: f32 = 18.0;
const KEYS_H: f32 = 26.0;
const DETAIL_LINE_H: f32 = 14.0;
/// Characters of mono 10 px text on a detail line of the segment's width.
const DETAIL_CHARS: usize = 80;

/// What the failed turn was for.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Affected {
    /// The user's message.
    Message,
    /// Preparing a workspace (its label).
    Workspace(String),
    /// An automation (its name: "Morning brief").
    Job(String),
    /// The shell's greeting.
    System,
    /// A background review (heartbeat, the new-day review, the away summary).
    Background,
}

/// One failure.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ModelError {
    pub id: u64,
    pub task: Task,
    /// The model that failed (its harness value) and its display name.
    pub model: String,
    pub name: String,
    pub cause: Cause,
    /// The provider's words, redacted.
    pub detail: String,
    pub affected: Affected,
    /// The composer's workspace (a retry composes it).
    pub ws: Option<String>,
    /// A model already tried for this turn before this one (the composer's fallback): its name.
    pub also: Option<String>,
    /// Other models to offer: (value, display name).
    pub models: Vec<(String, String)>,
    /// The prompt of the turn that failed (RETRY sends it, not whatever went out since); None for a
    /// workspace compose (RETRY composes again).
    pub prompt: Option<(crate::PromptKind, String)>,
}

/// A key of the modal.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Key {
    /// Switch this kind of turn to the model and run it again.
    Model(String),
    /// Use the main agent's model for this kind of turn (every kind but the conversation).
    MainModel,
    Retry,
    SignIn,
    Billing,
    NotNow,
}

/// The keys for a failure, in order: other models (when another model can help), the main agent's
/// model, RETRY, SIGN IN or BILLING, NOT NOW.
pub(crate) fn keys(cause: Cause, task: Task, models: &[(String, String)], main_differs: bool) -> Vec<Key> {
    let mut out = Vec::new();
    // No network: another model is no better.
    if cause != Cause::Network {
        out.extend(models.iter().take(MODELS_MAX).map(|(v, _)| Key::Model(v.clone())));
        if task != Task::Chat && main_differs {
            out.push(Key::MainModel);
        }
    }
    out.push(Key::Retry);
    match cause {
        Cause::Auth => out.push(Key::SignIn),
        Cause::Balance => out.push(Key::Billing),
        _ => {}
    }
    out.push(Key::NotNow);
    out
}

/// The provider as people know it.
pub(crate) fn provider_name(id: &str) -> String {
    match id {
        "opencode" => "OpenCode Zen".into(),
        "opencode-go" => "OpenCode Go".into(),
        "openrouter" => "OpenRouter".into(),
        "anthropic" => "Anthropic".into(),
        "openai" => "OpenAI".into(),
        "google" => "Google".into(),
        "groq" => "Groq".into(),
        "deepseek" => "DeepSeek".into(),
        "mistral" => "Mistral".into(),
        crate::fallback::LOCAL => i18n::t("me_local").to_string(),
        other => other.to_string(),
    }
}

/// Where a provider's balance is topped up (None: the Agents app).
pub(crate) fn billing_url(provider: &str) -> Option<&'static str> {
    match provider {
        "opencode" | "opencode-go" => Some("https://opencode.ai/auth"),
        "openrouter" => Some("https://openrouter.ai/settings/credits"),
        "anthropic" => Some("https://console.anthropic.com/settings/billing"),
        "openai" => Some("https://platform.openai.com/settings/organization/billing"),
        _ => None,
    }
}

/// The cause in plain words, with the provider's name where it helps.
pub(crate) fn cause_text(cause: Cause, detail: &str, provider: &str) -> String {
    i18n::t(cause_key(cause, detail)).replace("{provider}", &provider_name(provider))
}

/// The string of a cause ("Free usage limit reached on {provider}").
fn cause_key(cause: Cause, detail: &str) -> &'static str {
    match cause {
        Cause::Quota if detail.to_lowercase().contains("free") => "me_cause_quota_free",
        Cause::Quota => "me_cause_quota",
        Cause::RateLimit => "me_cause_rate",
        Cause::Balance => "me_cause_balance",
        Cause::Auth => "me_cause_auth",
        Cause::NotFound => "me_cause_not_found",
        Cause::Network => "me_cause_network",
        Cause::Server => "me_cause_server",
    }
}

/// What the failed turn was for, as a line.
pub(crate) fn affected_text(a: &Affected) -> String {
    match a {
        Affected::Message => i18n::t("me_aff_message").to_string(),
        Affected::Workspace(name) => i18n::t("me_aff_workspace").replace("{name}", name),
        Affected::Job(name) => i18n::t("me_aff_job").replace("{name}", name),
        Affected::System => i18n::t("me_aff_system").to_string(),
        Affected::Background => i18n::t("me_aff_background").to_string(),
    }
}

/// The provider's words without what identifies an account: URLs keep their host only, and ids, keys
/// and long tokens (letters and digits together, 20 characters or more) become "…".
pub(crate) fn redact(text: &str) -> String {
    let word = |w: &str| -> String {
        let trimmed = w.trim_matches(|c: char| "()[]{}<>,;\"'".contains(c));
        if let Some(rest) = trimmed.strip_prefix("https://").or_else(|| trimmed.strip_prefix("http://")) {
            let host = rest.split(['/', '?', '#']).next().unwrap_or("");
            let host = host.rsplit_once('@').map_or(host, |(_, h)| h);
            return w.replace(trimmed, host);
        }
        let core = trimmed.trim_end_matches(['.', ':']);
        let has_digit = core.chars().any(|c| c.is_ascii_digit());
        let has_alpha = core.chars().any(|c| c.is_ascii_alphabetic());
        let tokenish = core.len() >= 20 && has_digit && has_alpha && core.chars().all(|c| c.is_ascii_alphanumeric() || "-_".contains(c));
        let keyish = ["sk-", "ses_", "wrk_", "key-", "msg_"].iter().any(|p| core.starts_with(p)) || core.contains('@');
        if tokenish || keyish {
            return w.replace(core, "…");
        }
        w.to_string()
    };
    text.split(' ').map(word).collect::<Vec<_>>().join(" ").chars().take(400).collect()
}

/// Pops of the modal so far: (task, cause) → when.
#[derive(Default)]
pub(crate) struct ModelErrors {
    pub list: Vec<ModelError>,
    /// The failure the modal shows.
    pub open: Option<u64>,
    /// The details disclosure is open.
    pub details: bool,
    popped: HashMap<(&'static str, &'static str), Instant>,
    next: u64,
}

impl ModelErrors {
    /// Should a new failure of `task` for `cause` pop the modal now? Only while the user is there,
    /// and once per cause and kind of turn in `QUIET`. A pop is remembered.
    pub(crate) fn pop(&mut self, task: Task, cause: Cause, present: bool, now: Instant) -> bool {
        if !present {
            return false;
        }
        let k = (task.id(), cause.id());
        if self.popped.get(&k).is_some_and(|at| now.duration_since(*at) < QUIET) {
            return false;
        }
        self.popped.insert(k, now);
        true
    }

    /// Keeps a failure (a newer one of the same kind of turn replaces it) and opens it when `modal`.
    pub(crate) fn add(&mut self, mut e: ModelError, modal: bool) -> u64 {
        self.next += 1;
        e.id = self.next;
        let task = e.task;
        let ws = e.ws.clone();
        if let Some(old) = self.list.iter().find(|x| x.task == task && x.ws == ws).map(|x| x.id) {
            if self.open == Some(old) {
                self.open = None;
            }
        }
        self.list.retain(|x| !(x.task == task && x.ws == ws));
        self.list.push(e);
        if modal {
            self.open = Some(self.next);
            self.details = false;
        }
        self.next
    }

    /// NOT NOW (or ✕ on its ticket): the failure goes; the quiet time of its cause starts again.
    pub(crate) fn dismiss(&mut self, id: u64, now: Instant) {
        if let Some(e) = self.list.iter().find(|e| e.id == id) {
            self.popped.insert((e.task.id(), e.cause.id()), now);
        }
        self.list.retain(|e| e.id != id);
        if self.open == Some(id) {
            self.open = None;
        }
    }

    /// The failure the modal shows.
    pub(crate) fn shown(&self) -> Option<&ModelError> {
        let id = self.open?;
        self.list.iter().find(|e| e.id == id)
    }

    pub(crate) fn get(&self, id: u64) -> Option<&ModelError> {
        self.list.iter().find(|e| e.id == id)
    }
}

impl Shell {
    /// The user is at the machine and free to be asked: not away, locked, under the screensaver or the
    /// ambient face, nor in a focus session.
    pub(crate) fn user_present(&self) -> bool {
        self.away.presence.since().is_none() && !self.away.presence.locked() && !self.away.saver_up() && !self.ambient.want && !self.focus_session.holds()
    }

    /// A turn of `task` failed on `model` because its provider refused (`off`). `ws`: the composer's
    /// workspace (name, label); `also`: a model already tried for it.
    pub(crate) fn raise_model_error(&mut self, task: Task, model: &str, off: &Offline, ws: Option<(String, String)>, also: Option<String>) {
        let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let chain = crate::fallback::load_chain();
        let offered = self.offered();
        let main = self.model_option().map(|o| o.current.clone()).unwrap_or_default();
        let models: Vec<(String, String)> = chain
            .models
            .iter()
            .filter(|m| *m != model && offered.contains(m) && (task == Task::Chat || *m != &main))
            .filter(|m| {
                let p = crate::fallback::provider(m);
                !self.fallback.cooling(p, at) && !(task == Task::Composer && self.composer.resting(p, at))
            })
            .take(MODELS_MAX)
            .map(|m| (m.clone(), self.model_display(m)))
            .collect();
        let ws_name = ws.as_ref().map(|(n, _)| n.clone());
        let affected = match (&ws, task) {
            (Some((_, label)), _) => Affected::Workspace(label.clone()),
            (None, Task::Chat) => Affected::Message,
            (None, Task::System) => Affected::System,
            (None, Task::Background) => Affected::Background,
            (None, _) => Affected::Job(self.jobs_current_name().unwrap_or_else(|| i18n::t("task_name_automation").to_string())),
        };
        let e = ModelError {
            id: 0,
            task,
            model: model.to_string(),
            name: if model.is_empty() { i18n::t("agent").to_string() } else { self.model_display(model) },
            cause: off.cause,
            detail: redact(&off.detail),
            affected,
            ws: ws_name.clone(),
            also,
            models,
            // The turn that failed is the last one that went out (a compose has its own).
            prompt: if ws_name.is_some() { None } else { self.last_prompt.clone() },
        };
        let modal = self.model_err.pop(task, off.cause, self.user_present(), Instant::now());
        log::info!("[model-error] {:?} on {model}: {:?} ({})", task, off.cause, if modal { "modal" } else { "queue" });
        self.model_err.add(e, modal);
        if task == Task::Chat {
            self.companion.error(Instant::now());
        }
        if modal {
            self.island.choices = None;
            self.fx(crate::fx::Fx::Error, None);
        }
    }

    /// The modal as the Island's top segment.
    pub(crate) fn model_error_target(&self, vw: f32) -> Option<Target> {
        let e = self.model_err.shown()?;
        let main_differs = self.main_model_differs(e);
        let has_models = keys(e.cause, e.task, &e.models, main_differs).iter().any(|k| matches!(k, Key::Model(_) | Key::MainModel));
        let detail_lines = if self.model_err.details { e.detail.chars().count().div_ceil(DETAIL_CHARS).max(1) as f32 } else { 0.0 };
        let h = 2.0 * PAD_Y
            + TITLE_H
            + ROW_GAP
            + LINE_H
            + if e.also.is_some() { ROW_GAP + LINE_H } else { 0.0 }
            + if self.model_err.details { ROW_GAP + detail_lines * DETAIL_LINE_H } else { 0.0 }
            + if has_models { ROW_GAP + KEYS_H } else { 0.0 }
            + ROW_GAP
            + KEYS_H;
        Some(Target::new((vw - 120.0).min(560.0), h, style::RADIUS))
    }

    fn main_model_differs(&self, e: &ModelError) -> bool {
        self.model_option().is_some_and(|o| !o.current.is_empty() && o.current != e.model)
    }

    /// Enter and Esc while the modal is up: RETRY and NOT NOW. True when taken.
    pub(crate) fn model_error_key(&mut self, key: &str) -> bool {
        let Some(id) = self.model_err.open else { return false };
        if self.island.top() != Some(crate::island::Top::ModelError) {
            return false;
        }
        match key {
            "enter" => self.model_error_act(id, Key::Retry),
            "escape" => self.model_error_act(id, Key::NotNow),
            _ => return false,
        }
        true
    }

    /// Runs a key of failure `id`.
    pub(crate) fn model_error_act(&mut self, id: u64, key: Key) {
        let Some(e) = self.model_err.get(id).cloned() else { return };
        let now = Instant::now();
        match key {
            Key::NotNow => self.model_err.dismiss(id, now),
            Key::Retry => {
                self.model_err.list.retain(|x| x.id != id);
                self.model_err.open = None;
                self.retry_failed_turn(&e, true);
            }
            Key::Model(m) => {
                self.model_err.list.retain(|x| x.id != id);
                self.model_err.open = None;
                self.switch_role_model(e.task, &m);
                self.retry_failed_turn(&e, false);
            }
            Key::MainModel => {
                let Some(main) = self.model_option().map(|o| o.current.clone()) else { return };
                self.model_err.list.retain(|x| x.id != id);
                self.model_err.open = None;
                self.switch_role_model(e.task, &main);
                self.retry_failed_turn(&e, false);
            }
            // The failure stays in the Queue for a RETRY once the account is fixed.
            Key::SignIn => {
                self.model_err.open = None;
                crate::apps::spawn("os-agents");
            }
            Key::Billing => {
                self.model_err.open = None;
                match billing_url(crate::fallback::provider(&e.model)) {
                    Some(url) => crate::apps::spawn(&format!("xdg-open '{url}'")),
                    None => crate::apps::spawn("os-agents"),
                }
            }
        }
        self.fx(crate::fx::Fx::MenuSelect, None);
    }

    /// A pick from the modal: the conversation's model (as the bar's model list sets it), or the model of
    /// that kind of turn in providers.json (Settings > Agent > MODELS BY TASK shows the same rule).
    pub(crate) fn switch_role_model(&mut self, task: Task, model: &str) {
        if task == Task::Chat {
            self.set_config("model", model, true);
            return;
        }
        if task == Task::Composer {
            self.composer.new_chance();
        }
        if let Err(e) = crate::fallback::save_task_model(task, model) {
            log::warn!("[model-error] saving the {} model: {e}", task.id());
        }
    }

    /// The failed turn once more: the workspace composed again, or the last prompt sent again.
    /// `fresh`: every provider gets a new chance (RETRY); a model pick keeps the rests, so the turn goes
    /// to the picked model.
    fn retry_failed_turn(&mut self, e: &ModelError, fresh: bool) {
        if let Some(ws) = e.ws.clone() {
            self.composer.new_chance();
            self.refresh_workspace(ws);
            return;
        }
        // RETRY gives every provider a new chance; a model pick keeps the rests.
        if fresh {
            self.fallback.new_chance();
        }
        // The failure may be the one that left the conversation offline.
        self.back_online();
        // That turn's own prompt: a ticket retried later must not send whatever went out since (the
        // user's last message again).
        if let Some((kind, text)) = e.prompt.clone() {
            if !self.queue.iter().any(|(_, t)| *t == text) {
                self.queue.push_front((kind, text));
            }
        }
    }

    /// The modal's content, `w` wide.
    pub(crate) fn render_model_error(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(e) = self.model_err.shown().cloned() else { return div().into_any_element() };
        let id = e.id;
        let provider = crate::fallback::provider(&e.model).to_string();
        let title = i18n::t("me_title").replace("{model}", &e.name);
        let cause = cause_text(e.cause, &e.detail, &provider);
        let main_differs = self.main_model_differs(&e);
        let all = keys(e.cause, e.task, &e.models, main_differs);
        let details = self.model_err.details;
        let mono = |size: f32, color: gpui::Rgba, text: String| div().flex_none().whitespace_nowrap().font_family(style::mono()).text_size(px(size)).text_color(color).child(text);
        // One key: an icon first, then its word; Enter and Esc carry their keycap as the permission ask's do.
        let chip = |n: usize, glyph: Icon, label: String, cap: Option<&str>, key: Key| {
            div()
                .id(("me-key", n))
                .flex_none()
                .flex()
                .items_center()
                .gap(px(6.0))
                .px(px(6.0))
                .py(px(2.0))
                .rounded(px(8.0))
                .cursor_pointer()
                .hover(|s| s.bg(style::key_hover()))
                .when_some(cap, |d, c| d.child(keycap(c)))
                .child(icon(glyph, 12.0, style::muted()))
                .child(mono(10.0, style::muted(), label.sentence()))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _e, _w, cx| {
                        this.model_error_act(id, key.clone());
                        cx.stop_propagation();
                        cx.notify();
                    }),
                )
        };
        let mut model_keys = Vec::new();
        let mut act_keys = Vec::new();
        for (n, k) in all.into_iter().enumerate() {
            match &k {
                Key::Model(v) => {
                    let name = e.models.iter().find(|(m, _)| m == v).map_or_else(|| v.clone(), |(_, n)| n.clone());
                    model_keys.push(chip(n, Icon::Bot, name, None, k));
                }
                Key::MainModel => model_keys.push(chip(n, Icon::Bot, i18n::t("me_use_main").to_string(), None, k)),
                Key::Retry => act_keys.push(chip(n, Icon::Refresh, i18n::t("me_retry").to_string(), Some("ENTER"), k)),
                Key::SignIn => act_keys.push(chip(n, Icon::User, i18n::t("me_sign_in").to_string(), None, k)),
                Key::Billing => act_keys.push(chip(n, Icon::ExternalLink, i18n::t("me_billing").to_string(), None, k)),
                Key::NotNow => act_keys.push(chip(n, Icon::Close, i18n::t("me_not_now").to_string(), Some("ESC"), k)),
            }
        }
        let has_models = !model_keys.is_empty();
        let disclosure = div()
            .id("me-details")
            .flex_none()
            .flex()
            .items_center()
            .gap(px(4.0))
            .px(px(6.0))
            .py(px(2.0))
            .rounded(px(8.0))
            .cursor_pointer()
            .hover(|s| s.bg(style::key_hover()))
            .child(mono(10.0, style::muted(), i18n::t("me_details").sentence()))
            .child(icon(if details { Icon::ChevronUp } else { Icon::ChevronDown }, 12.0, style::muted()))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _e, _w, cx| {
                    this.model_err.details = !this.model_err.details;
                    cx.stop_propagation();
                    cx.notify();
                }),
            );
        div()
            .size_full()
            .px(px(PAD_X))
            .py(px(PAD_Y))
            .flex()
            .flex_col()
            .gap(px(ROW_GAP))
            .child(
                div()
                    .h(px(TITLE_H))
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    // The title reads in ink; the orb and the strip carry the red, as for an ask.
                    .child(icon(Icon::Alert, 14.0, style::text()))
                    .child(div().flex_1().min_w_0().truncate().font_family(style::sans()).text_size(px(14.0)).text_color(style::text()).child(title))
                    .child(mono(10.0, style::muted(), affected_text(&e.affected).sentence())),
            )
            .child(
                div()
                    .h(px(LINE_H))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .child(div().flex_1().min_w_0().truncate().font_family(style::sans()).text_size(px(13.0)).text_color(style::muted()).child(cause))
                    .child(disclosure),
            )
            .when_some(e.also.clone(), |d, m| {
                d.child(div().h(px(LINE_H)).flex().items_center().child(mono(10.0, style::muted(), i18n::t("me_also_tried").replace("{model}", &m))))
            })
            .when(details, |d| {
                d.child(div().font_family(style::mono()).text_size(px(10.0)).line_height(px(DETAIL_LINE_H)).text_color(style::faint()).child(e.detail.clone()))
            })
            .when(has_models, |d| d.child(div().h(px(KEYS_H)).flex().items_center().gap(px(10.0)).children(model_keys)))
            .child(div().h(px(KEYS_H)).flex().items_center().gap(px(10.0)).children(act_keys))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(v: &[&str]) -> Vec<(String, String)> {
        v.iter().map(|s| (s.to_string(), s.to_string())).collect()
    }

    #[test]
    fn cause_to_copy() {
        assert_eq!(cause_text(Cause::Quota, "Free usage limit reached", "opencode"), "Free usage limit reached on OpenCode Zen");
        assert_eq!(cause_text(Cause::Quota, "Your OpenCode Go limit is used up", "opencode-go"), "Usage limit reached on OpenCode Go");
        assert_eq!(cause_text(Cause::Balance, "Insufficient balance", "openrouter"), "Balance is empty on OpenRouter");
        assert_eq!(cause_text(Cause::Auth, "401 Unauthorized", "anthropic"), "Sign-in expired on Anthropic");
        assert_eq!(cause_text(Cause::NotFound, "model not found", "openai"), "Model not available");
        assert_eq!(cause_text(Cause::Network, "ECONNREFUSED", "opencode"), "No network");
        assert_eq!(cause_text(Cause::RateLimit, "429", "groq"), "Too many requests to Groq; it asks to wait");
        assert_eq!(cause_text(Cause::Server, "502 Bad Gateway", "acme"), "acme is not responding");
        assert_eq!(i18n::t("me_title").replace("{model}", "DeepSeek V4.1 Flash Free"), "DeepSeek V4.1 Flash Free couldn't answer");
        assert_eq!(affected_text(&Affected::Workspace("Fun".into())), "Preparing the Fun workspace");
        assert_eq!(affected_text(&Affected::Job("Morning brief".into())), "Morning brief");
        assert_eq!(affected_text(&Affected::Message), "Your message");
    }

    #[test]
    fn every_string_has_english_and_turkish_with_the_same_slots() {
        let mut keys: Vec<&str> = crate::offline::CAUSES.iter().map(|c| cause_key(*c, "")).collect();
        keys.push(cause_key(Cause::Quota, "free"));
        keys.extend([
            "me_title", "me_aff_message", "me_aff_workspace", "me_aff_job", "me_aff_system", "me_aff_background", "me_also_tried", "me_details",
            "me_use_main", "me_retry", "me_sign_in", "me_billing", "me_not_now", "me_local", "ws_composed_fallback", "q_model_error",
        ]);
        let slots = |s: &str| {
            let mut v: Vec<String> = s.split('{').skip(1).filter_map(|p| p.split_once('}').map(|(n, _)| n.to_string())).collect();
            v.sort();
            v
        };
        for k in keys {
            let (en, tr) = crate::i18n::pair_for_test(k).unwrap_or_else(|| panic!("{k} missing"));
            assert!(!en.is_empty() && !tr.is_empty(), "{k}");
            assert_eq!(slots(en), slots(tr), "{k}: the same named slots");
        }
    }

    #[test]
    fn cause_to_actions() {
        let two = m(&["openrouter/a", "groq/b"]);
        // A spent quota: other models, RETRY, NOT NOW; the composer also gets the main agent's model.
        assert_eq!(
            keys(Cause::Quota, Task::Composer, &two, true),
            vec![Key::Model("openrouter/a".into()), Key::Model("groq/b".into()), Key::MainModel, Key::Retry, Key::NotNow]
        );
        // The conversation is the main agent: no "use the main agent's model".
        assert_eq!(keys(Cause::Quota, Task::Chat, &two, true), vec![Key::Model("openrouter/a".into()), Key::Model("groq/b".into()), Key::Retry, Key::NotNow]);
        // Same model as the main agent's: nothing to fall to.
        assert_eq!(keys(Cause::Quota, Task::Composer, &[], false), vec![Key::Retry, Key::NotNow]);
        // A refused key: SIGN IN; an empty balance: BILLING.
        assert!(keys(Cause::Auth, Task::Chat, &[], false).contains(&Key::SignIn));
        assert!(keys(Cause::Balance, Task::Automation, &[], false).contains(&Key::Billing));
        assert!(!keys(Cause::Quota, Task::Chat, &[], false).iter().any(|k| matches!(k, Key::SignIn | Key::Billing)));
        // No network: another model would fail the same way.
        assert_eq!(keys(Cause::Network, Task::Composer, &two, true), vec![Key::Retry, Key::NotNow]);
        // At most three models.
        assert_eq!(keys(Cause::NotFound, Task::Chat, &m(&["a/1", "b/2", "c/3", "d/4"]), false).iter().filter(|k| matches!(k, Key::Model(_))).count(), 3);
    }

    #[test]
    fn pops_once_per_cause_and_role_while_present() {
        let mut me = ModelErrors::default();
        let t0 = Instant::now();
        assert!(!me.pop(Task::Composer, Cause::Quota, false, t0), "away: the Queue only");
        assert!(me.pop(Task::Composer, Cause::Quota, true, t0));
        assert!(!me.pop(Task::Composer, Cause::Quota, true, t0 + Duration::from_secs(60)), "the same cause and role: quiet");
        assert!(me.pop(Task::Composer, Cause::Auth, true, t0 + Duration::from_secs(60)), "another cause pops");
        assert!(me.pop(Task::Chat, Cause::Quota, true, t0 + Duration::from_secs(60)), "another role pops");
        assert!(me.pop(Task::Composer, Cause::Quota, true, t0 + QUIET + Duration::from_secs(1)), "after the quiet time");
        // NOT NOW starts the quiet time again.
        let e = ModelError {
            id: 0,
            task: Task::Background,
            model: "opencode/x".into(),
            name: "X".into(),
            cause: Cause::Server,
            detail: String::new(),
            affected: Affected::Background,
            ws: None,
            also: None,
            models: Vec::new(),
            prompt: Some((crate::PromptKind::Heartbeat, "[OS heartbeat] review".into())),
        };
        let id = me.add(e.clone(), true);
        assert_eq!(me.shown().map(|e| e.id), Some(id));
        let later = t0 + Duration::from_secs(3 * 3600);
        me.dismiss(id, later);
        assert!(me.shown().is_none() && me.list.is_empty());
        assert!(!me.pop(Task::Background, Cause::Server, true, later + Duration::from_secs(60)));
        // A newer failure of the same kind of turn replaces the older one (one ticket per role).
        me.add(e.clone(), false);
        me.add(e.clone(), false);
        assert_eq!(me.list.len(), 1);
        // Each ticket keeps the prompt of its own turn: a RETRY later sends that one, not the user's
        // latest message.
        let chat = ModelError { task: Task::Chat, affected: Affected::Message, prompt: Some((crate::PromptKind::User, "hello".into())), ..e };
        me.add(chat, false);
        let prompts: Vec<_> = me.list.iter().map(|e| e.prompt.as_ref().map(|(_, t)| t.as_str())).collect();
        assert_eq!(prompts, vec![Some("[OS heartbeat] review"), Some("hello")]);
    }

    #[test]
    fn provider_words_are_redacted() {
        let raw = "This model is from OpenCode API, which is billed from your balance. Add balance: https://opencode.ai/console/wrk_01M1FGTFRMHTJDPVZ9E19N0V22/billing?credits=1";
        assert_eq!(redact(raw), "This model is from OpenCode API, which is billed from your balance. Add balance: opencode.ai");
        assert_eq!(redact("invalid key sk-ant-api03-abcdef123456"), "invalid key …");
        assert_eq!(redact("session ses_dbcea25d0ffegd8hMAAhCDQkFj failed."), "session … failed.");
        assert_eq!(redact("Free usage limit reached"), "Free usage limit reached");
    }

    #[test]
    fn the_role_setting_written_by_a_pick() {
        use serde_json::json;
        let base = json!({ "chain": [{ "model": "opencode/a-free", "on": true }], "tasks": { "chat": { "model": "x/y", "free_only": false } } });
        let out = crate::fallback::with_task_model(base, Task::Composer, "openrouter/b", false);
        assert_eq!(out["tasks"]["composer"], json!({ "model": "openrouter/b", "free_only": false }));
        assert_eq!(out["tasks"]["chat"]["model"], "x/y", "other rules stay");
        assert_eq!(out["chain"][0]["model"], "opencode/a-free", "the list stays");
        let chain = crate::fallback::parse_chain(&out);
        assert_eq!(chain.rule(Task::Composer), crate::fallback::Rule { model: Some("openrouter/b".into()), free_only: false });
        // An automation's pick of a free model keeps "free only".
        let out = crate::fallback::with_task_model(json!(null), Task::Automation, "opencode/a-free", true);
        assert_eq!(crate::fallback::parse_chain(&out).rule(Task::Automation), crate::fallback::Rule { model: Some("opencode/a-free".into()), free_only: true });
    }
}
