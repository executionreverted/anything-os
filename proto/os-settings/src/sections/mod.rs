//! The sections. Each file renders one section as a list of modules and holds its actions.
mod about;
mod agent;
mod bluetooth;
mod data;
mod display;
mod language;
mod network;
mod sound;

use crate::{i18n, ui, Settings};
use gpui::{div, prelude::*, px, AnyElement, ClickEvent, Context, Div, SharedString, Stateful};
use os_ui::style;

impl Settings {
    pub fn section_body(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        match self.section_id() {
            "language" => self.language(cx),
            "display" => self.display(cx),
            "sound" => self.sound_section(cx),
            "network" => self.network(cx),
            "bluetooth" => self.bluetooth(cx),
            "agent" => self.agent_section(cx),
            "data" => self.data_section(cx),
            _ => self.about_section(cx),
        }
    }

    /// A destructive key: the first press arms it (red, "press again"), the second runs `run`.
    pub(crate) fn armed_key(
        &self,
        id: String,
        label: &str,
        cx: &mut Context<Self>,
        run: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        let armed = self.armed.as_deref() == Some(id.as_str());
        ui::key(SharedString::from(id.clone()), if armed { i18n::t("press_again") } else { label }, false)
            .when(armed, |d| d.border_color(style::red()).text_color(style::red()))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                if this.confirm(&id) {
                    run(this, cx);
                }
                cx.notify();
            }))
    }
}

pub(crate) fn loading() -> AnyElement {
    ui::module().child(ui::status(i18n::t("loading"))).into_any_element()
}

pub(crate) fn failed(n: usize, title: &str, e: &str) -> AnyElement {
    ui::module()
        .child(ui::module_head(n, title))
        .child(div().flex().items_center().gap(px(12.0)).child(ui::dot(false)).child(ui::status(i18n::t("not_available"))))
        .child(ui::error(e))
        .into_any_element()
}

/// "Not available" module with a checklist of what is installed / running and the tool's error.
pub(crate) fn missing(n: usize, title: &str, note: &str, checks: &[(&str, bool)], detail: &str) -> AnyElement {
    ui::module()
        .child(ui::module_head(n, title))
        .child(div().flex().items_center().gap(px(12.0)).child(ui::dot(false)).child(ui::dots("--", 4.0)).child(ui::status(i18n::t("not_available"))))
        .child(ui::note(note.to_string()))
        .child(div().flex().flex_col().children(checks.iter().map(|(name, ok)| {
            div()
                .flex()
                .items_center()
                .gap(px(12.0))
                .py(px(7.0))
                .border_t_1()
                .border_color(style::edge())
                .child(div().w(px(180.0)).child(ui::label(*name)))
                .child(ui::label(if *ok { i18n::t("present") } else { i18n::t("absent") }).text_color(if *ok { style::text() } else { style::faint() }))
        })))
        .when(!detail.is_empty(), |d| d.child(ui::error(detail)))
        .into_any_element()
}

/// Label above a control.
pub(crate) fn row(label: &str, control: Div) -> Div {
    div().flex().flex_col().gap(px(8.0)).child(ui::label(label)).child(div().flex().child(control))
}

/// Label, big value, small caption.
pub(crate) fn value_block(label: &str, value: AnyElement, caption: String) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(ui::label(label).text_color(style::faint()))
        .child(value)
        .when(!caption.is_empty(), |d| d.child(ui::label(caption)))
}

/// A list row: top hairline, items centered.
pub(crate) fn list_row() -> Div {
    div().flex().items_center().gap(px(12.0)).py(px(8.0)).border_t_1().border_color(style::edge())
}

/// Four signal bars (dot style), lit by strength.
pub(crate) fn signal_bars(signal: u32) -> Div {
    let lit = match signal {
        0..=24 => 1,
        25..=49 => 2,
        50..=74 => 3,
        _ => 4,
    };
    div().flex().items_end().gap(px(2.0)).children((0..4).map(move |i| {
        div().w(px(3.0)).h(px(4.0 + i as f32 * 3.0)).rounded(px(1.0)).bg(if i < lit { style::text() } else { style::dot_off_tile() })
    }))
}

/// Single-line text box; the red caret is the "you are typing here" signal (no blinking).
pub(crate) fn text_box(id: impl Into<SharedString>, text: String, editing: bool) -> Stateful<Div> {
    div()
        .id(id.into())
        .h(px(38.0))
        .px(px(12.0))
        .flex()
        .items_center()
        .rounded(px(10.0))
        .bg(style::bg())
        .border_1()
        .border_color(if editing { style::edge_lit() } else { style::edge() })
        .cursor_text()
        .font_family(style::mono())
        .text_size(px(13.0))
        .text_color(style::text())
        .hover(|s| s.border_color(style::edge_lit()))
        .child(div().min_w_0().overflow_hidden().whitespace_nowrap().child(text))
        .when(editing, |d| d.child(div().ml(px(1.0)).w(px(2.0)).h(px(16.0)).bg(style::red())))
}

/// Masked text for passwords and keys: one bullet per character.
pub(crate) fn masked(s: &str) -> String {
    "•".repeat(s.chars().count())
}
