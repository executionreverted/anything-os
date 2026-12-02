//! The seven sections. Each returns a list of modules for the content column.
use crate::i18n::{self, Lang, Upper};
use crate::{sys, ui, Field, Load, Pick, Settings};
use gpui::{div, prelude::*, px, AnyElement, ClickEvent, Context, Div, SharedString};
use os_ui::style;

const SCALES: [f64; 5] = [1.0, 1.25, 1.5, 1.75, 2.0];
const HEARTBEATS: [u64; 5] = [300, 600, 900, 1800, 3600];

impl Settings {
    pub fn section_body(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        match self.section {
            0 => self.language(cx),
            1 => self.display(cx),
            2 => self.sound_section(cx),
            3 => self.network(cx),
            4 => self.agent_section(cx),
            5 => self.data_section(cx),
            _ => self.about_section(cx),
        }
    }

    // ---------------------------------------------------------------------------------------- 01

    fn language(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let cur = i18n::lang();
        let seg = ui::segmented().children([(Lang::En, "ENGLISH"), (Lang::Tr, "TÜRKÇE")].into_iter().map(|(l, name)| {
            ui::segment(SharedString::from(format!("lang-{}", l.code())), name, cur == l).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.set_lang(l, cx);
                cx.notify();
            }))
        }));
        let picker = ui::module()
            .child(ui::module_head(1, i18n::t("ui_language")).child(ui::mono(cur.code().to_uppercase()).text_color(style::faint())))
            .child(div().flex().child(seg))
            .when(std::env::var("OS_LANG").is_ok(), |d| d.child(ui::error(i18n::t("env_override"))));

        let armed = self.restart_armed;
        let restart = ui::module()
            .child(ui::module_head(2, i18n::t("restart_shell")))
            .child(ui::note(i18n::t("lang_note")))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(14.0))
                    .child(
                        ui::key("restart-shell", if armed { i18n::t("restart_confirm") } else { i18n::t("restart_shell") }, false)
                            .when(armed, |d| d.border_color(style::red()).text_color(style::red()))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.restart_shell(cx);
                                cx.notify();
                            })),
                    )
                    .when(armed, |d| {
                        d.child(ui::key("restart-cancel", i18n::t("cancel"), false).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.restart_armed = false;
                            this.lang_msg = None;
                            cx.notify();
                        })))
                    }),
            )
            .when_some(ui::message(&self.lang_msg).filter(|_| !armed), |d, m| d.child(m));
        vec![picker.into_any_element(), restart.into_any_element()]
    }

    // ---------------------------------------------------------------------------------------- 02

    fn display(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let list = match &self.monitors {
            Load::Loading => return vec![loading()],
            Load::Failed(e) => return vec![failed(1, i18n::t("monitor"), e)],
            Load::Ready(l) => l.clone(),
        };
        let mut out = Vec::new();
        if list.is_empty() {
            out.push(ui::module().child(ui::module_head(1, i18n::t("monitor"))).child(ui::status(i18n::t("no_monitors"))).into_any_element());
        }
        for (mi, m) in list.iter().enumerate() {
            let cur = Pick { w: m.width, h: m.height, rate: m.refresh, scale: m.scale };
            let pick = self.picks.get(&m.name).copied().unwrap_or(cur);
            let name = m.name.clone();

            // Resolutions (unique WxH), refresh rates of the picked resolution.
            let mut res: Vec<(u32, u32)> = Vec::new();
            for (w, h, _) in &m.modes {
                if !res.contains(&(*w, *h)) {
                    res.push((*w, *h));
                }
            }
            let rates: Vec<f64> = m.modes.iter().filter(|(w, h, _)| (*w, *h) == (pick.w, pick.h)).map(|(_, _, r)| *r).collect();

            let res_seg = ui::segmented().children(res.into_iter().map(|(w, h)| {
                let n = name.clone();
                let on = (w, h) == (pick.w, pick.h);
                let best_rate = m.modes.iter().filter(|(a, b, _)| (*a, *b) == (w, h)).map(|(_, _, r)| *r).fold(0.0, f64::max);
                ui::segment(SharedString::from(format!("res-{mi}-{w}x{h}")), format!("{w}×{h}"), on).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    if let Some(p) = this.picks.get_mut(&n) {
                        if (p.w, p.h) != (w, h) {
                            p.w = w;
                            p.h = h;
                            p.rate = best_rate;
                        }
                    }
                    this.display_msg = None;
                    cx.notify();
                }))
            }));
            let rate_seg = ui::segmented().children(rates.into_iter().map(|r| {
                let n = name.clone();
                let on = (r - pick.rate).abs() < 0.05;
                ui::segment(SharedString::from(format!("rate-{mi}-{r:.2}")), format!("{r:.2} HZ"), on).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    if let Some(p) = this.picks.get_mut(&n) {
                        p.rate = r;
                    }
                    cx.notify();
                }))
            }));
            let mut scales: Vec<f64> = SCALES.to_vec();
            if !scales.iter().any(|s| (s - m.scale).abs() < 0.01) {
                scales.push(m.scale);
                scales.sort_by(|a, b| a.partial_cmp(b).unwrap());
            }
            let scale_seg = ui::segmented().children(scales.into_iter().map(|s| {
                let n = name.clone();
                let on = (s - pick.scale).abs() < 0.01;
                ui::segment(SharedString::from(format!("scale-{mi}-{s}")), format!("{}×", sys::fmt_scale(s)), on).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    if let Some(p) = this.picks.get_mut(&n) {
                        p.scale = s;
                    }
                    cx.notify();
                }))
            }));

            let changed = pick != cur;
            let busy = self.display_busy;
            let apply = if changed && !busy {
                let n = name.clone();
                ui::key(SharedString::from(format!("apply-{mi}")), i18n::t("apply"), false).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.apply_display(n.clone(), cx);
                    cx.notify();
                }))
            } else {
                ui::key_off(SharedString::from(format!("apply-{mi}")), i18n::t("apply"))
            };
            let revert = changed.then(|| {
                let n = name.clone();
                ui::key(SharedString::from(format!("revert-{mi}")), i18n::t("cancel"), false).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.picks.insert(n.clone(), cur);
                    cx.notify();
                }))
            });

            let title = if m.description.is_empty() { m.name.clone() } else { format!("{} · {}", m.name, m.description) };
            let module = ui::module()
                .child(ui::module_head(mi + 1, &format!("{} · {}", i18n::t("monitor"), title)).child(ui::key("display-refresh", i18n::t("refresh"), false).on_click(
                    cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.display_msg = None;
                        this.load_display(cx);
                        cx.notify();
                    }),
                )))
                .child(
                    div()
                        .flex()
                        .items_start()
                        .gap(px(24.0))
                        .child(value_block(i18n::t("current"), ui::dots(&format!("{}", m.width), 3.0), format!("{}×{}", m.width, m.height)))
                        .child(value_block(i18n::t("refresh_rate"), ui::dots(&format!("{:.0}", m.refresh), 3.0), "HZ".into()))
                        .child(value_block(i18n::t("scale"), ui::dots(&sys::fmt_scale(m.scale), 3.0), format!("{},{}", m.x, m.y))),
                )
                .child(row(i18n::t("resolution"), res_seg))
                .child(row(i18n::t("refresh_rate"), rate_seg))
                .child(row(i18n::t("scale"), scale_seg))
                .child(div().flex().items_center().gap(px(10.0)).child(apply).children(revert).when(busy, |d| d.child(ui::status(i18n::t("loading")))));
            out.push(module.into_any_element());
        }
        let mut foot = ui::module().child(ui::note(i18n::t("display_note")));
        if let Some(m) = ui::message(&self.display_msg) {
            foot = foot.child(m);
        }
        out.push(foot.into_any_element());
        out
    }

    // ---------------------------------------------------------------------------------------- 03

    fn sound_section(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let head = ui::module_head(1, i18n::t("output_volume")).child(ui::key("sound-refresh", i18n::t("refresh"), false).on_click(cx.listener(
            |this, _: &ClickEvent, _, cx| {
                this.sound_msg = None;
                this.load_sound(cx);
                cx.notify();
            },
        )));
        let s = match &self.sound {
            Load::Loading => return vec![loading()],
            Load::Failed(e) => {
                return vec![ui::module()
                    .child(head)
                    .child(div().flex().items_center().gap(px(12.0)).child(ui::dot(false)).child(ui::dots("--", 4.0)).child(ui::status(i18n::t("not_available"))))
                    .child(ui::note(i18n::t("sound_missing")))
                    .child(ui::error(e))
                    .into_any_element()]
            }
            Load::Ready(s) => s.clone(),
        };
        let vol = s.volume.min(100);
        let cells = (0..20u32).map(|i| {
            let level = (i + 1) * 5;
            let lit = vol >= level;
            div()
                .id(SharedString::from(format!("vol-{i}")))
                .w(px(18.0))
                .h(px(34.0))
                .rounded(px(4.0))
                .cursor_pointer()
                .bg(if lit && !s.muted { style::text() } else if lit { style::faint() } else { style::key() })
                .border_1()
                .border_color(if lit { style::bg() } else { style::cap() })
                .hover(|st| st.border_color(style::edge_lit()))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.set_volume(level, cx);
                    cx.notify();
                }))
        });
        let module = ui::module()
            .child(head)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(18.0))
                    .child(ui::dots(&format!("{vol}%"), 5.0))
                    .when(s.muted, |d| d.child(div().flex().items_center().gap(px(8.0)).child(ui::dot(true)).child(ui::error(i18n::t("muted"))))),
            )
            .child(div().flex().gap(px(4.0)).children(cells))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(ui::key("vol-down", "−", false).w(px(44.0)).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.set_volume(vol.saturating_sub(5) / 5 * 5, cx);
                        cx.notify();
                    })))
                    .child(ui::key("vol-up", "+", false).w(px(44.0)).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.set_volume(((vol + 5) / 5 * 5).min(100), cx);
                        cx.notify();
                    })))
                    .child(ui::key("mute", if s.muted { i18n::t("unmute") } else { i18n::t("mute") }, s.muted).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.toggle_mute(cx);
                        cx.notify();
                    })))
                    .child(div().flex_1())
                    .child(ui::status(s.backend)),
            )
            .when_some(ui::message(&self.sound_msg), |d, m| d.child(m));
        vec![module.into_any_element()]
    }

    // ---------------------------------------------------------------------------------------- 04

    fn network(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let net = match &self.net {
            Load::Loading => return vec![loading()],
            Load::Failed(e) => {
                return vec![ui::module()
                    .child(ui::module_head(1, i18n::t("connection")))
                    .child(div().flex().items_center().gap(px(12.0)).child(ui::dot(false)).child(ui::status(i18n::t("not_available"))))
                    .child(ui::note(i18n::t("nmcli_missing")))
                    .child(ui::error(e))
                    .into_any_element()]
            }
            Load::Ready(n) => n.clone(),
        };
        let scanning = self.net_scanning;
        let conn = ui::module()
            .child(ui::module_head(1, i18n::t("connection")).child(if scanning {
                ui::key_off("net-refresh", i18n::t("loading"))
            } else {
                ui::key("net-refresh", i18n::t("refresh"), false).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.load_network(false, cx);
                    cx.notify();
                }))
            }))
            .children(net.devices.iter().map(|d| {
                let up = d.state.starts_with("connected");
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .py(px(8.0))
                    .border_t_1()
                    .border_color(style::edge())
                    .child(ui::dot(up))
                    .child(div().w(px(90.0)).child(ui::label(&d.device)))
                    .child(div().w(px(90.0)).child(ui::label(&d.kind).text_color(style::faint())))
                    .child(ui::mono(if d.connection.is_empty() { i18n::t("no_connection").to_string() } else { d.connection.clone() }).flex_1().min_w_0().truncate())
                    .child(ui::label(&d.state).text_color(if up { style::text() } else { style::faint() }))
            }))
            .when(net.devices.is_empty(), |d| d.child(ui::status(i18n::t("no_connection"))));

        let sel = self.wifi_sel.clone();
        let mut wifi = ui::module().child(ui::module_head(2, i18n::t("wifi")).child(if scanning || !net.has_wifi_device {
            ui::key_off("wifi-rescan", i18n::t("rescan"))
        } else {
            ui::key("wifi-rescan", i18n::t("rescan"), false).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.load_network(true, cx);
                cx.notify();
            }))
        }));
        if !net.has_wifi_device {
            wifi = wifi.child(ui::status(i18n::t("no_wifi_device")));
        } else if net.wifi.is_empty() {
            wifi = wifi.child(ui::status(i18n::t("no_wifi")));
        }
        for (i, w) in net.wifi.iter().enumerate() {
            let open = w.security.trim().is_empty() || w.security == "--";
            let is_sel = sel.as_deref() == Some(w.ssid.as_str());
            let ssid = w.ssid.clone();
            let row = div()
                .id(SharedString::from(format!("wifi-{i}")))
                .flex()
                .items_center()
                .gap(px(12.0))
                .px(px(10.0))
                .py(px(8.0))
                .rounded(px(10.0))
                .cursor_pointer()
                .when(is_sel, |d| d.bg(style::key()))
                .hover(|s| s.bg(style::tile_hover()))
                .child(ui::dot(w.in_use))
                .child(ui::mono(w.ssid.clone()).flex_1().min_w_0().truncate())
                .child(ui::label(if open { i18n::t("open_network").to_string() } else { w.security.clone() }).text_color(style::faint()))
                .child(signal_bars(w.signal))
                .child(div().w(px(28.0)).child(ui::label(format!("{}", w.signal))))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    if this.wifi_sel.as_deref() == Some(ssid.as_str()) {
                        this.select_wifi(None);
                    } else {
                        this.select_wifi(Some(ssid.clone()));
                        if open {
                            this.field = None;
                        }
                    }
                    cx.notify();
                }));
            wifi = wifi.child(row);
            if is_sel && !w.in_use {
                wifi = wifi.child(self.connect_box(open, cx));
            }
        }
        wifi = wifi.when_some(ui::message(&self.net_msg), |d, m| d.child(m));
        vec![conn.into_any_element(), wifi.into_any_element()]
    }

    fn connect_box(&self, open: bool, cx: &mut Context<Self>) -> Div {
        let busy = self.net_busy;
        let editing = self.field == Some(Field::Password);
        let field = (!open).then(|| {
            div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(ui::label(i18n::t("password")))
                .child(
                    text_box("pw-field", "•".repeat(self.password.chars().count()), editing).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.field = Some(Field::Password);
                        cx.notify();
                    })),
                )
                .child(ui::label(i18n::t("password_hint")).text_color(style::faint()))
        });
        div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .ml(px(28.0))
            .p(px(12.0))
            .rounded(px(12.0))
            .border_1()
            .border_color(style::edge())
            .children(field)
            .child(
                div()
                    .flex()
                    .gap(px(8.0))
                    .child(if busy || (!open && self.password.is_empty()) {
                        ui::key_off("wifi-connect", if busy { i18n::t("connecting") } else { i18n::t("connect") })
                    } else {
                        ui::key("wifi-connect", i18n::t("connect"), false).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.connect_wifi(cx);
                            cx.notify();
                        }))
                    })
                    .child(ui::key("wifi-cancel", i18n::t("cancel"), false).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.select_wifi(None);
                        cx.notify();
                    }))),
            )
    }

    // ---------------------------------------------------------------------------------------- 05

    fn agent_section(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let cfg = match &self.agent {
            Load::Loading => return vec![loading()],
            Load::Failed(e) => return vec![failed(1, i18n::t("harness"), e)],
            Load::Ready(c) => c.clone(),
        };
        let editing = self.field == Some(Field::AgentCmd);
        let dirty = self.cmd_edit.trim() != cfg.cmd && !self.cmd_edit.trim().is_empty();
        let harness = ui::module()
            .child(ui::module_head(1, i18n::t("harness")))
            .child(text_box("agent-cmd", self.cmd_edit.clone(), editing).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.field = Some(Field::AgentCmd);
                cx.notify();
            })))
            .child(ui::label(i18n::t("harness_hint")).text_color(style::faint()))
            .child(
                div()
                    .flex()
                    .gap(px(8.0))
                    .child(if dirty {
                        ui::key("agent-save", i18n::t("save"), false).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.save_agent_cmd(cx);
                            cx.notify();
                        }))
                    } else {
                        ui::key_off("agent-save", i18n::t("save"))
                    })
                    .child(ui::key("agent-default", format!("{} · {}", i18n::t("default"), sys::DEFAULT_AGENT_CMD), false).on_click(cx.listener(
                        |this, _: &ClickEvent, _, cx| {
                            this.cmd_edit = sys::DEFAULT_AGENT_CMD.to_string();
                            this.save_agent_cmd(cx);
                            cx.notify();
                        },
                    ))),
            )
            .when(std::env::var("OS_AGENT_CMD").is_ok(), |d| d.child(ui::error(i18n::t("env_agent_override"))));

        let hb = cfg.heartbeat_secs;
        let mut opts: Vec<u64> = HEARTBEATS.to_vec();
        if !opts.contains(&hb) {
            opts.push(hb);
            opts.sort();
        }
        let heartbeat = ui::module()
            .child(ui::module_head(2, i18n::t("heartbeat")).child(div().flex().items_end().gap(px(8.0)).child(ui::dots(&format!("{}", hb / 60), 3.0)).child(ui::label(i18n::t("min")))))
            .child(ui::label(i18n::t("heartbeat_hint")).text_color(style::faint()))
            .child(div().flex().child(ui::segmented().children(opts.into_iter().map(|secs| {
                ui::segment(SharedString::from(format!("hb-{secs}")), format!("{} {}", secs / 60, i18n::t("min")), secs == hb).on_click(cx.listener(
                    move |this, _: &ClickEvent, _, cx| {
                        this.set_heartbeat(secs, cx);
                        cx.notify();
                    },
                ))
            }))));

        let note = ui::module().child(ui::module_head(3, i18n::t("sec_agent"))).child(ui::note(i18n::t("agent_note"))).when_some(ui::message(&self.agent_msg), |d, m| d.child(m));
        vec![harness.into_any_element(), heartbeat.into_any_element(), note.into_any_element()]
    }

    // ---------------------------------------------------------------------------------------- 06

    fn data_section(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let days = self.attic_days;
        let retention = ui::module()
            .child(ui::module_head(1, i18n::t("attic_days")))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(16.0))
                    .child(ui::key("days-down", "−", false).w(px(44.0)).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.set_attic_days(days.saturating_sub(1), cx);
                        cx.notify();
                    })))
                    .child(div().w(px(80.0)).flex().justify_center().child(ui::dots(&format!("{days:02}"), 5.0)))
                    .child(ui::key("days-up", "+", false).w(px(44.0)).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.set_attic_days(days + 1, cx);
                        cx.notify();
                    })))
                    .child(ui::label(i18n::t("days")))
                    .child(div().flex_1())
                    .child(ui::label("1–30").text_color(style::faint())),
            )
            .child(ui::note(i18n::t("attic_note")))
            .when(std::env::var("OS_ATTIC_DAYS").is_ok(), |d| d.child(ui::error(i18n::t("env_attic_override"))))
            .when_some(ui::message(&self.data_msg), |d, m| d.child(m));

        let refresh = ui::key("data-refresh", i18n::t("refresh"), false).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
            this.data_msg = None;
            this.load_data(cx);
            cx.notify();
        }));
        let (attic, artifacts) = match &self.data {
            Load::Ready((a, b)) => (Some(a.clone()), Some(b.clone())),
            _ => (None, None),
        };
        let attic_m = ui::module()
            .child(ui::module_head(2, &format!("{} · ~/attic", i18n::t("attic"))).child(refresh))
            .child(match &attic {
                None => ui::status(i18n::t("loading")).into_any_element(),
                Some(a) => div()
                    .flex()
                    .items_start()
                    .gap(px(32.0))
                    .child(value_block(i18n::t("entries"), ui::dots(&format!("{}", a.entries), 4.0), String::new()))
                    .child(value_block(i18n::t("size"), ui::mono(sys::fmt_bytes(a.bytes)).text_size(px(style::size::LEAD)).into_any_element(), String::new()))
                    .into_any_element(),
            })
            .child(div().flex().child(ui::key("open-attic", i18n::t("open_attic"), false).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.open_attic(cx);
                cx.notify();
            }))));

        let art_m = ui::module().child(ui::module_head(3, &format!("{} · ~/artifacts", i18n::t("artifacts")))).child(match &artifacts {
            None => ui::status(i18n::t("loading")).into_any_element(),
            Some(a) if !a.exists => ui::status(i18n::t("folder_missing")).into_any_element(),
            Some(a) => div()
                .flex()
                .items_start()
                .gap(px(32.0))
                .child(value_block(i18n::t("files"), ui::dots(&format!("{}", a.files), 4.0), String::new()))
                .child(value_block(i18n::t("size"), ui::mono(sys::fmt_bytes(a.bytes)).text_size(px(style::size::LEAD)).into_any_element(), String::new()))
                .into_any_element(),
        });
        vec![retention.into_any_element(), attic_m.into_any_element(), art_m.into_any_element()]
    }

    // ---------------------------------------------------------------------------------------- 07

    fn about_section(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let id = ui::module()
            .child(ui::module_head(1, i18n::t("system")))
            .child(div().font_family(style::mono()).text_size(px(style::size::TITLE)).text_color(style::text()).child("LLM-FIRST OS"));
        let a = match &self.about {
            Load::Ready(a) => a.clone(),
            _ => return vec![id.into_any_element(), loading()],
        };
        let unknown = || i18n::t("unknown").to_string();
        let or_unknown = |s: &str| if s.is_empty() { unknown() } else { s.to_string() };
        let used_kb = a.mem_total_kb.saturating_sub(a.mem_avail_kb);
        let mem = if a.mem_total_kb > 0 {
            format!("{} / {} · {}", sys::fmt_bytes(used_kb * 1024), sys::fmt_bytes(a.mem_total_kb * 1024), i18n::tf("mem_fmt", format!("{}%", used_kb * 100 / a.mem_total_kb)))
        } else {
            unknown()
        };
        let gpu = if a.gpu.is_empty() {
            unknown()
        } else if a.software_render {
            format!("{} · {}", a.gpu, i18n::t("software_render"))
        } else {
            a.gpu.clone()
        };
        let sysm = ui::module()
            .child(
                ui::module_head(2, i18n::t("sec_about")).child(ui::key("about-refresh", i18n::t("refresh"), false).on_click(cx.listener(
                    |this, _: &ClickEvent, _, cx| {
                        this.load_about(cx);
                        cx.notify();
                    },
                ))),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(ui::kv(i18n::t("hostname"), or_unknown(&a.hostname)))
                    .child(ui::kv(i18n::t("kernel"), or_unknown(&a.kernel)))
                    .child(ui::kv(i18n::t("uptime"), sys::fmt_uptime(a.uptime_secs)))
                    .child(ui::kv(i18n::t("cpu"), format!("{} · {}", or_unknown(&a.cpu), i18n::tf("cores", a.cores).upper())))
                    .child(ui::kv(i18n::t("memory"), mem))
                    .child(ui::kv(i18n::t("gpu"), gpu)),
            );
        vec![id.into_any_element(), sysm.into_any_element()]
    }
}

