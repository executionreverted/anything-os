//! Interface language and the shell restart that applies it to the desktop.
use crate::i18n::{self, Lang};
use crate::{sys, ui, Settings};
use gpui::{div, prelude::*, AnyElement, ClickEvent, Context, SharedString};
use os_ui::style;

impl Settings {
    pub(super) fn language(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let cur = i18n::lang();
        let seg = ui::segmented().children([(Lang::En, "ENGLISH"), (Lang::Tr, "TÜRKÇE")].into_iter().map(|(l, name)| {
            ui::segment(SharedString::from(format!("lang-{}", l.code())), name, cur == l).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.set_lang(l, cx);
                cx.notify();
            }))
        }));
        let picker = ui::module()
            .child(ui::module_head(1, i18n::t("ui_language")).child(ui::mono(cur.code().to_uppercase()).text_color(style::faint())))
            .child(div().flex().child(seg))
            .when(std::env::var("OS_LANG").is_ok(), |d| d.child(ui::error(i18n::t("env_override"))));

        let restart = ui::module()
            .child(ui::module_head(2, i18n::t("restart_shell")))
            .child(ui::note(i18n::t("lang_note")))
            .child(div().flex().child(self.armed_key("restart-shell".into(), i18n::t("restart_shell"), cx, |this, cx| {
                this.restart_shell(cx, |this, m| this.lang_msg = m)
            })))
            .when_some(ui::message(&self.lang_msg), |d, m| d.child(m));
        vec![picker.into_any_element(), restart.into_any_element()]
    }

    fn set_lang(&mut self, lang: Lang, cx: &mut Context<Self>) {
        i18n::set_lang(lang);
        self.bg(cx, move || sys::save_lang(lang.code()), move |this, r, _| {
            this.lang_msg = Some(r.map(|_| i18n::tf("lang_saved", lang.code().to_uppercase())));
        });
    }

    /// Kills os-shell (os-shell-start brings it back); `report` stores the outcome in a section's message.
    pub(crate) fn restart_shell(&mut self, cx: &mut Context<Self>, report: fn(&mut Self, crate::Msg)) {
        self.bg(cx, sys::restart_shell, move |this, r, _| {
            let m = match r {
                Ok(true) => Ok(i18n::t("restart_done").to_string()),
                Ok(false) => Err(i18n::t("restart_none").to_string()),
                Err(e) => Err(e),
            };
            report(this, Some(m));
        });
    }
}
