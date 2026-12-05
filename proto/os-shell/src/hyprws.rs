//! The active Hyprland workspace (docs/workspaces.md 2.6), without the os-ws daemon: `j/activeworkspace`
//! on `.socket.sock` at start, then a thread reads `.socket2.sock` and forwards `workspacev2>>ID,NAME` over
//! a channel that the shared ticker drains, and flags windows that open, close, move or float and tile
//! again (the window read in apps.rs then runs at once). The socket error path retries every 2 s.
//!
//! The same thread keeps a `View` of every window (its workspace, place and focus order), the monitors
//! and the windows that asked for attention (`urgent>>`). A focus change re-reads the windows too (their
//! focus order moved) but does not flag them. Watchers (the top bar's window dots and workspace peek) are
//! woken when the view changes; nothing is polled.
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// This instance's socket folder (`$XDG_RUNTIME_DIR/hypr/<signature>`), if we run under Hyprland.
pub(crate) fn instance_dir() -> Option<PathBuf> {
    let sig = std::env::var("HYPRLAND_INSTANCE_SIGNATURE").ok()?;
    if sig.is_empty() || sig.len() > 128 || !sig.bytes().all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b)) {
        return None;
    }
    Some(PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?).join("hypr").join(sig))
}

/// One request on Hyprland's command socket; None without Hyprland or when it does not answer.
#[cfg(unix)]
pub(crate) fn request(cmd: &str) -> Option<String> {
    use std::io::{Read, Write};
    let mut s = std::os::unix::net::UnixStream::connect(instance_dir()?.join(".socket.sock")).ok()?;
    s.set_read_timeout(Some(Duration::from_secs(2))).ok();
    s.write_all(cmd.as_bytes()).ok()?;
    let mut out = String::new();
    s.read_to_string(&mut out).ok()?;
    Some(out)
}

#[cfg(not(unix))]
pub(crate) fn request(_cmd: &str) -> Option<String> {
    None
}

/// Parses an event line `workspacev2>>ID,NAME` into the workspace id.
pub fn parse_event(line: &str) -> Option<i64> {
    let rest = line.strip_prefix("workspacev2>>")?;
    rest.split(',').next()?.trim().parse().ok()
}

/// A window opened, closed, moved to another workspace, floated or tiled again, or went fullscreen or
/// back (the window read that knows whether the desktop is covered runs on these, apps.rs).
fn window_event(line: &str) -> bool {
    ["openwindow>>", "closewindow>>", "movewindowv2>>", "changefloatingmode>>", "fullscreen>>"].iter().any(|p| line.starts_with(p))
}

/// One window as the view keeps it.
#[derive(Clone, Debug, PartialEq)]
pub struct Win {
    /// "0x55d0…", as `j/clients` writes it.
    pub address: String,
    pub class: String,
    pub title: String,
    pub ws: i64,
    pub monitor: i64,
    /// x, y, width, height in Hyprland's layout coordinates (logical px).
    pub rect: (f32, f32, f32, f32),
    pub floating: bool,
    /// Hyprland's focus history: 0 is the focused window.
    pub focus: i64,
}

/// One monitor: its rect in layout coordinates (logical px) and its reserved edges [left, top, right, bottom].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Monitor {
    pub id: i64,
    pub rect: (f32, f32, f32, f32),
    pub reserved: [f32; 4],
    pub focused: bool,
    pub active_ws: i64,
}

/// The windows of a workspace as its tab shows them: how many, which one was focused last there, and
/// which ask for attention, in the order they sit on screen (left to right, then top to bottom).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Dots {
    pub n: usize,
    pub lit: Option<usize>,
    pub urgent: Vec<bool>,
}

/// Every window, the monitors and the windows that asked for attention.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct View {
    pub windows: Vec<Win>,
    pub monitors: Vec<Monitor>,
    /// Addresses of windows that asked for attention and have not been focused since.
    pub urgent: Vec<String>,
}

impl View {
    /// The windows on a workspace, in screen order (left to right, then top to bottom).
    pub fn on(&self, ws: i64) -> Vec<&Win> {
        let mut out: Vec<&Win> = self.windows.iter().filter(|w| w.ws == ws).collect();
        out.sort_by(|a, b| a.rect.0.total_cmp(&b.rect.0).then(a.rect.1.total_cmp(&b.rect.1)));
        out
    }

