//! The bar's dropdown contents. Each is a column of fixed-height rows, so its size is known before it
//! is drawn (the panel's rect springs toward it).
use super::ui::{button_row, dim, glyph, key, label, line, rule, segments, t, tf, tokens, value};
use super::{net, power, sound, weather, Status};
use crate::i18n::Sentence;
use crate::topbar::{agent_word, short, signal_level, sky_glyph, Bar, Module, Snap, PAD};
use crate::{dotmatrix, style};
use gpui::{canvas, div, fill, point, prelude::*, px, relative, size, AnyElement, Bounds, Context, MouseButton, MouseDownEvent};
use os_ui::icons::{icon, Icon};
use std::time::Duration;

pub(super) const HEAD: f32 = 32.0;
pub(super) const ROW: f32 = 34.0;
pub(super) const LABEL_H: f32 = 26.0;
pub(super) const SEP: f32 = 9.0;
pub(super) const KEYS: f32 = 44.0;
const BIG: f32 = 62.0;
/// Networks listed at most.
const MAX_APS: usize = 7;
const MAX_SINKS: usize = 5;
/// Models shown at once in the agent dropdown (the list scrolls), and their row height.
const MAX_MODELS: usize = 8;
const MODEL_ROW: f32 = 28.0;

pub(super) struct Rows {
    items: Vec<AnyElement>,
    h: f32,
}

impl Rows {
    pub(super) fn new() -> Self {
        Rows { items: Vec::new(), h: 2.0 * PAD }
    }

    pub(super) fn add(&mut self, h: f32, el: impl IntoElement) {
        self.items.push(div().flex_none().w_full().h(px(h)).child(el).into_any_element());
        self.h += h;
    }
}

pub(super) fn nothing() -> AnyElement {
    div().into_any_element()
}

impl Bar {
    /// The rows of a module's panel with its width and height; None when the module has nothing to show.
    pub(crate) fn panel_content(&mut self, m: Module, shell: &Snap, st: &Status, cx: &mut Context<Self>) -> Option<(Vec<AnyElement>, f32, f32)> {
        let (rows, w) = match m {
            Module::Net => (self.net_panel(st.net.as_ref()?, cx), 340.0),
            Module::Sound => (self.sound_panel(st.sound.as_ref()?, cx), 320.0),
            Module::Battery => (self.battery_panel(st.power.as_ref()?, cx), 280.0),
            Module::Weather => (weather_panel(st.weather.as_ref()?), 320.0),
            Module::Agent if self.agent_ledger => (self.ledger_panel(shell, cx), super::ledger::PANEL_W),
            Module::Agent => (self.agent_panel(shell, cx), 320.0),
            Module::Bell => (self.bell_panel(&shell.bell, cx), super::bell::PANEL_W),
            Module::Power => (self.power_panel(cx), 260.0),
            Module::Calendar => (self.calendar_panel(&st.calendar, cx), super::calendar::PANEL_W),
            Module::Media => (self.media_panel(st.media.as_ref()?, st.sound.as_ref(), cx), super::media::PANEL_W),
            Module::Peek(ws) => (self.peek_panel(ws, shell, cx)?, super::wstabs::PEEK_W),
            Module::History(ws) => (self.history_panel(ws, shell, cx)?, super::history::PANEL_W),
            Module::Shelf => (self.shelf_panel(shell, cx), super::cartridge::SHELF_W),
            Module::Bluetooth => (self.bt_panel(st.bt.as_ref()?, cx), 300.0),
            Module::Meter => (self.meter_panel(st.meter.as_ref(), cx), 300.0),
            Module::Layout => (self.layout_panel(st.signals.layout.as_ref()?, cx), 300.0),
            Module::Privacy => (self.privacy_panel(st, shell.recording.is_some(), cx)?, 300.0),
            Module::Capture => (self.capture_panel(cx), 240.0),
            Module::Updates => (self.updates_panel(shell.update.as_ref()?, cx), 320.0),
            Module::WsMenu(ws) => self.ws_menu_panel(ws, cx),
        };
        Some((rows.items, w, rows.h))
    }

