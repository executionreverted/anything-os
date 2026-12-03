//! Focus view: the backdrop dims and a tile morphs from its grid rect to a large centered panel with
//! the full (unclamped, scrollable) content and ASK / REFRESH / CLOSE keys.
use crate::canvas::Palette;
use crate::desktop::{pixels, Desktop};
use crate::i18n::Upper;
use crate::{i18n, style, Shell};
use gpui::{div, prelude::*, px, AnyElement, Context, MouseButton, MouseDownEvent};

pub struct Expanded {
    pub id: String,
    pub(crate) from: (f32, f32, f32, f32),
    pub(crate) t: f32,
    pub closing: bool,
}

impl Desktop {
    /// Opens a tile in the detail view, morphing from where it currently is on the grid.
    /// Callers check `Shell::can_expand` first (use `Shell::open_tile`).
    fn open_tile(&mut self, id: &str) {
        let Some(a) = self.anims.get(id) else { return };
        let from = (a.x, a.y - self.scroll, a.w, a.h);
        self.expanded = Some(Expanded { id: id.to_string(), from, t: 0.0, closing: false });
    }
}

impl Shell {
    /// A tile opens into the focus view only when there is more to see: it has a `detail` spec, or
    /// its content is clipped in the tile (estimated). Native tiles show everything already, and
    /// visuals that fit the tile (charts, gauges, displays, images) never count as clipped.
    pub(crate) fn can_expand(&self, id: &str) -> bool {
        let Some(v) = self.canvas.views.get(id) else { return false };
        if v.detail.is_some() {
            return true;
        }
        if v.native {
            return false;
        }
        let Some(r) = self.desk.rects.iter().find(|r| r.0 == id) else { return false };
        // Body box as in render_tile: padding 20, header 14, footer 14, two 12 px gaps.
        let (bw, bh) = (r.3 - 40.0, r.4 - 40.0 - 14.0 - 14.0 - 24.0);
        crate::canvas::estimate(&self.bound_spec(id), bw, true).clipped(bh)
    }

    /// Opens a tile's focus view if it has one (see `can_expand`); otherwise does nothing.
    pub(crate) fn open_tile(&mut self, id: &str) -> bool {
        if !self.can_expand(id) {
            return false;
        }
        self.desk.open_tile(id);
        true
    }

    /// Starts closing the focus view, if one is open.
    pub(crate) fn close_tile(&mut self) {
        if let Some(ex) = self.desk.expanded.as_mut() {
            ex.closing = true;
        }
    }

    pub(crate) fn render_expanded(&mut self, vw: f32, vh: f32, k: f32, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(ex) = self.desk.expanded.as_mut() else { return Vec::new() };
        let target = if ex.closing { 0.0 } else { 1.0 };
        ex.t += (target - ex.t) * (k * 1.2).min(1.0);
        if (target - ex.t).abs() > 0.01 {
            self.desk.busy = true;
        }
        if ex.closing && ex.t < 0.02 {
            self.desk.expanded = None;
            return Vec::new();
        }
        let (id, from, t) = (ex.id.clone(), ex.from, ex.t);
        let Some(view) = self.canvas.views.get(&id) else {
            self.desk.expanded = None;
            return Vec::new();
        };
        let e = 1.0 - (1.0 - t).powi(3); // ease-out cubic
        // The focus view shows `detail` when the tile has one, else the full (unclamped) spec.
        let spec = if view.native { None } else { Some(self.bound_detail(&id).unwrap_or_else(|| self.bound_spec(&id))) };
        // Sized to its content: width follows the tile (1.8x, clamped), height the estimated content.
        let tw = (from.2 * 1.8).clamp(440.0_f32.min(vw - 80.0), (vw - 160.0).clamp(440.0, 980.0));
        let content_h = spec.as_ref().map_or(320.0, |s| crate::canvas::estimate(s, tw - 56.0, false).h);
        // Header row 32, divider 1, two 20 px gaps, padding 2x28, a little slack.
        let max_h = (vh - 56.0 - 150.0).max(240.0);
        let th = (content_h + 32.0 + 1.0 + 40.0 + 56.0 + 28.0).clamp(200.0, max_h);
        let (tx, ty) = ((vw - tw) / 2.0, 56.0 + ((max_h - th) / 2.0).max(0.0));
        let lerp = |a: f32, b: f32| a + (b - a) * e;
        let (x, y, w, h) = (lerp(from.0, tx), lerp(from.1, ty), lerp(from.2, tw), lerp(from.3, th));
        let title = view.title.clone();
        let index = self.canvas.order.iter().position(|o| *o == id).map(|i| i + 1).unwrap_or(0);

        // `lit`: the key's dot is lit (the primary key), otherwise muted.
        let key = |label: &'static str, lit: bool| {
            div()
                .px(px(12.0))
                .py(px(6.0))
                .rounded(px(10.0))
                .bg(style::key())
                .border_1()
                .border_color(style::edge())
                .cursor_pointer()
                .hover(|s| s.bg(style::key_hover()).border_color(style::faint()))
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(div().size(px(6.0)).rounded_full().bg(if lit { style::text() } else { style::muted() }))
                .child(div().font_family(style::mono()).text_size(px(11.0)).text_color(style::text()).child(label))
        };
        let (id_ask, title_ask) = (id.clone(), title.clone());
        let (id_ref, title_ref) = (id.clone(), title.clone());
        let id_menu_x = id.clone();

