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
