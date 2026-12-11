//! UI sounds: mode (quiet default / full / off), level and key clicks in settings.json, which the
//! sound engine reads; PREVIEW plays the palette through `os-ctl sound preview`.
use super::{opts, Body, Ctl, Val};
use crate::{i18n, prefs, sys, Settings};
use gpui::Context;
use serde_json::json;

impl Settings {
    pub(super) fn uisounds(&mut self, b: &mut Body, cx: &mut Context<Self>) {
        self.rows(b, None, &["ui_sounds", "ui_sound_level", "key_clicks", "sound_preview"], cx);
    }

    pub(super) fn uisounds_ctl(&self, id: &str) -> Ctl {
        let p = &self.prefs;
        match id {
            "ui_sounds" => Ctl::Choice(opts(&[("quiet", "sounds_quiet"), ("full", "sounds_full"), ("off", "sounds_off")]), p.ui_sounds.clone()),
            "ui_sound_level" if p.ui_sounds == "off" => Ctl::Off(i18n::t("sounds_are_off").to_string()),
            "ui_sound_level" => Ctl::Level { v: p.ui_sound_level, min: 0.0, max: 1.0, step: 0.1, text: format!("{:.0}%", p.ui_sound_level * 100.0) },
            "key_clicks" => Ctl::Toggle(p.key_clicks),
            "sound_preview" => Ctl::Action { icon: os_ui::icons::Icon::Play, label: i18n::t("preview").to_string(), value: String::new(), danger: false },
            _ => Ctl::Hidden,
        }
    }

    pub(super) fn uisounds_set(&mut self, id: &'static str, v: Val, cx: &mut Context<Self>) {
        let (key, value) = match (id, v) {
            ("ui_sounds", Val::Pick(m)) => {
                self.prefs.ui_sounds = m.clone();
                ("ui_sounds", json!(m))
            }
            ("ui_sound_level", Val::Num(n)) => {
                let n = (n * 10.0).round() / 10.0;
                self.prefs.ui_sound_level = n;
                ("ui_sound_level", json!(n))
            }
            ("key_clicks", Val::Bool(b)) => {
                self.prefs.key_clicks = b;
                ("key_clicks", json!(b))
            }
            ("sound_preview", Val::Press) => {
                self.row_work(id, None, cx, || sys::run("os-ctl", &["sound", "preview"]).map(|_| ()).map_err(|e| e.text()), |_, _| {});
                return;
            }
            _ => return,
        };
        self.row_work(id, None, cx, move || prefs::set(key, value), |_, _| {});
    }
}
