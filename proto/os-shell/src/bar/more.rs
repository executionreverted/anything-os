//! The bar's optional keys and their dropdowns, each switched in Settings › Appearance › Top bar
//! (settings.json `bar_*`, os_ui::barmods; read again when the file changes, which redraws the bar):
//!
//! - **Privacy** (on): one key while a microphone or a camera is recording or the screen is shared,
//!   its glyphs in the action colour; the dropdown names the apps (bar/context.rs reads the signals).
//! - **Keyboard layout** (on): only with more than one layout; a click switches to the next, a right
//!   click opens the list.
//! - **Updates** (on): while os-update has a release waiting (the Queue's update ticket, queue.rs);
//!   the dropdown's Update now and Later are the ticket's own two answers.
//! - **Capture** (off): opens os-snap's launcher; a right click lists region, window, screen, record.
//! - **Clipboard** (off): opens the launcher's clipboard history. No dropdown.
//! - Bluetooth (on, bar/bt.rs) and the system meter (off, bar/meter.rs) have their own files.
use super::context::{switch_layout, Cast, Layouts, Signals, CAMERA, MIC, SCREEN};
use super::panels::{nothing, settings_row, Rows as PanelRows, HEAD, KEYS, ROW, SEP};
use super::ui::{button_row, dim, glyph, key, label, line, rule, t, value, Rows};
use super::{sound, Status};
use crate::queue::UpdateOffer;
use crate::topbar::{key_frame, short, Bar, Module};
use crate::{i18n, style};
use gpui::{div, prelude::*, px, AnyElement, Context, MouseButton};
use os_ui::barmods::{BarModule, BarPrefs};
use os_ui::icons::{icon, tip, Icon};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::SystemTime;

/// A release waiting: an arrow down into a tray.
///
/// . . . # . . .
/// . . . # . . .
/// . # . # . # .
/// . . # # # . .
/// . . . # . . .
/// # . . . . . #
/// # # # # # # #
pub const UPDATE: Rows = [0b0001000, 0b0001000, 0b0101010, 0b0011100, 0b0001000, 0b1000001, 0b1111111];
/// Capture: a viewfinder's corners around a point.
///
/// # # . . . # #
/// # . . . . . #
/// . . . . . . .
/// . . . # . . .
/// . . . . . . .
/// # . . . . . #
/// # # . . . # #
pub const VIEWFINDER: Rows = [0b1100011, 0b1000001, 0b0000000, 0b0001000, 0b0000000, 0b1000001, 0b1100011];
/// Clipboard: a board with its clip and two lines.
///
/// . . # # # . .
/// # # # . # # #
/// # . . . . . #
/// # . # # # . #
/// # . . . . . #
/// # . # # . . #
/// # # # # # # #
pub const CLIPBOARD: Rows = [0b0011100, 0b1110111, 0b1000001, 0b1011101, 0b1000001, 0b1011001, 0b1111111];

/// The capture dropdown's rows: words, icon, command.
const CAPTURE_ROWS: [(&str, Icon, &str); 4] = [
    ("cap_region", Icon::Crosshair, "os-ctl shot region"),
    ("cap_window", Icon::AppWindow, "os-ctl shot window"),
    ("cap_screen", Icon::Desktop, "os-ctl shot full"),
    ("cap_record", Icon::Video, "os-ctl rec pick"),
];

/// Which optional modules are on, read again only when settings.json changed (one stat a frame).
pub fn prefs() -> BarPrefs {
    static CACHE: Mutex<Option<(Option<SystemTime>, BarPrefs)>> = Mutex::new(None);
    let path = std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config/os/settings.json"));
    let stamp = path.as_ref().and_then(|p| std::fs::metadata(p).and_then(|m| m.modified()).ok());
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((s, p)) = *cache {
        if s == stamp {
            return p;
        }
    }
    let v = path.and_then(|p| std::fs::read_to_string(p).ok()).and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(serde_json::Value::Null);
    let p = BarPrefs::from_value(&v);
    *cache = Some((stamp, p));
    p
}

/// What is in use, as the privacy key shows it: microphone, camera, shared screen. A share made by
/// os-ctl rec has the recording key and is not shown twice.
pub fn in_use(s: &Signals, recording: bool) -> (bool, bool, Option<Cast>) {
    (!s.mic.is_empty(), !s.camera.is_empty(), s.cast.filter(|_| !recording))
}

/// The privacy key is shown: its module is on and something is in use.
pub fn privacy_shown(p: &BarPrefs, s: &Signals, recording: bool) -> bool {
    let (mic, camera, cast) = in_use(s, recording);
    p.on(BarModule::Privacy) && (mic || camera || cast.is_some())
}

/// The layout key is shown: its module is on and there is more than one layout.
pub fn layout_shown(p: &BarPrefs, s: &Signals) -> bool {
    p.on(BarModule::Layout) && s.layout.as_ref().map_or(false, |l| l.codes.len() > 1)
}

