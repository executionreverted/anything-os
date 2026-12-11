//! Dock apps: dot-matrix icons, launching or raising their windows, open-window LEDs, the windows of
//! the window shelf, and whether windows cover the desktop (all read from Hyprland off the UI thread).
use crate::{childenv, i18n, style, Shell};
use gpui::{div, prelude::*, px, AnyElement, Context, MouseButton};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

pub struct App {
    pub id: &'static str,
    /// i18n key for the label
    pub label_key: &'static str,
    /// i18n key for the short legend printed under the key (shown while the dock is hovered)
    pub key_label: &'static str,
    /// Hyprland window class (for the "open" LEDs and raising its windows); empty: never has windows.
    pub class: &'static str,
    /// sh command line that starts it.
    pub cmd: &'static str,
    /// Its dot glyph's icon name, drawn like the workspace logos (bar/dotlogo.rs: a hand-drawn glyph,
    /// else the line icon rasterised into the 7x7 grid).
    pub glyph: &'static str,
}

/// The dot glyph of an icon name: dotlogo's hand-drawn one (also for names no line icon has, such as
/// the globe), else the workspace logos' way (the bar's own glyph, the line icon rasterised).
pub(crate) fn glyph_rows(name: &str) -> Option<crate::bar::ui::Rows> {
    crate::bar::dotlogo::hand(name).or_else(|| crate::bar::wstabs::logo_rows(name))
}

impl App {
    /// The key's 7x7 dot glyph (one dot if the name has none, never on a shipped key: see the tests).
    pub(crate) fn rows(&self) -> crate::bar::ui::Rows {
        glyph_rows(self.glyph).unwrap_or([0, 0, 0, 0b0001000, 0, 0, 0])
    }
}

pub const APPS: &[App] = &[
    // The app catalog: the launcher grows out of the Island (launcher.rs); pressing the key again closes it.
    App { id: "catalog", label_key: "app_catalog", key_label: "key_catalog", class: "", cmd: "", glyph: "layout-grid" },
    App { id: "terminal", label_key: "app_terminal", key_label: "key_terminal", class: "os-terminal", cmd: "os-term", glyph: "terminal" },
    App { id: "browser", label_key: "app_browser", key_label: "key_browser", class: "firefox", cmd: "firefox", glyph: "globe" },
    App { id: "files", label_key: "app_files", key_label: "key_files", class: "os-files", cmd: "os-files", glyph: "folder" },
    App { id: "settings", label_key: "app_settings", key_label: "key_settings", class: "os-settings", cmd: "os-settings", glyph: "settings" },
    App { id: "agents", label_key: "app_agents", key_label: "key_agents", class: "os-agents", cmd: "os-agents", glyph: "bot" },
];

/// Hyprland's minimized windows live on this hidden special workspace (os-ctl minimize / restore).
const MINIMIZED: &str = "special:minimized";

/// One open window, as `hyprctl clients -j` reports it.
#[derive(Clone, PartialEq)]
pub struct OpenWindow {
    pub class: String,
    pub title: String,
    pub address: String,
    pub workspace: String,
    /// Hyprland's focus history: 0 is the focused window, higher was focused longer ago.
    pub focus: i64,
    /// Where it is (x, y, w, h in logical px, as Hyprland lays out its monitors).
    pub rect: (f32, f32, f32, f32),
    /// The process that owns it (0 when Hyprland does not say): Gravity reads its working folder.
    pub pid: i32,
}

impl OpenWindow {
    fn from_client(c: &serde_json::Value) -> Option<Self> {
        if c["mapped"].as_bool() == Some(false) {
            return None;
        }
        let s = |v: &serde_json::Value| v.as_str().unwrap_or_default().to_string();
        let f = |v: &serde_json::Value| v.as_f64().unwrap_or(0.0) as f32;
        Some(Self {
            class: s(&c["class"]),
            title: s(&c["title"]),
            address: s(&c["address"]),
            workspace: s(&c["workspace"]["name"]),
            focus: c["focusHistoryID"].as_i64().unwrap_or(i64::MAX),
            rect: (f(&c["at"][0]), f(&c["at"][1]), f(&c["size"][0]), f(&c["size"][1])),
            pid: c["pid"].as_i64().unwrap_or(0) as i32,
        })
    }

    pub fn minimized(&self) -> bool {
        self.workspace == MINIMIZED
    }

