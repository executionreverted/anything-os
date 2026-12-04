//! Bluetooth (BlueZ). Read: one D-Bus GetManagedObjects snapshot via `busctl --json` (adapter, devices,
//! battery). Write: non-interactive `bluetoothctl` commands (power, discoverable, scan, pair, connect,
//! disconnect, remove). Pairing works for devices that need no PIN entry ("just works").
use crate::sys::{run_for, which, CmdErr};
use serde_json::Value;

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Adapter {
    pub path: String,
    pub address: String,
    pub name: String,
    pub powered: bool,
    pub discoverable: bool,
    pub discovering: bool,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Device {
    pub address: String,
    pub name: String,
    pub icon: String,
    pub paired: bool,
    pub connected: bool,
    pub battery: Option<u8>,
    pub rssi: Option<i64>,
}

impl Device {
    /// i18n key of the device type, from the BlueZ icon name.
    pub fn kind_key(&self) -> &'static str {
        let i = self.icon.as_str();
        if i.starts_with("audio-headset") || i.starts_with("audio-headphones") {
            "bt_headphones"
        } else if i.starts_with("audio") {
            "bt_speaker"
        } else if i == "input-keyboard" {
            "bt_keyboard"
        } else if i == "input-mouse" || i == "input-tablet" {
            "bt_mouse"
        } else if i == "input-gaming" {
            "bt_gamepad"
        } else if i == "phone" {
            "bt_phone"
        } else if i == "computer" {
            "bt_computer"
        } else {
            "bt_device"
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Bt {
    pub adapter: Adapter,
    pub devices: Vec<Device>,
}

/// Why Bluetooth is unavailable: which pieces exist, and what the tools said.
#[derive(Clone, Debug, PartialEq)]
pub struct Missing {
    pub checks: Vec<(&'static str, bool)>,
    pub detail: String,
}

impl Missing {
    /// The software is there but the machine has no adapter (desktops, VMs): a hardware fact, not a
    /// fault. bluetooth.service skips itself without /sys/class/bluetooth, so its state and the
    /// tools' complaints say nothing useful then.
    pub fn no_adapter(&self) -> bool {
        let ok = |name: &str| self.checks.iter().any(|(n, ok)| *n == name && *ok);
        !ok("adapter") && ok("bluez") && ok("bluez-utils")
    }
}

fn has_adapter_hw() -> bool {
    std::fs::read_dir("/sys/class/bluetooth").map(|mut d| d.next().is_some()).unwrap_or(false)
}

fn bluetoothd_installed() -> bool {
    ["/usr/lib/bluetooth/bluetoothd", "/usr/libexec/bluetooth/bluetoothd"].iter().any(|p| std::path::Path::new(p).exists()) || which("bluetoothd").is_some()
}

pub fn snapshot() -> Result<Bt, Missing> {
    let checks = |service: bool, adapter: bool| {
        vec![("bluez", bluetoothd_installed()), ("bluez-utils", which("bluetoothctl").is_some()), ("bluetooth.service", service), ("adapter", adapter)]
    };
    let out = match run_for("busctl", &["--system", "--json=short", "call", "org.bluez", "/", "org.freedesktop.DBus.ObjectManager", "GetManagedObjects"], 5) {
        Ok(o) => o,
        Err(e) => return Err(Missing { checks: checks(false, has_adapter_hw()), detail: e.text() }),
    };
    match parse_objects(&out) {
        Some(bt) => Ok(bt),
        None => Err(Missing { checks: checks(true, false), detail: String::new() }),
    }
}

fn prop<'a>(ifc: &'a Value, key: &str) -> &'a Value {
    &ifc[key]["data"]
}

/// Parses the busctl JSON of GetManagedObjects. None = no adapter.
pub fn parse_objects(text: &str) -> Option<Bt> {
    let v: Value = serde_json::from_str(text).ok()?;
    let objs = v["data"].as_array().and_then(|a| a.first()).and_then(Value::as_object)?;
    let mut adapters: Vec<Adapter> = objs
        .iter()
        .filter_map(|(path, ifcs)| {
            let a = ifcs.get("org.bluez.Adapter1")?;
            Some(Adapter {
                path: path.clone(),
                address: prop(a, "Address").as_str().unwrap_or("").to_string(),
                name: prop(a, "Alias").as_str().or(prop(a, "Name").as_str()).unwrap_or("").to_string(),
                powered: prop(a, "Powered").as_bool().unwrap_or(false),
                discoverable: prop(a, "Discoverable").as_bool().unwrap_or(false),
                discovering: prop(a, "Discovering").as_bool().unwrap_or(false),
            })
        })
        .collect();
    adapters.sort_by(|a, b| b.powered.cmp(&a.powered).then(a.path.cmp(&b.path)));
    let adapter = adapters.into_iter().next()?;
    let mut devices: Vec<Device> = objs
        .values()
        .filter_map(|ifcs| {
            let d = ifcs.get("org.bluez.Device1")?;
            if prop(d, "Adapter").as_str() != Some(adapter.path.as_str()) {
                return None;
            }
            let address = prop(d, "Address").as_str().unwrap_or("").to_string();
            let name = prop(d, "Alias").as_str().or(prop(d, "Name").as_str()).filter(|s| !s.is_empty()).unwrap_or(&address).to_string();
            Some(Device {
                name,
                address,
                icon: prop(d, "Icon").as_str().unwrap_or("").to_string(),
                paired: prop(d, "Paired").as_bool().unwrap_or(false),
                connected: prop(d, "Connected").as_bool().unwrap_or(false),
                battery: ifcs.get("org.bluez.Battery1").and_then(|b| prop(b, "Percentage").as_u64()).map(|p| p.min(100) as u8),
                rssi: prop(d, "RSSI").as_i64(),
            })
        })
        .collect();
    devices.sort_by(|a, b| {
        b.connected
            .cmp(&a.connected)
            .then(b.paired.cmp(&a.paired))
            .then(b.rssi.unwrap_or(-999).cmp(&a.rssi.unwrap_or(-999)))
            .then(a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    Some(Bt { adapter, devices })
}

/// bluetoothctl prints "Failed to ..." / "org.bluez.Error..." and (older versions) still exits 0.
fn ctl(args: &[&str], secs: u64) -> Result<(), CmdErr> {
    let out = run_for("bluetoothctl", args, secs)?;
    match out.lines().map(str::trim).find(|l| l.starts_with("Failed") || l.contains("org.bluez.Error") || l.starts_with("No default controller")) {
        Some(l) => Err(CmdErr::Failed(l.to_string())),
        None => Ok(()),
    }
}

pub fn set_power(on: bool) -> Result<(), CmdErr> {
    ctl(&["power", if on { "on" } else { "off" }], 10)
}

pub fn set_discoverable(on: bool) -> Result<(), CmdErr> {
    ctl(&["discoverable", if on { "on" } else { "off" }], 10)
}

pub const SCAN_SECS: u64 = 12;

/// Searches for nearby devices; blocks for SCAN_SECS (the snapshot poll shows them as they appear).
pub fn scan() -> Result<(), CmdErr> {
    ctl(&["--timeout", &SCAN_SECS.to_string(), "scan", "on"], SCAN_SECS + 5)
}

/// Pairs, trusts (so it reconnects by itself) and connects.
pub fn pair(mac: &str) -> Result<(), CmdErr> {
    ctl(&["--timeout", "30", "pair", mac], 35)?;
    ctl(&["trust", mac], 10)?;
    connect(mac)
}

pub fn connect(mac: &str) -> Result<(), CmdErr> {
    ctl(&["--timeout", "20", "connect", mac], 25)
}

pub fn disconnect(mac: &str) -> Result<(), CmdErr> {
    ctl(&["--timeout", "10", "disconnect", mac], 15)
}

/// Removes the pairing.
pub fn forget(mac: &str) -> Result<(), CmdErr> {
    ctl(&["remove", mac], 10)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn managed_objects() {
        let t = r#"{"type":"a{oa{sa{sv}}}","data":[{
          "/org/bluez":{"org.bluez.AgentManager1":{}},
          "/org/bluez/hci0":{"org.bluez.Adapter1":{"Address":{"type":"s","data":"AA:BB:CC:00:11:22"},"Alias":{"type":"s","data":"os-proto"},
             "Powered":{"type":"b","data":true},"Discoverable":{"type":"b","data":false},"Discovering":{"type":"b","data":true}}},
          "/org/bluez/hci0/dev_11":{"org.bluez.Device1":{"Address":{"type":"s","data":"11:11:11:11:11:11"},"Name":{"type":"s","data":"Buds"},
             "Icon":{"type":"s","data":"audio-headset"},"Paired":{"type":"b","data":true},"Connected":{"type":"b","data":true},
             "Adapter":{"type":"o","data":"/org/bluez/hci0"}},
             "org.bluez.Battery1":{"Percentage":{"type":"y","data":75}}},
          "/org/bluez/hci0/dev_22":{"org.bluez.Device1":{"Address":{"type":"s","data":"22:22:22:22:22:22"},
             "RSSI":{"type":"n","data":-60},"Paired":{"type":"b","data":false},"Adapter":{"type":"o","data":"/org/bluez/hci0"}}}
        }]}"#;
        let bt = parse_objects(t).unwrap();
        assert_eq!(bt.adapter.name, "os-proto");
        assert!(bt.adapter.powered && bt.adapter.discovering && !bt.adapter.discoverable);
        assert_eq!(bt.devices.len(), 2);
        assert_eq!((bt.devices[0].name.as_str(), bt.devices[0].battery, bt.devices[0].kind_key()), ("Buds", Some(75), "bt_headphones"));
        assert_eq!((bt.devices[1].name.as_str(), bt.devices[1].rssi, bt.devices[1].paired), ("22:22:22:22:22:22", Some(-60), false));
        assert!(parse_objects(r#"{"type":"a{oa{sa{sv}}}","data":[{"/org/bluez":{}}]}"#).is_none());
        assert!(parse_objects("nope").is_none());
    }

    #[test]
    fn no_adapter_is_hardware() {
        let m = |b: bool, u: bool, a: bool| Missing { checks: vec![("bluez", b), ("bluez-utils", u), ("bluetooth.service", false), ("adapter", a)], detail: "x".into() };
        assert!(m(true, true, false).no_adapter());
        assert!(!m(false, true, false).no_adapter());
        assert!(!m(true, true, true).no_adapter());
    }
}