/// The updates key is shown: its module is on and a release waits.
pub fn updates_shown(p: &BarPrefs, offer: Option<&UpdateOffer>) -> bool {
    p.on(BarModule::Updates) && offer.is_some()
}

impl Bar {
    /// Privacy: a glyph for each thing in use, in the action colour.
    pub(crate) fn privacy_module(&self, s: &Signals, recording: bool, cx: &mut Context<Self>) -> AnyElement {
        let (mic, camera, cast) = in_use(s, recording);
        let ink = style::accent_text();
        let mut words = Vec::new();
        let mut glyphs = div().flex().items_center().gap(px(5.0));
        if mic {
            glyphs = glyphs.child(glyph(MIC, MIC, ink, dim()));
            words.push(format!("{}: {}", i18n::t("ctx_mic"), s.mic.join(", ")));
        }
        if camera {
            glyphs = glyphs.child(glyph(CAMERA, CAMERA, ink, dim()));
            words.push(format!("{}: {}", i18n::t("ctx_camera"), s.camera.join(", ")));
        }
        if let Some(c) = cast {
            glyphs = glyphs.child(glyph(SCREEN, SCREEN, ink, dim()));
            words.push(i18n::t(if c == Cast::Window { "ctx_window" } else { "ctx_screen" }).to_string());
        }
        self.module_key(Module::Privacy, glyphs.into_any_element(), None, cx).tooltip(tip(words.join("\n"))).into_any_element()
    }

