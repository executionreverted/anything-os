//! Sound: default output and input with their levels, a picker for the default device, per-device
//! volume and mute, and the applications that are playing or recording.
use super::{list_row, loading, missing};
use crate::audio::{self, Audio, Kind, Node};
use crate::{i18n, ui, Load, Settings};
use gpui::{div, prelude::*, px, AnyElement, ClickEvent, Context, Div, SharedString};
use os_ui::style;

impl Settings {
    pub(crate) fn load_sound(&mut self, cx: &mut Context<Self>) {
        self.read_once("sound", cx, audio::snapshot, |this, r, _| this.sound.replace(r));
    }

    fn audio_backend(&self) -> Option<audio::Backend> {
        match &self.sound {
            Load::Ready(Ok(a)) => Some(a.backend),
            _ => None,
        }
    }

    /// Runs a write, shows its error (if any) and re-reads the snapshot.
    fn audio_write(&mut self, cx: &mut Context<Self>, work: impl FnOnce(audio::Backend) -> Result<(), crate::sys::CmdErr> + Send + 'static) {
        let Some(backend) = self.audio_backend() else { return };
        self.bg(cx, move || work(backend), |this, r, cx| {
            this.sound_msg = r.err().map(|e| Err(e.text()));
            this.load_sound(cx);
        });
    }

    fn audio_volume(&mut self, kind: Kind, id: String, pct: u32, cx: &mut Context<Self>) {
        let pct = pct.min(100);
        if let Load::Ready(Ok(a)) = &mut self.sound {
            if let Some(n) = a.node_mut(kind, &id) {
                n.volume = pct;
            }
        }
        self.audio_write(cx, move |b| audio::set_volume(b, kind, &id, pct));
    }

    fn audio_mute(&mut self, kind: Kind, id: String, cx: &mut Context<Self>) {
        let mut mute = true;
        if let Load::Ready(Ok(a)) = &mut self.sound {
            if let Some(n) = a.node_mut(kind, &id) {
                n.muted = !n.muted;
                mute = n.muted;
            }
        }
        self.audio_write(cx, move |b| audio::set_mute(b, kind, &id, mute));
    }

    fn audio_default(&mut self, kind: Kind, id: String, cx: &mut Context<Self>) {
        if let Load::Ready(Ok(a)) = &mut self.sound {
            for n in a.nodes.iter_mut().filter(|n| n.kind == kind) {
                n.is_default = n.id == id;
            }
        }
        self.audio_write(cx, move |b| audio::set_default(b, kind, &id));
    }

    pub(super) fn sound_section(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let a = match &self.sound {
            Load::Loading => return vec![loading()],
            Load::Failed(e) => return vec![super::failed(1, i18n::t("audio_server"), e)],
            Load::Ready(Err(m)) => {
                let mut out = vec![missing(1, i18n::t("audio_server"), i18n::t("sound_missing"), &m.checks, &m.detail)];
                out.push(ui::module().child(div().flex().child(self.sound_refresh(cx))).into_any_element());
                return out;
            }
            Load::Ready(Ok(a)) => a.clone(),
        };
        let mut out = vec![
            self.device_module(1, Kind::Output, &a, cx).into_any_element(),
            self.device_module(2, Kind::Input, &a, cx).into_any_element(),
            self.streams_module(&a, cx).into_any_element(),
        ];
        out.push(
            ui::module()
                .child(ui::kv(i18n::t("audio_server"), a.server.clone()))
                .child(ui::kv(i18n::t("controls"), a.backend.label()))
                .child(ui::label(i18n::t("sound_live")).text_color(style::faint()))
                .into_any_element(),
        );
        out
    }