    /// The workspace menu (wsmenu.rs): the shell's menu rows, edge to edge in the dropdown (they have
    /// their own padding). Once the shell's menu is gone (a row ran) the dropdown tucks away empty at its
    /// last size.
    fn ws_menu_panel(&mut self, ws: i64, cx: &mut Context<Self>) -> (Rows, f32) {
        let mut r = Rows::new();
        let Some((rows, w, h, moving)) = self.shell.update(cx, |s, cx| s.bar_menu_rows(ws, cx)) else {
            r.add((self.menu_h - 2.0 * PAD).max(0.0), nothing());
            return (r, crate::menu::MENU_W);
        };
        self.menu_moving |= moving;
        self.menu_h = h;
        r.add(h - 2.0 * PAD, div().ml(px(-PAD)).mt(px(-PAD)).child(rows));
        (r, w)
    }

    fn net_panel(&mut self, n: &net::Net, cx: &mut Context<Self>) -> Rows {
        let mut r = Rows::new();
        let radio = n.has_wifi.then(|| {
            let on = n.radio_on;
            key("net-radio", if on { t("wifi_on_key") } else { t("wifi_off_key") }, on)
                .on_mouse_down(MouseButton::Left, cx.listener(move |bar, _, _, cx| {
                    net::set_radio(&bar.hub, !on);
                    cx.notify();
                }))
                .into_any_element()
        });
        r.add(HEAD, line(label(t("network"), style::muted()), radio.unwrap_or_else(nothing)));
        let (name, detail, icon) = match &n.link {
            net::Link::Wifi { ssid, signal } => {
                let (lit, shape) = super::ui::bars(signal_level(*signal));
                (ssid.clone(), format!("{signal}%"), glyph(lit, shape, style::text(), dim()).into_any_element())
            }
            net::Link::Wired(name) => (name.clone(), t("wired").to_string(), glyph(super::ui::ETHERNET, super::ui::ETHERNET, style::text(), dim()).into_any_element()),
            net::Link::None => {
                let (_, shape) = super::ui::bars(0);
                (t("not_connected").to_string(), String::new(), glyph([0; 7], shape, style::text(), dim()).into_any_element())
            }
        };
        r.add(
            ROW,
            line(div().flex().items_center().gap(px(10.0)).child(icon).child(value(name, style::text())), value(detail, style::muted())),
        );
        if let Some(e) = &n.error {
            r.add(ROW, line(value(short(e, 52), style::red()), nothing())); // red: NEEDS-YOU (the action failed)
        }
        if n.has_wifi && n.radio_on {
            r.add(SEP, rule());
            let right = if n.scanning {
                value(t("scanning"), style::muted()).into_any_element()
            } else {
                key("net-scan", t("rescan"), false)
                    .on_mouse_down(MouseButton::Left, cx.listener(|bar, _, _, cx| {
                        net::scan(&bar.hub);
                        cx.notify();
                    }))
                    .into_any_element()
            };
            r.add(LABEL_H, line(label(t("networks"), style::muted()), right));
            if n.aps.is_empty() && !n.scanning {
                r.add(ROW, line(value(t("none_found"), style::faint()), nothing()));
            }
            for (i, ap) in n.aps.iter().take(MAX_APS).enumerate() {
                let status = if n.connecting.as_deref() == Some(ap.ssid.as_str()) {
                    t("connecting")
                } else if ap.in_use {
                    t("connected")
                } else if ap.saved {
                    t("saved")
                } else if !ap.secure() {
                    t("open_net")
                } else {
                    ""
                };
                let (lit, shape) = super::ui::bars(signal_level(ap.signal));
                let pick = ap.clone();
                r.add(
                    ROW,
                    button_row(format!("ap-{i}"))
                        .child(line(
                            value(ap.ssid.clone(), style::text()),
                            div().flex().items_center().gap(px(10.0)).child(label(status, style::muted())).child(glyph(lit, shape, style::text(), dim())),
                        ))
                        .on_mouse_down(MouseButton::Left, cx.listener(move |bar, _, _, cx| bar.pick_ap(&pick, cx))),
                );
                if self.password_for.as_deref() == Some(ap.ssid.as_str()) {
                    r.add(KEYS, self.password_row(cx));
                }
            }
        } else if n.has_wifi {
            r.add(ROW, line(value(t("wifi_off"), style::muted()), nothing()));
        } else {
            r.add(ROW, line(value(t("no_adapter"), style::muted()), nothing()));
        }
        r.add(SEP, rule());
        r.add(ROW, settings_row("net-settings", t("net_settings"), "os-settings network", cx));
        r
    }

