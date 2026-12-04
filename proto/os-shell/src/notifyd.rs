//! The notification daemon: the shell owns `org.freedesktop.Notifications` on the session bus (zbus,
//! running on zbus's own threads). Every call is turned into an `Event` for the shell, which files,
//! triages and shows it (notices.rs); the shell answers with the spec's signals through `Bus`.
//!
//! The name is requested with ReplaceExisting and queueing allowed: if another daemon (mako) holds it,
//! the shell takes over as soon as that daemon exits.
use crate::wake::{channel, Sender};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex, OnceLock};
use zbus::zvariant::{OwnedValue, Value};

const NAME: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Urgency {
    Low,
    Normal,
    Critical,
}

impl Urgency {
    pub fn from_byte(b: u8) -> Self {
        match b {
            0 => Urgency::Low,
            2 => Urgency::Critical,
            _ => Urgency::Normal,
        }
    }

    pub fn byte(self) -> u8 {
        match self {
            Urgency::Low => 0,
            Urgency::Normal => 1,
            Urgency::Critical => 2,
        }
    }
}

/// A notification as an application sent it, already in plain text.
#[derive(Clone, Debug)]
pub(crate) struct Incoming {
    pub id: u32,
    pub app: String,
    pub icon: Option<PathBuf>,
    pub summary: String,
    pub body: String,
    /// (key, label) pairs; "default" is the click on the notification itself.
    pub actions: Vec<(String, String)>,
    pub urgency: Urgency,
    /// The sender's timeout in ms: -1 the server decides, 0 never.
    pub expire_ms: i32,
}

pub(crate) enum Event {
    Notify(Incoming),
    /// The sender withdrew it (CloseNotification).
    Close(u32),
}

/// Why a notification closed (the spec's reason codes).
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Closed {
    Expired = 1,
    Dismissed = 2,
    ByCall = 3,
}

/// The shell's side of the daemon: incoming events and the connection the signals go out on.
pub(crate) struct Bus {
    pub rx: Receiver<Event>,
    conn: Arc<Mutex<Option<zbus::blocking::Connection>>>,
}

impl Bus {
    pub fn closed(&self, id: u32, why: Closed) {
        if let Some(c) = self.conn() {
            if let Err(e) = c.emit_signal(None::<&str>, PATH, NAME, "NotificationClosed", &(id, why as u32)) {
                log::warn!("[notify] NotificationClosed: {e}");
            }
        }
    }

    pub fn action(&self, id: u32, key: &str) {
        if let Some(c) = self.conn() {
            if let Err(e) = c.emit_signal(None::<&str>, PATH, NAME, "ActionInvoked", &(id, key)) {
                log::warn!("[notify] ActionInvoked: {e}");
            }
        }
    }

