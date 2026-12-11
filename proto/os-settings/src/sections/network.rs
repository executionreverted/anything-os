//! Network: connections with their addresses, the Wi-Fi radio, visible networks (connect, hidden
//! network), details of the connected one, saved networks (forget), and remote login (remote.rs).
use super::{list_row, loading, signal_bars, text_box, Body, Ctl, Val};
use crate::wifi::{self, Net, Wifi};
use crate::{i18n, ui, Field, Load, Settings};
use gpui::{div, prelude::*, px, ClickEvent, Context, Div, SharedString};
use os_ui::icons::Icon;
use os_ui::style;

impl Settings {
    /// `rescan`: Some(true) = user asked for a fresh scan, Some(false) = quiet poll, None = first load.
    pub(crate) fn load_network(&mut self, rescan: Option<bool>, cx: &mut Context<Self>) {
        self.load_firewall(cx);
        let quiet = rescan == Some(false);
        if !quiet {
            self.net_scanning = true;
        }
        self.read_once(if quiet { "net" } else { "net-scan" }, cx, move || wifi::snapshot(rescan), move |this, r, _| {
            if !quiet {
                this.net_scanning = false;
            }
            match r {
                Ok(n) => this.net.replace(n) || !quiet,
                Err(e) => {
                    this.net = Load::Failed(e.text());
                    true
                }
            }
        });
    }

    fn select_wifi(&mut self, ssid: Option<String>, open: bool) {
        self.password.clear();
        self.net_msg = None;
        self.hidden_open = false;
        self.field = if ssid.is_some() && !open { Some(Field::Password) } else { None };
        self.wifi_sel = ssid;
    }

    pub(crate) fn close_connect(&mut self) {
        self.password.clear();
        self.ssid_edit.clear();
        self.hidden_open = false;
        self.wifi_sel = None;
        self.field = None;
    }

    fn net_action(&mut self, cx: &mut Context<Self>, busy_text: &'static str, ok_text: String, work: impl FnOnce() -> Result<(), crate::sys::CmdErr> + Send + 'static) {
        self.net_busy = true;
        self.net_msg = Some(Ok(i18n::t(busy_text).to_string()));
        self.bg(cx, work, move |this, r, cx| {
            this.net_busy = false;
            this.net_msg = Some(r.map(|_| ok_text).map_err(|e| e.text()));
            this.load_network(None, cx);
        });
    }

    pub(crate) fn connect_wifi(&mut self, cx: &mut Context<Self>) {
        let Some(ssid) = self.wifi_sel.clone() else { return };
        let seen = self.net.ready().and_then(|n| n.wifi.iter().find(|w| w.ssid == ssid));
        let (saved, security) = (seen.and_then(|w| w.saved.clone()), seen.map(|w| w.security.clone()));
        // Take the password out of the view state right away; it only lives in the nmcli call.
        let pw = std::mem::take(&mut self.password);
        self.close_connect();
        let done = i18n::tf("connected_to", &ssid);
        match saved {
            Some(uuid) if pw.is_empty() => self.net_action(cx, "connecting", done, move || wifi::up(&uuid)),
            _ => self.net_action(cx, "connecting", done, move || wifi::connect(&ssid, security.as_deref(), pw, false)),
        }
    }

    pub(crate) fn connect_hidden(&mut self, cx: &mut Context<Self>) {
        let ssid = self.ssid_edit.trim().to_string();
        if ssid.is_empty() {
            self.field = Some(Field::HiddenSsid);
            return;
        }
        let pw = std::mem::take(&mut self.password);
        self.close_connect();
        let done = i18n::tf("connected_to", &ssid);
        self.net_action(cx, "connecting", done, move || wifi::connect(&ssid, None, pw, true));
    }

