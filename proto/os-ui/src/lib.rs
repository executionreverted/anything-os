//! os-ui: the shared look of the LLM-first OS. Every core app (shell, terminal, files, settings)
//! uses these colors, materials, springs, fonts and the dot-matrix glyphs so they read as one system.
pub mod barmods;
pub mod chrome;
pub mod dither;
pub mod dotmatrix;
pub mod edit;
pub mod fit;
#[cfg(target_os = "linux")]
pub mod fswatch;
pub mod icons;
pub mod input;
pub mod keyfield;
pub mod kit;
pub mod look;
pub mod md;
pub mod mascot;
pub mod motion;
pub mod perf;
pub mod plates;
pub mod powermode;
pub mod reveal;
pub mod style;
pub mod textmenu;
pub mod theme_file;
pub mod turns;

/// Sentence case for display: the first letter capital, the rest as written. The old all-caps
/// label style is gone; names, paths and other data are shown as they are.
pub fn sentence(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

#[cfg(test)]
mod sentence_tests {
    use super::sentence;

    #[test]
    fn first_letter_only() {
        assert_eq!(sentence("hello World"), "Hello World");
        assert_eq!(sentence("Already"), "Already");
        assert_eq!(sentence(""), "");
        assert_eq!(sentence("12 km/h"), "12 km/h");
    }
}
