//! A searchable list inside a section: time zones and keyboard layouts. Typing filters (same folding
//! as the main search), arrows move, Enter picks, Esc closes.
use super::{caret, list_row};
use crate::catalog::fold;
use crate::{i18n, keyboard, timedate, ui, Field, Settings};
use gpui::{div, prelude::*, px, AnyElement, ClickEvent, Context, SharedString};
use os_ui::style;

/// Rows shown at once (the list scrolls).
const LIMIT: usize = 200;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PickKind {
    Zone,
    Layout,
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
        self.field = Some(Field::Picker);
        match kind {
            PickKind::Zone if self.zones.is_empty() => self.bg(cx, timedate::zones, |this, z, _| this.zones = z),
            PickKind::Layout if self.layouts.is_empty() => self.bg(cx, keyboard::layout_names, |this, l, _| this.layouts = l),
            _ => {}
        }
    }

    pub(crate) fn close_picker(&mut self) {
        self.picker = None;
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
        }
    }

    pub(crate) fn picker_pick(&mut self, value: String, cx: &mut Context<Self>) {
        let Some(kind) = self.picker.as_ref().map(|p| p.kind) else { return };
        self.close_picker();
        match kind {
            PickKind::Zone => self.set_zone(value, cx),
            PickKind::Layout => self.add_layout(value, cx),
        }
    }

    pub(crate) fn picker_module(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = self.picker.clone()?;
        let items = self.picker_items();
        let sel = p.sel.min(items.len().saturating_sub(1));
        let (title, placeholder) = match p.kind {
            PickKind::Zone => (i18n::t("l_timezone"), i18n::t("zone_search")),
            PickKind::Layout => (i18n::t("add_layout"), i18n::t("layout_search")),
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
            .child(if p.query.is_empty() {
                ui::label(placeholder).text_color(style::faint()).into_any_element()
            } else {
                div().font_family(style::sans()).text_size(px(14.0)).text_color(style::text()).child(p.query.clone()).into_any_element()
            })
            .when(typing, |d| d.child(caret(16.0)));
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
                .child(list)
                .child(ui::label(i18n::t("picker_hint")).text_color(style::faint()))
                .into_any_element(),
        )
    }
}
