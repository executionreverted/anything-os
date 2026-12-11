//! Network status for the bar (NetworkManager through nmcli): the active link, the Wi-Fi radio and,
//! while the panel is open, the visible networks. `nmcli monitor` drives re-reads; a Wi-Fi link's
//! signal (which NetworkManager does not announce) is re-read every 30 s (120 s on battery). The link,
//! the network list and joining one are os-hw's (shared with Settings and first-run setup): a password
//! goes to nmcli in a private file, never on its command line.
use super::{follow, run, Hub};
pub use os_hw::wifi::{parse_devices, Ap, Link};
use os_hw::wifi::{Rescan, Sec};
use std::sync::mpsc;
use std::time::Duration;

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Net {
    pub link: Link,
    pub has_wifi: bool,
    pub radio_on: bool,
    pub aps: Vec<Ap>,
    pub scanning: bool,
    /// The network a connection is being made to.
    pub connecting: Option<String>,
    /// The last failed action's message (shown in the panel until the next action).
    pub error: Option<String>,
}

pub fn start(hub: Hub) {
    let (tx, rx) = mpsc::channel::<()>();
    follow("nmcli", &["monitor"], move |_| tx.send(()).is_ok());
    std::thread::spawn(move || loop {
        refresh(&hub);
        // On battery the Wi-Fi signal is re-read less often (events still come at once).
        let every = if crate::power::mode().on_battery() { 120 } else { 30 };
        match rx.recv_timeout(Duration::from_secs(every)) {
            // A state change comes as a burst of lines: settle, then read once.
            Ok(()) => {
                std::thread::sleep(Duration::from_millis(250));
                while rx.try_recv().is_ok() {}
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                // Only a Wi-Fi link has something (its signal) that changes without an event.
                while !matches!(hub.read().net.as_ref().map(|n| &n.link), Some(Link::Wifi { .. })) {
                    match rx.recv() {
                        Ok(()) => break,
                        Err(_) => return,
                    }
                }
            }
            // nmcli is not installed.
            Err(mpsc::RecvTimeoutError::Disconnected) => return,
        }
    });
}

fn list(rescan: bool) -> Result<Vec<Ap>, String> {
    os_hw::wifi::list(if rescan { Rescan::Yes } else { Rescan::No }).map_err(|e| e.to_string())
}

/// Re-reads the link and the radio (no scan).
fn refresh(hub: &Hub) {
    let Ok(devices) = run("nmcli", &["-t", "-f", "TYPE,STATE,CONNECTION", "device"]) else {
        hub.update(|s| s.net.take().is_some());
        return;
    };
    let (mut link, has_wifi) = parse_devices(&devices);
    let radio_on = run("nmcli", &["-t", "-f", "WIFI", "radio"]).map_or(false, |r| r.trim() == "enabled");
    let aps = if matches!(link, Link::Wifi { .. }) { list(false).unwrap_or_default() } else { Vec::new() };
    if let Link::Wifi { ssid, signal } = &mut link {
        *signal = aps.iter().find(|a| a.in_use && &a.ssid == ssid).or_else(|| aps.iter().find(|a| a.in_use)).map_or(0, |a| a.signal);
    }
    let mut came_up = false;
    hub.update(|s| {
        let net = s.net.get_or_insert_with(Net::default);
        let before = (net.link.clone(), net.has_wifi, net.radio_on);
        came_up = before.0 == Link::None && link != Link::None;
        net.link = link;
        net.has_wifi = has_wifi;
        net.radio_on = radio_on;
        for ap in net.aps.iter_mut() {
            ap.in_use = matches!(&net.link, Link::Wifi { ssid, .. } if *ssid == ap.ssid);
        }
        before != (net.link.clone(), net.has_wifi, net.radio_on)
    });
    // Online again: the connected calendars sync now rather than at the timer's next turn (nothing
    // happens without a calendar account).
    if came_up {
        os_calendar::sync::request(&os_calendar::Paths::new(&crate::home_dir()));
    }
}

/// Scans for networks (a few seconds) and fills the list.
pub fn scan(hub: &Hub) {
    let mut busy = false;
    hub.update(|s| match s.net.as_mut() {
        Some(n) if n.has_wifi && n.radio_on && !n.scanning => {
            n.scanning = true;
            true
        }
        _ => {
            busy = true;
            false
        }
    });
    if busy {
        return;
    }
    let hub = hub.clone();
    std::thread::spawn(move || {
        let result = list(true);
        hub.update(|s| {
            let Some(n) = s.net.as_mut() else { return false };
            n.scanning = false;
            match result {
                Ok(aps) => n.aps = aps,
                Err(e) => n.error = Some(e),
            }
            true
        });
    });
}

/// Connects to a network: a saved one by its profile, a new one with `password` (empty for open networks).
pub fn connect(hub: &Hub, ssid: String, saved: bool, password: String) {
    // What the network asks for, from the last scan (a password for one not listed: WPA).
    let listed = hub.read().net.as_ref().and_then(|n| n.aps.iter().find(|a| a.ssid == ssid).map(|a| a.sec));
    let sec = listed.unwrap_or(if password.is_empty() { Sec::Open } else { Sec::Psk });
    hub.update(|s| {
        let Some(n) = s.net.as_mut() else { return false };
        n.connecting = Some(ssid.clone());
        n.error = None;
        true
    });
    let hub = hub.clone();
    std::thread::spawn(move || {
        let result = if saved && password.is_empty() {
            os_hw::wifi::connect_saved(&ssid)
        } else {
            os_hw::wifi::connect(&ssid, sec, password, false)
        }
        .map_err(|e| e.to_string());
        let aps = list(false).ok();
        hub.update(|s| {
            let Some(n) = s.net.as_mut() else { return false };
            n.connecting = None;
            n.error = result.err();
            if let Some(aps) = aps {
                n.aps = aps;
            }
            true
        });
        refresh(&hub);
    });
}

/// Turns the Wi-Fi radio on or off.
pub fn set_radio(hub: &Hub, on: bool) {
    hub.update(|s| {
        let Some(n) = s.net.as_mut() else { return false };
        n.radio_on = on;
        n.error = None;
        if !on {
            n.aps.clear();
        }
        true
    });
    let hub = hub.clone();
    std::thread::spawn(move || {
        if let Err(e) = run("nmcli", &["radio", "wifi", if on { "on" } else { "off" }]) {
            hub.update(|s| s.net.as_mut().map_or(false, |n| {
                n.error = Some(e);
                true
            }));
        }
        refresh(&hub);
        if on {
            scan(&hub);
        }
    });
}
