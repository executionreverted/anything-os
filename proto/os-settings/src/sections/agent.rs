//! The OS agent: harness picker, ACP command, approvals, heartbeat, the orb's saved model options,
//! API keys (SET / NOT SET only) and restart keys.
use super::{list_row, loading, masked, text_box};
use crate::agent::{self, AgentCfg, APPROVALS, HARNESSES};
use crate::{i18n, ui, Field, Load, Settings};
use gpui::{div, prelude::*, px, AnyElement, ClickEvent, Context, Div, SharedString};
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

    pub(super) fn agent_section(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let cfg = match &self.agent {
            Load::Loading => return vec![loading()],
            Load::Failed(e) => return vec![super::failed(1, i18n::t("harness"), e)],
            Load::Ready(c) => c.clone(),
        };
        vec![
            self.harness_module(&cfg, cx).into_any_element(),
            self.cmd_module(&cfg, cx).into_any_element(),
            self.approvals_module(&cfg, cx).into_any_element(),
            self.heartbeat_module(&cfg, cx).into_any_element(),
            self.prefs_module(&cfg, cx).into_any_element(),
            self.keys_module(&cfg, cx).into_any_element(),
            self.restart_module(&cfg, cx).into_any_element(),
        ]
    }

    fn harness_module(&self, cfg: &AgentCfg, cx: &mut Context<Self>) -> Div {
        let mut m = ui::module().child(ui::module_head(1, i18n::t("harness")));
        for (i, (h, inst)) in HARNESSES.iter().zip(&cfg.installed).enumerate() {
            let current = cfg.cmd.trim() == h.cmd;
            let found = |ok: bool, what: &str| ui::label(format!("{what} {}", if ok { i18n::t("found") } else { "—" })).text_color(if ok { style::text() } else { style::faint() });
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
        let dirty = self.cmd_edit.trim() != cfg.cmd && !self.cmd_edit.trim().is_empty();
        ui::module()
            .child(ui::module_head(2, i18n::t("acp_command")))
            .child(text_box("agent-cmd", self.cmd_edit.clone(), editing).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.field = Some(Field::AgentCmd);
                cx.notify();
            })))
            .child(ui::label(i18n::t("harness_hint")).text_color(style::faint()))
            .child(
                div()
                    .flex()
                    .gap(px(8.0))
                    .child(if dirty {
                        ui::key("agent-save", i18n::t("save"), false).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.save_agent_cmd(cx);
                            cx.notify();
                        }))
                    } else {
                        ui::key_off("agent-save", i18n::t("save"))
                    })
                    .child(ui::key("agent-default", format!("{} · {}", i18n::t("default"), agent::DEFAULT_AGENT_CMD), false).on_click(cx.listener(
                        |this, _: &ClickEvent, _, cx| {
                            this.cmd_edit = agent::DEFAULT_AGENT_CMD.to_string();
                            this.save_agent_cmd(cx);
                            cx.notify();
                        },
                    ))),
            )
            .when(std::env::var("OS_AGENT_CMD").is_ok(), |d| d.child(ui::error(i18n::t("env_agent_override"))))
            .when_some(self.agent_msg_for(2), |d, m| d.child(m))
    }

    fn approvals_module(&self, cfg: &AgentCfg, cx: &mut Context<Self>) -> Div {
        let cur = cfg.approvals.clone();
        let seg = ui::segmented().children(APPROVALS.iter().map(|&mode| {
            let on = cur == mode;
            let label = match mode {
                "ask" => i18n::t("approve_ask"),
                "session" => i18n::t("approve_session"),
                _ => i18n::t("approve_all"),
            };
            ui::segment(SharedString::from(format!("approvals-{mode}")), label, on)
                // Allowing everything is the one dangerous choice: red.
                .when(mode == "all" && on, |d| d.bg(style::red()).text_color(style::bg()))
                .when(mode == "all" && !on, |d| d.text_color(style::red()))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    if let Load::Ready(a) = &mut this.agent {
                        a.approvals = mode.to_string();
                    }
                    this.agent_write(cx, 3, i18n::t("saved").to_string(), move || agent::save_approvals(mode));
                    cx.notify();
                }))
        }));
        let desc = match cur.as_str() {
            "session" => i18n::t("approve_session_desc"),
            "all" => i18n::t("approve_all_desc"),
            _ => i18n::t("approve_ask_desc"),
        };
        ui::module()
            .child(ui::module_head(3, i18n::t("approvals")))
            .child(div().flex().child(seg))
            .child(ui::note(desc))
            .child(ui::error(i18n::t("approve_all_warning")))
            .child(ui::label(i18n::t("approvals_hint")).text_color(style::faint()))
            .child(div().flex().child(ui::key("approvals-reset", i18n::t("forget_approvals"), false).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.agent_write(cx, 3, i18n::t("approvals_forgotten").to_string(), agent::forget_session_approvals);
                cx.notify();
            }))))
            .when_some(self.agent_msg_for(3), |d, m| d.child(m))
    }

    fn heartbeat_module(&self, cfg: &AgentCfg, cx: &mut Context<Self>) -> Div {
        let hb = cfg.heartbeat_secs;
        let mut opts: Vec<u64> = HEARTBEATS.to_vec();
        if !opts.contains(&hb) {
            opts.push(hb);
            opts.sort();
        }
        ui::module()
            .child(ui::module_head(4, i18n::t("heartbeat")).child(div().flex().items_end().gap(px(8.0)).child(ui::dots(&format!("{}", hb / 60), 3.0)).child(ui::label(i18n::t("min")))))
            .child(ui::label(i18n::t("heartbeat_hint")).text_color(style::faint()))
            .child(div().flex().child(ui::segmented().children(opts.into_iter().map(|secs| {
                ui::segment(SharedString::from(format!("hb-{secs}")), format!("{} {}", secs / 60, i18n::t("min")), secs == hb).on_click(cx.listener(
                    move |this, _: &ClickEvent, _, cx| {
                        if let Load::Ready(a) = &mut this.agent {
                            a.heartbeat_secs = secs;
                        }
                        this.agent_write(cx, 4, i18n::t("saved_restart").to_string(), move || agent::save_heartbeat(secs));
                        cx.notify();
                    },
                ))
            }))))
            .when_some(self.agent_msg_for(4), |d, m| d.child(m))
    }

    /// Options the orb saved (model, effort, mode …): shown, and resettable to the harness default.
    fn prefs_module(&self, cfg: &AgentCfg, cx: &mut Context<Self>) -> Div {
        let mut m = ui::module().child(ui::module_head(5, i18n::t("model_options")));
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
        let mut m = ui::module().child(ui::module_head(6, i18n::t("api_keys")).child(ui::label("~/.config/os/secrets.env").text_color(style::faint())));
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

    fn restart_module(&self, cfg: &AgentCfg, cx: &mut Context<Self>) -> Div {
        let running = cfg.shell_running;
        ui::module()
            .child(ui::module_head(7, i18n::t("restart")).child(div().flex().items_center().gap(px(8.0)).child(ui::dot(running)).child(ui::label(if running { i18n::t("shell_running") } else { i18n::t("restart_none") }))))
            .child(ui::note(i18n::t("restart_note")))
            .child(
                div()
                    .flex()
                    .gap(px(8.0))
                    .child(if running {
                        ui::key("agent-restart", i18n::t("restart_agent"), false).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.agent_write(cx, 7, i18n::t("agent_restarting").to_string(), agent::restart_agent);
                            cx.notify();
                        }))
                    } else {
                        ui::key_off("agent-restart", i18n::t("restart_agent"))
                    })
                    .child(self.armed_key("agent-restart-shell".into(), i18n::t("restart_shell"), cx, |this, cx| {
                        this.agent_msg_at = 7;
                        this.restart_shell(cx, |this, m| this.agent_msg = m)
                    })),
            )
            .when_some(self.agent_msg_for(7), |d, m| d.child(m))
    }
}
