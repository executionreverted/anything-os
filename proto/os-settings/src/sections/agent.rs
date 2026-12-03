//! The OS agent: harness picker, ACP command, approvals, heartbeat, the orb's saved model options,
//! API keys (SET / NOT SET only) and restart keys.
use super::{list_row, loading, masked, text_box, Body, Ctl, Val};
use crate::agent::{self, AgentCfg, HARNESSES};
use crate::{i18n, ui, Field, Load, Settings};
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

    pub(crate) fn save_secret(&mut self, cx: &mut Context<Self>) {
        let Some(name) = self.secret_name.clone() else { return };
        // The value leaves the view state now; it only lives in the write below.
        let value = std::mem::take(&mut self.secret_edit);
        self.close_secret();
        if value.trim().is_empty() {
            return;
        }
        self.agent_write(cx, 6, i18n::tf("key_saved", &name), move || agent::write_key(&name, Some(value)));
    }

    fn agent_msg_for(&self, at: usize) -> Option<Div> {
        ui::message(&self.agent_msg).filter(|_| self.agent_msg_at == at)
    }

    pub(crate) fn close_secret(&mut self) {
        self.secret_edit.clear();
        self.secret_name = None;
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
        self.rows(b, None, &["heartbeat", "restart_agent", "restart_shell"], cx);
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
            "model_prefs" => Ctl::Open(c.prefs.iter().map(|(_, v)| v.clone()).next().unwrap_or_default()),
            "api_keys" => Ctl::Open(i18n::tf("count_set", c.keys.iter().filter(|k| k.set).count())),
            "restart_agent" if !c.shell_running => Ctl::Off(i18n::t("restart_none").to_string()),
            "restart_agent" => Ctl::Action { label: i18n::t("reconnect").to_string(), value: String::new(), danger: false },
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
            ("restart_agent", Val::Press) => self.row_work(id, Some(i18n::t("agent_restarting").to_string()), cx, agent::restart_agent, |_, _| {}),
            _ => {}
        }
    }

    fn harness_module(&self, cfg: &AgentCfg, cx: &mut Context<Self>) -> Div {
        let mut m = ui::module().child(ui::head(i18n::t("harness")));
        for (i, (h, inst)) in HARNESSES.iter().zip(&cfg.installed).enumerate() {
            let current = cfg.cmd.trim() == h.cmd;
            let found = |ok: bool, what: &str| ui::label(format!("{what} {}", i18n::t(if ok { "found" } else { "not_found" }))).text_color(if ok { style::text() } else { style::faint() });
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
                    .child(div().flex_1().min_w_0().flex().flex_col().child(ui::mono(h.name)).child(ui::label(h.cmd).text_color(style::faint())))
                    .child(div().w(px(90.0)).child(found(inst.cli, &h.cli.to_uppercase())))
                    .child(div().w(px(70.0)).child(found(inst.acp, "ACP")))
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
            .child(text_box("agent-cmd", self.cmd_edit.clone(), editing).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.field = Some(Field::AgentCmd);
                cx.notify();
            })))
            .child(ui::label(i18n::t("harness_hint")).text_color(style::faint()))
            .when(std::env::var("OS_AGENT_CMD").is_ok(), |d| d.child(ui::error(i18n::t("env_agent_override"))))
            .when_some(self.agent_msg_for(2), |d, m| d.child(m))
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
            let editing_this = self.secret_name.as_deref() == Some(k.name.as_str());
            let name = k.name.clone();
            let mut keys = div().flex().gap(px(8.0)).child(ui::key(SharedString::from(format!("key-set-{}", k.name)), if k.set { i18n::t("change") } else { i18n::t("set_key") }, editing_this).on_click(
                cx.listener(move |this, _: &ClickEvent, _, cx| {
                    if this.secret_name.as_deref() == Some(name.as_str()) {
                        this.close_secret();
                    } else {
                        this.secret_edit.clear();
                        this.secret_name = Some(name.clone());
                        this.field = Some(Field::Secret);
                        this.agent_msg = None;
                    }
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
                m = m.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.0))
                        .ml(px(16.0))
                        .child(text_box("secret-field", masked(&self.secret_edit), self.field == Some(Field::Secret)).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.field = Some(Field::Secret);
                            cx.notify();
                        })))
                        .child(ui::label(i18n::t("key_hint")).text_color(style::faint())),
                );
            }
        }
        m.when_some(self.agent_msg_for(6), |d, msg| d.child(msg)).child(ui::note(i18n::t("keys_note")))
    }
}