    fn sound_refresh(&self, cx: &mut Context<Self>) -> gpui::Stateful<Div> {
        ui::key("sound-refresh", i18n::t("refresh"), false).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
            this.sound_msg = None;
            this.sound = Load::Loading;
            this.load_sound(cx);
            cx.notify();
        }))
    }

    /// Output (sinks) or input (sources): the default device large, then every device in a list.
    fn device_module(&self, n: usize, kind: Kind, a: &Audio, cx: &mut Context<Self>) -> Div {
        let (title, empty) = if kind == Kind::Output { (i18n::t("output"), i18n::t("no_outputs")) } else { (i18n::t("input"), i18n::t("no_inputs")) };
        let mut head = ui::module_head(n, title);
        if n == 1 {
            head = head.child(self.sound_refresh(cx));
        }
        let mut m = ui::module().child(head);
        let Some(d) = a.default_of(kind).cloned() else {
            return m.child(ui::status(empty));
        };
        let vol = d.volume.min(100);
        let tag = if kind == Kind::Output { "out" } else { "in" };
        m = m
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(18.0))
                    .child(ui::dots(&format!("{vol}%"), 5.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(4.0))
                            .child(ui::mono(d.name.clone()).truncate())
                            .child(ui::label(if kind == Kind::Input { i18n::t("input_level") } else { i18n::t("volume") }).text_color(style::faint())),
                    )
                    .when(d.muted, |x| x.child(div().flex().items_center().gap(px(8.0)).child(ui::dot(true)).child(ui::error(i18n::t("muted"))))),
            )
            .child(level_bar(format!("{tag}-main"), kind, d.id.clone(), vol, d.muted, 20, 18.0, 34.0, cx))
            .child({
                let (id_down, id_up, id_mute) = (d.id.clone(), d.id.clone(), d.id.clone());
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(ui::key(SharedString::from(format!("{tag}-down")), "−", false).w(px(44.0)).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.audio_volume(kind, id_down.clone(), vol.saturating_sub(5) / 5 * 5, cx);
                        cx.notify();
                    })))
                    .child(ui::key(SharedString::from(format!("{tag}-up")), "+", false).w(px(44.0)).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.audio_volume(kind, id_up.clone(), (vol + 5) / 5 * 5, cx);
                        cx.notify();
                    })))
                    .child(ui::key(SharedString::from(format!("{tag}-mute")), if d.muted { i18n::t("unmute") } else { i18n::t("mute") }, d.muted).on_click(cx.listener(
                        move |this, _: &ClickEvent, _, cx| {
                            this.audio_mute(kind, id_mute.clone(), cx);
                            cx.notify();
                        },
                    )))
            });
        let devices: Vec<Node> = a.of(kind).cloned().collect();
        if devices.len() > 1 {
            m = m.child(ui::label(i18n::t("devices_pick")).text_color(style::faint()).pt(px(6.0)));
            for (i, dev) in devices.iter().enumerate() {
                m = m.child(self.node_row(format!("{tag}-{i}"), dev, true, cx));
            }
        }
        if n == 1 {
            m = m.when_some(ui::message(&self.sound_msg), |x, msg| x.child(msg));
        }
        m
    }

    fn streams_module(&self, a: &Audio, cx: &mut Context<Self>) -> Div {
        let streams: Vec<Node> = a.of(Kind::Playback).chain(a.of(Kind::Record)).cloned().collect();
        let mut m = ui::module().child(ui::module_head(3, i18n::t("applications")).child(ui::label(format!("{}", streams.len())).text_color(style::faint())));
        if streams.is_empty() {
            return m.child(ui::status(i18n::t("nothing_playing")));
        }
        for (i, s) in streams.iter().enumerate() {
            m = m.child(self.node_row(format!("app-{i}"), s, false, cx));
        }
        m
    }

    /// One device or stream: name (click = make default, for devices), small level bar, percent, mute.
    fn node_row(&self, key: String, n: &Node, pickable: bool, cx: &mut Context<Self>) -> Div {
        let kind = n.kind;
        let (id_pick, id_mute) = (n.id.clone(), n.id.clone());
        let name = div()
            .id(SharedString::from(format!("{key}-pick")))
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(10.0))
            .when(pickable, |d| {
                d.child(ui::dot(n.is_default)).cursor_pointer().on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.audio_default(kind, id_pick.clone(), cx);
                    cx.notify();
                }))
            })
            .when(kind == Kind::Record, |d| d.child(ui::label(i18n::t("rec")).text_color(style::red())))
            .child(
                div()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(ui::mono(n.name.clone()).truncate().text_color(if n.is_default || !pickable { style::text() } else { style::muted() }))
                    .when(!n.detail.is_empty(), |d| d.child(ui::label(n.detail.clone()).text_color(style::faint()).truncate())),
            );
        list_row()
            .child(name)
            .child(level_bar(key.clone(), kind, n.id.clone(), n.volume.min(100), n.muted, 10, 9.0, 16.0, cx))
            .child(div().w(px(40.0)).child(ui::label(format!("{}%", n.volume))))
            .child(
                ui::key(SharedString::from(format!("{key}-mute")), if n.muted { i18n::t("unmute") } else { i18n::t("mute") }, n.muted).w(px(96.0)).on_click(cx.listener(
                    move |this, _: &ClickEvent, _, cx| {
                        this.audio_mute(kind, id_mute.clone(), cx);
                        cx.notify();
                    },
                )),
            )
    }
}

/// Clickable level: `cells` steps, lit up to `vol` (grey when muted).
#[allow(clippy::too_many_arguments)]
fn level_bar(key: String, kind: Kind, id: String, vol: u32, muted: bool, cells: u32, w: f32, h: f32, cx: &mut Context<Settings>) -> Div {
    div().flex().flex_none().gap(px(if cells > 10 { 4.0 } else { 3.0 })).children((0..cells).map(|i| {
        let level = (i + 1) * 100 / cells;
        let lit = vol >= level;
        let id = id.clone();
        div()
            .id(SharedString::from(format!("{key}-lv-{i}")))
            .w(px(w))
            .h(px(h))
            .rounded(px(if h > 20.0 { 4.0 } else { 2.0 }))
            .cursor_pointer()
            .bg(if lit && !muted { style::text() } else if lit { style::faint() } else { style::key() })
            .border_1()
            .border_color(if lit { style::bg() } else { style::cap() })
            .hover(|st| st.border_color(style::edge_lit()))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.audio_volume(kind, id.clone(), level, cx);
                cx.notify();
            }))
    }))
}
