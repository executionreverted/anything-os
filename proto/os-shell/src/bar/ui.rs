//! The bar's strings (en/tr), its 7×7 dot glyphs and the small pieces its panels are built from.
use crate::i18n::{lang, Lang};
use crate::style;
use gpui::{canvas, div, fill, point, prelude::*, px, size, AnyElement, Bounds, Div, Rgba, SharedString, Stateful};

pub fn t(key: &str) -> &'static str {
    let (en, tr) = match key {
        "network" => ("NETWORK", "AĞ"),
        "effort" => ("EFFORT", "EFOR"),
        "no_net" => ("NO NETWORK", "AĞ YOK"),
        "wired" => ("WIRED", "KABLOLU"),
        "not_connected" => ("NOT CONNECTED", "BAĞLI DEĞİL"),
        "networks" => ("NETWORKS", "AĞLAR"),
        "scanning" => ("SCANNING…", "TARANIYOR…"),
        "rescan" => ("SCAN", "TARA"),
        "connecting" => ("CONNECTING…", "BAĞLANIYOR…"),
        "connect" => ("CONNECT", "BAĞLAN"),
        "connected" => ("CONNECTED", "BAĞLI"),
        "saved" => ("SAVED", "KAYITLI"),
        "open_net" => ("OPEN", "AÇIK"),
        "none_found" => ("NO NETWORKS FOUND", "AĞ BULUNAMADI"),
        "wifi_off" => ("WI-FI IS OFF", "WI-FI KAPALI"),
        "no_adapter" => ("NO WI-FI ADAPTER", "WI-FI ADAPTÖRÜ YOK"),
        "net_settings" => ("NETWORK SETTINGS", "AĞ AYARLARI"),
        "password" => ("PASSWORD", "PAROLA"),
        "wifi_on_key" => ("WI-FI ON", "WI-FI AÇIK"),
        "wifi_off_key" => ("WI-FI OFF", "WI-FI KAPALI"),
        "off" => ("OFF", "KAPALI"),
        "on" => ("ON", "AÇIK"),
        "sound" => ("SOUND", "SES"),
        "mute" => ("MUTE", "SESSİZ"),
        "muted" => ("MUTED", "SESSİZDE"),
        "output" => ("OUTPUT", "ÇIKIŞ"),
        "microphone" => ("MICROPHONE", "MİKROFON"),
        "sound_settings" => ("SOUND SETTINGS", "SES AYARLARI"),
        "battery" => ("BATTERY", "PİL"),
        "charging" => ("CHARGING", "ŞARJ OLUYOR"),
        "on_battery" => ("ON BATTERY", "PİLDE"),
        "plugged" => ("PLUGGED IN", "FİŞE TAKILI"),
        "left" => ("{} LEFT", "{} KALDI"),
        "full_in" => ("FULL IN {}", "{} SONRA DOLU"),
        "hours_min" => ("{} H {} MIN", "{} SA {} DK"),
        "min" => ("{} MIN", "{} DK"),
        "power_mode" => ("POWER MODE", "GÜÇ MODU"),
        "power-saver" => ("SAVER", "TASARRUF"),
        "balanced" => ("BALANCED", "DENGELİ"),
        "performance" => ("PERFORMANCE", "PERFORMANS"),
        "weather" => ("WEATHER", "HAVA"),
        "updated" => ("UPDATED {}", "GÜNCELLENDİ {}"),
        "next_hours" => ("NEXT 12 HOURS", "SONRAKİ 12 SAAT"),
        "high_low" => ("HIGH {}, LOW {}", "EN YÜKSEK {}, EN DÜŞÜK {}"),
        "sky_clear" => ("CLEAR", "AÇIK"),
        "sky_partly" => ("PARTLY CLOUDY", "PARÇALI BULUTLU"),
        "sky_cloudy" => ("CLOUDY", "BULUTLU"),
        "sky_fog" => ("FOG", "SİS"),
        "sky_rain" => ("RAIN", "YAĞMUR"),
        "sky_snow" => ("SNOW", "KAR"),
        "sky_storm" => ("STORM", "FIRTINA"),
        "harness" => ("HARNESS", "HARNESS"),
        "model" => ("MODEL", "MODEL"),
        "context" => ("CONTEXT", "BAĞLAM"),
        "cost" => ("SESSION COST", "OTURUM MALİYETİ"),
        "last_turn" => ("LAST TURN", "SON TUR"),
        "new_session" => ("NEW SESSION", "YENİ OTURUM"),
        "open_agents" => ("AGENTS", "AJANLAR"),
        "no_usage" => ("NO USAGE REPORTED YET", "HENÜZ KULLANIM BİLDİRİLMEDİ"),
        "power" => ("POWER", "GÜÇ"),
        "power_lock" => ("LOCK", "KİLİTLE"),
        "power_suspend" => ("SUSPEND", "ASKIYA AL"),
        "power_logout" => ("LOG OUT", "OTURUMU KAPAT"),
        "power_reboot" => ("RESTART", "YENİDEN BAŞLAT"),
        "power_poweroff" => ("SHUT DOWN", "BİLGİSAYARI KAPAT"),
        "power_again" => ("PRESS AGAIN", "TEKRAR BAS"),
        _ => ("?", "?"),
    };
    if lang() == Lang::Tr { tr } else { en }
}

