//! Orb settings panel: the settings a harness exposes over ACP (configOptions), shown dynamically.
//! OpenCode example: model (select, ~100 options), effort (thought_level), mode (build/plan).
//! Selection goes through session/set_config_option. Preferences are stored in
//! ~/.config/os/agent.json and re-applied to new sessions.
use crate::i18n::Upper;
use crate::{home_dir, i18n, style, Shell};
use gpui::{div, prelude::*, px, AnyElement, Context, MouseButton};
use serde_json::{json, Value};
use std::path::PathBuf;

#[derive(Clone)]
pub struct ConfigOption {
    pub id: String,
    pub name: String,
    pub current: String,
    pub options: Vec<(String, String)>, // (value, display name)
}

pub fn parse(v: &Value) -> Vec<ConfigOption> {
    v.as_array()
        .map(|arr| {
            arr.iter()
                .filter(|o| o["type"].as_str() == Some("select"))
                .map(|o| ConfigOption {
                    id: o["id"].as_str().unwrap_or("").to_string(),
                    name: o["name"].as_str().unwrap_or("").to_string(),
                    current: o["currentValue"].as_str().unwrap_or("").to_string(),
                    options: o["options"]
                        .as_array()
                        .map(|opts| {
                            opts.iter()
                                .map(|x| (x["value"].as_str().unwrap_or("").to_string(), x["name"].as_str().unwrap_or("").to_string()))
                                .collect()
                        })
                        .unwrap_or_default(),
                })
                .collect()
        })
        .unwrap_or_default()
}

fn prefs_path() -> PathBuf {
    let dir = home_dir().join(".config/os");
    let _ = std::fs::create_dir_all(&dir);
    dir.join("agent.json")
}

pub fn load_prefs() -> serde_json::Map<String, Value> {
    std::fs::read_to_string(prefs_path())
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default()
}

pub fn save_pref(id: &str, value: &str) {
    let mut p = load_prefs();
    p.insert(id.to_string(), json!(value));
    let _ = std::fs::write(prefs_path(), serde_json::to_string_pretty(&Value::Object(p)).unwrap_or_default());
}

fn key_btn(label: String, active: bool) -> gpui::Div {
    div()
        .px(px(10.0))
        .py(px(5.0))
        .rounded(px(9.0))
        .bg(if active { style::text() } else { style::key() })
        .border_1()
        .border_color(style::edge())
        .font_family(style::mono())
        .text_size(px(11.0))
        .text_color(if active { style::bg() } else { style::text() })
        .child(label.upper())
}

impl Shell {
    /// When a session opens: remember the options and apply saved preferences.
    pub(crate) fn on_config_options(&mut self, v: &Value) {
        let opts = parse(v);
        if opts.is_empty() {
            return;
        }
        self.config = opts;
        let prefs = load_prefs();
        let mut to_apply = Vec::new();
        for o in &self.config {
            if let Some(want) = prefs.get(&o.id).and_then(|x| x.as_str()) {
                if want != o.current && o.options.iter().any(|(val, _)| val == want) {
                    to_apply.push((o.id.clone(), want.to_string()));
                }
            }
        }
        for (id, val) in to_apply {
            self.set_config(&id, &val, false);
        }
    }

    pub(crate) fn set_config(&mut self, id: &str, value: &str, persist: bool) {
        let Some(sid) = self.session_id.clone() else { return };
        if let Some(agent) = self.agent.as_mut() {
            let rid = agent.request("session/set_config_option", json!({ "sessionId": sid, "configId": id, "value": value }));
            self.pending.insert(rid, crate::Pending::SetConfig);
        }
        if let Some(o) = self.config.iter_mut().find(|o| o.id == id) {
            o.current = value.to_string();
        }
        if persist {
            save_pref(id, value);
            let name = self
                .config
                .iter()
                .find(|o| o.id == id)
                .and_then(|o| o.options.iter().find(|(v, _)| v == value).map(|(_, n)| n.clone()))
                .unwrap_or_else(|| value.to_string());
            self.show_caption(i18n::t("setting"), &format!("{} → {}", id.upper(), name), false, 3.0);
        }
    }

