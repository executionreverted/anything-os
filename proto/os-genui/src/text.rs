//! Language-aware text helpers shared by the renderer and the binding filters.

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Lang {
    #[default]
    En,
    Tr,
}

/// Real uppercase, for the `upper` binding filter and initials. Turkish maps i -> İ and ı -> I first.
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

/// Sentence case for labels: the first letter capital (Turkish: i -> İ), the rest as written.
pub fn sentence(s: &str, lang: Lang) -> String {
    let mut chars = s.chars();
    let Some(first) = chars.next() else { return String::new() };
    let head = match (first, lang) {
        ('i', Lang::Tr) => "İ".to_string(),
        ('ı', _) => "I".to_string(),
        (c, _) => c.to_uppercase().to_string(),
    };
    head + chars.as_str()
}

/// Short weekday names, Monday first.
pub(crate) fn weekdays(lang: Lang) -> [&'static str; 7] {
    match lang {
        Lang::En => ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"],
        Lang::Tr => ["Pzt", "Sal", "Çar", "Per", "Cum", "Cmt", "Paz"],
    }
}

/// Short month names, January first.
pub(crate) fn months(lang: Lang) -> [&'static str; 12] {
    match lang {
        Lang::En => ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"],
        Lang::Tr => ["Oca", "Şub", "Mar", "Nis", "May", "Haz", "Tem", "Ağu", "Eyl", "Eki", "Kas", "Ara"],
    }
}

/// A span of seconds relative to now (positive = past): Now, 5 min ago, In 2 h / Şimdi, 5 dk önce, 2 sa sonra.
pub(crate) fn relative(secs: i64, lang: Lang) -> String {
    let a = secs.unsigned_abs();
    if a < 60 {
        return match lang {
            Lang::En => "Now",
            Lang::Tr => "Şimdi",
        }
        .to_string();
    }
    let (n, unit) = if a < 3600 { (a / 60, 0) } else if a < 86_400 { (a / 3600, 1) } else { (a / 86_400, 2) };
    let units = match lang {
        Lang::En => ["min", "h", "d"],
        Lang::Tr => ["dk", "sa", "gün"],
    };
    let u = units[unit];
    match (lang, secs >= 0) {
        (Lang::En, true) => format!("{n} {u} ago"),
        (Lang::En, false) => format!("In {n} {u}"),
        (Lang::Tr, true) => format!("{n} {u} önce"),
        (Lang::Tr, false) => format!("{n} {u} sonra"),
    }
}

/// Time left until a moment, in minutes rounded up: In 2 h 05 min / 2 sa 05 dk sonra, In 3 d 04 h /
/// 3 gün 04 sa sonra, In 12 min / 12 dk sonra. Under a minute (or past) it is Now / Şimdi.
pub(crate) fn countdown(secs: i64, lang: Lang) -> String {
    if secs <= 0 {
        return word(Word::Now, lang).to_string();
    }
    let mins = (secs + 59) / 60;
    let (d, h, m) = (mins / 1440, mins % 1440 / 60, mins % 60);
    let units = match lang {
        Lang::En => ["d", "h", "min"],
        Lang::Tr => ["gün", "sa", "dk"],
    };
    let span = if d > 0 {
        format!("{d} {} {h:02} {}", units[0], units[1])
    } else if h > 0 {
        format!("{h} {} {m:02} {}", units[1], units[2])
    } else {
        format!("{m} {}", units[2])
    };
    match lang {
        Lang::En => format!("In {span}"),
        Lang::Tr => format!("{span} sonra"),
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
    CantOpen,
    Lap,
    NoLaps,
    NoRuns,
    Choose,
    AllDay,
}

pub(crate) fn word(w: Word, lang: Lang) -> &'static str {
    match (w, lang) {
        (Word::Now, Lang::En) => "Now",
        (Word::Now, Lang::Tr) => "Şimdi",
        (Word::Today, Lang::En) => "Today",
        (Word::Today, Lang::Tr) => "Bugün",
        (Word::Days, Lang::En) => "d",
        (Word::Days, Lang::Tr) => "gün",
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
        (Word::Minutes, Lang::En) => "min",
        (Word::Minutes, Lang::Tr) => "dk",
        (Word::Nothing, Lang::En) => "Nothing here yet",
        (Word::Nothing, Lang::Tr) => "Henüz bir şey yok",
        (Word::Choose, Lang::En) => "Choose",
        (Word::Choose, Lang::Tr) => "Seç",
        (Word::AllDay, Lang::En) => "All day",
        (Word::AllDay, Lang::Tr) => "Tüm gün",
        (Word::CantOpen, Lang::En) => "Can't open",
        (Word::CantOpen, Lang::Tr) => "Açılamadı",
        (Word::Lap, Lang::En) => "Lap",
        (Word::Lap, Lang::Tr) => "Tur",
        (Word::NoLaps, Lang::En) => "Laps show here while it runs",
        (Word::NoLaps, Lang::Tr) => "Turlar çalışırken burada görünür",
        (Word::NoRuns, Lang::En) => "Press play to start",
        (Word::NoRuns, Lang::Tr) => "Başlamak için oynata bas",
    }
}

/// A Timer's finished runs of the day and their minutes: 3 today, 75 min / Bugün 3, 75 dk.
pub(crate) fn runs_line(n: usize, mins: i64, lang: Lang) -> String {
    match lang {
        Lang::En => format!("{n} today, {mins} min"),
        Lang::Tr => format!("Bugün {n}, {mins} dk"),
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
        assert_eq!(countdown(2 * 3600 + 5 * 60, Lang::En), "In 2 h 05 min");
        assert_eq!(countdown(2 * 3600 + 5 * 60, Lang::Tr), "2 sa 05 dk sonra");
        // Rounded up to the minute: 2 h 4 min 30 s still has part of the fifth minute to go.
        assert_eq!(countdown(2 * 3600 + 4 * 60 + 30, Lang::En), "In 2 h 05 min");
        assert_eq!(countdown(3 * 86_400 + 4 * 3600, Lang::Tr), "3 gün 04 sa sonra");
        assert_eq!(countdown(12 * 60, Lang::En), "In 12 min");
        assert_eq!(countdown(0, Lang::Tr), "Şimdi");
    }

    #[test]
    fn sentence_capitalises_the_first_letter() {
        assert_eq!(sentence("bilgi", Lang::Tr), "Bilgi");
        assert_eq!(sentence("iyi", Lang::Tr), "İyi");
        assert_eq!(sentence("iyi", Lang::En), "Iyi");
        assert_eq!(sentence("CPU load", Lang::En), "CPU load");
    }

    #[test]
    fn turkish_dotted_i() {
        assert_eq!(upper("bilgi", Lang::Tr), "BİLGİ");
        assert_eq!(upper("ılık", Lang::Tr), "ILIK");
        assert_eq!(upper("bilgi", Lang::En), "BILGI");
    }
}
