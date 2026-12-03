//! Date and time: the time zone (searchable list) and network time. Both go through timedated; when
//! polkit cannot ask for a password, the row offers the same command with sudo in a terminal.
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
            "timezone" => Ctl::Action { label: i18n::t("change").to_string(), value: t.zone.replace('_', " "), danger: false },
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
            ("ntp", Val::Bool(on)) => self.time_change(id, timedate::ntp_args(on), cx),
            _ => {}
        }
    }

    pub(crate) fn set_zone(&mut self, zone: String, cx: &mut Context<Self>) {
        self.time_change("timezone", timedate::zone_args(&zone), cx);
    }

    fn time_change(&mut self, id: &'static str, args: Vec<String>, cx: &mut Context<Self>) {
        self.sudo_fallback = None;
        self.row_msg = None;
        self.bg(cx, {
            let args = args.clone();
            move || timedate::change(&args).map_err(|e| e.text())
        }, move |this, r, cx| {
            if let Err(e) = r {
                if timedate::needs_auth(&e) {
                    this.sudo_fallback = Some((id, timedate::sudo_script(&args)));
                } else {
                    this.row_msg = Some((id, Err(e)));
                }
            }
            this.load_time(cx);
        });
    }
}