    pub fn dots(&self, ws: i64) -> Dots {
        let on = self.on(ws);
        let lit = on.iter().enumerate().min_by_key(|(_, w)| w.focus).map(|(i, _)| i);
        Dots { n: on.len(), lit, urgent: on.iter().map(|w| self.is_urgent(w)).collect() }
    }

    /// The window asked for attention and was not focused since.
    pub fn is_urgent(&self, w: &Win) -> bool {
        self.urgent.iter().any(|u| same_address(u, &w.address))
    }

    /// The monitor a workspace is on: the one showing it, else the one its windows are on, else the
    /// focused one.
    pub fn monitor_of(&self, ws: i64) -> Option<&Monitor> {
        let by_window = self.windows.iter().find(|w| w.ws == ws).map(|w| w.monitor);
        self.monitors
            .iter()
            .find(|m| m.active_ws == ws)
            .or_else(|| by_window.and_then(|id| self.monitors.iter().find(|m| m.id == id)))
            .or_else(|| self.monitors.iter().find(|m| m.focused))
            .or(self.monitors.first())
    }
}

/// Event addresses come without the "0x" that `j/clients` writes.
fn same_address(a: &str, b: &str) -> bool {
    a.trim_start_matches("0x").eq_ignore_ascii_case(b.trim_start_matches("0x"))
}

/// The mapped, visible windows on regular workspaces (special ones, such as the minimized windows', are
/// left out).
#[cfg(any(unix, test))]
fn windows(clients: &serde_json::Value) -> Vec<Win> {
    let f = |v: &serde_json::Value| v.as_f64().unwrap_or(0.0) as f32;
    let s = |v: &serde_json::Value| v.as_str().unwrap_or_default().to_string();
    clients
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or(&[])
        .iter()
        .filter(|c| c["mapped"].as_bool() != Some(false) && c["hidden"].as_bool() != Some(true))
        .filter_map(|c| {
            let ws = c["workspace"]["id"].as_i64().filter(|id| *id > 0)?;
            Some(Win {
                address: s(&c["address"]),
                class: s(&c["class"]),
                title: s(&c["title"]),
                ws,
                monitor: c["monitor"].as_i64().unwrap_or(0),
                rect: (f(&c["at"][0]), f(&c["at"][1]), f(&c["size"][0]), f(&c["size"][1])),
                floating: c["floating"].as_bool() == Some(true),
                focus: c["focusHistoryID"].as_i64().unwrap_or(i64::MAX),
            })
        })
        .collect()
}

/// The monitors in layout coordinates: a scaled monitor is its pixels over its scale, a rotated one
/// (odd transform) swaps width and height.
#[cfg(any(unix, test))]
fn monitors(v: &serde_json::Value) -> Vec<Monitor> {
    let f = |v: &serde_json::Value| v.as_f64().unwrap_or(0.0) as f32;
    v.as_array()
        .map(Vec::as_slice)
        .unwrap_or(&[])
        .iter()
        .map(|m| {
            let scale = f(&m["scale"]).max(0.1);
            let (w, h) = (f(&m["width"]) / scale, f(&m["height"]) / scale);
            let (w, h) = if m["transform"].as_i64().unwrap_or(0) % 2 == 1 { (h, w) } else { (w, h) };
            Monitor {
                id: m["id"].as_i64().unwrap_or(0),
                rect: (f(&m["x"]), f(&m["y"]), w, h),
                reserved: std::array::from_fn(|i| f(&m["reserved"][i])),
                focused: m["focused"].as_bool() == Some(true),
                active_ws: m["activeWorkspace"]["id"].as_i64().unwrap_or(0),
            }
        })
        .collect()
}

/// The size the shell's surfaces take: the focused monitor's (the first one's when none is), in
/// layout pixels; None when there is no usable monitor.
pub fn screen_of(monitors: &[Monitor]) -> Option<(f32, f32)> {
    monitors.iter().find(|m| m.focused).or(monitors.first()).map(|m| (m.rect.2, m.rect.3)).filter(|(w, h)| *w >= 1.0 && *h >= 1.0)
}

