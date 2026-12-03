//! Default applications per kind of file (xdg-mime).
use super::{Body, Ctl, Val};
use crate::{apps, i18n, Load, Settings};
use gpui::Context;

/// Row id → kind id in apps::KINDS.
const ROWS: [(&str, &str); 7] = [
    ("app_browser", "browser"),
    ("app_image", "image"),
    ("app_video", "video"),
    ("app_audio", "audio"),
    ("app_pdf", "pdf"),
    ("app_text", "text"),
    ("app_folder", "folder"),
];

impl Settings {
    pub(crate) fn load_apps(&mut self, cx: &mut Context<Self>) {
        self.bg(cx, apps::load, |this, r, _| this.apps = r.into());
    }

    pub(super) fn apps_section(&mut self, b: &mut Body, cx: &mut Context<Self>) {
        let ids: Vec<&'static str> = ROWS.iter().map(|(r, _)| *r).collect();
        self.rows(b, None, &ids, cx);
    }

    pub(super) fn apps_ctl(&self, id: &str) -> Ctl {
        let kinds = match &self.apps {
            Load::Loading => return Ctl::Loading,
            Load::Failed(e) => return Ctl::Off(e.clone()),
            Load::Ready(k) => k,
        };
        let Some((_, kind)) = ROWS.iter().find(|(r, _)| *r == id) else { return Ctl::Hidden };
        let Some(k) = kinds.iter().find(|k| k.id == *kind) else { return Ctl::Hidden };
        if k.apps.is_empty() {
            return Ctl::Off(i18n::t("no_apps").to_string());
        }
        Ctl::Choice(k.apps.iter().map(|a| (a.id.clone(), a.name.to_uppercase())).collect(), k.current.clone())
    }

    pub(super) fn apps_set(&mut self, id: &'static str, v: Val, cx: &mut Context<Self>) {
        let (Some((_, kind)), Val::Pick(app)) = (ROWS.iter().find(|(r, _)| *r == id), v) else { return };
        let kind: &'static str = kind;
        if let Load::Ready(kinds) = &mut self.apps {
            if let Some(k) = kinds.iter_mut().find(|k| k.id == kind) {
                k.current = app.clone();
            }
        }
        self.row_work(id, None, cx, move || apps::set(kind, &app).map_err(|e| e.text()), |this, cx| this.load_apps(cx));
    }
}
