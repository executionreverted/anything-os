//! Memory: what the OS agent remembers between sessions (os-memory, ~/.local/share/os/memory). The
//! "Let the agent remember" switch (settings.json `agent_memory`: off, the memory tools refuse and the
//! shell sends no [Memory] block), the memories grouped by kind with a search, pin, edit and forget per
//! memory, and "forget everything" (two presses). The list follows the agent's saves while open.
use super::{list_row, text_box, Body, Ctl, Val};
use crate::{i18n, prefs, ui, Field, Settings};
use gpui::{div, prelude::*, px, AnyElement, ClickEvent, Context, SharedString};
use os_memory::{Kind, Memory, Origin, Patch, Source, Store, KINDS};
use os_ui::icons::Icon;
use os_ui::style;
use serde_json::json;

#[derive(Default)]
pub struct MemPage {
    pub on: bool,
    /// None until read.
    pub list: Option<Vec<Memory>>,
    pub query: String,
    /// The memory whose text is being edited, and the edit.
    pub editing: Option<String>,
    pub edit: String,
    pub msg: crate::Msg,
}

fn kind_head(k: Kind) -> &'static str {
    match k {
        Kind::Fact => "mem_fact",
        Kind::Preference => "mem_preference",
        Kind::Plan => "mem_plan",
        Kind::Reminder => "mem_reminder",
        Kind::Person => "mem_person",
        Kind::Project => "mem_project",
    }
}

fn source_label(s: Source) -> &'static str {
    i18n::t(match s {
        Source::User => "mem_src_user",
        Source::Agent => "mem_src_agent",
        Source::Tile => "mem_src_tile",
    })
}

/// Outside content the memory's turn read (os-memory `origin`): the agent may have been steered by it.
fn origin_label(o: Origin) -> &'static str {
    i18n::t(match o {
        Origin::Web => "mem_from_web",
        Origin::Notification => "mem_from_notification",
        Origin::Event => "mem_from_event",
    })
}

/// "PINNED   DUE 2026-12-05 10:30   YOU SAID   READ ON THE WEB   3.12.2026"
fn meta(m: &Memory) -> String {
    use chrono::TimeZone;
    let day = chrono::Local.timestamp_opt(m.updated as i64, 0).single().map(|t| t.format("%-d.%m.%Y").to_string()).unwrap_or_default();
    let pinned = if m.pinned { format!("{}   ", i18n::t("mem_pinned")) } else { String::new() };
    let due = m.due.as_deref().map(|d| format!("{}   ", i18n::tf("mem_due", d))).unwrap_or_default();
    let origin = m.origin.map(|o| format!("{}   ", origin_label(o))).unwrap_or_default();
    format!("{pinned}{due}{}   {origin}{day}", source_label(m.source))
}

impl Settings {
    pub(crate) fn load_memory(&mut self, cx: &mut Context<Self>) {
        self.read_once("memory", cx, || (os_memory::enabled(), Store::open().load()), |this, (on, list), _| {
            let changed = this.mem.on != on || this.mem.list.as_ref() != Some(&list);
            this.mem.on = on;
            this.mem.list = Some(list);
            changed
        });
    }

    /// Runs a store change in the background, then re-reads the list; errors show in the module.
    fn mem_work(&mut self, cx: &mut Context<Self>, work: impl FnOnce() -> Result<(), String> + Send + 'static) {
        self.bg(cx, work, |this, r, cx| {
            this.mem.msg = r.err().map(Err);
            this.load_memory(cx);
        });
    }

    pub(crate) fn save_memory_edit(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.mem.editing.take() else { return };
        let text = std::mem::take(&mut self.mem.edit);
        self.field = None;
        self.mem_work(cx, move || Store::open().update(&id, Patch { text: Some(text), origin: Some(None), ..Default::default() }, os_memory::now_secs()).map(|_| ()));
    }

    pub(crate) fn close_memory_edit(&mut self) {
        self.mem.editing = None;
        self.mem.edit.clear();
        self.field = None;
    }

    pub(super) fn memory_section(&mut self, b: &mut Body, cx: &mut Context<Self>) {
        self.rows(b, None, &["memory_on"], cx);
        b.push(self.memory_module(cx));
        self.rows(b, None, &["memory_clear"], cx);
    }

