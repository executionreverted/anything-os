//! Interface language and the shell restart that applies it to the desktop.
use super::{Body, Ctl, Val};
use crate::i18n::{self, Lang};
use crate::{sys, ui, Settings};
use gpui::{prelude::*, Context};

impl Settings {
    pub(super) fn language(&mut self, b: &mut Body, cx: &mut Context<Self>) {
        self.rows(b, None, &["lang", "restart_shell"], cx);
        if std::env::var("OS_LANG").is_ok() {
            b.push(ui::module().child(ui::error(i18n::t("env_override"))));
        }
    }

    pub(super) fn language_ctl(&self, id: &str) -> Ctl {
        match id {
            "lang" => Ctl::Choice(vec![("en".into(), "English".into()), ("tr".into(), "Türkçe".into())], i18n::lang().code().to_string()),
            "restart_shell" => Ctl::Action { icon: os_ui::icons::Icon::RotateCw, label: i18n::t("restart").to_string(), value: String::new(), danger: true },
            _ => Ctl::Hidden,
        }
    }

    pub(super) fn language_set(&mut self, id: &'static str, v: Val, cx: &mut Context<Self>) {
        match (id, v) {
            ("lang", Val::Pick(code)) => {
                let lang = Lang::from_code(&code);
                i18n::set_lang(lang);
                self.row_work(id, Some(i18n::t("lang_saved").to_string()), cx, move || sys::save_lang(lang.code()), |_, _| {});
            }
            ("restart_shell", Val::Press) => self.restart_shell(id, cx),
            _ => {}
        }
    }

    /// Kills os-shell (os-shell-start brings it back); the outcome shows under row `id`.
    pub(crate) fn restart_shell(&mut self, id: &'static str, cx: &mut Context<Self>) {
        self.bg(cx, sys::restart_shell, move |this, r, _| {
            let m = match r {
                Ok(true) => Ok(i18n::t("restart_done").to_string()),
                Ok(false) => Err(i18n::t("restart_none").to_string()),
                Err(e) => Err(e),
            };
            this.row_msg = Some((id, m));
        });
    }
}
