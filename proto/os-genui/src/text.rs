//! Language-aware text helpers shared by the renderer and the binding filters.

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Lang {
    #[default]
    En,
    Tr,
}

/// Uppercase for labels. Turkish maps i -> İ and ı -> I before the default mapping.
pub fn upper(s: &str, lang: Lang) -> String {
    match lang {
        Lang::En => s.to_uppercase(),
        Lang::Tr => s
            .chars()
            .map(|c| match c {
                'i' => "İ".to_string(),
                'ı' => "I".to_string(),
                c => c.to_uppercase().to_string(),
            })
            .collect(),
    }
}

/// Short weekday names, Monday first.
pub(crate) fn weekdays(lang: Lang) -> [&'static str; 7] {
    match lang {
        Lang::En => ["MON", "TUE", "WED", "THU", "FRI", "SAT", "SUN"],
        Lang::Tr => ["PZT", "SAL", "ÇAR", "PER", "CUM", "CMT", "PAZ"],
    }
}

/// Short month names, January first.
pub(crate) fn months(lang: Lang) -> [&'static str; 12] {
    match lang {
        Lang::En => ["JAN", "FEB", "MAR", "APR", "MAY", "JUN", "JUL", "AUG", "SEP", "OCT", "NOV", "DEC"],
        Lang::Tr => ["OCA", "ŞUB", "MAR", "NİS", "MAY", "HAZ", "TEM", "AĞU", "EYL", "EKİ", "KAS", "ARA"],
    }
}

/// A span of seconds relative to now (positive = past): NOW, 5 MIN AGO, IN 2 H / ŞİMDİ, 5 DK ÖNCE, 2 SA SONRA.
pub(crate) fn relative(secs: i64, lang: Lang) -> String {
    let a = secs.unsigned_abs();
    if a < 60 {
        return match lang {
            Lang::En => "NOW",
            Lang::Tr => "ŞİMDİ",
        }
        .to_string();
    }
    let (n, unit) = if a < 3600 { (a / 60, 0) } else if a < 86_400 { (a / 3600, 1) } else { (a / 86_400, 2) };
    let units = match lang {
        Lang::En => ["MIN", "H", "D"],
        Lang::Tr => ["DK", "SA", "GÜN"],
    };
    let u = units[unit];
    match (lang, secs >= 0) {
        (Lang::En, true) => format!("{n} {u} AGO"),
        (Lang::En, false) => format!("IN {n} {u}"),
        (Lang::Tr, true) => format!("{n} {u} ÖNCE"),
        (Lang::Tr, false) => format!("{n} {u} SONRA"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn turkish_dotted_i() {
        assert_eq!(upper("bilgi", Lang::Tr), "BİLGİ");
        assert_eq!(upper("ılık", Lang::Tr), "ILIK");
        assert_eq!(upper("bilgi", Lang::En), "BILGI");
    }
}
