//! Date and time: the time zone (searchable list) and network time, both through timedated (polkit).
use super::picker::PickKind;
use super::{Body, Ctl, Val};
use crate::{catalog, i18n, timedate, Load, Settings};
use gpui::Context;

impl Settings {
    pub(crate) fn load_time(&mut self, cx: &mut Context<Self>) {
        self.read_once("time", cx, timedate::load, |this, r, _| match r {
            Ok(t) => this.time.replace(t),
            Err(e) => {
                this.time = Load::Failed(e.text());
                true
            }
        });
    }

    pub(super) fn datetime(&mut self, b: &mut Body, cx: &mut Context<Self>) {
        self.rows(b, None, &["timezone", "ntp"], cx);
        if self.picker.as_ref().is_some_and(|p| p.kind == PickKind::Zone) {
            if let Some(p) = self.picker_module(cx) {
                b.push(p);
            }
        }
    }

    pub(super) fn datetime_ctl(&self, id: &str) -> Ctl {
        let t = match &self.time {
            Load::Loading => return Ctl::Loading,
            Load::Failed(e) => return Ctl::Off(e.clone()),
            Load::Ready(t) => t,
        };
        match id {
            "timezone" => Ctl::Action { icon: os_ui::icons::Icon::Clock, label: i18n::t("change").to_string(), value: t.zone.replace('_', " "), danger: false },
            "ntp" if !t.can_ntp => Ctl::Off(i18n::t("ntp_unavailable").to_string()),
            "ntp" => Ctl::Toggle(t.ntp),
            _ => Ctl::Hidden,
        }
    }

    pub(super) fn datetime_set(&mut self, id: &'static str, v: Val, cx: &mut Context<Self>) {
        match (id, v) {
            ("timezone", Val::Press) => {
                if self.section_id() != "datetime" || self.view_home() {
                    if let Some(i) = catalog::section_index("datetime") {
                        self.open_section(i, cx);
                    }
                }
                self.open_picker(PickKind::Zone, cx);
            }
            ("ntp", Val::Bool(on)) => self.row_work(id, None, cx, move || timedate::set_ntp(on).map_err(|e| e.text()), |this, cx| this.load_time(cx)),
            _ => {}
        }
    }

    pub(crate) fn set_zone(&mut self, zone: String, cx: &mut Context<Self>) {
        self.row_work("timezone", None, cx, move || timedate::set_zone(&zone).map_err(|e| e.text()), |this, cx| this.load_time(cx));
    }
}