/// The focused monitor's size asked from Hyprland now (None without it). Wayland gives GPUI no
/// primary display, so this is how the shell learns the screen's size before its first frame.
#[cfg(unix)]
pub fn screen_now() -> Option<(f32, f32)> {
    let v = serde_json::from_str::<serde_json::Value>(&request("j/monitors")?).ok()?;
    screen_of(&monitors(&v))
}

#[cfg(not(unix))]
pub fn screen_now() -> Option<(f32, f32)> {
    None
}

/// What the event thread shares with the UI.
#[derive(Default)]
struct Shared {
    /// A window opened, closed, moved, floated or tiled since the UI last looked.
    windows: AtomicBool,
    /// The focused window changed since the UI last looked (a click on a window, Alt+Tab, ...).
    focus: AtomicBool,
    view: Mutex<View>,
    /// Woken when the view changes (one pending wake is enough: watchers read the whole view).
    watchers: Mutex<Vec<async_channel::Sender<()>>>,
}

impl Shared {
    /// Changes the view; wakes the watchers when it really changed.
    fn set_view(&self, f: impl FnOnce(&mut View)) {
        let mut view = self.view.lock().unwrap_or_else(|e| e.into_inner());
        let before = view.clone();
        f(&mut view);
        let v = &mut *view;
        v.urgent.retain(|u| v.windows.iter().any(|w| same_address(u, &w.address)));
        if *view != before {
            drop(view);
            self.watchers.lock().unwrap_or_else(|e| e.into_inner()).retain(|w| !matches!(w.try_send(()), Err(async_channel::TrySendError::Closed(_))));
        }
    }
}

/// Reads the windows (and, with `monitors`, the monitors) into the shared state.
#[cfg(unix)]
fn read_view(shared: &Shared, with_monitors: bool) {
    let json = |cmd: &str| request(cmd).and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok());
    let monitors = if with_monitors { json("j/monitors").map(|v| monitors(&v)) } else { None };
    let Some(clients) = json("j/clients") else { return };
    shared.set_view(|v| {
        v.windows = windows(&clients);
        if let Some(m) = monitors {
            v.monitors = m;
        }
    });
}

pub struct ActiveWs {
    /// None without Hyprland (every tile shows).
    pub id: Option<i64>,
    /// When the event of the last switch arrived (the desktop's slide starts that far into its spring,
    /// in step with Hyprland's).
    pub switched: Option<Instant>,
    rx: Option<Receiver<(i64, Instant)>>,
    shared: Arc<Shared>,
}

impl ActiveWs {
    pub fn start() -> Self {
        let shared = Arc::new(Shared::default());
        let Some(dir) = instance_dir() else { return Self { id: None, switched: None, rx: None, shared } };
        let id = request("j/activeworkspace")
            .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
            .and_then(|v| v["id"].as_i64());
        let (tx, rx) = crate::wake::channel();
        let events_shared = shared.clone();
        std::thread::spawn(move || events(dir.join(".socket2.sock"), tx, events_shared));
        Self { id, switched: None, rx: Some(rx), shared }
    }

    /// A window opened, closed, moved, floated or tiled since the last call.
    pub fn windows_changed(&self) -> bool {
        self.shared.windows.swap(false, Ordering::AcqRel)
    }

    /// The focused window changed since the last call.
    pub fn focus_changed(&self) -> bool {
        self.shared.focus.swap(false, Ordering::AcqRel)
    }