    pub(super) fn network(&mut self, b: &mut Body, cx: &mut Context<Self>) {
        let net = match &self.net {
            Load::Loading => return b.push(loading()),
            Load::Failed(e) => {
                return b.push(
                    ui::module()
                        .child(ui::head(i18n::t("connection")))
                        .child(div().flex().items_center().gap(px(12.0)).child(ui::status(i18n::t("not_available"))))
                        .child(ui::note(i18n::t("nmcli_missing")))
                        .child(ui::error(e)),
                )
            }
            Load::Ready(n) => n.clone(),
        };
        self.rows(b, None, &["wifi"], cx);
        b.push(self.connections(&net));
        if net.has_wifi_device && net.radio_on {
            b.push(self.wifi_module(&net, cx));
        }
        b.push(self.saved_module(&net, cx));
        self.remote_section(b, cx);
    }

    pub(super) fn network_ctl(&self, id: &str) -> Ctl {
        if id == "ssh_access" {
            return self.remote_ctl();
        }
        let n = match &self.net {
            Load::Loading => return Ctl::Loading,
            Load::Failed(e) => return Ctl::Off(e.clone()),
            Load::Ready(n) => n,
        };
        match id {
            "wifi" if !n.radio_hw => Ctl::Off(i18n::t("radio_hw_missing").to_string()),
            "wifi" if !n.has_wifi_device => Ctl::Off(i18n::t("no_wifi_device").to_string()),
            "wifi" if self.net_busy => Ctl::Loading,
            "wifi" => Ctl::Toggle(n.radio_on),
            "wifi_networks" => Ctl::Open(n.wifi.iter().find(|w| w.in_use).map(|w| w.ssid.clone()).unwrap_or_default()),
            "saved_networks" => Ctl::Open(n.saved.len().to_string()),
            _ => Ctl::Hidden,
        }
    }

    pub(super) fn network_set(&mut self, id: &'static str, v: Val, cx: &mut Context<Self>) {
        if let ("ssh_access", Val::Bool(on)) = (id, &v) {
            return self.remote_set(*on, cx);
        }
        if let ("wifi", Val::Bool(on)) = (id, v) {
            self.close_connect();
            let text = i18n::t(if on { "radio_on" } else { "radio_off" }).to_string();
            self.net_action(cx, "loading", text, move || wifi::set_radio(on));
        }
    }

