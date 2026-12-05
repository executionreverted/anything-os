//! Bluetooth in the top bar: a key while the machine has an adapter (its glyph lit while the radio is
//! on, the connected device's name beside it) and a dropdown with the radio's switch, the paired
//! devices (a click connects or disconnects one) and Bluetooth settings (os-settings).
//!
//! Read: one BlueZ `GetManagedObjects` snapshot (`busctl --json`, the same read os-settings bt.rs
//! makes). It is taken again only when BlueZ says something the bar shows changed: a system-bus match
//! on BlueZ's signals (an adapter or device added or removed, powered, connected, paired, renamed, a
//! battery level) and on bluetoothd starting or stopping. Signal strength while something scans does
//! not count. Write: non-interactive `bluetoothctl` commands on a thread.
use super::panels::{nothing, Rows as PanelRows, HEAD, LABEL_H, ROW, SEP};
use super::ui::{button_row, dim, glyph, key, label, line, rule, t, value, Rows};
use super::{has, run, Hub, Status};
use crate::style;
use crate::topbar::{short, Bar, Module};
use gpui::{div, prelude::*, px, AnyElement, Context, MouseButton};
use serde_json::Value;
use std::time::Duration;

/// Bluetooth's rune.
///
/// . . . # . . .
/// . . . # # . .
/// . # . # . # .
/// . . # # # . .
/// . # . # . # .
/// . . . # # . .
/// . . . # . . .
pub const RUNE: Rows = [0b0001000, 0b0001100, 0b0101010, 0b0011100, 0b0101010, 0b0001100, 0b0001000];

/// Paired devices listed at most.
const MAX_DEVICES: usize = 6;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Device {
    pub address: String,
    pub name: String,
    pub paired: bool,
    pub connected: bool,
    pub battery: Option<u8>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Bt {
    pub powered: bool,
    /// Paired or connected devices: connected first, then by name.
    pub devices: Vec<Device>,
    /// What is under way: a device's address, or "power".
    pub busy: Option<String>,
    /// The last action's failure.
    pub error: Option<String>,
}

impl Bt {
    pub fn connected(&self) -> impl Iterator<Item = &Device> {
        self.devices.iter().filter(|d| d.connected)
    }
}

fn prop<'a>(ifc: &'a Value, key: &str) -> &'a Value {
    &ifc[key]["data"]
}

