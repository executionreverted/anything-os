//! Attic retention (how long discarded things stay), the desktop cleanup (unused, unpinned tiles go to
//! the attic; the shell runs it), the sizes of ~/attic and ~/artifacts, and the clipboard history (on
//! by default; os-ctl keeps it, the launcher lists it with Super+Ctrl+V).
use super::{Body, Ctl, Val};
use crate::{i18n, prefs, sys, Load, Settings};
use gpui::Context;
use serde_json::json;

impl Settings {
    pub(crate) fn load_data(&mut self, cx: &mut Context<Self>) {
        self.load_snapshots(cx);
        self.load_timeline(cx);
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
        self.rows(b, None, &["attic_days", "desktop_cleanup", "cleanup_days", "open_attic", "artifacts", "clip_history", "clip_clear"], cx);
        self.timeline_rows(b, cx);
        self.snapshots_section(b, cx);
    }

    pub(super) fn data_ctl(&self, id: &str) -> Ctl {
        let sizes = self.data.ready();
        match id {
            "attic_days" if std::env::var("OS_ATTIC_DAYS").is_ok() => Ctl::Off(i18n::t("env_attic_override").to_string()),
            "attic_days" => Ctl::Level { v: self.attic_days as f64, min: 1.0, max: 30.0, step: 1.0, text: i18n::tf("n_days", self.attic_days) },
            "open_attic" => Ctl::Action { icon: os_ui::icons::Icon::FolderOpen,
                label: i18n::t("open").to_string(),
                value: sizes.map(|(a, _)| i18n::tf("n_items", a.entries) + ", " + &sys::fmt_bytes(a.bytes)).unwrap_or_default(),
                danger: false,
            },
            "artifacts" => match sizes {
                None => Ctl::Loading,
                Some((_, a)) if !a.exists => Ctl::Off(i18n::t("folder_missing").to_string()),
                Some((_, a)) => Ctl::Action { icon: os_ui::icons::Icon::FolderOpen, label: i18n::t("open").to_string(), value: i18n::tf("n_files", a.files) + ", " + &sys::fmt_bytes(a.bytes), danger: false },
            },
            "desktop_cleanup" => Ctl::Choice(
                super::opts(&[("off", "cleanup_off"), ("daily", "cleanup_daily"), ("weekly", "cleanup_weekly"), ("custom", "cleanup_custom")]),
                self.prefs.desktop_cleanup.clone(),
            ),
            "cleanup_days" if self.prefs.desktop_cleanup == "custom" => {
                let (min, max, _) = prefs::CLEANUP_DAYS;
                Ctl::Level { v: self.prefs.cleanup_days as f64, min: min as f64, max: max as f64, step: 1.0, text: i18n::tf("n_days", self.prefs.cleanup_days) }
            }
            "clip_history" => Ctl::Toggle(self.prefs.clipboard_history),
            "clip_clear" => Ctl::Action { icon: os_ui::icons::Icon::Trash, label: i18n::t("clear").to_string(), value: String::new(), danger: true },
            "snapshots" => self.snapshots_ctl(),
            _ if id.starts_with("tl_") => self.timeline_ctl(id),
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
            ("desktop_cleanup", Val::Pick(v)) if prefs::CLEANUPS.contains(&v.as_str()) => {
                self.prefs.desktop_cleanup = v.clone();
                self.row_work(id, None, cx, move || prefs::set("desktop_cleanup", json!(v)), |_, _| {});
            }
            ("cleanup_days", Val::Num(n)) => {
                let (min, max, _) = prefs::CLEANUP_DAYS;
                let days = (n.round() as u64).clamp(min, max);
                self.prefs.cleanup_days = days;
                self.debounce(id, 500, cx, move |this, cx| this.row_work(id, None, cx, move || prefs::set("desktop_cleanup_days", json!(days)), |_, _| {}));
            }
            ("clip_history", Val::Bool(on)) => {
                self.prefs.clipboard_history = on;
                self.row_work(id, None, cx, move || prefs::set("clipboard_history", json!(on)), |_, _| {});
            }
            ("clip_clear", Val::Press) => {
                let done = Some(i18n::t("clip_cleared").to_string());
                self.row_work(id, done, cx, || sys::run("os-ctl", &["clip", "clear"]).map(|_| ()).map_err(|e| e.text()), |_, _| {});
            }
            (_, v) if id.starts_with("tl_") => self.timeline_set(id, v, cx),
            _ => {}
        }
    }
}
