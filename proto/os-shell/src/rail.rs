//! The Gravity rail (gravity.rs has the model and the design notes): while Gravity is on and a window
//! has focus, the desktop surface draws a `RAIL_W` px rail on the right edge instead of the bento grid.
//! Pinned and promoted tiles are drawn whole at the top, each under a tag that says why (agent blue,
//! `↔ fix-timer`; a pin key and a "not relevant" key beside it); the active workspace's other tiles
//! collapse to 36 px strips (title and one value). A strip pressed opens in place until the next focus
//! change. The tiles glide to their rail rects and back (deskmotion.rs, TUCK).
//!
//! The reserve: an empty, click-through layer surface on the Background layer, anchored to the right
//! edge with an exclusive zone of `RAIL_W`, open while Gravity is on, so Hyprland tiles the windows
//! beside the rail. It removes itself when Gravity is turned off.
//!
//! When: the state loop sees the focused window change (apps.rs reads it on Hyprland's events) and
//! ranks once `DEBOUNCE` after the last change. Nothing polls; the rail is drawn only when the desktop
//! surface draws anyway.
use crate::desktop::{GAP, ROW_H, TOP};
use crate::gravity::{self, FocusCtx, Learn, Primary, Ranked, TileMeta, RAIL_W};
use crate::i18n::Sentence;
use crate::{i18n, style, Shell};
use gpui::{div, prelude::*, px, AnyElement, Context, Entity, MouseButton, Window};
use os_ui::icons::{icon, tip, tip_keys, Icon};
use std::path::PathBuf;
use std::time::Instant;

/// The rail's inner padding, the header's height, a promoted tile's tag row, the gaps.
const PAD: f32 = 16.0;
const HEAD_H: f32 = 22.0;
const TAG_H: f32 = 22.0;
pub(crate) const STRIP_H: f32 = 36.0;
const STRIP_GAP: f32 = 6.0;
/// Strips whole tiles leave room for.
const KEEP_STRIPS: usize = 5;
const BLOCK_GAP: f32 = 12.0;
/// One mono character at the strip value's size (Geist Mono: 0.6 em).
const VALUE_CHAR: f32 = 12.0 * 0.6;

#[derive(Clone, Copy, PartialEq)]
enum Reserve {
    Closed,
    Opening,
    Open,
}

pub(crate) struct Gravity {
    /// Whether it is on, the pins and the "not relevant" weights (~/.local/state/os/gravity.json).
    pub learn: Learn,
    path: PathBuf,
    /// The focused window last seen (address, title), and when its context is ranked (debounce).
    seen: Option<(String, String)>,
    due: Option<Instant>,
    /// The context of the focused window and the ranking around it (None: no window has focus).
    pub ctx: Option<FocusCtx>,
    pub ranked: Vec<Ranked>,
    /// A strip opened in place, until the next focus change.
    pub peek: Option<String>,
    reserve: Reserve,
}

impl Gravity {
    pub fn new() -> Self {
        let path = Learn::path();
        Self { learn: Learn::load(&path), path, seen: None, due: None, ctx: None, ranked: Vec::new(), peek: None, reserve: Reserve::Closed }
    }

    fn save(&self) {
        self.learn.save(&self.path);
    }

    pub fn wake_at(&self) -> Option<Instant> {
        self.due
    }
}

/// Where each item of the rail goes: its top, its height and whether it is drawn whole; `tag`: it has
/// a tag row above it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Slot {
    pub tag: bool,
    pub y: f32,
    pub h: f32,
    pub whole: bool,
}