    fn pick_ap(&mut self, ap: &net::Ap, cx: &mut Context<Self>) {
        let busy = self.hub.read().net.as_ref().map_or(true, |n| n.connecting.is_some());
        if ap.in_use || busy {
            return;
        }
        if ap.saved || !ap.secure() {
            self.password_for = None;
            net::connect(&self.hub, ap.ssid.clone(), ap.saved, String::new());
        } else {
            self.password_for = Some(ap.ssid.clone());
            self.focus_password = true;
        }
        cx.notify();
    }

    /// The password field under a secured network, with its CONNECT key.
    fn password_row(&self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .size_full()
            .px(px(10.0))
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h(px(32.0))
                    .px(px(10.0))
                    .rounded(px(8.0))
                    .bg(style::keycap().fill)
                    .border_1()
                    .border_color(style::edge_lit())
                    .flex()
                    .items_center()
                    .overflow_hidden()
                    .child(self.password.clone()),
            )
            .child(key("pw-connect", t("connect"), false).on_mouse_down(
                MouseButton::Left,
                cx.listener(|bar, _, window, cx| {
                    let text = bar.password.read(cx).text().to_string();
                    if let Some(ssid) = bar.password_for.take() {
                        net::connect(&bar.hub, ssid, false, text);
                    }
                    bar.password.update(cx, |i, cx| i.clear(window, cx));
                    cx.notify();
                }),
            ))
            .into_any_element()
    }

    fn sound_panel(&mut self, s: &sound::Sound, cx: &mut Context<Self>) -> Rows {
        let mut r = Rows::new();
        r.add(
            HEAD,
            line(
                label(t("sound"), style::muted()),
                key("snd-mute", if s.muted { t("muted") } else { t("mute") }, s.muted).on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|bar, _, _, cx| {
                        sound::toggle_mute(&bar.hub);
                        cx.notify();
                    }),
                ),
            ),
        );
        let frac = (s.volume.min(100) as f32 / 100.0).clamp(0.0, 1.0);
        let ink = if s.muted { style::faint() } else { style::text() };
        let track_cell = self.track.clone();
        let track = div()
            .id("vol-track")
            .relative()
            .flex_1()
            .h(px(24.0))
            .cursor_pointer()
            .child(div().absolute().left_0().right_0().top(px(11.0)).h(px(2.0)).rounded(px(1.0)).bg(style::segment_future()))
            .child(
                div()
                    .absolute()
                    .left_0()
                    .top(px(11.0))
                    .h(px(2.0))
                    .w(relative(frac))
                    .bg(ink)
                    .child(div().absolute().right(px(-6.0)).top(px(-5.0)).size(px(12.0)).rounded_full().bg(ink)),
            )
            .child(canvas(move |b, _, _| track_cell.set(Some(b)), |_, _, _, _| {}).absolute().top_0().left_0().size_full())
            .on_mouse_down(MouseButton::Left, cx.listener(|bar, e: &MouseDownEvent, _, cx| bar.start_drag(e.position.x, cx)));
        r.add(
            KEYS,
            div()
                .size_full()
                .px(px(10.0))
                .flex()
                .items_center()
                .gap(px(16.0))
                .child(track)
                .child(div().w(px(40.0)).flex().justify_end().child(value(format!("{}%", s.volume), style::text()))),
        );
        r.add(SEP, rule());
        r.add(LABEL_H, line(label(t("output"), style::muted()), nothing()));
        for (i, sink) in s.sinks.iter().take(MAX_SINKS).enumerate() {
            let current = sink.name == s.default;
            let name = sink.name.clone();
            r.add(
                ROW,
                button_row(format!("sink-{i}"))
                    .child(line(
                        value(sink.label.clone(), if current { style::text() } else { style::muted() }),
                        div().size(px(6.0)).rounded_full().bg(if current { style::text() } else { style::segment_future() }),
                    ))
                    .on_mouse_down(MouseButton::Left, cx.listener(move |bar, _, _, cx| {
                        sound::set_default(&bar.hub, name.clone());
                        cx.notify();
                    })),
            );
        }
        if let Some(muted) = s.mic_muted {
            r.add(SEP, rule());
            r.add(
                ROW,
                line(
                    value(t("microphone"), style::text()),
                    key("mic-mute", if muted { t("muted") } else { t("on") }, muted).on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|bar, _, _, cx| {
                            sound::toggle_mic(&bar.hub);
                            cx.notify();
                        }),
                    ),
                ),
            );
        }
        r.add(SEP, rule());
        r.add(ROW, settings_row("snd-settings", t("sound_settings"), "os-settings sound", cx));
        r
    }

    fn battery_panel(&mut self, p: &power::Power, cx: &mut Context<Self>) -> Rows {
        let mut r = Rows::new();
        let status = if p.charging {
            t("charging")
        } else if p.ac {
            t("plugged")
        } else {
            t("on_battery")
        };
        r.add(HEAD, line(label(t("battery"), style::muted()), label(status, style::muted())));
        let ink = if p.critical() { style::red() } else { style::text() }; // red: NEEDS-YOU (battery almost empty)
        r.add(
            BIG,
            div().size_full().px(px(10.0)).flex().items_center().child(dotmatrix::dot_text(&format!("{}%", p.percent), 4.0, ink, style::dot_off_glass())),
        );
        let lit = ((p.percent as f32 / 5.0).ceil() as usize).min(20);
        r.add(20.0, div().size_full().px(px(10.0)).flex().items_center().child(segments(20, lit, ink)));
        if let Some(m) = p.minutes {
            let text = if p.charging { tf("full_in", super::ui::duration(m)) } else { tf("left", super::ui::duration(m)) };
            r.add(ROW, line(value(text, style::text()), nothing()));
        }
        if !p.profiles.is_empty() {
            r.add(SEP, rule());
            r.add(LABEL_H, line(label(t("power_mode"), style::muted()), nothing()));
            let keys = p.profiles.iter().enumerate().map(|(i, name)| {
                let active = p.profile.as_deref() == Some(name.as_str());
                let shown = match t(name) {
                    "?" => name.sentence(),
                    s => s.to_string(),
                };
                let pick = name.clone();
                key(format!("profile-{i}"), shown, active)
                    .on_mouse_down(MouseButton::Left, cx.listener(move |bar, _, _, cx| {
                        power::set_profile(&bar.hub, pick.clone());
                        cx.notify();
                    }))
                    .into_any_element()
            });
            r.add(KEYS, div().size_full().px(px(10.0)).flex().items_center().gap(px(6.0)).children(keys));
        }
        r
    }

    fn agent_panel(&mut self, shell: &Snap, cx: &mut Context<Self>) -> Rows {
        let mut r = Rows::new();
        let (word, color) = agent_word(shell);
        r.add(HEAD, line(self.agent_tabs(cx), label(word, color)));
        if let Some(off) = &shell.offline {
            r.add(ROW, self.offline_row(off, cx));
            for row in Self::tried_rows(off) {
                r.add(ROW, row);
            }
        }
        r.add(ROW, line(value(t("harness"), style::muted()), value(shell.harness.sentence(), style::text())));
        if let Some(effort) = &shell.effort {
            let keys = effort.options.iter().map(|(v, name)| {
                let (shell_entity, v) = (self.shell.clone(), v.clone());
                key(format!("ag-effort-{v}"), name.sentence(), *v == effort.current).on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |_, _, _, cx| {
                        cx.stop_propagation();
                        shell_entity.update(cx, |shell, cx| {
                            shell.set_config("effort", &v, true);
                            cx.notify();
                        });
                    }),
                )
            });
            r.add(LABEL_H, line(label(t("effort"), style::muted()), nothing()));
            r.add(KEYS - 10.0, div().size_full().px(px(10.0)).flex().items_center().gap(px(6.0)).children(keys));
        }
        match &shell.models {
            // The model row opens the list of the harness's models in place.
            Some(models) => {
                let open = self.model_pick;
                let row = button_row("ag-model")
                    .child(line(value(t("model"), style::muted()), value(format!("{} {}", short(&shell.model, 28), if open { "▴" } else { "▾" }), style::text())))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|bar, _, _, cx| {
                            cx.stop_propagation();
                            bar.model_pick = !bar.model_pick;
                            cx.notify();
                        }),
                    );
                r.add(ROW, row);
                if open {
                    let items = models.options.iter().map(|(v, name)| {
                        let (shell_entity, v2) = (self.shell.clone(), v.clone());
                        let current = *v == models.current;
                        button_row(format!("ag-m-{v}"))
                            .flex_none()
                            .h(px(MODEL_ROW))
                            .child(line(value(short(name, 40), if current { style::text() } else { style::muted() }), if current { value("●", style::text()) } else { value("", style::muted()) }))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |bar, _, _, cx| {
                                    cx.stop_propagation();
                                    bar.model_pick = false;
                                    shell_entity.update(cx, |shell, cx| {
                                        shell.set_config("model", &v2, true);
                                        cx.notify();
                                    });
                                    cx.notify();
                                }),
                            )
                    });
                    let h = (models.options.len().min(MAX_MODELS) as f32) * MODEL_ROW;
                    r.add(h, div().id("ag-models").size_full().flex().flex_col().overflow_y_scroll().children(items));
                }
            }
            None if !shell.model.is_empty() => r.add(ROW, line(value(t("model"), style::muted()), value(short(&shell.model, 30), style::text()))),
            None => {}
        }
        let u = &shell.usage;
        if u.size > 0 {
            r.add(ROW, line(value(t("context"), style::muted()), value(format!("{} / {}", tokens(u.used), tokens(u.size)), style::text())));
            let lit = ((u.used as f32 / u.size as f32 * 24.0).ceil() as usize).min(24);
            r.add(18.0, div().size_full().px(px(10.0)).flex().items_center().child(segments(24, lit, style::text())));
        }
        if let Some((amount, currency)) = &u.cost {
            let money = if currency == "USD" { format!("${amount:.2}") } else { format!("{amount:.2} {currency}") };
            r.add(ROW, line(value(t("cost"), style::muted()), value(money, style::text())));
        }
        if let Some((input, output)) = u.turn {
            r.add(ROW, line(value(t("last_turn"), style::muted()), value(format!("↑{} ↓{}", tokens(input), tokens(output)), style::text())));
        }
        if u.is_empty() {
            r.add(ROW, line(value(t("no_usage"), style::faint()), nothing()));
        }
        r.add(SEP, rule());
        let shell_entity = self.shell.clone();
        let new_session = div()
            .id("ag-new")
            .px(px(10.0))
            .py(px(5.0))
            .rounded(px(style::RADIUS_KEY_SMALL + 3.0))
            .bg(style::key())
            .border_1()
            .border_color(style::edge())
            .cursor_pointer()
            .hover(|s| s.bg(style::key_hover()).text_color(style::red())) // red: DESTRUCTIVE (drops the conversation)
            .font_family(style::mono())
            .text_size(px(10.0))
            .text_color(style::text())
            .child(t("new_session"))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |bar, _, _, cx| {
                    shell_entity.update(cx, |shell, cx| {
                        shell.command_or_prompt("/new".into());
                        cx.notify();
                    });
                    bar.close(cx);
                }),
            );
        let agents = key("ag-open", format!("{} →", t("open_agents")), false)
            .on_mouse_down(MouseButton::Left, cx.listener(|bar, _, _, cx| bar.launch("os-agents", cx)));
        r.add(KEYS, div().size_full().px(px(10.0)).flex().items_center().gap(px(8.0)).child(new_session).child(agents));
        r
    }
}

