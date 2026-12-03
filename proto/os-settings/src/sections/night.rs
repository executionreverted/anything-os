//! Night light (Display section): hyprsunset warms the screen on a schedule. Theme keys, so os-theme
//! renders ~/.config/hypr/hyprsunset.conf and restarts hyprsunset; "sunset" / "sunrise" come from the
//! system time zone's coordinates (recomputed at each login).
use super::{Body, Ctl, Val};
use crate::{i18n, theme, Load, Settings};
use gpui::Context;

const STARTS: [&str; 5] = ["sunset", "19:00", "20:00", "21:00", "22:00"];
const ENDS: [&str; 4] = ["sunrise", "06:00", "07:00", "08:00"];

impl Settings {
    pub(super) fn night_section(&mut self, b: &mut Body, cx: &mut Context<Self>) {
        self.rows(b, Some(i18n::t("grp_night")), &["night_light", "night_temp", "night_start", "night_end"], cx);
    }

    pub(super) fn night_ctl(&self, id: &str) -> Ctl {
        let t = match &self.theme {
            Load::Loading => return Ctl::Loading,
            Load::Failed(e) => return Ctl::Off(e.clone()),
            Load::Ready(t) => t,
        };
        let on = t.int("night_light") == Some(1);
        match id {
            "night_light" => Ctl::Toggle(on),
            _ if !on => Ctl::Hidden,
            "night_temp" => {
                let (min, max) = t.range("night_temp");
                let v = t.int("night_temp").unwrap_or(4000);
                Ctl::Level { v: v as f64, min: min as f64, max: max as f64, step: 250.0, text: format!("{v} K") }
            }
            "night_start" => clock_choice(t, id, &STARTS),
            "night_end" => clock_choice(t, id, &ENDS),
            _ => Ctl::Hidden,
        }
    }

    pub(super) fn display_set(&mut self, id: &'static str, v: Val, cx: &mut Context<Self>) {
        match (id, v) {
            ("night_light", Val::Bool(on)) => self.set_theme_int(id, id, on as i64, cx),
            ("night_temp", Val::Num(n)) => self.set_theme_int(id, id, n.round() as i64, cx),
            ("night_start" | "night_end", Val::Pick(p)) => {
                if let Load::Ready(t) = &mut self.theme {
                    t.values.insert(id.to_string(), p.clone());
                }
                self.row_work(id, None, cx, move || theme::set_value(id, &p).map_err(|e| e.text()), |this, cx| this.load_theme(cx));
            }
            _ => {}
        }
    }
}

/// The schedule choices plus the current value when it is a custom time (set by the agent).
fn clock_choice(t: &theme::Theme, key: &str, list: &[&str]) -> Ctl {
    let cur = t.values.get(key).cloned().unwrap_or_else(|| list[0].to_string());
    let mut values: Vec<String> = list.iter().map(|s| s.to_string()).collect();
    if !values.contains(&cur) {
        values.push(cur.clone());
    }
    Ctl::Choice(values.into_iter().map(|v| (v.clone(), clock_label(&v))).collect(), cur)
}

fn clock_label(v: &str) -> String {
    match v {
        "sunset" => i18n::t("sunset").to_string(),
        "sunrise" => i18n::t("sunrise").to_string(),
        other => other.to_string(),
    }
}
