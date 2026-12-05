//! Appearance: the colour theme (three swatch cards), the performance mode (balanced or turbo, os-ui
//! perf.rs), the look tier, reduce motion and the shell's transition effects, the dock's companion and its speech bubble (settings.json,
//! read by every GPUI surface), and the theme's sizes, shape and window opacity through os-theme
//! (applies to Hyprland, GTK/Qt apps, fuzzel, the lock screen, and every GPUI window at its next frame),
//! and the shell's panel opacity (settings.json `panel_opacity`, os-ui look.rs: fills only).
use super::{opts, Body, Ctl, Val};
use crate::{i18n, prefs, sys, theme, ui, Load, Settings};
use gpui::{div, prelude::*, px, rgb, ClickEvent, Context, FontWeight, SharedString};
use os_ui::look::Theme;
use os_ui::style;
use serde_json::json;

/// (theme key, step, unit).
const SIZES: [(&str, i64, &str); 8] = [
    ("font_size", 1, "pt"),
    ("font_mono_size", 1, "pt"),
    ("cursor_size", 8, "px"),
    ("gaps_in", 2, "px"),
    ("gaps_out", 4, "px"),
    ("radius", 2, "px"),
    ("border", 1, "px"),
    ("window_opacity", 2, "%"),
];

impl Settings {
    pub(crate) fn load_theme(&mut self, cx: &mut Context<Self>) {
        self.bg(cx, theme::load, |this, r, _| this.theme = r.into());
    }

    pub(super) fn appearance(&mut self, b: &mut Body, cx: &mut Context<Self>) {
        self.theme_cards(b, cx);
        self.rows(b, Some(i18n::t("grp_effects")), &["performance", "look", "reduce_motion", "transition_fx"], cx);
        self.rows(b, Some(i18n::t("grp_backdrop")), &["backdrop_mode", "backdrop_tone", "backdrop_motion", "backdrop_palette"], cx);
        self.rows(b, Some(i18n::t("grp_companion")), &["companion", "companion_bubble"], cx);
        self.rows(b, Some(i18n::t("grp_bar")), &["bar_bluetooth", "bar_layout", "bar_privacy", "bar_updates", "bar_meter", "bar_clipboard", "bar_capture"], cx);
        self.rows(b, Some(i18n::t("grp_text")), &["font_size", "font_mono_size", "cursor_size"], cx);
        self.rows(b, Some(i18n::t("grp_windows")), &["window_opacity", "panel_opacity", "gaps_in", "gaps_out", "radius", "border", "theme_reset"], cx);
    }

