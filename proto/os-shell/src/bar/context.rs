//! Contextual modules: keys in the bar's right group that exist only while they have something to say.
//!
//! - **Microphone in use**: PipeWire's recording streams (`pactl subscribe` source-output events, then
//!   one `pactl -f json` read; monitor sources and level meters do not count).
//! - **Camera in use**: inotify on `/dev/video*` (opened, closed, plugged); on an event the processes
//!   holding a camera are looked up in `/proc`, and while one is held that check repeats every 2 s.
//! - **Screen or window shared**: Hyprland's `screencast>>` event (a recording made with os-ctl rec has
//!   its own key and is not shown twice).
//! - **Keyboard layout**: only with more than one layout configured; `activelayout>>` and
//!   `configreloaded` re-read `j/devices`. A click switches to the next layout.
//! - **Keep awake**: a `systemd-inhibit --what=idle` lock that hypridle honours, switched in the power
//!   dropdown. Its child reads our pipe, so the lock ends when the shell does.
//!
//! Every source waits on an event; nothing runs while nothing is in use.
use super::panels::nothing;
use super::ui::{dim, glyph, key, Rows};
use super::{follow, has, run, Hub, Status};
use crate::topbar::{Bar, Module};
use crate::{hyprws, i18n, style};
use gpui::{div, prelude::*, px, AnyElement, Context, MouseButton};
use os_ui::icons::tip;
use serde_json::Value;
use std::process::{ChildStdin, Command, Stdio};
use std::sync::Mutex;
use std::time::Duration;

/// Microphone: a capsule in a cradle on a stand.
///
/// . . # # # . .
/// . . # # # . .
/// # . # # # . #
/// # . # # # . #
/// . # . . . # .
/// . . # # # . .
/// . . . # . . .
const MIC: Rows = [0b0011100, 0b0011100, 0b1011101, 0b1011101, 0b0100010, 0b0011100, 0b0001000];
/// Camera: a body and a lens hood.
///
/// . . . . . . .
/// # # # # . . .
/// # # # # . # #
/// # # # # # # #
/// # # # # . # #
/// # # # # . . .
/// . . . . . . .
const CAMERA: Rows = [0b0000000, 0b1111000, 0b1111011, 0b1111111, 0b1111011, 0b1111000, 0b0000000];
/// Shared screen: a display with an arrow going up out of it.
///
/// # # # # # # #
/// # . . # . . #
/// # . # # # . #
/// # . . # . . #
/// # # # # # # #
/// . . . # . . .
/// . . # # # . .
const SCREEN: Rows = [0b1111111, 0b1001001, 0b1011101, 0b1001001, 0b1111111, 0b0001000, 0b0011100];
/// Keyboard: a row of keys over a space bar.
///
/// . . . . . . .
/// # # # # # # #
/// # . # . # . #
/// # . . . . . #
/// # . # # # . #
/// # # # # # # #
/// . . . . . . .
const KEYBOARD: Rows = [0b0000000, 0b1111111, 0b1010101, 0b1000001, 0b1011101, 0b1111111, 0b0000000];
/// Keep awake: a cup with steam.
///
/// . # . # . . .
/// # . # . . . .
/// . . . . . . .
/// # # # # # . .
/// # # # # # . #
/// # # # # # # .
/// . # # # . . .
const CUP: Rows = [0b0101000, 0b1010000, 0b0000000, 0b1111100, 0b1111101, 0b1111110, 0b0111000];

/// What is being shared.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Cast {
    Screen,
    Window,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Signals {
    /// Apps recording from a microphone.
    pub mic: Vec<String>,
    /// Processes holding a camera.
    pub camera: Vec<String>,
    pub cast: Option<Cast>,
    /// The active keyboard layout ("TR"), only with more than one configured.
    pub layout: Option<String>,
    /// The keep-awake lock is held.
    pub awake: bool,
}

pub fn start(hub: Hub) {
    start_mic(hub.clone());
    start_camera(hub.clone());
    start_hyprland(hub);
}

