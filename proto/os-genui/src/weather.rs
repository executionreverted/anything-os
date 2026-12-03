//! WMO weather codes (Open-Meteo's `weather_code`) as words and line icons, for the `weather` and
//! `weather_icon` binding filters: {{current.weather_code|weather}} -> Overcast / Kapalı,
//! {{current.weather_code|weather_icon}} -> cloud (an Icon name of the OS set).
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

#[cfg(test)]
mod tests {
    use super::*;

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