    pub(super) fn appearance_ctl(&self, id: &str) -> Ctl {
        match id {
            "theme" => Ctl::Choice(
                opts(&[("paper", "theme_paper"), ("graphite", "theme_graphite"), ("signal", "theme_signal")]),
                self.prefs.theme.clone(),
            ),
            "look" => Ctl::Choice(opts(&[("auto", "look_auto"), ("full", "look_full"), ("lean", "look_lean")]), self.prefs.look.clone()),
            "reduce_motion" => Ctl::Toggle(self.prefs.reduce_motion),
            // Reduce motion and turbo already silence them.
            "transition_fx" if self.prefs.reduce_motion || self.prefs.performance == "turbo" => Ctl::Off(i18n::t("transition_fx_off").to_string()),
            "transition_fx" => Ctl::Toggle(self.prefs.transition_fx),
            "companion" => Ctl::Choice(opts(&[("nib", "companion_nib"), ("oru", "companion_oru"), ("orb", "companion_orb")]), self.prefs.companion.clone()),
            // The bubble belongs to a character; the dial keeps the conversation panel.
            "companion_bubble" if self.prefs.companion == "orb" => Ctl::Off(i18n::t("companion_bubble_orb").to_string()),
            "companion_bubble" => Ctl::Toggle(self.prefs.companion_bubble),
            "performance" => Ctl::Choice(opts(&[("balanced", "perf_balanced"), ("turbo", "perf_turbo")]), self.prefs.performance.clone()),
            "backdrop_mode" => Ctl::Choice(
                opts(&[
                    ("heartbeat", "backdrop_heartbeat"),
                    ("gradient", "backdrop_gradient"),
                    ("aquarium", "backdrop_aquarium"),
                    ("jellyfish", "backdrop_jellyfish"),
                    ("blob", "backdrop_blob"),
                    ("logo", "backdrop_logo"),
                    ("penguin", "backdrop_penguin"),
                    ("spin", "backdrop_spin"),
                    ("stars", "backdrop_stars"),
                    ("constellations", "backdrop_constellations"),
                    ("oscilloscope", "backdrop_oscilloscope"),
                    ("life", "backdrop_life"),
                    ("topography", "backdrop_topography"),
                    ("wave", "backdrop_wave"),
                    ("clock", "backdrop_clock"),
                    ("agent", "backdrop_agent"),
                ]),
                self.prefs.backdrop_mode.clone(),
            ),
            "backdrop_tone" => Ctl::Choice(
                opts(&[("auto", "backdrop_tone_auto"), ("light", "backdrop_tone_light"), ("dark", "backdrop_tone_dark")]),
                self.prefs.backdrop_tone.clone(),
            ),
            // The light field has no motion setting or inks of its own.
            "backdrop_motion" | "backdrop_palette" if self.prefs.backdrop_mode == "heartbeat" => Ctl::Off(i18n::t("backdrop_dots_only").to_string()),
            "backdrop_motion" => {
                let v = self.prefs.backdrop_motion;
                Ctl::Level { v: v as f64, min: 0.0, max: 100.0, step: 10.0, text: if v == 0 { i18n::t("backdrop_still").to_string() } else { format!("{v} %") } }
            }
            "backdrop_palette" if self.prefs.backdrop_mode != "gradient" => Ctl::Off(i18n::t("backdrop_gradient_only").to_string()),
            "backdrop_palette" => Ctl::Choice(
                opts(&[("theme", "backdrop_inks_theme"), ("ocean", "backdrop_inks_ocean"), ("rose", "backdrop_inks_rose"), ("sunset", "backdrop_inks_sunset")]),
                self.prefs.backdrop_palette.clone(),
            ),
            // The top bar's optional modules (os_ui::barmods).
            _ if os_ui::barmods::BarModule::from_key(id).is_some() => Ctl::Toggle(os_ui::barmods::BarModule::from_key(id).map_or(false, |m| self.prefs.bar.on(m))),
            "panel_opacity" => {
                let v = self.prefs.panel_opacity;
                let (min, max) = os_ui::look::PANEL_OPACITY;
                Ctl::Level { v: v as f64, min: min as f64, max: max as f64, step: 5.0, text: format!("{v} %") }
            }
            "theme_reset" => Ctl::Action { label: i18n::t("reset").to_string(), value: String::new(), danger: true },
            _ => {
                let Some((key, step, unit)) = SIZES.iter().find(|(k, _, _)| *k == id) else { return Ctl::Hidden };
                match &self.theme {
                    Load::Loading => Ctl::Loading,
                    Load::Failed(e) => Ctl::Off(e.clone()),
                    Load::Ready(t) => match t.int(key) {
                        Some(v) => {
                            let (min, max) = t.range(key);
                            Ctl::Level { v: v as f64, min: min as f64, max: max as f64, step: *step as f64, text: format!("{v} {unit}") }
                        }
                        None => Ctl::Off(String::new()),
                    },
                }
            }
        }
    }

