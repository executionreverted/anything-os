//! The OS agent: harness picker, ACP command, approvals, heartbeat, the fallback providers (order,
//! model, key, test, cool-down), the orb's saved model options, API keys (SET / NOT SET only) and
//! restart keys.
use super::picker::PickKind;
use super::{list_row, loading, text_box, Body, Ctl, Val};
use crate::agent::{self, AgentCfg, HARNESSES};
use crate::providers::{self, Entry, Providers, CATALOG, LOCAL, TASKS};
use crate::{i18n, ui, Field, Load, Settings};
use os_ui::icons::Icon;
use gpui::{div, prelude::*, px, ClickEvent, Context, Div, SharedString};
use os_ui::style;

const HEARTBEATS: [u64; 5] = [300, 600, 900, 1800, 3600];

impl Settings {
    pub(crate) fn load_agent(&mut self, cx: &mut Context<Self>) {
        self.read_once("agent", cx, agent::load, |this, r, _| match r {
            Ok(c) => {
                if this.field != Some(Field::AgentCmd) {
                    this.cmd_edit = c.cmd.clone();
                }
                if this.field != Some(Field::LocalUrl) {
                    this.local_edit = c.providers.local_url.clone();
                }
                this.agent.replace(c)
            }
            Err(e) => {
                this.agent = Load::Failed(e);
                true
            }
        });
    }

    /// Runs a config write, shows "saved" (or `ok`) / the error, and re-reads the config.
    /// `at` is the module that shows the outcome.
    fn agent_write(&mut self, cx: &mut Context<Self>, at: usize, ok: String, work: impl FnOnce() -> Result<(), String> + Send + 'static) {
        self.agent_msg_at = at;
        self.bg(cx, work, move |this, r, cx| {
            this.agent_msg = Some(r.map(|_| ok));
            this.load_agent(cx);
        });
    }

    pub(crate) fn save_agent_cmd(&mut self, cx: &mut Context<Self>) {
        let cmd = self.cmd_edit.trim().to_string();
        if cmd.is_empty() {
            return;
        }
        self.field = None;
        self.agent_write(cx, 2, i18n::t("saved_restart").to_string(), move || agent::save_cmd(&cmd));
    }

    /// Saves the typed local endpoint (normalised to .../v1), then re-reads the models it lists.
    pub(crate) fn save_local_url(&mut self, cx: &mut Context<Self>) {
        let typed = self.local_edit.trim().to_string();
        self.field = None;
        self.agent_msg_at = 9;
        let before = self.agent.ready().map(|a| a.providers.local_url.clone()).unwrap_or_default();
        self.local_test = None;
        self.bg(cx, move || providers::save_local_url(&typed), move |this, r, cx| {
            match r {
                Ok(url) => {
                    this.local_changed |= url != before;
                    this.local_edit = url;
                    this.agent_msg = Some(Ok(i18n::t("saved").to_string()));
                }
                Err(e) => this.agent_msg = Some(Err(e)),
            }
            this.load_agent(cx);
        });
    }

    /// Asks the shell to reconnect the agent so it reads the new endpoint.
    fn reconnect_for_local(&mut self, cx: &mut Context<Self>) {
        self.agent_msg_at = 9;
        self.bg(cx, agent::restart_agent, |this, r, _| match r {
            Ok(()) => {
                this.local_changed = false;
                this.agent_msg = Some(Ok(i18n::t("agent_restarting").to_string()));
            }
            Err(e) => this.agent_msg = Some(Err(e)),
        });
    }

    /// Lists the models of the typed endpoint off the UI thread (short timeout).
    fn test_local_url(&mut self, cx: &mut Context<Self>) {
        let typed = self.local_edit.clone();
        self.local_test = Some(None);
        self.bg(cx, move || providers::probe(&typed), |this, r, _| this.local_test = Some(Some(r)));
    }

    pub(crate) fn save_secret(&mut self, cx: &mut Context<Self>) {
        let Some(name) = self.secret_name.clone() else { return };
        // The value leaves the view state now; it only lives in the write below.
        let value = std::mem::take(&mut self.secret_edit);
        let at = if self.secret_row.is_some() { 7 } else { 6 };
        self.close_secret();
        if value.trim().is_empty() {
            return;
        }
        self.agent_write(cx, at, i18n::tf("key_saved", &name), move || agent::write_key(&name, Some(value)));
    }