/// Stacks the rail's items from `top` down to `bottom`. An item is (promoted, opened in place, its
/// rows): a promoted or opened one is drawn whole at up to two rows, one row when two do not fit, a
/// strip when neither does; the rest are strips. Whole tiles leave room for the first `KEEP_STRIPS`
/// strips, so the rail always shows what else is on the workspace. Items past the bottom are left out.
pub(crate) fn rail_slots(items: &[(bool, bool, u32)], top: f32, bottom: f32) -> Vec<Slot> {
    let mut out = Vec::new();
    let mut y = top;
    let strips = items.iter().filter(|(p, o, _)| !p && !o).count().min(KEEP_STRIPS);
    let whole_bottom = bottom - strips as f32 * (STRIP_H + STRIP_GAP);
    for &(promoted, open, rows) in items {
        let tag = promoted || open;
        let head = if tag { TAG_H } else { 0.0 };
        if tag {
            let tall = |r: u32| r as f32 * ROW_H + r.saturating_sub(1) as f32 * GAP;
            let fit = [rows.clamp(1, 2), 1].into_iter().map(tall).find(|h| y + head + h <= whole_bottom);
            if let Some(h) = fit {
                out.push(Slot { tag, y: y + head, h, whole: true });
                y += head + h + BLOCK_GAP;
                continue;
            }
        }
        if y + head + STRIP_H > bottom {
            break;
        }
        out.push(Slot { tag, y: y + head, h: STRIP_H, whole: false });
        y += head + STRIP_H + STRIP_GAP;
    }
    out
}

impl Shell {
    /// The rail is drawn instead of the bento: Gravity is on, a window has focus, and the desktop is not
    /// being edited or given a widget.
    pub(crate) fn gravity_active(&self) -> bool {
        self.gravity.learn.on && self.gravity.ctx.is_some() && !self.desk.edit && self.desk.placing.is_none() && self.desk.drag.is_none()
    }

    /// Super+G (`/gravity`): turns Gravity on or off. On, the focused window is ranked at once.
    pub(crate) fn toggle_gravity(&mut self) {
        let g = &mut self.gravity;
        g.learn.on = !g.learn.on;
        g.seen = None;
        g.due = g.learn.on.then(Instant::now);
        if !g.learn.on {
            g.ctx = None;
            g.ranked.clear();
            g.peek = None;
        }
        g.save();
        log::info!("[gravity] {}", if g.learn.on { "on" } else { "off" });
    }

    /// The state loop: the focused window changed (ranked `DEBOUNCE` later, once), or its rank is due.
    /// True when the rail changed.
    pub(crate) fn tick_gravity(&mut self) -> bool {
        if !self.gravity.learn.on {
            return false;
        }
        let focused = self.running.focused().filter(|_| !self.running.fullscreen());
        let key = focused.as_ref().map(|w| (w.address.clone(), w.title.clone()));
        let now = Instant::now();
        if key != self.gravity.seen {
            self.gravity.seen = key;
            self.gravity.due = Some(now + gravity::DEBOUNCE);
        }
        if self.gravity.due.is_some_and(|d| d > now) || self.gravity.due.is_none() {
            return false;
        }
        self.gravity.due = None;
        self.gravity.peek = None;
        let ws = self.ws.current().map(|d| d.name.clone());
        self.gravity.ctx = focused.map(|w| {
            let cwd = gravity::process_cwd(w.pid);
            FocusCtx::resolve(&w.class, &w.title, cwd.as_deref(), ws)
        });
        if let Some(c) = self.gravity.ctx.as_ref() {
            log::info!("[gravity] focus {} ({}): {}", c.class, c.title, c.label());
        }
        self.gravity_rerank();
        true
    }

    /// Ranks the tiles around the current context (a focus change, a pin, a dismissal, tiles added or
    /// removed). Pure and cheap: no file is read here.
    pub(crate) fn gravity_rerank(&mut self) {
        let Some(ctx) = self.gravity.ctx.as_ref() else {
            self.gravity.ranked.clear();
            return;
        };
        let shown: std::collections::HashSet<String> = self.ws_shown(&self.canvas.order).into_iter().collect();
        let now = crate::keep::now_secs();
        let tiles: Vec<TileMeta> = self
            .canvas
            .order
            .iter()
            .filter_map(|id| {
                let v = self.canvas.views.get(id).filter(|v| !v.deck)?;
                let wrote = (v.updated > 0).then(|| now.saturating_sub(v.updated));
                let fetched = self.sources.states.get(id).and_then(|s| s.last_ok).map(|t| t.elapsed().as_secs());
                let age = match (wrote, fetched) {
                    (Some(a), Some(b)) => Some(a.min(b)),
                    (a, b) => a.or(b),
                };
                let mut args: Vec<&serde_json::Value> = vec![&v.kit];
                args.extend(v.source.as_ref());
                Some(TileMeta {
                    id: id.clone(),
                    title: v.title.clone(),
                    args: TileMeta::args_of(&args),
                    data: TileMeta::data_of(self.source_data(id)),
                    ws: v.workspace.clone(),
                    age,
                    on_ws: shown.contains(id),
                })
            })
            .collect();
        self.gravity.ranked = gravity::rank(ctx, &tiles, &self.gravity.learn);
    }

