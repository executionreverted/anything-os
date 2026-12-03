//! Dock apps: dot-matrix icons, launching, and an open-window indicator (Hyprland).
use crate::{i18n, style, Shell};
use gpui::{div, prelude::*, px, AnyElement, Context, MouseButton};
use std::collections::HashSet;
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

pub struct Running {
    classes: HashSet<String>,
    last: Instant,
}

impl Running {
    pub fn new() -> Self {
        Self { classes: HashSet::new(), last: Instant::now() - std::time::Duration::from_secs(10) }
    }

    /// Reads the classes of open Hyprland windows every 1.5 s.
    pub fn tick(&mut self) {
        if self.last.elapsed().as_millis() < 1500 || std::env::var("HYPRLAND_INSTANCE_SIGNATURE").is_err() {
            return;
        }
        self.last = Instant::now();
        if let Ok(out) = std::process::Command::new("hyprctl").args(["clients", "-j"]).output() {
            if let Ok(v) = serde_json::from_slice::<serde_json::Value>(&out.stdout) {
                self.classes = v
                    .as_array()
                    .map(|a| a.iter().filter_map(|c| c["class"].as_str().map(|s| s.to_lowercase())).collect())
                    .unwrap_or_default();
            }
        }
    }

    pub fn is_open(&self, class: &str) -> bool {
        self.classes.iter().any(|c| c.contains(class))
    }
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
