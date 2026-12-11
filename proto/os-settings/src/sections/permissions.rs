//! Agent permissions: how permission requests are answered and whether the agent may use sudo (the
//! root-owned /etc/os/agent-policy, written through pkexec: agent.rs), forgetting the session's
//! approvals, and the standing grants in grants.json with a REVOKE key each.
use super::{list_row, opts, Body, Ctl, Val};
use crate::agent::{self, APPROVALS};
use crate::{grants, i18n, ui, Load, Settings};
use gpui::{div, prelude::*, Context};
use os_ui::style;

impl Settings {
    pub(crate) fn load_grants(&mut self, cx: &mut Context<Self>) {
        self.bg(cx, grants::load, |this, r, _| this.grants = r.into());
    }

    pub(super) fn permissions(&mut self, b: &mut Body, cx: &mut Context<Self>) {
        self.rows(b, None, &["approvals", "forget_approvals"], cx);
        let mode = self.agent.ready().map(|a| a.approvals.clone()).unwrap_or_default();
        let desc = match mode.as_str() {
            "session" => i18n::t("approve_session_desc"),
            "all" => i18n::t("approve_all_desc"),
            _ => i18n::t("approve_ask_desc"),
        };
        b.push(ui::module().child(ui::note(desc)).when(mode == "all", |d| d.child(ui::error(i18n::t("approve_all_warning")))));
        self.rows(b, None, &["agent_sudo"], cx);
        let sudo = self.agent.ready().is_some_and(|a| a.sudo);
        b.push(ui::module().child(ui::note(i18n::t(if sudo { "agent_sudo_on_desc" } else { "agent_sudo_off_desc" }))).when(sudo, |d| d.child(ui::error(i18n::t("agent_sudo_warning")))));
        b.push(self.grants_module(cx));
    }

    fn grants_module(&mut self, cx: &mut Context<Self>) -> gpui::Div {
        let mut m = ui::module().child(ui::head(i18n::t("l_grants")));
        match &self.grants {
            Load::Loading => m = m.child(ui::status(i18n::t("loading"))),
            Load::Failed(e) => m = m.child(ui::error(e)),
            Load::Ready(list) if list.is_empty() => m = m.child(ui::status(i18n::t("no_grants"))),
            Load::Ready(list) => {
                for g in list.clone() {
                    let key = g.key.clone();
                    let revoke = self.armed_key(format!("revoke-{}", g.key), i18n::t("revoke"), cx, move |this, cx| {
                        let key = key.clone();
                        this.row_work("grants", Some(i18n::tf("revoked", &key)), cx, move || grants::revoke(&key), |this, cx| this.load_grants(cx));
                    });
                    m = m.child(
                        list_row()
                            .child(div().flex_1().min_w_0().flex().flex_col().child(ui::mono(g.key.clone()).truncate()).when(!g.title.is_empty(), |d| d.child(ui::label(g.title.clone()).text_color(style::faint()).truncate())))
                            .child(revoke),
                    );
                }
            }
        }
        let msg = self.row_msg.as_ref().filter(|(r, _)| *r == "grants").map(|(_, m)| m.clone());
        m.when_some(msg.and_then(|x| ui::message(&Some(x))), |d, x| d.child(x)).child(ui::label(i18n::t("grants_note")).text_color(style::faint()))
    }

    pub(super) fn permissions_ctl(&self, id: &str) -> Ctl {
        match id {
            "approvals" => match &self.agent {
                Load::Loading => Ctl::Loading,
                Load::Failed(e) => Ctl::Off(e.clone()),
                Load::Ready(a) => Ctl::Choice(opts(&[("ask", "approve_ask"), ("session", "approve_session"), ("all", "approve_all")]), a.approvals.clone()),
            },
            "agent_sudo" => match &self.agent {
                Load::Loading => Ctl::Loading,
                Load::Failed(e) => Ctl::Off(e.clone()),
                Load::Ready(a) => Ctl::Toggle(a.sudo),
            },
            "forget_approvals" => Ctl::Action { icon: os_ui::icons::Icon::Erase, label: i18n::t("forget").to_string(), value: String::new(), danger: false },
            "grants" => match &self.grants {
                Load::Ready(l) => Ctl::Open(l.len().to_string()),
                Load::Loading => Ctl::Loading,
                Load::Failed(e) => Ctl::Off(e.clone()),
            },
            _ => Ctl::Hidden,
        }
    }

    pub(super) fn permissions_set(&mut self, id: &'static str, v: Val, cx: &mut Context<Self>) {
        match (id, v) {
            ("approvals", Val::Pick(mode)) if APPROVALS.contains(&mode.as_str()) => {
                if let Load::Ready(a) = &mut self.agent {
                    a.approvals = mode.clone();
                }
                self.row_work(id, None, cx, move || agent::save_approvals(&mode), |this, cx| this.load_agent(cx));
            }
            ("agent_sudo", Val::Bool(on)) => {
                if let Load::Ready(a) = &mut self.agent {
                    a.sudo = on;
                }
                self.row_work(id, None, cx, move || agent::save_sudo(on), |this, cx| this.load_agent(cx));
            }
            ("forget_approvals", Val::Press) => self.row_work(id, Some(i18n::t("approvals_forgotten").to_string()), cx, agent::forget_session_approvals, |_, _| {}),
            _ => {}
        }
    }
}
