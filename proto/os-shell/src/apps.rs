//! Dock apps: dot-matrix icons, launching, an open-window indicator, and whether windows cover the
//! desktop (both read from Hyprland off the UI thread).
use crate::{i18n, style, Shell};
use gpui::{div, prelude::*, px, AnyElement, Context, MouseButton};
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

pub struct App {
    pub id: &'static str,
    /// i18n key for the label
    pub label_key: &'static str,
    /// i18n key for the short legend printed under the key (shown while the dock is hovered)
    pub key_label: &'static str,
    /// Hyprland window class (for the "open" indicator)
    pub class: &'static str,
    pub cmd: &'static str,
    pub icon: [u8; 7],
}

pub const APPS: &[App] = &[
    App { id: "terminal", label_key: "app_terminal", key_label: "key_terminal", class: "os-terminal", cmd: "os-term", icon: [0b0000000, 0b0100000, 0b0010000, 0b0001000, 0b0010000, 0b0100111, 0b0000000] },
    App { id: "browser", label_key: "app_browser", key_label: "key_browser", class: "firefox", cmd: "firefox", icon: [0b0011100, 0b0101010, 0b1111111, 0b1010101, 0b1111111, 0b0101010, 0b0011100] },
    App { id: "files", label_key: "app_files", key_label: "key_files", class: "os-files", cmd: "os-files", icon: [0b0000000, 0b1110000, 0b1111111, 0b1000001, 0b1000001, 0b1111111, 0b0000000] },
    App { id: "settings", label_key: "app_settings", key_label: "key_settings", class: "os-settings", cmd: "os-settings", icon: [0b0010100, 0b0111110, 0b1100011, 0b1101011, 0b1100011, 0b0111110, 0b0010100] },
    App { id: "agents", label_key: "app_agents", key_label: "key_agents", class: "os-agents", cmd: "os-agents", icon: [0b0111110, 0b1000001, 0b1010101, 0b1000001, 0b0111110, 0b0110000, 0b0100000] },
];

/// What Hyprland reports, read every 1.5 s on a worker thread (never on the UI thread).
#[derive(Default)]
struct Snapshot {
    /// Classes of open windows (for the dock's "open" indicator).
    classes: HashSet<String>,
    /// Every monitor's visible workspace is covered by windows: the desktop cannot be seen.
    covered: bool,
}

pub struct Running {
    snap: Arc<Mutex<Snapshot>>,
    busy: Arc<AtomicBool>,
    last: Instant,
}

impl Running {
    pub fn new() -> Self {
        Self { snap: Arc::default(), busy: Arc::default(), last: Instant::now() - std::time::Duration::from_secs(10) }
    }

    /// Starts a background read of Hyprland's windows every 1.5 s (one at a time).
    pub fn tick(&mut self) {
        if self.last.elapsed().as_millis() < 1500 || std::env::var("HYPRLAND_INSTANCE_SIGNATURE").is_err() {
            return;
        }
        if self.busy.swap(true, Ordering::AcqRel) {
            return;
        }
        self.last = Instant::now();
        let (snap, busy) = (self.snap.clone(), self.busy.clone());
        std::thread::spawn(move || {
            let read = |what: &str| {
                std::process::Command::new("hyprctl")
                    .args(["-j", what])
                    .output()
                    .ok()
                    .and_then(|o| serde_json::from_slice::<serde_json::Value>(&o.stdout).ok())
            };
            if let (Some(clients), Some(monitors)) = (read("clients"), read("monitors")) {
                let classes = clients
                    .as_array()
                    .map(|a| a.iter().filter_map(|c| c["class"].as_str().map(|s| s.to_lowercase())).collect())
                    .unwrap_or_default();
                let covered = covered(&monitors, &clients);
                *snap.lock().unwrap_or_else(|e| e.into_inner()) = Snapshot { classes, covered };
            }
            busy.store(false, Ordering::Release);
        });
    }

    pub fn is_open(&self, class: &str) -> bool {
        self.snap.lock().unwrap_or_else(|e| e.into_inner()).classes.iter().any(|c| c.contains(class))
    }

    /// Windows cover the whole desktop on every monitor (data tiles there need not refresh fast).
    pub fn desktop_covered(&self) -> bool {
        self.snap.lock().unwrap_or_else(|e| e.into_inner()).covered
    }
}

/// Is every monitor's active workspace covered? A fullscreen window covers it; otherwise a 9 × 6 grid
/// of sample points over the monitor (less its reserved edges) must all fall inside mapped, visible
/// windows of that workspace. Window gaps sit between the sample points.
fn covered(monitors: &serde_json::Value, clients: &serde_json::Value) -> bool {
    let Some(monitors) = monitors.as_array().filter(|m| !m.is_empty()) else { return false };
    let clients = clients.as_array().map(Vec::as_slice).unwrap_or(&[]);
    monitors.iter().all(|m| {
        let ws = m["activeWorkspace"]["id"].as_i64();
        let on_ws: Vec<&serde_json::Value> = clients
            .iter()
            .filter(|c| c["workspace"]["id"].as_i64() == ws && c["mapped"].as_bool() != Some(false) && c["hidden"].as_bool() != Some(true))
            .collect();
        if on_ws.iter().any(|c| c["fullscreen"].as_i64().unwrap_or(0) > 0 || c["fullscreen"].as_bool() == Some(true)) {
            return true;
        }
        let f = |v: &serde_json::Value| v.as_f64().unwrap_or(0.0);
        let scale = f(&m["scale"]).max(0.1);
        // Reserved edges (layer-shell exclusive zones) are never under a window: [left, top, right, bottom].
        let r = |i: usize| f(&m["reserved"][i]);
        let (mx, my) = (f(&m["x"]) + r(0), f(&m["y"]) + r(1));
        let (mw, mh) = (f(&m["width"]) / scale - r(0) - r(2), f(&m["height"]) / scale - r(1) - r(3));
        let inside = |px: f64, py: f64| {
            on_ws.iter().any(|c| {
                let (x, y, w, h) = (f(&c["at"][0]), f(&c["at"][1]), f(&c["size"][0]), f(&c["size"][1]));
                px >= x && px < x + w && py >= y && py < y + h
            })
        };
        !on_ws.is_empty()
            && (0..9).all(|i| (0..6).all(|j| inside(mx + mw * (i as f64 + 0.5) / 9.0, my + mh * (j as f64 + 0.5) / 6.0)))
    })
}