    /// The windows and monitors as of the last event.
    pub fn view(&self) -> View {
        self.shared.view.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Fires whenever the view changes.
    pub fn watch(&self) -> async_channel::Receiver<()> {
        let (tx, rx) = async_channel::bounded(1);
        self.shared.watchers.lock().unwrap_or_else(|e| e.into_inner()).push(tx);
        rx
    }

    /// The view for another thread (the rules engine, rules.rs).
    pub fn handle(&self) -> ViewHandle {
        ViewHandle(self.shared.clone())
    }

    /// Reads the windows and monitors again off the UI thread (a window resized by hand sends no event);
    /// watchers are woken if anything moved.
    pub fn refresh(&self) {
        #[cfg(unix)]
        if self.rx.is_some() {
            let shared = self.shared.clone();
            std::thread::spawn(move || read_view(&shared, true));
        }
    }

    /// Takes queued switches; true when the active workspace changed.
    pub fn poll(&mut self) -> bool {
        let Some(rx) = &self.rx else { return false };
        let mut changed = false;
        while let Ok((id, at)) = rx.try_recv() {
            if self.id != Some(id) {
                self.id = Some(id);
                self.switched = Some(at);
                changed = true;
            }
        }
        changed
    }
}

/// The windows and monitors for a thread other than the UI's: read them, and be woken when they change.
#[derive(Clone)]
pub struct ViewHandle(Arc<Shared>);

impl ViewHandle {
    pub fn view(&self) -> View {
        self.0.view.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn watch(&self) -> async_channel::Receiver<()> {
        let (tx, rx) = async_channel::bounded(1);
        self.0.watchers.lock().unwrap_or_else(|e| e.into_inner()).push(tx);
        rx
    }
}

/// What an event line asks the view to do.
#[derive(Debug, PartialEq)]
enum Change {
    /// Read the windows again and flag them.
    Windows,
    /// The focus moved: read the windows again (their focus order) and forget that this one asked for
    /// attention.
    Focus(String),
    Urgent(String),
    Monitors,
}

fn change(line: &str) -> Option<Change> {
    if window_event(line) {
        return Some(Change::Windows);
    }
    if let Some(addr) = line.strip_prefix("activewindowv2>>") {
        return Some(Change::Focus(addr.trim().to_string()));
    }
    if let Some(addr) = line.strip_prefix("urgent>>") {
        return Some(Change::Urgent(addr.trim().to_string()));
    }
    ["monitoradded", "monitorremoved", "configreloaded"].iter().any(|p| line.starts_with(p)).then_some(Change::Monitors)
}

#[cfg(unix)]
fn events(path: PathBuf, tx: crate::wake::Sender<(i64, Instant)>, shared: Arc<Shared>) {
    use std::io::{BufRead, BufReader};
    loop {
        if let Ok(stream) = std::os::unix::net::UnixStream::connect(&path) {
            // Connected (at start, or after the compositor came back): the windows as they are now.
            read_view(&shared, true);
            shared.windows.store(true, Ordering::Release);
            for line in BufReader::new(stream).lines() {
                let Ok(line) = line else { break };
                // A new window takes the creation cue once it is laid out (cue.rs).
                crate::cue::window_opened(&line);
                match change(&line) {
                    Some(Change::Windows) => {
                        read_view(&shared, false);
                        shared.windows.store(true, Ordering::Release);
                    }
                    Some(Change::Focus(addr)) => {
                        shared.focus.store(true, Ordering::Release);
                        shared.set_view(|v| v.urgent.retain(|u| !same_address(u, &addr)));
                        read_view(&shared, false);
                    }
                    Some(Change::Urgent(addr)) => shared.set_view(|v| {
                        if !v.urgent.iter().any(|u| same_address(u, &addr)) {
                            v.urgent.push(addr);
                        }
                    }),
                    Some(Change::Monitors) => read_view(&shared, true),
                    None => {}
                }
                if let Some(id) = parse_event(&line) {
                    // Queued before the view changes: the watchers it wakes (the desktop's switch) find it.
                    if tx.send((id, Instant::now())).is_err() {
                        return;
                    }
                    // The monitor shows another workspace now.
                    shared.set_view(|v| {
                        if let Some(m) = v.monitors.iter_mut().find(|m| m.focused) {
                            m.active_ws = id;
                        }
                    });
                }
            }
        }
        // The compositor went away (or restarts its socket): try again.
        std::thread::sleep(Duration::from_secs(2));
    }
}

#[cfg(not(unix))]
fn events(_path: PathBuf, _tx: crate::wake::Sender<(i64, Instant)>, _shared: Arc<Shared>) {}

/// The workspace a click in the top bar switched to, and when: that switch needs no Island hint.
static CLICKED: Mutex<Option<(i64, Instant)>> = Mutex::new(None);

pub(crate) fn mark_click(ws: i64) {
    *CLICKED.lock().unwrap_or_else(|e| e.into_inner()) = Some((ws, Instant::now()));
}

/// The switch to `ws` came from a click in the top bar in the last 2 s (asked once per click).
pub fn clicked(ws: i64) -> bool {
    let mut c = CLICKED.lock().unwrap_or_else(|e| e.into_inner());
    match *c {
        Some((id, at)) if id == ws && at.elapsed() < Duration::from_secs(2) => {
            *c = None;
            true
        }
        _ => false,
    }
}

/// Switches to an intent workspace by id (names would create a second workspace, section 2.3).
pub fn focus(index: i64) {
    if !(1..=9).contains(&index) {
        return;
    }
    mark_click(index);
    std::thread::spawn(move || {
        if request(&format!("dispatch hl.dsp.focus({{ workspace = {index} }})")).map(|r| r.trim() == "ok") != Some(true) {
            log::warn!("[ws] focus workspace {index} failed");
        }
    });
}

/// Goes to a window (Hyprland switches to its workspace; the pointer stays, the window blooms), from a
/// click in the top bar (navigate.rs).
pub fn focus_window(w: &Win) {
    if !w.address.trim_start_matches("0x").bytes().all(|b| b.is_ascii_hexdigit()) {
        return;
    }
    mark_click(w.ws);
    crate::navigate::go(&w.address);
}

/// The cursor in layout coordinates (`j/cursorpos`); blocks on the socket (worker threads only).
pub(crate) fn cursor() -> Option<(f32, f32)> {
    let v: serde_json::Value = serde_json::from_str(&request("j/cursorpos")?).ok()?;
    Some((v["x"].as_f64()? as f32, v["y"].as_f64()? as f32))
}

/// Every window as Hyprland has it now (a floating window moved by hand sends no event, so the view's
/// rects can be old); blocks on the socket (worker threads only).
#[cfg(unix)]
pub(crate) fn read_windows() -> Option<Vec<Win>> {
    Some(windows(&serde_json::from_str(&request("j/clients")?).ok()?))
}

#[cfg(not(unix))]
pub(crate) fn read_windows() -> Option<Vec<Win>> {
    None
}

/// Every monitor as Hyprland has it now (worker threads only).
#[cfg(unix)]
pub(crate) fn read_monitors() -> Option<Vec<Monitor>> {
    Some(monitors(&serde_json::from_str(&request("j/monitors")?).ok()?))
}

#[cfg(not(unix))]
pub(crate) fn read_monitors() -> Option<Vec<Monitor>> {
    None
}

/// The gap a floating window keeps under the top bar: the layout's outer gap.
pub const TOP_GAP: f32 = 20.0;

/// How far down a floating window must go so its top is not under the bar (its monitor's reserved top
/// edge): the window is grabbed by its title area, and one dropped under the bar could not be grabbed
/// again. None when it is clear of the bar or not floating.
pub fn below_bar(w: &Win, monitors: &[Monitor]) -> Option<f32> {
    if !w.floating {
        return None;
    }
    let m = monitors.iter().find(|m| m.id == w.monitor)?;
    let top = m.rect.1 + m.reserved[1];
    (w.rect.1 < top).then(|| top + TOP_GAP - w.rect.1)
}

/// Moves a window down by `dy` (Hyprland animates the move).
pub fn nudge_down(w: &Win, dy: f32) {
    if w.address.is_empty() || !w.address.trim_start_matches("0x").bytes().all(|b| b.is_ascii_hexdigit()) {
        return;
    }
    let c = format!("dispatch hl.dsp.window.move({{ window = \"address:{}\", x = 0, y = {}, relative = true }})", w.address, dy.round() as i64);
    std::thread::spawn(move || {
        if request(&c).map(|r| r.trim() == "ok") != Some(true) {
            log::warn!("[ws] {c} failed");
        }
    });
}

/// The window on top at `(x, y)` among the shown workspaces: floating ones lie over tiled ones, and of
/// two that overlap the one focused more recently is on top.
pub fn window_at(windows: &[Win], shown: &[i64], (x, y): (f32, f32)) -> Option<Win> {
    windows
        .iter()
        .filter(|w| shown.contains(&w.ws) && x >= w.rect.0 && x < w.rect.0 + w.rect.2 && y >= w.rect.1 && y < w.rect.1 + w.rect.3)
        .min_by_key(|w| (!w.floating, w.focus))
        .cloned()
}

/// Sends a window to another workspace and stays here; a floating one is centred there (it was let go
/// over the top bar).
pub fn send_window(w: &Win, ws: i64) {
    if !(1..=9).contains(&ws) || w.address.is_empty() || !w.address.trim_start_matches("0x").bytes().all(|b| b.is_ascii_hexdigit()) {
        return;
    }
    let sel = format!("address:{}", w.address);
    let mut cmds = vec![format!("dispatch hl.dsp.window.move({{ window = \"{sel}\", workspace = {ws}, follow = false }})")];
    if w.floating {
        cmds.push(format!("dispatch hl.dsp.window.center({{ window = \"{sel}\" }})"));
    }
    std::thread::spawn(move || {
        for c in cmds {
            if request(&c).map(|r| r.trim() == "ok") != Some(true) {
                log::warn!("[ws] {c} failed");
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::{change, monitors, parse_event, screen_of, Monitor, window_at, window_event, windows, Change, Dots, View};
    use serde_json::json;

    #[test]
    fn a_floating_window_under_the_bar_comes_down_to_just_below_it() {
        let m = super::Monitor { id: 0, rect: (0.0, 0.0, 1920.0, 1080.0), reserved: [0.0, 44.0, 0.0, 0.0], focused: true, active_ws: 1 };
        let mut w = super::Win { address: "0x1f".into(), class: String::new(), title: String::new(), ws: 1, monitor: 0, rect: (100.0, 10.0, 800.0, 600.0), floating: true, focus: 0 };
        assert_eq!(super::below_bar(&w, &[m]), Some(44.0 + super::TOP_GAP - 10.0));
        w.rect.1 = -200.0;
        assert_eq!(super::below_bar(&w, &[m]), Some(44.0 + super::TOP_GAP + 200.0));
        w.rect.1 = 44.0;
        assert_eq!(super::below_bar(&w, &[m]), None);
        w.rect.1 = 10.0;
        w.floating = false;
        assert_eq!(super::below_bar(&w, &[m]), None);
    }

    #[test]
    fn workspace_events() {
        assert_eq!(parse_event("workspacev2>>3,fun"), Some(3));
        assert_eq!(parse_event("workspacev2>>1,work,extra"), Some(1));
        assert_eq!(parse_event("workspace>>3"), None);
        assert_eq!(parse_event("workspacev2>>x,fun"), None);
        assert_eq!(parse_event("activewindowv2>>55d0"), None);
        assert!(window_event("openwindow>>55d0,1,foot,foot") && window_event("closewindow>>55d0"));
        assert!(window_event("changefloatingmode>>55d0,1"), "Super+V floats a window");
        assert!(!window_event("activewindowv2>>55d0") && !window_event("workspacev2>>1,work"));
    }

    #[test]
    fn view_events() {
        assert_eq!(change("openwindow>>55d0,1,foot,foot"), Some(Change::Windows));
        assert_eq!(change("activewindowv2>>55d0"), Some(Change::Focus("55d0".into())));
        assert_eq!(change("urgent>>77a0"), Some(Change::Urgent("77a0".into())));
        assert_eq!(change("monitoraddedv2>>1,DP-1,desc"), Some(Change::Monitors));
        assert_eq!(change("workspacev2>>2,focus"), None);
        assert_eq!(change("activewindow>>foot,title"), None, "only the v2 event carries the address");
    }

    #[test]
    fn window_dots_follow_screen_order_focus_and_attention() {
        let clients = json!([
            { "address": "0x30", "class": "firefox", "workspace": { "id": 1 }, "at": [960, 60], "size": [950, 1010], "focusHistoryID": 2 },
            { "address": "0x10", "class": "foot", "workspace": { "id": 1 }, "at": [10, 60], "size": [940, 500], "focusHistoryID": 4 },
            { "address": "0x20", "class": "foot", "workspace": { "id": 1 }, "at": [10, 570], "size": [940, 500], "focusHistoryID": 3 },
            { "address": "0x40", "class": "mpv", "workspace": { "id": 2 }, "at": [0, 0], "size": [1920, 1080], "focusHistoryID": 0 },
            { "address": "0x50", "class": "os-files", "workspace": { "id": -99, "name": "special:minimized" }, "at": [0, 0], "size": [9, 9] },
            { "address": "0x60", "class": "ghost", "workspace": { "id": 1 }, "mapped": false, "at": [0, 0], "size": [9, 9] }]);
        let mut view = View { windows: windows(&clients), ..View::default() };
        assert_eq!(view.windows.len(), 4, "unmapped windows and special workspaces are left out");
        let order: Vec<&str> = view.on(1).iter().map(|w| w.address.as_str()).collect();
        assert_eq!(order, ["0x10", "0x20", "0x30"], "left to right, then top to bottom");
        assert_eq!(view.dots(1), Dots { n: 3, lit: Some(2), urgent: vec![false; 3] }, "the window focused last there is lit");
        view.urgent.push("20".into());
        assert_eq!(view.dots(1).urgent, [false, true, false], "event addresses have no 0x");
        assert_eq!(view.dots(3), Dots::default());
    }

    #[test]
    fn the_window_under_the_pointer_is_the_one_on_top() {
        let clients = json!([
            { "address": "0x1", "class": "firefox", "workspace": { "id": 2 }, "at": [0, 56], "size": [1920, 900], "focusHistoryID": 0 },
            { "address": "0x2", "class": "foot", "workspace": { "id": 2 }, "at": [400, 300], "size": [600, 400], "floating": true, "focusHistoryID": 3 },
            { "address": "0x3", "class": "mpv", "workspace": { "id": 2 }, "at": [500, 350], "size": [300, 200], "floating": true, "focusHistoryID": 1 },
            { "address": "0x4", "class": "foot", "workspace": { "id": 1 }, "at": [0, 56], "size": [1920, 900], "focusHistoryID": 2 }]);
        let w = windows(&clients);
        let at = |x: f32, y: f32| window_at(&w, &[2], (x, y)).map(|w| w.address);
        assert_eq!(at(100.0, 100.0).as_deref(), Some("0x1"), "the tiled window");
        assert_eq!(at(450.0, 320.0).as_deref(), Some("0x2"), "a floating window lies over the tiled one");
        assert_eq!(at(600.0, 400.0).as_deref(), Some("0x3"), "of two floating windows, the one focused last");
        assert_eq!(at(100.0, 20.0), None, "the top bar is no window");
        assert_eq!(window_at(&w, &[3], (100.0, 100.0)), None, "only shown workspaces");
    }

    #[test]
    fn the_screen_is_the_focused_monitor() {
        let m = |id: i64, w: f32, focused: bool| Monitor { id, rect: (0.0, 0.0, w, 768.0), reserved: [0.0; 4], focused, active_ws: 1 };
        assert_eq!(screen_of(&[m(0, 1920.0, false), m(1, 1024.0, true)]), Some((1024.0, 768.0)));
        assert_eq!(screen_of(&[m(0, 1280.0, false)]), Some((1280.0, 768.0)), "none focused: the first");
        assert_eq!(screen_of(&[]), None);
        assert_eq!(screen_of(&[m(0, 0.0, true)]), None);
    }

    #[test]
    fn monitors_in_layout_coordinates() {
        let m = monitors(&json!([
            { "id": 0, "x": 0, "y": 0, "width": 2880, "height": 1800, "scale": 2.0, "transform": 0, "focused": true, "activeWorkspace": { "id": 1 }, "reserved": [0, 56, 0, 0] },
            { "id": 1, "x": 1440, "y": 0, "width": 1920, "height": 1080, "scale": 1.0, "transform": 1, "activeWorkspace": { "id": 2 } }]));
        assert_eq!(m[0].rect, (0.0, 0.0, 1440.0, 900.0));
        assert_eq!(m[0].reserved, [0.0, 56.0, 0.0, 0.0]);
        assert_eq!(m[1].rect, (1440.0, 0.0, 1080.0, 1920.0), "a rotated monitor swaps its sides");
        let view = View { monitors: m, ..View::default() };
        assert_eq!(view.monitor_of(2).map(|m| m.id), Some(1));
        assert_eq!(view.monitor_of(5).map(|m| m.id), Some(0), "an empty workspace opens on the focused monitor");
    }
}