// ------------------------------------------------------------------------------------------------

fn loading() -> AnyElement {
    ui::module().child(ui::status(i18n::t("loading"))).into_any_element()
}

fn failed(n: usize, title: &str, e: &str) -> AnyElement {
    ui::module()
        .child(ui::module_head(n, title))
        .child(div().flex().items_center().gap(px(12.0)).child(ui::dot(false)).child(ui::status(i18n::t("not_available"))))
        .child(ui::error(e))
        .into_any_element()
}

/// Label above a control.
fn row(label: &str, control: Div) -> Div {
    div().flex().flex_col().gap(px(8.0)).child(ui::label(label)).child(div().flex().child(control))
}

/// Label, big value, small caption.
fn value_block(label: &str, value: AnyElement, caption: String) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(ui::label(label).text_color(style::faint()))
        .child(value)
        .when(!caption.is_empty(), |d| d.child(ui::label(caption)))
}

/// Four signal bars (dot style), lit by strength.
fn signal_bars(signal: u32) -> Div {
    let lit = match signal {
        0..=24 => 1,
        25..=49 => 2,
        50..=74 => 3,
        _ => 4,
    };
    div().flex().items_end().gap(px(2.0)).children((0..4).map(move |i| {
        div().w(px(3.0)).h(px(4.0 + i as f32 * 3.0)).rounded(px(1.0)).bg(if i < lit { style::text() } else { style::dot_off_tile() })
    }))
}

/// Single-line text box; the red caret is the "you are typing here" signal (no blinking).
fn text_box(id: &'static str, text: String, editing: bool) -> gpui::Stateful<Div> {
    div()
        .id(id)
        .h(px(38.0))
        .px(px(12.0))
        .flex()
        .items_center()
        .rounded(px(10.0))
        .bg(style::bg())
        .border_1()
        .border_color(if editing { style::edge_lit() } else { style::edge() })
        .cursor_text()
        .font_family(style::mono())
        .text_size(px(13.0))
        .text_color(style::text())
        .hover(|s| s.border_color(style::edge_lit()))
        .child(div().min_w_0().overflow_hidden().whitespace_nowrap().child(text))
        .when(editing, |d| d.child(div().ml(px(1.0)).w(px(2.0)).h(px(16.0)).bg(style::red())))
}
