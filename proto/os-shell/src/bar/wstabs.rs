//! The intent workspaces as tabs on the left of the top bar: an icon each (the name as its tooltip),
//! the active one a filled pill with its name that slides to the next active tab (SLAB) and a small
//! dot on a workspace the composer is preparing. A click switches to it (Hyprland, which also sends the
//! event the tabs follow); the active tab ignores clicks.
use crate::hyprws;
use crate::i18n::Upper;
use crate::topbar::Bar;
use crate::wsui::WsTab;
use crate::{i18n, style};
use crate::bar::ui::{dim, glyph, Rows, BRIEFCASE, DIGITS, GAMEPAD, SPARKLE, TARGET};
use gpui::{canvas, div, prelude::*, px, AnyElement, Context, MouseButton, Window};
use os_ui::icons::tip;
use os_ui::look::look;
use os_ui::motion::{Animated, Clock, Preset, Spring};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

const TAB_H: f32 = 24.0;

/// The filled pill under the active tab, and where each tab was laid out (window x and width).
pub(crate) struct Pill {
    x: Spring,
    w: Spring,
    clock: Clock,
    shown: bool,
    /// The pill was placed (not slid) in the last frame.
    placed: bool,
    /// A tab's laid-out rect changed in the last paint (the rects read this frame are a frame old).
    relaid: Rc<Cell<bool>>,
    tabs: Rc<RefCell<HashMap<i64, (f32, f32)>>>,
    origin: Rc<Cell<f32>>,
}

impl Pill {
    pub fn new() -> Self {
        Self {
            x: Spring::px(Preset::Slab, 0.0),
            w: Spring::px(Preset::Slab, 0.0),
            clock: Clock::new(),
            shown: false,
            placed: false,
            relaid: Rc::default(),
            tabs: Rc::default(),
            origin: Rc::default(),
        }
    }
}

/// A workspace's dot glyph: the one its definition names, else one for its name; None: it shows its
/// number (as a dot digit when it is 1 to 9).
fn mark_rows(t: &WsTab) -> Option<Rows> {
    match t.icon.as_str() {
        "briefcase" => return Some(BRIEFCASE),
        "target" | "crosshair" => return Some(TARGET),
        "sparkle" | "sparkles" => return Some(SPARKLE),
        "gamepad" | "gamepad-2" => return Some(GAMEPAD),
        _ => {}
    }
    match t.name.as_str() {
        "work" => Some(BRIEFCASE),
        "focus" => Some(TARGET),
        "fun" => Some(GAMEPAD),
        _ => None,
    }
}

/// The tab's tooltip: the name, and whether it is being prepared.
fn tooltip(t: &WsTab) -> String {
    if t.busy {
        format!("{} {}", t.label, i18n::t("workspace_composing"))
    } else {
        t.label.clone()
    }
}

impl Bar {
    /// The tabs, or None without intent workspaces.
    pub(crate) fn render_ws_tabs(&mut self, tabs: &[WsTab], window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if tabs.is_empty() {
            self.ws_pill.shown = false;
            return None;
        }
        let reduce = look().reduce_motion;
        let p = &mut self.ws_pill;
        let dt = p.clock.tick();
        let active = tabs.iter().find(|t| t.active).and_then(|t| p.tabs.borrow().get(&t.index).copied());
        let relaid = p.relaid.replace(false);
        match active {
            // Slides only from a place it was really drawn at: a pill that appears (or was placed from
            // rects that the next paint moved) is placed again, never sent flying from a stale rect.
            Some((x, w)) if p.shown && !(p.placed && relaid) => {
                p.x.to(x - p.origin.get());
                p.w.to(w);
                p.placed = false;
            }
            Some((x, w)) => {
                p.x.snap(x - p.origin.get());
                p.w.snap(w);
                p.shown = true;
                p.placed = true;
            }
            None => p.shown = false,
        }
        let moving = p.x.step(dt, reduce) | p.w.step(dt, reduce);
        if moving {
            window.request_animation_frame();
        } else {
            p.clock.rest();
        }
        let pill = p.shown.then(|| div().absolute().top_0().left(px(p.x.get())).w(px(p.w.get())).h(px(TAB_H)).rounded(px(TAB_H / 2.0)).bg(style::text()));
        let origin = p.origin.clone();
        let measured = p.tabs.clone();
        let relaid = p.relaid.clone();
        let items = tabs.iter().map(|t| {
            let ink = if t.active { style::bg() } else { style::muted() };
            let mark = match (mark_rows(t), usize::try_from(t.index).ok().filter(|i| (1..=9).contains(i))) {
                (Some(rows), _) => glyph(rows, rows, ink, dim()).into_any_element(),
                (None, Some(n)) => glyph(DIGITS[n - 1], DIGITS[n - 1], ink, dim()).into_any_element(),
                (None, None) => div().font_family(style::mono()).text_size(px(11.0)).text_color(ink).child(t.index.to_string()).into_any_element(),
            };
            let (index, active, rects, relaid) = (t.index, t.active, measured.clone(), relaid.clone());
            div()
                .id(("ws-tab", t.index as usize))
                .relative()
                .h(px(TAB_H))
                .px(px(8.0))
                .flex()
                .items_center()
                .gap(px(6.0))
                .rounded(px(TAB_H / 2.0))
                .when(!active, |d| d.cursor_pointer().hover(|s| s.bg(style::key_hover())))
                .tooltip(tip(tooltip(t)))
                .child(mark)
                .when(active, |d| d.child(div().font_family(style::mono()).text_size(px(11.0)).text_color(ink).child(t.label.upper())))
                .when(t.busy, |d| d.child(div().absolute().top(px(3.0)).right(px(3.0)).size(px(4.0)).rounded_full().bg(if active { style::bg() } else { style::text() })))
                .child(
                    canvas(
                        move |b, window, _| {
                            let r = (f32::from(b.origin.x), f32::from(b.size.width));
                            if rects.borrow_mut().insert(index, r) != Some(r) {
                                relaid.set(true);
                                window.request_animation_frame();
                            }
                        },
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full(),
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |_, _, _, cx| {
                        cx.stop_propagation();
                        if !active {
                            hyprws::focus(index);
                        }
                    }),
                )
        });
        Some(
            div()
                .relative()
                .flex()
                .items_center()
                .gap(px(2.0))
                .children(pill)
                .children(items)
                .child(canvas(move |b, _, _| origin.set(f32::from(b.origin.x)), |_, _, _, _| {}).absolute().top_0().left_0().size_full())
                .into_any_element(),
        )
    }
}
