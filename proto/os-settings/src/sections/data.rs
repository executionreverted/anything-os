//! Attic retention (how long discarded things stay) and the sizes of ~/attic and ~/artifacts.
use super::{Body, Ctl, Val};
use crate::{i18n, sys, Load, Settings};
use gpui::Context;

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

    pub(super) fn data_section(&mut self, b: &mut Body, cx: &mut Context<Self>) {
        self.rows(b, None, &["attic_days", "open_attic", "artifacts"], cx);
    }

    pub(super) fn data_ctl(&self, id: &str) -> Ctl {
        let sizes = self.data.ready();
        match id {
            "attic_days" if std::env::var("OS_ATTIC_DAYS").is_ok() => Ctl::Off(i18n::t("env_attic_override").to_string()),
            "attic_days" => Ctl::Level { v: self.attic_days as f64, min: 1.0, max: 30.0, step: 1.0, text: i18n::tf("n_days", self.attic_days) },
            "open_attic" => Ctl::Action {
                label: i18n::t("open").to_string(),
                value: sizes.map(|(a, _)| i18n::tf("n_items", a.entries) + ", " + &sys::fmt_bytes(a.bytes)).unwrap_or_default(),
                danger: false,
            },
            "artifacts" => match sizes {
                None => Ctl::Loading,
                Some((_, a)) if !a.exists => Ctl::Off(i18n::t("folder_missing").to_string()),
                Some((_, a)) => Ctl::Action { label: i18n::t("open").to_string(), value: i18n::tf("n_files", a.files) + ", " + &sys::fmt_bytes(a.bytes), danger: false },
            },
            _ => Ctl::Hidden,
        }
    }

    pub(super) fn data_set(&mut self, id: &'static str, v: Val, cx: &mut Context<Self>) {
        match (id, v) {
            ("attic_days", Val::Num(n)) => {
                let days = (n.round() as u64).clamp(1, 30);
                self.attic_days = days;
                self.debounce(id, 500, cx, move |this, cx| this.row_work(id, None, cx, move || sys::save_attic_days(days), |_, _| {}));
            }
            ("open_attic", Val::Press) => self.row_work(id, None, cx, || sys::open_folder(&sys::attic_dir()).map_err(|e| e.text()), |_, _| {}),
            ("artifacts", Val::Press) => self.row_work(id, None, cx, || sys::open_folder(&sys::artifacts_dir()).map_err(|e| e.text()), |_, _| {}),
            _ => {}
        }
    }
}