    /// Belongs to a dock app with this class (an empty class never matches).
    pub(crate) fn of_class(&self, class: &str) -> bool {
        !class.is_empty() && self.class.to_lowercase().contains(class)
    }

    /// Restores it if minimized, otherwise goes to it (Hyprland switches to its workspace; the pointer
    /// stays and the window blooms, navigate.rs). Runs off the UI thread; a refusal is logged.
    pub fn raise(&self) {
        if !self.minimized() {
            crate::navigate::go(&self.address);
            return;
        }
        // Restores the first minimized window of the class onto the current workspace and focuses it.
        let mut cmd = Command::new("os-ctl");
        cmd.args(["restore", &self.class]);
        let what = format!("{} {}", self.class, self.address);
        if let Ok(child) = cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn() {
            std::thread::spawn(move || {
                if let Ok(out) = child.wait_with_output() {
                    let said = String::from_utf8_lossy(&out.stdout);
                    if !out.status.success() || !(said.trim().is_empty() || said.trim() == "ok") {
                        log::warn!("[apps] raise {what}: {}", said.trim());
                    }
                }
            });
        }
    }
}

/// The Hyprland 0.57 Lua dispatch that focuses the window at `address` (`hyprctl dispatch <expr>`);
/// None for anything but a hex window address, so nothing else reaches the dispatcher.
pub(crate) fn focus_dispatch(address: &str) -> Option<String> {
    let hex = address.strip_prefix("0x").unwrap_or(address);
    (!hex.is_empty() && hex.len() <= 16 && hex.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| format!("hl.dsp.focus({{ window = \"address:0x{hex}\" }})"))
}

/// What Hyprland reports, read on a worker thread (never on the UI thread) when Hyprland's events say
/// the windows, the focus or the monitors changed (surfaces.rs), and when asked (`refresh_soon`).
#[derive(Default, PartialEq)]
struct Snapshot {
    /// Open windows, in Hyprland's order.
    windows: Vec<OpenWindow>,
    /// Every monitor's visible workspace is covered by windows: the desktop cannot be seen.
    covered: bool,
    /// The visible windows of every monitor's active workspace: x from the monitor's left edge, y from
    /// its bottom edge (negative, upwards), width and height, in logical px.
    rects: Vec<(f32, f32, f32, f32)>,
    /// The focused window is fullscreen (notifications wait, notices.rs).
    fullscreen: bool,
    /// The focused window, when it is on a workspace a monitor shows (Gravity, gravity.rs).
    focused: Option<OpenWindow>,
}

pub struct Running {
    snap: Arc<Mutex<Snapshot>>,
    busy: Arc<AtomicBool>,
    /// A read found something different from the last one.
    fresh: Arc<AtomicBool>,
    /// A read is wanted (at start, after an event or when asked).
    want: bool,
}

impl Running {
    pub fn new() -> Self {
        Self { snap: Arc::default(), busy: Arc::default(), fresh: Arc::default(), want: true }
    }

    /// Starts a background read of Hyprland's windows when one is wanted (one at a time; a read wanted
    /// meanwhile starts when it ends). Returns true when a finished read changed what is known (the
    /// dock redraws only then).
    pub fn tick(&mut self) -> bool {
        let changed = self.fresh.swap(false, Ordering::AcqRel);
        if !self.want || std::env::var("HYPRLAND_INSTANCE_SIGNATURE").is_err() {
            return changed;
        }
        if self.busy.swap(true, Ordering::AcqRel) {
            return changed;
        }
        self.want = false;
        let (snap, busy, fresh) = (self.snap.clone(), self.busy.clone(), self.fresh.clone());
        std::thread::spawn(move || {
            let read = |what: &str| {
                std::process::Command::new("hyprctl")
                    .args(["-j", what])
                    .output()
                    .ok()
                    .and_then(|o| serde_json::from_slice::<serde_json::Value>(&o.stdout).ok())
            };
            if let (Some(clients), Some(monitors)) = (read("clients"), read("monitors")) {
                let windows = clients.as_array().map(|a| a.iter().filter_map(OpenWindow::from_client).collect()).unwrap_or_default();
                let next = Snapshot { windows, covered: covered(&monitors, &clients), rects: rects(&monitors, &clients), fullscreen: focused_fullscreen(&clients), focused: focused_window(&monitors, &clients) };
                let mut cur = snap.lock().unwrap_or_else(|e| e.into_inner());
                if *cur != next {
                    *cur = next;
                    fresh.store(true, Ordering::Release);
                }
            }
            busy.store(false, Ordering::Release);
            // The result, or a read wanted while this one ran, is taken now.
            crate::wake::poke();
        });
        changed
    }