/// The power menu's rows: the `os-ctl power` action, its icon, and whether it ends the session (those
/// run on a second press).
pub(crate) const POWER_ROWS: [(&str, Icon, bool); 5] = [
    ("lock", Icon::Lock, false),
    ("suspend", Icon::Moon, false),
    ("logout", Icon::LogOut, true),
    ("reboot", Icon::RotateCw, true),
    ("poweroff", Icon::Power, true),
];

/// A destructive row stays armed this long after its first press.
const ARMED: Duration = Duration::from_secs(4);

impl Bar {
    /// Lock, suspend, then (after a rule) log out, restart and shut down. A destructive row's first
    /// press arms it in place (red, PRESS AGAIN); the second runs it.
    fn power_panel(&mut self, cx: &mut Context<Self>) -> Rows {
        let mut r = Rows::new();
        r.add(HEAD, line(label(t("power"), style::muted()), self.caffeine_key(cx)));
        for (i, (action, glyph, _)) in POWER_ROWS.into_iter().enumerate() {
            if i == 2 {
                r.add(SEP, rule());
            }
            let armed = self.power_armed == Some(i);
            let picked = self.power_sel == Some(i);
            let ink = if armed { style::red() } else { style::text() }; // red: DESTRUCTIVE (the next press ends the session)
            let hint = if armed {
                value(t("power_again"), style::red()) // red: DESTRUCTIVE
            } else if action == "lock" {
                value("SUPER L", style::faint())
            } else {
                value("", style::faint())
            };
            let row = button_row(format!("power-{action}"))
                .relative()
                .when(picked, |d| d.bg(style::key_hover()))
                .child(line(
                    div().flex().items_center().gap(px(10.0)).child(icon(glyph, 14.0, ink)).child(value(t(&format!("power_{action}")), ink)),
                    hint,
                ))
                .on_mouse_down(MouseButton::Left, cx.listener(move |bar, _, _, cx| bar.press_power(i, cx)));
            r.add(ROW, row);
        }
        r
    }

