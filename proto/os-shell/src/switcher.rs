//! The window switcher: Alt+Tab as an Island strip of every window across workspaces
//! (the most recently focused first, minimized ones last), app icons and titles, with a highlight that
//! slides between them. Hyprland holds the keys: the first Tab enters the `os-switch` submap and sends
//! `/switch next`; Tab / Shift+Tab inside it send next / prev, releasing the modifier sends
//! `/switch commit` (the highlighted window is focused, or restored from the shelf) and Esc
//! `/switch cancel`. A click on a window commits it and leaves the submap. `/switch release` is the
//! modifier's release when binds.lua could not tell whether os-switch is on: the shell commits and
//! leaves the submap only while its strip is up.
use crate::i18n::Sentence;
use crate::apps::{self, OpenWindow};
use crate::island::Target;
use crate::{style, Shell};
use gpui::{div, img, prelude::*, px, AnyElement, Context, MouseButton, StyledImage};
use os_ui::motion::{Animated, Preset, Spring};
use std::process::{Command, Stdio};

/// Windows shown at once (the strip scrolls with the highlight past that).
const VISIBLE: usize = 7;
const TILE_W: f32 = 104.0;
const TILE_H: f32 = 84.0;
const GAP: f32 = 6.0;
const PAD: f32 = 10.0;
const HEAD_H: f32 = 34.0;
const ICON: f32 = 32.0;
/// Characters of a tile's app name.
const NAME: usize = 14;

pub(crate) struct Switcher {
    pub open: bool,
    pub(crate) windows: Vec<OpenWindow>,
    pub(crate) sel: usize,
    /// The highlight's x inside the strip.
    slab: Spring,
}

impl Switcher {
    pub fn new() -> Self {
        Self { open: false, windows: Vec::new(), sel: 0, slab: Spring::px(Preset::Slab, 0.0) }
    }

    pub fn step(&mut self, dt: f32, reduce: bool) -> bool {
        self.slab.step(dt, reduce)
    }

    /// The first window shown: the strip keeps the highlight inside it.
    /// The highlighted window while the strip is up.
    pub(crate) fn highlighted(&self) -> Option<&OpenWindow> {
        self.windows.get(self.sel).filter(|_| self.open)
    }

    fn first(&self) -> usize {
        let n = self.windows.len();
        if n <= VISIBLE { 0 } else { self.sel.saturating_sub(VISIBLE / 2).min(n - VISIBLE) }
    }

    fn slab_x(&self) -> f32 {
        (self.sel - self.first()) as f32 * (TILE_W + GAP)
    }

    /// Moves the highlight by `by` (wrapping). True when it starts sliding.
    fn shift(&mut self, by: isize) -> bool {
        let n = self.windows.len() as isize;
        if n == 0 {
            return false;
        }
        self.sel = (self.sel as isize + by).rem_euclid(n) as usize;
        let x = self.slab_x();
        self.slab.to(x);
        !self.slab.at_rest()
    }

    /// A fresh read of Hyprland while the strip is up: the list follows it, the highlight stays on its window.
    fn update(&mut self, windows: Vec<OpenWindow>) {
        let current = self.windows.get(self.sel).map(|w| w.address.clone());
        self.sel = current.and_then(|a| windows.iter().position(|w| w.address == a)).unwrap_or(self.sel.min(windows.len().saturating_sub(1)));
        self.windows = windows;
        let x = self.slab_x();
        self.slab.snap(x);
    }
}

/// What a key does while the strip is up and the shell has the keyboard (Hyprland's os-switch submap
/// normally has the keys; this covers the single dev window and a submap that was left).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum SwitchKey {
    Shift(isize),
    Commit,
    Cancel,
}

/// What the switch modifier's release does (`/switch release`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Release {
    /// The strip is up: go to the highlighted window and leave the submap.
    Commit,
    /// Nothing is up (an Alt release anywhere else): the submap is not touched.
    Ignore,
}

pub(crate) fn on_release(open: bool) -> Release {
    if open { Release::Commit } else { Release::Ignore }
}

pub(crate) fn switch_key(key: &str, shift: bool) -> Option<SwitchKey> {
    Some(match key {
        "enter" | "return" | "kp_enter" => SwitchKey::Commit,
        "escape" => SwitchKey::Cancel,
        "tab" if shift => SwitchKey::Shift(-1),
        "tab" | "right" | "down" => SwitchKey::Shift(1),
        "left" | "up" => SwitchKey::Shift(-1),
        _ => return None,
    })
}

