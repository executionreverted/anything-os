//! Machine facts: host, kernel, uptime, CPU, memory, GPU.
use super::loading;
use crate::i18n::{self, Upper};
use crate::{sys, ui, Load, Settings};
use gpui::{div, prelude::*, px, AnyElement, ClickEvent, Context};
use os_ui::style;

impl Settings {
    pub(crate) fn load_about(&mut self, cx: &mut Context<Self>) {
        self.bg(cx, sys::about, |this, a, _| this.about = Load::Ready(a));
    }

    pub(super) fn about_section(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let id = ui::module()
            .child(ui::module_head(1, i18n::t("system")))
            .child(div().font_family(style::mono()).text_size(px(style::size::TITLE)).text_color(style::text()).child("LLM-FIRST OS"));
        let a = match &self.about {
            Load::Ready(a) => a.clone(),
            _ => return vec![id.into_any_element(), loading()],
        };
        let unknown = || i18n::t("unknown").to_string();
        let or_unknown = |s: &str| if s.is_empty() { unknown() } else { s.to_string() };
        let used_kb = a.mem_total_kb.saturating_sub(a.mem_avail_kb);
        let mem = if a.mem_total_kb > 0 {
            format!("{} / {} · {}", sys::fmt_bytes(used_kb * 1024), sys::fmt_bytes(a.mem_total_kb * 1024), i18n::tf("mem_fmt", format!("{}%", used_kb * 100 / a.mem_total_kb)))
        } else {
            unknown()
        };
        let gpu = if a.gpu.is_empty() {
            unknown()
        } else if a.software_render {
            format!("{} · {}", a.gpu, i18n::t("software_render"))
        } else {
            a.gpu.clone()
        };
        let sysm = ui::module()
            .child(
                ui::module_head(2, i18n::t("sec_about")).child(ui::key("about-refresh", i18n::t("refresh"), false).on_click(cx.listener(
                    |this, _: &ClickEvent, _, cx| {
                        this.load_about(cx);
                        cx.notify();
                    },
                ))),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(ui::kv(i18n::t("hostname"), or_unknown(&a.hostname)))
                    .child(ui::kv(i18n::t("kernel"), or_unknown(&a.kernel)))
                    .child(ui::kv(i18n::t("uptime"), sys::fmt_uptime(a.uptime_secs)))
                    .child(ui::kv(i18n::t("cpu"), format!("{} · {}", or_unknown(&a.cpu), i18n::tf("cores", a.cores).upper())))
                    .child(ui::kv(i18n::t("memory"), mem))
                    .child(ui::kv(i18n::t("gpu"), gpu)),
            );
        vec![id.into_any_element(), sysm.into_any_element()]
    }
}