    /// The tile set changed: forget what was learned about tiles that are gone, and rank again.
    pub(crate) fn gravity_tiles_changed(&mut self) {
        let views = &self.canvas.views;
        if self.gravity.learn.retain(|id| views.contains_key(id)) {
            self.gravity.save();
        }
        if self.gravity.ctx.is_some() {
            self.gravity_rerank();
        }
    }

    fn gravity_pin(&mut self, id: &str) {
        self.gravity.learn.toggle_pin(id);
        self.gravity.save();
        self.gravity_rerank();
    }

    /// "Not relevant": the tile weighs less next to this window class from now on.
    fn gravity_dismiss(&mut self, id: &str) {
        let Some(class) = self.gravity.ctx.as_ref().map(|c| c.class.clone()) else { return };
        self.gravity.learn.dismiss(&class, id);
        self.gravity.save();
        if self.gravity.peek.as_deref() == Some(id) {
            self.gravity.peek = None;
        }
        self.gravity_rerank();
    }

    fn gravity_peek(&mut self, id: &str) {
        self.gravity.peek = if self.gravity.peek.as_deref() == Some(id) { None } else { Some(id.to_string()) };
    }

    /// The state loop: the reserve surface is open while Gravity is on (layer-shell only; it removes
    /// itself when Gravity is turned off).
    pub(crate) fn sync_gravity(&mut self, cx: &mut Context<Self>) {
        let wanted = self.gravity.learn.on && self.dock_window.is_some();
        if wanted && self.gravity.reserve == Reserve::Closed {
            self.gravity.reserve = Reserve::Opening;
            let shell = cx.entity();
            cx.defer(move |cx| open_reserve(cx, shell));
        }
    }

    /// The rail, drawn on the desktop surface in place of the grid (desktop.rs `render_grid`).
    pub(crate) fn render_rail(&mut self, vw: f32, vh: f32, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let x0 = vw - RAIL_W;
        let (x, w) = (x0 + PAD, RAIL_W - 2.0 * PAD);
        let bottom = vh - crate::desktop::bottom_reserve();
        // The grid's crop marks belong to the bento: os-backdrop hides them (cols 0).
        self.backdrop.grid(crate::backdrop_client::Grid { x: 0.0, y: 0.0, dx: 0.0, dy: 0.0, cols: 0, top: crate::desktop::MARKS_TOP, edit: false });
        let ranked: Vec<Ranked> = self.gravity.ranked.iter().filter(|r| self.canvas.views.contains_key(&r.id)).cloned().collect();
        let peek = self.gravity.peek.clone();
        let items: Vec<(bool, bool, u32)> = ranked.iter().map(|r| (r.promoted, peek.as_deref() == Some(r.id.as_str()), self.canvas.size_of(&r.id).1)).collect();
        let slots = rail_slots(&items, TOP + HEAD_H + 10.0, bottom);
        let shown = &ranked[..slots.len()];
        let keep: Vec<&str> = shown.iter().map(|r| r.id.as_str()).collect();
        self.desk.motion.rail = true;
        self.desk.motion.rail_frame(&keep);
        self.desk.rects.clear();
        self.desk.view_h = vh;
        let scroll = self.desk.scroll;

        let mut out: Vec<AnyElement> = Vec::new();
        let mut on_top: Vec<AnyElement> = Vec::new();
        // The rail's edge: a hairline seam from the header down.
        out.push(div().absolute().left(px(x0)).top(px(TOP)).w(px(1.0)).h(px(bottom - TOP)).bg(style::edge()).into_any_element());
        out.push(self.rail_header(x, w, cx));
        for (r, s) in shown.iter().zip(slots.iter()) {
            let (cw, ch) = self.canvas.size_of(&r.id);
            if s.whole {
                let rows = ((s.h + GAP) / (ROW_H + GAP)).round() as u32;
                self.desk.layout.drawn.insert(r.id.clone(), (cw.clamp(2, 3), rows.min(ch.max(1)).max(1)));
            }
            let d = self.motion_place(&r.id, (x, s.y + scroll, w, s.h), None, (x, TOP));
            self.desk.rects.push((r.id.clone(), x, s.y, w, s.h));
            // Whole tiles paint over the strips, so one growing out of a strip passes over its neighbours.
            let layer = if s.whole { &mut on_top } else { &mut out };
            if s.tag {
                layer.push(self.rail_tag(r, peek.as_deref() == Some(r.id.as_str()), (d.x, d.y - TAG_H, d.w), d.opacity, cx));
            }
            if d.opacity <= 0.001 {
                continue;
            }
            let el = if s.whole { self.render_tile(&r.id, &d, cx) } else { self.rail_strip(&r.id, &d, cx) };
            let layer = if s.whole { &mut on_top } else { &mut out };
            layer.push(el);
        }
        out.extend(on_top);
        out
    }

