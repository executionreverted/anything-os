//! Intent workspaces (docs/workspaces.md 9.8): compose prompts per day, and per workspace its label,
//! colour (its plate hue: tab, overview card and switch hint), brief, tile hints, browser URLs, apps (from the allowlist), web/local data, refresh and enabled.
//! Saving writes the user's definition and its confirmation hash (os-wsfiles). Consent is set in the
//! orb's settings: only the shell writes consent.json.
use super::{list_row, text_box};
use crate::{i18n, ui, Field, Settings};
use gpui::{div, prelude::*, px, AnyElement, ClickEvent, Context, Div, SharedString};
use os_ui::style;
use os_wsfiles::Form;
use std::process::{Command, Stdio};

const PROMPTS: [u32; 5] = [2, 4, 8, 12, 20];

/// The text fields of the form (the index of their buffer in `WsPage::texts`); hints and URLs are
/// edited as one line separated by ";".
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum WsText {
    LabelEn,
    LabelTr,
    Brief,
    Hints,
    Urls,
}

#[derive(Default)]
pub struct WsPage {
    /// (name, index, label en, label tr) from defs.json.
    pub list: Vec<(String, i64, String, String)>,
    pub apps: Vec<String>,
    pub prompts: Option<u32>,
    pub open: Option<String>,
    /// The form as loaded, and as edited.
    pub base: Option<Form>,
    pub form: Form,
    pub texts: [String; 5],
    pub msg: Option<Result<String, String>>,
}

fn slot(t: WsText) -> usize {
    t as usize
}

fn join(items: &[String]) -> String {
    items.join("; ")
}

fn split(text: &str) -> Vec<String> {
    text.split(';').map(str::trim).filter(|s| !s.is_empty()).map(String::from).collect()
}

/// The form with the text buffers applied.
fn edited(p: &WsPage) -> Form {
    let mut f = p.form.clone();
    f.label_en = p.texts[0].clone();
    f.label_tr = p.texts[1].clone();
    f.brief = p.texts[2].clone();
    f.hints = split(&p.texts[3]);
    f.urls = split(&p.texts[4]);
    f
}