pub fn tf(key: &str, arg: impl std::fmt::Display) -> String {
    t(key).replacen("{}", &arg.to_string(), 1)
}

/// "2 H 14 MIN" / "40 MIN".
pub fn duration(minutes: u32) -> String {
    if minutes >= 60 {
        t("hours_min").replacen("{}", &(minutes / 60).to_string(), 1).replacen("{}", &(minutes % 60).to_string(), 1)
    } else {
        tf("min", minutes)
    }
}

/// Token counts: 850, 12.4K, 124K, 1.2M.
pub fn tokens(n: u64) -> String {
    match n {
        0..=999 => n.to_string(),
        1_000..=99_999 => format!("{:.1}K", n as f64 / 1e3),
        100_000..=999_999 => format!("{}K", n / 1000),
        _ => format!("{:.1}M", n as f64 / 1e6),
    }
}

// ----- glyphs: 7×7 dots, bit 6 is the leftmost column -------------------------------------------

pub type Rows = [u8; 7];

pub const ETHERNET: Rows = [0b0000000, 0b1111111, 0b1000001, 0b1000001, 0b1100011, 0b0111110, 0b0101010];
pub const SPEAKER: Rows = [0b0001000, 0b0011000, 0b1111000, 0b1111000, 0b1111000, 0b0011000, 0b0001000];
pub const WAVE_NEAR: Rows = [0, 0, 0b0000010, 0b0000010, 0b0000010, 0, 0];
pub const WAVE_FAR: Rows = [0, 0b0000001, 0b0000001, 0b0000001, 0b0000001, 0b0000001, 0];
pub const BATTERY: Rows = [0, 0b1111110, 0b1000010, 0b1000010, 0b1000010, 0b1111110, 0];
pub const BATTERY_NUB: Rows = [0, 0, 0, 0b0000001, 0, 0, 0];
pub const AGENT: Rows = [0b0011100, 0b0100010, 0b1000001, 0b1001001, 0b1000001, 0b0100010, 0b0011100];
pub const SUN: Rows = [0b0001000, 0b0100010, 0b0011100, 0b1011101, 0b0011100, 0b0100010, 0b0001000];
pub const MOON: Rows = [0b0011100, 0b0110000, 0b1100000, 0b1100000, 0b1100000, 0b0110000, 0b0011100];
pub const PARTLY: Rows = [0b1010000, 0b0100000, 0b1011100, 0b0111110, 0b1111111, 0b1111111, 0];
pub const CLOUD: Rows = [0, 0b0011000, 0b0111110, 0b1111111, 0b1111111, 0, 0];
pub const FOG: Rows = [0, 0b1111110, 0, 0b0111111, 0, 0b1111110, 0];
pub const RAIN: Rows = [0b0011000, 0b0111110, 0b1111111, 0, 0b1010100, 0b0101010, 0];
pub const SNOW: Rows = [0b0011000, 0b0111110, 0b1111111, 0, 0b0101010, 0, 0b1010101];
pub const POWER: Rows = [0b0001000, 0b0101010, 0b1001001, 0b1000001, 0b1000001, 0b0100010, 0b0011100];
pub const STORM: Rows = [0b0011000, 0b0111110, 0b1111111, 0b0001000, 0b0010000, 0b0001000, 0b0010000];

/// Signal bars: 4 bars of heights 2, 3, 5 and 7; the first `level` (0–4) are lit.
pub fn bars(level: usize) -> (Rows, Rows) {
    let heights = [2usize, 3, 5, 7];
    let mut lit = [0u8; 7];
    let mut shape = [0u8; 7];
    for (i, h) in heights.iter().enumerate() {
        let bit = 1u8 << (6 - 2 * i);
        for row in 7 - h..7 {
            shape[row] |= bit;
            if i < level {
                lit[row] |= bit;
            }
        }
    }
    (lit, shape)
}

/// Battery with its 4 inner columns lit by charge.
pub fn battery(percent: u32, nub_lit: bool) -> (Rows, Rows) {
    let cols = ((percent as f32 / 25.0).ceil() as usize).min(4);
    let mut lit = BATTERY;
    for bits in lit[2..5].iter_mut() {
        for c in 0..cols {
            *bits |= 1 << (5 - c);
        }
    }
    let mut shape = lit;
    for row in 0..7 {
        if nub_lit {
            lit[row] |= BATTERY_NUB[row];
        }
        shape[row] |= BATTERY_NUB[row];
    }
    (lit, shape)
}

