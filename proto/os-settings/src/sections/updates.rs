//! System updates: `checkupdates` counts what is pending (against a private copy of the package
//! databases); UPDATE opens a terminal running `sudo pacman -Syu`. Nothing updates silently.
use super::{Body, Ctl, Val};
use crate::{account, i18n, sys, Load, Settings};
use gpui::Context;

impl Settings {
    pub(crate) fn check_updates(&mut self, cx: &mut Context<Self>) {
        self.updates = Some(Load::Loading);
        self.bg(cx, account::pending_updates, |this, r, _| this.updates = Some(r.into()));
    }

    pub(super) fn updates_section(&mut self, b: &mut Body, cx: &mut Context<Self>) {
        self.rows(b, None, &["updates_check", "updates_run"], cx);
    }

    pub(super) fn updates_ctl(&self, id: &str) -> Ctl {
        match id {
            "updates_check" => {
                let value = match &self.updates {
                    None => String::new(),
                    Some(Load::Loading) => return Ctl::Loading,
                    Some(Load::Failed(e)) => e.clone(),
                    Some(Load::Ready(0)) => i18n::t("up_to_date").to_string(),
                    Some(Load::Ready(n)) => i18n::tf("n_pending", n),
                };
                Ctl::Action { label: i18n::t("check").to_string(), value, danger: false }
            }
            "updates_run" => Ctl::Action { label: i18n::t("update").to_string(), value: String::new(), danger: false },
            _ => Ctl::Hidden,
        }
    }

    pub(super) fn updates_set(&mut self, id: &'static str, v: Val, cx: &mut Context<Self>) {
        match (id, v) {
            ("updates_check", Val::Press) => self.check_updates(cx),
            ("updates_run", Val::Press) => {
                let title = i18n::t("sec_updates").to_string();
                self.row_work(id, Some(i18n::t("opened_terminal").to_string()), cx, move || sys::terminal(&title, account::UPDATE_SCRIPT).map_err(|e| e.text()), |this, _| this.updates = None);
            }
            _ => {}
        }
    }
}
