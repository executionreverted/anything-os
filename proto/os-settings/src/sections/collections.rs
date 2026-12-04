//! Collections: the typed record stores tiles and the agent share (os-collections,
//! ~/.local/share/os/collections). Each collection with its record count and fields; its records open
//! as a read-only table (newest first); a collection is deleted with two presses. The list follows
//! writes while the section is open.
use super::{list_row, Body, Ctl, Val};
use crate::{i18n, ui, Settings};
use gpui::{div, prelude::*, px, AnyElement, ClickEvent, Context, SharedString};
use os_collections::{Info, Record, Store};
use os_ui::icons::Icon;
use os_ui::style;
use serde_json::Value;

/// Records the table shows at most.
const TABLE_ROWS: usize = 50;
/// Columns the table shows at most.
const TABLE_COLUMNS: usize = 6;

#[derive(Default)]
pub struct CollPage {
    /// None until read.
    pub list: Option<Vec<Info>>,
    /// The collection whose records are open, and its newest records.
    pub open: Option<String>,
    pub records: Vec<Record>,
    pub msg: crate::Msg,
}

/// A value as a table cell shows it.
fn cell(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Bool(b)) => if *b { "✓".into() } else { String::new() },
        Some(other) => other.to_string(),
    }
}

/// "12 RECORDS   4.1 KB"
fn meta(info: &Info) -> String {
    let size = if info.bytes >= 1024 * 1024 { format!("{:.1} MB", info.bytes as f64 / 1048576.0) } else { format!("{:.1} KB", info.bytes as f64 / 1024.0) };
    format!("{}   {size}", i18n::tf("coll_records", info.count))
}

impl Settings {
    pub(crate) fn load_collections(&mut self, cx: &mut Context<Self>) {
        let open = self.coll.open.clone();
        self.read_once(
            "collections",
            cx,
            move || {
                let store = Store::open();
                let records = open.and_then(|n| store.records(&n).ok()).map(|mut r| {
                    r.reverse();
                    r.truncate(TABLE_ROWS);
                    r
                });
                (store.list(), records)
            },
            |this, (list, records), _| {
                let changed = this.coll.list.as_ref() != Some(&list) || records.as_ref().is_some_and(|r| *r != this.coll.records);
                // A collection deleted elsewhere closes its table.
                if this.coll.open.as_ref().is_some_and(|o| !list.iter().any(|i| i.schema.name == *o)) {
                    this.coll.open = None;
                }
                this.coll.list = Some(list);
                this.coll.records = records.unwrap_or_default();
                changed
            },
        );
    }

    pub(super) fn collections_section(&mut self, b: &mut Body, cx: &mut Context<Self>) {
        b.push(self.collections_module(cx));
    }

    fn collections_module(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let mut m = ui::module().child(ui::head(i18n::t("l_collections"))).child(ui::note(i18n::t("coll_note")));
        if let Some(msg) = ui::message(&self.coll.msg) {
            m = m.child(msg);
        }
        let Some(list) = self.coll.list.clone() else {
            return m.child(ui::status(i18n::t("loading"))).into_any_element();
        };
        if list.is_empty() {
            return m.child(ui::status(i18n::t("coll_none"))).into_any_element();
        }
        for info in list {
            let open = self.coll.open.as_deref() == Some(info.schema.name.as_str());
            m = m.child(self.collection_row(&info, open, cx));
            if open {
                m = m.child(self.records_table(&info));
            }
        }
        m.into_any_element()
    }

    fn collection_row(&mut self, info: &Info, open: bool, cx: &mut Context<Self>) -> AnyElement {
        let name = info.schema.name.clone();
        let left = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(div().font_family(style::sans()).text_size(px(style::size::BODY)).text_color(style::text()).child(name.clone()))
            .child(ui::mono(info.schema.describe()).text_color(style::muted()).truncate())
            .child(ui::label(meta(info)).text_color(style::faint()));
        let toggle = {
            let name = name.clone();
            ui::icon_key(SharedString::from(format!("coll-open-{name}")), if open { Icon::ChevronUp } else { Icon::List }, i18n::t(if open { "coll_hide" } else { "coll_show" }))
                .when(open, |d| d.border_color(style::edge_lit()))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.coll.open = if open { None } else { Some(name.clone()) };
                    this.coll.records.clear();
                    this.load_collections(cx);
                    cx.notify();
                }))
        };
        let delete = {
            let name = name.clone();
            self.armed_key(format!("coll-del-{name}"), i18n::t("coll_delete"), cx, move |this, cx| {
                let name = name.clone();
                this.bg(cx, move || Store::open().drop_collection(&name), |this, r, cx| {
                    this.coll.msg = Some(r.map(|n| i18n::tf("coll_deleted", n)));
                    this.load_collections(cx);
                });
            })
        };
        list_row().child(left).child(toggle).child(delete).into_any_element()
    }

    /// The newest records as a read-only table: the first fields as columns, the record's age last.
    fn records_table(&self, info: &Info) -> AnyElement {
        let fields: Vec<&str> = info.schema.names().into_iter().take(TABLE_COLUMNS).collect();
        if self.coll.records.is_empty() {
            return div().pl(px(12.0)).pb(px(8.0)).child(ui::status(i18n::t(if info.count == 0 { "coll_empty" } else { "loading" }))).into_any_element();
        }
        let column = |text: String, head: bool| {
            let d = div().flex_1().min_w_0().truncate();
            if head {
                d.child(ui::label(text).text_color(style::faint()))
            } else {
                d.font_family(style::mono()).text_size(px(12.0)).text_color(style::text()).child(text)
            }
        };
        let row = || div().flex().items_center().gap(px(12.0)).py(px(5.0));
        let mut head = row();
        for f in &fields {
            head = head.child(column(f.to_string(), true));
        }
        head = head.child(column(i18n::t("coll_made").to_string(), true));
        let mut table = div().flex().flex_col().pl(px(12.0)).pb(px(8.0)).child(head);
        for r in &self.coll.records {
            let mut line = row().border_t_1().border_color(style::edge());
            for f in &fields {
                line = line.child(column(cell(r.fields.get(*f)), false));
            }
            let made = os_collections::schema::local(r.created as i64).format("%-d.%m.%Y %H:%M").to_string();
            table = table.child(line.child(column(made, false).text_color(style::muted())));
        }
        if info.count > self.coll.records.len() {
            table = table.child(div().pt(px(6.0)).child(ui::label(i18n::tf("coll_more", info.count - self.coll.records.len())).text_color(style::faint())));
        }
        table.into_any_element()
    }

    pub(super) fn collections_ctl(&self, id: &str) -> Ctl {
        match (id, self.coll.list.as_ref()) {
            ("collections_list", Some(l)) => Ctl::Open(i18n::tf("n_items", l.len())),
            ("collections_list", None) => Ctl::Loading,
            _ => Ctl::Hidden,
        }
    }

    pub(super) fn collections_set(&mut self, _id: &'static str, _v: Val, _cx: &mut Context<Self>) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_string_is_translated() {
        for k in ["l_collections", "coll_note", "coll_none", "coll_records", "coll_show", "coll_hide", "coll_delete", "coll_deleted", "coll_empty", "coll_made", "coll_more", "sec_collections"] {
            assert!(i18n::has(k), "{k}");
        }
    }

    #[test]
    fn cells_read_plainly() {
        assert_eq!(cell(Some(&serde_json::json!(12.5))), "12.5");
        assert_eq!(cell(Some(&serde_json::json!("lunch"))), "lunch");
        assert_eq!(cell(Some(&serde_json::json!(true))), "✓");
        assert_eq!(cell(None), "");
    }
}