    pub(super) fn appearance_set(&mut self, id: &'static str, v: Val, cx: &mut Context<Self>) {
        match (id, v) {
            ("theme", Val::Pick(t)) => self.set_color_theme(&t, cx),
            ("look", Val::Pick(l)) => {
                self.prefs.look = l.clone();
                // Hyprland reads the tier for its blur behind windows (hyprland.lua) at a reload.
                let work = move || {
                    prefs::set("look", json!(l))?;
                    sys::run("hyprctl", &["reload", "config-only"]).map(|_| ()).map_err(|e| e.text())
                };
                self.row_work(id, None, cx, work, |_, _| os_ui::look::invalidate());
            }
            ("performance", Val::Pick(p)) => {
                self.prefs.performance = p.clone();
                // Hyprland reads it for animations, blur and shadows (hyprland.lua) at a reload; the
                // shell and the backdrop follow settings.json by themselves.
                let work = move || {
                    prefs::set(os_ui::perf::KEY, json!(p))?;
                    sys::run("hyprctl", &["reload", "config-only"]).map(|_| ()).map_err(|e| e.text())
                };
                self.row_work(id, None, cx, work, |_, _| os_ui::look::invalidate());
            }
            ("reduce_motion", Val::Bool(b)) => {
                self.prefs.reduce_motion = b;
                self.row_work(id, None, cx, move || prefs::set("reduce_motion", json!(b)), |_, _| os_ui::look::invalidate());
            }
            // The shell reads it from settings.json at its next cue.
            ("transition_fx", Val::Bool(b)) => {
                self.prefs.transition_fx = b;
                self.row_work(id, None, cx, move || prefs::set(prefs::TRANSITION_FX, json!(b)), |_, _| {});
            }
            // The backdrop watches settings.json and redraws in its new mode by itself (os-backdrop theme.rs).
            ("backdrop_mode", Val::Pick(m)) => {
                self.prefs.backdrop_mode = m.clone();
                self.row_work(id, None, cx, move || prefs::set("backdrop_mode", json!(m)), |_, _| {});
            }
            ("backdrop_motion", Val::Num(n)) => {
                let v = n.round().clamp(0.0, 100.0) as u64;
                self.prefs.backdrop_motion = v;
                self.row_work(id, None, cx, move || prefs::set("backdrop_motion", json!(v)), |_, _| {});
            }
            ("backdrop_palette", Val::Pick(p)) => {
                self.prefs.backdrop_palette = p.clone();
                self.row_work(id, None, cx, move || prefs::set("backdrop_palette", json!(p)), |_, _| {});
            }
            ("backdrop_tone", Val::Pick(t)) => {
                self.prefs.backdrop_tone = t.clone();
                self.row_work(id, None, cx, move || prefs::set("backdrop_tone", json!(t)), |_, _| {});
            }
            // The shell reads both keys from settings.json and redraws when it changes (os-ui look `watch`).
            ("companion", Val::Pick(c)) => {
                self.prefs.companion = c.clone();
                self.row_work(id, None, cx, move || prefs::set(os_ui::mascot::KEY, json!(c)), |_, _| {});
            }
            ("companion_bubble", Val::Bool(b)) => {
                self.prefs.companion_bubble = b;
                self.row_work(id, None, cx, move || prefs::set(os_ui::mascot::BUBBLE_KEY, json!(b)), |_, _| {});
            }
            // The bar reads settings.json again when it changes and redraws (os-ui look `watch`).
            (key, Val::Bool(on)) if os_ui::barmods::BarModule::from_key(key).is_some() => {
                if let Some(m) = os_ui::barmods::BarModule::from_key(key) {
                    self.prefs.bar.set(m, on);
                }
                self.row_work(id, None, cx, move || prefs::set(key, json!(on)), |_, _| {});
            }
            // The shell follows settings.json at its next frame (os-ui look `watch`): fills only.
            ("panel_opacity", Val::Num(n)) => {
                let (min, max) = os_ui::look::PANEL_OPACITY;
                let pct = n.round().clamp(min as f64, max as f64) as u8;
                self.prefs.panel_opacity = pct;
                let share = prefs::panel_share(pct);
                self.row_work(id, None, cx, move || prefs::set(os_ui::look::PANEL_OPACITY_KEY, json!(share)), |_, _| os_ui::look::invalidate());
            }
            ("theme_reset", Val::Press) => {
                self.theme = Load::Loading;
                self.row_work(id, Some(i18n::t("theme_reset_done").to_string()), cx, || theme::reset().map_err(|e| e.text()), |this, cx| this.load_theme(cx));
            }
            (key, Val::Num(n)) => self.set_theme_int(id, key, n.round() as i64, cx),
            _ => {}
        }
    }