    /// A power row pressed (click or Enter): runs it, or arms a destructive one first.
    pub(crate) fn press_power(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some((action, _, destructive)) = POWER_ROWS.get(i).copied() else { return };
        self.power_sel = Some(i);
        if destructive && self.power_armed != Some(i) {
            self.power_armed = Some(i);
            cx.spawn(async move |bar, cx| {
                cx.background_executor().timer(ARMED).await;
                let _ = bar.update(cx, |bar, cx| {
                    if bar.power_armed == Some(i) {
                        bar.power_armed = None;
                        cx.notify();
                    }
                });
            })
            .detach();
            cx.notify();
            return;
        }
        self.power_armed = None;
        self.launch(&format!("os-ctl power {action}"), cx);
    }
}

/// "NETWORK SETTINGS →": opens os-settings on that page.
pub(super) fn settings_row(id: &'static str, text: &'static str, cmd: &'static str, cx: &mut Context<Bar>) -> AnyElement {
    button_row(id)
        .child(line(value(text, style::text()), value("→", style::muted())))
        .on_mouse_down(MouseButton::Left, cx.listener(move |bar, _, _, cx| bar.launch(cmd, cx)))
        .into_any_element()
}

fn sky_word(code: u32) -> &'static str {
    use weather::Sky;
    t(match weather::sky(code) {
        Sky::Clear => "sky_clear",
        Sky::Partly => "sky_partly",
        Sky::Cloudy => "sky_cloudy",
        Sky::Fog => "sky_fog",
        Sky::Rain => "sky_rain",
        Sky::Snow => "sky_snow",
        Sky::Storm => "sky_storm",
    })
}

