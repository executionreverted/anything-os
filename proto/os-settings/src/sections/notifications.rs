//! Notifications: do not disturb and the history, kept by the shell (notify.rs), and the focus
//! sessions' default length and workspace switch (settings.json, the shell's focus.rs).
use super::{Body, Ctl, Val};
use crate::{i18n, notify, prefs, ui, Load, Settings};
use gpui::{prelude::*, Context};
use serde_json::json;

impl Settings {
    pub(crate) fn load_notify(&mut self, cx: &mut Context<Self>) {
        self.read_once("notify", cx, notify::load, |this, r, _| match r {
            Ok(n) => this.notify.replace(n),
            Err(e) => {
                this.notify = Load::Failed(e);
                true
            }
        });
    }

    pub(super) fn notifications(&mut self, b: &mut Body, cx: &mut Context<Self>) {
        self.rows(b, None, &["dnd", "notif_dismiss"], cx);
        self.rows(b, Some(i18n::t("grp_focus")), &["focus_minutes", "focus_workspace"], cx);
        if let Load::Failed(e) = &self.notify {
            b.push(ui::module().child(ui::error(e)));
        }
    }

    pub(super) fn notifications_ctl(&self, id: &str) -> Ctl {
        // Focus sessions (the shell's focus.rs) live in settings.json, not in the shell's notification file.
        match id {
            "focus_minutes" => {
                let lengths: Vec<(String, String)> = prefs::FOCUS_LENGTHS.iter().map(|m| (m.to_string(), i18n::tf("focus_n_min", m))).collect();
                return Ctl::Choice(lengths, self.prefs.focus_minutes.clone());
            }
            "focus_workspace" => return Ctl::Toggle(self.prefs.focus_workspace),
            _ => {}
        }
        let n = match &self.notify {
            Load::Loading => return Ctl::Loading,
            Load::Failed(e) => return Ctl::Off(e.clone()),
            Load::Ready(n) => n,
        };
        match id {
            "dnd" => Ctl::Toggle(n.dnd),
            "notif_dismiss" => Ctl::Action { icon: os_ui::icons::Icon::Close, label: i18n::t("dismiss_all").to_string(), value: i18n::tf("in_history", n.history), danger: false },
            _ => Ctl::Hidden,
        }
    }

    pub(super) fn notifications_set(&mut self, id: &'static str, v: Val, cx: &mut Context<Self>) {
        match (id, v) {
            ("dnd", Val::Bool(on)) => {
                if let Load::Ready(n) = &mut self.notify {
                    n.dnd = on;
                }
                self.row_work(id, None, cx, move || notify::set_dnd(on), |this, cx| this.load_notify(cx));
            }
            ("focus_minutes", Val::Pick(m)) => {
                let Ok(n) = m.parse::<u64>() else { return };
                self.prefs.focus_minutes = m;
                self.row_work(id, None, cx, move || prefs::set("focus_minutes", json!(n)), |_, _| {});
            }
            ("focus_workspace", Val::Bool(on)) => {
                self.prefs.focus_workspace = on;
                self.row_work(id, None, cx, move || prefs::set("focus_workspace", json!(on)), |_, _| {});
            }
            ("notif_dismiss", Val::Press) => self.row_work(id, Some(i18n::t("dismissed").to_string()), cx, notify::clear, |this, cx| this.load_notify(cx)),
            _ => {}
        }
    }
}