    fn connections(&self, net: &Net) -> Div {
        ui::module()
            .child(ui::head(i18n::t("connection")))
            .children(net.devices.iter().map(|d| {
                let up = d.up();
                let mut facts: Vec<String> = Vec::new();
                if up {
                    facts.extend(d.ip4.iter().map(|a| format!("IPV4 {a}")));
                    if !d.gateway.is_empty() {
                        facts.push(format!("{} {}", i18n::t("gateway"), d.gateway));
                    }
                    if !d.dns.is_empty() {
                        facts.push(format!("DNS {}", d.dns.join(", ")));
                    }
                    facts.extend(d.ip6.iter().take(1).map(|a| format!("IPV6 {a}")));
                }
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .py(px(8.0))
                    .border_t_1()
                    .border_color(style::edge())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(12.0))
                            .child(ui::dot(up))
                            .child(div().w(px(90.0)).child(ui::label(&d.device)))
                            .child(div().w(px(90.0)).child(ui::label(&d.kind).text_color(style::faint())))
                            .child(ui::mono(if d.connection.is_empty() { i18n::t("no_connection").to_string() } else { d.connection.clone() }).flex_1().min_w_0().truncate())
                            .child(ui::label(&d.state).text_color(if up { style::text() } else { style::faint() })),
                    )
                    .when(!facts.is_empty(), |x| x.child(div().pl(px(18.0)).flex().flex_wrap().gap_x(px(16.0)).gap_y(px(2.0)).children(facts.into_iter().map(|f| ui::label(f).text_color(style::faint())))))
            }))
            .when(net.devices.is_empty(), |d| d.child(ui::status(i18n::t("no_connection"))))
    }

    fn wifi_module(&mut self, net: &Net, cx: &mut Context<Self>) -> Div {
        let busy = self.net_busy || self.net_scanning;
        let keys = div()
            .flex()
            .gap(px(8.0))
                .when(!busy, |d| {
                    d.child(ui::icon_key("wifi-rescan", Icon::Refresh, i18n::t("rescan")).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.load_network(Some(true), cx);
                        cx.notify();
                    })))
                })
                .child(ui::key("wifi-hidden", i18n::t("hidden_network"), self.hidden_open).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    let open = !this.hidden_open;
                    this.close_connect();
                    this.hidden_open = open;
                    this.net_msg = None;
                    if open {
                        this.field = Some(Field::HiddenSsid);
                    }
                    cx.notify();
                })));
        let mut m = ui::module().child(ui::head(i18n::t("l_wifi_networks")).child(keys));
        if self.hidden_open {
            m = m.child(self.hidden_box(cx));
        }
        if net.wifi.is_empty() {
            m = m.child(ui::status(i18n::t("no_wifi")));
        }
        let sel = self.wifi_sel.clone();
        for (i, w) in net.wifi.iter().enumerate() {
            let is_sel = sel.as_deref() == Some(w.ssid.as_str());
            m = m.child(self.wifi_row(i, w, is_sel, cx));
            if w.in_use {
                m = m.child(self.connected_box(net, w, cx));
            } else if is_sel {
                m = m.child(self.connect_box(w, cx));
            }
        }
        m.when_some(ui::message(&self.net_msg), |d, msg| d.child(msg))
    }

    fn wifi_row(&self, i: usize, w: &Wifi, is_sel: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let ssid = w.ssid.clone();
        let (open, in_use, saved) = (w.open(), w.in_use, w.saved.is_some());
        div()
            .id(SharedString::from(format!("wifi-{i}")))
            .flex()
            .items_center()
            .gap(px(12.0))
            .px(px(10.0))
            .py(px(8.0))
            .rounded(px(10.0))
            .when(!in_use, |d| d.cursor_pointer().hover(|s| s.bg(style::tile_hover())))
            .when(is_sel || in_use, |d| d.bg(style::key()))
            .child(ui::dot(in_use))
            .child(ui::mono(w.ssid.clone()).flex_1().min_w_0().truncate())
            .when(saved, |d| d.child(ui::label(i18n::t("saved_tag")).text_color(style::muted())))
            .child(ui::label(if open { i18n::t("open_network").to_string() } else { w.security.clone() }).text_color(style::faint()))
            .child(signal_bars(w.signal))
            .child(div().w(px(28.0)).child(ui::label(format!("{}", w.signal))))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                if in_use {
                    return;
                }
                if this.wifi_sel.as_deref() == Some(ssid.as_str()) {
                    this.close_connect();
                } else {
                    // A saved network already has its password in NetworkManager.
                    this.select_wifi(Some(ssid.clone()), open || saved);
                }
                cx.notify();
            }))
    }

    /// Details of the network in use, and a disconnect key.
    fn connected_box(&self, net: &Net, w: &Wifi, cx: &mut Context<Self>) -> Div {
        let dev = net.wifi_device();
        let ip = dev.map(|d| d.ip4.join(", ")).filter(|s| !s.is_empty()).unwrap_or_else(|| "--".into());
        let uuid = dev.and_then(|d| net.saved.iter().find(|s| s.active && s.name == d.connection)).map(|s| s.uuid.clone()).or_else(|| w.saved.clone());
        let busy = self.net_busy;
        sub_box()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(ui::kv(i18n::t("signal"), format!("{}%", w.signal)))
                    .child(ui::kv(i18n::t("security"), if w.open() { i18n::t("open_network").to_string() } else { w.security.clone() }))
                    .child(ui::kv(i18n::t("channel"), format!("{}, {}", w.chan, w.rate)))
                    .child(ui::kv("IPV4", ip))
                    .when_some(dev.filter(|d| !d.gateway.is_empty()), |x, d| x.child(ui::kv(i18n::t("gateway"), d.gateway.clone()))),
            )
            .when_some(uuid, |x, uuid| {
                let ssid = w.ssid.clone();
                x.child(div().flex().child(if busy {
                    ui::key_off("wifi-disconnect", i18n::t("disconnect"))
                } else {
                    ui::key("wifi-disconnect", i18n::t("disconnect"), false).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        let uuid = uuid.clone();
                        this.net_action(cx, "loading", i18n::tf("disconnected_from", &ssid), move || wifi::down(&uuid));
                        cx.notify();
                    }))
                }))
            })
    }

    fn connect_box(&self, w: &Wifi, cx: &mut Context<Self>) -> Div {
        let busy = self.net_busy;
        let needs_pw = !w.open() && w.saved.is_none();
        let field = needs_pw.then(|| self.password_field(cx));
        let can = !busy && (!needs_pw || !self.password.is_empty());
        sub_box().children(field).child(
            div()
                .flex()
                .gap(px(8.0))
                .child(if can {
                    ui::key("wifi-connect", i18n::t("connect"), false).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.connect_wifi(cx);
                        cx.notify();
                    }))
                } else {
                    ui::key_off("wifi-connect", if busy { i18n::t("connecting") } else { i18n::t("connect") })
                })
                .child(ui::key("wifi-cancel", i18n::t("cancel"), false).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.close_connect();
                    cx.notify();
                }))),
        )
    }

    fn hidden_box(&self, cx: &mut Context<Self>) -> Div {
        let can = !self.net_busy && !self.ssid_edit.trim().is_empty();
        sub_box()
            .ml(px(0.0))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(ui::label(i18n::t("network_name")))
                    .child(text_box("hidden-ssid", self.input(Field::HiddenSsid), self.field == Some(Field::HiddenSsid)).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.field = Some(Field::HiddenSsid);
                        cx.notify();
                    }))),
            )
            .child(self.password_field(cx))
            .child(ui::label(i18n::t("hidden_hint")).text_color(style::faint()))
            .child(
                div()
                    .flex()
                    .gap(px(8.0))
                    .child(if can {
                        ui::key("hidden-connect", i18n::t("connect"), false).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.connect_hidden(cx);
                            cx.notify();
                        }))
                    } else {
                        ui::key_off("hidden-connect", i18n::t("connect"))
                    })
                    .child(ui::key("hidden-cancel", i18n::t("cancel"), false).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.close_connect();
                        cx.notify();
                    }))),
            )
    }

    fn password_field(&self, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(ui::label(i18n::t("password")))
            .child(text_box("pw-field", self.input(Field::Password), self.field == Some(Field::Password)).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.field = Some(Field::Password);
                cx.notify();
            })))
            .child(ui::label(i18n::t("password_hint")).text_color(style::faint()))
    }

    fn saved_module(&self, net: &Net, cx: &mut Context<Self>) -> Div {
        let mut m = ui::module().child(ui::head(i18n::t("saved_networks")).child(ui::label(format!("{}", net.saved.len())).text_color(style::faint())));
        if net.saved.is_empty() {
            return m.child(ui::status(i18n::t("no_saved")));
        }
        for s in &net.saved {
            let (uuid, name) = (s.uuid.clone(), s.name.clone());
            let forget = self.armed_key(format!("forget-{}", s.uuid), i18n::t("forget"), cx, move |this, cx| {
                let (uuid, name) = (uuid.clone(), name.clone());
                this.net_action(cx, "loading", i18n::tf("forgotten", &name), move || wifi::forget(&uuid));
            });
            m = m.child(
                list_row()
                    .child(ui::dot(s.active))
                    .child(ui::mono(s.name.clone()).flex_1().min_w_0().truncate())
                    .child(ui::label(if s.autoconnect { i18n::t("autoconnect") } else { i18n::t("manual") }).text_color(style::faint()))
                    .child(forget),
            );
        }
        m.child(ui::label(i18n::t("forget_hint")).text_color(style::faint()))
    }
}

/// Indented box under a list row.
fn sub_box() -> Div {
    div().flex().flex_col().gap(px(10.0)).ml(px(28.0)).p(px(12.0)).rounded(px(12.0)).border_1().border_color(style::edge())
}
