//! The bar's strings (en/tr), its 7×7 dot glyphs and the small pieces its panels are built from.
use crate::i18n::{lang, Lang};
use crate::style;
use gpui::{canvas, div, fill, point, prelude::*, px, size, AnyElement, Bounds, Div, Rgba, SharedString, Stateful};

pub fn t(key: &str) -> &'static str {
    let (en, tr) = match key {
        "network" => ("Network", "Ağ"),
        "effort" => ("Effort", "Efor"),
        "no_net" => ("No network", "Ağ yok"),
        "wired" => ("Wired", "Kablolu"),
        "not_connected" => ("Not connected", "Bağlı değil"),
        "networks" => ("Networks", "Ağlar"),
        "scanning" => ("Scanning…", "Taranıyor…"),
        "rescan" => ("Scan", "Tara"),
        "connecting" => ("Connecting…", "Bağlanıyor…"),
        "connect" => ("Connect", "Bağlan"),
        "connected" => ("Connected", "Bağlı"),
        "saved" => ("Saved", "Kayıtlı"),
        "open_net" => ("Open", "Açık"),
        "none_found" => ("No networks found", "Ağ bulunamadı"),
        "wifi_off" => ("Wi-Fi is off", "Wi-Fi kapalı"),
        "no_adapter" => ("No Wi-Fi adapter", "Wi-Fi adaptörü yok"),
        "net_settings" => ("Network settings", "Ağ ayarları"),
        "password" => ("Password", "Parola"),
        "wifi_on_key" => ("Wi-Fi on", "Wi-Fi açık"),
        "wifi_off_key" => ("Wi-Fi off", "Wi-Fi kapalı"),
        "off" => ("Off", "Kapalı"),
        "on" => ("On", "Açık"),
        "sound" => ("Sound", "Ses"),
        "mute" => ("Mute", "Sessiz"),
        "muted" => ("Muted", "Sessizde"),
        "output" => ("Output", "Çıkış"),
        "microphone" => ("Microphone", "Mikrofon"),
        "sound_settings" => ("Sound settings", "Ses ayarları"),
        "battery" => ("Battery", "Pil"),
        "charging" => ("Charging", "Şarj oluyor"),
        "on_battery" => ("On battery", "Pilde"),
        "plugged" => ("Plugged in", "Fişe takılı"),
        "left" => ("{} left", "{} kaldı"),
        "full_in" => ("Full in {}", "{} sonra dolu"),
        "hours_min" => ("{} h {} min", "{} sa {} dk"),
        "min" => ("{} min", "{} dk"),
        "power_mode" => ("Power mode", "Güç modu"),
        "power-saver" => ("Saver", "Tasarruf"),
        "balanced" => ("Balanced", "Dengeli"),
        "performance" => ("Performance", "Performans"),
        "weather" => ("Weather", "Hava"),
        "updated" => ("Updated {}", "Güncellendi {}"),
        "next_hours" => ("Next 12 hours", "Sonraki 12 saat"),
        "high_low" => ("High {}, low {}", "En yüksek {}, en düşük {}"),
        "sky_clear" => ("Clear", "Açık"),
        "sky_partly" => ("Partly cloudy", "Parçalı bulutlu"),
        "sky_cloudy" => ("Cloudy", "Bulutlu"),
        "sky_fog" => ("Fog", "Sis"),
        "sky_rain" => ("Rain", "Yağmur"),
        "sky_snow" => ("Snow", "Kar"),
        "sky_storm" => ("Storm", "Fırtına"),
        "harness" => ("Harness", "Harness"),
        "model" => ("Model", "Model"),
        "context" => ("Context", "Bağlam"),
        "cost" => ("Session cost", "Oturum maliyeti"),
        "last_turn" => ("Last turn", "Son tur"),
        "new_session" => ("New session", "Yeni oturum"),
        "open_agents" => ("Agents", "Ajanlar"),
        "no_usage" => ("No usage reported yet", "Henüz kullanım bildirilmedi"),
        "power" => ("Power", "Güç"),
        "power_lock" => ("Lock", "Kilitle"),
        "power_suspend" => ("Suspend", "Askıya al"),
        "power_logout" => ("Log out", "Oturumu kapat"),
        "power_reboot" => ("Restart", "Yeniden başlat"),
        "power_poweroff" => ("Shut down", "Bilgisayarı kapat"),
        "power_again" => ("Press again", "Tekrar bas"),
        // The optional modules (bar/bt.rs, bar/meter.rs, bar/more.rs).
        "bluetooth" => ("Bluetooth", "Bluetooth"),
        "bt_on_key" => ("Bluetooth on", "Bluetooth açık"),
        "bt_off_key" => ("Bluetooth off", "Bluetooth kapalı"),
        "bt_switching" => ("Switching…", "Değiştiriliyor…"),
        "bt_devices" => ("Devices", "Cihazlar"),
        "bt_none" => ("No paired devices", "Eşlenmiş cihaz yok"),
        "bt_off" => ("Bluetooth is off", "Bluetooth kapalı"),
        "bt_disconnecting" => ("Disconnecting…", "Bağlantı kesiliyor…"),
        "bt_settings" => ("Bluetooth settings", "Bluetooth ayarları"),
        "bt_no_ctl" => ("bluetoothctl is missing (bluez-utils)", "bluetoothctl yok (bluez-utils)"),
        "meter" => ("System", "Sistem"),
        "meter_tip" => ("Processor {}%, memory {}%", "İşlemci %{}, bellek %{}"),
        "meter_cpu" => ("Processor", "İşlemci"),
        "meter_mem" => ("Memory", "Bellek"),
        "meter_temp" => ("Temperature", "Sıcaklık"),
        "meter_top" => ("Busiest", "En yoğun"),
        "meter_reading" => ("Reading…", "Okunuyor…"),
        "meter_open" => ("Open monitor", "İzleyiciyi aç"),
        "priv_title" => ("In use", "Kullanımda"),
        "priv_camera" => ("Camera", "Kamera"),
        "priv_mute" => ("Mute the microphone", "Mikrofonu kapat"),
        "layout_title" => ("Keyboard layout", "Klavye düzeni"),
        "layout_settings" => ("Keyboard settings", "Klavye ayarları"),
        "upd_title" => ("Update ready", "Güncelleme hazır"),
        "upd_now" => ("Update now", "Şimdi güncelle"),
        "upd_later" => ("Later", "Sonra"),
        "upd_settings" => ("Update settings", "Güncelleme ayarları"),
        "capture" => ("Capture", "Yakala"),
        "cap_tip" => ("Screenshot or recording (right click: modes)", "Ekran görüntüsü ya da kayıt (sağ tık: modlar)"),
        "cap_region" => ("Region", "Bölge"),
        "cap_window" => ("Window", "Pencere"),
        "cap_screen" => ("Screen", "Ekran"),
        "cap_record" => ("Record", "Kaydet"),
        "clip_tip" => ("Clipboard history", "Pano geçmişi"),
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
pub const SUN: Rows = [0b0001000, 0b0100010, 0b0011100, 0b1011101, 0b0011100, 0b0100010, 0b0001000];
pub const MOON: Rows = [0b0011100, 0b0110000, 0b1100000, 0b1100000, 0b1100000, 0b0110000, 0b0011100];
pub const PARTLY: Rows = [0b1010000, 0b0100000, 0b1011100, 0b0111110, 0b1111111, 0b1111111, 0];
pub const CLOUD: Rows = [0, 0b0011000, 0b0111110, 0b1111111, 0b1111111, 0, 0];
pub const FOG: Rows = [0, 0b1111110, 0, 0b0111111, 0, 0b1111110, 0];
pub const RAIN: Rows = [0b0011000, 0b0111110, 0b1111111, 0, 0b1010100, 0b0101010, 0];
pub const SNOW: Rows = [0b0011000, 0b0111110, 0b1111111, 0, 0b0101010, 0, 0b1010101];
pub const POWER: Rows = [0b0001000, 0b0101010, 0b1001001, 0b1000001, 0b1000001, 0b0100010, 0b0011100];
pub const STORM: Rows = [0b0011000, 0b0111110, 0b1111111, 0b0001000, 0b0010000, 0b0001000, 0b0010000];
/// Pencil for the EDIT key: a diagonal pencil, tip at the bottom left.
///
/// . . . . . # .
/// . . . . # # #
/// . . . # # # .
/// . . # # # . .
/// . # # # . . .
/// . # # . . . .
/// # . . . . . .
pub const PENCIL: Rows = [0b0000010, 0b0000111, 0b0001110, 0b0011100, 0b0111000, 0b0110000, 0b1000000];
/// Check mark for the EDIT key in edit mode (done).
///
/// . . . . . . .
/// . . . . . . .
/// . . . . . . #
/// . . . . . # .
/// # . . . # . .
/// . # . # . . .
/// . . # . . . .
pub const CHECK: Rows = [0b0000000, 0b0000000, 0b0000001, 0b0000010, 0b1000100, 0b0101000, 0b0010000];
/// Bell for the notification module (a knob on top, a clapper below).
///
/// . . . # . . .
/// . . # . # . .
/// . # . . . # .
/// . # . . . # .
/// . # . . . # .
/// # # # # # # #
/// . . . # . . .
pub const BELL: Rows = [0b0001000, 0b0010100, 0b0100010, 0b0100010, 0b0100010, 0b1111111, 0b0001000];
/// Lit slash laid over BELL during do not disturb (draw BELL dim behind it).
///
/// # . . . . . .
/// . # . . . . .
/// . . # . . . .
/// . . . # . . .
/// . . . . # . .
/// . . . . . # .
/// . . . . . . #
pub const BELL_SLASH: Rows = [0b1000000, 0b0100000, 0b0010000, 0b0001000, 0b0000100, 0b0000010, 0b0000001];
/// Briefcase for the 'work' workspace: a handle, a body with a clasp.
///
/// . . # # # . .
/// . . # . # . .
/// # # # # # # #
/// # . . . . . #
/// # . . # . . #
/// # . . . . . #
/// # # # # # # #
pub const BRIEFCASE: Rows = [0b0011100, 0b0010100, 0b1111111, 0b1000001, 0b1001001, 0b1000001, 0b1111111];
/// Target (crosshair) for the 'focus' workspace: a ring around a centre dot.
///
/// . . # # # . .
/// . # . . . # .
/// # . . . . . #
/// # . . # . . #
/// # . . . . . #
/// . # . . . # .
/// . . # # # . .
pub const TARGET: Rows = [0b0011100, 0b0100010, 0b1000001, 0b1001001, 0b1000001, 0b0100010, 0b0011100];
/// Four-point sparkle for the 'sparkle' workspace and the digest row.
///
/// . . . # . . .
/// . . . # . . .
/// . . # . # . .
/// # # . . . # #
/// . . # . # . .
/// . . . # . . .
/// . . . # . . .
pub const SPARKLE: Rows = [0b0001000, 0b0001000, 0b0010100, 0b1100011, 0b0010100, 0b0001000, 0b0001000];
/// Gamepad for the 'fun' workspace: a body with a d-pad hole and a button hole.
///
/// . . . . . . .
/// . # # # # # .
/// # . # . . . #
/// # # # . # . #
/// # . # . . . #
/// . # # . # # .
/// . . . . . . .
pub const GAMEPAD: Rows = [0b0000000, 0b0111110, 0b1010001, 0b1110101, 0b1010001, 0b0110110, 0b0000000];
/// The digit 1 in a 5x7 dot font, for a workspace tab without an icon.
///
/// . . . # . . .
/// . . # # . . .
/// . . . # . . .
/// . . . # . . .
/// . . . # . . .
/// . . . # . . .
/// . . # # # . .
/// The digit 2 in a 5x7 dot font, for a workspace tab without an icon.
///
/// . . # # # . .
/// . # . . . # .
/// . . . . . # .
/// . . . . # . .
/// . . . # . . .
/// . . # . . . .
/// . # # # # # .
/// The digit 3 in a 5x7 dot font, for a workspace tab without an icon.
///
/// . # # # # # .
/// . . . . # . .
/// . . . # . . .
/// . . . . # . .
/// . . . . . # .
/// . # . . . # .
/// . . # # # . .
/// The digit 4 in a 5x7 dot font, for a workspace tab without an icon.
///
/// . . . . # . .
/// . . . # # . .
/// . . # . # . .
/// . # . . # . .
/// . # # # # # .
/// . . . . # . .
/// . . . . # . .
/// The digit 5 in a 5x7 dot font, for a workspace tab without an icon.
///
/// . # # # # # .
/// . # . . . . .
/// . # # # # . .
/// . . . . . # .
/// . . . . . # .
/// . # . . . # .
/// . . # # # . .
/// The digit 6 in a 5x7 dot font, for a workspace tab without an icon.
///
/// . . . # # . .
/// . . # . . . .
/// . # . . . . .
/// . # # # # . .
/// . # . . . # .
/// . # . . . # .
/// . . # # # . .
/// The digit 7 in a 5x7 dot font, for a workspace tab without an icon.
///
/// . # # # # # .
/// . . . . . # .
/// . . . . # . .
/// . . . # . . .
/// . . # . . . .
/// . . # . . . .
/// . . # . . . .
/// The digit 8 in a 5x7 dot font, for a workspace tab without an icon.
///
/// . . # # # . .
/// . # . . . # .
/// . # . . . # .
/// . . # # # . .
/// . # . . . # .
/// . # . . . # .
/// . . # # # . .
/// The digit 9 in a 5x7 dot font, for a workspace tab without an icon.
///
/// . . # # # . .
/// . # . . . # .
/// . # . . . # .
/// . . # # # # .
/// . . . . . # .
/// . . . . # . .
/// . . # # . . .
/// The digits 1–9 (index 0 is 1), each a 5×7 font centred in the 7×7 grid.
pub const DIGITS: [Rows; 9] = [
    [0b0001000, 0b0011000, 0b0001000, 0b0001000, 0b0001000, 0b0001000, 0b0011100], // 1
    [0b0011100, 0b0100010, 0b0000010, 0b0000100, 0b0001000, 0b0010000, 0b0111110], // 2
    [0b0111110, 0b0000100, 0b0001000, 0b0000100, 0b0000010, 0b0100010, 0b0011100], // 3
    [0b0000100, 0b0001100, 0b0010100, 0b0100100, 0b0111110, 0b0000100, 0b0000100], // 4
    [0b0111110, 0b0100000, 0b0111100, 0b0000010, 0b0000010, 0b0100010, 0b0011100], // 5
    [0b0001100, 0b0010000, 0b0100000, 0b0111100, 0b0100010, 0b0100010, 0b0011100], // 6
    [0b0111110, 0b0000010, 0b0000100, 0b0001000, 0b0010000, 0b0010000, 0b0010000], // 7
    [0b0011100, 0b0100010, 0b0100010, 0b0011100, 0b0100010, 0b0100010, 0b0011100], // 8
    [0b0011100, 0b0100010, 0b0100010, 0b0011110, 0b0000010, 0b0000100, 0b0011000], // 9
];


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

// Whole pixels, so every dot covers the same pixels (a half-pixel pitch rounds dots to 1 or 2 px).
const DOT: f32 = 2.0;
const STEP: f32 = 3.0;
pub const GLYPH: f32 = DOT + 6.0 * STEP;

/// A 7×7 glyph painted in one canvas: `lit` dots in `on`, the rest of `shape` in `dim`.
pub fn glyph(lit: Rows, shape: Rows, on: Rgba, dim: Rgba) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |b: Bounds<gpui::Pixels>, _, window, _| {
            // Snap the origin to a device pixel so the grid doesn't straddle pixels.
            let s = window.scale_factor();
            let snap = |v: gpui::Pixels| px((f32::from(v) * s).round() / s);
            let (x0, y0) = (snap(b.origin.x), snap(b.origin.y));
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
                    let o = point(x0 + px(c as f32 * STEP), y0 + px(r as f32 * STEP));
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

/// A counter: its icon, the bare number to its right (no word). The card's type tag's icon size and gap,
/// the label's mono; every count in the shell is one of these.
pub fn count_chip(ic: os_ui::icons::Icon, n: usize, ink: Rgba) -> Div {
    div().flex().flex_none().items_center().gap(px(CHIP_GAP)).child(os_ui::icons::icon(ic, CHIP_ICON, ink)).child(label(chip_text(n), ink))
}

/// A chip's text: the bare number, never a word.
pub fn chip_text(n: usize) -> String {
    n.to_string()
}

/// The chips a row of counts shows: those above 0, in order.
pub fn shown_counts(counts: &[(os_ui::icons::Icon, usize)]) -> Vec<(os_ui::icons::Icon, usize)> {
    counts.iter().copied().filter(|(_, n)| *n > 0).collect()
}

/// Several counters in a row, the chips a `line`'s right gap apart; none when every count is 0.
pub fn count_chips(counts: &[(os_ui::icons::Icon, usize)], ink: Rgba) -> Div {
    div().flex().items_center().gap(px(8.0)).children(shown_counts(counts).into_iter().map(|(i, n)| count_chip(i, n, ink)))
}

/// A count chip's icon size and the gap to its number (the type tag's).
pub const CHIP_ICON: f32 = 11.0;
pub const CHIP_GAP: f32 = 4.0;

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
        // A left side too long for the row ends in an ellipsis (it was cut mid-letter).
        .child(div().flex_1().min_w_0().truncate().child(left))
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

/// A dropdown's icon key (the history's undo and redo, the card's and the shelf's keys): a square
/// key with a line icon, its words as a tooltip; dimmed and inert unless `on`.
pub fn icon_key(id: impl Into<SharedString>, ic: os_ui::icons::Icon, words: &'static str, on: bool) -> Stateful<Div> {
    icon_key_tip(id, ic, t(words), on)
}

/// `icon_key` with its tooltip already in words (a string of the shell's i18n.rs, not the bar's).
pub fn icon_key_tip(id: impl Into<SharedString>, ic: os_ui::icons::Icon, tip: &'static str, on: bool) -> Stateful<Div> {
    div()
        .id(gpui::ElementId::Name(id.into()))
        .flex_none()
        .size(px(ICON_KEY))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(style::RADIUS_PANEL))
        .border_1()
        .border_color(style::edge())
        .bg(style::key())
        .tooltip(os_ui::icons::tip(tip))
        .child(os_ui::icons::icon(ic, 13.0, if on { style::text() } else { style::faint() }))
        .when(on, |d| d.cursor_pointer().hover(|s| s.bg(style::key_hover())))
}

/// An icon key's side.
pub const ICON_KEY: f32 = 26.0;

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
    fn a_count_chip_is_an_icon_and_a_bare_number() {
        use os_ui::icons::Icon;
        assert_eq!(chip_text(12), "12");
        assert!(chip_text(1).chars().all(|c| c.is_ascii_digit()), "no word beside the number");
        assert_eq!(shown_counts(&[(Icon::AppWindow, 0), (Icon::Grid, 3), (Icon::Pin, 1)]), vec![(Icon::Grid, 3), (Icon::Pin, 1)]);
    }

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
    fn dot_glyphs_fit_seven_bits_and_are_not_empty() {
        let named: [(&str, Rows); 8] = [
            ("PENCIL", PENCIL),
            ("CHECK", CHECK),
            ("BELL", BELL),
            ("BELL_SLASH", BELL_SLASH),
            ("BRIEFCASE", BRIEFCASE),
            ("TARGET", TARGET),
            ("SPARKLE", SPARKLE),
            ("GAMEPAD", GAMEPAD),
        ];
        let digits: Vec<(String, Rows)> = DIGITS.iter().enumerate().map(|(i, d)| (format!("DIGITS[{i}]"), *d)).collect();
        for (name, rows) in named.iter().map(|(n, r)| (n.to_string(), *r)).chain(digits) {
            assert!(rows.iter().all(|r| r & 0x80 == 0), "{name} uses bits above the low 7");
            assert!(rows.iter().any(|r| *r != 0), "{name} is empty");
        }
    }

    #[test]
    fn formats() {
        assert_eq!(tokens(850), "850");
        assert_eq!(tokens(12_400), "12.4K");
        assert_eq!(tokens(124_000), "124K");
        assert_eq!(tokens(1_200_000), "1.2M");
    }
}
