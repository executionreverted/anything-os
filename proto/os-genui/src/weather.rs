//! WMO weather codes (Open-Meteo's `weather_code`) as words and line icons, for the `weather` and
//! `weather_icon` binding filters: {{current.weather_code|weather}} -> Overcast / Kapalı,
//! {{current.weather_code|weather_icon}} -> cloud (an Icon name of the OS set); and the OS's own dot
//! glyphs for them, which a Glyph draws from its `weather` code (glyph.rs).
use crate::text::Lang;

/// (first code, last code, English, Turkish, icon) per WMO group.
const CODES: &[(u32, u32, &str, &str, &str)] = &[
    (0, 0, "Clear", "Açık", "sun"),
    (1, 1, "Mostly clear", "Az bulutlu", "cloud-sun"),
    (2, 2, "Partly cloudy", "Parçalı bulutlu", "cloud-sun"),
    (3, 3, "Overcast", "Kapalı", "cloud"),
    (45, 48, "Fog", "Sisli", "cloud-fog"),
    (51, 57, "Drizzle", "Çisenti", "cloud-drizzle"),
    (61, 65, "Rain", "Yağmurlu", "cloud-rain"),
    (66, 67, "Freezing rain", "Dondurucu yağmur", "cloud-rain"),
    (71, 77, "Snow", "Karlı", "cloud-snow"),
    (80, 82, "Showers", "Sağanak", "cloud-rain"),
    (85, 86, "Snow showers", "Kar sağanağı", "cloud-snow"),
    (95, 95, "Thunderstorm", "Gök gürültülü", "cloud-lightning"),
    (96, 99, "Hail storm", "Dolu fırtınası", "cloud-lightning"),
];

fn group(code: f64) -> Option<&'static (u32, u32, &'static str, &'static str, &'static str)> {
    let c = code.round();
    (c >= 0.0).then(|| CODES.iter().find(|(lo, hi, ..)| (*lo..=*hi).contains(&(c as u32)))).flatten()
}

/// The condition a WMO code names, in the UI language.
pub fn word(code: f64, lang: Lang) -> Option<&'static str> {
    group(code).map(|g| if lang == Lang::Tr { g.3 } else { g.2 })
}

/// The line icon for a WMO code.
pub fn icon(code: f64) -> Option<&'static str> {
    group(code).map(|g| g.4)
}

/// The weather glyphs: 7 × 7 dots drawn by hand, as the bar's dot glyphs are (os-shell bar/dotlogo.rs).
/// `#` is a lit dot.
pub const SUN: [&str; 7] = ["...#...", ".#...#.", "..###..", "#.###.#", "..###..", ".#...#.", "...#..."];
pub const NIGHT: [&str; 7] = ["..###..", ".###...", "###....", "###....", "###....", ".###...", "..###.."];
pub const CLOUD: [&str; 7] = [".......", "..##...", ".####..", ".#####.", "#######", ".#####.", "......."];
/// The sun behind a cloud (mostly clear, partly cloudy).
pub const SUN_CLOUD: [&str; 7] = ["....#.#", ".....#.", "..##.#.", ".####.#", "#######", ".#####.", "......."];
/// The moon behind a cloud.
pub const NIGHT_CLOUD: [&str; 7] = ["....##.", "...##..", "..###..", ".####..", "#######", ".#####.", "......."];
pub const RAIN: [&str; 7] = ["..##...", ".####..", "#######", ".......", ".#.#.#.", "#.#.#..", "......."];
pub const SNOW: [&str; 7] = ["..##...", ".####..", "#######", ".......", "#.#.#.#", ".......", ".#.#.#."];
pub const STORM: [&str; 7] = ["..##...", ".####..", "#######", "...#...", "..##...", "...#...", "..#...."];
pub const FOG: [&str; 7] = [".......", "#####..", ".......", ".######", ".......", "#####..", "......."];

/// The glyph of a WMO code (`day` false: the night's clear and partly cloudy skies).
pub fn glyph(code: f64, day: bool) -> Option<[&'static str; 7]> {
    let c = group(code)?.0;
    Some(match c {
        0 if day => SUN,
        0 => NIGHT,
        1 | 2 if day => SUN_CLOUD,
        1 | 2 => NIGHT_CLOUD,
        3 => CLOUD,
        45 => FOG,
        51 | 61 | 66 | 80 => RAIN,
        71 | 85 => SNOW,
        _ => STORM,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_code_has_a_glyph_of_seven_by_seven_dots() {
        for (lo, hi, ..) in CODES {
            for code in [*lo, *hi] {
                for day in [true, false] {
                    let g = glyph(code as f64, day).unwrap_or_else(|| panic!("{code}"));
                    assert!(g.iter().all(|r| r.chars().count() == 7), "{code}");
                    assert!(g.iter().map(|r| r.matches('#').count()).sum::<usize>() >= 8, "{code}: at least eight dots");
                }
            }
        }
        assert_eq!(glyph(0.0, true), Some(SUN));
        assert_eq!(glyph(0.0, false), Some(NIGHT));
        assert_eq!(glyph(2.0, false), Some(NIGHT_CLOUD));
        assert_eq!(glyph(63.0, false), Some(RAIN), "rain is rain by night too");
        assert_eq!(glyph(75.0, true), Some(SNOW));
        assert_eq!(glyph(96.0, true), Some(STORM));
        assert_eq!(glyph(48.0, true), Some(FOG));
        assert_eq!(glyph(42.0, true), None);
    }

    #[test]
    fn codes_name_conditions_and_icons() {
        assert_eq!(word(3.0, Lang::Tr), Some("Kapalı"));
        assert_eq!(word(63.0, Lang::En), Some("Rain"));
        assert_eq!(icon(0.0), Some("sun"));
        assert_eq!(icon(97.0), Some("cloud-lightning"));
        assert_eq!(word(42.0, Lang::En), None);
        for (_, _, _, _, name) in CODES {
            assert!(crate::icon::by_name(name).is_some(), "{name} is not in the icon set");
        }
    }
}
