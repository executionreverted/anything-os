//! Focus view: a shared-element morph. The tile's own rect springs into a large centered panel
//! (OPEN) while the grid recedes under a 0.55 scrim; the tile and the panel crossfade over the first
//! fifth of the travel, the panel's header (index + title) stays visible throughout, and the rest of
//! its content, laid out at its final size, fades in from 60% of the travel. Closing fades the
//! content out first (SNAP) and lands the panel on the tile's **live** rect (CLOSE, no overshoot),
//! so a tile that moved while the view was open (reorder, arrange) is met where it is now.
//! Lean: the morph is drawn at 5 keys within 300 ms (open) and 4 within 260 ms (close), no shadow.
use crate::canvas::Palette;
use crate::desktop::{pixels, Desktop};
use crate::i18n::Upper;
use crate::{i18n, style, Shell};
use gpui::{div, prelude::*, px, AnyElement, Context, MouseButton, MouseDownEvent};
use os_ui::motion::{mix, ramp, Animated, Mode, Preset, RectSpring, Spring};

/// Scrim alpha at full presence (design §6.3).
const SCRIM: f32 = 0.55;
/// Panel padding when open; the tile's is 20.
const PAD: f32 = 28.0;
const TILE_PAD: f32 = 20.0;

pub struct Expanded {
    pub id: String,
    /// The panel's rect on screen.
    rect: RectSpring,
    /// 0 → 1 open, back to 0 closed: drives the scrim, the recede and the crossfade.
    presence: Spring,
    /// Opacity of everything below the header.
    content: Spring,
    /// The open panel's size (its content is laid out at this size, also while closing).
    size: (f32, f32),
    pub closing: bool,
}

impl Expanded {
    pub(crate) fn step(&mut self, dt: f32, m: Mode) -> bool {
        let fades = m.reduce && m.lean;
        self.rect.step(dt, m.reduce) | self.presence.step(dt, fades) | self.content.step(dt, fades)
    }

    pub(crate) fn settle(&mut self) {
        self.rect.settle();
        self.presence.settle();
        self.content.settle();
    }

    /// Closed and faded out.
    pub(crate) fn done(&self) -> bool {
        self.closing && self.presence.at_rest()
    }

    pub(crate) fn presence(&self) -> f32 {
        self.presence.get().clamp(0.0, 1.0)
    }

    /// The panel's own opacity: it crossfades with the tile over the first fifth of the travel when
    /// opening (they overlap there), and only over the last tenth when closing, once the panel is
    /// almost on the tile, so no double image shows.
    pub(crate) fn panel_alpha(&self) -> f32 {
        ramp(self.presence.get(), 0.0, if self.closing { 0.1 } else { 0.22 })
    }

    fn close(&mut self) {
        if self.closing {
            return;
        }
        self.closing = true;
        self.presence.to_with(0.0, Preset::Close);
        self.content.to_with(0.0, Preset::Snap);
    }
}

