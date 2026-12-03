//! Bluetooth: adapter power / visibility / scan, paired devices (connect, disconnect, forget) and
//! nearby devices (pair). Live while visible: the snapshot is re-read every 2 s.
use super::{list_row, loading, missing, Body, Ctl, Val};
use crate::bt::{self, Bt, Device};
use crate::{i18n, ui, Load, Settings};
use gpui::{div, prelude::*, px, AnyElement, ClickEvent, Context, Div, SharedString};
use os_ui::style;

impl Settings {
    pub(crate) fn load_bt(&mut self, cx: &mut Context<Self>) {
        self.read_once("bt", cx, bt::snapshot, |this, r, _| this.bt.replace(r));
    }

    /// Runs one bluetoothctl action; `what` marks the busy key ("power", "scan" or an address).
    fn bt_action(&mut self, what: String, ok_text: String, cx: &mut Context<Self>, work: impl FnOnce() -> Result<(), crate::sys::CmdErr> + Send + 'static) {
        if self.bt_busy.is_some() {
            return;
        }
        self.bt_busy = Some(what);
        self.bt_msg = None;
        self.bg(cx, work, move |this, r, cx| {
            this.bt_busy = None;
            this.bt_msg = Some(r.map(|_| ok_text).map_err(|e| e.text()));
            this.load_bt(cx);
        });
    }

    pub(super) fn bluetooth_ctl(&self, id: &str) -> Ctl {
        let b = match &self.bt {
            Load::Loading => return Ctl::Loading,
            Load::Failed(e) => return Ctl::Off(e.clone()),
            Load::Ready(Err(_)) => return Ctl::Off(i18n::t("not_available").to_string()),
            Load::Ready(Ok(b)) => b,
        };
        let busy = self.bt_busy.is_some();
        match id {
            "bt_power" if busy => Ctl::Loading,
            "bt_power" => Ctl::Toggle(b.adapter.powered),
            "bt_visible" if !b.adapter.powered => Ctl::Off(i18n::t("bt_off").to_string()),
            "bt_visible" if busy => Ctl::Loading,
            "bt_visible" => Ctl::Toggle(b.adapter.discoverable),
            "bt_devices" => Ctl::Open(i18n::tf("count_connected", b.devices.iter().filter(|d| d.connected).count())),
            _ => Ctl::Hidden,
        }
    }

    pub(super) fn bluetooth_set(&mut self, id: &'static str, v: Val, cx: &mut Context<Self>) {
        match (id, v) {
            ("bt_power", Val::Bool(on)) => {
                let text = i18n::t(if on { "power_on" } else { "power_off" }).to_string();
                self.bt_action("power".into(), text, cx, move || bt::set_power(on));
            }
            ("bt_visible", Val::Bool(on)) => {
                let text = i18n::t(if on { "visible_to_others" } else { "hidden_from_others" }).to_string();
                self.bt_action("discoverable".into(), text, cx, move || bt::set_discoverable(on));
            }
            _ => {}
        }
    }

    pub(super) fn bluetooth(&mut self, b: &mut Body, cx: &mut Context<Self>) {
        if matches!(self.bt, Load::Ready(Ok(_))) {
            self.rows(b, None, &["bt_power", "bt_visible"], cx);
        }
        for e in self.bluetooth_modules(cx) {
            b.push(e);
        }
    }

    fn bluetooth_modules(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let b = match &self.bt {
            Load::Loading => return vec![loading()],
            Load::Failed(e) => return vec![super::failed(i18n::t("adapter"), e)],
            Load::Ready(Err(m)) => {
                let note = if m.checks.iter().any(|(n, ok)| *n == "adapter" && !ok) && m.checks.iter().take(2).all(|(_, ok)| *ok) {
                    i18n::t("bt_no_adapter")
                } else {
                    i18n::t("bt_missing")
                };
                return vec![
                    missing(i18n::t("adapter"), note, &m.checks, &m.detail),
                    ui::module().child(ui::note(i18n::t("bt_packages"))).into_any_element(),
                ];
            }
            Load::Ready(Ok(b)) => b.clone(),
        };
        let mut out = vec![self.adapter_module(&b, cx).into_any_element()];
        let paired: Vec<&Device> = b.devices.iter().filter(|d| d.paired).collect();
        let nearby: Vec<&Device> = b.devices.iter().filter(|d| !d.paired).collect();
        let mut pm = ui::module().child(ui::head(i18n::t("paired_devices")).child(ui::label(format!("{}", paired.len())).text_color(style::faint())));
        if paired.is_empty() {
            pm = pm.child(ui::status(i18n::t("no_paired")));
        }
        for d in paired {
            pm = pm.child(self.bt_row(d, b.adapter.powered, cx));
        }
        out.push(pm.into_any_element());
        let mut nm = ui::module().child(ui::head(i18n::t("nearby_devices")).child(ui::label(format!("{}", nearby.len())).text_color(style::faint())));
        if !b.adapter.powered {
            nm = nm.child(ui::status(i18n::t("bt_off")));
        } else if nearby.is_empty() {
            nm = nm.child(ui::status(i18n::t("no_nearby")));
        } else {
            for d in nearby {
                nm = nm.child(self.bt_row(d, true, cx));
            }
            nm = nm.child(ui::label(i18n::t("pair_hint")).text_color(style::faint()));
        }
        out.push(nm.into_any_element());
        out
    }