// ----- microphone ------------------------------------------------------------------------------------

/// The apps with a recording stream on a real source (not a sink's monitor, not a level meter).
fn mic_apps(outputs: &Value, sources: &Value) -> Vec<String> {
    let monitors: Vec<i64> = sources
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or(&[])
        .iter()
        .filter(|s| s["name"].as_str().map_or(false, |n| n.ends_with(".monitor")))
        .filter_map(|s| s["index"].as_i64())
        .collect();
    let mut apps: Vec<String> = outputs
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or(&[])
        .iter()
        .filter(|o| !o["source"].as_i64().map_or(false, |s| monitors.contains(&s)))
        .filter(|o| !o["properties"]["media.name"].as_str().map_or(false, |m| m.eq_ignore_ascii_case("peak detect")))
        .map(|o| {
            let p = &o["properties"];
            p["application.name"].as_str().or(p["application.process.binary"].as_str()).unwrap_or("?").to_string()
        })
        .collect();
    apps.sort();
    apps.dedup();
    apps
}

fn read_mic(hub: &Hub) {
    let json = |what: &str| run("pactl", &["-f", "json", "list", what]).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok());
    let Some(outputs) = json("source-outputs") else { return };
    let apps = if outputs.as_array().map_or(true, Vec::is_empty) { Vec::new() } else { mic_apps(&outputs, &json("sources").unwrap_or(Value::Null)) };
    hub.update(|s| std::mem::replace(&mut s.signals.mic, apps.clone()) != apps);
}

fn start_mic(hub: Hub) {
    if !has("pactl") {
        return;
    }
    std::thread::spawn(move || {
        read_mic(&hub);
        follow("pactl", &["subscribe"], move |line| {
            if line.contains("source-output") {
                read_mic(&hub);
            }
            true
        });
    });
}

// ----- camera ----------------------------------------------------------------------------------------

/// A process holding a camera, by its command name; the session manager only probes devices.
fn camera_holder(comm: &str) -> Option<String> {
    (comm != "wireplumber").then(|| comm.to_string())
}

/// The processes (of this user: others' fds cannot be read) that hold a `/dev/video*` open.
fn camera_holders() -> Vec<String> {
    let me = std::process::id().to_string();
    let mut out: Vec<String> = std::fs::read_dir("/proc")
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let pid = e.file_name().into_string().ok().filter(|p| p.bytes().all(|b| b.is_ascii_digit()) && *p != me)?;
            let holds = std::fs::read_dir(format!("/proc/{pid}/fd"))
                .ok()?
                .flatten()
                .any(|fd| std::fs::read_link(fd.path()).map_or(false, |l| l.to_string_lossy().starts_with("/dev/video")));
            holds.then(|| std::fs::read_to_string(format!("/proc/{pid}/comm")).ok()).flatten()
        })
        .filter_map(|comm| camera_holder(comm.trim()))
        .collect();
    out.sort();
    out.dedup();
    out
}