    /// The rail's header: GRAVITY, what the focused window is about (agent blue: the ranking is the
    /// agent's reading of the work) and the key that turns it off.
    fn rail_header(&self, x: f32, w: f32, cx: &mut Context<Self>) -> AnyElement {
        let label = self.gravity.ctx.as_ref().map(|c| format!("↔ {}", c.label().sentence())).unwrap_or_default();
        div()
            .absolute()
            .left(px(x))
            .top(px(TOP))
            .w(px(w))
            .h(px(HEAD_H))
            .flex()
            .items_center()
            .gap(px(12.0))
            .font_family(style::mono())
            .text_size(px(style::size::LABEL))
            .child(div().flex_none().text_color(style::faint()).child(i18n::t("gravity_title")))
            .child(div().flex_1().min_w_0().truncate().text_color(style::agent_text()).child(label))
            .child(
                div()
                    .id("gravity-off")
                    .flex_none()
                    .size(px(20.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(style::RADIUS_KEY_SMALL))
                    .cursor_pointer()
                    .hover(|s| s.bg(style::key_hover()))
                    .tooltip(tip_keys(i18n::t("gravity_off"), "SUPER + G"))
                    .child(icon(Icon::PanelRight, 12.0, gpui::Hsla::from(style::muted())))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _e, _w, cx| {
                            this.toggle_gravity();
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    ),
            )
            .into_any_element()
    }

    /// The row above a promoted tile: why it is there (agent blue), or PINNED; its pin key, and for a
    /// reason the "not relevant" key; an opened strip's row has the key that folds it back.
    fn rail_tag(&self, r: &Ranked, opened: bool, (x, y, w): (f32, f32, f32), opacity: f32, cx: &mut Context<Self>) -> AnyElement {
        let label = match (&r.reason, r.pinned) {
            (_, true) => div().flex().items_center().gap(px(6.0)).text_color(style::muted()).child(icon(Icon::Pin, 10.0, gpui::Hsla::from(style::muted()))).child(i18n::t("pinned")),
            (Some(reason), false) => div().text_color(style::agent_text()).child(reason.tag()),
            (None, false) => div(),
        };
        let key = |name: String, glyph: Icon, hint: &'static str| {
            div()
                .id(gpui::SharedString::from(name))
                .flex_none()
                .size(px(18.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(style::RADIUS_KEY_SMALL))
                .cursor_pointer()
                .hover(|s| s.bg(style::key_hover()))
                .tooltip(tip(i18n::t(hint)))
                .child(icon(glyph, 11.0, gpui::Hsla::from(style::muted())))
        };
        let (id_pin, id_no, id_fold) = (r.id.clone(), r.id.clone(), r.id.clone());
        let pin = key(format!("rail-pin-{}", r.id), if r.pinned { Icon::PinOff } else { Icon::Pin }, if r.pinned { "gravity_unpin" } else { "gravity_pin" }).on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, _e, _w, cx| {
                this.gravity_pin(&id_pin);
                cx.stop_propagation();
                cx.notify();
            }),
        );
        let dismiss = (r.reason.is_some() && !r.pinned).then(|| {
            key(format!("rail-no-{}", r.id), Icon::Close, "gravity_dismiss").on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _e, _w, cx| {
                    this.gravity_dismiss(&id_no);
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
        });
        let fold = opened.then(|| {
            key(format!("rail-fold-{}", r.id), Icon::ChevronUp, "gravity_fold").on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _e, _w, cx| {
                    this.gravity_peek(&id_fold);
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
        });
        div()
            .absolute()
            .left(px(x))
            .top(px(y))
            .w(px(w))
            .h(px(TAG_H - 4.0))
            .flex()
            .items_center()
            .gap(px(4.0))
            .font_family(style::mono())
            .text_size(px(style::size::LABEL))
            .when(opacity < 1.0, |e| e.opacity(opacity.max(0.0)))
            .child(div().flex_1().min_w_0().truncate().child(label))
            .children(fold)
            .children(dismiss)
            .child(pin)
            .into_any_element()
    }

    /// A collapsed tile: its hue chip, its name and one value on a 36 px strip. Pressed, it opens in
    /// place; its pin key keeps it at the top.
    fn rail_strip(&self, id: &str, d: &crate::deskmotion::TileDraw, cx: &mut Context<Self>) -> AnyElement {
        let pal = crate::canvas::Palette::tile();
        let title = self.canvas.views.get(id).map(|v| v.title.sentence()).unwrap_or_default();
        let value = match gravity::strip_value(&self.bound_spec(id)) {
            Some(Primary::Text(t)) => t,
            Some(Primary::Open(n)) => i18n::tf("gravity_open", n),
            None => String::new(),
        };
        let value_w = value.chars().count() as f32 * VALUE_CHAR;
        let room = d.w - 2.0 * 14.0 - 8.0 - 10.0 * 3.0 - value_w.min(d.w * 0.5) - 18.0;
        let (id_open, id_pin) = (id.to_string(), id.to_string());
        div()
            .id(gpui::SharedString::from(format!("rail-strip-{id}")))
            .absolute()
            .left(px(d.x))
            .top(px(d.y))
            .w(px(d.w))
            .h(px(d.h))
            .rounded(px(style::RADIUS))
            .bg(pal.bg)
            .border_1()
            .border_color(pal.edge)
            .overflow_hidden()
            .when(d.opacity < 1.0, |e| e.opacity(d.opacity.max(0.0)))
            .px(px(14.0))
            .flex()
            .items_center()
            .gap(px(10.0))
            .cursor_pointer()
            .tooltip(tip(i18n::t("gravity_open_here")))
            .child(crate::tile::hue_chip(self.tile_hue(id), &pal))
            .child(crate::tile::header_name(&title, room.max(40.0), &pal))
            .child(
                div()
                    .flex_none()
                    .max_w(px(d.w * 0.5))
                    .truncate()
                    .font_family(style::mono())
                    .text_size(px(12.0))
                    .text_color(pal.fg)
                    .child(value),
            )
            .child(
                div()
                    .id(gpui::SharedString::from(format!("rail-strip-pin-{id}")))
                    .flex_none()
                    .size(px(18.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(style::RADIUS_KEY_SMALL))
                    .hover(|s| s.bg(style::key_hover()))
                    .tooltip(tip(i18n::t("gravity_pin")))
                    .child(icon(Icon::Pin, 11.0, gpui::Hsla::from(pal.faint)))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _e, _w, cx| {
                            this.gravity_pin(&id_pin);
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    ),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _e, _w, cx| {
                    this.gravity_peek(&id_open);
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .into_any_element()
    }
}

/// The reserve's view: draws nothing and takes no input; removes its surface once Gravity is off.
struct ReserveView {
    shell: Entity<Shell>,
}

impl Render for ReserveView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        window.set_input_region(Some(&[]));
        if !self.shell.read(cx).gravity.learn.on {
            self.shell.update(cx, |shell, _| shell.gravity.reserve = Reserve::Closed);
            window.remove_window();
        }
        div()
    }
}

fn open_reserve(cx: &mut gpui::App, shell: Entity<Shell>) {
    #[cfg(target_os = "linux")]
    {
        use gpui::layer_shell::{Anchor, KeyboardInteractivity, Layer, LayerShellOptions};
        use gpui::{point, size, Bounds, WindowBackgroundAppearance, WindowBounds, WindowKind, WindowOptions};
        let screen_h = cx.primary_display().map(|d| d.bounds().size.height).unwrap_or(px(1080.0));
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(point(px(0.0), px(0.0)), size(px(RAIL_W), screen_h)))),
            kind: WindowKind::LayerShell(LayerShellOptions {
                namespace: "os-gravity".into(),
                // Under the desktop surface, which draws the rail: this one only reserves the edge.
                layer: Layer::Background,
                anchor: Anchor::TOP | Anchor::BOTTOM | Anchor::RIGHT,
                exclusive_zone: Some(px(RAIL_W)),
                keyboard_interactivity: KeyboardInteractivity::None,
                ..Default::default()
            }),
            window_background: WindowBackgroundAppearance::Transparent,
            focus: false,
            ..Default::default()
        };
        let s = shell.clone();
        let opened = cx.open_window(options, move |_, cx| {
            cx.new(|cx| {
                cx.observe(&s, |_, _, cx| cx.notify()).detach();
                ReserveView { shell: s }
            })
        });
        shell.update(cx, |shell, _| {
            shell.gravity.reserve = match opened {
                Ok(_) => Reserve::Open,
                Err(e) => {
                    log::warn!("[gravity] no reserve surface: {e}");
                    Reserve::Closed
                }
            };
        });
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (cx, shell);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn promoted_tiles_stand_whole_and_the_rest_are_strips() {
        let two = 2.0 * ROW_H + GAP;
        let s = rail_slots(&[(true, false, 2), (true, false, 1), (false, false, 2), (false, false, 1)], 100.0, 1000.0);
        assert_eq!(s.len(), 4);
        assert_eq!(s[0], Slot { tag: true, y: 100.0 + TAG_H, h: two, whole: true });
        let y1 = 100.0 + TAG_H + two + BLOCK_GAP;
        assert_eq!(s[1], Slot { tag: true, y: y1 + TAG_H, h: ROW_H, whole: true });
        let y2 = y1 + TAG_H + ROW_H + BLOCK_GAP;
        assert_eq!(s[2], Slot { tag: false, y: y2, h: STRIP_H, whole: false });
        assert_eq!(s[3].y, y2 + STRIP_H + STRIP_GAP);
    }

