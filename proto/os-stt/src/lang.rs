//! The languages dictation speaks: the ten most spoken ones plus Turkish, German, Japanese and
//! Indonesian, and "auto" (whisper picks from the first seconds; only multilingual models can).
//! The setting is "dictation_language" in settings.json; without it dictation follows the UI language.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Language {
    /// whisper's code (ISO 639-1).
    pub code: &'static str,
    pub name: &'static str,
    /// Small and base models are poor at it: suggestions start at the small model.
    pub hard: bool,
}

pub const AUTO: &str = "auto";

/// In the order Settings lists them: the ten most spoken first.
pub const LANGUAGES: [Language; 14] = [
    Language { code: "en", name: "English", hard: false },
    Language { code: "zh", name: "Mandarin Chinese", hard: false },
    Language { code: "hi", name: "Hindi", hard: true },
    Language { code: "es", name: "Spanish", hard: false },
    Language { code: "fr", name: "French", hard: false },
    Language { code: "ar", name: "Arabic", hard: true },
    Language { code: "bn", name: "Bengali", hard: true },
    Language { code: "pt", name: "Portuguese", hard: false },
    Language { code: "ru", name: "Russian", hard: false },
    Language { code: "ur", name: "Urdu", hard: true },
    Language { code: "tr", name: "Turkish", hard: false },
    Language { code: "de", name: "German", hard: false },
    Language { code: "ja", name: "Japanese", hard: false },
    Language { code: "id", name: "Indonesian", hard: false },
];

pub fn find(code: &str) -> Option<&'static Language> {
    LANGUAGES.iter().find(|l| l.code == code)
}

/// A code the engine accepts: a language above, or "auto".
pub fn is_valid(code: &str) -> bool {
    code == AUTO || find(code).is_some()
}

/// Every code the command line and the socket accept (the languages and "auto").
pub fn codes() -> Vec<&'static str> {
    LANGUAGES.iter().map(|l| l.code).chain([AUTO]).collect()
}

/// The language to transcribe: the setting when it names one, else the UI language when dictation
/// speaks it, else English.
pub fn resolve(setting: Option<&str>, ui: &str) -> &'static str {
    let pick = |c: &str| if c == AUTO { Some(AUTO) } else { find(c).map(|l| l.code) };
    setting.map(str::trim).and_then(pick).or_else(|| find(ui).map(|l| l.code)).unwrap_or("en")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ten_most_spoken_and_the_owners_come_first() {
        let names: Vec<&str> = LANGUAGES.iter().map(|l| l.name).collect();
        assert_eq!(&names[..10], ["English", "Mandarin Chinese", "Hindi", "Spanish", "French", "Arabic", "Bengali", "Portuguese", "Russian", "Urdu"]);
        assert_eq!(&names[10..], ["Turkish", "German", "Japanese", "Indonesian"]);
        assert!(codes().contains(&"auto") && is_valid("tr") && !is_valid("xx"));
    }

    #[test]
    fn the_setting_beats_the_ui_language_which_beats_english() {
        assert_eq!(resolve(Some("de"), "tr"), "de");
        assert_eq!(resolve(Some("auto"), "tr"), "auto");
        assert_eq!(resolve(None, "tr"), "tr");
        assert_eq!(resolve(Some("klingon"), "tr"), "tr");
        assert_eq!(resolve(None, "xx"), "en");
        assert_eq!(resolve(Some(""), ""), "en");
    }
}