#[cfg(target_os = "linux")]
fn start_camera(hub: Hub) {
    std::thread::spawn(move || {
        // SAFETY: plain inotify and poll calls on a descriptor this thread owns; the buffer outlives
        // every read and events are parsed within the bytes read.
        unsafe {
            let fd = libc::inotify_init1(libc::IN_CLOEXEC);
            if fd < 0 {
                return;
            }
            let watch = |path: &str, mask: u32| {
                let c = std::ffi::CString::new(path).expect("no NUL in a /dev path");
                libc::inotify_add_watch(fd, c.as_ptr(), mask);
            };
            let device_mask = libc::IN_OPEN | libc::IN_CLOSE_WRITE | libc::IN_CLOSE_NOWRITE;
            watch("/dev", libc::IN_CREATE);
            let videos = || std::fs::read_dir("/dev").into_iter().flatten().flatten().filter_map(|e| e.file_name().into_string().ok()).filter(|n| n.starts_with("video"));
            for name in videos() {
                watch(&format!("/dev/{name}"), device_mask);
            }
            let mut buf = [0u8; 4096];
            loop {
                let holders = camera_holders();
                let held = !holders.is_empty();
                hub.update(|s| std::mem::replace(&mut s.signals.camera, holders.clone()) != holders);
                // Idle: wait for an event. Held: look again every 2 s too (a process that dies closes
                // its fds without our noticing which one held the camera).
                let mut p = libc::pollfd { fd, events: libc::POLLIN, revents: 0 };
                if libc::poll(&mut p, 1, if held { 2000 } else { -1 }) < 0 {
                    std::thread::sleep(Duration::from_secs(2));
                    continue;
                }
                if p.revents & libc::POLLIN == 0 {
                    continue;
                }
                let n = libc::read(fd, buf.as_mut_ptr().cast(), buf.len());
                let mut at = 0usize;
                while n > 0 && at + std::mem::size_of::<libc::inotify_event>() <= n as usize {
                    let ev = std::ptr::read_unaligned(buf.as_ptr().add(at).cast::<libc::inotify_event>());
                    let name_at = at + std::mem::size_of::<libc::inotify_event>();
                    let name_end = (name_at + ev.len as usize).min(n as usize);
                    if ev.mask & libc::IN_CREATE != 0 {
                        let name = String::from_utf8_lossy(&buf[name_at..name_end]).trim_end_matches('\0').to_string();
                        if name.starts_with("video") {
                            watch(&format!("/dev/{name}"), device_mask);
                        }
                    }
                    at = name_end;
                }
                // Settle: an app opens a camera several times while it starts.
                std::thread::sleep(Duration::from_millis(150));
            }
        }
    });
}

#[cfg(not(target_os = "linux"))]
fn start_camera(_hub: Hub) {}

// ----- Hyprland: screen share, keyboard layout -------------------------------------------------------

/// A `screencast>>STATE,OWNER` line: Some(None) when sharing stopped.
fn cast_event(line: &str) -> Option<Option<Cast>> {
    let rest = line.strip_prefix("screencast>>")?;
    let mut parts = rest.split(',');
    let on = parts.next()?.trim() == "1";
    let owner = parts.next().map(str::trim);
    Some(on.then(|| if owner == Some("1") { Cast::Window } else { Cast::Screen }))
}

/// The main keyboard's active layout, when it has more than one ("tr,us" → "TR" or "US").
fn active_layout(devices: &Value) -> Option<String> {
    let keyboards = devices["keyboards"].as_array()?;
    let kb = keyboards.iter().find(|k| k["main"].as_bool() == Some(true)).or(keyboards.first())?;
    let layouts: Vec<&str> = kb["layout"].as_str()?.split(',').map(str::trim).filter(|l| !l.is_empty()).collect();
    if layouts.len() < 2 {
        return None;
    }
    let i = kb["active_layout_index"].as_u64().map(|i| i as usize).filter(|i| *i < layouts.len()).unwrap_or(0);
    Some(layouts[i].to_uppercase())
}

fn read_layout(hub: &Hub) {
    let layout = hyprws::request("j/devices").and_then(|t| serde_json::from_str::<Value>(&t).ok()).and_then(|v| active_layout(&v));
    hub.update(|s| std::mem::replace(&mut s.signals.layout, layout.clone()) != layout);
}

#[cfg(unix)]
fn start_hyprland(hub: Hub) {
    use std::io::{BufRead, BufReader};
    let Some(dir) = hyprws::instance_dir() else { return };
    std::thread::spawn(move || loop {
        if let Ok(stream) = std::os::unix::net::UnixStream::connect(dir.join(".socket2.sock")) {
            read_layout(&hub);
            for line in BufReader::new(stream).lines() {
                let Ok(line) = line else { break };
                if let Some(cast) = cast_event(&line) {
                    hub.update(|s| std::mem::replace(&mut s.signals.cast, cast) != cast);
                } else if line.starts_with("activelayout>>") || line.starts_with("configreloaded") {
                    read_layout(&hub);
                }
            }
        }
        std::thread::sleep(Duration::from_secs(2));
    });
}