    fn conn(&self) -> Option<zbus::blocking::Connection> {
        self.conn.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

struct Server {
    tx: Sender<Event>,
    next: AtomicU32,
}

#[zbus::interface(name = "org.freedesktop.Notifications")]
impl Server {
    fn get_capabilities(&self) -> Vec<&'static str> {
        vec!["actions", "body", "icon-static", "persistence"]
    }

    #[allow(clippy::too_many_arguments)]
    fn notify(
        &self,
        app_name: String,
        replaces_id: u32,
        app_icon: String,
        summary: String,
        body: String,
        actions: Vec<String>,
        hints: HashMap<String, OwnedValue>,
        expire_timeout: i32,
    ) -> u32 {
        let id = if replaces_id != 0 { replaces_id } else { self.next.fetch_add(1, Ordering::Relaxed) };
        let hint = |k: &str| hints.get(k).and_then(|v| str_of(v));
        let urgency = hints.get("urgency").and_then(|v| int_of(v)).map_or(Urgency::Normal, |b| Urgency::from_byte(b as u8));
        let icon = [hint("image-path"), hint("image_path"), Some(app_icon), hint("desktop-entry"), Some(app_name.to_lowercase())]
            .into_iter()
            .flatten()
            .find_map(|name| resolve_icon(&name));
        let note = Incoming {
            id,
            app: app_name.trim().to_string(),
            icon,
            summary: plain(&summary),
            body: plain(&body),
            actions: actions.chunks(2).filter(|p| p.len() == 2).map(|p| (p[0].clone(), plain(&p[1]))).collect(),
            urgency,
            expire_ms: expire_timeout,
        };
        let _ = self.tx.send(Event::Notify(note));
        id
    }

    fn close_notification(&self, id: u32) {
        let _ = self.tx.send(Event::Close(id));
    }

    #[zbus(out_args("name", "vendor", "version", "spec_version"))]
    fn get_server_information(&self) -> (String, String, String, String) {
        ("os-shell".into(), "os".into(), env!("CARGO_PKG_VERSION").into(), "1.2".into())
    }
}

fn str_of(v: &Value) -> Option<String> {
    match v {
        Value::Str(s) => Some(s.to_string()).filter(|s| !s.is_empty()),
        Value::Value(inner) => str_of(inner),
        _ => None,
    }
}

fn int_of(v: &Value) -> Option<i64> {
    match v {
        Value::U8(n) => Some(*n as i64),
        Value::I32(n) => Some(*n as i64),
        Value::U32(n) => Some(*n as i64),
        Value::I64(n) => Some(*n),
        Value::Value(inner) => int_of(inner),
        _ => None,
    }
}

/// Starts the daemon on the session bus; the shell reads `Bus::rx` on its tick.
pub(crate) fn start() -> Bus {
    let (tx, rx) = channel();
    let conn = Arc::new(Mutex::new(None));
    let slot = conn.clone();
    std::thread::spawn(move || {
        let server = Server { tx, next: AtomicU32::new(1) };
        let built = zbus::blocking::connection::Builder::session().and_then(|b| b.serve_at(PATH, server)).and_then(|b| b.build());
        let c = match built {
            Ok(c) => c,
            Err(e) => {
                log::warn!("[notify] no session bus: {e}");
                return;
            }
        };
        use zbus::fdo::{RequestNameFlags, RequestNameReply};
        match c.request_name_with_flags(NAME, RequestNameFlags::ReplaceExisting.into()) {
            Ok(RequestNameReply::PrimaryOwner) | Ok(RequestNameReply::AlreadyOwner) => log::info!("[notify] serving {NAME}"),
            Ok(_) => log::info!("[notify] {NAME} is held by another daemon; queued until it exits"),
            Err(e) => log::warn!("[notify] could not request {NAME}: {e}"),
        }
        *slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(c);
    });
    Bus { rx, conn }
}

/// A notification text without its markup: tags dropped, entities decoded, whitespace folded.
pub(crate) fn plain(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_tag = false;
    for c in s.chars() {
        match c {
            '<' => in_tag = true,
            '>' if in_tag => in_tag = false,
            c if !in_tag => out.push(c),
            _ => {}
        }
    }
    let out = out.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&#39;", "'").replace("&amp;", "&");
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// An icon for a path, a file:// URL or an icon name (looked up in the OS icon theme).
fn resolve_icon(name: &str) -> Option<PathBuf> {
    let name = name.trim();
    if name.is_empty() {
        return None;
    }
    let path = Path::new(name.strip_prefix("file://").unwrap_or(name));
    if path.is_absolute() {
        return path.is_file().then(|| path.to_path_buf());
    }
    static INDEX: OnceLock<HashMap<String, PathBuf>> = OnceLock::new();
    let index = INDEX.get_or_init(|| crate::launcher::icon_index(Path::new(crate::launcher::ICON_THEME)));
    let stem = name.strip_suffix(".desktop").unwrap_or(name);
    index.get(stem).or_else(|| index.get(&stem.to_lowercase())).cloned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markup_is_dropped() {
        assert_eq!(plain("<b>Build</b> done &amp; <i>pushed</i>\n  now"), "Build done & pushed now");
        assert_eq!(plain("a &lt;tag&gt;"), "a <tag>");
    }

    #[test]
    fn urgency_bytes() {
        assert_eq!(Urgency::from_byte(0), Urgency::Low);
        assert_eq!(Urgency::from_byte(2), Urgency::Critical);
        assert_eq!(Urgency::from_byte(7), Urgency::Normal);
        assert_eq!(Urgency::Critical.byte(), 2);
    }
}