    /// Changes the provider list or the models by task and saves them; the shell reads them before
    /// every turn. `at` is the module that shows the outcome.
    fn edit_providers(&mut self, cx: &mut Context<Self>, at: usize, ok: String, change: impl FnOnce(&mut Providers)) {
        let Load::Ready(cfg) = &mut self.agent else { return };
        change(&mut cfg.providers);
        let p = cfg.providers.clone();
        self.agent_write(cx, at, ok, move || providers::save(&p.entries, &p.local_url, &p.tasks));
    }

    /// The model picked for a task row ("": follow the provider list).
    pub(crate) fn set_task_model(&mut self, task: usize, model: String, cx: &mut Context<Self>) {
        self.edit_providers(cx, 8, i18n::t("saved").to_string(), move |p| p.tasks[task].model = model);
    }

    /// The model picked for a provider row; picking one turns the provider on.
    pub(crate) fn set_provider_model(&mut self, provider: usize, model: String, cx: &mut Context<Self>) {
        let ok = i18n::t(if CATALOG[provider].id == LOCAL { "saved_reconnect" } else { "saved" }).to_string();
        self.provider_tests.remove(&provider);
        self.edit_providers(cx, 7, ok, move |p| {
            if let Some(e) = p.entries.iter_mut().find(|e| e.provider == provider) {
                e.model = model;
                e.on = true;
            }
        });
    }

    fn test_provider(&mut self, entry: Entry, url: String, cx: &mut Context<Self>) {
        let i = entry.provider;
        self.provider_tests.insert(i, None);
        self.bg(cx, move || providers::test(&entry, &url), move |this, r, _| {
            this.provider_tests.insert(i, Some(r));
        });
    }

    fn open_secret(&mut self, name: String, row: Option<usize>) {
        if self.secret_name.as_deref() == Some(name.as_str()) && self.secret_row == row {
            self.close_secret();
        } else {
            self.secret_edit.clear();
            self.secret_name = Some(name);
            self.secret_row = row;
            self.field = Some(Field::Secret);
            self.agent_msg = None;
        }
    }

    fn agent_msg_for(&self, at: usize) -> Option<Div> {
        ui::message(&self.agent_msg).filter(|_| self.agent_msg_at == at)
    }

    pub(crate) fn close_secret(&mut self) {
        self.secret_edit.clear();
        self.secret_name = None;
        self.secret_row = None;
        if self.field == Some(Field::Secret) {
            self.field = None;
        }
    }

    pub(super) fn agent_section(&mut self, b: &mut Body, cx: &mut Context<Self>) {
        let cfg = match &self.agent {
            Load::Loading => return b.push(loading()),
            Load::Failed(e) => return b.push(super::failed(i18n::t("harness"), e)),
            Load::Ready(c) => c.clone(),
        };
        b.push(self.harness_module(&cfg, cx));
        b.push(self.cmd_module(&cfg, cx));
        self.rows(b, None, &["heartbeat", "heartbeat_edit", "heartbeat_reset", "restart_agent", "restart_shell"], cx);
        if let Some(p) = self.picker.as_ref().is_some_and(|p| matches!(p.kind, PickKind::Model(_) | PickKind::Task(_))).then(|| self.picker_module(cx)).flatten() {
            b.push(p);
        }
        b.push(self.providers_module(&cfg, cx));
        b.push(self.local_module(cx));
        b.push(self.tasks_module(&cfg, cx));
        b.push(self.prefs_module(&cfg, cx));
        b.push(self.keys_module(&cfg, cx));
    }

