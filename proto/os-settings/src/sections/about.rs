//! Machine facts: host, kernel, uptime, CPU, memory, GPU.
use super::{Body, Ctl};
use crate::{i18n, sys, Load, Settings};
use gpui::Context;

impl Settings {
    pub(crate) fn load_about(&mut self, cx: &mut Context<Self>) {
        self.bg(cx, sys::about, |this, a, _| this.about = Load::Ready(a));
    }

    pub(super) fn about_section(&mut self, b: &mut Body, cx: &mut Context<Self>) {
        self.rows(b, None, &["hostname", "kernel", "uptime", "cpu", "memory", "gpu"], cx);
    }

    pub(super) fn about_ctl(&self, id: &str) -> Ctl {
        let Some(a) = self.about.ready() else { return Ctl::Loading };
        let known = |s: &str| if s.is_empty() { i18n::t("unknown").to_string() } else { s.to_string() };
        Ctl::Info(match id {
            "hostname" => known(&a.hostname),
            "kernel" => known(&a.kernel),
            "uptime" => sys::fmt_uptime(a.uptime_secs),
            "cpu" => format!("{} ({})", known(&a.cpu), i18n::tf("cores", a.cores)),
            "memory" if a.mem_total_kb > 0 => {
                let used = a.mem_total_kb.saturating_sub(a.mem_avail_kb);
                format!("{} / {} ({}%)", sys::fmt_bytes(used * 1024), sys::fmt_bytes(a.mem_total_kb * 1024), used * 100 / a.mem_total_kb)
            }
            "gpu" if a.software_render && !a.gpu.is_empty() => format!("{} ({})", a.gpu, i18n::t("software_render")),
            "memory" | "gpu" => known(if id == "gpu" { &a.gpu } else { "" }),
            _ => return Ctl::Hidden,
        })
    }
}