impl Desktop {
    /// Opens a tile in the detail view, morphing from where it is drawn right now.
    /// Callers check `Shell::can_expand` first (use `Shell::open_tile`).
    pub(crate) fn open_tile(&mut self, id: &str) {
        let Some(m) = self.motion.tiles.get(id) else { return };
        let (x, y, w, h) = m.rect.rect();
        let mut presence = Spring::ratio(Preset::Open, 0.0);
        presence.to(1.0);
        let mut content = Spring::ratio(Preset::Snap, 0.0);
        content.to_after(1.0, 0.08);
        self.expanded = Some(Expanded {
            id: id.to_string(),
            rect: RectSpring::at(Preset::Open, (x, y - self.scroll, w, h), style::RADIUS),
            presence,
            content,
            size: (w, h),
            closing: false,
        });
        self.motion.begin(Preset::Open, 5, 0.30);
        self.moving = true;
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
            ex.close();
            self.desk.motion.begin(Preset::Close, 4, 0.26);
            self.desk.moving = true;
        }
    }

    pub(crate) fn render_expanded(&mut self, vw: f32, vh: f32, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(id) = self.desk.expanded.as_ref().map(|e| e.id.clone()) else { return Vec::new() };
        let Some(view) = self.canvas.views.get(&id) else {
            self.desk.expanded = None;
            return Vec::new();
        };
        // The focus view shows `detail` when the tile has one, else the full (unclamped) spec.
        let spec = if view.native { None } else { Some(self.bound_detail(&id).unwrap_or_else(|| self.bound_spec(&id))) };
        let scroll = self.desk.scroll;
        let tile = self.desk.motion.tiles.get(&id).map(|m| (m.rect.rect(), m.rect.target_rect()));
        let ex = self.desk.expanded.as_mut().expect("checked above");
        if ex.closing {
            // Land on the tile where it is now (it may have moved while the view was open).
            if let Some(((x, y, w, h), _)) = tile {
                ex.rect.to_rect((x, y - scroll, w, h), style::RADIUS, Preset::Close);
            }
        } else {
            // Sized to its content: width follows the tile (1.8x, clamped), height the estimated content.
            let tile_w = tile.map_or(ex.size.0, |(_, t)| t.2);
            let tw = (tile_w * 1.8).clamp(440.0_f32.min(vw - 80.0), (vw - 160.0).clamp(440.0, 980.0));
            let content_h = spec.as_ref().map_or(320.0, |s| crate::canvas::estimate(s, tw - PAD * 2.0, false).h);
            // Header row 32, divider 1, two 20 px gaps, padding 2x28, a little slack.
            let max_h = (vh - 56.0 - 150.0).max(240.0);
            let th = (content_h + 32.0 + 1.0 + 40.0 + PAD * 2.0 + 28.0).clamp(200.0, max_h);
            let (tx, ty) = ((vw - tw) / 2.0, 56.0 + ((max_h - th) / 2.0).max(0.0));
            if ex.rect.target_rect() != (tx, ty, tw, th) {
                ex.rect.to_rect((tx, ty, tw, th), style::RADIUS_PANEL, Preset::Open);
            }
            ex.size = (tw, th);
        }
        let (x, y, w, h) = ex.rect.rect();
        let radius = ex.rect.radius();
        let presence = ex.presence();
        let alpha = ex.panel_alpha();
        let content_alpha = ex.content.get().clamp(0.0, 1.0);
        let (iw, ih) = (ex.size.0 - PAD * 2.0, ex.size.1 - PAD * 2.0);
        // The shared header travels from the tile's padding to the panel's.
        let pad = mix(TILE_PAD, PAD, ramp(presence, 0.0, 1.0));
        let lean = self.desk.motion.mode.lean;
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
            .bg(gpui::hsla(0.0, 0.0, 0.0, SCRIM * presence))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _e, _w, cx| {
                    this.close_tile();
                    cx.notify();
                }),
            )
            .into_any_element();

        self.desk.body.set((iw, (ih - 84.0).min(320.0)));
        let pal = Palette::for_tile(view.inverse);
        let inverse = view.inverse;
        let content = match &spec {
            None => self.render_native(&id, iw, &pal),
            Some(s) => self.render_el(s, &format!("x-{id}"), false, &pal, cx),
        };
        let keys = div()
            .flex()
            .gap(px(8.0))
            .opacity(content_alpha)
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
            ));
        // Laid out at the open size and clipped by the panel while it morphs.
        let inner = div()
            .absolute()
            .left(px(pad))
            .top(px(pad))
            .w(px(iw))
            .h(px(ih))
            .flex()
            .flex_col()
            .gap(px(20.0))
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
                    .child(keys),
            )
            .child(div().h(px(1.0)).w_full().bg(pal.rule).opacity(content_alpha))
            .child(div().id("expanded-scroll").flex_1().min_h_0().overflow_y_scroll().opacity(content_alpha).child(content));
        let panel = div()
            .id("expanded-panel")
            .absolute()
            .left(px(x))
            .top(px(y))
            .w(px(w))
            .h(px(h))
            .rounded(px(radius))
            .bg(pal.bg)
            .border_1()
            // Inverse: a slightly darker rim reads as the edge of a light machined plate.
            .border_color(if inverse { gpui::rgb(0xd2d2d2) } else { gpui::rgb(0x3a3a3a) })
            .overflow_hidden()
            .when(alpha < 1.0, |d| d.opacity(alpha))
            // Depth on Full only (design §5.2); Lean draws no shadows.
            .when(!lean, |d| {
                d.shadow(vec![gpui::BoxShadow {
                    color: gpui::hsla(0.0, 0.0, 0.0, 0.6 * presence),
                    offset: gpui::point(px(0.0), px(24.0)),
                    blur_radius: px(64.0),
                    spread_radius: px(0.0),
                    inset: false,
                }])
            })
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
            .child(inner)
            .into_any_element();
        vec![backdrop, panel]
    }
}
