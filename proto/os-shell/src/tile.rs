//! One tile on the grid (Instrument Grid): a 34 px header strip (its index on the workspace, the name in
//! tracked mono caps, a pin when the user pinned it, the square hue chip, the edit-mode keys) over a 1 px
//! seam, then the body (the agent's spec), the tile's next-step chips, the footer (a broken source's reason and
//! retry key), the print-in cover and the resize grip. Every tile is the theme's one panel colour;
//! a failing or attention state tints the cell (`cell_state`).
use crate::canvas::Palette;
use crate::deskmotion::{TileDraw, PRINT_RISE};
use crate::desktop::{pixels, Drag};
use crate::fx::Fx;
use crate::i18n::Upper;
use crate::{i18n, style, Shell};
use gpui::{div, prelude::*, px, AnyElement, Context, MouseButton, MouseDownEvent};
use os_ui::icons::{icon, tip, Icon};
use os_ui::style::{CellState, Plate};

/// The chips row's share of a tile's body: its height and the gap above it.
pub const CHIPS_ROW: f32 = os_genui::interact::CHIP_H + 12.0;

/// The header strip and the seam under it, edge to edge.
pub(crate) const HEADER_H: f32 = 34.0;
const SEAM: f32 = 1.0;
/// The body's padding: the sides, under the seam and at the bottom; the gap between body, chips and footer.
const PAD_X: f32 = 20.0;
const PAD_TOP: f32 = 14.0;
const PAD_BOTTOM: f32 = 17.0;
const GAP: f32 = 12.0;
const FOOTER_H: f32 = 14.0;
/// The tile's 1 px border on each side.
const BORDER: f32 = 1.0;

/// The body box of a `w` × `h` tile without chips: what the header strip, seam, paddings, footer and border
/// leave (content sizes to it; the catalog's previews and the ghost use it too).
pub(crate) fn body_box(w: f32, h: f32) -> (f32, f32) {
    (w - 2.0 * (PAD_X + BORDER), h - 2.0 * BORDER - HEADER_H - SEAM - PAD_TOP - GAP - FOOTER_H - PAD_BOTTOM)
}

/// The name in the header: 11 px semibold mono caps, tracked wide.
const NAME_SIZE: f32 = 11.0;
const NAME_TRACK: f32 = 1.5;
/// One mono character's advance at the name's size (Geist Mono: 0.6 em).
const NAME_CHAR: f32 = NAME_SIZE * 0.6;
/// The index (`T-04`) and the gap after it.
const INDEX_W: f32 = 4.0 * 10.0 * 0.6 + 10.0;

/// A tile's index on its workspace as printed in its header: `T-01` for the first.
pub(crate) fn index_label(i: usize) -> String {
    format!("T-{:02}", i + 1)
}

/// The name as it fits `room` px at the header's tracking: cut with an ellipsis when it does not.
pub(crate) fn fit_name(name: &str, room: f32) -> String {
    let max = ((room + NAME_TRACK) / (NAME_CHAR + NAME_TRACK)).floor().max(1.0) as usize;
    if name.chars().count() <= max {
        return name.to_string();
    }
    name.chars().take(max - 1).chain(std::iter::once('…')).collect()
}

/// The header's left part: the index (none in a preview or while leaving) and the name, one character
/// a box so the caps can be tracked. `room`: the strip's width left for them.
pub(crate) fn header_name(index: Option<usize>, name: &str, room: f32, pal: &Palette) -> gpui::Div {
    let room = room - if index.is_some() { INDEX_W } else { 0.0 };
    let fg = pal.fg;
    let name = div().min_w_0().overflow_hidden().flex().items_center().gap(px(NAME_TRACK)).children(fit_name(name, room).chars().map(move |c| {
        let glyph = div().flex_none().font_family(style::mono()).font_weight(gpui::FontWeight::SEMIBOLD).text_size(px(NAME_SIZE)).text_color(fg);
        if c == ' ' {
            glyph.w(px(NAME_CHAR))
        } else {
            glyph.child(c.to_string())
        }
    }));
    div()
        .min_w_0()
        .flex_1()
        .flex()
        .items_center()
        .gap(px(10.0))
        .children(index.map(|i| div().flex_none().font_family(style::mono()).text_size(px(style::size::LABEL)).text_color(pal.faint).child(index_label(i))))
        .child(name)
}

