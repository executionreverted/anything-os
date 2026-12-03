//! The intent workspaces as tabs on the left of the top bar: an icon each (the name as its tooltip),
//! the active one a filled pill with its name that slides to the next active tab (SLAB) and a small
//! dot on a workspace the composer is preparing. A click switches to it (Hyprland, which also sends the
//! event the tabs follow); a click on the active tab opens the composer's activity history, a dropdown
//! that morphs out of the tab like the bar's other modules.
use crate::hyprws;
use crate::i18n::Upper;
use crate::topbar::{Bar, Module};
use crate::wsui::WsTab;
use crate::{i18n, style};
use gpui::{canvas, div, prelude::*, px, AnyElement, Context, MouseButton, Window};
use os_ui::icons::{icon, tip, Icon};
use os_ui::look::look;
use os_ui::motion::{Animated, Clock, Preset, Spring};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

const TAB_H: f32 = 24.0;
const GLYPH: f32 = 13.0;

/// The filled pill under the active tab, and where each tab was laid out (window x and width).
pub(crate) struct Pill {
    x: Spring,
    w: Spring,
    clock: Clock,
    shown: bool,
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
            tabs: Rc::default(),
            origin: Rc::default(),
        }
    }
}

/// A workspace's icon: the one its definition names, else one for its name; None: it shows its number.
fn glyph(t: &WsTab) -> Option<Icon> {
    match t.icon.as_str() {
        "briefcase" => return Some(Icon::Briefcase),
        "target" | "crosshair" => return Some(Icon::Crosshair),
        "sparkle" | "sparkles" => return Some(Icon::Sparkles),
        "gamepad" | "gamepad-2" => return Some(Icon::Gamepad),
        _ => {}
    }
    match t.name.as_str() {
        "work" => Some(Icon::Briefcase),
        "focus" => Some(Icon::Crosshair),
        "fun" => Some(Icon::Gamepad),
        _ => None,
    }
}

/// The tab's tooltip: the name (the active tab opens the activity history), and whether it is being
/// prepared.
fn tooltip(t: &WsTab) -> String {
    let what = if t.active { i18n::t("ws_activity").to_string() } else { t.label.clone() };
    if t.busy {
        format!("{what} · {}", i18n::t("workspace_composing"))
    } else {
        what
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
        match active {
            Some((x, w)) => {
                let x = x - p.origin.get();
                if p.shown {
                    p.x.to(x);
                    p.w.to(w);
                } else {
                    p.x.snap(x);
                    p.w.snap(w);
                    p.shown = true;
                }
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
        let modules = self.rects.clone();
        let items = tabs.iter().map(|t| {
            let ink = if t.active { style::bg() } else { style::muted() };
            let mark = match glyph(t) {
                Some(g) => icon(g, GLYPH, ink).into_any_element(),
                None => div().font_family(style::mono()).text_size(px(11.0)).text_color(ink).child(t.index.to_string()).into_any_element(),
            };
            let (index, active, rects, modules) = (t.index, t.active, measured.clone(), modules.clone());
            div()
                .id(("ws-tab", t.index as usize))
                .relative()
                .h(px(TAB_H))
                .px(px(8.0))
                .flex()
                .items_center()
                .gap(px(6.0))
                .rounded(px(TAB_H / 2.0))
                .cursor_pointer()
                .when(!active, |d| d.hover(|s| s.bg(style::key_hover())))
                .tooltip(tip(tooltip(t)))
                .child(mark)
                .when(active, |d| d.child(div().font_family(style::mono()).text_size(px(11.0)).text_color(ink).child(t.label.upper())))
                .when(t.busy, |d| d.child(div().absolute().top(px(3.0)).right(px(3.0)).size(px(4.0)).rounded_full().bg(if active { style::bg() } else { style::text() })))
                .child(
                    canvas(
                        move |b, window, _| {
                            let r = (f32::from(b.origin.x), f32::from(b.size.width));
                            // The activity dropdown grows out of the active tab.
                            if active {
                                modules.borrow_mut().insert(Module::Activity, b);
                            }
                            if rects.borrow_mut().insert(index, r) != Some(r) {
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
                    cx.listener(move |bar, _, window, cx| {
                        cx.stop_propagation();
                        if active {
                            bar.toggle(Module::Activity, window, cx);
                        } else {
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