    /// Switches the colour theme: settings.json first (every GPUI window follows within a second), then
    /// the palette for everything outside them through os-theme (lock screen, launcher, GTK).
    pub(crate) fn set_color_theme(&mut self, key: &str, cx: &mut Context<Self>) {
        let Some(t) = Theme::parse(key) else { return };
        self.prefs.theme = t.key().to_string();
        let work = move || {
            prefs::set("theme", json!(t.key()))?;
            os_ui::look::invalidate();
            theme::set_palette(t).map_err(|e| e.text())
        };
        // The new theme shows at once in this window; os-theme's reload follows in the background.
        os_ui::look::invalidate();
        self.row_work("theme", Some(i18n::t("theme_applied").to_string()), cx, work, |this, cx| {
            os_ui::look::invalidate();
            this.load_theme(cx);
            cx.notify();
        });
        cx.notify();
    }

    /// The theme picker: three swatch cards, each a small print of the theme (desk, a tile with its
    /// seam and dots, the Island, the action and agent colours).
    fn theme_cards(&mut self, b: &mut Body, cx: &mut Context<Self>) {
        let current = Theme::parse(&self.prefs.theme).unwrap_or_default();
        let msg = self.row_msg.as_ref().filter(|(r, _)| *r == "theme").map(|(_, m)| m.clone());
        let cards = Theme::ALL.into_iter().map(|t| {
            let on = t == current;
            swatch(t, on).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                if this.prefs.theme != t.key() {
                    this.set_color_theme(t.key(), cx);
                }
            }))
        });
        b.push(
            ui::module()
                .child(ui::head(i18n::t("grp_theme")).child(ui::label(i18n::t("h_theme")).text_color(style::faint()).min_w_0().truncate()))
                // A narrow window stacks the cards instead of cutting the last one off.
                .child(div().flex().when(ui::narrow(), |d| d.flex_col()).gap(px(if ui::narrow() { 10.0 } else { 16.0 })).children(cards))
                .when_some(ui::message(&msg), |d, m| d.child(m)),
        );
    }

    /// Shows the new value at once; os-theme runs once the user stops stepping (it reloads a lot).
    pub(crate) fn set_theme_int(&mut self, id: &'static str, key: &'static str, value: i64, cx: &mut Context<Self>) {
        if let Load::Ready(t) = &mut self.theme {
            t.values.insert(key.to_string(), value.to_string());
        }
        self.debounce(id, 700, cx, move |this, cx| {
            this.row_work(id, None, cx, move || theme::set(key, value).map_err(|e| e.text()), |this, cx| this.load_theme(cx));
        });
    }
}