fn load_list() -> (Vec<(String, i64, String, String)>, Vec<String>, Option<u32>) {
    let prompts = Command::new(os_wsfiles::os_ws_bin())
        .args(["settings", "ws_prompts_per_day"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()
        .and_then(|o| String::from_utf8_lossy(&o.stdout).trim().parse().ok());
    (os_wsfiles::listed(), os_wsfiles::allowlisted_apps(), prompts)
}

fn save(name: &str, form: &Form) -> Result<(), String> {
    let base = os_wsfiles::current_text(name).ok_or("no definition")?;
    let text = os_wsfiles::apply_form(&base, form)?;
    os_wsfiles::write_definition(name, &text, "settings")
}

fn set_prompts(n: u32) -> Result<(), String> {
    let out = Command::new(os_wsfiles::os_ws_bin())
        .args(["settings", "ws_prompts_per_day", &n.to_string()])
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("os-ws: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

fn open_folder() -> Result<(), String> {
    let dir = os_wsfiles::config_dir();
    let _ = std::fs::create_dir_all(&dir);
    let child = Command::new("os-files").arg(&dir).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().map_err(|e| format!("os-files: {e}"))?;
    std::thread::spawn(move || {
        let mut child = child;
        let _ = child.wait();
    });
    Ok(())
}

impl Settings {
    pub(crate) fn load_workspaces(&mut self, cx: &mut Context<Self>) {
        self.bg(cx, load_list, |this, (list, apps, prompts), _| {
            this.ws.list = list;
            this.ws.apps = apps;
            this.ws.prompts = prompts;
        });
    }

    fn open_ws(&mut self, name: String, cx: &mut Context<Self>) {
        if self.ws.open.as_deref() == Some(name.as_str()) {
            self.ws.open = None;
            self.ws.base = None;
            return;
        }
        self.ws.open = Some(name.clone());
        self.ws.base = None;
        self.ws.msg = None;
        if matches!(self.field, Some(Field::Ws(_))) {
            self.field = None;
        }
        self.bg(cx, move || os_wsfiles::current_text(&name).and_then(|t| os_wsfiles::parse_form(&t)), |this, form, _| match form {
            Some(f) => {
                this.ws.texts = [f.label_en.clone(), f.label_tr.clone(), f.brief.clone(), join(&f.hints), join(&f.urls)];
                this.ws.form = f.clone();
                this.ws.base = Some(f);
            }
            None => this.ws.msg = Some(Err(i18n::t("ws_unreadable").to_string())),
        });
    }

    pub(crate) fn save_ws(&mut self, cx: &mut Context<Self>) {
        let Some(name) = self.ws.open.clone() else { return };
        let form = edited(&self.ws);
        self.field = None;
        self.bg(cx, move || save(&name, &form).map(|_| form), |this, r, cx| {
            match r {
                Ok(f) => {
                    this.ws.form = f.clone();
                    this.ws.base = Some(f);
                    this.ws.msg = Some(Ok(i18n::t("saved").to_string()));
                }
                Err(e) => this.ws.msg = Some(Err(e)),
            }
            this.load_workspaces(cx);
        });
    }

    fn ws_text(&self, t: WsText, label: &str, cx: &mut Context<Self>) -> Div {
        let editing = self.field == Some(Field::Ws(t));
        let id = SharedString::from(format!("ws-text-{}", slot(t)));
        div().flex().flex_col().gap(px(6.0)).child(ui::label(label)).child(text_box(id, self.input(Field::Ws(t)), editing).on_click(cx.listener(
            move |this, _: &ClickEvent, _, cx| {
                this.field = Some(Field::Ws(t));
                cx.notify();
            },
        )))
    }

    fn ws_toggle(&self, id: String, label: &str, on: bool, cx: &mut Context<Self>, set: impl Fn(&mut Form) + 'static) -> impl IntoElement {
        ui::key(SharedString::from(id), label, on).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
            set(&mut this.ws.form);
            cx.notify();
        }))
    }

    fn ws_form(&self, cx: &mut Context<Self>) -> Div {
        let f = &self.ws.form;
        let dirty = self.ws.base.as_ref().is_some_and(|b| *b != edited(&self.ws));
        let apps = self
            .ws
            .apps
            .iter()
            .chain(f.apps.iter().filter(|a| !self.ws.apps.contains(a)))
            .map(|app| {
                let on = f.apps.contains(app);
                let id = app.clone();
                self.ws_toggle(format!("ws-app-{app}"), app, on, cx, move |f| {
                    if let Some(i) = f.apps.iter().position(|a| *a == id) {
                        f.apps.remove(i);
                    } else {
                        f.apps.push(id.clone());
                    }
                })
            })
            .collect::<Vec<_>>();
        let locals = os_wsfiles::LOCAL_SOURCES
            .iter()
            .map(|src| {
                let on = f.local.iter().any(|l| l == src);
                self.ws_toggle(format!("ws-local-{src}"), &i18n::tf("ws_local", src), on, cx, move |f| {
                    if let Some(i) = f.local.iter().position(|l| l == src) {
                        f.local.remove(i);
                    } else {
                        f.local.push(src.to_string());
                    }
                })
            })
            .collect::<Vec<_>>();
        let ttls = ui::segmented().children(
            os_wsfiles::TTLS
                .iter()
                .map(|ttl| {
                    ui::segment(SharedString::from(format!("ws-ttl-{ttl}")), *ttl, f.refresh_ttl == *ttl).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.ws.form.refresh_ttl = ttl.to_string();
                        cx.notify();
                    }))
                })
                .collect::<Vec<_>>(),
        );
        // The plate ring as swatches, and none (a neutral tab).
        let hues = os_wsfiles::HUES.iter().filter_map(|h| style::Plate::parse(h)).map(|plate| {
            let on = f.hue == plate.key();
            div()
                .id(SharedString::from(format!("ws-hue-{}", plate.key())))
                .size(px(24.0))
                .rounded(px(style::RADIUS_KEY))
                .bg(plate.fill())
                .border_2()
                .border_color(if on { style::text() } else { plate.fill() })
                .cursor_pointer()
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.ws.form.hue = plate.key().to_string();
                    cx.notify();
                }))
        });
        let hue_row = div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .children(hues)
            .child(self.ws_toggle("ws-hue-none".into(), i18n::t("ws_hue_none"), f.hue.is_empty(), cx, |f| f.hue.clear()));
        div()
            .flex()
            .flex_col()
            .gap(px(14.0))
            .pt(px(8.0))
            .child(div().flex().gap(px(12.0)).child(self.ws_text(WsText::LabelEn, i18n::t("ws_label_en"), cx).flex_1()).child(self.ws_text(WsText::LabelTr, i18n::t("ws_label_tr"), cx).flex_1()))
            .child(div().flex().flex_col().gap(px(6.0)).child(ui::label(i18n::t("ws_hue"))).child(hue_row))
            .child(self.ws_text(WsText::Brief, i18n::t("ws_brief"), cx))
            .child(self.ws_text(WsText::Hints, i18n::t("ws_hints"), cx))
            .child(self.ws_text(WsText::Urls, i18n::t("ws_urls"), cx))
            .child(div().flex().flex_col().gap(px(6.0)).child(ui::label(i18n::t("ws_apps"))).child(div().flex().flex_wrap().gap(px(6.0)).children(apps)))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(ui::label(i18n::t("ws_data")))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(6.0))
                            .child(self.ws_toggle("ws-web".into(), i18n::t("ws_web"), f.web, cx, |f| f.web = !f.web))
                            .children(locals),
                    ),
            )
            .child(div().flex().flex_col().gap(px(6.0)).child(ui::label(i18n::t("ws_refresh"))).child(div().flex().child(ttls)))
            .child(
                div()
                    .flex()
                    .gap(px(6.0))
                    .child(self.ws_toggle("ws-manual".into(), i18n::t("ws_manual"), f.manual, cx, |f| f.manual = !f.manual))
                    .child(self.ws_toggle("ws-enabled".into(), i18n::t("ws_enabled"), f.enabled, cx, |f| f.enabled = !f.enabled)),
            )
            .child(div().flex().gap(px(8.0)).child(if dirty {
                ui::key("ws-save", i18n::t("save"), false).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.save_ws(cx);
                    cx.notify();
                }))
            } else {
                ui::key_off("ws-save", i18n::t("save"))
            }))
    }

    pub(super) fn workspaces_section(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let cur = self.ws.prompts;
        let budget = ui::module()
            .child(ui::head(i18n::t("ws_prompts")))
            .child(div().flex().child(ui::segmented().children(PROMPTS.iter().map(|n| {
                let n = *n;
                ui::segment(SharedString::from(format!("ws-prompts-{n}")), n.to_string(), cur == Some(n)).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.ws.prompts = Some(n);
                    this.bg(cx, move || set_prompts(n), |this, r, _| this.ws.msg = r.err().map(Err));
                    cx.notify();
                }))
            }))))
            .child(ui::note(i18n::t("ws_prompts_note")))
            .child(ui::label(i18n::t("ws_consent_where")).text_color(style::faint()));

        let open = self.ws.open.clone();
        let mut list = ui::module().child(
            ui::head(i18n::t("ws_list")).child(ui::key("ws-folder", i18n::t("ws_open_folder"), false).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.bg(cx, open_folder, |this, r, _| this.ws.msg = r.err().map(Err));
                cx.notify();
            }))),
        );
        if self.ws.list.is_empty() {
            list = list.child(ui::status(i18n::t("ws_none")));
        }
        let tr = i18n::lang() == i18n::Lang::Tr;
        for (name, index, en, trl) in self.ws.list.clone() {
            let label = if tr && !trl.is_empty() { trl } else { en };
            let is_open = open.as_deref() == Some(name.as_str());
            let key_name = name.clone();
            list = list.child(
                list_row()
                    .id(SharedString::from(format!("ws-row-{name}")))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.open_ws(key_name.clone(), cx);
                        cx.notify();
                    }))
                    .child(ui::mono(format!("{index}")).w(px(24.0)))
                    .child(ui::label(label).flex_1())
                    .child(ui::label(name.clone()).text_color(style::faint()))
                    .child(ui::dot(is_open)),
            );
            if is_open {
                list = list.child(if self.ws.base.is_some() { self.ws_form(cx).into_any_element() } else { ui::status(i18n::t("loading")).into_any_element() });
            }
        }
        list = list.when_some(ui::message(&self.ws.msg), |d, m| d.child(m));
        vec![budget.into_any_element(), list.into_any_element()]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_split_on_semicolons() {
        assert_eq!(split(" a; b ;;c "), vec!["a", "b", "c"]);
        assert_eq!(join(&["a".into(), "b".into()]), "a; b");
        let mut p = WsPage::default();
        p.texts = ["Work".into(), "İş".into(), "brief".into(), "x; y".into(), "https://a.example/".into()];
        let f = edited(&p);
        assert_eq!(f.hints, vec!["x", "y"]);
        assert_eq!(f.urls, vec!["https://a.example/"]);
        assert_eq!(f.label_tr, "İş");
    }
}
