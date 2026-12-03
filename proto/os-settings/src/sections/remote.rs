//! Remote login (Network section): whether the firewall lets SSH in. Everything else that comes in
//! stays blocked; going out is always allowed.
use super::{Body, Ctl};
use crate::{firewall, i18n, Load, Settings};
use gpui::Context;

impl Settings {
    pub(crate) fn load_firewall(&mut self, cx: &mut Context<Self>) {
        self.read_once("firewall", cx, firewall::load, |this, f, _| this.firewall.replace(f));
    }

    pub(super) fn remote_section(&mut self, b: &mut Body, cx: &mut Context<Self>) {
        self.rows(b, Some(i18n::t("grp_firewall")), &["ssh_access"], cx);
    }

    pub(super) fn remote_ctl(&self) -> Ctl {
        match &self.firewall {
            Load::Loading => Ctl::Loading,
            Load::Failed(e) => Ctl::Off(e.clone()),
            Load::Ready(None) => Ctl::Off(i18n::t("firewall_missing").to_string()),
            Load::Ready(Some(f)) if !f.enabled => Ctl::Off(i18n::t("firewall_off").to_string()),
            Load::Ready(Some(f)) => Ctl::Toggle(f.ssh),
        }
    }

    pub(super) fn remote_set(&mut self, on: bool, cx: &mut Context<Self>) {
        if let Load::Ready(Some(f)) = &mut self.firewall {
            f.ssh = on;
        }
        self.row_work("ssh_access", None, cx, move || firewall::set_ssh(on).map_err(|e| e.text()), |this, cx| this.load_firewall(cx));
    }
}