pub fn or(a: Rows, b: Rows) -> Rows {
    std::array::from_fn(|i| a[i] | b[i])
}

const DOT: f32 = 1.8;
const STEP: f32 = 2.5;
pub const GLYPH: f32 = DOT + 6.0 * STEP;

/// A 7×7 glyph painted in one canvas: `lit` dots in `on`, the rest of `shape` in `dim`.
pub fn glyph(lit: Rows, shape: Rows, on: Rgba, dim: Rgba) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |b: Bounds<gpui::Pixels>, _, window, _| {
            for r in 0..7 {
                for c in 0..7 {
                    let bit = 1u8 << (6 - c);
                    let color = if lit[r] & bit != 0 {
                        on
                    } else if shape[r] & bit != 0 {
                        dim
                    } else {
                        continue;
                    };
                    let o = point(b.origin.x + px(c as f32 * STEP), b.origin.y + px(r as f32 * STEP));
                    window.paint_quad(fill(Bounds::new(o, size(px(DOT), px(DOT))), color).corner_radii(px(DOT / 2.0)));
                }
            }
        },
    )
    .flex_none()
    .size(px(GLYPH))
}

/// Unlit dots of a glyph.
pub fn dim() -> Rgba {
    style::segment_future()
}

// ----- panel pieces --------------------------------------------------------------------------------

pub fn label(text: impl Into<SharedString>, color: Rgba) -> Div {
    div().font_family(style::mono()).text_size(px(style::size::LABEL)).text_color(color).child(text.into())
}

pub fn value(text: impl Into<SharedString>, color: Rgba) -> Div {
    div().font_family(style::mono()).text_size(px(11.0)).text_color(color).child(text.into())
}

/// A row: something on the left (truncated) and something on the right.
pub fn line(left: impl IntoElement, right: impl IntoElement) -> Div {
    div()
        .size_full()
        .px(px(10.0))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(12.0))
        .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().child(left))
        .child(div().flex_none().flex().items_center().gap(px(8.0)).child(right))
}

/// A key: pressed-in (ink) when `active`.
pub fn key(id: impl Into<SharedString>, text: impl Into<SharedString>, active: bool) -> Stateful<Div> {
    div()
        .id(gpui::ElementId::Name(id.into()))
        .flex_none()
        .px(px(10.0))
        .py(px(5.0))
        .rounded(px(style::RADIUS_KEY_SMALL + 3.0))
        .bg(if active { style::text() } else { style::key() })
        .border_1()
        .border_color(style::edge())
        .cursor_pointer()
        .hover(move |s| if active { s } else { s.bg(style::key_hover()) })
        .font_family(style::mono())
        .text_size(px(10.0))
        .text_color(if active { style::bg() } else { style::text() })
        .child(text.into())
}

/// A clickable row.
pub fn button_row(id: impl Into<SharedString>) -> Stateful<Div> {
    div()
        .id(gpui::ElementId::Name(id.into()))
        .size_full()
        .rounded(px(10.0))
        .cursor_pointer()
        .hover(|s| s.bg(style::key_hover()))
}

/// A 1 px rule between groups.
pub fn rule() -> AnyElement {
    div().size_full().flex().items_center().px(px(10.0)).child(div().h(px(1.0)).w_full().bg(style::edge())).into_any_element()
}

/// Capsule segments (6×3, gap 3) with the first `lit` of `n` on.
pub fn segments(n: usize, lit: usize, on: Rgba) -> Div {
    div().flex().gap(px(3.0)).children((0..n).map(move |i| {
        let c = if i + 1 == lit { on } else if i < lit { style::segment_past() } else { style::segment_future() };
        div().w(px(6.0)).h(px(3.0)).rounded(px(1.5)).bg(c)
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signal_bars() {
        let (lit, shape) = bars(2);
        assert_eq!(shape, [0b0000001, 0b0000001, 0b0000101, 0b0000101, 0b0010101, 0b1010101, 0b1010101]);
        assert_eq!(lit, [0, 0, 0, 0, 0b0010000, 0b1010000, 0b1010000]);
    }

    #[test]
    fn battery_fill() {
        let (lit, _) = battery(60, false);
        assert_eq!(lit[3], 0b1111010);
        assert_eq!(battery(0, true).0[3], 0b1000011);
    }

    #[test]
    fn formats() {
        assert_eq!(tokens(850), "850");
        assert_eq!(tokens(12_400), "12.4K");
        assert_eq!(tokens(124_000), "124K");
        assert_eq!(tokens(1_200_000), "1.2M");
    }
}
