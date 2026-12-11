//! Settings > Data > Timeline (os-timeline): recording on or paused, how many days are kept, the apps
//! and window titles never recorded (edited as ~/.config/os/timeline.json), and deleting a day or
//! everything. The shell's collector reads the same file, so a change applies without a restart.
use super::{Body, Ctl, Val};
use crate::{i18n, sys, Settings};
use gpui::Context;
use os_timeline::{Prefs, MAX_DAYS};

/// What the rows show: the prefs and the recorded days (newest first, with their entry counts).
#[derive(Default)]
pub struct Tl {
    pub prefs: Option<Prefs>,
    /// The day the delete row acts on (an index into `days`).
    pub pick: usize,
    pub days: Vec<(String, usize)>,
    pub bytes: u64,
}

fn read() -> (Prefs, Vec<(String, usize)>, u64) {
    let dir = os_timeline::dir();
    let mut days: Vec<(String, usize)> = os_timeline::days(&dir).into_iter().map(|d| {
        let n = os_timeline::read_day(&dir, &d).len();
        (d, n)
    }).collect();
    days.reverse();
    (Prefs::load(&os_timeline::prefs_path()), days, os_timeline::usage(&dir).1)
}

/// "TODAY · 214", "TUE 1 DEC · 38".
fn day_text(day: &str, n: usize) -> String {
    let today = chrono::Local::now().date_naive();
    let name = match chrono::NaiveDate::parse_from_str(day, "%Y-%m-%d") {
        Ok(d) if d == today => i18n::t("tl_today").to_string(),
        Ok(d) if d == today - chrono::Duration::days(1) => i18n::t("tl_yesterday").to_string(),
        Ok(d) => d.format("%d.%m.%Y").to_string(),
        Err(_) => day.to_string(),
    };
    format!("{name} · {}", i18n::tf("n_items", n))
}

impl Settings {
    pub(crate) fn load_timeline(&mut self, cx: &mut Context<Self>) {
        self.bg(cx, read, |this, (prefs, days, bytes), _| {
            this.tl.pick = this.tl.pick.min(days.len().saturating_sub(1));
            this.tl = super::timeline::Tl { prefs: Some(prefs), days, bytes, pick: this.tl.pick };
        });
    }

    pub(super) fn timeline_rows(&mut self, b: &mut Body, cx: &mut Context<Self>) {
        self.rows(b, Some(i18n::t("tl_head")), &["tl_record", "tl_days", "tl_exclude", "tl_day", "tl_delete_day", "tl_delete_all"], cx);
    }

    pub(super) fn timeline_ctl(&self, id: &str) -> Ctl {
        let Some(p) = self.tl.prefs.as_ref() else { return Ctl::Loading };
        let days = &self.tl.days;
        match id {
            "tl_record" => Ctl::Toggle(!p.paused),
            "tl_days" => Ctl::Level { v: p.days as f64, min: 1.0, max: MAX_DAYS as f64, step: 1.0, text: i18n::tf("n_days", p.days) },
            "tl_exclude" => Ctl::Action { icon: os_ui::icons::Icon::Rename,
                label: i18n::t("tl_edit").to_string(),
                value: i18n::tf("tl_excluded", p.exclude_apps.len() + p.exclude_titles.len()),
                danger: false,
            },
            "tl_day" if days.is_empty() => Ctl::Info(i18n::t("tl_none").to_string()),
            "tl_day" => {
                let (d, n) = &days[self.tl.pick.min(days.len() - 1)];
                Ctl::Level { v: self.tl.pick as f64, min: 0.0, max: (days.len() - 1) as f64, step: 1.0, text: day_text(d, *n) }
            }
            "tl_delete_day" if days.is_empty() => Ctl::Hidden,
            "tl_delete_day" => Ctl::Action { icon: os_ui::icons::Icon::Trash, label: i18n::t("tl_delete").to_string(), value: String::new(), danger: true },
            "tl_delete_all" => Ctl::Action { icon: os_ui::icons::Icon::Trash, label: i18n::t("tl_delete_all_key").to_string(), value: sys::fmt_bytes(self.tl.bytes), danger: true },
            _ => Ctl::Hidden,
        }
    }

    pub(super) fn timeline_set(&mut self, id: &'static str, v: Val, cx: &mut Context<Self>) {
        let Some(mut p) = self.tl.prefs.clone() else { return };
        let save = |p: Prefs| move || p.save(&os_timeline::prefs_path()).map_err(|e| e.to_string());
        match (id, v) {
            ("tl_record", Val::Bool(on)) => {
                p.paused = !on;
                self.tl.prefs = Some(p.clone());
                self.row_work(id, None, cx, save(p), |_, _| {});
            }
            ("tl_days", Val::Num(n)) => {
                p.days = (n.round() as u32).clamp(1, MAX_DAYS);
                self.tl.prefs = Some(p.clone());
                self.debounce(id, 500, cx, move |this, cx| this.row_work(id, None, cx, save(p), |_, _| {}));
            }
            ("tl_exclude", Val::Press) => {
                // The file is written with its defaults first, so the editor opens on real lists.
                self.row_work(id, None, cx, move || {
                    let path = os_timeline::prefs_path();
                    Prefs::load(&path).save(&path).map_err(|e| e.to_string())?;
                    sys::spawn("xdg-open", &[&path.to_string_lossy()]).map_err(|e| e.text())
                }, |_, _| {});
            }
            ("tl_day", Val::Num(n)) => self.tl.pick = (n.round().max(0.0) as usize).min(self.tl.days.len().saturating_sub(1)),
            ("tl_delete_day", Val::Press) => {
                let Some((day, _)) = self.tl.days.get(self.tl.pick).cloned() else { return };
                let done = Some(i18n::t("tl_deleted").to_string());
                self.row_work(id, done, cx, move || os_timeline::delete_day(&os_timeline::dir(), &os_timeline::prefs_path(), &day).map_err(|e| e.to_string()), |this, cx| this.load_timeline(cx));
            }
            ("tl_delete_all", Val::Press) => {
                let done = Some(i18n::t("tl_deleted").to_string());
                self.row_work(id, done, cx, || os_timeline::delete_all(&os_timeline::dir(), &os_timeline::prefs_path()).map_err(|e| e.to_string()), |this, cx| this.load_timeline(cx));
            }
            _ => {}
        }
    }
}