        let backdrop = div()
            .id("expanded-backdrop")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .bg(gpui::hsla(0.0, 0.0, 0.0, 0.72 * e))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _e, _w, cx| {
                    this.close_tile();
                    cx.notify();
                }),
            )
            .into_any_element();

        self.desk.body.set((w - 56.0, (h - 140.0).min(320.0)));
        let pal = Palette::for_tile(view.inverse);
        let inverse = view.inverse;
        let content = match &spec {
            None => self.render_native(&id, w - 56.0, &pal),
            Some(s) => self.render_el(s, &format!("x-{id}"), false, &pal, cx),
        };
        let panel = div()
            .id("expanded-panel")
            .absolute()
            .left(px(x))
            .top(px(y))
            .w(px(w))
            .h(px(h))
            .flex()
            .flex_col()
            .gap(px(20.0))
            .p(px(28.0))
            .rounded(px(20.0))
            .bg(pal.bg)
            .border_1()
            // Inverse: a slightly darker rim reads as the edge of a light machined plate.
            .border_color(if inverse { gpui::rgb(0xd2d2d2) } else { gpui::rgb(0x3a3a3a) })
            .overflow_hidden()
            .shadow(vec![gpui::BoxShadow {
                color: gpui::hsla(0.0, 0.0, 0.0, 0.8 * e),
                offset: gpui::point(px(0.0), px(30.0)),
                blur_radius: px(80.0),
                spread_radius: px(0.0),
                inset: false,
            }])
            // Clicks inside the panel must not reach the backdrop.
            .on_mouse_down(MouseButton::Left, cx.listener(|_this, _e, _w, cx| cx.stop_propagation()))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, e: &MouseDownEvent, _w, cx| {
                    this.tile_menu(&id_menu_x, pixels(e.position.x), pixels(e.position.y));
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            // Lit top edge (white on the light plate too, where it reads as a polished chamfer).
            .child(div().absolute().top_0().left(px(20.0)).right(px(20.0)).h(px(1.0)).bg(if inverse { gpui::rgb(0xffffff) } else { style::bevel() }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(12.0))
                            .child(div().font_family(style::mono()).text_size(px(12.0)).text_color(pal.faint).child(format!("{index:02}")))
                            .child(div().font_family(style::mono()).text_size(px(12.0)).text_color(pal.fg).child(title.upper())),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(px(8.0))
                            .child(key(i18n::t("ask"), true).id("x-ask").active(|s| s.bg(style::faint())).on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _e, _w, cx| {
                                    this.open_input();
                                    let prefill = format!("[{title_ask} · {id_ask}] ");
                                    this.with_input(cx, move |input, window, cx| input.set_text(prefill, window, cx));
                                    cx.stop_propagation();
                                    cx.notify();
                                }),
                            ))
                            .child(key(i18n::t("refresh"), false).id("x-refresh").active(|s| s.bg(style::faint())).on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _e, _w, cx| {
                                    // Data-bound tiles refetch on their own; only plain tiles need the agent.
                                    if !this.sources.refresh_now(&id_ref) {
                                        this.user_prompt(format!("Refresh the '{title_ref}' tile (id: {id_ref}) with up-to-date data."));
                                    }
                                    cx.stop_propagation();
                                    cx.notify();
                                }),
                            ))
                            .child(key(i18n::t("close"), false).id("x-close").active(|s| s.bg(style::faint())).on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _e, _w, cx| {
                                    this.close_tile();
                                    cx.stop_propagation();
                                    cx.notify();
                                }),
                            )),
                    ),
            )
            .child(div().h(px(1.0)).w_full().bg(pal.rule))
            .child(div().id("expanded-scroll").flex_1().min_h_0().overflow_y_scroll().child(content))
            .into_any_element();
        vec![backdrop, panel]
    }
}