    pub(super) fn agent_ctl(&self, id: &str) -> Ctl {
        let c = match &self.agent {
            Load::Loading => return Ctl::Loading,
            Load::Failed(e) => return Ctl::Off(e.clone()),
            Load::Ready(c) => c,
        };
        match id {
            "harness" => Ctl::Open(HARNESSES.iter().find(|h| h.cmd == c.cmd.trim()).map(|h| h.name.to_string()).unwrap_or_else(|| c.cmd.clone())),
            "agent_cmd" => Ctl::Open(c.cmd.clone()),
            "heartbeat" => {
                let mut opts: Vec<u64> = HEARTBEATS.to_vec();
                if !opts.contains(&c.heartbeat_secs) {
                    opts.push(c.heartbeat_secs);
                    opts.sort();
                }
                Ctl::Choice(opts.into_iter().map(|s| (s.to_string(), super::fmt_secs(s as i64))).collect(), c.heartbeat_secs.to_string())
            }
            "heartbeat_edit" => Ctl::Action { icon: os_ui::icons::Icon::Rename, label: i18n::t("tl_edit").to_string(), value: String::new(), danger: false },
            "heartbeat_reset" => Ctl::Action { icon: os_ui::icons::Icon::Restore, label: i18n::t("reset").to_string(), value: String::new(), danger: true },
            "model_prefs" => Ctl::Open(c.prefs.iter().map(|(_, v)| v.clone()).next().unwrap_or_default()),
            "api_keys" => Ctl::Open(i18n::tf("count_set", c.keys.iter().filter(|k| k.set).count())),
            "providers" => Ctl::Open(i18n::tf("count_on", c.providers.entries.iter().filter(|e| e.on).count())),
            "task_models" => Ctl::Open(i18n::tf("count_own", c.providers.tasks.iter().filter(|t| !t.model.is_empty()).count())),
            "restart_agent" if !c.shell_running => Ctl::Off(i18n::t("restart_none").to_string()),
            "restart_agent" => Ctl::Action { icon: os_ui::icons::Icon::Refresh, label: i18n::t("reconnect").to_string(), value: String::new(), danger: false },
            _ => Ctl::Hidden,
        }
    }

    pub(super) fn agent_set(&mut self, id: &'static str, v: Val, cx: &mut Context<Self>) {
        match (id, v) {
            ("heartbeat", Val::Pick(s)) => {
                let secs: u64 = s.parse().unwrap_or(agent::DEFAULT_HEARTBEAT);
                if let Load::Ready(a) = &mut self.agent {
                    a.heartbeat_secs = secs;
                }
                self.row_work(id, Some(i18n::t("saved_restart").to_string()), cx, move || agent::save_heartbeat(secs), |this, cx| this.load_agent(cx));
            }
            ("heartbeat_edit", Val::Press) => self.row_work(id, None, cx, agent::heartbeat_edit, |_, _| {}),
            ("heartbeat_reset", Val::Press) => {
                let done = Some(i18n::t("heartbeat_reset_done").to_string());
                self.row_work(id, done, cx, || agent::heartbeat_reset(&agent::heartbeat_file()), |_, _| {});
            }
            ("restart_agent", Val::Press) => self.row_work(id, Some(i18n::t("agent_restarting").to_string()), cx, agent::restart_agent, |_, _| {}),
            _ => {}
        }
    }

