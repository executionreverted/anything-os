//! Appearance: the look tier and reduce motion (settings.json, read by every GPUI surface), and the
//! theme's sizes, shape and window opacity through os-theme (applies to Hyprland, GTK/Qt apps, fuzzel,
//! and every GPUI window's glass at its next frame).
use super::{opts, Body, Ctl, Val};
use crate::{i18n, prefs, sys, theme, Load, Settings};
use gpui::Context;
use serde_json::json;

/// (theme key, step, unit).
const SIZES: [(&str, i64, &str); 8] = [
    ("font_size", 1, "PT"),
    ("font_mono_size", 1, "PT"),
    ("cursor_size", 8, "PX"),
    ("gaps_in", 2, "PX"),
    ("gaps_out", 4, "PX"),
    ("radius", 2, "PX"),
    ("border", 1, "PX"),
    ("window_opacity", 2, "%"),
];

impl Settings {
    pub(crate) fn load_theme(&mut self, cx: &mut Context<Self>) {
        self.bg(cx, theme::load, |this, r, _| this.theme = r.into());
    }

    pub(super) fn appearance(&mut self, b: &mut Body, cx: &mut Context<Self>) {
        self.rows(b, Some(i18n::t("grp_effects")), &["look", "reduce_motion"], cx);
        self.rows(b, Some(i18n::t("grp_text")), &["font_size", "font_mono_size", "cursor_size"], cx);
        self.rows(b, Some(i18n::t("grp_windows")), &["window_opacity", "gaps_in", "gaps_out", "radius", "border", "theme_reset"], cx);
    }

    pub(super) fn appearance_ctl(&self, id: &str) -> Ctl {
        match id {
            "look" => Ctl::Choice(opts(&[("auto", "look_auto"), ("full", "look_full"), ("lean", "look_lean")]), self.prefs.look.clone()),
            "reduce_motion" => Ctl::Toggle(self.prefs.reduce_motion),
            "theme_reset" => Ctl::Action { label: i18n::t("reset").to_string(), value: String::new(), danger: true },
            _ => {
                let Some((key, step, unit)) = SIZES.iter().find(|(k, _, _)| *k == id) else { return Ctl::Hidden };
                match &self.theme {
                    Load::Loading => Ctl::Loading,
                    Load::Failed(e) => Ctl::Off(e.clone()),
                    Load::Ready(t) => match t.int(key) {
                        Some(v) => {
                            let (min, max) = t.range(key);
                            Ctl::Level { v: v as f64, min: min as f64, max: max as f64, step: *step as f64, text: format!("{v} {unit}") }
                        }
                        None => Ctl::Off(String::new()),
                    },
                }
            }
        }
    }

    pub(super) fn appearance_set(&mut self, id: &'static str, v: Val, cx: &mut Context<Self>) {
        match (id, v) {
            ("look", Val::Pick(l)) => {
                self.prefs.look = l.clone();
                // Hyprland reads the tier for its blur behind windows (hyprland.lua) at a reload.
                let work = move || {
                    prefs::set("look", json!(l))?;
                    sys::run("hyprctl", &["reload", "config-only"]).map(|_| ()).map_err(|e| e.text())
                };
                self.row_work(id, None, cx, work, |_, _| os_ui::look::invalidate());
            }
            ("reduce_motion", Val::Bool(b)) => {
                self.prefs.reduce_motion = b;
                self.row_work(id, None, cx, move || prefs::set("reduce_motion", json!(b)), |_, _| os_ui::look::invalidate());
            }
            ("theme_reset", Val::Press) => {
                self.theme = Load::Loading;
                self.row_work(id, Some(i18n::t("theme_reset_done").to_string()), cx, || theme::reset().map_err(|e| e.text()), |this, cx| this.load_theme(cx));
            }
            (key, Val::Num(n)) => self.set_theme_int(id, key, n.round() as i64, cx),
            _ => {}
        }
    }

    /// Shows the new value at once; os-theme runs once the user stops stepping (it reloads a lot).
    pub(crate) fn set_theme_int(&mut self, id: &'static str, key: &'static str, value: i64, cx: &mut Context<Self>) {
        if let Load::Ready(t) = &mut self.theme {
            t.values.insert(key.to_string(), value.to_string());
        }
        self.debounce(id, 700, cx, move |this, cx| {
            this.row_work(id, None, cx, move || theme::set(key, value).map_err(|e| e.text()), |this, cx| this.load_theme(cx));
        });
    }
}
