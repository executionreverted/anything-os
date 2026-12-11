//! The dock's size: one scale, settings.json `dock_scale` (os_ui look.rs: 0.75 to 1.5 in steps of
//! 0.05, default 1.0), set in Settings > Appearance or on the dock itself. Holding Alt with the pointer
//! on the closed dock shows two small handles at its top corners; dragging one outwards or up grows
//! the dock, inwards or down shrinks it, live, on the scale's steps; letting go saves it, a
//! double-click puts it back to 1.0. Releasing Alt hides the handles (a drag in progress finishes).
//!
//! The scale sizes the closed dock (keys, gaps, glyphs, radii, the orb and its rim keys) and so the
//! column the panels stand on (dock.rs `column`). The band the dock reserves at the bottom of the screen
//! (`zone`: 112 px at 1.0, the layer surface's exclusive zone, which windows tile above) and the dock
//! surface's height (`surface_h`: 760 px at 1.0) follow it, so every panel keeps the same room above the
//! dock at every size. A screen too short for the taller surface caps the scale (`cap`).
//!
//! Alt reaches the shell from Hyprland's raw key event (binds.lua: `os-ctl dock alt down|up`, which
//! never takes the key from the focused app; a layer surface without the keyboard hears no
//! modifiers), and from the dock surface's own modifiers while it has the keyboard (the single dev
//! window has no other source).
use os_ui::look::{dock_scale_snap, DOCK_SCALE, DOCK_SCALE_DEFAULT};
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::{Duration, Instant};

/// The band the dock reserves at its default size, and the dock surface's height then.
pub(crate) const ZONE_DEFAULT: f32 = 112.0;
pub(crate) const SURFACE_DEFAULT: f32 = 760.0;
/// The band reaches this far above the closed dock's bottom edge, less than the 24 px margin under it
/// (the dock's top 4 px stand over the windows' area, as they always did).
const ZONE_OVER_DOCK: i32 = 20;
/// The air under the dock, down to the screen's bottom edge (the Island's base, dock.rs).
pub(crate) const DOCK_MARGIN: f32 = 24.0;
/// A handle's side.
pub(crate) const HANDLE: f32 = 22.0;
/// Alt held longer than this without word from the compositor is taken as a lost release.
const ALT_STALE: Duration = Duration::from_secs(30);

/// The closed dock at one scale, whole pixels (values at 1.0 in brackets).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Dims {
    /// The scale in percent.
    pub pct: u8,
    /// An app key's face (52), its plinth (3), the gap between keys (12) and the key's corners (12).
    pub key: f32,
    pub plinth: f32,
    pub gap: f32,
    pub key_r: f32,
    /// A glyph's dot and its pitch (3 on 5).
    pub dot: f32,
    pub pitch: f32,
    /// A key's window lights (4) and their inset (6, 7 apart).
    pub led: f32,
    pub led_at: f32,
    /// The orb (76) and the closed dock's height (92), its padding at each end (16), its corners (24).
    pub orb: f32,
    pub closed_h: f32,
    pub pad: f32,
    pub r: f32,
    /// The rim keys set into the orb (20).
    pub rim_key: f32,
}

/// `v` at `pct` percent, rounded to whole pixels (integer maths: hyprland.lua does the same sums).
fn at(v: i32, pct: u8) -> f32 {
    ((v * i32::from(pct) + 50) / 100) as f32
}

impl Dims {
    pub(crate) fn new(pct: u8) -> Self {
        let pct = dock_scale_snap(f64::from(pct));
        let orb = at(76, pct);
        Self {
            pct,
            key: at(52, pct),
            plinth: at(3, pct).max(2.0),
            gap: at(12, pct),
            key_r: at(12, pct),
            dot: at(3, pct).max(2.0),
            pitch: at(5, pct).max(4.0),
            led: at(4, pct).max(3.0),
            led_at: at(6, pct),
            orb,
            closed_h: orb + at(16, pct),
            pad: at(16, pct),
            r: at(24, pct),
            rim_key: at(20, pct),
        }
    }

    pub(crate) fn scale(&self) -> f32 {
        f32::from(self.pct) / 100.0
    }

    /// The orb's well: the orb and its rim.
    pub(crate) fn well(&self) -> f32 {
        self.orb + 6.0
    }

    /// The closed dock's width with `slots` key places (the orb in the middle).
    pub(crate) fn closed_w(&self, slots: usize) -> f32 {
        let slots = slots as f32;
        slots * self.key + slots * self.gap + self.well() + 2.0 * self.pad
    }