    pub(crate) fn render_settings(&self, vw: f32, cx: &mut Context<Self>) -> AnyElement {
        let w = (vw - 120.0).min(560.0);
        let mut panel = div()
            .w(px(w))
            .flex()
            .flex_col()
            .gap(px(16.0))
            .p(px(20.0))
            .rounded(px(24.0))
            .bg(style::tile())
            .border_1()
            .border_color(style::edge())
            .child(
                div()
                    .flex()
                    .justify_between()
                    .child(
                        div()
                            .font_family(style::mono())
                            .text_size(px(11.0))
                            .text_color(style::muted())
                            .child(i18n::tf("agent_label", self.agent_cmd.upper())),
                    )
                    .child(div().font_family(style::mono()).text_size(px(11.0)).text_color(style::faint()).child(i18n::t("esc_close"))),
            );
        if self.config.is_empty() {
            panel = panel.child(div().font_family(style::sans()).text_size(px(14.0)).text_color(style::muted()).child(i18n::t("no_settings")));
        }
        for o in &self.config {
            let row_label = div().font_family(style::mono()).text_size(px(11.0)).text_color(style::muted()).child(o.name.upper());
            if o.options.len() <= 6 {
                // Few options: keys side by side.
                let keys = o.options.iter().map(|(val, name)| {
                    let id = o.id.clone();
                    let v = val.clone();
                    key_btn(name.clone(), *val == o.current)
                        .id(gpui::SharedString::from(format!("cfg-{}-{}", o.id, val)))
                        .cursor_pointer()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _e, _w, cx| {
                                this.set_config(&id, &v, true);
                                cx.notify();
                            }),
                        )
                });
                panel = panel.child(div().flex().flex_col().gap(px(8.0)).child(row_label).child(div().flex().flex_wrap().gap(px(6.0)).children(keys)));
            } else {
                // Many options (model): filter by typing.
                let current_name =
                    o.options.iter().find(|(v, _)| *v == o.current).map(|(_, n)| n.clone()).unwrap_or_else(|| o.current.clone());
                let filter = self.settings_filter.to_lowercase();
                let matches: Vec<(String, String)> = o
                    .options
                    .iter()
                    .filter(|(v, n)| filter.is_empty() || v.to_lowercase().contains(&filter) || n.to_lowercase().contains(&filter))
                    .take(8)
                    .cloned()
                    .collect();
                let hint = if filter.is_empty() { i18n::t("type_to_filter").to_string() } else { i18n::tf("filter", self.settings_filter.upper()) };
                let list = matches.into_iter().map(|(val, name)| {
                    let id = o.id.clone();
                    let v = val.clone();
                    let active = val == o.current;
                    div()
                        .id(gpui::SharedString::from(format!("cfg-{}-{}", o.id, val)))
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .px(px(10.0))
                        .py(px(5.0))
                        .rounded(px(8.0))
                        .cursor_pointer()
                        .hover(|s| s.bg(style::key()))
                        .child(div().size(px(6.0)).rounded_full().bg(if active { style::text() } else { style::dot_off() }))
                        .child(div().font_family(style::mono()).text_size(px(12.0)).text_color(if active { style::text() } else { style::muted() }).child(name))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _e, _w, cx| {
                                this.set_config(&id, &v, true);
                                this.settings_filter.clear();
                                cx.notify();
                            }),
                        )
                });
                panel = panel.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(8.0))
                        .child(
                            div()
                                .flex()
                                .justify_between()
                                .child(row_label)
                                .child(div().font_family(style::mono()).text_size(px(11.0)).text_color(style::text()).child(current_name)),
                        )
                        .child(div().font_family(style::mono()).text_size(px(10.0)).text_color(style::faint()).child(hint))
                        .child(div().flex().flex_col().children(list)),
                );
            }
        }
        panel.into_any_element()
    }
}