/// The square 8 px hue chip (never a pill): the tile's plate, else its workspace's hue; an open square in
/// the faint ink when it has neither.
pub(crate) fn hue_chip(hue: Option<Plate>, pal: &Palette) -> gpui::Div {
    let chip = div().flex_none().size(px(8.0));
    match hue {
        Some(p) => chip.bg(p.fill()),
        None => chip.border_1().border_color(pal.faint),
    }
}

/// The cell's state: the content's hero (os_genui::cell_state), raised by the source's health. A broken
/// source is failing; a command waiting for the user's yes asks for attention.
/// What a tile's source waits for the user to allow.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum AllowAsk {
    /// A command string (cmdgate.rs).
    Command(String),
    /// A secret and the host it would go to, and how many more pairs wait after it (secretgate.rs).
    Secret(os_protect::secrets::SecretRef, usize),
}

pub(crate) fn tile_state(content: CellState, src_error: bool, needs_allow: bool) -> CellState {
    let source = if needs_allow {
        CellState::Attention
    } else if src_error {
        CellState::Failing
    } else {
        CellState::Rest
    };
    content.max(source)
}

impl Shell {
    /// The hue chip's plate: the tile's own, else the workspace it belongs to, else the active one.
    pub(crate) fn tile_hue(&self, id: &str) -> Option<Plate> {
        let view = self.canvas.views.get(id)?;
        view.plate
            .or_else(|| self.tile_ws(id).and_then(|ws| self.ws.by_name(&ws).and_then(|d| d.hue)))
            .or_else(|| self.ws.hue_of(self.ws.active.id))
    }