fn weather_panel(w: &weather::Weather) -> Rows {
    let mut r = Rows::new();
    let place = if w.place.is_empty() { t("weather").to_string() } else { w.place.sentence() };
    r.add(HEAD, line(label(place, style::muted()), label(tf("updated", &w.at), style::faint())));
    let icon = sky_glyph(w.code, w.day);
    r.add(
        BIG,
        div()
            .size_full()
            .px(px(10.0))
            .flex()
            .items_center()
            .justify_between()
            .child(dotmatrix::dot_text(&format!("{:.0}°", w.temp), 4.0, style::text(), style::dot_off_glass()))
            .child(div().flex().items_center().gap(px(10.0)).child(value(sky_word(w.code), style::text())).child(glyph(icon, icon, style::text(), dim()))),
    );
    if w.hours.is_empty() {
        return r;
    }
    let hi = w.hours.iter().map(|h| h.temp).fold(f32::MIN, f32::max);
    let lo = w.hours.iter().map(|h| h.temp).fold(f32::MAX, f32::min);
    let range = t("high_low").replacen("{}", &format!("{hi:.0}°"), 1).replacen("{}", &format!("{lo:.0}°"), 1);
    r.add(LABEL_H, line(label(t("next_hours"), style::muted()), label(range, style::muted())));
    let temps: Vec<f32> = w.hours.iter().map(|h| h.temp).collect();
    r.add(76.0, div().size_full().px(px(10.0)).py(px(6.0)).child(chart(temps, lo, hi).size_full()));
    let hours = w.hours.iter().enumerate().map(|(i, h)| {
        div().flex_1().flex().justify_center().child(label(if i % 3 == 0 { format!("{:02}", h.hour) } else { String::new() }, style::faint()))
    });
    r.add(18.0, div().size_full().px(px(10.0)).flex().children(hours));
    r
}

