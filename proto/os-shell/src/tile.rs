//! One tile on the grid: index keycap, title, body (agent spec or native), footer (position, data
//! freshness, LIVE / RETRY), print-in cover and the edit-mode keys (size, delete, resize grip).
use crate::canvas::{Palette, SIZE_CYCLE};
use crate::deskmotion::{TileDraw, PRINT_RISE};
use crate::desktop::{pixels, Drag};
use crate::fx::Fx;
use crate::i18n::Upper;
use crate::{i18n, style, Shell};
use gpui::{div, prelude::*, px, AnyElement, Context, MouseButton, MouseDownEvent};

impl Shell {
    fn key_label(text: &'static str, color: gpui::Rgba) -> gpui::Div {
        div().px(px(7.0)).py(px(2.0)).rounded(px(6.0)).bg(style::key()).font_family(style::mono()).text_size(px(10.0)).text_color(color).child(text)
    }

    /// `num`: the tile's 1-based position; `d`: where and how it is drawn this frame (deskmotion.rs).
    /// The paper grows by `d.grow` on each side while the content box keeps its size, so lift,
    /// recede and arrival never reflow the content.
    pub(crate) fn render_tile(&self, num: usize, id: &str, d: &TileDraw, cx: &mut Context<Self>) -> AnyElement {
        let (x, y, w, h) = (d.x, d.y, d.w, d.h);
        let grow = d.grow.max(-19.0);
        let lean = self.desk.motion.mode.lean;
        let id_open = id.to_string();
        let view = &self.canvas.views[id];
        let (src_error, stale) = self.source_health(id);
        let base = Palette::for_tile(view.inverse);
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
        // While printing in, the index counts up 00 -> NN.
        let shown_num = d.reveal.map_or(num, |r| (num as f32 * r.clamp(0.0, 1.0)).round() as usize);

        // Index as a tiny keycap; it lights up on hover and stays lit while the tile is referenced in chat.
        let index = div()
            .flex_none()
            .h(px(14.0))
            .min_w(px(20.0))
            .px(px(3.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(4.0))
            .border_1()
            .border_color(if referenced { pal.fg } else { pal.cap })
            .font_family(style::mono())
            .text_size(px(9.0))
            .text_color(if referenced { pal.fg } else { pal.faint })
            .group_hover(group.clone(), move |s| s.text_color(pal.fg))
            .child(format!("{shown_num:02}"));
        let mut header = div().flex_none().flex().items_center().justify_between().gap(px(10.0)).child(
            div()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(10.0))
                .child(index)
                .child(div().min_w_0().truncate().font_family(style::mono()).text_size(px(style::size::LABEL)).text_color(pal.muted).child(view.title.upper())),
        );
        if self.desk.edit {
            let (cw, ch) = self.canvas.size_of(id);
            header = header.child(
                div()
                    .flex()
                    .gap(px(6.0))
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
                                    let cur = this.canvas.size_of(&id_size);
                                    let i = SIZE_CYCLE.iter().position(|s| *s == cur).unwrap_or(0);
                                    this.canvas.user_sizes.insert(id_size.clone(), SIZE_CYCLE[(i + 1) % SIZE_CYCLE.len()]);
                                    this.canvas.save_layout();
                                    cx.stop_propagation();
                                    cx.notify();
                                }),
                            ),
                    )
                    .child(
                        Self::key_label(i18n::t("delete"), pal.fg)
                            .bg(pal.key)
                            .id(gpui::SharedString::from(format!("del-{id}")))
                            .cursor_pointer()
                            .hover(move |s| s.bg(pal.key_hover).text_color(style::red())) // red: DESTRUCTIVE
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
            header = header.child(div().flex_none().size(px(6.0)).rounded_full().bg(pal.off).group_hover(group.clone(), move |s| s.bg(pal.muted)));
        }

        // Footer: position on the desktop, data freshness, LIVE for data-bound tiles.
        let total = self.canvas.order.len();
        let mut footer = div()
            .flex_none()
            .h(px(14.0))
            .flex()
            .items_center()
            .gap(px(10.0))
            .font_family(style::mono())
            .text_size(px(style::size::LABEL))
            .text_color(pal.faint)
            .child(format!("{num:02}/{total:02}"));
        if let Some((text, bad)) = self.source_status(id) {
            footer = footer.child(div().text_color(if bad { style::red() } else { pal.faint }).child(text)); // red: NEEDS-YOU
        }
        if src_error {
            // RETRY keycap: refetch now.
            footer = footer.child(div().flex_1()).child(
                div()
                    .id(gpui::SharedString::from(format!("retry-{id}")))
                    .h(px(14.0))
                    .px(px(5.0))
                    .flex()
                    .items_center()
                    .rounded(px(4.0))
                    .border_1()
                    .border_color(pal.cap)
                    .text_size(px(9.0))
                    .text_color(pal.fg)
                    .cursor_pointer()
                    .hover(move |s| s.border_color(pal.fg))
                    .active(move |s| s.bg(pal.key_hover))
                    .child(i18n::t("retry"))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _e, _w, cx| {
                            this.sources.refresh_now(&id_retry);
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    ),
            );
        } else if view.source.is_some() {
            footer = footer.child(div().flex_1()).child(div().text_color(pal.muted).child(i18n::t("live")));
        }

        let rest = if selected { pal.fg } else if self.desk.edit { pal.faint } else { pal.edge };
        // Lifted: the edge brightens toward the ink (depth by light, not by shadow).
        let border = mix_rgba(rest, pal.fg, 0.55 * d.lift.clamp(0.0, 1.0));
        // Body size for content sizing (dot numerals scale to the module).
        self.desk.body.set((w - 40.0, h - 40.0 - 14.0 - 14.0 - 2.0 * 12.0));
        let body = if view.native { self.render_native(id, w - 40.0, &pal) } else { self.render_el(&self.bound_spec(id), id, true, &pal, cx) };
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
            .when(d.lift > 0.01, |e| e.child(div().absolute().top_0().left_0().size_full().bg(gpui::hsla(0.0, 0.0, 1.0, 0.035 * d.lift.min(1.0)))))
            // Lit top edge: light catching a machined surface.
            .child(div().absolute().top_0().left(px(style::RADIUS)).right(px(style::RADIUS)).h(px(1.0)).bg(pal.bevel))
            // Referenced in chat: a 2 px bar on the top edge.
            .when(referenced, |d| d.child(div().absolute().top_0().left(px(20.0)).w(px(14.0)).h(px(2.0)).bg(pal.fg)))
            .child(header)
            // A broken source dims the body; the footer says why and offers RETRY.
            .child(div().flex_1().min_h_0().overflow_hidden().when(src_error, |e| e.opacity(0.4)).when(rise > 0.0, |e| e.relative().top(px(rise))).child(body))
            .child(footer)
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
            .when(self.desk.edit, |d| {
                // Corner grip: drag to resize in grid cells.
                d.child(
                    div()
                        .id(gpui::SharedString::from(format!("grip-{id}")))
                        .absolute()
                        .right(px(8.0))
                        .bottom(px(8.0))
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
    /// A removed tile on its way out: paper and title only (its content is already gone), shrinking
    /// and fading where it was.
    pub(crate) fn render_leaving(d: &TileDraw, title: gpui::SharedString, inverse: bool) -> AnyElement {
        let pal = Palette::for_tile(inverse);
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
