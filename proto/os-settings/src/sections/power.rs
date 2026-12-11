//! Power and lock: battery and screen brightness (only with them), power profile, the charge limit and
//! 60 Hz on battery (only where they apply), the idle steps (dim, lock, screen off, screen off on
//! battery, suspend on battery: theme keys that os-theme turns into hypridle's config) and locking now.
use super::{fmt_secs, Body, Ctl, Val};
use crate::{i18n, power, prefs, Load, Settings};
use gpui::Context;
use serde_json::json;

/// Idle choices in seconds (0 = never).
const DIM_AFTER: [i64; 6] = [0, 60, 120, 240, 300, 600];
const LOCK_AFTER: [i64; 7] = [0, 60, 120, 300, 600, 900, 1800];
const OFF_AFTER: [i64; 7] = [0, 120, 300, 600, 900, 1800, 3600];
const SUSPEND_AFTER: [i64; 6] = [0, 600, 900, 1800, 3600, 7200];

impl Settings {
    pub(crate) fn load_power(&mut self, cx: &mut Context<Self>) {
        self.read_once("power", cx, power::load, |this, p, _| this.power.replace(p));
    }

    pub(super) fn power_section(&mut self, b: &mut Body, cx: &mut Context<Self>) {
        self.rows(b, None, &["battery", "brightness", "power_profile", "charge_limit", "battery_60hz"], cx);
        self.rows(b, Some(i18n::t("grp_idle")), &["idle_dim", "idle_lock", "idle_screen_off", "idle_screen_off_battery", "idle_suspend", "lock_now"], cx);
    }

    fn idle_choice(&self, key: &str, list: &[i64]) -> Ctl {
        let t = match &self.theme {
            Load::Loading => return Ctl::Loading,
            Load::Failed(e) => return Ctl::Off(e.clone()),
            Load::Ready(t) => t,
        };
        let cur = t.int(key).unwrap_or(0);
        let mut values: Vec<i64> = list.to_vec();
        if !values.contains(&cur) {
            values.push(cur);
            values.sort();
        }
        Ctl::Choice(values.into_iter().map(|s| (s.to_string(), fmt_secs(s))).collect(), cur.to_string())
    }

    pub(super) fn power_ctl(&self, id: &str) -> Ctl {
        match id {
            // Dimming lowers the backlight: without one (desktops, VMs) the row would do nothing.
            "idle_dim" => match self.power.ready() {
                None => Ctl::Loading,
                Some(p) if p.backlight.is_none() => Ctl::Hidden,
                Some(_) => self.idle_choice("idle_dim", &DIM_AFTER),
            },
            "idle_lock" => self.idle_choice("idle_lock", &LOCK_AFTER),
            // Suspend applies on battery only: without one (desktops, VMs) the row would do nothing.
            "idle_suspend" => match self.power.ready() {
                None => Ctl::Loading,
                Some(p) if p.battery.is_none() => Ctl::Hidden,
                Some(_) => self.idle_choice("idle_suspend", &SUSPEND_AFTER),
            },
            "idle_screen_off" => self.idle_choice("idle_screen_off", &OFF_AFTER),
            // Sooner on battery; 0 is the plugged-in time. Without a battery it would do nothing.
            "idle_screen_off_battery" => match self.power.ready() {
                None => Ctl::Loading,
                Some(p) if p.battery.is_none() => Ctl::Hidden,
                Some(_) => match self.idle_choice("idle_screen_off_battery", &OFF_AFTER) {
                    Ctl::Choice(opts, cur) => Ctl::Choice(opts.into_iter().map(|(v, l)| if v == "0" { (v, i18n::t("same_as_plugged").to_string()) } else { (v, l) }).collect(), cur),
                    other => other,
                },
            },
            "battery_60hz" => match self.power.ready() {
                None => Ctl::Loading,
                Some(p) if !p.fast_panel => Ctl::Hidden,
                Some(_) => Ctl::Toggle(self.prefs.battery_60hz),
            },
            "lock_now" => Ctl::Action { icon: os_ui::icons::Icon::Lock, label: i18n::t("lock").to_string(), value: String::new(), danger: false },
            _ => {
                let Some(p) = self.power.ready() else { return Ctl::Loading };
                match id {
                    "battery" => match &p.battery {
                        None => Ctl::Hidden,
                        Some(b) => Ctl::Info(format!(
                            "{}%, {}",
                            b.percent,
                            i18n::t(if b.charging {
                                "charging"
                            } else if b.ac {
                                "plugged_in"
                            } else {
                                "on_battery"
                            })
                        )),
                    },
                    "brightness" => match p.backlight {
                        None => Ctl::Hidden,
                        Some(v) => Ctl::Level { v: v as f64, min: 5.0, max: 100.0, step: 5.0, text: format!("{v}%") },
                    },
                    "power_profile" => match &p.profiles {
                        Ok((all, cur)) => Ctl::Choice(all.iter().map(|n| (n.clone(), profile_label(n))).collect(), cur.clone()),
                        Err(why) => Ctl::Off(why.clone()),
                    },
                    "charge_limit" => match &p.charge_limit {
                        Some(c) => Ctl::Toggle(c.on),
                        None => Ctl::Hidden,
                    },
                    _ => Ctl::Hidden,
                }
            }
        }
    }

    pub(super) fn power_set(&mut self, id: &'static str, v: Val, cx: &mut Context<Self>) {
        match (id, v) {
            ("idle_dim" | "idle_lock" | "idle_screen_off" | "idle_screen_off_battery" | "idle_suspend", Val::Pick(s)) => {
                let secs: i64 = s.parse().unwrap_or(0);
                self.set_theme_int(id, id, secs, cx);
            }
            ("brightness", Val::Num(n)) => {
                let pct = n.round().clamp(5.0, 100.0) as u32;
                if let Load::Ready(pw) = &mut self.power {
                    pw.backlight = Some(pct);
                }
                self.debounce("brightness", 150, cx, move |this, cx| {
                    this.row_work(id, None, cx, move || power::set_backlight(pct).map_err(|e| e.text()), |_, _| {});
                });
            }
            ("power_profile", Val::Pick(p)) => {
                if let Load::Ready(pw) = &mut self.power {
                    if let Ok((_, cur)) = &mut pw.profiles {
                        *cur = p.clone();
                    }
                }
                self.row_work(id, None, cx, move || power::set_profile(&p).map_err(|e| e.text()), |this, cx| this.load_power(cx));
            }
            ("lock_now", Val::Press) => self.row_work(id, None, cx, || power::lock_now().map_err(|e| e.text()), |_, _| {}),
            ("battery_60hz", Val::Bool(on)) => {
                self.prefs.battery_60hz = on;
                self.row_work(id, None, cx, move || prefs::set("battery_60hz", json!(on)), |_, _| {});
            }
            ("charge_limit", Val::Bool(on)) => {
                let Some(path) = self.power.ready().and_then(|p| p.charge_limit.as_ref()).map(|c| c.path.clone()) else { return };
                if let Load::Ready(pw) = &mut self.power {
                    if let Some(c) = &mut pw.charge_limit {
                        c.on = on;
                    }
                }
                self.row_work(id, None, cx, move || power::set_charge_limit(&path, on).map_err(|e| e.text()), |this, cx| this.load_power(cx));
            }
            _ => {}
        }
    }
}

fn profile_label(name: &str) -> String {
    match name {
        "performance" => i18n::t("profile_performance").to_string(),
        "balanced" => i18n::t("profile_balanced").to_string(),
        "power-saver" => i18n::t("profile_saver").to_string(),
        other => os_ui::sentence(other),
    }
}
