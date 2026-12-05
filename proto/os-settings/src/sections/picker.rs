//! A searchable list inside a section: time zones, keyboard layouts and a provider's models. Typing filters (same folding
//! as the main search), arrows move, Enter picks, Esc closes.
use super::list_row;
use crate::catalog::fold;
use crate::{i18n, keyboard, providers, timedate, ui, Field, Load, Settings};
use gpui::{div, prelude::*, px, AnyElement, ClickEvent, Context, SharedString};
use os_ui::reveal::{RevealExt, Side};
use os_ui::style;

/// Rows shown at once (the list scrolls).
const LIMIT: usize = 200;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PickKind {
    Zone,
    Layout,
    /// The model of a provider row (its CATALOG index).
    Model(usize),
    /// The model of a task row (its TASKS index).
    Task(usize),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Picker {
    pub kind: PickKind,
    pub query: String,
    pub sel: usize,
}

impl Settings {
    pub(crate) fn open_picker(&mut self, kind: PickKind, cx: &mut Context<Self>) {
        self.picker = Some(Picker { kind, query: String::new(), sel: 0 });
        // It arrives under the row that opened it (os_ui::reveal), from nothing each time.
        self.picker_reveal.snap(false);
        self.picker_reveal.open();
        self.field = Some(Field::Picker);
        match kind {
            PickKind::Zone if self.zones.is_empty() => self.bg(cx, timedate::zones, |this, z, _| this.zones = z),
            PickKind::Layout if self.layouts.is_empty() => self.bg(cx, keyboard::layout_names, |this, l, _| this.layouts = l),
            PickKind::Model(i) if providers::CATALOG[i].id == providers::LOCAL => {
                let local = self.agent.ready().map(|a| a.providers.local.clone()).unwrap_or_else(|| Err(String::new()));
                self.models = match local {
                    Ok(list) => Load::Ready(list.into_iter().map(|m| (m.clone(), m)).collect()),
                    Err(_) => Load::Failed(i18n::t("local_none").to_string()),
                };
            }
            PickKind::Task(_) => {
                self.models = Load::Loading;
                if let Some(p) = self.agent.ready().map(|a| a.providers.clone()) {
                    self.bg(cx, move || providers::task_models(&p), |this, list, _| this.models = Load::Ready(list));
                }
            }
            PickKind::Model(i) => {
                self.models = Load::Loading;
                self.bg(cx, move || providers::models(providers::CATALOG[i].id), |this, r, _| {
                    this.models = match r {
                        Ok(list) => Load::Ready(list),
                        Err(e) => Load::Failed(e),
                    }
                });
            }
            _ => {}
        }
    }

    pub(crate) fn close_picker(&mut self) {
        self.picker = None;
        self.picker_reveal.snap(false);
        if self.field == Some(Field::Picker) {
            self.field = None;
        }
    }

    /// (value, label) of the entries matching the query.
    pub(crate) fn picker_items(&self) -> Vec<(String, String)> {
        let Some(p) = &self.picker else { return Vec::new() };
        let tokens: Vec<String> = fold(&p.query).split_whitespace().map(str::to_string).collect();
        let hit = |s: &str| {
            let f = fold(s).replace(['_', '/'], " ");
            tokens.iter().all(|t| f.contains(t.as_str()))
        };
        match p.kind {
            PickKind::Zone => self.zones.iter().filter(|z| hit(z)).take(LIMIT).map(|z| (z.clone(), z.replace('_', " "))).collect(),
            PickKind::Layout => self
                .layouts
                .iter()
                .filter(|(code, name)| hit(&format!("{code} {name}")))
                .take(LIMIT)
                .map(|(code, name)| (code.clone(), format!("{name} ({})", code.to_uppercase())))
                .collect(),
            PickKind::Model(_) | PickKind::Task(_) => match &self.models {
                Load::Ready(list) => list.iter().filter(|(_, label)| hit(label)).take(LIMIT).cloned().collect(),
                _ => Vec::new(),
            },
        }
    }

    pub(crate) fn picker_pick(&mut self, value: String, cx: &mut Context<Self>) {
        let Some(kind) = self.picker.as_ref().map(|p| p.kind) else { return };
        self.close_picker();
        match kind {
            PickKind::Zone => self.set_zone(value, cx),
            PickKind::Layout => self.add_layout(value, cx),
            PickKind::Model(i) => self.set_provider_model(i, value, cx),
            PickKind::Task(i) => self.set_task_model(i, value, cx),
        }
    }

    pub(crate) fn picker_module(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = self.picker.clone()?;
        let items = self.picker_items();
        let sel = p.sel.min(items.len().saturating_sub(1));
        let title = match p.kind {
            PickKind::Zone => i18n::t("l_timezone"),
            PickKind::Layout => i18n::t("add_layout"),
            PickKind::Model(i) => providers::CATALOG[i].name,
            PickKind::Task(i) => i18n::t(providers::TASKS[i].name),
        };
        let typing = self.field == Some(Field::Picker);
        let field = div()
            .id("picker-field")
            .h(px(38.0))
            .px(px(12.0))
            .flex()
            .items_center()
            .rounded(px(10.0))
            .bg(style::bg())
            .border_1()
            .border_color(if typing { style::edge_lit() } else { style::edge() })
            .cursor_text()
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.field = Some(Field::Picker);
                cx.notify();
            }))
            .child(div().flex_1().min_w_0().child(self.input(Field::Picker)));
        let list = div()
            .id("picker-list")
            .max_h(px(300.0))
            .overflow_y_scroll()
            .track_scroll(&self.picker_scroll)
            .flex()
            .flex_col()
            .children(items.into_iter().enumerate().map(|(i, (value, label))| {
                let on = i == sel;
                list_row()
                    .id(SharedString::from(format!("pick-{i}")))
                    .px(px(10.0))
                    .rounded(px(8.0))
                    .cursor_pointer()
                    .when(on, |d| d.bg(style::key()))
                    .hover(|s| s.bg(style::tile_hover()))
                    .child(ui::mono(label).flex_1().min_w_0().truncate())
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.picker_pick(value.clone(), cx);
                        cx.notify();
                    }))
            }));
        Some(
            ui::module()
                .child(ui::head(title).child(ui::key("picker-close", i18n::t("cancel"), false).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.close_picker();
                    cx.notify();
                }))))
                .child(field)
                .when(matches!(p.kind, PickKind::Model(_) | PickKind::Task(_)), |d| match &self.models {
                    Load::Loading => d.child(ui::status(i18n::t("loading"))),
                    Load::Failed(e) => d.child(ui::error(e)),
                    Load::Ready(_) => d,
                })
                .child(list)
                .child(ui::label(i18n::t("picker_hint")).text_color(style::faint()))
                .revealed(&self.picker_phase, Side::Top)
                .into_any_element(),
        )
    }
}
