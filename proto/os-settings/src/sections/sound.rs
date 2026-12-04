//! Sound: default output and input with their levels, a picker for the default device, per-device
//! volume and mute, and the applications that are playing or recording.
use super::{list_row, loading, missing, opts, Body, Ctl, Val};
use crate::audio::{self, Audio, Kind, Node};
use crate::{i18n, prefs, ui, Load, Settings};
use gpui::{div, prelude::*, px, ClickEvent, Context, Div, SharedString};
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

    pub(super) fn sound_ctl(&self, id: &str) -> Ctl {
        if id == "dictation" {
            return Ctl::Choice(opts(&[("auto", "dict_auto"), ("local", "dict_local"), ("cloud", "dict_cloud"), ("off", "dict_off")]), self.prefs.dictation.clone());
        }
        let a = match &self.sound {
            Load::Loading => return Ctl::Loading,
            Load::Failed(e) => return Ctl::Off(e.clone()),
            Load::Ready(Err(_)) => return Ctl::Off(i18n::t("not_available").to_string()),
            Load::Ready(Ok(a)) => a,
        };
        let kind = if matches!(id, "mic" | "mic_mute") { Kind::Input } else { Kind::Output };
        let dev = a.default_of(kind);
        match (id, dev) {
            ("volume" | "mic", Some(d)) => Ctl::Level { v: d.volume.min(100) as f64, min: 0.0, max: 100.0, step: 5.0, text: format!("{}%", d.volume) },
            ("mute" | "mic_mute", Some(d)) => Ctl::Toggle(d.muted),
            ("volume" | "mute", None) => Ctl::Off(i18n::t("no_outputs").to_string()),
            ("mic" | "mic_mute", None) => Ctl::Off(i18n::t("no_inputs").to_string()),
            ("sound_devices", _) => Ctl::Open(a.default_of(Kind::Output).map(|d| d.name.clone()).unwrap_or_default()),
            ("sound_apps", _) => Ctl::Open(a.of(Kind::Playback).chain(a.of(Kind::Record)).count().to_string()),
            _ => Ctl::Hidden,
        }
    }

    pub(super) fn sound_set(&mut self, id: &'static str, v: Val, cx: &mut Context<Self>) {
        if let ("dictation", Val::Pick(m)) = (id, &v) {
            self.prefs.dictation = m.clone();
            let value = serde_json::json!(m);
            self.row_work(id, None, cx, move || prefs::set("dictation", value), |_, _| {});
            return;
        }
        let kind = if matches!(id, "mic" | "mic_mute") { Kind::Input } else { Kind::Output };
        let Some(dev) = (match &self.sound {
            Load::Ready(Ok(a)) => a.default_of(kind).map(|d| d.id.clone()),
            _ => None,
        }) else {
            return;
        };
        match v {
            Val::Num(n) => self.audio_volume(kind, dev, n.round() as u32, cx),
            Val::Bool(_) => self.audio_mute(kind, dev, cx),
            _ => {}
        }
    }

    pub(super) fn sound_section(&mut self, b: &mut Body, cx: &mut Context<Self>) {
        let a = match &self.sound {
            Load::Loading => Err(loading()),
            Load::Failed(e) => Err(super::failed(i18n::t("audio_server"), e)),
            Load::Ready(Err(m)) => Err(missing(i18n::t("audio_server"), i18n::t("sound_missing"), &m.checks, &m.detail)),
            Load::Ready(Ok(a)) => Ok(a.clone()),
        };
        match a {
            Ok(a) => {
                self.rows(b, Some(i18n::t("output")), &["volume", "mute"], cx);
                self.rows(b, Some(i18n::t("input")), &["mic", "mic_mute"], cx);
                b.push(self.devices_module(&a, cx));
                b.push(self.streams_module(&a, cx));
            }
            Err(module) => b.push(module),
        }
        // Dictation is a setting of its own: it shows even without an audio server.
        self.rows(b, Some(i18n::t("grp_dictation")), &["dictation"], cx);
    }

    /// Every output and input device: click a name to make it the default; level and mute per device.
    fn devices_module(&self, a: &Audio, cx: &mut Context<Self>) -> Div {
        let mut m = ui::module().child(ui::head(i18n::t("l_sound_devices")));
        for (kind, tag, title) in [(Kind::Output, "out", i18n::t("output")), (Kind::Input, "in", i18n::t("input"))] {
            let devices: Vec<Node> = a.of(kind).cloned().collect();
            m = m.child(ui::label(title).text_color(style::faint()).pt(px(4.0)));
            if devices.is_empty() {
                m = m.child(ui::status(if kind == Kind::Output { i18n::t("no_outputs") } else { i18n::t("no_inputs") }));
            }
            for (i, dev) in devices.iter().enumerate() {
                m = m.child(self.node_row(format!("{tag}-{i}"), dev, true, cx));
            }
        }
        m.when_some(ui::message(&self.sound_msg), |x, msg| x.child(msg))
    }

    fn streams_module(&self, a: &Audio, cx: &mut Context<Self>) -> Div {
        let streams: Vec<Node> = a.of(Kind::Playback).chain(a.of(Kind::Record)).cloned().collect();
        let mut m = ui::module().child(ui::head(i18n::t("applications")).child(ui::label(format!("{}", streams.len())).text_color(style::faint())));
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
            .when(kind == Kind::Record, |d| d.child(ui::label(i18n::t("rec")).text_color(style::red()))) // red: KEY-DATUM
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