    fn adapter_module(&mut self, b: &Bt, cx: &mut Context<Self>) -> Div {
        let a = &b.adapter;
        let busy = self.bt_busy.is_some();
        let scanning = a.discovering || self.bt_busy.as_deref() == Some("scan");
        let scan = if busy || !a.powered || scanning {
            ui::key_off("bt-scan", if scanning { i18n::t("scanning") } else { i18n::t("scan") })
        } else {
            ui::key("bt-scan", i18n::t("scan"), false).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.bt_action("scan".into(), i18n::t("scan_done").to_string(), cx, bt::scan);
                cx.notify();
            }))
        };
        ui::module()
            .child(ui::head(i18n::t("adapter")).child(scan))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(ui::kv(i18n::t("name"), if a.name.is_empty() { "--".to_string() } else { a.name.clone() }))
                    .child(ui::kv(i18n::t("address"), a.address.clone())),
            )
            .when(scanning, |d| d.child(ui::status(i18n::tf("scanning_for", bt::SCAN_SECS))))
            .when_some(ui::message(&self.bt_msg), |d, m| d.child(m))
    }

    fn bt_row(&self, d: &Device, powered: bool, cx: &mut Context<Self>) -> Div {
        let mac = d.address.clone();
        let busy_here = self.bt_busy.as_deref() == Some(mac.as_str());
        let idle = self.bt_busy.is_none() && powered;
        let name = d.name.clone();
        let mut keys = div().flex().gap(px(8.0));
        if busy_here {
            keys = keys.child(ui::key_off(SharedString::from(format!("bt-busy-{mac}")), i18n::t("working")));
        } else if !d.paired {
            keys = keys.child(if idle {
                let (m, n) = (mac.clone(), name.clone());
                ui::key(SharedString::from(format!("bt-pair-{mac}")), i18n::t("pair"), false).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    let m2 = m.clone();
                    this.bt_action(m.clone(), i18n::tf("paired_with", &n), cx, move || bt::pair(&m2));
                    cx.notify();
                }))
            } else {
                ui::key_off(SharedString::from(format!("bt-pair-{mac}")), i18n::t("pair"))
            });
        } else {
            let connected = d.connected;
            let label = if connected { i18n::t("disconnect") } else { i18n::t("connect") };
            keys = keys.child(if idle {
                let (m, n) = (mac.clone(), name.clone());
                ui::key(SharedString::from(format!("bt-conn-{mac}")), label, false).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    let m2 = m.clone();
                    if connected {
                        this.bt_action(m.clone(), i18n::tf("disconnected_from", &n), cx, move || bt::disconnect(&m2));
                    } else {
                        this.bt_action(m.clone(), i18n::tf("connected_to", &n), cx, move || bt::connect(&m2));
                    }
                    cx.notify();
                }))
            } else {
                ui::key_off(SharedString::from(format!("bt-conn-{mac}")), label)
            });
            if self.bt_busy.is_none() {
                let (m, n) = (mac.clone(), name.clone());
                keys = keys.child(self.armed_key(format!("bt-forget-{mac}"), i18n::t("forget"), cx, move |this, cx| {
                    let m2 = m.clone();
                    this.bt_action(m.clone(), i18n::tf("forgotten", &n), cx, move || bt::forget(&m2));
                }));
            }
        }
        list_row()
            .child(ui::dot(d.connected))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(ui::mono(d.name.clone()).truncate())
                    .child(div().flex().gap(px(10.0)).child(ui::label(i18n::t(d.kind_key())).text_color(style::faint())).child(ui::label(d.address.clone()).text_color(style::faint()))),
            )
            .when_some(d.battery, |x, b| x.child(ui::label(i18n::tf("battery", format!("{b}%")))))
            .when(!d.paired, |x| x.when_some(d.rssi, |x, r| x.child(ui::label(format!("{r} DBM")).text_color(style::faint()))))
            .child(keys)
    }
}
