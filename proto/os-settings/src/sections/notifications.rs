//! Notifications: do not disturb and the history, kept by the shell (notify.rs).
use super::{Body, Ctl, Val};
use crate::{i18n, notify, ui, Load, Settings};
use gpui::{prelude::*, Context};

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
        if let Load::Failed(e) = &self.notify {
            b.push(ui::module().child(ui::error(e)));
        }
    }

    pub(super) fn notifications_ctl(&self, id: &str) -> Ctl {
        let n = match &self.notify {
            Load::Loading => return Ctl::Loading,
            Load::Failed(e) => return Ctl::Off(e.clone()),
            Load::Ready(n) => n,
        };
        match id {
            "dnd" => Ctl::Toggle(n.dnd),
            "notif_dismiss" => Ctl::Action { label: i18n::t("dismiss_all").to_string(), value: i18n::tf("in_history", n.history), danger: false },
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
            ("notif_dismiss", Val::Press) => self.row_work(id, Some(i18n::t("dismissed").to_string()), cx, notify::clear, |this, cx| this.load_notify(cx)),
            _ => {}
        }
    }
}
