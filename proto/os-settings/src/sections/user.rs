//! The account: who is signed in, and its password, which unlocks the lock screen (a PIN is fine).
//! Setting or changing it runs `passwd` in a terminal (PAM asks there; nothing passes through
//! Settings). Without a password the lock still blanks the screen but opens with Enter.
use super::{Body, Ctl, Val};
use crate::{account, i18n, sys, Load, Settings};
use gpui::Context;

impl Settings {
    pub(crate) fn load_user(&mut self, cx: &mut Context<Self>) {
        self.read_once("user", cx, account::user, |this, r, _| match r {
            Ok(u) => this.user.replace(u),
            Err(e) => {
                this.user = Load::Failed(e.text());
                true
            }
        });
    }

    pub(super) fn user_section(&mut self, b: &mut Body, cx: &mut Context<Self>) {
        self.rows(b, None, &["user_name", "password"], cx);
    }

    pub(super) fn user_ctl(&self, id: &str) -> Ctl {
        let u = match &self.user {
            Load::Loading => return Ctl::Loading,
            Load::Failed(e) => return Ctl::Off(e.clone()),
            Load::Ready(u) => u,
        };
        match id {
            "user_name" => {
                let role = i18n::t(if u.admin { "administrator" } else { "standard_user" });
                Ctl::Info(if u.full_name.is_empty() { format!("{} ({role})", u.login) } else { format!("{} ({}, {role})", u.full_name, u.login) })
            }
            "password" if u.has_password => Ctl::Action { label: i18n::t("change").to_string(), value: String::new(), danger: false },
            "password" => Ctl::Action { label: i18n::t("set_password").to_string(), value: i18n::t("no_password").to_string(), danger: false },
            _ => Ctl::Hidden,
        }
    }

    pub(super) fn user_set(&mut self, id: &'static str, v: Val, cx: &mut Context<Self>) {
        if let ("password", Val::Press) = (id, v) {
            let Some(u) = self.user.ready() else { return };
            let script = account::passwd_script(u);
            let title = i18n::t("l_password").to_string();
            self.row_work(id, Some(i18n::t("opened_terminal").to_string()), cx, move || sys::terminal(&title, &script).map_err(|e| e.text()), |_, _| {});
        }
    }
}