#[cfg(not(unix))]
fn start_hyprland(_hub: Hub) {}

/// Switches every keyboard to its next layout (Hyprland answers with `activelayout>>`).
fn next_layout() {
    std::thread::spawn(|| {
        if hyprws::request("switchxkblayout all next").map(|r| r.trim() == "ok") != Some(true) {
            log::warn!("[bar] switching the keyboard layout failed");
        }
    });
}

// ----- keep awake ------------------------------------------------------------------------------------

/// The keep-awake lock's pipe and its number: dropping the pipe ends the lock (its child reads to end
/// of file). The number tells a finished lock's waiter whether a newer lock took its place.
static AWAKE: Mutex<(u64, Option<ChildStdin>)> = Mutex::new((0, None));

/// Takes or releases the keep-awake lock.
pub fn set_awake(hub: &Hub, on: bool) {
    let mut held = AWAKE.lock().unwrap_or_else(|e| e.into_inner());
    if !on {
        // The child sees the end of its input, exits, and the waiter below reports it.
        held.1.take();
        return;
    }
    if held.1.is_some() {
        return;
    }
    let child = Command::new("systemd-inhibit")
        .args(["--what=idle", "--who=os-shell", "--why=Keep awake (top bar)", "--mode=block", "cat"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    let Ok(mut child) = child else {
        log::warn!("[bar] systemd-inhibit did not start");
        return;
    };
    held.0 += 1;
    held.1 = child.stdin.take();
    let n = held.0;
    drop(held);
    hub.update(|s| !std::mem::replace(&mut s.signals.awake, true));
    let hub = hub.clone();
    std::thread::spawn(move || {
        let _ = child.wait();
        // Released by the key, or the lock ended by itself (no logind): either way it is off now.
        let mut held = AWAKE.lock().unwrap_or_else(|e| e.into_inner());
        if held.0 == n {
            held.1.take();
            drop(held);
            hub.update(|s| std::mem::replace(&mut s.signals.awake, false));
        }
    });
}

// ----- the keys --------------------------------------------------------------------------------------

impl Bar {
    /// The contextual modules that have something to say now. `recording`: os-ctl rec runs (its own key
    /// shows it, so a share is not shown twice).
    pub(crate) fn context_modules(&self, st: &Status, recording: bool, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let s = &st.signals;
        let named = |key: &'static str, who: &[String]| if who.is_empty() { i18n::t(key).to_string() } else { format!("{}: {}", i18n::t(key), who.join(", ")) };
        let mut out = Vec::new();
        if let Some(cast) = s.cast.filter(|_| !recording) {
            let what = if cast == Cast::Window { "ctx_window" } else { "ctx_screen" };
            out.push(signal_key("ctx-cast", SCREEN, None, i18n::t(what).to_string()).into_any_element());
        }
        if !s.mic.is_empty() {
            out.push(
                signal_key("ctx-mic", MIC, None, named("ctx_mic", &s.mic))
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, cx.listener(|bar, _, window, cx| {
                        cx.stop_propagation();
                        bar.toggle(Module::Sound, window, cx);
                    }))
                    .into_any_element(),
            );
        }
        if !s.camera.is_empty() {
            out.push(signal_key("ctx-camera", CAMERA, None, named("ctx_camera", &s.camera)).into_any_element());
        }
        if let Some(layout) = &s.layout {
            out.push(
                signal_key("ctx-layout", KEYBOARD, Some(layout.clone()), i18n::t("ctx_layout").to_string())
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                        cx.stop_propagation();
                        next_layout();
                    })
                    .into_any_element(),
            );
        }
        if s.awake {
            out.push(
                signal_key("ctx-awake", CUP, None, i18n::t("ctx_awake").to_string())
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, cx.listener(|bar, _, _, cx| {
                        cx.stop_propagation();
                        set_awake(&bar.hub, false);
                    }))
                    .into_any_element(),
            );
        }
        out
    }

    /// KEEP AWAKE in the power dropdown's header: pressed in while the lock is held.
    pub(crate) fn caffeine_key(&self, cx: &mut Context<Self>) -> AnyElement {
        if !has("systemd-inhibit") {
            return nothing();
        }
        let on = self.hub.read().signals.awake;
        key("power-awake", i18n::t("ctx_awake_key"), on)
            .on_mouse_down(MouseButton::Left, cx.listener(move |bar, _, _, cx| {
                set_awake(&bar.hub, !on);
                cx.notify();
            }))
            .into_any_element()
    }
}

