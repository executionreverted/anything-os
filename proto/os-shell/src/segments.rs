//! The Island's smaller segments: the caption tab (the turn's state and timer while the agent
//! works), the whisper (one suggested line: Tab accepts, Esc dismisses), the agent's choice chips, the
//! chip tray of the composer and the permission ask with its keys. Each has a target size for the
//! Island and its content, laid out at that size.
use crate::fx::Fx;
use crate::i18n::{self, Sentence};
use crate::island::{ChoiceAction, Choices, Target, Turn, Whisper};
use crate::mention::Chip;
use crate::{dotmatrix, style, AgentState, Shell};
use gpui::{div, prelude::*, px, AnyElement, Context, MouseButton};
use os_ui::icons::{icon, tip, Icon};
use std::time::Instant;

const TAB_H: f32 = 30.0;
pub(crate) const WHISPER_H: f32 = 36.0;
pub(crate) const CHOICES_H: f32 = 42.0;
/// A choice chip's height, and the line the question takes over the chips.
const CHIP_H: f32 = 26.0;
const CHOICE_HEAD: f32 = 16.0;

/// How many rows chips `widths` wide take in `room` px with `gap` between them (at least one).
pub(crate) fn chip_rows(widths: &[f32], room: f32, gap: f32) -> usize {
    let mut rows = 1;
    let mut x = 0.0;
    for w in widths {
        let need = if x > 0.0 { x + gap + w } else { *w };
        if x > 0.0 && need > room {
            rows += 1;
            x = *w;
        } else {
            x = need;
        }
    }
    rows
}
pub(crate) const TRAY_H: f32 = 40.0;
pub(crate) const PERMISSION_H: f32 = 84.0;
/// One line of the change a skill write shows under its ask (skillgate.rs).
const CHANGE_LINE_H: f32 = 15.0;
/// Advance of a mono 10 px character (estimates segment widths).
const MONO_10: f32 = 6.2;
const TIMER_DOT: f32 = 1.6;

fn mono(size: f32, color: gpui::Rgba, text: impl Into<gpui::SharedString>) -> gpui::Div {
    div().flex_none().whitespace_nowrap().font_family(style::mono()).text_size(px(size)).text_color(color).child(text.into())
}