    /// A key glyph's side: seven dots on the pitch.
    pub(crate) fn icon_side(&self) -> f32 {
        self.dot + 6.0 * self.pitch
    }
}

/// The band the dock reserves at the bottom of the screen at `pct`: windows tile above it.
pub(crate) fn zone(pct: u8) -> f32 {
    Dims::new(pct).closed_h + ZONE_OVER_DOCK as f32
}

/// How far the closed dock's top stands over its band (the same at every scale): a panel standing on
/// it starts this much higher (room.rs).
pub(crate) fn rise() -> f32 {
    DOCK_MARGIN - ZONE_OVER_DOCK as f32
}

/// How much taller the band is than at the default size (negative when smaller).
pub(crate) fn band_extra(pct: u8) -> f32 {
    zone(pct) - ZONE_DEFAULT
}

/// The dock surface's height at `pct`: the room above the band stays what it is at 1.0.
pub(crate) fn surface_h(pct: u8) -> f32 {
    SURFACE_DEFAULT + band_extra(pct)
}

/// The largest scale a screen `screen_h` tall has room for (the dock surface must fit on it); never
/// below the default, which a short screen already had.
pub(crate) fn cap(screen_h: f32) -> u8 {
    if screen_h <= 0.0 {
        return DOCK_SCALE.1;
    }
    let mut best = DOCK_SCALE_DEFAULT;
    let mut pct = DOCK_SCALE_DEFAULT;
    while pct <= DOCK_SCALE.1 {
        if surface_h(pct) <= screen_h {
            best = pct;
        }
        pct += os_ui::look::DOCK_SCALE_STEP;
    }
    best
}

/// The scale the dock is drawn at: the setting, held to what the screen has room for.
pub(crate) fn effective(setting: u8, screen_h: f32) -> u8 {
    dock_scale_snap(f64::from(setting)).min(cap(screen_h))
}

/// The scale the band and the surface are at now (set by the dock each frame), for the parts that
/// keep clear of the dock without drawing it (the desktop grid, menus, the catalog's drop).
static SHOWN: AtomicU8 = AtomicU8::new(DOCK_SCALE_DEFAULT);

pub(crate) fn set_shown(pct: u8) {
    SHOWN.store(pct, Ordering::Relaxed);
}

pub(crate) fn shown() -> u8 {
    SHOWN.load(Ordering::Relaxed)
}

/// The band the dock reserves now.
pub(crate) fn zone_now() -> f32 {
    zone(shown())
}

/// Which top corner a handle sits on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Side {
    Left,
    Right,
}

/// The scale a handle dragged by (`dx`, `dy`) from where it was pressed asks for, from the scale `from`
/// at the press, in percent (not yet on a step). Per unit of scale the corner moves out by half the
/// closed dock's growth and up by the dock's height growth (its bottom stays put): the pointer's
/// motion is projected on that path, so the corner follows the pointer whichever way it goes.
pub(crate) fn drag_pct(from: u8, side: Side, dx: f32, dy: f32, slots: usize) -> f32 {
    let (lo, hi) = (Dims::new(DOCK_SCALE.0), Dims::new(DOCK_SCALE.1));
    // The corner's path per unit of scale (whole-pixel rounding aside, the sizes grow linearly).
    let span = (hi.scale() - lo.scale()).max(0.01);
    let out = (hi.closed_w(slots) - lo.closed_w(slots)) / 2.0 / span;
    let up = (hi.closed_h - lo.closed_h) / span;
    let along = match side {
        Side::Right => dx,
        Side::Left => -dx,
    } * out
        - dy * up;
    f32::from(from) + 100.0 * along / (out * out + up * up)
}

/// A handle being dragged.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Drag {
    pub side: Side,
    /// The scale at the press and where the pointer pressed (dock surface coordinates).
    pub from: u8,
    pub at: (f32, f32),
    /// The scale the dock shows now, on a step.
    pub now: u8,
}

/// The handles: whether Alt is held, the pointer on a handle, a drag.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Resize {
    /// Alt went down (and is not up yet) at this moment.
    alt: Option<Instant>,
    /// The pointer is over a handle (it sits half outside the dock).
    pub hover: bool,
    pub drag: Option<Drag>,
}

impl Resize {
    /// Alt went down or up (Hyprland's key event, or the surface's own modifiers). A press while
    /// already held keeps its moment.
    pub(crate) fn alt(&mut self, down: bool, now: Instant) {
        if !down {
            self.alt = None;
        } else if !self.held(now) {
            self.alt = Some(now);
        }
    }