    /// A visible window overlaps this rect of a bottom-anchored surface `surface_h` tall (x from the
    /// left edge, y from the surface's top).
    pub fn window_over(&self, (x, y, w, h): (f32, f32, f32, f32), surface_h: f32) -> bool {
        let top = y - surface_h;
        let snap = self.snap.lock().unwrap_or_else(|e| e.into_inner());
        snap.rects.iter().any(|&(rx, ry, rw, rh)| rx < x + w && x < rx + rw && ry < top + h && top < ry + rh)
    }

    pub fn is_open(&self, class: &str) -> bool {
        self.snap.lock().unwrap_or_else(|e| e.into_inner()).windows.iter().any(|w| w.of_class(class))
    }

    /// The windows of a dock app.
    pub fn windows_of(&self, class: &str) -> Vec<OpenWindow> {
        self.snap.lock().unwrap_or_else(|e| e.into_inner()).windows.iter().filter(|w| w.of_class(class)).cloned().collect()
    }

    /// The window shelf: windows of apps without a dock key, and every minimized window.
    pub fn shelf(&self) -> Vec<OpenWindow> {
        let snap = self.snap.lock().unwrap_or_else(|e| e.into_inner());
        snap.windows.iter().filter(|w| w.minimized() || !APPS.iter().any(|a| w.of_class(a.class))).cloned().collect()
    }

    /// Every window for the window switcher: the most recently focused first, minimized ones last.
    pub fn switch_list(&self) -> Vec<OpenWindow> {
        let mut windows = self.snap.lock().unwrap_or_else(|e| e.into_inner()).windows.clone();
        windows.sort_by_key(|w| (w.minimized(), w.focus));
        windows
    }

    /// Reads Hyprland again at the next tick (an event changed the windows; the switcher wants the
    /// current focus order).
    pub fn refresh_soon(&mut self) {
        self.want = true;
    }

    /// Where the window with this address is, if it is open (outside the hidden minimized workspace).
    pub fn window_rect(&self, address: &str) -> Option<(f32, f32, f32, f32)> {
        let snap = self.snap.lock().unwrap_or_else(|e| e.into_inner());
        snap.windows.iter().find(|w| w.address.eq_ignore_ascii_case(address) && !w.minimized()).map(|w| w.rect)
    }

    /// The focused window is fullscreen.
    pub fn fullscreen(&self) -> bool {
        self.snap.lock().unwrap_or_else(|e| e.into_inner()).fullscreen
    }

    /// The focused window on a workspace a monitor shows (None on an empty workspace).
    pub fn focused(&self) -> Option<OpenWindow> {
        self.snap.lock().unwrap_or_else(|e| e.into_inner()).focused.clone()
    }

    /// Windows cover the whole desktop on every monitor (data tiles there need not refresh fast).
    pub fn desktop_covered(&self) -> bool {
        self.snap.lock().unwrap_or_else(|e| e.into_inner()).covered
    }
}

/// Is the focused window (focus history 0) fullscreen?
fn focused_fullscreen(clients: &serde_json::Value) -> bool {
    clients.as_array().map_or(false, |a| {
        a.iter().any(|c| c["focusHistoryID"].as_i64() == Some(0) && (c["fullscreen"].as_i64().unwrap_or(0) > 0 || c["fullscreen"].as_bool() == Some(true)))
    })
}

/// The focused window (focus history 0), if it is mapped, visible and on a workspace a monitor shows:
/// switched to an empty workspace, the last focused window elsewhere is not it.
fn focused_window(monitors: &serde_json::Value, clients: &serde_json::Value) -> Option<OpenWindow> {
    let shown: Vec<i64> = monitors.as_array()?.iter().filter_map(|m| m["activeWorkspace"]["id"].as_i64()).collect();
    clients.as_array()?.iter().find(|c| {
        c["focusHistoryID"].as_i64() == Some(0)
            && c["hidden"].as_bool() != Some(true)
            && c["workspace"]["id"].as_i64().is_some_and(|id| shown.contains(&id))
    }).and_then(OpenWindow::from_client)
}

