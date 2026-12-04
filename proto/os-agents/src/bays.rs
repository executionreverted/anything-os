//! The bays section of the Live view: one row per bay (os-bay) with its state and keys to open a
//! terminal in it (inside its scope and sandbox), show its diff, land it as a branch, or discard it
//! (after a confirm). The Fleet Board replaces this later.
use crate::i18n::t;
use crate::{icon_key, label, Hub, INNER};
use gpui::{div, prelude::*, px, AnyElement, Context, MouseButton, SharedString};
use os_ui::icons::{icon, Icon};
use os_ui::style;

const ROW_H: f32 = 38.0;
/// Rows shown before the section scrolls.
const ROWS_MAX: usize = 4;

#[derive(Clone, Debug, PartialEq)]
pub struct BayRow {
    pub name: String,
    /// The origin repo's folder name.
    pub repo: String,
    /// ready, running, frozen, landed or closed.
    pub state: &'static str,
    pub procs: usize,
    /// Unix seconds.
    pub created: u64,
    pub harness: Option<String>,
}

/// Every bay, read on the scanner thread (meta files and cgroupfs only; no process is started).
pub fn scan() -> Vec<BayRow> {
    os_bay::bay::list()
        .into_iter()
        .map(|b| {
            let live = os_bay::scope::live(&b.meta.name);
            BayRow {
                repo: std::path::Path::new(&b.meta.origin).file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(),
                state: os_bay::state_word(&b.meta, live),
                procs: live.procs,
                created: b.meta.created,
                harness: b.meta.harness.clone(),
                name: b.meta.name,
            }
        })
        .collect()
}

fn state_label(state: &str) -> (&'static str, gpui::Rgba) {
    match state {
        "running" => (t("bay_running"), style::text()),
        "frozen" => (t("bay_frozen"), style::muted()),
        "landed" => (t("bay_landed"), style::muted()),
        "closed" => (t("bay_closed"), style::faint()),
        _ => (t("bay_ready"), style::muted()),
    }
}

fn age(created: u64) -> String {
    let s = os_bay::meta::now().saturating_sub(created);
    match s {
        0..=3599 => format!("{}{}", s / 60, t("unit_m")),
        3600..=86_399 => format!("{}{}", s / 3600, t("unit_h")),
        _ => format!("{}{}", s / 86_400, t("unit_d")),
    }
}

impl Hub {
    fn bay_terminal(&mut self, name: String, cx: &mut Context<Self>) {
        self.bg(cx, move || crate::actions::bay_terminal(&name), |this, r, cx| {
            if let Err(e) = r {
                log::warn!("[bay] terminal: {e}");
                this.set_status(t("failed"), true, cx);
            }
        });
    }

    fn bay_diff(&mut self, name: String, cx: &mut Context<Self>) {
        self.bg(cx, move || crate::actions::bay_diff(&name), |this, r, cx| {
            if let Err(e) = r {
                log::warn!("[bay] diff: {e}");
                this.set_status(t("failed"), true, cx);
            }
        });
    }

    fn bay_land(&mut self, name: String, cx: &mut Context<Self>) {
        self.bg(
            cx,
            move || os_bay::bay::open(&name).and_then(|mut b| os_bay::bay::land(&mut b, os_bay::bay::LandHow::Branch)),
            |this, r, cx| match r {
                Ok(_) => {
                    this.set_status(t("bay_landed_msg"), false, cx);
                    this.ctl_refresh();
                }
                Err(e) => {
                    log::warn!("[bay] land: {e}");
                    this.set_status(if e.contains("no changes") { t("bay_no_changes") } else { t("failed") }, true, cx);
                }
            },
        );
    }

    /// Runs after the confirm sheet.
    pub fn bay_discard(&mut self, name: String, cx: &mut Context<Self>) {
        self.bg(cx, move || os_bay::bay::discard(&name), |this, r, cx| match r {
            Ok(()) => {
                this.set_status(t("bay_discarded"), false, cx);
                this.ctl_refresh();
            }
            Err(e) => {
                log::warn!("[bay] discard: {e}");
                this.set_status(t("failed"), true, cx);
            }
        });
    }

    fn bay_row(&self, i: usize, b: &BayRow, cx: &mut Context<Self>) -> AnyElement {
        let (state, color) = state_label(b.state);
        let key = |id: &str, ic: Icon, words: &'static str| icon_key(SharedString::from(format!("bay-{id}-{i}")), ic, words, true);
        let n1 = b.name.clone();
        let n2 = b.name.clone();
        let n3 = b.name.clone();
        let n4 = b.name.clone();
        div()
            .h(px(ROW_H))
            .flex_none()
            .px(px(INNER + 6.0))
            .flex()
            .items_center()
            .gap(px(10.0))
            .child(div().w(px(92.0)).flex_none().child(label(state, color)))
            .child(div().min_w_0().truncate().font_family(style::mono()).text_size(px(12.0)).text_color(style::text()).child(b.name.clone()))
            .child(label(b.repo.to_ascii_uppercase(), style::faint()))
            .when(b.procs > 0, |d| d.child(label(format!("{} {}", b.procs, t("bay_procs")), style::faint())))
            .child(div().flex_1())
            .child(label(age(b.created), style::faint()))
            .child(key("term", Icon::Terminal, t("bay_terminal")).on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _e, _w, cx| {
                    this.bay_terminal(n1.clone(), cx);
                    cx.stop_propagation();
                }),
            ))
            .child(key("diff", Icon::FileCode, t("bay_diff")).on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _e, _w, cx| {
                    this.bay_diff(n2.clone(), cx);
                    cx.stop_propagation();
                }),
            ))
            .child(key("land", Icon::Share, t("bay_land")).on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _e, _w, cx| {
                    this.bay_land(n3.clone(), cx);
                    cx.stop_propagation();
                    cx.notify();
                }),
            ))
            .child(key("discard", Icon::Trash, t("bay_discard")).on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _e, _w, cx| {
                    this.ask_discard_bay(n4.clone(), cx);
                    cx.stop_propagation();
                    cx.notify();
                }),
            ))
            .into_any_element()
    }

    /// The section under the live cards; nothing when there are no bays.
    pub fn render_bays(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.snap.bays.is_empty() {
            return None;
        }
        let rows: Vec<AnyElement> = self.snap.bays.iter().enumerate().map(|(i, b)| self.bay_row(i, b, cx)).collect();
        let visible = rows.len().min(ROWS_MAX) as f32;
        Some(
            div()
                .flex_none()
                .flex()
                .flex_col()
                .border_t_1()
                .border_color(style::edge())
                .child(
                    div()
                        .h(px(32.0))
                        .flex_none()
                        .px(px(INNER + 6.0))
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .child(icon(Icon::FolderTree, 14.0, style::muted()))
                        .child(label(t("bays"), style::muted()))
                        .child(label(format!("{}", self.snap.bays.len()), style::faint())),
                )
                .child(div().id("bay-rows").h(px(ROW_H * visible)).flex_none().overflow_y_scroll().flex().flex_col().children(rows))
                .into_any_element(),
        )
    }
}