    fn harness_module(&self, cfg: &AgentCfg, cx: &mut Context<Self>) -> Div {
        let mut m = ui::module().child(ui::head(i18n::t("harness")));
        for (i, (h, inst)) in HARNESSES.iter().zip(&cfg.installed).enumerate() {
            let current = cfg.cmd.trim() == h.cmd;
            let found = |ok: bool, what: &str| ui::mono(format!("{what} {}", i18n::t(if ok { "found" } else { "not_found" }))).whitespace_nowrap().text_color(if ok { style::text() } else { style::faint() });
            let pick = if current {
                ui::key(SharedString::from(format!("harness-{i}")), i18n::t("in_use"), true)
            } else if inst.acp {
                let cmd = h.cmd;
                ui::key(SharedString::from(format!("harness-{i}")), i18n::t("use"), false).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.cmd_edit = cmd.to_string();
                    this.save_agent_cmd(cx);
                    cx.notify();
                }))
            } else {
                ui::key_off(SharedString::from(format!("harness-{i}")), i18n::t("not_installed"))
            };
            m = m.child(
                list_row()
                    .child(ui::dot(current))
                    .child(div().flex_1().min_w_0().flex().flex_col().child(ui::mono(h.name)).child(ui::mono(h.cmd).text_color(style::faint())))
                    .child(div().w(px(124.0)).flex_none().child(found(inst.cli, h.cli)))
                    .child(div().w(px(100.0)).flex_none().child(found(inst.acp, "ACP")))
                    .child(pick),
            );
        }
        m.child(ui::label(i18n::t("harness_note")).text_color(style::faint()))
    }

    fn cmd_module(&self, cfg: &AgentCfg, cx: &mut Context<Self>) -> Div {
        let editing = self.field == Some(Field::AgentCmd);
        let is_default = cfg.cmd.trim() == agent::DEFAULT_AGENT_CMD;
        ui::module()
            .child(ui::head(i18n::t("acp_command")).when(!is_default, |d| {
                d.child(ui::key("agent-default", i18n::t("use_default"), false).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.cmd_edit = agent::DEFAULT_AGENT_CMD.to_string();
                    this.save_agent_cmd(cx);
                    cx.notify();
                })))
            }))
            .child(text_box("agent-cmd", self.input(Field::AgentCmd), editing).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.field = Some(Field::AgentCmd);
                cx.notify();
            })))
            .child(ui::label(i18n::t("harness_hint")).text_color(style::faint()))
            .when(std::env::var("OS_AGENT_CMD").is_ok(), |d| d.child(ui::error(i18n::t("env_agent_override"))))
            .when_some(self.agent_msg_for(2), |d, m| d.child(m))
    }

    /// The endpoint of any OpenAI-compatible local server; Enter or the key saves it.
    fn local_module(&self, cx: &mut Context<Self>) -> Div {
        let testing = self.local_test == Some(None);
        let test = if testing || self.local_edit.trim().is_empty() {
            ui::icon_key("local-test", Icon::Play, i18n::t("test")).opacity(0.4)
        } else {
            ui::icon_key("local-test", Icon::Play, i18n::t("test")).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.test_local_url(cx);
                cx.notify();
            }))
        };
        let save = ui::icon_key("local-save", Icon::Check, i18n::t("save")).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
            this.save_local_url(cx);
            cx.notify();
        }));
        let editing = self.field == Some(Field::LocalUrl);
        let result = match &self.local_test {
            Some(None) => Some(ui::status(i18n::t("testing"))),
            Some(Some(Ok(n))) => Some(ui::status(i18n::tf("local_models", n))),
            Some(Some(Err(e))) => Some(ui::error(e)),
            None => None,
        };
        ui::module()
            .child(ui::head(i18n::t("local_endpoint")))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(div().flex_1().min_w_0().child(text_box("local-url", self.input(Field::LocalUrl), editing).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.field = Some(Field::LocalUrl);
                        cx.notify();
                    }))))
                    .child(test)
                    .child(save),
            )
            .child(ui::label(i18n::t("local_hint")).text_color(style::faint()))
            .when_some(result, |d, r| d.child(r.truncate()))
            .when_some(self.agent_msg_for(9), |d, m| d.child(m))
            .when(self.local_changed, |d| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .child(div().flex_1().min_w_0().child(ui::note(i18n::t("local_changed"))))
                        .child(ui::icon_key("local-reconnect", Icon::RotateCw, i18n::t("reconnect")).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.reconnect_for_local(cx);
                            cx.notify();
                        }))),
                )
            })
    }

    /// Options the orb saved (model, effort, mode …): shown, and resettable to the harness default.
    fn prefs_module(&self, cfg: &AgentCfg, cx: &mut Context<Self>) -> Div {
        let mut m = ui::module().child(ui::head(i18n::t("model_options")));
        if cfg.prefs.is_empty() {
            m = m.child(ui::status(i18n::t("no_prefs")));
        }
        for (k, v) in &cfg.prefs {
            let key = k.clone();
            m = m.child(
                list_row()
                    .child(div().w(px(140.0)).flex_none().child(ui::label(k)))
                    .child(ui::mono(v.clone()).flex_1().min_w_0().truncate())
                    .child(self.armed_key(format!("pref-{k}"), i18n::t("reset"), cx, move |this, cx| {
                        let key = key.clone();
                        this.agent_write(cx, 5, i18n::t("saved").to_string(), move || agent::reset_pref(&key));
                    })),
            );
        }
        m.child(ui::note(i18n::t("agent_note"))).when_some(self.agent_msg_for(5), |d, msg| d.child(msg))
    }

    fn keys_module(&self, cfg: &AgentCfg, cx: &mut Context<Self>) -> Div {
        let mut m = ui::module().child(ui::head(i18n::t("api_keys")).child(ui::label("~/.config/os/secrets.env").text_color(style::faint())));
        if let Some(mode) = cfg.secrets_mode.filter(|m| m & 0o077 != 0) {
            m = m.child(ui::error(i18n::tf("secrets_open", format!("{mode:o}"))));
        }
        for k in &cfg.keys {
            let editing_this = self.secret_row.is_none() && self.secret_name.as_deref() == Some(k.name.as_str());
            let name = k.name.clone();
            let mut keys = div().flex().gap(px(8.0)).child(ui::key(SharedString::from(format!("key-set-{}", k.name)), if k.set { i18n::t("change") } else { i18n::t("set_key") }, editing_this).on_click(
                cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.open_secret(name.clone(), None);
                    cx.notify();
                }),
            ));
            if k.set {
                let name = k.name.clone();
                keys = keys.child(self.armed_key(format!("key-clear-{}", k.name), i18n::t("clear"), cx, move |this, cx| {
                    let name = name.clone();
                    this.agent_write(cx, 6, i18n::tf("key_cleared", &name), move || agent::write_key(&name, None));
                }));
            }
            m = m.child(
                list_row()
                    .child(div().flex_1().min_w_0().flex().flex_col().child(ui::mono(k.name.clone()).truncate()).when(!k.provider.is_empty(), |d| d.child(ui::label(k.provider).text_color(style::faint()))))
                    .child(div().w(px(80.0)).child(ui::label(if k.set { i18n::t("key_set") } else { i18n::t("key_not_set") }).text_color(if k.set { style::text() } else { style::faint() })))
                    .child(keys),
            );
            if editing_this {
                m = m.child(self.secret_box(cx));
            }
        }
        m.when_some(self.agent_msg_for(6), |d, msg| d.child(msg)).child(ui::note(i18n::t("keys_note")))
    }

    /// Models by task: per kind of turn, its own model or the provider list, and FREE ONLY.
    fn tasks_module(&self, cfg: &AgentCfg, cx: &mut Context<Self>) -> Div {
        let mut m = ui::module().child(ui::head(i18n::t("task_models")));
        for (i, (t, rule)) in TASKS.iter().zip(&cfg.providers.tasks).enumerate() {
            let model = if rule.model.is_empty() { i18n::t("follow_list").to_string() } else { rule.model.clone() };
            let pick = ui::key(SharedString::from(format!("task-model-{i}")), i18n::t("model"), false).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.open_picker(PickKind::Task(i), cx);
                cx.notify();
            }));
            let free = rule.free_only;
            let toggle = ui::switch(SharedString::from(format!("task-free-{i}")), free).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.edit_providers(cx, 8, i18n::t("saved").to_string(), move |p| p.tasks[i].free_only = !free);
                cx.notify();
            }));
            m = m.child(
                list_row()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(ui::mono(i18n::t(t.name)))
                            .child(ui::label(model).text_color(if rule.model.is_empty() { style::faint() } else { style::text() }).truncate())
                            .child(ui::label(i18n::t(t.note)).text_color(style::faint())),
                    )
                    .child(div().flex().flex_none().items_center().gap(px(8.0)).child(pick).child(ui::label(i18n::t("free_only"))).child(toggle)),
            );
        }
        m.when_some(self.agent_msg_for(8), |d, msg| d.child(msg)).child(ui::note(i18n::t("task_models_note")))
    }

    /// The masked key field (Enter saves, Esc cancels).
    fn secret_box(&self, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .ml(px(16.0))
            .child(text_box("secret-field", self.input(Field::Secret), self.field == Some(Field::Secret)).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.field = Some(Field::Secret);
                cx.notify();
            })))
            .child(ui::label(i18n::t("key_hint")).text_color(style::faint()))
    }

    /// The providers the agent falls back through, in order: each with its model, key, last test and
    /// cool-down; ON/OFF, move up/down, MODEL (picker), KEY (masked field), TEST.
    fn providers_module(&self, cfg: &AgentCfg, cx: &mut Context<Self>) -> Div {
        let p = &cfg.providers;
        let mut m = ui::module().child(ui::head(i18n::t("providers")).child(ui::label("~/.config/os/providers.json").text_color(style::faint())));
        let last = p.entries.len().saturating_sub(1);
        for (row, e) in p.entries.iter().enumerate() {
            let info = e.info();
            let i = e.provider;
            let model = if e.model.is_empty() { i18n::t("no_model").to_string() } else { e.model.clone() };
            // What is known about it now: a test result, a cool-down, a missing key or endpoint.
            let (state, bad) = match (self.provider_tests.get(&i), &p.cool[row]) {
                (Some(None), _) => (i18n::t("testing").to_string(), false),
                (Some(Some(Ok(ms))), _) => (i18n::tf("test_ok", ms), false),
                (Some(Some(Err(err))), _) => (err.clone(), true),
                (None, Some(c)) => (format!("{} · {}", i18n::tf("resting", fmt_left(c.left)), c.detail), false),
                (None, None) if info.id == LOCAL => match &p.local {
                    Ok(list) => (i18n::tf("local_found", list.len()), false),
                    Err(_) => (i18n::t("local_none").to_string(), false),
                },
                (None, None) if !p.keyed[row] => (i18n::t("no_key").to_string(), false),
                (None, None) => (String::new(), false),
            };
            // An empty slot keeps the keys of every row in line.
            let slot = || div().size(px(ui::KEY_H)).flex_none().into_any_element();
            let up = if row == 0 {
                slot()
            } else {
                ui::icon_key(SharedString::from(format!("prov-up-{i}")), Icon::ChevronUp, i18n::t("move_up")).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.edit_providers(cx, 7, i18n::t("saved").to_string(), |p| p.entries.swap(row - 1, row));
                    cx.notify();
                }))
                .into_any_element()
            };
            let down = if row == last {
                slot()
            } else {
                ui::icon_key(SharedString::from(format!("prov-down-{i}")), Icon::ChevronDown, i18n::t("move_down")).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.edit_providers(cx, 7, i18n::t("saved").to_string(), |p| p.entries.swap(row, row + 1));
                    cx.notify();
                }))
                .into_any_element()
            };
            let has_model = !e.model.is_empty();
            let toggle = ui::switch(SharedString::from(format!("prov-on-{i}")), e.on).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                if has_model {
                    this.edit_providers(cx, 7, i18n::t("saved").to_string(), |p| p.entries[row].on = !p.entries[row].on);
                } else {
                    this.open_picker(PickKind::Model(i), cx);
                }
                cx.notify();
            }));
            let pick = ui::key(SharedString::from(format!("prov-model-{i}")), i18n::t("model"), false).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.open_picker(PickKind::Model(i), cx);
                cx.notify();
            }));
            let key = info.env.map(|env| {
                let editing = self.secret_row == Some(i);
                ui::key(SharedString::from(format!("prov-key-{i}")), i18n::t("key"), editing).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.open_secret(env.to_string(), Some(i));
                    cx.notify();
                }))
            });
            let test_id = SharedString::from(format!("prov-test-{i}"));
            let test = if has_model && self.provider_tests.get(&i) != Some(&None) {
                let (entry, url) = (e.clone(), p.local_url.clone());
                ui::key(test_id, i18n::t("test"), false).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.test_provider(entry.clone(), url.clone(), cx);
                    cx.notify();
                }))
            } else {
                ui::key_off(test_id, i18n::t("test"))
            };
            let words = div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .child(
                    div()
                        .flex()
                        .gap(px(10.0))
                        .child(ui::mono(info.name))
                        .child(ui::label(format!("{}", row + 1)).text_color(style::faint()))
                        .when(has_model, |d| d.child(ui::label(i18n::t(if p.free[row] { "free" } else { "paid" })).text_color(if p.free[row] { style::text() } else { style::faint() }))),
                )
                .child(ui::label(model).text_color(if e.on { style::text() } else { style::faint() }).truncate())
                .when(!state.is_empty(), |d| d.child(if bad { ui::error(state) } else { ui::status(state) }.truncate()));
            m = m.child(
                list_row()
                    .child(ui::dot(e.on))
                    .child(words)
                    .child(div().flex().flex_none().items_center().gap(px(6.0)).children(key).child(test).child(pick).child(up).child(down).child(toggle)),
            );
            if self.secret_row == Some(i) {
                m = m.child(self.secret_box(cx));
            }
        }
        m.when_some(self.agent_msg_for(7), |d, msg| d.child(msg)).child(ui::note(i18n::t("providers_note")))
    }
}

/// "1 H 5 MIN", "12 MIN": time left, rounded up to the minute.
fn fmt_left(secs: u64) -> String {
    let mins = secs.div_ceil(60);
    let (h, m) = (mins / 60, mins % 60);
    match (h, m) {
        (0, m) => format!("{m} {}", i18n::t("min")),
        (h, 0) => format!("{h} {}", i18n::t("hour_short")),
        (h, m) => format!("{h} {} {m} {}", i18n::t("hour_short"), i18n::t("min")),
    }
}

#[cfg(test)]
mod tests {
    use crate::i18n::t;

    #[test]
    fn time_left() {
        assert_eq!(super::fmt_left(30), format!("1 {}", t("min")));
        assert_eq!(super::fmt_left(3600), format!("1 {}", t("hour_short")));
        assert_eq!(super::fmt_left(3661), format!("1 {} 2 {}", t("hour_short"), t("min")));
    }
}