/// Is every monitor's active workspace covered? A fullscreen window covers it; otherwise a 9 × 6 grid
/// of sample points over the monitor (less its reserved edges) must all fall inside mapped, visible
/// windows of that workspace. Window gaps sit between the sample points.
fn covered(monitors: &serde_json::Value, clients: &serde_json::Value) -> bool {
    let Some(monitors) = monitors.as_array().filter(|m| !m.is_empty()) else { return false };
    let clients = clients.as_array().map(Vec::as_slice).unwrap_or(&[]);
    monitors.iter().all(|m| {
        let on_ws = on_active_workspace(m, clients);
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

/// The mapped, visible windows on a monitor's active workspace.
fn on_active_workspace<'a>(monitor: &serde_json::Value, clients: &'a [serde_json::Value]) -> Vec<&'a serde_json::Value> {
    let ws = monitor["activeWorkspace"]["id"].as_i64();
    clients
        .iter()
        .filter(|c| c["workspace"]["id"].as_i64() == ws && c["mapped"].as_bool() != Some(false) && c["hidden"].as_bool() != Some(true))
        .collect()
}

/// The visible windows of every monitor's active workspace, relative to that monitor's bottom-left
/// corner (y negative, upwards), so they compare with a bottom-anchored layer surface.
fn rects(monitors: &serde_json::Value, clients: &serde_json::Value) -> Vec<(f32, f32, f32, f32)> {
    let f = |v: &serde_json::Value| v.as_f64().unwrap_or(0.0) as f32;
    let clients = clients.as_array().map(Vec::as_slice).unwrap_or(&[]);
    let monitors = monitors.as_array().map(Vec::as_slice).unwrap_or(&[]);
    monitors
        .iter()
        .flat_map(|m| {
            let bottom = f(&m["y"]) + f(&m["height"]) / f(&m["scale"]).max(0.1);
            let left = f(&m["x"]);
            on_active_workspace(m, clients)
                .into_iter()
                .map(move |c| (f(&c["at"][0]) - left, f(&c["at"][1]) - bottom, f(&c["size"][0]), f(&c["size"][1])))
        })
        .collect()
}

/// Starts a sh command line in its own session (setsid -f), so it outlives the shell, with the session's
/// environment (not the shell's UI-only one). setsid returns at once; it is reaped off the UI thread.
pub fn spawn(cmd: &str) {
    let mut c = Command::new("setsid");
    childenv::for_app(&mut c).args(["-f", "sh", "-c", cmd]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    if let Ok(mut child) = c.spawn() {
        std::thread::spawn(move || {
            let _ = child.wait();
        });
    }
}

/// A dock key's glyph: the 7x7 rows in one canvas, 3 px dots on a 5 px pitch (whole pixels, like the
/// bar's glyphs, so every dot covers the same pixels).
pub(crate) fn icon(rows: crate::bar::ui::Rows, on: gpui::Rgba) -> impl IntoElement {
    icon_at(rows, on, 3.0, 5.0)
}

/// A glyph with `dot` px dots on a `step` px pitch (the dock's keys at its scale, dockscale.rs).
pub(crate) fn icon_at(rows: crate::bar::ui::Rows, on: gpui::Rgba, dot: f32, step: f32) -> impl IntoElement {
    use gpui::{canvas, fill, point, size, Bounds};
    canvas(
        |_, _, _| {},
        move |b: Bounds<gpui::Pixels>, _, window, _| {
            let s = window.scale_factor();
            let snap = |v: gpui::Pixels| px((f32::from(v) * s).round() / s);
            let (x0, y0) = (snap(b.origin.x), snap(b.origin.y));
            for (r, row) in rows.iter().enumerate() {
                for c in 0..7 {
                    if row & (1u8 << (6 - c)) != 0 {
                        let o = point(x0 + px(c as f32 * step), y0 + px(r as f32 * step));
                        window.paint_quad(fill(Bounds::new(o, size(px(dot), px(dot))), on).corner_radii(px(dot / 2.0)));
                    }
                }
            }
        },
    )
    .flex_none()
    .size(px(dot + 6.0 * step))
}

impl Shell {
    /// A hardware key: face on a dark plinth, white LEDs at the top-right while the app has windows (two
    /// for two or more), and a tiny legend under the key that shows only while the dock is hovered.
    /// The catalog key shows instead how many windows wait on the hidden window shelf.
    /// Key geometry follows the dock's scale (`d`, dockscale.rs): at 1.0 a 52 px face standing on a 3 px
    /// plinth (pressing moves the face 2 px down).
    pub(crate) fn render_app_key(&self, app: &'static App, d: &crate::dockscale::Dims, cx: &mut Context<Self>) -> AnyElement {
        let (key, plinth, key_r) = (d.key, d.plinth, d.key_r);
        let windows = self.running.windows_of(app.class).len();
        let shelved = if app.id == "catalog" && !self.shelf_visible() { self.running.shelf().len() } else { 0 };
        let (led_size, led_at) = (d.led, d.led_at);
        let led = |right: f32| div().absolute().top(px(led_at)).right(px(right)).size(px(led_size)).rounded_full().bg(style::text());
        let face = div()
            .relative()
            .size(px(key))
            .rounded(px(key_r))
            .bg(style::key())
            .border_1()
            .border_color(style::edge())
            .flex()
            .items_center()
            .justify_center()
            .hover(|s| s.bg(style::key_hover()))
            // The catalog key stays lit while the launcher it opened is up.
            .when(app.id == "catalog" && self.island.launcher.open, |d| d.bg(style::key_hover()))
            // Lit top edge, like the tiles.
            .child(div().absolute().top_0().left(px(key_r)).right(px(key_r)).h(px(1.0)).bg(style::bevel()))
            .child(icon_at(app.rows(), style::text(), d.dot, d.pitch))
            .when(windows > 0, |d| d.child(led(led_at)))
            .when(windows > 1, |d| d.child(led(led_at + led_size + 3.0)))
            .when(shelved > 0, |d| {
                d.child(
                    div()
                        .absolute()
                        .top(px(3.0))
                        .right(px(6.0))
                        .font_family(style::mono())
                        .text_size(px(9.0))
                        .text_color(style::muted())
                        .child(shelved.to_string()),
                )
            });
        div()
            .id(app.id)
            .relative()
            .flex_none()
            .w(px(key))
            .rounded(px(key_r))
            .bg(style::cap())
            .pb(px(plinth))
            .cursor_pointer()
            // TE key travel: the face sinks 2px into its plinth while pressed (instant, no tween).
            .active(move |s| s.pt(px(2.0)).pb(px(plinth - 2.0)))
            .child(face)
            .child(
                div()
                    .absolute()
                    .top(px(key + plinth + 4.0))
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
            // The press is the key's alone: bubbling on, it reached the surface root's "a click nothing
            // else took closes the menu", which shut the window list the same press had just opened, so
            // the list never stayed up and a second press listed again instead of opening a new window.
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _e, _w, cx| {
                    this.press_app(app);
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            // A middle click always opens a new window.
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(move |this, _e, _w, cx| {
                    this.new_app_window(app);
                    cx.stop_propagation();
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

    /// A pressed app key (`key_press`): starts the app when it has no window, lists its windows in the
    /// dock menu when it has some, and opens a new window when pressed again while that list is up.
    fn press_app(&mut self, app: &'static App) {
        if app.id == "catalog" {
            self.toggle_launcher(crate::launcher::Mode::Apps);
            return;
        }
        let windows = self.running.windows_of(app.class);
        let listed = self.desk.menu.as_ref().is_some_and(|m| m.instances == Some(app.id));
        match key_press(windows.len(), !app.cmd.is_empty(), listed) {
            KeyPress::Launch => spawn(app.cmd),
            KeyPress::NewWindow => self.new_app_window(app),
            KeyPress::Raise => {
                if let Some(w) = windows.iter().find(|w| !w.minimized()).or(windows.first()) {
                    w.raise();
                }
            }
            KeyPress::List => {
                let items = instance_rows(&windows).into_iter().map(|(label, w)| crate::menu::Item::new(label, crate::menu::Action::Focus(w))).collect();
                self.open_menu(crate::desktop::Part::Dock, 0.0, 0.0, i18n::t(app.label_key).to_string(), items);
                if let Some(m) = self.desk.menu.as_mut() {
                    m.instances = Some(app.id);
                }
            }
        }
    }
}

impl Shell {
    /// A new window of a dock app (a second press on its key, or a middle click); its list closes.
    pub(crate) fn new_app_window(&mut self, app: &'static App) {
        let Some(cmd) = new_window_cmd(app) else { return };
        if self.desk.menu.as_ref().is_some_and(|m| m.instances == Some(app.id)) {
            self.desk.menu = None;
        }
        spawn(cmd);
    }
}

/// The command that opens one more window of a dock app: the browser is asked for a new window (a
/// plain `firefox` may only raise the running one); the others start another process. None for the
/// catalog key, which has no windows.
pub(crate) fn new_window_cmd(app: &App) -> Option<&'static str> {
    match app.id {
        "browser" => Some("firefox --new-window"),
        _ if app.cmd.is_empty() => None,
        _ => Some(app.cmd),
    }
}

/// What a press on an app key does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum KeyPress {
    Launch,
    /// Show the app's windows above the dock.
    List,
    /// The list was already up for this key.
    NewWindow,
    /// An app the dock cannot start again (no command) goes to its window.
    Raise,
}

pub(crate) fn key_press(windows: usize, launchable: bool, listed: bool) -> KeyPress {
    match (windows, launchable, listed) {
        (0, _, _) => KeyPress::Launch,
        (_, false, _) => KeyPress::Raise,
        (_, true, true) => KeyPress::NewWindow,
        (_, true, false) => KeyPress::List,
    }
}

/// An app's windows as rows of its list: "title · workspace" (a dash for a minimized one), shown
/// windows before minimized ones, in Hyprland's order otherwise.
pub(crate) fn instance_rows(windows: &[OpenWindow]) -> Vec<(String, OpenWindow)> {
    let mut rows: Vec<&OpenWindow> = windows.iter().collect();
    rows.sort_by_key(|w| w.minimized());
    rows.into_iter()
        .map(|w| {
            let title = if w.title.trim().is_empty() { w.class.as_str() } else { w.title.trim() };
            let place = if w.minimized() { "—" } else { w.workspace.as_str() };
            (format!("{title} · {place}"), w.clone())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{covered, focus_dispatch, focused_fullscreen, focused_window, instance_rows, key_press, new_window_cmd, rects, KeyPress, OpenWindow, Running, Snapshot, APPS};
    use serde_json::json;

    #[test]
    fn every_dock_key_is_a_dot_glyph_like_the_workspace_logos() {
        for app in APPS {
            let rows = super::glyph_rows(app.glyph).unwrap_or_else(|| panic!("{}: {} has no dot glyph", app.id, app.glyph));
            assert_eq!(app.rows(), rows);
            let lit: u32 = rows.iter().map(|r| r.count_ones()).sum();
            assert!((6..=40).contains(&lit), "{}: {lit} dots", app.id);
            let art: Vec<String> = rows.iter().map(|r| (0..7).map(|c| if r & (1 << (6 - c)) != 0 { '#' } else { '.' }).collect()).collect();
            println!("{}\n{}\n", app.id, art.join("\n"));
        }
        // The terminal is the workspace dropdown's `>_`.
        let term = APPS.iter().find(|a| a.id == "terminal").unwrap();
        assert_eq!(term.rows(), crate::bar::dotlogo::hand("terminal").unwrap());
    }

    #[test]
    fn windows_over_a_rect_of_the_dock_surface() {
        let mon = json!([{ "x": 0, "y": 0, "width": 1920, "height": 1080, "scale": 1.0, "activeWorkspace": { "id": 3 } }]);
        let clients = json!([
            { "workspace": { "id": 3 }, "at": [586, 78], "size": [840, 868], "mapped": true },
            { "workspace": { "id": 2 }, "at": [0, 0], "size": [1920, 1080], "mapped": true }]);
        let running = Running::new();
        *running.snap.lock().unwrap() = Snapshot { rects: rects(&mon, &clients), ..Default::default() };
        // The dock surface is 760 px tall at the bottom: its y 400 is the screen's 720.
        assert!(running.window_over((670.0, 400.0, 580.0, 182.0), 760.0));
        // Below the window's bottom edge (screen 946) and beside it: nothing over.
        assert!(!running.window_over((670.0, 630.0, 580.0, 50.0), 760.0));
        assert!(!running.window_over((1430.0, 400.0, 300.0, 182.0), 760.0));
    }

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

    #[test]
    fn fullscreen_is_the_focused_window() {
        assert!(focused_fullscreen(&json!([{ "focusHistoryID": 1, "fullscreen": 0 }, { "focusHistoryID": 0, "fullscreen": 2 }])));
        assert!(!focused_fullscreen(&json!([{ "focusHistoryID": 1, "fullscreen": 2 }, { "focusHistoryID": 0, "fullscreen": 0 }])));
    }

    #[test]
    fn an_app_key_launches_lists_then_opens_a_new_window() {
        assert_eq!(key_press(0, true, false), KeyPress::Launch);
        assert_eq!(key_press(0, true, true), KeyPress::Launch, "its last window closed under the list");
        assert_eq!(key_press(2, true, false), KeyPress::List);
        assert_eq!(key_press(1, true, true), KeyPress::NewWindow);
        assert_eq!(key_press(1, false, false), KeyPress::Raise);
    }

    #[test]
    fn a_second_press_on_a_listed_key_opens_a_new_window() {
        // The dock's press sequence with windows open: list, then a new window (the list closes), then
        // the list again. `listed` is what the menu holds after each press.
        let mut listed = false;
        let mut got = Vec::new();
        for _ in 0..3 {
            let press = key_press(2, true, listed);
            listed = press == KeyPress::List;
            got.push(press);
        }
        assert_eq!(got, vec![KeyPress::List, KeyPress::NewWindow, KeyPress::List]);
        // The press must not bubble to the surface root, whose "a click nothing else took closes the
        // menu" shut the list in the same press (it never stayed up for the second one).
        let src = include_str!("apps.rs");
        let at = src.find("this.press_app(app);").unwrap();
        assert!(src[at..at + 120].contains("cx.stop_propagation()"), "the app key keeps its press");
        assert!(src.contains("MouseButton::Middle"), "a middle click opens a new window");
    }

    #[test]
    fn a_new_window_command_for_every_key_that_has_windows() {
        for app in APPS {
            match app.id {
                "catalog" => assert_eq!(new_window_cmd(app), None),
                "browser" => assert_eq!(new_window_cmd(app), Some("firefox --new-window")),
                _ => assert_eq!(new_window_cmd(app), Some(app.cmd)),
            }
        }
    }

    #[test]
    fn the_window_list_names_title_and_workspace() {
        let w = |title: &str, ws: &str, address: &str| OpenWindow {
            class: "foot".into(),
            title: title.into(),
            address: address.into(),
            workspace: ws.into(),
            focus: 0,
            rect: (0.0, 0.0, 0.0, 0.0),
            pid: 0,
        };
        let rows = instance_rows(&[w("vim", "special:minimized", "0x1"), w(" ~/os ", "focus", "0x2"), w("", "work", "0x3")]);
        let got: Vec<(&str, &str)> = rows.iter().map(|(l, w)| (l.as_str(), w.address.as_str())).collect();
        assert_eq!(got, vec![("~/os · focus", "0x2"), ("foot · work", "0x3"), ("vim · —", "0x1")]);
    }

    #[test]
    fn raising_dispatches_a_focus_by_address() {
        assert_eq!(focus_dispatch("0x557401846b60").as_deref(), Some(r#"hl.dsp.focus({ window = "address:0x557401846b60" })"#));
        // Event addresses come without the 0x; the dispatch always has it.
        assert_eq!(focus_dispatch("557401846b60"), focus_dispatch("0x557401846b60"));
        for bad in ["", "0x", "0xzz", "0x1\" }) hl.dsp.exit() --", "class:foot"] {
            assert_eq!(focus_dispatch(bad), None, "{bad}");
        }
    }

    #[test]
    fn the_focused_window_is_on_a_shown_workspace() {
        let mon = json!([{ "activeWorkspace": { "id": 1 } }]);
        let clients = json!([
            { "class": "foot", "title": "a", "pid": 42, "workspace": { "id": 1, "name": "1" }, "focusHistoryID": 1 },
            { "class": "code", "title": "tile.rs", "pid": 7, "workspace": { "id": 1, "name": "1" }, "focusHistoryID": 0 }]);
        let w = focused_window(&mon, &clients).expect("focused");
        assert_eq!((w.class.as_str(), w.pid), ("code", 7));
        // On an empty workspace the window focused last (elsewhere) is not the focused one.
        assert!(focused_window(&json!([{ "activeWorkspace": { "id": 2 } }]), &clients).is_none());
    }
}