    fn memory_module(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let mut m = ui::module().child(ui::head(i18n::t("l_memory_list")));
        m = m.child(ui::note(i18n::t(if self.mem.on { "mem_note" } else { "mem_off_note" })));
        let searching = self.field == Some(Field::MemQuery);
        // Nothing to search yet: no search field, just the line saying so.
        let has_any = self.mem.list.as_ref().is_some_and(|l| !l.is_empty());
        m = m.when(has_any, |m| m.child(div().flex().flex_col().gap(px(6.0)).child(ui::label(i18n::t("mem_search"))).child(
            text_box("mem-query", self.input(Field::MemQuery), searching).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.field = Some(Field::MemQuery);
                cx.notify();
            })),
        )));
        if let Some(msg) = ui::message(&self.mem.msg) {
            m = m.child(msg);
        }
        let Some(list) = self.mem.list.clone() else {
            return m.child(ui::status(i18n::t("loading"))).into_any_element();
        };
        if list.is_empty() {
            return m.child(ui::status(i18n::t("mem_none"))).into_any_element();
        }
        let found = os_memory::search(&list, &self.mem.query, None, None, os_memory::now_secs());
        if found.is_empty() {
            return m.child(ui::status(i18n::t("mem_no_match"))).into_any_element();
        }
        for kind in KINDS {
            let group: Vec<Memory> = found.iter().filter(|x| x.kind == kind).map(|x| (*x).clone()).collect();
            if group.is_empty() {
                continue;
            }
            m = m.child(div().pt(px(10.0)).pb(px(2.0)).child(ui::label(i18n::t(kind_head(kind))).text_color(style::faint())));
            for mem in group {
                m = m.child(self.memory_row(mem, cx));
            }
        }
        m.into_any_element()
    }

    fn memory_row(&mut self, mem: Memory, cx: &mut Context<Self>) -> AnyElement {
        let editing = self.mem.editing.as_deref() == Some(mem.id.as_str());
        let id = mem.id.clone();
        let text: AnyElement = if editing {
            text_box(SharedString::from(format!("mem-edit-{id}")), self.input(Field::MemEdit), self.field == Some(Field::MemEdit))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.field = Some(Field::MemEdit);
                    cx.notify();
                }))
                .into_any_element()
        } else {
            div().font_family(style::sans()).text_size(px(style::size::BODY)).text_color(style::text()).child(mem.text.clone()).into_any_element()
        };
        let left = div().flex_1().min_w_0().flex().flex_col().gap(px(4.0)).child(text).child(ui::label(meta(&mem)).text_color(style::faint()));
        let pin = {
            let (id, pinned) = (id.clone(), mem.pinned);
            ui::icon_key(SharedString::from(format!("mem-pin-{id}")), if pinned { Icon::PinOff } else { Icon::Pin }, i18n::t(if pinned { "mem_unpin" } else { "mem_pin" }))
                .when(pinned, |d| d.border_color(style::edge_lit()))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    let id = id.clone();
                    this.mem_work(cx, move || Store::open().update(&id, Patch { pinned: Some(!pinned), ..Default::default() }, os_memory::now_secs()).map(|_| ()));
                    cx.notify();
                }))
        };
        let edit = if editing {
            ui::key(SharedString::from(format!("mem-save-{id}")), i18n::t("save"), false)
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.save_memory_edit(cx);
                    cx.notify();
                }))
                .into_any_element()
        } else {
            let (id, text) = (id.clone(), mem.text.clone());
            ui::icon_key(SharedString::from(format!("mem-edit-key-{id}")), Icon::Rename, i18n::t("mem_edit"))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.mem.editing = Some(id.clone());
                    this.mem.edit = text.clone();
                    this.field = Some(Field::MemEdit);
                    cx.notify();
                }))
                .into_any_element()
        };
        let forget = {
            let id = id.clone();
            self.armed_key(format!("mem-forget-{id}"), i18n::t("forget"), cx, move |this, cx| {
                let id = id.clone();
                this.mem_work(cx, move || Store::open().forget(&id).map(|_| ()));
            })
        };
        list_row().child(left).child(pin).child(edit).child(forget).into_any_element()
    }

    pub(super) fn memory_ctl(&self, id: &str) -> Ctl {
        let count = self.mem.list.as_ref().map(Vec::len);
        match id {
            "memory_on" => Ctl::Toggle(self.mem.on),
            "memory_list" => match count {
                Some(n) => Ctl::Open(i18n::tf("n_items", n)),
                None => Ctl::Loading,
            },
            "memory_clear" => match count {
                None => Ctl::Loading,
                Some(0) => Ctl::Off(i18n::t("mem_none").to_string()),
                Some(n) => Ctl::Action { icon: os_ui::icons::Icon::Trash, label: i18n::t("mem_forget_all").to_string(), value: i18n::tf("n_items", n), danger: true },
            },
            _ => Ctl::Hidden,
        }
    }

    pub(super) fn memory_set(&mut self, id: &'static str, v: Val, cx: &mut Context<Self>) {
        match (id, v) {
            ("memory_on", Val::Bool(on)) => {
                self.mem.on = on;
                self.row_work(id, None, cx, move || prefs::set("agent_memory", json!(on)), |_, _| {});
            }
            ("memory_clear", Val::Press) => {
                self.close_memory_edit();
                self.row_work(id, Some(i18n::t("mem_cleared").to_string()), cx, || Store::open().forget_all().map(|_| ()), |this, cx| this.load_memory(cx));
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_string_is_translated() {
        let keys = ["mem_note", "mem_off_note", "mem_search", "mem_none", "mem_no_match", "mem_due", "mem_pin", "mem_unpin", "mem_pinned", "mem_edit", "mem_forget_all", "mem_cleared"];
        let kinds = KINDS.map(kind_head);
        let sources = ["mem_src_user", "mem_src_agent", "mem_src_tile"];
        for k in keys.iter().chain(kinds.iter()).chain(sources.iter()) {
            assert!(i18n::has(k), "{k}");
        }
    }
}
