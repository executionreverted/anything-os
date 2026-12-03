//! Cover detection over Hyprland's socket2 (design §3.6). Window and workspace events are
//! debounced, then the request socket is asked which workspace is active on our output and
//! whether it holds windows or a fullscreen one. Changes go to the render loop as `Event::Cover`.

use crate::Event;
use serde_json::Value;
use smithay_client_toolkit::reexports::calloop::channel::Sender;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// What covers the backdrop on its output.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct Cover {
    /// The active (or open special) workspace holds at least one window.
    pub windows: bool,
    /// One of them is fullscreen.
    pub fullscreen: bool,
}

/// Events after which the cover may have changed.
const EVENTS: &[&str] = &[
    "openwindow",
    "closewindow",
    "workspace",
    "workspacev2",
    "activewindow",
    "fullscreen",
    "movewindow",
    "movewindowv2",
    "activespecial",
    "focusedmon",
];
const DEBOUNCE: Duration = Duration::from_millis(40);

/// The output name the backdrop sits on, once the compositor has told us.
pub type OutputName = Arc<Mutex<Option<String>>>;

fn hypr_dir() -> Option<PathBuf> {
    let sig = std::env::var("HYPRLAND_INSTANCE_SIGNATURE").ok()?;
    let runtime = std::env::var("XDG_RUNTIME_DIR").ok()?;
    Some(PathBuf::from(runtime).join("hypr").join(sig))
}

/// Starts the listener thread; returns false outside Hyprland (no cover detection then).
pub fn spawn(output: OutputName, events: Sender<Event>) -> bool {
    let Some(dir) = hypr_dir() else { return false };
    let started = std::thread::Builder::new().name("hypr-events".into()).spawn(move || {
        let mut last = None;
        let mut backoff = Duration::from_millis(250);
        loop {
            match UnixStream::connect(dir.join(".socket2.sock")) {
                Ok(stream) => {
                    backoff = Duration::from_millis(250);
                    if listen(stream, &dir, &output, &events, &mut last).is_err() {
                        return; // the render loop is gone
                    }
                }
                Err(e) => log::debug!("hypr: socket2: {e}"),
            }
            std::thread::sleep(backoff);
            backoff = (backoff * 2).min(Duration::from_secs(5));
        }
    });
    started.is_ok()
}

/// Reads events until the socket closes. Err means the receiver is gone.
fn listen(
    stream: UnixStream,
    dir: &PathBuf,
    output: &OutputName,
    events: &Sender<Event>,
    last: &mut Option<Cover>,
) -> Result<(), ()> {
    let publish = |last: &mut Option<Cover>| -> Result<(), ()> {
        let name = output.lock().ok().and_then(|o| o.clone());
        let Some(cover) = query(dir, name.as_deref()) else { return Ok(()) };
        if *last != Some(cover) {
            *last = Some(cover);
            events.send(Event::Cover(cover)).map_err(|_| ())?;
        }
        Ok(())
    };
    publish(last)?;
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    let mut dirty = false;
    loop {
        line.clear();
        // While dirty, a short timeout ends the burst; otherwise block until the next event.
        let _ = reader.get_ref().set_read_timeout(dirty.then_some(DEBOUNCE));
        match reader.read_line(&mut line) {
            Ok(0) => return Ok(()),
            Ok(_) => {
                let name = line.split(">>").next().unwrap_or("");
                dirty |= EVENTS.contains(&name);
            }
            Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {
                dirty = false;
                publish(last)?;
            }
            Err(_) => return Ok(()),
        }
    }
}

/// One request on Hyprland's command socket, parsed as JSON.
fn request(dir: &PathBuf, what: &str) -> Option<Value> {
    let mut s = UnixStream::connect(dir.join(".socket.sock")).ok()?;
    let _ = s.set_read_timeout(Some(Duration::from_secs(1)));
    s.write_all(format!("j/{what}").as_bytes()).ok()?;
    let mut out = String::new();
    s.read_to_string(&mut out).ok()?;
    serde_json::from_str(&out).ok()
}

/// The cover on `output` (or on the focused monitor while our output is not yet known).
fn query(dir: &PathBuf, output: Option<&str>) -> Option<Cover> {
    let monitors = request(dir, "monitors")?;
    let monitors = monitors.as_array()?;
    let monitor = monitors
        .iter()
        .find(|m| output.is_some_and(|o| m["name"] == o))
        .or_else(|| monitors.iter().find(|m| m["focused"] == true))?;
    let ids: Vec<i64> = [&monitor["activeWorkspace"]["id"], &monitor["specialWorkspace"]["id"]]
        .into_iter()
        .filter_map(Value::as_i64)
        .filter(|id| *id != 0)
        .collect();
    let workspaces = request(dir, "workspaces")?;
    let mut cover = Cover::default();
    for ws in workspaces.as_array()?.iter().filter(|w| w["id"].as_i64().is_some_and(|id| ids.contains(&id))) {
        cover.windows |= ws["windows"].as_i64().unwrap_or(0) > 0;
        cover.fullscreen |= ws["hasfullscreen"] == true;
    }
    Some(cover)
}
