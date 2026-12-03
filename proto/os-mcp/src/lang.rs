//! Language checks: which language a text reads as (stopword ratio over fixed en/tr lists), and the
//! `LANG: en|tr` line that ends render_ui and create_deck results.
use crate::paths::ui_lang;

const EN: &[&str] = &[
    "the", "and", "of", "to", "in", "is", "it", "for", "on", "with", "as", "at", "by", "this", "that", "from", "are",
    "was", "be", "or", "an", "not", "but", "have", "has", "you", "your", "we", "our", "they", "their", "will", "can",
    "all", "more", "new", "up", "out", "about", "into", "than", "then", "there", "what", "when", "which", "who", "how",
    "its", "if", "no", "so", "do", "per", "last", "next", "week", "today", "now", "time",
];

const TR: &[&str] = &[
    "ve", "bir", "bu", "da", "de", "ile", "için", "çok", "daha", "gibi", "ama", "olarak", "ne", "var", "yok", "her",
    "şu", "mi", "mı", "mu", "mü", "kadar", "sonra", "önce", "göre", "değil", "ise", "ya", "veya", "hem", "ki", "şimdi",
    "bugün", "yarın", "dün", "hafta", "ay", "yıl", "saat", "toplam", "son", "yeni", "iyi", "az", "üzere", "olan", "oldu",
    "olur", "ayrıca", "ancak", "çünkü", "nasıl", "neden", "hangi", "burada", "orada", "tüm", "bütün", "haftalık", "günlük",
];

/// "en" or "tr" when the text clearly reads as one of them; None when it is too short to tell.
pub fn detect(text: &str) -> Option<&'static str> {
    let (mut en, mut tr) = (0usize, 0usize);
    for w in text.split(|c: char| !c.is_alphabetic()).filter(|w| !w.is_empty()) {
        let w = w.to_lowercase();
        if EN.contains(&w.as_str()) {
            en += 1;
        }
        if TR.contains(&w.as_str()) || w.chars().any(|c| "çğışöü".contains(c)) {
            tr += 1;
        }
    }
    let total = en + tr;
    if total < 3 {
        return None;
    }
    if en * 10 > total * 7 {
        Some("en")
    } else if tr * 10 > total * 7 {
        Some("tr")
    } else {
        None
    }
}

/// `LANG ...` lint when the text reads as the other language than the UI's.
pub fn lint(text: &str) -> Option<String> {
    let ui = ui_lang();
    detect(text).filter(|l| *l != ui).map(|l| format!("LANG text reads {l}; the UI language is {ui}"))
}

/// The line every render_ui and create_deck result ends with.
pub fn footer() -> String {
    format!("LANG: {}", ui_lang())
}

/// Uppercase for labels. Turkish maps i→İ and ı→I first (os_ui's i18n rule; os-mcp links no GPUI).
pub fn upper(s: &str, lang: &str) -> String {
    if lang == "tr" {
        s.chars().map(|c| match c {
            'i' => 'İ',
            'ı' => 'I',
            c => c,
        }).collect::<String>().to_uppercase()
    } else {
        s.to_uppercase()
    }
}

/// The label of a narrative beat (hook, tension, evidence, turn, close) in a deck's language, uppercased.
/// None for anything that is not a beat.
pub fn beat_label(beat: &str, lang: &str) -> Option<String> {
    const BEATS: &[(&str, &str, &str)] = &[
        ("hook", "hook", "kanca"),
        ("tension", "tension", "gerilim"),
        ("evidence", "evidence", "kanıt"),
        ("turn", "turn", "dönüş"),
        ("close", "close", "kapanış"),
    ];
    let (_, en, tr) = BEATS.iter().find(|(key, _, _)| *key == beat.trim().to_lowercase())?;
    Some(upper(if lang == "tr" { tr } else { en }, lang))
}

#[cfg(test)]
mod tests {
    #[test]
    fn detects_both_languages() {
        assert_eq!(super::detect("Bu hafta toplam satış çok iyi oldu"), Some("tr"));
        assert_eq!(super::detect("The week was better than the last one"), Some("en"));
        assert_eq!(super::detect("CPU 12%"), None);
    }

    #[test]
    fn turkish_uppercase_keeps_the_dots() {
        assert_eq!(super::upper("bilgi ılık", "tr"), "BİLGİ ILIK");
        assert_eq!(super::upper("bilgi", "en"), "BILGI");
        assert_eq!(super::beat_label("Tension", "tr").as_deref(), Some("GERİLİM"));
        assert_eq!(super::beat_label("evidence", "tr").as_deref(), Some("KANIT"));
        assert_eq!(super::beat_label("hook", "en").as_deref(), Some("HOOK"));
        assert_eq!(super::beat_label("intro", "en"), None);
    }
}