    pub(super) fn privacy_panel(&mut self, st: &Status, recording: bool, cx: &mut Context<Self>) -> Option<PanelRows> {
        let s = &st.signals;
        let (mic, camera, cast) = in_use(s, recording);
        if !(mic || camera || cast.is_some()) {
            return None;
        }
        let ink = style::accent_text();
        let mut r = PanelRows::new();
        r.add(HEAD, line(label(t("priv_title"), style::muted()), nothing()));
        let row = |rows: Rows, what: String, who: String| {
            line(div().flex().items_center().gap(px(10.0)).child(glyph(rows, rows, ink, dim())).child(value(what, style::text())), value(short(&who, 28), style::muted()))
        };
        if mic {
            r.add(ROW, row(MIC, t("microphone").to_string(), s.mic.join(", ")));
        }
        if camera {
            r.add(ROW, row(CAMERA, t("priv_camera").to_string(), s.camera.join(", ")));
        }
        if let Some(c) = cast {
            r.add(ROW, row(SCREEN, i18n::t(if c == Cast::Window { "ctx_window" } else { "ctx_screen" }).to_string(), String::new()));
        }
        if let (true, Some(muted)) = (mic, st.sound.as_ref().and_then(|s| s.mic_muted)) {
            r.add(SEP, rule());
            r.add(
                ROW,
                line(
                    value(t("priv_mute"), style::text()),
                    key("priv-mic-mute", if muted { t("muted") } else { t("on") }, muted).on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|bar, _, _, cx| {
                            sound::toggle_mic(&bar.hub);
                            cx.notify();
                        }),
                    ),
                ),
            );
        }
        Some(r)
    }

    /// The keyboard layout: its glyph and code ("tr"); a click switches to the next.
    pub(crate) fn layout_module(&self, l: &Layouts, cx: &mut Context<Self>) -> AnyElement {
        use super::context::KEYBOARD;
        let words = format!("{} · {}", l.names.get(l.active).map_or("", String::as_str), i18n::t("ctx_layout"));
        self.module_key(Module::Layout, glyph(KEYBOARD, KEYBOARD, style::text(), dim()).into_any_element(), Some((l.code().to_string(), style::muted())), cx)
            .tooltip(tip(words))
            .into_any_element()
    }

    pub(super) fn layout_panel(&mut self, l: &Layouts, cx: &mut Context<Self>) -> PanelRows {
        let mut r = PanelRows::new();
        r.add(HEAD, line(label(t("layout_title"), style::muted()), nothing()));
        for (i, (code, name)) in l.codes.iter().zip(&l.names).enumerate() {
            let current = i == l.active;
            r.add(
                ROW,
                button_row(format!("layout-{i}"))
                    .child(line(
                        value(short(name, 30), if current { style::text() } else { style::muted() }),
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.0))
                            .child(label(code.clone(), style::muted()))
                            .child(div().size(px(6.0)).rounded_full().bg(if current { style::text() } else { style::segment_future() })),
                    ))
                    .on_mouse_down(MouseButton::Left, cx.listener(move |_, _, _, cx| {
                        switch_layout(i.to_string());
                        cx.notify();
                    })),
            );
        }
        r.add(SEP, rule());
        r.add(ROW, settings_row("layout-settings", t("layout_settings"), "os-settings input", cx));
        r
    }

    /// Updates: the waiting release's version.
    pub(crate) fn updates_module(&self, offer: &UpdateOffer, cx: &mut Context<Self>) -> AnyElement {
        self.module_key(Module::Updates, glyph(UPDATE, UPDATE, style::text(), dim()).into_any_element(), Some((short(&offer.version, 10), style::muted())), cx)
            .tooltip(tip(i18n::t("q_update_ready").replace("{v}", &offer.version)))
            .into_any_element()
    }

    pub(super) fn updates_panel(&mut self, offer: &UpdateOffer, cx: &mut Context<Self>) -> PanelRows {
        let mut r = PanelRows::new();
        r.add(HEAD, line(label(t("upd_title"), style::muted()), label(offer.version.clone(), style::muted())));
        if !offer.summary.is_empty() {
            r.add(ROW, line(value(short(&offer.summary, 44), style::text()), nothing()));
        }
        let answer = |id: &'static str, words: &'static str, now: bool, cx: &mut Context<Self>| {
            key(id, words, false).on_mouse_down(
                MouseButton::Left,
                cx.listener(move |bar, _, _, cx| {
                    cx.stop_propagation();
                    bar.shell.update(cx, |shell, cx| {
                        shell.answer_update(now);
                        cx.notify();
                    });
                    bar.close(cx);
                }),
            )
        };
        let keys = div().size_full().px(px(10.0)).flex().items_center().gap(px(6.0)).child(answer("upd-now", t("upd_now"), true, cx)).child(answer("upd-later", t("upd_later"), false, cx));
        r.add(KEYS, keys);
        r.add(SEP, rule());
        r.add(ROW, settings_row("upd-settings", t("upd_settings"), "os-settings updates", cx));
        r
    }

    /// Capture: opens os-snap's launcher; the right click opens the list.
    pub(crate) fn capture_module(&self, cx: &mut Context<Self>) -> AnyElement {
        self.module_key(Module::Capture, glyph(VIEWFINDER, VIEWFINDER, style::text(), dim()).into_any_element(), None, cx)
            .tooltip(tip(t("cap_tip")))
            .into_any_element()
    }

    pub(super) fn capture_panel(&mut self, cx: &mut Context<Self>) -> PanelRows {
        let mut r = PanelRows::new();
        r.add(HEAD, line(label(t("capture"), style::muted()), nothing()));
        for (i, (words, ic, cmd)) in CAPTURE_ROWS.into_iter().enumerate() {
            if i == 3 {
                r.add(SEP, rule());
            }
            r.add(
                ROW,
                button_row(format!("cap-{i}"))
                    .child(line(div().flex().items_center().gap(px(10.0)).child(icon(ic, 14.0, style::text())).child(value(t(words), style::text())), nothing()))
                    .on_mouse_down(MouseButton::Left, cx.listener(move |bar, _, _, cx| bar.launch(cmd, cx))),
            );
        }
        r
    }

    /// Clipboard: opens the launcher's clipboard history (as Super+Ctrl+V does).
    pub(crate) fn clipboard_key(&self) -> AnyElement {
        key_frame("bar-clipboard".into(), false)
            .tooltip(tip(t("clip_tip")))
            .child(glyph(CLIPBOARD, CLIPBOARD, style::text(), dim()))
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
                crate::apps::spawn("os-ctl launcher clipboard");
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn prefs_with(m: BarModule, on: bool) -> BarPrefs {
        let mut p = BarPrefs::default();
        p.set(m, on);
        p
    }

    #[test]
    fn privacy_only_while_something_is_in_use() {
        let p = BarPrefs::default();
        let mut s = Signals::default();
        assert!(!privacy_shown(&p, &s, false));
        s.cast = Some(Cast::Screen);
        assert!(privacy_shown(&p, &s, false));
        assert!(!privacy_shown(&p, &s, true), "a recording's share has the recording key");
        s.mic = vec!["Firefox".into()];
        assert!(privacy_shown(&p, &s, true));
        assert_eq!(in_use(&s, true), (true, false, None));
        assert!(!privacy_shown(&prefs_with(BarModule::Privacy, false), &s, false));
    }

    #[test]
    fn layout_only_with_several() {
        let p = BarPrefs::default();
        let mut s = Signals::default();
        assert!(!layout_shown(&p, &s));
        s.layout = Some(Layouts { codes: vec!["tr".into(), "us".into()], variants: vec![String::new(); 2], names: vec!["Turkish".into(), "English (US)".into()], active: 1 });
        assert!(layout_shown(&p, &s));
        assert_eq!(s.layout.as_ref().unwrap().code(), "us");
        assert!(!layout_shown(&prefs_with(BarModule::Layout, false), &s));
    }

    #[test]
    fn updates_only_with_a_release() {
        let offer = UpdateOffer { version: "0.4.0".into(), summary: String::new() };
        assert!(updates_shown(&BarPrefs::default(), Some(&offer)));
        assert!(!updates_shown(&BarPrefs::default(), None));
        assert!(!updates_shown(&prefs_with(BarModule::Updates, false), Some(&offer)));
    }

    #[test]
    fn glyphs_fit_seven_bits() {
        for rows in [UPDATE, VIEWFINDER, CLIPBOARD] {
            assert!(rows.iter().all(|r| r & 0x80 == 0) && rows.iter().any(|r| *r != 0));
        }
    }
}