pub fn spawn(cmd: &str) {
    // setsid so the app outlives the shell.
    // The short-lived sh exits at once; reap it off the UI thread so it doesn't linger as a zombie.
    if let Ok(mut child) = std::process::Command::new("sh").args(["-c", &format!("setsid -f {cmd} >/dev/null 2>&1")]).spawn() {
        std::thread::spawn(move || {
            let _ = child.wait();
        });
    }
}

fn icon(bits: [u8; 7], on: gpui::Rgba) -> gpui::Div {
    let d = 3.0;
    div().flex().flex_col().gap(px(1.6)).children(bits.into_iter().map(move |row| {
        div().flex().gap(px(1.6)).children((0..7).rev().map(move |b| {
            div().size(px(d)).rounded_full().bg(if row & (1 << b) != 0 { on } else { gpui::rgba(0x00000000) })
        }))
    }))
}

/// Key geometry: a 52px face standing on a 3px plinth (pressing moves the face 2px down).
pub const KEY: f32 = 52.0;
const PLINTH: f32 = 3.0;

impl Shell {
    /// A hardware key: face on a dark plinth, a white LED at the top-right while the app has a window,
    /// and a tiny legend under the key that shows only while the dock is hovered.
    pub(crate) fn render_app_key(&self, app: &'static App, cx: &mut Context<Self>) -> AnyElement {
        let open = self.running.is_open(app.class);
        let face = div()
            .relative()
            .size(px(KEY))
            .rounded(px(12.0))
            .bg(style::key())
            .border_1()
            .border_color(style::edge())
            .flex()
            .items_center()
            .justify_center()
            .hover(|s| s.bg(style::key_hover()))
            // Lit top edge, like the tiles.
            .child(div().absolute().top_0().left(px(12.0)).right(px(12.0)).h(px(1.0)).bg(style::bevel()))
            .child(icon(app.icon, style::text()))
            .when(open, |d| d.child(div().absolute().top(px(6.0)).right(px(6.0)).size(px(4.0)).rounded_full().bg(style::text())));
        div()
            .id(app.id)
            .relative()
            .flex_none()
            .w(px(KEY))
            .rounded(px(12.0))
            .bg(gpui::rgb(0x0b0b0b))
            .pb(px(PLINTH))
            .cursor_pointer()
            // TE key travel: the face sinks 2px into its plinth while pressed (instant, no tween).
            .active(|s| s.pt(px(2.0)).pb(px(PLINTH - 2.0)))
            .child(face)
            .child(
                div()
                    .absolute()
                    .top(px(KEY + PLINTH + 4.0))
                    .left(px(-8.0))
                    .right(px(-8.0))
                    .flex()
                    .justify_center()
                    .font_family(style::mono())
                    .text_size(px(9.0))
                    .text_color(gpui::rgba(0x00000000))
                    .group_hover("dock", |s| s.text_color(style::faint()))
                    .child(i18n::t(app.key_label)),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _e, _w, cx| {
                    spawn(app.cmd);
                    this.show_caption(i18n::t(app.label_key), i18n::t("opening"), false, 1.5);
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, e: &gpui::MouseDownEvent, _w, cx| {
                    this.app_menu(app, crate::desktop::pixels(e.position.x), crate::desktop::pixels(e.position.y));
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::covered;
    use serde_json::json;

    #[test]
    fn coverage_needs_windows_over_the_whole_monitor() {
        let mon = json!([{ "x": 0, "y": 0, "width": 1920, "height": 1080, "scale": 1.0, "activeWorkspace": { "id": 1 } }]);
        let half = json!([{ "workspace": { "id": 1 }, "at": [0, 0], "size": [960, 1080], "mapped": true }]);
        assert!(!covered(&mon, &half));
        let both = json!([
            { "workspace": { "id": 1 }, "at": [0, 0], "size": [960, 1080] },
            { "workspace": { "id": 1 }, "at": [960, 0], "size": [960, 1080] }]);
        assert!(covered(&mon, &both));
        let elsewhere = json!([{ "workspace": { "id": 2 }, "at": [0, 0], "size": [1920, 1080], "fullscreen": 2 }]);
        assert!(!covered(&mon, &elsewhere));
        let full = json!([{ "workspace": { "id": 1 }, "at": [100, 100], "size": [10, 10], "fullscreen": 1 }]);
        assert!(covered(&mon, &full));
        assert!(!covered(&json!([]), &both));
    }
}
