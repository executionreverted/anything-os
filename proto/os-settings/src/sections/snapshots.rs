//! System snapshots (Data section): the list snapper keeps (one before and one after every package
//! change), each with BROWSE to open its read-only copy of the system in Files, where a file can be
//! copied back. Rolling the whole system back is advanced: the module hands it to the agent.
use super::{list_row, Body, Ctl};
use crate::{i18n, snapshots, sys, ui, Load, Settings};
use gpui::{div, prelude::*, px, ClickEvent, Context, SharedString};
use os_ui::style;

impl Settings {
    pub(crate) fn load_snapshots(&mut self, cx: &mut Context<Self>) {
        self.bg(cx, snapshots::list, |this, r, _| this.snapshots = r.map_err(|e| e.text()).into());
    }

    pub(super) fn snapshots_ctl(&self) -> Ctl {
        match &self.snapshots {
            Load::Loading => Ctl::Loading,
            Load::Failed(e) => Ctl::Off(e.clone()),
            Load::Ready(l) => Ctl::Open(i18n::tf("n_items", l.len())),
        }
    }

    pub(super) fn snapshots_section(&mut self, b: &mut Body, cx: &mut Context<Self>) {
        let module = ui::module()
            .child(ui::head(i18n::t("l_snapshots")))
            .child(ui::note(i18n::t("snap_note")))
            .child(ui::key("snap-ask", i18n::t("snap_rollback"), false).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.ask("snapshots", cx);
                cx.notify();
            })))
            .when_some(self.row_msg.as_ref().filter(|(r, _)| *r == "snapshots").and_then(|(_, m)| ui::message(&Some(m.clone()))), |d, m| d.child(m));
        let module = match &self.snapshots {
            Load::Loading => module.child(ui::status(i18n::t("loading"))),
            Load::Failed(e) => module.child(ui::status(i18n::t("not_available"))).child(ui::error(e)),
            Load::Ready(l) if l.is_empty() => module.child(ui::status(i18n::t("snap_none"))),
            Load::Ready(l) => module.child(div().flex().flex_col().children(l.iter().map(|s| {
                let n = s.number;
                let kind = match s.kind.as_str() {
                    "pre" => i18n::t("snap_pre"),
                    "post" => i18n::t("snap_post"),
                    _ => "",
                };
                list_row()
                    .child(ui::mono(format!("#{n}")).w(px(44.0)).text_color(style::muted()))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(3.0))
                            .child(div().font_family(style::sans()).text_size(px(13.0)).text_color(style::text()).truncate().child(s.description.clone()))
                            .child(ui::label(if kind.is_empty() { s.date.clone() } else { format!("{}  {kind}", s.date) }).text_color(style::faint())),
                    )
                    .child(ui::key(SharedString::from(format!("snap-{n}")), i18n::t("browse"), false).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.bg(cx, move || sys::open_folder(&snapshots::dir(n)).map_err(|e| e.text()), |this, r, _| {
                            if let Err(e) = r {
                                this.row_msg = Some(("snapshots", Err(e)));
                            }
                        });
                    })))
            }))),
        };
        b.push(module);
    }
}