    /// `d`: where and how the tile is drawn this frame (deskmotion.rs).
    /// The paper grows by `d.grow` on each side while the content box keeps its size, so lift,
    /// recede and arrival never reflow the content.
    pub(crate) fn render_tile(&self, id: &str, d: &TileDraw, cx: &mut Context<Self>) -> AnyElement {
        let (x, y, w, h) = (d.x, d.y, d.w, d.h);
        let grow = d.grow.max(-19.0);
        let lean = self.desk.motion.mode.lean;
        let id_open = id.to_string();
        let view = &self.canvas.views[id];
        let (src_error, stale) = self.source_health(id);
        let spec = self.bound_tile_spec(id);
        let allow = self.allow_ask(id);
        let base = Palette::cell(tile_state(os_genui::cell_state(&spec), src_error, allow.is_some()));
        let pal = if stale || src_error { base.stale() } else { base };
        let selected = self.desk.selected.as_deref() == Some(id);
        let referenced = self.refs.iter().any(|r| r == id);
        let id_s = id.to_string();
        let id_menu = id.to_string();
        let id_resize = id.to_string();
        let id_size = id.to_string();
        let id_close = id.to_string();
        let id_retry = id.to_string();
        let (id_head, id_pen) = (id.to_string(), id.to_string());
        // Edit mode's chrome is drawn while it fades in or out, a few px of travel with it.
        let edit = self.desk.motion.edit.get();
        let chrome = edit > 0.01;
        let pinned = self.canvas.keep.is_pinned(id);
        // The strip keeps its height while the edit keys come and go; its share of a shrinking paper
        // (`grow` < 0) comes off the strip, so the body never moves.
        let keys_w = if chrome { 102.0 } else { 0.0 } + if pinned { 20.0 } else { 0.0 };
        let room = w - 2.0 * PAD_X - 18.0 - keys_w;
        let mut header = div()
            .flex_none()
            .h(px(HEADER_H + grow))
            .px(px(PAD_X + grow))
            .flex()
            .items_center()
            .gap(px(10.0))
            .child(header_name(self.desk.index.get(id).copied(), &view.title.upper(), room, &pal))
            .when(pinned, |d| {
                d.child(div().id(gpui::SharedString::from(format!("pin-{id}"))).flex_none().tooltip(tip(i18n::t("pinned"))).child(icon(Icon::Pin, 12.0, gpui::Hsla::from(pal.muted))))
            })
            .child(hue_chip(self.tile_hue(id), &pal))
            // A double click on the header opens the tile's edit sheet (tileedit.rs).
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, e: &MouseDownEvent, _w, cx| {
                    if e.click_count >= 2 && !this.desk.edit {
                        this.open_tile_edit(&id_head, None);
                        cx.stop_propagation();
                        cx.notify();
                    }
                }),
            );
        if chrome {
            let (cw, ch) = self.canvas.size_of(id);
            header = header.child(
                div()
                    .flex()
                    .gap(px(6.0))
                    .relative()
                    .left(px((1.0 - edit) * 8.0))
                    .opacity(edit.min(1.0))
                    .child(
                        div()
                            .id(gpui::SharedString::from(format!("pen-{id}")))
                            .px(px(5.0))
                            .py(px(2.0))
                            .rounded(px(6.0))
                            .bg(pal.key)
                            .cursor_pointer()
                            .hover(move |s| s.bg(pal.key_hover))
                            .tooltip(tip(i18n::t("m_edit")))
                            .child(icon(Icon::Rename, 14.0, gpui::Hsla::from(pal.fg)))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _e, _w, cx| {
                                    this.open_tile_edit(&id_pen, None);
                                    cx.stop_propagation();
                                    cx.notify();
                                }),
                            ),
                    )
                    .child(
                        div()
                            .id(gpui::SharedString::from(format!("size-{id}")))
                            .px(px(7.0))
                            .py(px(2.0))
                            .rounded(px(6.0))
                            .bg(pal.key)
                            .cursor_pointer()
                            .hover(move |s| s.bg(pal.key_hover))
                            .font_family(style::mono())
                            .text_size(px(10.0))
                            .text_color(pal.fg)
                            .child(format!("{cw}×{ch}"))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _e, _w, cx| {
                                    this.cycle_size(&id_size);
                                    cx.stop_propagation();
                                    cx.notify();
                                }),
                            ),
                    )
                    .child(
                        div()
                            .id(gpui::SharedString::from(format!("del-{id}")))
                            .px(px(5.0))
                            .py(px(2.0))
                            .rounded(px(6.0))
                            .bg(pal.key)
                            .text_color(pal.fg)
                            .cursor_pointer()
                            .hover(move |s| s.bg(pal.key_hover).text_color(style::red())) // red: DESTRUCTIVE
                            .tooltip(tip(i18n::t("delete")))
                            .child(icon(Icon::Trash, 14.0, gpui::Hsla::from(pal.fg)))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, e: &MouseDownEvent, _w, cx| {
                                    this.remove_tile(&id_close);
                                    this.fx(Fx::AtticIn, Some((pixels(e.position.x), pixels(e.position.y))));
                                    cx.stop_propagation();
                                    cx.notify();
                                }),
                            ),
                    ),
            );
        }

        // Footer: empty while the source is healthy; a broken source says why and offers retry.
        let mut footer = div()
            .flex_none()
            .h(px(FOOTER_H))
            .flex()
            .items_center()
            .gap(px(8.0))
            .font_family(style::mono())
            .text_size(px(style::size::LABEL))
            .text_color(pal.faint);
        // A healthy source says nothing (a live tile just works); only a broken one says why.
        if let Some((text, true)) = self.source_status(id) {
            footer = footer.child(
                div()
                    .id(gpui::SharedString::from(format!("age-{id}")))
                    .text_color(style::red()) // red: NEEDS-YOU
                    .child(text),
            );
        }
        // What the agent did from this note's lines: a small tag in the agent's colour; a tap undoes it.
        let now_s = crate::keep::now_secs();
        for tag in self.note_tags.iter().filter(|t| t.tile == id && now_s.saturating_sub(t.at) < crate::ledger::TAG_TTL) {
            let call = tag.call.clone();
            footer = footer.child(
                div()
                    .id(gpui::SharedString::from(format!("tag-{id}-{}", tag.call)))
                    .flex_none()
                    .text_color(style::agent_text())
                    .cursor_pointer()
                    .hover(move |s| s.text_color(pal.fg))
                    .tooltip(tip(i18n::t("act_undo")))
                    .child(format!("→ {}", tag.text))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _e, _w, cx| {
                            this.ledger_undo(&call);
                            this.note_tags.retain(|t| t.call != call);
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    ),
            );
        }
        // A written note counts its words and its open tasks at the right (bar/ui.rs count chips; none at 0).
        let keys = crate::notes::text_keys(view.kit["id"].as_str().unwrap_or(""), &view.user_text, &view.state);
        if let Some((words, open)) = crate::notes::counts(&view.state, &keys) {
            footer = footer.child(div().flex_1()).child(crate::bar::ui::count_chips(&[(Icon::FileText, words), (Icon::CheckSquare, open)], pal.faint));
        }
        // A broken source with no earlier data: the body is the designed error state, which carries the
        // retry key; with older data the body dims and the footer offers it.
        // A command waiting for the user's yes shows its ALLOW key even over older data.
        let broken = src_error && (self.source_data(id).is_none() || allow.is_some());
        let allow = allow.as_ref();
        if src_error && !broken {
            footer = footer.child(div().flex_1()).child(
                div()
                    .id(gpui::SharedString::from(format!("retry-{id}")))
                    .size(px(18.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(5.0))
                    .text_color(pal.fg)
                    .cursor_pointer()
                    .hover(move |s| s.bg(pal.key_hover))
                    .tooltip(tip(i18n::t("retry")))
                    .child(icon(Icon::Refresh, 12.0, gpui::Hsla::from(pal.fg)))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _e, _w, cx| {
                            this.sources.refresh_now(&id_retry);
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    ),
            );
        }

        // The tile the keys go to (play.rs) wears the action colour's edge.
        let playing = self.play.focused.as_deref() == Some(id);
        let rest = if playing { pal.hot() } else if selected { pal.fg } else if self.desk.edit { pal.faint } else { pal.edge };
        // Lifted: the edge darkens toward the ink (depth by the seam, not by light or shadow).
        let border = mix_rgba(rest, pal.fg, 0.55 * d.lift.clamp(0.0, 1.0));
        // Body size for content sizing (hero figures scale to the module); the chips row takes its share.
        // The padding and the 1 px border come off both sides: a body wider than the box wraps a Grid's
        // last cell onto a row of its own.
        let chips = self.bound_actions(id);
        let chips_h = if chips.is_some() { CHIPS_ROW } else { 0.0 };
        let (bw, bh) = body_box(w, h);
        self.desk.body.set((bw, bh - chips_h));
        // A tile the agent just built in front of the user resolves over its skeleton (live.rs).
        let stage = d.resolve.map_or(os_genui::Stage::Done, os_genui::Stage::Resolve);
        let stopped = self.stopped(id);
        let body = if broken {
            self.render_broken(id, allow, &base, h, cx)
        } else if let Some(why) = stopped {
            os_genui::notice(&base, os_genui::Notice::Error, why, h < 200.0).into_any_element()
        } else {
            let fade = self.views.opacity(id);
            let content = self.render_staged(&spec, id, true, &pal, stage, cx);
            if fade < 1.0 {
                let inset = self.views.inset(id);
                div().size_full().p(px(inset)).opacity(fade).child(content).into_any_element()
            } else {
                content
            }
        };
        let chips = chips.map(|c| self.render_staged(&c, id, true, &pal, stage, cx));
        // Print head: an overlay of paper whose top edge (a hairline of ink) sweeps down the body;
        // the content rises the last few px behind it.
        let head_top = HEADER_H + grow + SEAM + PAD_TOP;
        let print_cover = d.reveal.map(|r| head_top + (h + 2.0 * grow - head_top) * r.clamp(0.0, 1.0));
        let rise = d.reveal.map_or(0.0, |r| PRINT_RISE * (1.0 - r.clamp(0.0, 1.0)));
        let bloom = self.desk.blooms.level(id, std::time::Instant::now());
        div()
            .id(gpui::SharedString::from(format!("tile-{id}")))
            .absolute()
            .left(px(x - grow))
            .top(px(y - grow))
            .w(px(w + 2.0 * grow))
            .h(px(h + 2.0 * grow))
            .flex()
            .flex_col()
            .rounded(px(style::RADIUS))
            .bg(pal.bg)
            .border_1()
            .border_color(border)
            .overflow_hidden()
            .cursor_pointer()
            .when(d.opacity < 1.0, |e| e.opacity(d.opacity.max(0.0)))
            // New live data: a soft agent-blue glow under the tile for a moment (bloom.rs).
            .when(bloom > 0.0, |e| {
                let mut c = gpui::Hsla::from(style::agent());
                c.a = crate::bloom::PEAK * bloom * if style::is_light() { 0.6 } else { 1.0 };
                e.shadow(vec![gpui::BoxShadow { color: c, offset: gpui::point(px(0.0), px(0.0)), blur_radius: px(28.0), spread_radius: px(2.0), inset: false }])
            })
            // Hover is instant: the edge lights. The press is a SNAP spring on Full (deskmotion.rs);
            // on Lean it is a single frame: the module travels 2 px while held.
            .when(!self.desk.edit && !selected, |e| e.hover(move |s| s.border_color(pal.edge_lit)))
            .when(lean && !self.desk.edit, |e| e.active(move |s| s.top(px(y - grow + 2.0))))
            // Referenced in chat: a 2 px bar on the top edge.
            .when(referenced, |d| d.child(div().absolute().top_0().left(px(PAD_X)).w(px(14.0)).h(px(2.0)).bg(pal.fg)))
            // The header strip and its seam, edge to edge, as on a panel module.
            .child(header)
            .child(div().flex_none().h(px(SEAM)).bg(pal.rule))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .gap(px(GAP))
                    .pt(px(PAD_TOP))
                    .px(px(PAD_X + grow))
                    .pb(px((PAD_BOTTOM + grow).max(0.0)))
                    // A broken source dims the body; the footer says why and offers RETRY.
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .overflow_hidden()
                            .when(src_error && !broken, |e| e.opacity(0.4))
                            .when(rise > 0.0, |e| e.relative().top(px(rise)))
                            .child(body),
                    )
                    .when_some(chips, |d, row| d.child(div().flex_none().when(rise > 0.0, |e| e.relative().top(px(rise))).child(row)))
                    .child(footer),
            )
            .when_some(print_cover, |d, top| {
                d.child(
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .bottom_0()
                        .top(px(top))
                        .bg(pal.bg)
                        .child(div().absolute().top_0().left(px(PAD_X + grow)).right(px(PAD_X + grow)).h(px(1.0)).bg(pal.fg)),
                )
            })
            .when(chrome, |d| {
                // Corner grip: drag to resize in grid cells.
                d.child(
                    div()
                        .id(gpui::SharedString::from(format!("grip-{id}")))
                        .absolute()
                        .right(px(8.0))
                        .bottom(px(8.0 - (1.0 - edit) * 6.0))
                        .opacity(edit.min(1.0))
                        .size(px(22.0))
                        .rounded(px(7.0))
                        .cursor(gpui::CursorStyle::ResizeUpLeftDownRight)
                        .hover(|s| s.bg(style::key_hover()))
                        .flex()
                        .flex_col()
                        .items_end()
                        .justify_end()
                        .gap(px(2.0))
                        .p(px(5.0))
                        .child(div().flex().gap(px(2.0)).child(div().size(px(3.0)).rounded_full().bg(style::muted())))
                        .child(div().flex().gap(px(2.0)).children((0..2).map(|_| div().size(px(3.0)).rounded_full().bg(style::muted()))))
                        .child(div().flex().gap(px(2.0)).children((0..3).map(|_| div().size(px(3.0)).rounded_full().bg(style::muted()))))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, e: &MouseDownEvent, _w, cx| {
                                let p = (pixels(e.position.x), pixels(e.position.y));
                                this.desk.pointer = p;
                                this.desk.drag = Some(Drag { id: id_resize.clone(), resize: true, start: p, grab: (0.0, 0.0), moved: false });
                                cx.stop_propagation();
                                cx.notify();
                            }),
                        ),
                )
            })
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, e: &MouseDownEvent, _w, cx| {
                    this.tile_menu(&id_menu, pixels(e.position.x), pixels(e.position.y));
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, e: &MouseDownEvent, _w, cx| {
                    this.desk.last_tile = Some(id_s.clone());
                    if this.desk.edit {
                        let p = (pixels(e.position.x), pixels(e.position.y));
                        this.desk.pointer = p;
                        this.desk.drag = Some(Drag { id: id_s.clone(), resize: false, start: p, grab: (p.0 - x, p.1 - y), moved: false });
                    }
                    if !this.desk.edit {
                        this.canvas.keep.touch(&id_open);
                        this.focus_tile(&id_open);
                        // Open the focus view (morphing from the tile's rect) only when there is more to see;
                        // otherwise the press travel is all that happens.
                        this.desk.motion.press(&id_open);
                        if this.desk.expanded.is_none() && this.can_expand(&id_open) {
                            this.desk.open_tile(&id_open);
                        }
                        cx.notify();
                        return;
                    }
                    // Edit mode: the press started a drag above; a press without movement is a tap (drag_end).
                    cx.notify();
                }),
            )
            .into_any_element()
    }
}