/// Leaves the `os-switch` submap (after a click; the keys leave it in hyprland.lua).
fn leave_submap() {
    let mut c = Command::new("hyprctl");
    c.args(["dispatch", "hl.dsp.submap(\"reset\")"]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    if let Ok(mut child) = c.spawn() {
        std::thread::spawn(move || {
            let _ = child.wait();
        });
    }
}

impl Shell {
    /// `/switch next | prev | commit | cancel` (hyprland.lua's switcher binds, through os-ctl).
    pub(crate) fn switch(&mut self, arg: &str) {
        let by = match arg {
            "next" => 1,
            "prev" => -1,
            "commit" => return self.commit_switch(None),
            "release" => {
                if on_release(self.island.switcher.open) == Release::Commit {
                    self.commit_switch(None);
                    leave_submap();
                }
                return;
            }
            "cancel" => {
                self.island.switcher.open = false;
                return;
            }
            _ => return log::warn!("[inbox] /switch: unknown {arg:?}"),
        };
        if !self.island.switcher.open {
            let windows = self.running.switch_list();
            if windows.is_empty() {
                return;
            }
            self.running.refresh_soon();
            let s = &mut self.island.switcher;
            s.open = true;
            s.windows = windows;
            // Forwards, the first press highlights the window focused before this one; backwards, the oldest.
            s.sel = 0;
            let x = s.slab_x();
            s.slab.snap(x);
            self.close_launcher();
            self.desk.menu = None;
        }
        if self.island.switcher.shift(by) {
            self.island.wake();
        }
    }

    /// A key the shell got while the strip is up (`switch_key`). True when it was the switcher's.
    pub(crate) fn switcher_key(&mut self, key: &str, shift: bool) -> bool {
        if !self.island.switcher.open {
            return false;
        }
        match switch_key(key, shift) {
            Some(SwitchKey::Commit) => {
                self.commit_switch(None);
                leave_submap();
            }
            Some(SwitchKey::Cancel) => {
                self.island.switcher.open = false;
                leave_submap();
            }
            Some(SwitchKey::Shift(by)) => {
                if self.island.switcher.shift(by) {
                    self.island.wake();
                }
            }
            None => return false,
        }
        true
    }

    /// The window list changed while the switcher is up.
    pub(crate) fn sync_switcher(&mut self) {
        if self.island.switcher.open {
            let windows = self.running.switch_list();
            self.island.switcher.update(windows);
        }
    }

    /// Focuses the highlighted window (or window `i`, clicked) and closes the strip.
    fn commit_switch(&mut self, i: Option<usize>) {
        let s = &mut self.island.switcher;
        if !s.open {
            return;
        }
        s.open = false;
        match s.windows.get(i.unwrap_or(s.sel)) {
            Some(w) => {
                log::info!("[switch] to {} {} on {}", w.class, w.address, w.workspace);
                w.raise();
            }
            None => log::warn!("[switch] commit with nothing highlighted"),
        }
    }

    pub(crate) fn switcher_target(&self, vw: f32) -> Option<Target> {
        let s = &self.island.switcher;
        if !s.open || s.windows.is_empty() {
            return None;
        }
        let n = s.windows.len().min(VISIBLE) as f32;
        let w = (PAD * 2.0 + n * TILE_W + (n - 1.0) * GAP).max(360.0).min(vw - 120.0);
        Some(Target::new(w, PAD * 2.0 + HEAD_H + TILE_H, style::RADIUS_PANEL))
    }

    /// The app's name and icon: its entry in the launcher's list (themed icon), else the window's class
    /// with the dock's dot-matrix icon, or a dot.
    fn window_app(&self, w: &OpenWindow, ink: gpui::Rgba) -> (String, AnyElement) {
        let dot = || div().size(px(6.0)).rounded_full().bg(style::muted()).into_any_element();
        let app = self.island.launcher.app_for_class(&w.class);
        let name = app.as_ref().map_or_else(|| w.class.rsplit('.').next().unwrap_or(&w.class).to_string(), |e| e.name.clone());
        let icon = match (app.and_then(|e| e.icon.clone()), apps::APPS.iter().find(|a| w.of_class(a.class))) {
            (Some(path), _) => img(path).size(px(ICON)).with_fallback(dot).into_any_element(),
            (None, Some(key)) => apps::icon(key.rows(), ink).into_any_element(),
            (None, None) => dot(),
        };
        (name, icon)
    }

    /// The highlighted window's title over a row of tiles (icon, app, workspace).
    pub(crate) fn render_switcher(&mut self, cx: &mut Context<Self>) -> AnyElement {
        // The highlighted window glows where it is (cue.rs, bloom.rs); a minimized one is not on screen.
        let lit = self.island.switcher.highlighted().filter(|w| !w.minimized()).map(|w| w.address.clone());
        self.glow_switch(lit.as_deref());
        let s = &self.island.switcher;
        let first = s.first();
        let title = s.windows.get(s.sel).map(|w| if w.title.trim().is_empty() { w.class.clone() } else { w.title.clone() }).unwrap_or_default();
        let mono = |size: f32, color: gpui::Rgba, text: String| div().flex_none().whitespace_nowrap().font_family(style::mono()).text_size(px(size)).text_color(color).child(text);
        let slab = div().absolute().top_0().left(px(s.slab.get())).w(px(TILE_W)).h(px(TILE_H)).rounded(px(10.0)).bg(style::key_hover()).border_1().border_color(style::edge_lit());
        let mut row = div().relative().flex().gap(px(GAP)).child(slab);
        for (i, w) in s.windows.iter().enumerate().skip(first).take(VISIBLE) {
            let selected = i == s.sel;
            let ink = if selected { style::text() } else { style::muted() };
            let (name, app_icon) = self.window_app(w, ink);
            let name: String = name.chars().take(NAME).collect();
            let place = if w.minimized() { "—".to_string() } else { w.workspace.sentence() };
            row = row.child(
                div()
                    .id(("switch", i))
                    .relative()
                    .flex_none()
                    .w(px(TILE_W))
                    .h(px(TILE_H))
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(10.0))
                    .rounded(px(10.0))
                    .cursor_pointer()
                    .when(w.minimized(), |d| d.opacity(0.5))
                    .child(div().size(px(ICON)).flex().items_center().justify_center().child(app_icon))
                    .child(mono(9.0, ink, name.sentence()).max_w(px(TILE_W - 12.0)).truncate())
                    .child(div().absolute().top(px(6.0)).right(px(8.0)).child(mono(9.0, style::faint(), place)))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _e, _w, cx| {
                            this.commit_switch(Some(i));
                            leave_submap();
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    ),
            );
        }
        div()
            .size_full()
            .p(px(PAD))
            .flex()
            .flex_col()
            .child(
                div()
                    .h(px(HEAD_H))
                    .px(px(6.0))
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(div().flex_1().min_w_0().truncate().font_family(style::sans()).text_size(px(13.0)).text_color(style::text()).child(title))
                    .child(mono(10.0, style::faint(), format!("{}/{}", s.sel + 1, s.windows.len()))),
            )
            .child(row)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn win(address: &str) -> OpenWindow {
        OpenWindow { class: "app".into(), title: address.into(), address: address.into(), workspace: "1".into(), focus: 0, rect: (0.0, 0.0, 0.0, 0.0), pid: 0 }
    }

    #[test]
    fn keys_walk_commit_and_cancel() {
        assert_eq!(switch_key("enter", false), Some(SwitchKey::Commit));
        assert_eq!(switch_key("kp_enter", false), Some(SwitchKey::Commit));
        assert_eq!(switch_key("escape", false), Some(SwitchKey::Cancel));
        assert_eq!(switch_key("tab", false), Some(SwitchKey::Shift(1)));
        assert_eq!(switch_key("tab", true), Some(SwitchKey::Shift(-1)));
        assert_eq!((switch_key("right", false), switch_key("left", false)), (Some(SwitchKey::Shift(1)), Some(SwitchKey::Shift(-1))));
        assert_eq!(switch_key("a", false), None, "other keys are not the switcher's");
    }

    #[test]
    fn releasing_the_modifier_commits_only_while_the_strip_is_up() {
        assert_eq!(on_release(true), Release::Commit);
        assert_eq!(on_release(false), Release::Ignore, "an Alt release elsewhere leaves every submap alone");
    }

    #[test]
    fn the_release_is_read_before_any_bind() {
        // Alt+Tab firing made Hyprland drop the release bind on Alt: the raw key event (before binds) commits.
        let binds = include_str!("../../../image/rootfs/etc/os/hypr/binds.lua");
        assert!(binds.contains("hl.on, \"input.keyboard.key\""), "the release comes from the key event");
        assert!(binds.contains("state == 0 and release_codes[code]"));
        assert!(binds.contains("ALT = { 64, 108 }"), "Alt's xkb keycodes");
        // Without the event, the transparent release binds are the fallback.
        let line = binds.lines().find(|l| l.contains("bind(key, on_switch_release")).expect("the fallback release bind");
        for flag in ["release = true", "ignore_mods = true", "submap_universal = true", "non_consuming = true", "transparent = true"] {
            assert!(line.contains(flag), "{flag}: {line}");
        }
        assert!(binds.contains("OSCTL .. \" switch release\""), "an unreadable submap asks the shell");
        let ctl = include_str!("../../../image/rootfs/usr/bin/os-ctl");
        assert!(ctl.contains("next|prev|commit|cancel|release)"));
    }

    #[test]
    fn the_highlight_wraps_and_stays_on_its_window() {
        let mut s = Switcher::new();
        s.windows = (0..10).map(|i| win(&format!("0x{i}"))).collect();
        s.shift(1);
        assert_eq!(s.sel, 1);
        s.shift(-2);
        assert_eq!(s.sel, 9);
        // Past the visible tiles the strip scrolls: the highlight stays inside it.
        assert_eq!(s.first(), 3);
        assert!(s.sel - s.first() < VISIBLE);
        // A fresh read in another order keeps the highlighted window.
        let mut moved: Vec<OpenWindow> = s.windows.iter().rev().cloned().collect();
        moved.truncate(10);
        s.update(moved);
        assert_eq!(s.windows[s.sel].address, "0x9");
        s.update(vec![win("0xa")]);
        assert_eq!(s.sel, 0);
    }
}
