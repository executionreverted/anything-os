//! Network: devices with their addresses, the Wi-Fi radio, visible and saved Wi-Fi networks (nmcli).
//! Joining a new network is os-hw's (shared with the top bar and first-run setup): the password goes to
//! nmcli in a private file, never on its command line, and is never logged or stored by this app;
//! NetworkManager keeps it in its own connection profile.
use crate::sys::{run, split_terse, CmdErr};
use os_hw::wifi::{Fail, Sec};

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Device {
    pub device: String,
    pub kind: String,
    pub state: String,
    pub connection: String,
    pub hwaddr: String,
    pub ip4: Vec<String>,
    pub gateway: String,
    pub dns: Vec<String>,
    pub ip6: Vec<String>,
}

impl Device {
    pub fn up(&self) -> bool {
        self.state.starts_with("connected")
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Wifi {
    pub in_use: bool,
    pub ssid: String,
    pub signal: u32,
    pub security: String,
    pub chan: String,
    pub rate: String,
    /// UUID of a saved profile with this name, if any.
    pub saved: Option<String>,
}

impl Wifi {
    pub fn open(&self) -> bool {
        self.security.trim().is_empty() || self.security == "--"
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Saved {
    pub name: String,
    pub uuid: String,
    pub autoconnect: bool,
    pub active: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Net {
    pub devices: Vec<Device>,
    pub wifi: Vec<Wifi>,
    pub saved: Vec<Saved>,
    pub has_wifi_device: bool,
    /// Hardware radio switch (rfkill) allows Wi-Fi.
    pub radio_hw: bool,
    /// Software switch (`nmcli radio wifi`).
    pub radio_on: bool,
}

impl Net {
    pub fn wifi_device(&self) -> Option<&Device> {
        self.devices.iter().find(|d| d.kind == "wifi")
    }
}

/// Parses `nmcli -t device show`: blank-line separated blocks of "FIELD[n]:value" lines.
pub fn parse_device_show(text: &str) -> Vec<Device> {
    let mut out: Vec<Device> = Vec::new();
    for line in text.lines() {
        let f = split_terse(line);
        if f.len() < 2 {
            continue;
        }
        // Values may contain unescaped ':' (IPv6): join the rest back.
        let key = f[0].split('[').next().unwrap_or("").to_string();
        let val = f[1..].join(":").trim().to_string();
        if key == "GENERAL.DEVICE" {
            out.push(Device { device: val, ..Default::default() });
            continue;
        }
        let Some(d) = out.last_mut() else { continue };
        if val.is_empty() || val == "--" {
            continue;
        }
        match key.as_str() {
            "GENERAL.TYPE" => d.kind = val,
            // "100 (connected)" -> "connected"
            "GENERAL.STATE" => {
                let s = val.split_once(' ').map(|(_, s)| s.trim()).unwrap_or(&val);
                d.state = s.strip_prefix('(').and_then(|s| s.strip_suffix(')')).unwrap_or(s).to_string();
            }
            "GENERAL.CONNECTION" => d.connection = val,
            "GENERAL.HWADDR" => d.hwaddr = val,
            "IP4.ADDRESS" => d.ip4.push(val),
            "IP4.GATEWAY" => d.gateway = val,
            "IP4.DNS" => d.dns.push(val),
            "IP6.ADDRESS" => d.ip6.push(val),
            _ => {}
        }
    }
    out
}

pub fn parse_saved(text: &str) -> Vec<Saved> {
    text.lines()
        .map(split_terse)
        .filter(|f| f.len() >= 5 && (f[2] == "802-11-wireless" || f[2] == "wifi"))
        .map(|f| Saved { name: f[0].clone(), uuid: f[1].clone(), autoconnect: f[3] == "yes", active: f[4] == "yes" })
        .collect()
}

pub fn parse_wifi_list(text: &str, saved: &[Saved]) -> Vec<Wifi> {
    let mut wifi: Vec<Wifi> = Vec::new();
    for f in text.lines().map(split_terse) {
        if f.len() < 6 || f[1].is_empty() {
            continue;
        }
        let w = Wifi {
            in_use: f[0].trim() == "*",
            ssid: f[1].clone(),
            signal: f[2].parse().unwrap_or(0),
            security: f[3].clone(),
            chan: f[4].clone(),
            rate: f[5].clone(),
            saved: saved.iter().find(|s| s.name == f[1]).map(|s| s.uuid.clone()),
        };
        // Same SSID from several access points: keep the one in use or the strongest.
        match wifi.iter_mut().find(|x| x.ssid == w.ssid) {
            Some(x) => {
                if w.in_use || (!x.in_use && w.signal > x.signal) {
                    *x = w;
                }
            }
            None => wifi.push(w),
        }
    }
    wifi.sort_by(|a, b| b.in_use.cmp(&a.in_use).then(b.saved.is_some().cmp(&a.saved.is_some())).then(b.signal.cmp(&a.signal)));
    wifi
}

/// nmcli's WIFI-HW: "enabled", "disabled" (a hardware switch / rfkill hard block) or "missing" (no
/// Wi-Fi hardware at all, which is not a block). Unknown counts as allowed.
pub fn hw_allows(field: Option<&str>) -> bool {
    field != Some("disabled")
}

/// `rescan`: Some(true) forces a scan, Some(false) uses NetworkManager's cache, None lets it decide.
pub fn snapshot(rescan: Option<bool>) -> Result<Net, CmdErr> {
    let mut devices: Vec<Device> = parse_device_show(&run("nmcli", &["-t", "-f", "GENERAL.DEVICE,GENERAL.TYPE,GENERAL.STATE,GENERAL.CONNECTION,GENERAL.HWADDR,IP4.ADDRESS,IP4.GATEWAY,IP4.DNS,IP6.ADDRESS", "device", "show"])?);
    devices.retain(|d| d.kind != "loopback" && d.device != "lo");
    let has_wifi_device = devices.iter().any(|d| d.kind == "wifi");
    let radio = run("nmcli", &["-t", "-f", "WIFI-HW,WIFI", "radio"]).unwrap_or_default();
    let rf = split_terse(radio.trim());
    let radio_hw = hw_allows(rf.first().map(String::as_str));
    let radio_on = rf.get(1).map(|s| s == "enabled").unwrap_or(false);
    let saved = parse_saved(&run("nmcli", &["-t", "-f", "NAME,UUID,TYPE,AUTOCONNECT,ACTIVE", "connection", "show"]).unwrap_or_default());
    let mut wifi = Vec::new();
    if has_wifi_device && radio_on {
        let arg = match rescan {
            Some(true) => "yes",
            Some(false) => "no",
            None => "auto",
        };
        wifi = parse_wifi_list(&run("nmcli", &["-t", "-f", "IN-USE,SSID,SIGNAL,SECURITY,CHAN,RATE", "device", "wifi", "list", "--rescan", arg])?, &saved);
    }
    Ok(Net { devices, wifi, saved, has_wifi_device, radio_hw, radio_on })
}

pub fn set_radio(on: bool) -> Result<(), CmdErr> {
    run("nmcli", &["radio", "wifi", if on { "on" } else { "off" }]).map(drop)
}

/// Joins a visible network (`security`: its SECURITY column) or a hidden one (a password means WPA).
pub fn connect(ssid: &str, security: Option<&str>, password: String, hidden: bool) -> Result<(), CmdErr> {
    let sec = match security {
        Some(s) => Sec::parse(s),
        None if password.is_empty() => Sec::Open,
        None => Sec::Psk,
    };
    os_hw::wifi::connect(ssid, sec, password, hidden).map_err(|e| match e {
        Fail::Missing => CmdErr::Missing("nmcli".into()),
        Fail::BadPassword => CmdErr::Failed(crate::i18n::t("wifi_bad_password").into()),
        Fail::WrongPassword => CmdErr::Failed(crate::i18n::t("wifi_wrong_password").into()),
        Fail::Timeout => CmdErr::Failed(crate::i18n::t("wifi_timeout").into()),
        Fail::Enterprise => CmdErr::Failed(crate::i18n::t("wifi_enterprise").into()),
        Fail::Other(s) => CmdErr::Failed(s),
    })
}

/// Activates a saved profile (its password is already in NetworkManager).
pub fn up(uuid: &str) -> Result<(), CmdErr> {
    run("nmcli", &["connection", "up", "uuid", uuid]).map(drop)
}

pub fn down(uuid: &str) -> Result<(), CmdErr> {
    run("nmcli", &["connection", "down", "uuid", uuid]).map(drop)
}

/// Deletes a saved profile (and the password NetworkManager stored with it).
pub fn forget(uuid: &str) -> Result<(), CmdErr> {
    run("nmcli", &["connection", "delete", "uuid", uuid]).map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_show() {
        let t = "GENERAL.DEVICE:eth0\nGENERAL.TYPE:ethernet\nGENERAL.STATE:100 (connected)\nGENERAL.CONNECTION:Wired connection 1\n\
GENERAL.HWADDR:00\\:15\\:5D\\:01\\:02\\:03\nIP4.ADDRESS[1]:172.26.240.248/20\nIP4.GATEWAY:172.26.240.1\nIP4.DNS[1]:172.26.240.1\n\
IP6.ADDRESS[1]:fe80::215:5dff:fe01:203/64\n\nGENERAL.DEVICE:lo\nGENERAL.TYPE:loopback\nIP4.GATEWAY:--\n";
        let d = parse_device_show(t);
        assert_eq!(d.len(), 2);
        assert_eq!(d[0].state, "connected");
        assert!(d[0].up());
        assert_eq!(d[0].hwaddr, "00:15:5D:01:02:03");
        assert_eq!(d[0].ip4, vec!["172.26.240.248/20"]);
        assert_eq!(d[0].ip6, vec!["fe80::215:5dff:fe01:203/64"]);
        assert_eq!(d[1].gateway, "");
    }

    #[test]
    fn hardware_switch() {
        assert!(hw_allows(Some("enabled")));
        assert!(hw_allows(Some("missing")));
        assert!(hw_allows(None));
        assert!(!hw_allows(Some("disabled")));
    }

    #[test]
    fn wifi_lists() {
        let saved = parse_saved("Home:1111:802-11-wireless:yes:yes\nWired connection 1:2222:802-3-ethernet:yes:yes\nCafe\\:5:3333:802-11-wireless:no:no\n");
        assert_eq!(saved.len(), 2);
        assert_eq!(saved[1].name, "Cafe:5");
        let list = parse_wifi_list(" :Cafe\\:5:40:WPA2:6:130 Mbit/s\n*:Home:70:WPA2 WPA3:36:540 Mbit/s\n :Home:90:WPA2:1:54 Mbit/s\n :Open:95::11:54 Mbit/s\n", &saved);
        assert_eq!(list.iter().map(|w| w.ssid.as_str()).collect::<Vec<_>>(), vec!["Home", "Cafe:5", "Open"]);
        assert!(list[0].in_use && list[0].saved.as_deref() == Some("1111") && list[0].chan == "36");
        assert!(list[2].open() && list[2].saved.is_none());
    }
}