impl Shell {
    /// The body of a tile whose source failed before it brought any data: the error glyph, one line
    /// and a RETRY key (the source's own message is its tooltip). `h`: the tile's height.
    fn render_broken(&self, id: &str, allow: Option<&AllowAsk>, pal: &Palette, h: f32, cx: &mut Context<Self>) -> AnyElement {
        if let Some(ask) = allow {
            return self.render_allow(id, ask, pal, h, cx);
        }
        let id_retry = id.to_string();
        let why = self.sources.states.get(id).and_then(|s| s.error.clone()).unwrap_or_default();
        let pal = *pal;
        let retry = div()
            .id(gpui::SharedString::from(format!("retry-body-{id}")))
            .flex_none()
            .h(px(24.0))
            .px(px(10.0))
            .flex()
            .items_center()
            .gap(px(6.0))
            .rounded(px(6.0))
            .bg(pal.key)
            .border_1()
            .border_color(pal.edge)
            .cursor_pointer()
            .hover(move |s| s.bg(pal.key_hover))
            .when(!why.is_empty(), |d| d.tooltip(tip(why.clone())))
            .child(icon(Icon::Refresh, 12.0, gpui::Hsla::from(pal.fg)))
            .child(div().font_family(style::mono()).text_size(px(style::size::LABEL)).text_color(pal.fg).child(i18n::t("retry")))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _e, _w, cx| {
                    this.sources.refresh_now(&id_retry);
                    cx.stop_propagation();
                    cx.notify();
                }),
            );
        // A one-row tile puts the glyph, the line and the key in one row.
        let short = h < 200.0;
        os_genui::notice(&pal, os_genui::Notice::Error, i18n::t("source_unreachable"), short).child(retry).into_any_element()
    }

    /// What a tile's source waits for the user to allow: its command (cmdgate.rs) or a secret it would
    /// send to a host (secretgate.rs).
    pub(crate) fn allow_ask(&self, id: &str) -> Option<AllowAsk> {
        let st = self.sources.states.get(id)?;
        let source = self.canvas.views.get(id)?.source.as_ref()?;
        match st.error.as_deref() {
            Some(crate::cmdgate::NEEDS_APPROVAL) => source["command"].as_str().map(|c| AllowAsk::Command(c.to_string())),
            Some(crate::secretgate::NEEDS_APPROVAL) => {
                let mut pending = crate::secretgate::pending(source).ok()?.into_iter();
                let first = pending.next()?;
                Some(AllowAsk::Secret(first, pending.count()))
            }
            _ => None,
        }
    }

    /// A tile whose source waits for the user: what it would run, or which secret it would send where,
    /// and ALLOW. Only a press here (the user's hand, never the agent's) adds the exact command, or that
    /// one secret and host, to the approved list; a second secret asks again.
    fn render_allow(&self, id: &str, ask: &AllowAsk, pal: &Palette, h: f32, cx: &mut Context<Self>) -> AnyElement {
        let pal = *pal;
        let id_allow = id.to_string();
        let (line, shown, glyph, key) = match ask {
            AllowAsk::Command(cmd) => (i18n::t("allow_cmd_line").to_string(), cmd.chars().take(160).collect::<String>(), Icon::Terminal, format!("allow-cmd-{id}")),
            AllowAsk::Secret(r, more) => {
                let pair = format!("{} → {}", r.name, r.host);
                let shown = if *more > 0 { format!("{pair}   {}", i18n::tf("allow_secret_more", more)) } else { pair };
                (i18n::tf("allow_secret_line", &r.name), shown, Icon::Lock, format!("allow-secret-{id}"))
            }
        };
        let ask_allow = ask.clone();
        let allow = div()
            .id(gpui::SharedString::from(key))
            .flex_none()
            .h(px(24.0))
            .px(px(10.0))
            .flex()
            .items_center()
            .gap(px(6.0))
            .rounded(px(6.0))
            .bg(pal.key)
            .border_1()
            .border_color(pal.edge)
            .cursor_pointer()
            .hover(move |s| s.bg(pal.key_hover))
            .tooltip(tip(shown.clone()))
            .child(icon(glyph, 12.0, gpui::Hsla::from(pal.fg)))
            .child(div().font_family(style::mono()).text_size(px(style::size::LABEL)).text_color(pal.fg).child(i18n::t("allow_cmd")))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _e, _w, cx| {
                    let kept = match &ask_allow {
                        AllowAsk::Command(cmd) => crate::cmdgate::approve(cmd),
                        AllowAsk::Secret(r, _) => crate::secretgate::approve(r),
                    };
                    match kept {
                        Ok(()) => {
                            this.sources.refresh_now(&id_allow);
                        }
                        Err(e) => log::warn!("[allow] could not keep the approval: {e}"),
                    }
                    cx.stop_propagation();
                    cx.notify();
                }),
            );
        div()
            .size_full()
            .flex()
            .flex_col()
            .justify_center()
            .gap(px(if h < 200.0 { 6.0 } else { 10.0 }))
            .child(div().font_family(style::sans()).text_size(px(style::size::SMALL)).text_color(pal.muted).child(line))
            .child(div().min_w_0().max_h(px(48.0)).overflow_hidden().font_family(style::mono()).text_size(px(style::size::LABEL)).text_color(pal.fg).child(shown))
            .child(div().flex().child(allow))
            .into_any_element()
    }

    /// A removed tile on its way out: the panel, its header strip (name and hue chip) and seam only (its
    /// content is already gone), shrinking and fading where it was.
    pub(crate) fn render_leaving(d: &TileDraw, title: gpui::SharedString, hue: Option<Plate>) -> AnyElement {
        let grow = d.grow.max(-19.0);
        let pal = Palette::tile();
        div()
            .absolute()
            .left(px(d.x - grow))
            .top(px(d.y - grow))
            .w(px(d.w + 2.0 * grow))
            .h(px(d.h + 2.0 * grow))
            .flex()
            .flex_col()
            .rounded(px(style::RADIUS))
            .bg(pal.bg)
            .border_1()
            .border_color(pal.edge)
            .overflow_hidden()
            .opacity(d.opacity.clamp(0.0, 1.0))
            .child(
                div()
                    .flex_none()
                    .h(px(HEADER_H + grow))
                    .px(px(PAD_X + grow))
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(header_name(None, &title.as_ref().upper(), d.w - 2.0 * PAD_X - 18.0, &pal))
                    .child(hue_chip(hue, &pal)),
            )
            .child(div().flex_none().h(px(SEAM)).bg(pal.rule))
            .into_any_element()
    }
}