    #[test]
    fn a_tall_tile_shrinks_then_folds_when_room_runs_out() {
        // Room for one row only: the two-row tile takes one.
        let s = rail_slots(&[(true, false, 2)], 0.0, TAG_H + ROW_H + 5.0);
        assert_eq!((s[0].h, s[0].whole), (ROW_H, true));
        // No room for a row: it is a strip (still under its tag).
        let s = rail_slots(&[(true, false, 1)], 0.0, TAG_H + STRIP_H + 1.0);
        assert_eq!(s[0], Slot { tag: true, y: TAG_H, h: STRIP_H, whole: false });
        // Strips stop at the bottom; an opened strip stands whole with its row.
        let s = rail_slots(&[(false, false, 1); 30], 0.0, 200.0);
        assert_eq!(s.len(), ((200.0 + STRIP_GAP) / (STRIP_H + STRIP_GAP)) as usize);
        let s = rail_slots(&[(false, true, 3)], 0.0, 1000.0);
        assert_eq!(s[0], Slot { tag: true, y: TAG_H, h: 2.0 * ROW_H + GAP, whole: true });
        // Whole tiles leave room for the strips under them: the fourth folds to a strip.
        let mut items = vec![(true, false, 1); 4];
        items.extend([(false, false, 1); 6]);
        let s = rail_slots(&items, 0.0, 4.0 * (TAG_H + ROW_H + BLOCK_GAP));
        assert_eq!(s.iter().filter(|x| x.whole).count(), 3, "{s:?}");
        assert_eq!((s[3].tag, s[3].whole), (true, false), "the fourth keeps its tag as a strip");
        assert!(s.iter().filter(|x| !x.tag).count() >= 3);
    }
}