/// A contextual key: its glyph lit, an optional short value, a tooltip.
fn signal_key(id: &'static str, rows: Rows, text: Option<String>, tooltip: String) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .h(px(30.0))
        .px(px(9.0))
        .rounded(px(10.0))
        .flex()
        .items_center()
        .gap(px(7.0))
        .hover(|s| s.bg(style::key_hover()))
        .tooltip(tip(tooltip))
        .child(glyph(rows, rows, style::text(), dim()))
        .children(text.map(|t| div().font_family(style::mono()).text_size(px(11.0)).text_color(style::text()).child(t)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn glyphs_fit_seven_bits() {
        for rows in [MIC, CAMERA, SCREEN, KEYBOARD, CUP] {
            assert!(rows.iter().all(|r| r & 0x80 == 0) && rows.iter().any(|r| *r != 0));
        }
    }

    #[test]
    fn mic_counts_real_sources_only() {
        let sources = json!([{ "index": 50, "name": "alsa_input.pci.analog-stereo" }, { "index": 51, "name": "alsa_output.pci.analog-stereo.monitor" }]);
        let outputs = json!([
            { "source": 50, "properties": { "application.name": "Firefox" } },
            { "source": 50, "properties": { "application.process.binary": "arecord" } },
            { "source": 50, "properties": { "application.name": "Firefox" } },
            { "source": 51, "properties": { "application.name": "OBS" } },
            { "source": 50, "properties": { "application.name": "Volume Control", "media.name": "Peak detect" } }]);
        assert_eq!(mic_apps(&outputs, &sources), ["Firefox", "arecord"]);
        assert!(mic_apps(&json!([]), &sources).is_empty());
    }

    #[test]
    fn screencast_events() {
        assert_eq!(cast_event("screencast>>1,0"), Some(Some(Cast::Screen)));
        assert_eq!(cast_event("screencast>>1,1"), Some(Some(Cast::Window)));
        assert_eq!(cast_event("screencast>>0,0"), Some(None));
        assert_eq!(cast_event("activelayout>>kb,Turkish"), None);
    }

    #[test]
    fn layout_only_with_several() {
        let kb = |layout: &str, extra: Value| {
            let mut k = json!({ "name": "at-translated-set-2-keyboard", "layout": layout, "active_keymap": "Turkish", "main": true });
            if let (Some(k), Some(e)) = (k.as_object_mut(), extra.as_object()) {
                k.extend(e.clone());
            }
            json!({ "keyboards": [ { "name": "power-button", "layout": "us", "main": false }, k ] })
        };
        assert_eq!(active_layout(&kb("tr", json!({}))), None);
        assert_eq!(active_layout(&kb("tr,us", json!({}))), Some("TR".into()));
        assert_eq!(active_layout(&kb("tr,us", json!({ "active_layout_index": 1 }))), Some("US".into()));
        assert_eq!(active_layout(&kb("us, de", json!({ "active_layout_index": 9 }))), Some("US".into()), "an index out of range reads as the first");
        assert_eq!(active_layout(&json!({})), None);
    }

    #[test]
    fn camera_holders_leave_out_the_session_manager() {
        assert_eq!(camera_holder("wireplumber"), None);
        assert_eq!(camera_holder("firefox"), Some("firefox".into()));
    }
}