    pub(crate) fn held(&self, now: Instant) -> bool {
        self.alt.is_some_and(|at| now.saturating_duration_since(at) < ALT_STALE)
    }

    /// Whether the handles show: during a drag always; otherwise while Alt is held with the pointer on
    /// the closed dock or a handle. Only the closed dock has them (the open input is the column's).
    pub(crate) fn shown(&self, closed: bool, dock_hover: bool, now: Instant) -> bool {
        self.drag.is_some() || (closed && self.held(now) && (dock_hover || self.hover))
    }

    /// When a held Alt goes stale (a frame then, to hide the handles).
    pub(crate) fn wake(&self) -> Option<Instant> {
        self.alt.map(|at| at + ALT_STALE)
    }

    /// A press on a handle: a drag from the scale `from` starts.
    pub(crate) fn press(&mut self, side: Side, from: u8, at: (f32, f32)) {
        self.drag = Some(Drag { side, from, at, now: from });
    }

    /// The pointer moved to (`x`, `y`) during a drag: the dock's scale on its step, up to `max`. Some
    /// when it changed.
    pub(crate) fn moved(&mut self, x: f32, y: f32, slots: usize, max: u8) -> Option<u8> {
        let d = self.drag.as_mut()?;
        let raw = drag_pct(d.from, d.side, x - d.at.0, y - d.at.1, slots);
        let pct = dock_scale_snap(f64::from(raw)).min(max.max(DOCK_SCALE.0));
        (pct != d.now).then(|| {
            d.now = pct;
            pct
        })
    }

    /// The button went up: the drag ends; Some(scale) to save when it moved off the scale it started at.
    pub(crate) fn release(&mut self) -> Option<u8> {
        let d = self.drag.take()?;
        (d.now != d.from).then_some(d.now)
    }

    /// The scale the dock shows: a drag's, else `setting`.
    pub(crate) fn pct(&self, setting: u8) -> u8 {
        self.drag.map_or(setting, |d| d.now)
    }
}

/// Saves the dock scale in settings.json and has the look read it again (os-settings' row follows the file).
pub(crate) fn save(pct: u8) {
    let factor = os_ui::look::dock_scale_factor(pct);
    if let Err(e) = crate::onboard::set_setting(os_ui::look::DOCK_SCALE_KEY, serde_json::json!(factor)) {
        log::warn!("[dock] could not save the dock scale: {e}");
    }
    os_ui::look::invalidate();
}

impl crate::Shell {
    /// Alt went down or up (`/dock alt down|up` from binds.lua, or the dock surface's modifiers).
    pub(crate) fn dock_alt(&mut self, down: bool) {
        self.desk.dock_resize.alt(down, Instant::now());
    }

