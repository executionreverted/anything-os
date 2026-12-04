//! One tile on the grid: title (with a pin when the user pinned it), body (the agent's spec), the
//! tile's next-step chips, footer (live dot and data freshness, retry), print-in cover and the
//! edit-mode keys (size, delete, resize grip). Docked in a workspace's tile column a tile may show as a
//! card instead: its title and its gist (os_genui::gist), crossfading with its content.
use crate::canvas::{Palette, SIZE_CYCLE};
use crate::deskmotion::{TileDraw, PRINT_RISE};
use crate::desktop::{pixels, Drag};
use crate::fx::Fx;
use crate::i18n::Upper;
use crate::{i18n, style, Shell};
use gpui::{div, prelude::*, px, AnyElement, Context, MouseButton, MouseDownEvent};
use os_ui::icons::{icon, tip, Icon};

/// The chips row's share of a tile's body: its height and the gap above it.
pub const CHIPS_ROW: f32 = os_genui::interact::CHIP_H + 12.0;

/// The tile header's height in and out of edit mode (the body estimates assume it); the 18 px edit keys overhang it.
const HEADER_H: f32 = 14.0;
impl Shell {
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
        let base = Palette::for_view(view.inverse, view.plate);
        let pal = if stale || src_error { base.stale() } else { base };
        let selected = self.desk.selected.as_deref() == Some(id);
        let referenced = self.refs.iter().any(|r| r == id);
        let id_s = id.to_string();
        let id_menu = id.to_string();
        let id_resize = id.to_string();
        let id_size = id.to_string();
        let id_close = id.to_string();
        let id_retry = id.to_string();
        let group = gpui::SharedString::from(format!("tile-g-{id}"));
        // Edit mode's chrome is drawn while it fades in or out, a few px of travel with it.
        let edit = self.desk.motion.edit.get();
        let chrome = edit > 0.01;
        let pinned = self.canvas.keep.is_pinned(id);
        // A fixed height: the edit keys (taller than the dot) must not push the body down when they appear.
        let mut header = div().flex_none().h(px(HEADER_H)).flex().items_center().justify_between().gap(px(10.0)).child(
            div()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(div().min_w_0().truncate().font_family(style::mono()).text_size(px(style::size::LABEL)).text_color(pal.muted).child(view.title.upper()))
                .when(pinned, |d| {
                    d.child(div().id(gpui::SharedString::from(format!("pin-{id}"))).flex_none().tooltip(tip(i18n::t("pinned"))).child(icon(Icon::Pin, 12.0, gpui::Hsla::from(pal.muted))))
                }),
        );
        // Docked, sizes are the column's: the size key and the resize grip, which set the full desktop's
        // sizes, wait until the tiles spread out again.
        let docked = self.desk.docked;
        if chrome {
            let (cw, ch) = self.canvas.size_of(id);
            header = header.child(
                div()
                    .flex()
                    .gap(px(6.0))
                    .relative()
                    .left(px((1.0 - edit) * 8.0))
                    .opacity(edit.min(1.0))
                    .when(!docked, |keys| keys.child(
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
                                    let cur = this.canvas.size_of(&id_size);
                                    let i = SIZE_CYCLE.iter().position(|s| *s == cur).unwrap_or(0);
                                    this.canvas.user_sizes.insert(id_size.clone(), SIZE_CYCLE[(i + 1) % SIZE_CYCLE.len()]);
                                    this.canvas.save_layout();
                                    cx.stop_propagation();
                                    cx.notify();
                                }),
                            ),
                    ))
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
        } else {
            // The tile's dot lights on hover and stays lit while the tile is referenced in chat.
            header = header.child(
                div().flex_none().size(px(6.0)).rounded_full().bg(if referenced { pal.fg } else { pal.off }).group_hover(group.clone(), move |s| s.bg(pal.muted)),
            );
        }

        // Footer: a live dot and the data's age for data-bound tiles; a broken source says why and offers retry.
        let mut footer = div()
            .flex_none()
            .h(px(14.0))
            .flex()
            .items_center()
            .gap(px(8.0))
            .font_family(style::mono())
            .text_size(px(style::size::LABEL))
            .text_color(pal.faint);
        if let Some((text, bad)) = self.source_status(id) {
            if !bad {
                footer = footer.child(div().flex_none().size(px(5.0)).rounded_full().bg(pal.muted));
            }
            footer = footer.child(
                div()
                    .id(gpui::SharedString::from(format!("age-{id}")))
                    .text_color(if bad { style::red() } else { pal.faint }) // red: NEEDS-YOU
                    .when(!bad, |d| d.tooltip(tip(i18n::t("live"))))
                    .child(text),
            );
        }
        // A broken source with no earlier data: the body is the designed error state, which carries the
        // retry key; with older data the body dims and the footer offers it.
        let broken = src_error && self.source_data(id).is_none();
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

        let rest = if selected { pal.fg } else if self.desk.edit { pal.faint } else { pal.edge };
        // Lifted: the edge brightens toward the ink (depth by light, not by shadow).
        let border = mix_rgba(rest, pal.fg, 0.55 * d.lift.clamp(0.0, 1.0));
        // Card crossfade: the content fades out over the first half, the card fades in over the second.
        let whole = (1.0 - 2.0 * d.card).clamp(0.0, 1.0);
        let carded = (2.0 * d.card - 1.0).clamp(0.0, 1.0);
        let fade = move |e: gpui::Div| if whole < 1.0 { e.opacity(whole) } else { e };
        // Body size for content sizing (dot numerals scale to the module); the chips row takes its share.
        // The padding and the 1 px border come off both sides: a body wider than the box wraps a Grid's
        // last cell onto a row of its own.
        let chips = self.bound_actions(id).filter(|_| whole > 0.0);
        let chips_h = if chips.is_some() { CHIPS_ROW } else { 0.0 };
        self.desk.body.set((w - 42.0, h - 42.0 - 14.0 - 14.0 - 2.0 * 12.0 - chips_h));
        // A tile the agent just built in front of the user resolves over its skeleton (live.rs).
        let stage = d.resolve.map_or(os_genui::Stage::Done, os_genui::Stage::Resolve);
        let body = (whole > 0.0).then(|| {
            if broken {
                self.render_broken(id, &base, h, cx)
            } else {
                self.render_staged(&self.bound_tile_spec(id), id, true, &pal, stage, cx)
            }
        });
        let chips = chips.map(|c| self.render_staged(&c, id, true, &pal, stage, cx));
        let card = (carded > 0.0).then(|| self.render_card(id, &view.title, &pal, carded, grow));
        // Print head: an overlay of paper whose top edge (a hairline of ink) sweeps down the body;
        // the content rises the last few px behind it.
        let head_top = grow + 20.0 + 14.0 + 12.0;
        let print_cover = d.reveal.map(|r| head_top + (h + 2.0 * grow - head_top) * r.clamp(0.0, 1.0));
        let rise = d.reveal.map_or(0.0, |r| PRINT_RISE * (1.0 - r.clamp(0.0, 1.0)));
        div()
            .id(gpui::SharedString::from(format!("tile-{id}")))
            .group(group)
            .absolute()
            .left(px(x - grow))
            .top(px(y - grow))
            .w(px(w + 2.0 * grow))
            .h(px(h + 2.0 * grow))
            .flex()
            .flex_col()
            .gap(px(12.0))
            .p(px(20.0 + grow))
            .rounded(px(style::RADIUS))
            .bg(pal.bg)
            .border_1()
            .border_color(border)
            .overflow_hidden()
            .cursor_pointer()
            .when(d.opacity < 1.0, |e| e.opacity(d.opacity.max(0.0)))
            // Hover is instant: the edge lights. The press is a SNAP spring on Full (deskmotion.rs);
            // on Lean it is a single frame: the module travels 2 px while held.
            .when(!self.desk.edit && !selected, |e| e.hover(move |s| s.border_color(pal.edge_lit)))
            .when(lean && !self.desk.edit, |e| e.active(move |s| s.top(px(y - grow + 2.0))))
            // Lifted: a faint sheen over the paper.
            .when(d.lift > 0.01, |e| e.child(div().absolute().top_0().left_0().size_full().bg(lift_sheen(d.lift))))
            // Lit top edge: light catching a machined surface (dark themes; paper has none).
            .child(div().absolute().top_0().left(px(style::RADIUS)).right(px(style::RADIUS)).h(px(1.0)).bg(pal.bevel))
            // The label strip: a seam under the header, edge to edge, as on a panel module.
            .when(whole > 0.0, |e| {
                e.child(div().absolute().top(px(20.0 + grow + HEADER_H + 6.0)).left_0().right_0().h(px(1.0)).bg(pal.rule).when(whole < 1.0, |d| d.opacity(whole)))
            })
            // Referenced in chat: a 2 px bar on the top edge.
            .when(referenced, |d| d.child(div().absolute().top_0().left(px(20.0)).w(px(14.0)).h(px(2.0)).bg(pal.fg)))
            // A broken source dims the body; the footer says why and offers RETRY.
            .when_some(body, |e, body| {
                e.child(fade(header))
                    .child({
                        let dim = if src_error && !broken { 0.4 } else { 1.0 } * whole;
                        div().flex_1().min_h_0().overflow_hidden().when(dim < 1.0, |e| e.opacity(dim)).when(rise > 0.0, |e| e.relative().top(px(rise))).child(body)
                    })
                    .when_some(chips, |d, row| d.child(fade(div().flex_none().when(rise > 0.0, |e| e.relative().top(px(rise))).child(row))))
                    .child(fade(footer))
            })
            .children(card)
            .when_some(print_cover, |d, top| {
                d.child(
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .bottom_0()
                        .top(px(top))
                        .bg(pal.bg)
                        .child(div().absolute().top_0().left(px(20.0 + grow)).right(px(20.0 + grow)).h(px(1.0)).bg(pal.fg)),
                )
            })
            .when(chrome && !docked, |d| {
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
                    if this.desk.edit {
                        let p = (pixels(e.position.x), pixels(e.position.y));
                        this.desk.pointer = p;
                        this.desk.drag = Some(Drag { id: id_s.clone(), resize: false, start: p, grab: (p.0 - x, p.1 - y), moved: false });
                    }
                    if !this.desk.edit {
                        this.canvas.keep.touch(&id_open);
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
    fn render_broken(&self, id: &str, pal: &Palette, h: f32, cx: &mut Context<Self>) -> AnyElement {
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

    /// A tile as a card in the docked column: its title (and what its value is) over its gist, the one
    /// value or line that matters most in its content, with the live data bound in. `alpha`: how far it
    /// has faded in; `grow`: the paper's growth (the card keeps the tile's content box).
    fn render_card(&self, id: &str, title: &str, pal: &Palette, alpha: f32, grow: f32) -> AnyElement {
        let gist = os_genui::gist(&self.bound_spec(id));
        let head = match gist.as_ref().map(|g| g.label.as_str()).filter(|l| !l.is_empty()) {
            Some(label) => format!("{} · {}", title.upper(), label.upper()),
            None => title.upper(),
        };
        let value = gist.map(|g| {
            if g.numeric {
                div()
                    .flex()
                    .items_end()
                    .gap(px(6.0))
                    .min_w_0()
                    .child(div().truncate().font_family(style::mono()).text_size(px(24.0)).line_height(px(26.0)).text_color(pal.fg).child(g.value))
                    .when(!g.unit.is_empty(), |d| d.child(div().flex_none().pb(px(3.0)).font_family(style::mono()).text_size(px(12.0)).text_color(pal.muted).child(g.unit)))
            } else {
                div().truncate().font_family(style::sans()).text_size(px(15.0)).line_height(px(20.0)).text_color(pal.fg).child(g.value)
            }
        });
        div()
            .absolute()
            .left(px(grow))
            .top(px(grow))
            .right(px(grow))
            .bottom(px(grow))
            .px(px(18.0))
            .flex()
            .flex_col()
            .justify_center()
            .gap(px(6.0))
            .when(alpha < 1.0, |e| e.opacity(alpha))
            .child(div().min_w_0().truncate().font_family(style::mono()).text_size(px(style::size::LABEL)).text_color(pal.muted).child(head))
            .children(value)
            .into_any_element()
    }

    /// A removed tile on its way out: paper (its plate's colour, if it has one) and title only (its
    /// content is already gone), shrinking and fading where it was.
    pub(crate) fn render_leaving(d: &TileDraw, title: gpui::SharedString, pal: &Palette) -> AnyElement {
        let grow = d.grow.max(-19.0);
        div()
            .absolute()
            .left(px(d.x - grow))
            .top(px(d.y - grow))
            .w(px(d.w + 2.0 * grow))
            .h(px(d.h + 2.0 * grow))
            .p(px(20.0 + grow))
            .rounded(px(style::RADIUS))
            .bg(pal.bg)
            .border_1()
            .border_color(pal.edge)
            .overflow_hidden()
            .opacity(d.opacity.clamp(0.0, 1.0))
            .child(div().truncate().font_family(style::mono()).text_size(px(style::size::LABEL)).text_color(pal.muted).child(title.as_ref().upper()))
            .into_any_element()
    }
}

/// Linear blend of two colours.
fn mix_rgba(a: gpui::Rgba, b: gpui::Rgba, t: f32) -> gpui::Rgba {
    let m = |x: f32, y: f32| x + (y - x) * t;
    gpui::Rgba { r: m(a.r, b.r), g: m(a.g, b.g), b: m(a.b, b.b), a: m(a.a, b.a) }
}

/// The faint sheen over a lifted tile's paper: a lighter paper on the light theme, a white veil on the dark ones.
fn lift_sheen(lift: f32) -> gpui::Rgba {
    let t = lift.clamp(0.0, 1.0);
    if style::is_light() {
        gpui::Rgba { a: 0.5 * t, ..style::card_hover() }
    } else {
        gpui::Rgba { r: 1.0, g: 1.0, b: 1.0, a: 0.035 * t }
    }
}