/// The busctl JSON of BlueZ's GetManagedObjects; None without an adapter. The first powered adapter
/// (by path) is the one shown; devices seen nearby but never paired are left out.
pub fn parse_objects(text: &str) -> Option<Bt> {
    let v: Value = serde_json::from_str(text).ok()?;
    let objs = v["data"].as_array().and_then(|a| a.first()).and_then(Value::as_object)?;
    let mut adapters: Vec<(&String, bool)> = objs
        .iter()
        .filter_map(|(path, ifcs)| Some((path, prop(ifcs.get("org.bluez.Adapter1")?, "Powered").as_bool().unwrap_or(false))))
        .collect();
    adapters.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    let (adapter, powered) = adapters.first().copied()?;
    let mut devices: Vec<Device> = objs
        .values()
        .filter_map(|ifcs| {
            let d = ifcs.get("org.bluez.Device1")?;
            if prop(d, "Adapter").as_str() != Some(adapter.as_str()) {
                return None;
            }
            let address = prop(d, "Address").as_str().unwrap_or("").to_string();
            let name = prop(d, "Alias").as_str().or(prop(d, "Name").as_str()).filter(|s| !s.is_empty()).unwrap_or(&address).to_string();
            let dev = Device {
                name,
                address,
                paired: prop(d, "Paired").as_bool().unwrap_or(false),
                connected: prop(d, "Connected").as_bool().unwrap_or(false),
                battery: ifcs.get("org.bluez.Battery1").and_then(|b| prop(b, "Percentage").as_u64()).map(|p| p.min(100) as u8),
            };
            (dev.paired || dev.connected).then_some(dev)
        })
        .collect();
    devices.sort_by(|a, b| b.connected.cmp(&a.connected).then(a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    Some(Bt { powered, devices, busy: None, error: None })
}

/// A BlueZ signal that changes what the bar shows (not a signal strength or a discovery tick).
fn relevant(member: &str, iface: &str, changed: &[&str]) -> bool {
    match member {
        "InterfacesAdded" | "InterfacesRemoved" | "NameOwnerChanged" => true,
        "PropertiesChanged" => {
            matches!(iface, "org.bluez.Adapter1" | "org.bluez.Device1" | "org.bluez.Battery1")
                && changed.iter().any(|k| matches!(*k, "Powered" | "Connected" | "Paired" | "Alias" | "Name" | "Percentage"))
        }
        _ => false,
    }
}

fn read(hub: &Hub) {
    let snap = run("busctl", &["--system", "--json=short", "call", "org.bluez", "/", "org.freedesktop.DBus.ObjectManager", "GetManagedObjects"])
        .ok()
        .and_then(|t| parse_objects(&t));
    hub.update(|s| {
        let next = snap.map(|mut b| {
            // An action under way and its outcome outlive a re-read.
            if let Some(old) = &s.bt {
                b.busy = old.busy.clone();
                b.error = old.error.clone();
            }
            b
        });
        std::mem::replace(&mut s.bt, next.clone()) != next
    });
}

pub fn start(hub: Hub) {
    if !has("busctl") {
        return;
    }
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    std::thread::spawn(move || loop {
        read(&hub);
        if rx.recv().is_err() {
            return;
        }
        // A burst (a device connecting changes several properties) is one read.
        while rx.recv_timeout(Duration::from_millis(300)).is_ok() {}
    });
    std::thread::spawn(move || listen(tx));
}

/// Sends a tick for every relevant BlueZ signal; returns when there is no system bus.
fn listen(tx: std::sync::mpsc::Sender<()>) {
    use std::collections::HashMap;
    use zbus::zvariant::OwnedValue;
    let Ok(conn) = zbus::blocking::Connection::system() else { return };
    let rules = || -> zbus::Result<[zbus::MatchRule<'static>; 2]> {
        Ok([
            zbus::MatchRule::builder().msg_type(zbus::message::Type::Signal).sender("org.bluez")?.build(),
            zbus::MatchRule::builder()
                .msg_type(zbus::message::Type::Signal)
                .interface("org.freedesktop.DBus")?
                .member("NameOwnerChanged")?
                .add_arg("org.bluez")?
                .build(),
        ])
    };
    let Ok([bluez, owner]) = rules() else { return };
    // The owner change on its own thread: both iterators block.
    if let Ok(it) = zbus::blocking::MessageIterator::for_match_rule(owner, &conn, Some(8)) {
        let tx = tx.clone();
        std::thread::spawn(move || {
            for _ in it {
                if tx.send(()).is_err() {
                    return;
                }
            }
        });
    }
    let Ok(it) = zbus::blocking::MessageIterator::for_match_rule(bluez, &conn, Some(64)) else { return };
    for msg in it.flatten() {
        let header = msg.header();
        let member = header.member().map(|m| m.as_str().to_string()).unwrap_or_default();
        let hit = if member == "PropertiesChanged" {
            msg.body()
                .deserialize::<(String, HashMap<String, OwnedValue>, Vec<String>)>()
                .map_or(false, |(iface, changed, gone)| {
                    let keys: Vec<&str> = changed.keys().map(String::as_str).chain(gone.iter().map(String::as_str)).collect();
                    relevant(&member, &iface, &keys)
                })
        } else {
            relevant(&member, "", &[])
        };
        if hit && tx.send(()).is_err() {
            return;
        }
    }
}

/// bluetoothctl prints "Failed to ..." / "org.bluez.Error..." and (older versions) still exits 0.
fn ctl(args: &[&str]) -> Result<(), String> {
    let out = run("bluetoothctl", args)?;
    match out.lines().map(str::trim).find(|l| l.starts_with("Failed") || l.contains("org.bluez.Error") || l.starts_with("No default controller")) {
        Some(l) => Err(l.to_string()),
        None => Ok(()),
    }
}

/// Runs a bluetoothctl action on a thread, `what` marked busy until it ends.
fn act(hub: &Hub, what: String, args: Vec<String>) {
    if !has("bluetoothctl") {
        hub.update(|s| s.bt.as_mut().map_or(false, |b| b.error.replace(t("bt_no_ctl").to_string()).is_none()));
        return;
    }
    let busy = hub.read().bt.as_ref().map_or(true, |b| b.busy.is_some());
    if busy {
        return;
    }
    hub.update(|s| s.bt.as_mut().map_or(false, |b| {
        b.busy = Some(what);
        b.error = None;
        true
    }));
    let hub = hub.clone();
    std::thread::spawn(move || {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let r = ctl(&args);
        hub.update(|s| s.bt.as_mut().map_or(false, |b| {
            b.busy = None;
            b.error = r.err();
            true
        }));
        read(&hub);
    });
}

pub fn set_power(hub: &Hub, on: bool) {
    act(hub, "power".into(), vec!["power".into(), if on { "on" } else { "off" }.into()]);
}

/// Connects a device, or disconnects a connected one.
pub fn toggle(hub: &Hub, d: &Device) {
    let args = if d.connected { vec!["--timeout", "10", "disconnect", &d.address] } else { vec!["--timeout", "20", "connect", &d.address] };
    act(hub, d.address.clone(), args.into_iter().map(String::from).collect());
}

impl Bar {
    /// The bar key: the rune (lit while the radio is on) and the connected device's name.
    pub(crate) fn bt_module(&self, b: &Bt, cx: &mut Context<Self>) -> AnyElement {
        let lit = if b.powered { RUNE } else { [0; 7] };
        let text = b.connected().next().map(|d| (short(&d.name, 12), style::muted()));
        self.module(Module::Bluetooth, glyph(lit, RUNE, style::text(), dim()).into_any_element(), text, cx)
    }

    pub(super) fn bt_panel(&mut self, b: &Bt, cx: &mut Context<Self>) -> PanelRows {
        let mut r = PanelRows::new();
        let on = b.powered;
        let power = if b.busy.as_deref() == Some("power") {
            value(t("bt_switching"), style::muted()).into_any_element()
        } else {
            key("bt-power", if on { t("bt_on_key") } else { t("bt_off_key") }, on)
                .on_mouse_down(MouseButton::Left, cx.listener(move |bar, _, _, cx| {
                    set_power(&bar.hub, !on);
                    cx.notify();
                }))
                .into_any_element()
        };
        r.add(HEAD, line(label(t("bluetooth"), style::muted()), power));
        if let Some(e) = &b.error {
            r.add(ROW, line(value(short(e, 52), style::red()), nothing())); // red: NEEDS-YOU (the action failed)
        }
        if on {
            r.add(LABEL_H, line(label(t("bt_devices"), style::muted()), nothing()));
            if b.devices.is_empty() {
                r.add(ROW, line(value(t("bt_none"), style::faint()), nothing()));
            }
            for (i, d) in b.devices.iter().take(MAX_DEVICES).enumerate() {
                let status = if b.busy.as_deref() == Some(d.address.as_str()) {
                    t(if d.connected { "bt_disconnecting" } else { "connecting" }).to_string()
                } else {
                    match (d.connected, d.battery) {
                        (true, Some(p)) => format!("{p}%"),
                        (true, None) => t("connected").to_string(),
                        _ => String::new(),
                    }
                };
                let pick = d.clone();
                r.add(
                    ROW,
                    button_row(format!("bt-dev-{i}"))
                        .child(line(
                            value(short(&d.name, 30), if d.connected { style::text() } else { style::muted() }),
                            div()
                                .flex()
                                .items_center()
                                .gap(px(10.0))
                                .child(label(status, style::muted()))
                                .child(div().size(px(6.0)).rounded_full().bg(if d.connected { style::text() } else { style::segment_future() })),
                        ))
                        .on_mouse_down(MouseButton::Left, cx.listener(move |bar, _, _, cx| {
                            toggle(&bar.hub, &pick);
                            cx.notify();
                        })),
                );
            }
        } else {
            r.add(ROW, line(value(t("bt_off"), style::muted()), nothing()));
        }
        r.add(SEP, rule());
        r.add(ROW, super::panels::settings_row("bt-settings", t("bt_settings"), "os-settings bluetooth", cx));
        r
    }
}

/// The bar shows the key: an adapter is there.
pub fn shown(st: &Status) -> bool {
    st.bt.is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    const OBJECTS: &str = r#"{"type":"a{oa{sa{sv}}}","data":[{
      "/org/bluez":{"org.bluez.AgentManager1":{}},
      "/org/bluez/hci0":{"org.bluez.Adapter1":{"Address":{"type":"s","data":"AA:BB:CC:00:11:22"},"Alias":{"type":"s","data":"os"},
         "Powered":{"type":"b","data":true}}},
      "/org/bluez/hci0/dev_11":{"org.bluez.Device1":{"Address":{"type":"s","data":"11:11:11:11:11:11"},"Name":{"type":"s","data":"Buds"},
         "Paired":{"type":"b","data":true},"Connected":{"type":"b","data":true},"Adapter":{"type":"o","data":"/org/bluez/hci0"}},
         "org.bluez.Battery1":{"Percentage":{"type":"y","data":75}}},
      "/org/bluez/hci0/dev_33":{"org.bluez.Device1":{"Address":{"type":"s","data":"33:33:33:33:33:33"},"Alias":{"type":"s","data":"keyboard"},
         "Paired":{"type":"b","data":true},"Connected":{"type":"b","data":false},"Adapter":{"type":"o","data":"/org/bluez/hci0"}}},
      "/org/bluez/hci0/dev_22":{"org.bluez.Device1":{"Address":{"type":"s","data":"22:22:22:22:22:22"},
         "RSSI":{"type":"n","data":-60},"Paired":{"type":"b","data":false},"Adapter":{"type":"o","data":"/org/bluez/hci0"}}}
    }]}"#;

    #[test]
    fn snapshot_lists_paired_devices_connected_first() {
        let bt = parse_objects(OBJECTS).unwrap();
        assert!(bt.powered);
        let names: Vec<&str> = bt.devices.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(names, ["Buds", "keyboard"], "a device only seen nearby is not listed");
        assert_eq!((bt.devices[0].battery, bt.devices[0].connected), (Some(75), true));
        assert_eq!(bt.connected().count(), 1);
    }

    #[test]
    fn no_adapter_hides_the_key() {
        assert!(parse_objects(r#"{"type":"a{oa{sa{sv}}}","data":[{"/org/bluez":{"org.bluez.AgentManager1":{}}}]}"#).is_none());
        assert!(parse_objects("").is_none());
        assert!(!shown(&Status::default()));
        let st = Status { bt: parse_objects(OBJECTS), ..Default::default() };
        assert!(shown(&st));
    }

    #[test]
    fn powered_adapter_wins() {
        let t = r#"{"data":[{
          "/org/bluez/hci0":{"org.bluez.Adapter1":{"Powered":{"type":"b","data":false}}},
          "/org/bluez/hci1":{"org.bluez.Adapter1":{"Powered":{"type":"b","data":true}}}}]}"#;
        assert!(parse_objects(t).unwrap().powered);
    }

    #[test]
    fn only_shown_changes_read_again() {
        assert!(relevant("PropertiesChanged", "org.bluez.Device1", &["Connected"]));
        assert!(relevant("PropertiesChanged", "org.bluez.Adapter1", &["Powered", "Class"]));
        assert!(relevant("PropertiesChanged", "org.bluez.Battery1", &["Percentage"]));
        assert!(!relevant("PropertiesChanged", "org.bluez.Device1", &["RSSI", "ManufacturerData"]));
        assert!(!relevant("PropertiesChanged", "org.bluez.Adapter1", &["Discovering"]));
        assert!(!relevant("PropertiesChanged", "org.bluez.MediaTransport1", &["Volume"]));
        assert!(relevant("InterfacesAdded", "", &[]));
        assert!(relevant("NameOwnerChanged", "", &[]));
    }

    #[test]
    fn rune_fits_seven_bits() {
        assert!(RUNE.iter().all(|r| r & 0x80 == 0));
    }
}
