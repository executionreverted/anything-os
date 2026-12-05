//! What dictation reads from ~/.config/os/settings.json (Settings writes it):
//!   "dictation_language"  a code from lang.rs or "auto"; missing = the UI language
//!   "dictation_model"     a catalog id, or "custom"; missing = catalog::DEFAULT
//!   "dictation_custom"    the path of the custom model file (used when the model is "custom")
//! The server reads it on every request, so a change in Settings applies to the next dictation.
//! This crate has no dependencies, so the few top-level strings are read by a small JSON scanner.
use crate::catalog;
use crate::lang;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Dictation {
    pub language: Option<String>,
    pub model: Option<String>,
    pub custom: Option<PathBuf>,
}

pub fn path(home: &Path) -> PathBuf {
    home.join(".config/os/settings.json")
}

/// The dictation settings of a settings.json text (anything unreadable is "not set").
pub fn parse(text: &str) -> Dictation {
    Dictation {
        language: top_level_string(text, "dictation_language"),
        model: top_level_string(text, "dictation_model"),
        custom: top_level_string(text, "dictation_custom").filter(|p| !p.is_empty()).map(PathBuf::from),
    }
}

pub fn load(home: &Path) -> Dictation {
    std::fs::read_to_string(path(home)).map(|t| parse(&t)).unwrap_or_default()
}

impl Dictation {
    /// The language to transcribe; `ui` is the UI language's code.
    pub fn language(&self, ui: &str) -> &'static str {
        lang::resolve(self.language.as_deref(), ui)
    }

    /// Whether the model is the user's own file.
    pub fn is_custom(&self) -> bool {
        self.model.as_deref() == Some("custom")
    }

    /// The model file to use: the custom file, or the catalog model if it is downloaded. None when the
    /// chosen one is not there (the file is not checked here beyond existing).
    pub fn model_path(&self, home: &Path) -> Option<PathBuf> {
        if self.is_custom() {
            return self.custom.clone().filter(|p| p.is_file());
        }
        let m = catalog::chosen(self.model.as_deref());
        m.installed(home).then(|| m.path(home))
    }
}

/// The string value of `key` among the top-level members of a JSON object (None for any other kind
/// of value, a missing key or a document that is not an object).
pub fn top_level_string(text: &str, key: &str) -> Option<String> {
    let b = text.as_bytes();
    let (mut i, mut depth) = (0, 0usize);
    let skip_ws = |i: &mut usize| {
        while *i < b.len() && b[*i].is_ascii_whitespace() {
            *i += 1;
        }
    };
    while i < b.len() {
        match b[i] {
            b'{' | b'[' => {
                depth += 1;
                i += 1;
            }
            b'}' | b']' => {
                depth = depth.saturating_sub(1);
                i += 1;
            }
            b'"' => {
                let (s, next) = string_at(text, i)?;
                i = next;
                if depth == 1 {
                    let mut j = i;
                    skip_ws(&mut j);
                    if b.get(j) == Some(&b':') {
                        j += 1;
                        skip_ws(&mut j);
                        if s == key {
                            return (b.get(j) == Some(&b'"')).then(|| string_at(text, j)).flatten().map(|(v, _)| v);
                        }
                    }
                }
            }
            _ => i += 1,
        }
    }
    None
}

/// The string starting at the quote at `i` and the index after its closing quote.
fn string_at(text: &str, i: usize) -> Option<(String, usize)> {
    let mut out = String::new();
    let mut chars = text[i + 1..].char_indices();
    while let Some((o, c)) = chars.next() {
        match c {
            '"' => return Some((out, i + 1 + o + 1)),
            '\\' => match chars.next()?.1 {
                'n' => out.push('\n'),
                't' => out.push('\t'),
                'r' => out.push('\r'),
                'b' => out.push('\u{8}'),
                'f' => out.push('\u{c}'),
                'u' => {
                    let hex: String = (0..4).filter_map(|_| chars.next().map(|(_, c)| c)).collect();
                    out.push(u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32).unwrap_or('\u{fffd}'));
                }
                other => out.push(other),
            },
            c => out.push(c),
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_settings_are_read_from_the_top_level_only() {
        let text = r#"{
  "theme": "dark",
  "nested": { "dictation_language": "de", "dictation_model": "tiny-q5_1" },
  "list": ["dictation_language", "fr"],
  "dictation_language": "tr",
  "dictation_model": "custom",
  "dictation_custom": "/mnt/usb/My \"best\" ggml-small.bin"
}"#;
        let d = parse(text);
        assert_eq!(d.language.as_deref(), Some("tr"));
        assert_eq!(d.model.as_deref(), Some("custom"));
        assert_eq!(d.custom, Some(PathBuf::from("/mnt/usb/My \"best\" ggml-small.bin")));
        assert!(d.is_custom());
    }

    #[test]
    fn missing_or_odd_values_are_not_set() {
        assert_eq!(parse("{}"), Dictation::default());
        assert_eq!(parse(""), Dictation::default());
        assert_eq!(parse("not json"), Dictation::default());
        assert_eq!(parse(r#"{"dictation_language": 5, "dictation_custom": ""}"#), Dictation::default());
        assert_eq!(parse(r#"{"dictation_language": "ç"}"#).language.as_deref(), Some("ç"));
    }

    #[test]
    fn the_language_comes_from_the_setting() {
        assert_eq!(parse(r#"{"dictation_language": "ja"}"#).language("tr"), "ja");
        assert_eq!(parse(r#"{"dictation_language": "auto"}"#).language("tr"), "auto");
        // Not set, or not a language: the UI language.
        assert_eq!(parse("{}").language("tr"), "tr");
        assert_eq!(parse(r#"{"dictation_language": "xx"}"#).language("en"), "en");
    }

    #[test]
    fn the_model_is_the_custom_file_or_a_downloaded_catalog_model() {
        let home = std::env::temp_dir().join(format!("os-stt-settings-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).unwrap();
        let custom = home.join("mine.bin");
        let d = Dictation { model: Some("custom".into()), custom: Some(custom.clone()), ..Default::default() };
        assert_eq!(d.model_path(&home), None);
        std::fs::write(&custom, b"x").unwrap();
        assert_eq!(d.model_path(&home), Some(custom));
        // A catalog model counts once it is whole on disk.
        let m = catalog::chosen(None);
        assert_eq!(Dictation::default().model_path(&home), None);
        std::fs::create_dir_all(m.path(&home).parent().unwrap()).unwrap();
        std::fs::File::create(m.path(&home)).unwrap().set_len(m.size).unwrap();
        assert_eq!(Dictation::default().model_path(&home), Some(m.path(&home)));
        let _ = std::fs::remove_dir_all(&home);
    }
}