/// The hourly temperatures as dot-matrix columns: 8 cells each, lit up to the hour's level, the top cell
/// in full ink.
fn chart(temps: Vec<f32>, lo: f32, hi: f32) -> gpui::Canvas<()> {
    canvas(
        |_, _, _| {},
        move |b: Bounds<gpui::Pixels>, _, window, _| {
            const CELLS: usize = 8;
            let n = temps.len().max(1);
            let col_w = f32::from(b.size.width) / n as f32;
            let step = f32::from(b.size.height) / CELLS as f32;
            let dot = (step * 0.62).min(col_w * 0.5).min(6.0);
            for (i, t) in temps.iter().enumerate() {
                let level = if hi - lo < 0.5 { CELLS / 2 } else { 1 + ((t - lo) / (hi - lo) * (CELLS - 1) as f32).round() as usize };
                for c in 0..CELLS {
                    let color = if c + 1 == level {
                        style::text()
                    } else if c < level {
                        style::segment_past()
                    } else {
                        style::dot_off_glass()
                    };
                    let x = f32::from(b.origin.x) + col_w * (i as f32 + 0.5) - dot / 2.0;
                    let y = f32::from(b.origin.y) + f32::from(b.size.height) - step * (c as f32 + 0.5) - dot / 2.0;
                    window.paint_quad(fill(Bounds::new(point(px(x), px(y)), size(px(dot), px(dot))), color).corner_radii(px(dot / 2.0)));
                }
            }
        },
    )
}
