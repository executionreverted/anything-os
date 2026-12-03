//! The account: who is signed in, and changing the password with `passwd` in a terminal (PAM asks
//! for the old and new password there; nothing passes through Settings).
use super::{Body, Ctl, Val};
use crate::{account, i18n, sys, Load, Settings};
use gpui::Context;

impl Settings {
    pub(crate) fn load_user(&mut self, cx: &mut Context<Self>) {
        self.bg(cx, account::user, |this, r, _| this.user = r.into());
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
            "password" => Ctl::Action { label: i18n::t("change").to_string(), value: String::new(), danger: false },
            _ => Ctl::Hidden,
        }
    }

    pub(super) fn user_set(&mut self, id: &'static str, v: Val, cx: &mut Context<Self>) {
        if let ("password", Val::Press) = (id, v) {
            let title = i18n::t("l_password").to_string();
            self.row_work(id, Some(i18n::t("opened_terminal").to_string()), cx, move || sys::terminal(&title, account::PASSWD_SCRIPT).map_err(|e| e.text()), |_, _| {});
        }
    }
}
