//! Attic retention and the sizes of ~/attic and ~/artifacts.
use super::value_block;
use crate::{i18n, sys, ui, Load, Settings};
use gpui::{div, prelude::*, px, AnyElement, ClickEvent, Context};
use os_ui::style;

impl Settings {
    pub(crate) fn load_data(&mut self, cx: &mut Context<Self>) {
        self.bg(
            cx,
            || (sys::attic_days(), sys::dir_info(&sys::attic_dir()), sys::dir_info(&sys::artifacts_dir())),
            |this, (days, attic, artifacts), _| {
                this.attic_days = days;
                this.data = Load::Ready((attic, artifacts));
            },
        );
    }

    fn set_attic_days(&mut self, days: u64, cx: &mut Context<Self>) {
        let days = days.clamp(1, 30);
        if days == self.attic_days {
            return;
        }
        self.attic_days = days;
        self.bg(cx, move || sys::save_attic_days(days), |this, r, _| {
            this.data_msg = Some(r.map(|_| i18n::t("saved").to_string()));
        });
    }

    fn open_attic(&mut self, cx: &mut Context<Self>) {
        self.bg(cx, sys::open_attic, |this, r, _| {
            this.data_msg = r.err().map(|e| Err(e.text()));
        });
    }

    pub(super) fn data_section(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let days = self.attic_days;
        let retention = ui::module()
            .child(ui::module_head(1, i18n::t("attic_days")))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(16.0))
                    .child(ui::key("days-down", "−", false).w(px(44.0)).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.set_attic_days(days.saturating_sub(1), cx);
                        cx.notify();
                    })))
                    .child(div().w(px(80.0)).flex().justify_center().child(ui::dots(&format!("{days:02}"), 5.0)))
                    .child(ui::key("days-up", "+", false).w(px(44.0)).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.set_attic_days(days + 1, cx);
                        cx.notify();
                    })))
                    .child(ui::label(i18n::t("days")))
                    .child(div().flex_1())
                    .child(ui::label("1–30").text_color(style::faint())),
            )
            .child(ui::note(i18n::t("attic_note")))
            .when(std::env::var("OS_ATTIC_DAYS").is_ok(), |d| d.child(ui::error(i18n::t("env_attic_override"))))
            .when_some(ui::message(&self.data_msg), |d, m| d.child(m));

        let refresh = ui::key("data-refresh", i18n::t("refresh"), false).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
            this.data_msg = None;
            this.load_data(cx);
            cx.notify();
        }));
        let (attic, artifacts) = match &self.data {
            Load::Ready((a, b)) => (Some(a.clone()), Some(b.clone())),
            _ => (None, None),
        };
        let attic_m = ui::module()
            .child(ui::module_head(2, &format!("{} · ~/attic", i18n::t("attic"))).child(refresh))
            .child(match &attic {
                None => ui::status(i18n::t("loading")).into_any_element(),
                Some(a) => div()
                    .flex()
                    .items_start()
                    .gap(px(32.0))
                    .child(value_block(i18n::t("entries"), ui::dots(&format!("{}", a.entries), 4.0), String::new()))
                    .child(value_block(i18n::t("size"), ui::mono(sys::fmt_bytes(a.bytes)).text_size(px(style::size::LEAD)).into_any_element(), String::new()))
                    .into_any_element(),
            })
            .child(div().flex().child(ui::key("open-attic", i18n::t("open_attic"), false).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.open_attic(cx);
                cx.notify();
            }))));

        let art_m = ui::module().child(ui::module_head(3, &format!("{} · ~/artifacts", i18n::t("artifacts")))).child(match &artifacts {
            None => ui::status(i18n::t("loading")).into_any_element(),
            Some(a) if !a.exists => ui::status(i18n::t("folder_missing")).into_any_element(),
            Some(a) => div()
                .flex()
                .items_start()
                .gap(px(32.0))
                .child(value_block(i18n::t("files"), ui::dots(&format!("{}", a.files), 4.0), String::new()))
                .child(value_block(i18n::t("size"), ui::mono(sys::fmt_bytes(a.bytes)).text_size(px(style::size::LEAD)).into_any_element(), String::new()))
                .into_any_element(),
        });
        vec![retention.into_any_element(), attic_m.into_any_element(), art_m.into_any_element()]
    }
}