/// One swatch card: a print of the theme on top, its name and line below. The card in use carries a
/// 2 px ink frame and an IN USE mark in the action colour.
fn swatch(t: Theme, on: bool) -> gpui::Stateful<gpui::Div> {
    let k = style::tokens_of(t);
    let (name, line) = match t {
        Theme::Paper => ("theme_paper", "theme_paper_h"),
        Theme::Graphite => ("theme_graphite", "theme_graphite_h"),
        Theme::Signal => ("theme_signal", "theme_signal_h"),
    };
    // A small print of the desktop in this theme, laid out with flex so it fills any card width:
    // the top bar with the workspace pill, two tiles (one on the panel, one on a plate) and the dock.
    let bar_line = |w: f32, c: u32| div().w(px(w)).h(px(2.0)).rounded_full().bg(rgb(c));
    let dot = move |lit: bool| div().size(px(3.0)).rounded_full().bg(rgb(if lit { k.ink } else { k.dot_off }));
    let matrix = div().flex().flex_col().gap(px(2.0)).children(
        ["1110111", "1010101", "1110111"].map(|r| div().flex().gap(px(2.0)).children(r.chars().map(move |c| dot(c == '1')))),
    );
    let (sky, sky_ink) = style::Plate::Sky.colors();
    let bar = div()
        .flex()
        .items_center()
        .gap(px(4.0))
        .child(bar_line(10.0, k.ink2))
        .child(div().w(px(16.0)).h(px(6.0)).rounded_full().bg(rgb(sky)).child(div().ml(px(4.0)).mt(px(2.0)).w(px(6.0)).h(px(2.0)).bg(rgb(sky_ink))))
        .child(div().size(px(4.0)).rounded_full().border_1().border_color(rgb(k.ink3)))
        .child(div().flex_1())
        .child(bar_line(8.0, k.ink3))
        .child(div().size(px(4.0)).rounded_full().bg(rgb(k.ink3)));
    let tile = div()
        .flex_1()
        .p(px(6.0))
        .flex()
        .flex_col()
        .justify_between()
        .rounded(px(4.0))
        .bg(rgb(k.panel))
        .border_1()
        .border_color(rgb(k.seam))
        .child(bar_line(22.0, k.ink3))
        .child(matrix)
        .child(div().flex().items_center().gap(px(4.0)).child(bar_line(18.0, k.ink2)).child(div().flex_1()).child(div().w(px(16.0)).h(px(6.0)).rounded_full().bg(rgb(k.action))));
    let (yellow, yellow_ink) = style::Plate::Yellow.colors();
    let plate = div()
        .w(px(46.0))
        .flex_none()
        .p(px(6.0))
        .flex()
        .flex_col()
        .justify_between()
        .rounded(px(4.0))
        .bg(rgb(yellow))
        .child(bar_line(16.0, yellow_ink))
        .child(div().text_size(px(13.0)).font_family(style::mono()).font_weight(FontWeight::MEDIUM).text_color(rgb(yellow_ink)).child("24"));
    let dock = div().flex().justify_center().child(
        div()
            .h(px(12.0))
            .px(px(6.0))
            .flex()
            .items_center()
            .gap(px(4.0))
            .rounded_full()
            .bg(rgb(k.raised))
            .border_1()
            .border_color(rgb(k.seam))
            .children((0..2).map(move |_| div().size(px(4.0)).rounded(px(1.0)).bg(rgb(k.ink3))))
            .child(div().size(px(7.0)).rounded_full().bg(rgb(k.agent)))
            .children((0..2).map(move |_| div().size(px(4.0)).rounded(px(1.0)).bg(rgb(k.ink3)))),
    );
    let print = div()
        .h(px(112.0))
        .p(px(8.0))
        .flex()
        .flex_col()
        .gap(px(6.0))
        .rounded(px(4.0))
        .overflow_hidden()
        .bg(rgb(k.desk))
        .child(bar)
        .child(div().flex_1().flex().gap(px(5.0)).child(tile).child(plate))
        .child(dock);
    let mark = div().flex().items_center().gap(px(6.0)).child(div().size(px(6.0)).rounded_full().bg(style::accent())).child(ui::label(i18n::t("theme_active")).text_color(style::text()));
    div()
        .id(SharedString::from(format!("theme-{}", t.key())))
        .flex_1()
        .min_w(px(180.0))
        .flex()
        .flex_col()
        .gap(px(10.0))
        .p(px(8.0))
        .pb(px(12.0))
        .rounded(px(style::RADIUS))
        .bg(style::card())
        .when(on, |d| d.border_2().border_color(style::text()))
        .when(!on, |d| d.border_1().border_color(style::edge()).m(px(1.0)).cursor_pointer().hover(|s| s.border_color(style::edge_lit())))
        .child(print)
        .child(
            div()
                .px(px(4.0))
                .flex()
                .items_center()
                .justify_between()
                .child(div().font_family(style::mono()).text_size(px(style::size::SMALL)).font_weight(FontWeight::MEDIUM).text_color(style::text()).child(i18n::t(name)))
                .when(on, |d| d.child(mark)),
        )
        .child(div().px(px(4.0)).child(ui::note(i18n::t(line))))
}
