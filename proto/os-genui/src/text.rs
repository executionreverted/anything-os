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

/// Time left until a moment, in minutes rounded up: IN 2 H 05 MIN / 2 SA 05 DK SONRA, IN 3 D 04 H /
/// 3 GÜN 04 SA SONRA, IN 12 MIN / 12 DK SONRA. Under a minute (or past) it is NOW / ŞİMDİ.
pub(crate) fn countdown(secs: i64, lang: Lang) -> String {
    if secs <= 0 {
        return word(Word::Now, lang).to_string();
    }
    let mins = (secs + 59) / 60;
    let (d, h, m) = (mins / 1440, mins % 1440 / 60, mins % 60);
    let units = match lang {
        Lang::En => ["D", "H", "MIN"],
        Lang::Tr => ["GÜN", "SA", "DK"],
    };
    let span = if d > 0 {
        format!("{d} {} {h:02} {}", units[0], units[1])
    } else if h > 0 {
        format!("{h} {} {m:02} {}", units[1], units[2])
    } else {
        format!("{m} {}", units[2])
    };
    match lang {
        Lang::En => format!("IN {span}"),
        Lang::Tr => format!("{span} SONRA"),
    }
}

/// Short words the renderer draws itself.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Word {
    Now,
    Today,
    Days,
    Previous,
    Next,
    Play,
    Pause,
    Start,
    Reset,
    Save,
    Update,
    Minutes,
    Nothing,
}

pub(crate) fn word(w: Word, lang: Lang) -> &'static str {
    match (w, lang) {
        (Word::Now, Lang::En) => "NOW",
        (Word::Now, Lang::Tr) => "ŞİMDİ",
        (Word::Today, Lang::En) => "TODAY",
        (Word::Today, Lang::Tr) => "BUGÜN",
        (Word::Days, Lang::En) => "D",
        (Word::Days, Lang::Tr) => "GÜN",
        (Word::Previous, Lang::En) => "Previous",
        (Word::Previous, Lang::Tr) => "Önceki",
        (Word::Next, Lang::En) => "Next",
        (Word::Next, Lang::Tr) => "Sonraki",
        (Word::Play, Lang::En) => "Play",
        (Word::Play, Lang::Tr) => "Çal",
        (Word::Pause, Lang::En) => "Pause",
        (Word::Pause, Lang::Tr) => "Duraklat",
        (Word::Start, Lang::En) => "Start",
        (Word::Start, Lang::Tr) => "Başlat",
        (Word::Reset, Lang::En) => "Reset",
        (Word::Reset, Lang::Tr) => "Sıfırla",
        (Word::Save, Lang::En) => "Save",
        (Word::Save, Lang::Tr) => "Kaydet",
        (Word::Update, Lang::En) => "Update",
        (Word::Update, Lang::Tr) => "Güncelle",
        (Word::Minutes, Lang::En) => "MIN",
        (Word::Minutes, Lang::Tr) => "DK",
        (Word::Nothing, Lang::En) => "Nothing here yet",
        (Word::Nothing, Lang::Tr) => "Henüz bir şey yok",
    }
}

/// One-letter weekday heads for a month grid, Monday first.
pub(crate) fn weekday_initials(lang: Lang) -> [&'static str; 7] {
    match lang {
        Lang::En => ["M", "T", "W", "T", "F", "S", "S"],
        Lang::Tr => ["P", "S", "Ç", "P", "C", "C", "P"],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn countdown_reads_like_a_sentence() {
        assert_eq!(countdown(2 * 3600 + 5 * 60, Lang::En), "IN 2 H 05 MIN");
        assert_eq!(countdown(2 * 3600 + 5 * 60, Lang::Tr), "2 SA 05 DK SONRA");
        // Rounded up to the minute: 2 h 4 min 30 s still has part of the fifth minute to go.
        assert_eq!(countdown(2 * 3600 + 4 * 60 + 30, Lang::En), "IN 2 H 05 MIN");
        assert_eq!(countdown(3 * 86_400 + 4 * 3600, Lang::Tr), "3 GÜN 04 SA SONRA");
        assert_eq!(countdown(12 * 60, Lang::En), "IN 12 MIN");
        assert_eq!(countdown(0, Lang::Tr), "ŞİMDİ");
    }

    #[test]
    fn turkish_dotted_i() {
        assert_eq!(upper("bilgi", Lang::Tr), "BİLGİ");
        assert_eq!(upper("ılık", Lang::Tr), "ILIK");
        assert_eq!(upper("bilgi", Lang::En), "BILGI");
    }
}