/// Linear blend of two colours.
fn mix_rgba(a: gpui::Rgba, b: gpui::Rgba, t: f32) -> gpui::Rgba {
    let m = |x: f32, y: f32| x + (y - x) * t;
    gpui::Rgba { r: m(a.r, b.r), g: m(a.g, b.g), b: m(a.b, b.b), a: m(a.a, b.a) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_body_box_is_what_the_chrome_leaves() {
        // The header strip, seam, paddings, footer and border: the box the content was sized for before
        // the strip (the catalog's previews and the layout estimates assume it).
        assert_eq!(body_box(430.0, 350.0), (430.0 - 42.0, 350.0 - 94.0));
    }

    #[test]
    fn index_labels_count_from_one() {
        assert_eq!(index_label(0), "T-01");
        assert_eq!(index_label(3), "T-04");
        assert_eq!(index_label(11), "T-12");
        assert_eq!(index_label(99), "T-100");
    }

    #[test]
    fn names_fit_their_strip() {
        assert_eq!(fit_name("SYSTEM", 200.0), "SYSTEM");
        // 8 characters in 64 px at 6.6 + 1.5 px each.
        let cut = fit_name("HACKER NEWS FRONT PAGE", 64.0);
        assert_eq!(cut.chars().count(), 8);
        assert!(cut.ends_with('…') && cut.starts_with("HACKER "));
        assert_eq!(fit_name("İSTANBUL", 2.0), "…");
    }

    #[test]
    fn the_cell_state_is_the_strongest_report() {
        assert_eq!(tile_state(CellState::Rest, false, false), CellState::Rest);
        assert_eq!(tile_state(CellState::Rest, true, false), CellState::Failing, "a broken source fails the cell");
        assert_eq!(tile_state(CellState::Rest, true, true), CellState::Attention, "waiting for ALLOW is not a failure");
        assert_eq!(tile_state(CellState::Failing, false, false), CellState::Failing, "a red hero fails the cell");
        assert_eq!(tile_state(CellState::Attention, true, false), CellState::Failing);
    }
}
