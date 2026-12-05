//! Network status for the bar (NetworkManager through nmcli): the active link, the Wi-Fi radio and,
//! while the panel is open, the visible networks. `nmcli monitor` drives re-reads; a Wi-Fi link's
//! signal (which NetworkManager does not announce) is re-read every 30 s (120 s on battery). Passwords live only in the
//! arguments of the one nmcli call that uses them.
use super::{follow, run, split_terse, Hub};
use std::sync::mpsc;
use std::time::Duration;

#[derive(Clone, Debug, PartialEq, Default)]
pub enum Link {
    #[default]
    None,
    Wired(String),
    Wifi { ssid: String, signal: u32 },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Ap {
    pub ssid: String,
    pub signal: u32,
    pub secure: bool,
    pub saved: bool,
    pub in_use: bool,
}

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

/// The link from `nmcli -t -f TYPE,STATE,CONNECTION device`: a connected Wi-Fi first, then a wired one.
/// Also says whether there is a Wi-Fi device at all.
pub fn parse_devices(text: &str) -> (Link, bool) {
    let mut wired = None;
    let mut wifi = None;
    let mut has_wifi = false;
    for f in text.lines().map(split_terse) {
        if f.len() < 3 {
            continue;
        }
        let up = f[1].starts_with("connected") && !f[2].is_empty();
        match f[0].as_str() {
            "wifi" => {
                has_wifi = true;
                if up && wifi.is_none() {
                    wifi = Some(f[2].clone());
                }
            }
            "ethernet" if up && wired.is_none() => wired = Some(f[2].clone()),
            _ => {}
        }
    }
    let link = match (wifi, wired) {
        (Some(ssid), _) => Link::Wifi { ssid, signal: 0 },
        (None, Some(name)) => Link::Wired(name),
        _ => Link::None,
    };
    (link, has_wifi)
}

/// Networks from `nmcli -t -f IN-USE,SSID,SIGNAL,SECURITY device wifi list` and the saved profile
/// names (`nmcli -t -f NAME,TYPE connection show`): one row per SSID (the one in use or the
/// strongest), in use first, then saved, then by signal.
pub fn parse_aps(list: &str, saved: &str) -> Vec<Ap> {
    let saved: Vec<String> =
        saved.lines().map(split_terse).filter(|f| f.len() >= 2 && (f[1] == "802-11-wireless" || f[1] == "wifi")).map(|f| f[0].clone()).collect();
    let mut aps: Vec<Ap> = Vec::new();
    for f in list.lines().map(split_terse) {
        if f.len() < 4 || f[1].is_empty() {
            continue;
        }
        let security = f[3].trim();
        let ap = Ap {
            in_use: f[0].trim() == "*",
            ssid: f[1].clone(),
            signal: f[2].parse().unwrap_or(0),
            secure: !(security.is_empty() || security == "--"),
            saved: saved.contains(&f[1]),
        };
        match aps.iter_mut().find(|x| x.ssid == ap.ssid) {
            Some(x) => {
                if ap.in_use || (!x.in_use && ap.signal > x.signal) {
                    *x = ap;
                }
            }
            None => aps.push(ap),
        }
    }
    aps.sort_by(|a, b| b.in_use.cmp(&a.in_use).then(b.saved.cmp(&a.saved)).then(b.signal.cmp(&a.signal)));
    aps
}

fn list(rescan: bool) -> Result<Vec<Ap>, String> {
    let list = run("nmcli", &["-t", "-f", "IN-USE,SSID,SIGNAL,SECURITY", "device", "wifi", "list", "--rescan", if rescan { "yes" } else { "no" }])?;
    let saved = run("nmcli", &["-t", "-f", "NAME,TYPE", "connection", "show"]).unwrap_or_default();
    Ok(parse_aps(&list, &saved))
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
    hub.update(|s| {
        let Some(n) = s.net.as_mut() else { return false };
        n.connecting = Some(ssid.clone());
        n.error = None;
        true
    });
    let hub = hub.clone();
    std::thread::spawn(move || {
        let result = if saved && password.is_empty() {
            run("nmcli", &["connection", "up", "id", &ssid])
        } else if password.is_empty() {
            run("nmcli", &["device", "wifi", "connect", &ssid])
        } else {
            run("nmcli", &["device", "wifi", "connect", &ssid, "password", &password])
        };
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn devices() {
        let t = "ethernet:connected:Wired connection 1:eth0\nloopback:connected (externally):lo\n";
        assert_eq!(parse_devices(t), (Link::Wired("Wired connection 1".into()), false));
        let t = "wifi:connected:Home\nethernet:unavailable:\n";
        assert_eq!(parse_devices(t), (Link::Wifi { ssid: "Home".into(), signal: 0 }, true));
        assert_eq!(parse_devices("wifi:disconnected:\n"), (Link::None, true));
    }

    #[test]
    fn access_points() {
        let saved = "Home:802-11-wireless\nWired connection 1:802-3-ethernet\n";
        let aps = parse_aps(" :Cafe\\:5:40:WPA2\n*:Home:70:WPA2 WPA3\n :Home:90:WPA2\n :Open:95:\n :Free:20:--\n", saved);
        assert_eq!(aps.iter().map(|a| a.ssid.as_str()).collect::<Vec<_>>(), vec!["Home", "Open", "Cafe:5", "Free"]);
        assert!(aps[0].in_use && aps[0].saved && aps[0].signal == 70);
        assert!(!aps[1].secure && !aps[3].secure && aps[2].secure);
    }
}