/// A small keycap legend (22 px keys use radius 6).
pub(crate) fn keycap(label: &str) -> gpui::Div {
    div()
        .flex_none()
        .h(px(20.0))
        .min_w(px(22.0))
        .px(px(6.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(style::RADIUS_KEY_SMALL))
        .bg(style::key())
        .border_1()
        .border_color(style::edge())
        .font_family(style::mono())
        .text_size(px(9.0))
        .text_color(style::muted())
        .child(label.to_string())
}

impl Shell {
    /// The agent is working on a turn (or waits for the user's permission inside one).
    fn turn_active(&self) -> bool {
        matches!(self.state, AgentState::Thinking | AgentState::Permission)
    }

    /// Follows the turn for the caption tab: it starts with the first thinking frame.
    pub(crate) fn track_turn(&mut self) {
        if !self.turn_active() {
            self.island.turn = None;
            // A turn that ended without its prompt's answer (the agent exited, a timeout, a refusal):
            // the Plan Strip folds as stopped.
            self.island.plan.finish(false, Instant::now());
            return;
        }
        if self.island.turn.is_none() && self.island.choices.as_ref().map_or(false, |c| c.transient) {
            self.island.choices = None;
        }
        self.island.turn.get_or_insert_with(|| Turn { since: Instant::now() });
    }

    /// The tab's word: the running tool's verb, the permission ask, or thinking.
    fn tab_word(&self) -> String {
        if self.permission.is_some() {
            return i18n::t("allow_prompt").to_string();
        }
        match self.caption.as_ref().filter(|c| c.progress && c.visible()) {
            Some(c) => c.text.sentence(),
            None => i18n::t("state_thinking").to_string(),
        }
    }

    pub(crate) fn caption_tab_target(&self) -> Option<Target> {
        self.island.turn.as_ref()?;
        // The Plan Strip carries the turn's state and time while it is up.
        if self.plan_up() {
            return None;
        }
        let text = self.tab_word().chars().count();
        let w = 14.0 + 12.0 + 8.0 + text as f32 * MONO_10 + 18.0 + dotmatrix::width_for(5, TIMER_DOT) + 14.0;
        Some(Target::new(w.max(160.0), TAB_H, style::RADIUS_KEY))
    }

    /// The agent's sparkles, "THINKING" (or the tool's verb) and the turn's dot-matrix timer.
    /// The tab; while an ask waits a click on it opens the Queue.
    pub(crate) fn render_caption_tab(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(turn) = self.island.turn.as_ref() else { return div().into_any_element() };
        let secs = turn.since.elapsed().as_secs();
        let timer = format!("{:02}:{:02}", (secs / 60).min(99), secs % 60);
        let timer = if dotmatrix::supports(&timer) {
            dotmatrix::dot_text(&timer, TIMER_DOT, style::text(), style::dot_off_glass())
        } else {
            mono(10.0, style::text(), timer).into_any_element()
        };
        let asking = self.permission.is_some();
        div()
            .id("caption-tab")
            .size_full()
            .px(px(14.0))
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(icon(Icon::Sparkles, 12.0, style::muted()))
            .child(mono(10.0, style::text(), self.tab_word()))
            .child(div().flex_1())
            .child(timer)
            .when(asking, |d| {
                d.cursor_pointer().on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _e, _w, cx| {
                        this.toggle_queue();
                        cx.stop_propagation();
                        cx.notify();
                    }),
                )
            })
            .into_any_element()
    }

    /// `/whisper <text>` (or JSON with "text" and "prompt"): a suggestion line in the Island.
    pub(crate) fn whisper(&mut self, arg: &str) {
        match Whisper::parse(arg) {
            // A focus session is not interrupted by a suggestion (focus.rs).
            Some(_) if self.focus_session.holds() => log::info!("[focus] whisper dropped"),
            Some(w) => self.island.whisper = Some(w),
            None => log::warn!("[inbox] /whisper needs text"),
        }
    }

    pub(crate) fn whisper_visible(&self) -> bool {
        self.island.whisper.as_ref().map_or(false, Whisper::visible)
    }

    /// Tab: the suggestion goes to the agent as the user's message.
    pub(crate) fn accept_whisper(&mut self) {
        if let Some(w) = self.island.whisper.take().filter(Whisper::visible) {
            self.fx(Fx::MenuSelect, None);
            self.user_prompt(w.prompt);
        }
    }

    pub(crate) fn dismiss_whisper(&mut self) {
        self.island.whisper = None;
    }

    pub(crate) fn whisper_target(&self, vw: f32) -> Option<Target> {
        let w = self.island.whisper.as_ref().filter(|w| w.visible())?;
        let width = (w.text.chars().count() as f32 * 7.0 + 150.0).clamp(260.0, (vw - 120.0).min(600.0));
        Some(Target::new(width, WHISPER_H, style::RADIUS_KEY))
    }

    pub(crate) fn render_whisper(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(w) = self.island.whisper.as_ref() else { return div().into_any_element() };
        div()
            .id("whisper")
            .size_full()
            .px(px(14.0))
            .flex()
            .items_center()
            .gap(px(10.0))
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _e, _w, cx| {
                    this.accept_whisper();
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .child(div().flex_1().min_w_0().truncate().font_family(style::sans()).text_size(px(13.0)).text_color(style::text()).child(w.text.clone()))
            .child(keycap("TAB"))
            .child(
                keycap("ESC").id("whisper-esc").cursor_pointer().on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _e, _w, cx| {
                        this.dismiss_whisper();
                        cx.stop_propagation();
                        cx.notify();
                    }),
                ),
            )
            .into_any_element()
    }

    /// `/choices <json>` (os-mcp offer_choices, decks, arrange): chips in the Island; a newer offer
    /// replaces the old one.
    pub(crate) fn offer_choices(&mut self, json: &str) {
        match Choices::parse(json) {
            Some(c) => self.island.choices = Some(c),
            None => log::warn!("[inbox] /choices: no usable choices in {json}"),
        }
    }

    /// A chip was picked: its message goes to the agent, or its command runs; the offer closes.
    pub(crate) fn pick_choice(&mut self, i: usize) {
        let Some(choice) = self.island.choices.take().and_then(|c| c.items.into_iter().nth(i)) else { return };
        self.fx(Fx::MenuSelect, None);
        match choice.action {
            ChoiceAction::Send(text) => self.user_prompt(text),
            ChoiceAction::Run(cmd) => match cmd.strip_prefix("/desktop-revert ") {
                // Snapshots belong to os-mcp: the agent restores it.
                Some(snap) => self.user_prompt(format!("REVERT: restore the desktop snapshot {} (the arrangement I did not keep).", snap.trim())),
                None => self.command_or_prompt(cmd),
            },
            ChoiceAction::AllowWrite(id) => self.allow_write(id),
            ChoiceAction::Dismiss => {}
        }
    }

    fn choice_text(label: &str) -> String {
        label.sentence()
    }

    pub(crate) fn choices_target(&self, vw: f32) -> Option<Target> {
        // The open Queue lists the offer as a DECIDE ticket.
        if self.island.queue.open {
            return None;
        }
        let c = self.island.choices.as_ref()?;
        // The question has its own line over the chips; the chips wrap onto more rows inside the
        // panel's standard width (os_ui::style::panel_size) instead of truncating anything.
        let title = c.title.chars().count() as f32 * MONO_10;
        let chips: Vec<f32> = c.items.iter().map(|it| Self::choice_text(&it.label).chars().count() as f32 * MONO_10 + 24.0).collect();
        let need = 28.0 + title.max(chips.iter().map(|w| w + 6.0).sum::<f32>());
        let (w, _) = style::panel_size(need, 0.0, self.desk.dock_closed_w.max(1.0), vw - 120.0);
        let rows = chip_rows(&chips, w - 28.0, 6.0);
        let head = if c.title.is_empty() { 0.0 } else { CHOICE_HEAD };
        Some(Target::new(w, CHOICES_H + head + (rows - 1) as f32 * (CHIP_H + 6.0), style::RADIUS_STACK))
    }

    pub(crate) fn render_choices(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(c) = self.island.choices.as_ref() else { return div().into_any_element() };
        let mut row = div().w_full().flex().flex_wrap().items_center().gap(px(6.0));
        let head = (!c.title.is_empty()).then(|| div().h(px(CHOICE_HEAD)).flex().items_end().child(mono(10.0, style::muted(), c.title.sentence()).min_w_0().truncate()));
        for (i, item) in c.items.iter().enumerate() {
            // The primary chip is the view's one ceramic key.
            let (fill, edge, ink) = if item.primary {
                let ceramic = style::ceramic();
                (ceramic.fill, ceramic.edge, style::ceramic_ink())
            } else {
                (style::key(), style::edge(), style::text())
            };
            row = row.child(
                div()
                    .id(("choice", i))
                    .flex_none()
                    .h(px(CHIP_H))
                    .px(px(12.0))
                    .flex()
                    .items_center()
                    .rounded(px(8.0))
                    .bg(fill)
                    .border_1()
                    .border_color(edge)
                    .cursor_pointer()
                    .when(!item.primary, |d| d.hover(|s| s.border_color(style::edge_lit())))
                    .font_family(style::mono())
                    .text_size(px(10.0))
                    .text_color(ink)
                    .child(Self::choice_text(&item.label))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _e, _w, cx| {
                            this.pick_choice(i);
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    ),
            );
        }
        // Chips 26 px in a 42 px row: the grid's 8 px above and below.
        div().size_full().px(px(14.0)).py(px(style::GRID)).flex().flex_col().justify_center().children(head).child(row).into_any_element()
    }

    pub(crate) fn tray_target(&self, vw: f32) -> Option<Target> {
        (self.desk.typing && !self.chips().is_empty()).then(|| Target::new((vw - 120.0).min(640.0), TRAY_H, 14.0))
    }

    /// A row of chips for what goes with the next message (tiles "@TITLE", files "name" or "folder/",
    /// skills "$name"); click removes one; overflow collapses into "+N".
    pub(crate) fn render_chip_tray(&self, w: f32, cx: &mut Context<Self>) -> AnyElement {
        let chips = self.chips();
        let max_chips = ((w - 120.0) / 150.0).floor().max(1.0) as usize;
        let n = chips.len();
        let armed = if self.desk.armed_ref { chips.last().cloned() } else { None };
        let shown: Vec<Chip> = chips.into_iter().take(if n > max_chips { max_chips - 1 } else { n }).collect();
        let hidden = n - shown.len();
        let chip = |label: String| {
            div()
                .flex_none()
                .max_w(px(150.0))
                .h(px(26.0))
                .px(px(10.0))
                .flex()
                .items_center()
                .rounded(px(8.0))
                .bg(style::key())
                .border_1()
                .border_color(style::edge())
                .font_family(style::mono())
                .text_size(px(10.0))
                .text_color(style::text())
                .child(div().min_w_0().truncate().child(label))
        };
        let mut row = div()
            .size_full()
            .px(px(14.0))
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(icon(Icon::Paperclip, 12.0, style::faint()))
            .child(mono(10.0, style::faint(), n.to_string()));
        for (i, item) in shown.into_iter().enumerate() {
            let label = match &item {
                Chip::Tile(id) => format!("@{}", self.canvas.views.get(id).map(|v| v.title.clone()).unwrap_or_else(|| id.clone()).sentence()),
                Chip::File(path) => self.files.iter().find(|f| &f.path == path).map(|f| f.label()).unwrap_or_default(),
                Chip::Skill(path) => self.skill_refs.iter().find(|s| &s.path == path).map(|s| format!("${}", s.name)).unwrap_or_default(),
            };
            let is_armed = armed.as_ref() == Some(&item);
            row = row.child(
                chip(label)
                    .when(is_armed, |c| c.border_color(style::red())) // red: DESTRUCTIVE
                    .id(("chip", i))
                    .cursor_pointer()
                    .hover(|s| s.border_color(style::edge_lit()))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _e, _w, cx| {
                            this.remove_chip(&item);
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    ),
            );
        }
        if hidden > 0 {
            row = row.child(chip(format!("+{hidden}")).text_color(style::muted()));
        }
        row.child(div().flex_1())
            .child(
                div()
                    .id("chips-clear")
                    .flex_none()
                    .size(px(24.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(6.0))
                    .cursor_pointer()
                    .hover(|s| s.bg(style::key_hover()))
                    .tooltip(tip(i18n::t("clear")))
                    .child(icon(Icon::Close, 14.0, style::faint()))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _e, _w, cx| {
                            this.clear_chips();
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    ),
            )
            .into_any_element()
    }

    pub(crate) fn permission_target(&self, vw: f32) -> Option<Target> {
        let ask = self.permission.as_ref()?;
        let change = if ask.change.is_empty() { 0.0 } else { 8.0 + CHANGE_LINE_H * ask.change.len() as f32 };
        Some(Target::new((vw - 120.0).min(560.0), PERMISSION_H + change, style::RADIUS))
    }

    /// A permission key pressed with the mouse (the same guard as the keyboard: not right after the ask).
    fn permission_click(&mut self, answer: PermissionAnswer) {
        let Some(ask) = self.permission.as_ref() else { return };
        if ask.since.elapsed() < crate::PERMISSION_KEY_GUARD {
            return;
        }
        match answer {
            PermissionAnswer::Once => self.answer_permission(true),
            PermissionAnswer::Command => self.allow_for_session(false),
            PermissionAnswer::All => self.allow_for_session(true),
            PermissionAnswer::Deny => self.answer_permission(false),
        }
    }

    /// The ask ("ALLOW?" and what the agent wants to do) and its keys: Enter, S, A, Esc.
    pub(crate) fn render_permission(&self, cx: &mut Context<Self>) -> AnyElement {
        let title = self.permission.as_ref().map(|a| a.title.clone()).unwrap_or_default();
        // A skill write shows what it changes: removed lines dim, added lines in ink.
        let change = self.permission.as_ref().map(|a| a.change.clone()).unwrap_or_default();
        let change_rows = (!change.is_empty()).then(|| {
            div()
                .flex()
                .flex_col()
                .child(mono(10.0, style::muted(), i18n::t("skill_change")))
                .children(change.into_iter().map(|l| {
                    let ink = if l.starts_with("- ") { style::muted() } else { style::text() };
                    div().h(px(CHANGE_LINE_H)).min_w_0().truncate().child(mono(11.0, ink, l))
                }))
        });
        // More asks wait behind this one: the count, and a key that opens them all in the Queue.
        let waiting = self.asks_waiting.len();
        let keys = [
            ("ENTER", "perm_allow", PermissionAnswer::Once),
            ("S", "perm_command", PermissionAnswer::Command),
            ("A", "perm_all", PermissionAnswer::All),
            ("ESC", "perm_deny", PermissionAnswer::Deny),
        ];
        let keys = keys.into_iter().enumerate().map(|(i, (cap, label, answer))| {
            div()
                .id(("perm", i))
                .flex_none()
                .flex()
                .items_center()
                .gap(px(6.0))
                .px(px(4.0))
                .py(px(2.0))
                .rounded(px(8.0))
                .cursor_pointer()
                .hover(|s| s.bg(style::key_hover()))
                .child(keycap(cap))
                .child(mono(10.0, style::muted(), i18n::t(label)))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _e, _w, cx| {
                        this.permission_click(answer);
                        cx.stop_propagation();
                        cx.notify();
                    }),
                )
        });
        div()
            .size_full()
            .px(px(16.0))
            .py(px(10.0))
            .flex()
            .flex_col()
            .justify_between()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    // The ask reads in ink; the orb carries the red.
                    .child(mono(10.0, style::text(), i18n::t("allow_prompt")))
                    .child(div().flex_1().min_w_0().truncate().font_family(style::sans()).text_size(px(14.0)).text_color(style::text()).child(title))
                    .when(waiting > 0, |d| {
                        d.child(
                            div()
                                .id("perm-queue")
                                .flex_none()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .px(px(6.0))
                                .py(px(2.0))
                                .rounded(px(8.0))
                                .cursor_pointer()
                                .hover(|s| s.bg(style::key_hover()))
                                .tooltip(tip(i18n::t("q_waiting_tip")))
                                .child(mono(10.0, style::muted(), format!("+{waiting}")))
                                .child(icon(Icon::List, 12.0, style::muted()))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _e, _w, cx| {
                                        this.toggle_queue();
                                        cx.stop_propagation();
                                        cx.notify();
                                    }),
                                ),
                        )
                    }),
            )
            .children(change_rows)
            // The keys' hover pads stand out by their 4 px: their caps line up under "Allow?".
            .child(div().ml(px(-4.0)).flex().items_center().gap(px(10.0)).children(keys))
            .into_any_element()
    }
}

#[derive(Clone, Copy)]
enum PermissionAnswer {
    Once,
    Command,
    All,
    Deny,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chips_wrap_onto_rows_instead_of_truncating() {
        assert_eq!(chip_rows(&[], 300.0, 6.0), 1);
        assert_eq!(chip_rows(&[100.0, 100.0], 300.0, 6.0), 1);
        assert_eq!(chip_rows(&[100.0, 100.0, 100.0], 300.0, 6.0), 2);
        assert_eq!(chip_rows(&[400.0, 50.0], 300.0, 6.0), 2, "a chip wider than the room has its own row");
    }
}