    /// The handles at the closed dock's top corners while they show (`Resize::shown`): small round keys
    /// set astride the rounded corners, a diagonal arrow on each. They take the pointer while drawn; a
    /// drag follows the pointer anywhere on the surface until the button is let go.
    pub(crate) fn render_resize_handles(&mut self, dock: &crate::island::Placed, closed: bool, cx: &mut gpui::Context<Self>) -> Vec<gpui::AnyElement> {
        use gpui::{canvas, div, prelude::*, px, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent};
        use os_ui::icons::{icon, Icon};
        use os_ui::style;
        let now = Instant::now();
        let resize = self.desk.dock_resize;
        if !resize.shown(closed, self.desk.dock_hover, now) {
            self.desk.dock_resize.hover = false;
            return Vec::new();
        }
        // On the corner's arc: the rounded corner's midpoint lies 0.29 r in from the sharp vertex.
        let inset = dock.r * (1.0 - std::f32::consts::FRAC_1_SQRT_2);
        let y = dock.y + inset - HANDLE / 2.0;
        let dragging = resize.drag.map(|d| d.side);
        let mut out = Vec::new();
        for side in [Side::Left, Side::Right] {
            let x = match side {
                Side::Left => dock.x + inset,
                Side::Right => dock.x + dock.w - inset,
            } - HANDLE / 2.0;
            self.desk.hit.push((x, y, HANDLE, HANDLE));
            let lit = dragging == Some(side);
            // maximize-2 points up-right and down-left: the right corner's way; turned a quarter for the left.
            let mut arrow = icon(Icon::Maximize, 12.0, if lit { style::text() } else { style::muted() });
            if side == Side::Left {
                arrow = arrow.with_transformation(gpui::Transformation::rotate(gpui::radians(std::f32::consts::FRAC_PI_2)));
            }
            out.push(
                div()
                    .id(("dock-resize", side as usize))
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .size(px(HANDLE))
                    .rounded_full()
                    .bg(if lit { style::key_hover() } else { style::key() })
                    .border_1()
                    .border_color(if lit { style::edge_lit() } else { style::edge() })
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor(match side {
                        Side::Left => gpui::CursorStyle::ResizeUpLeftDownRight,
                        Side::Right => gpui::CursorStyle::ResizeUpRightDownLeft,
                    })
                    .hover(|s| s.bg(style::key_hover()).border_color(style::edge_lit()))
                    .tooltip(os_ui::icons::tip(crate::i18n::t("dock_resize_tip").to_string()))
                    .child(arrow)
                    .on_hover(cx.listener(|this, hovered: &bool, _w, cx| {
                        this.desk.dock_resize.hover = *hovered;
                        cx.notify();
                    }))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, e: &MouseDownEvent, _w, cx| {
                            if e.click_count >= 2 {
                                // A double-click puts the default size back.
                                this.desk.dock_resize.drag = None;
                                if os_ui::look::look().dock_scale != DOCK_SCALE_DEFAULT {
                                    save(DOCK_SCALE_DEFAULT);
                                }
                            } else {
                                let at = (crate::desktop::pixels(e.position.x), crate::desktop::pixels(e.position.y));
                                this.desk.dock_resize.press(side, shown(), at);
                            }
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    )
                    .into_any_element(),
            );
        }
        // The drag follows the pointer past the handle (the surface keeps it while the button is down).
        if resize.drag.is_some() {
            let shell = cx.entity().downgrade();
            let screen_h = self.desk.view_h;
            out.push(
                canvas(
                    |_, _, _| {},
                    move |_, _, window, _| {
                        let s = shell.clone();
                        window.on_mouse_event(move |e: &MouseMoveEvent, phase, _w, cx| {
                            if phase != gpui::DispatchPhase::Bubble {
                                return;
                            }
                            let (x, y) = (crate::desktop::pixels(e.position.x), crate::desktop::pixels(e.position.y));
                            let _ = s.update(cx, |this, cx| {
                                if this.desk.dock_resize.moved(x, y, crate::dock::key_slots(), cap(screen_h)).is_some() {
                                    cx.notify();
                                }
                            });
                        });
                        let s = shell.clone();
                        window.on_mouse_event(move |e: &MouseUpEvent, phase, _w, cx| {
                            if phase != gpui::DispatchPhase::Bubble || e.button != MouseButton::Left {
                                return;
                            }
                            let _ = s.update(cx, |this, cx| {
                                if let Some(pct) = this.desk.dock_resize.release() {
                                    save(pct);
                                }
                                cx.notify();
                            });
                        });
                    },
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .into_any_element(),
            );
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_size_is_the_dock_as_it_was() {
        let d = Dims::new(100);
        assert_eq!((d.key, d.plinth, d.gap, d.key_r, d.dot, d.pitch, d.led), (52.0, 3.0, 12.0, 12.0, 3.0, 5.0, 4.0));
        assert_eq!((d.orb, d.closed_h, d.pad, d.r, d.rim_key), (76.0, 92.0, 16.0, 24.0, 20.0));
        assert_eq!(d.icon_side(), 33.0);
        // dock.rs's closed width before the scale: slots * 52 + slots * 12 + 76 + 6 + 32.
        assert_eq!(d.closed_w(8), 8.0 * 52.0 + 8.0 * 12.0 + 76.0 + 6.0 + 32.0);
        assert_eq!(zone(100), ZONE_DEFAULT);
        assert_eq!(surface_h(100), SURFACE_DEFAULT);
    }

    #[test]
    fn sizes_follow_the_scale_in_whole_pixels() {
        for (pct, key, orb, closed_h, zone_px) in [(75, 39.0, 57.0, 69.0, 89.0), (125, 65.0, 95.0, 115.0, 135.0), (150, 78.0, 114.0, 138.0, 158.0)] {
            let d = Dims::new(pct);
            assert_eq!((d.key, d.orb, d.closed_h), (key, orb, closed_h), "{pct}");
            assert_eq!(zone(pct), zone_px, "{pct}");
        }
        let mut last = Dims::new(75);
        for pct in (80..=150).step_by(5) {
            let d = Dims::new(pct);
            for v in [d.key, d.plinth, d.gap, d.key_r, d.dot, d.pitch, d.led, d.orb, d.closed_h, d.pad, d.r, d.rim_key] {
                assert_eq!(v, v.round(), "{pct}: whole pixels");
            }
            // Growing never shrinks a part; the dock, its band and its surface grow.
            assert!(d.key >= last.key && d.orb >= last.orb && d.closed_w(8) > last.closed_w(8) && d.closed_h > last.closed_h, "{pct}");
            assert!(zone(pct) > zone(last.pct) && surface_h(pct) > surface_h(last.pct));
            // The glyph's dots never touch (a gap of a pixel at least) and the glyph fits its key.
            assert!(d.pitch - d.dot >= 1.0 && d.icon_side() < d.key, "{pct}");
            // The keys and their legend fit the dock's height.
            assert!(d.key + d.plinth < d.closed_h, "{pct}");
            last = d;
        }
    }

    #[test]
    fn the_scale_stays_on_its_steps_and_bounds() {
        assert_eq!(Dims::new(112).pct, 110);
        assert_eq!(Dims::new(113).pct, 115);
        assert_eq!(Dims::new(10).pct, 75);
        assert_eq!(Dims::new(200).pct, 150);
        assert_eq!(effective(150, 1080.0), 150);
        assert_eq!(effective(90, 768.0), 90);
    }

    #[test]
    fn the_band_and_the_surface_keep_the_panels_room() {
        for pct in (75..=150).step_by(5) {
            // The room above the band is the same at every size: the panels fit as they do at 1.0.
            assert_eq!(surface_h(pct) - zone(pct), SURFACE_DEFAULT - ZONE_DEFAULT, "{pct}");
            // The closed dock (24 px above the screen's edge) stands inside its band, but for 4 px.
            let d = Dims::new(pct);
            assert_eq!(DOCK_MARGIN + d.closed_h - zone(pct), 4.0, "{pct}");
            assert_eq!(rise(), 4.0);
        }
    }

    #[test]
    fn a_short_screen_caps_the_scale() {
        assert_eq!(cap(1080.0), 150);
        assert_eq!(cap(900.0), 150);
        // 1366x768: the surface may grow by 8 px.
        assert_eq!(cap(768.0), 105);
        assert!(surface_h(cap(768.0)) <= 768.0 && surface_h(cap(768.0) + 5) > 768.0);
        assert_eq!(cap(800.0), 140);
        // Shorter than the default surface: the default stays (it always stood there).
        assert_eq!(cap(720.0), 100);
        assert_eq!(effective(150, 768.0), 105);
        assert_eq!(effective(75, 720.0), 75);
    }

    #[test]
    fn dragging_a_handle_follows_the_corner() {
        let slots = 8;
        // Not moved: the same scale.
        assert_eq!(drag_pct(100, Side::Right, 0.0, 0.0, slots), 100.0);
        // Out or up grows, in or down shrinks, on either side (the left handle's out is leftwards).
        assert!(drag_pct(100, Side::Right, 40.0, 0.0, slots) > 100.0);
        assert!(drag_pct(100, Side::Left, -40.0, 0.0, slots) > 100.0);
        assert!(drag_pct(100, Side::Right, -40.0, 0.0, slots) < 100.0);
        assert!(drag_pct(100, Side::Left, 0.0, -30.0, slots) > 100.0);
        assert!(drag_pct(100, Side::Left, 0.0, 30.0, slots) < 100.0);
        // Moving the pointer exactly where the corner of a bigger dock is asks for that dock.
        let (a, b) = (Dims::new(100), Dims::new(130));
        let (dx, dy) = ((b.closed_w(slots) - a.closed_w(slots)) / 2.0, -(b.closed_h - a.closed_h));
        let got = drag_pct(100, Side::Right, dx, dy, slots);
        assert!((got - 130.0).abs() < 1.5, "{got}");
        let got = drag_pct(100, Side::Left, -dx, dy, slots);
        assert!((got - 130.0).abs() < 1.5, "{got}");
    }

    #[test]
    fn a_drag_snaps_to_steps_saves_once_and_stays_in_bounds() {
        let mut r = Resize::default();
        r.press(Side::Right, 100, (500.0, 600.0));
        assert_eq!(r.pct(100), 100);
        // A pixel or two is not a step.
        assert_eq!(r.moved(501.0, 600.0, 8, 150), None);
        let grown = r.moved(560.0, 560.0, 8, 150).expect("a step up");
        assert!(grown > 100 && grown % 5 == 0, "{grown}");
        assert_eq!(r.pct(100), grown);
        // Far out: held to the cap; far in: held to the smallest size.
        assert_eq!(r.moved(5000.0, 0.0, 8, 140), Some(140));
        assert_eq!(r.moved(-5000.0, 3000.0, 8, 140), Some(75));
        assert_eq!(r.release(), Some(75));
        assert!(r.drag.is_none());
        assert_eq!(r.release(), None, "a release without a drag saves nothing");
        // Back where it started: nothing to save.
        r.press(Side::Left, 110, (100.0, 600.0));
        r.moved(40.0, 560.0, 8, 150);
        r.moved(100.0, 600.0, 8, 150);
        assert_eq!(r.release(), None);
    }

    #[test]
    fn the_column_follows_the_dock_at_every_size() {
        let slots = crate::dock::key_slots();
        for vw in [1366.0, 1920.0] {
            let at_default = crate::dock::column(vw, slots, None);
            assert_eq!(crate::dock::column_at(vw, slots, None, &Dims::new(100)), at_default);
            for pct in [75, 100, 125, 150] {
                let d = Dims::new(pct);
                let c = crate::dock::column_at(vw, slots, None, &d);
                assert_eq!(c.closed, d.closed_w(slots), "{vw} {pct}");
                // The open input (and the panels standing on it) stays wider than the closed dock.
                assert!(c.input >= c.closed + 40.0 && c.w == c.input, "{vw} {pct}");
                assert!(c.w <= vw - 120.0, "{vw} {pct}: {} fits the screen", c.w);
            }
        }
    }

    #[test]
    fn the_compositor_reads_the_same_band_and_reports_alt() {
        // hyprland.lua sums the band as `zone` does, from the same settings.json key.
        let lua = include_str!("../../../image/rootfs/etc/os/hypr/hyprland.lua");
        assert!(lua.contains(&format!("\"{}\"%s*:", os_ui::look::DOCK_SCALE_KEY)));
        assert!(lua.contains("return at(76) + at(16) + 20"));
        assert!(lua.contains("math.floor((n * pct + 50) / 100)"));
        assert!(lua.contains("math.max(75, math.min(150,"));
        assert!(lua.contains("or DOCK_ZONE"), "the fit falls back on the band, not a fixed 112");
        let binds = include_str!("../../../image/rootfs/etc/os/hypr/binds.lua");
        assert!(binds.contains("\" dock alt \" .. (state == 1 and \"down\" or \"up\")"));
        let ctl = include_str!("../../../image/rootfs/usr/bin/os-ctl");
        assert!(ctl.contains("\"alt down\"|\"alt up\") send \"/dock alt $3\""));
    }

    #[test]
    fn alt_shows_the_handles_on_the_dock_and_a_drag_outlasts_it() {
        let t0 = Instant::now();
        let s = |n: u64| t0 + Duration::from_millis(n);
        let mut r = Resize::default();
        // Not without Alt; not with Alt away from the dock; not on the open input.
        assert!(!r.shown(true, true, t0));
        r.alt(true, s(0));
        assert!(r.held(s(1)));
        assert!(!r.shown(true, false, s(1)));
        assert!(r.shown(true, true, s(1)));
        assert!(!r.shown(false, true, s(1)), "the open input has no handles");
        // The pointer leaves the dock for a handle (half outside it): still shown.
        r.hover = true;
        assert!(r.shown(true, false, s(2)));
        // A drag starts; Alt goes up mid-drag: the drag finishes with the handles up.
        r.press(Side::Left, 100, (0.0, 0.0));
        r.alt(false, s(3));
        assert!(!r.held(s(3)));
        assert!(r.shown(true, false, s(4)));
        r.release();
        r.hover = false;
        assert!(!r.shown(true, true, s(5)), "released with Alt up: hidden");
        // A repeated press keeps its moment; a lost release goes stale.
        r.alt(true, s(10));
        r.alt(true, s(20));
        assert_eq!(r.wake(), Some(s(10) + ALT_STALE));
        assert!(r.shown(true, true, s(10) + ALT_STALE - Duration::from_millis(1)));
        assert!(!r.shown(true, true, s(10) + ALT_STALE));
        // A press after it went stale is a new hold.
        r.alt(true, s(10) + ALT_STALE);
        assert!(r.held(s(10) + ALT_STALE + Duration::from_millis(5)));
    }
}
