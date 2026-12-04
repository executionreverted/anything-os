//! UI string table. Code is English; every user-visible string goes through `t(key)`.
//! Language: OS_LANG env ("en" | "tr") or ~/.config/os/settings.json {"lang": "tr"}; default English.
use std::sync::OnceLock;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Lang {
    En,
    Tr,
}

static LANG: OnceLock<Lang> = OnceLock::new();

pub fn lang() -> Lang {
    *LANG.get_or_init(|| {
        let from_env = std::env::var("OS_LANG").ok().filter(|s| !s.is_empty());
        let from_file = || {
            let home = std::env::var_os("HOME").map(std::path::PathBuf::from)?;
            let text = std::fs::read_to_string(home.join(".config/os/settings.json")).ok()?;
            let v: serde_json::Value = serde_json::from_str(&text).ok()?;
            v["lang"].as_str().map(str::to_string)
        };
        match from_env.or_else(from_file).as_deref() {
            Some(l) if l.starts_with("tr") => Lang::Tr,
            _ => Lang::En,
        }
    })
}

fn pair(key: &str) -> Option<(&'static str, &'static str)> {
    Some(match key {
        "close" => ("CLOSE", "KAPAT"),
        "pin" => ("PIN TO KEEP", "SAKLAMAK İÇİN SABİTLE"),
        "unpin" => ("UNPIN", "SABİTLEMEYİ KALDIR"),
        "files" => ("SHOW IN FILES", "DOSYALAR'DA GÖSTER"),
        "copy" => ("COPY MARKDOWN", "MARKDOWN'I KOPYALA"),
        "copied" => ("COPIED", "KOPYALANDI"),
        "updated" => ("UPDATED", "GÜNCELLENDİ"),
        "today" => ("TODAY", "BUGÜN"),
        "gone" => ("This document is no longer there.", "Bu belge artık yok."),
        "usage" => ("usage: os-scroll <artifact-id>", "kullanım: os-scroll <artifact-id>"),
        "title" => ("Scroll", "Parşömen"),
        _ => return None,
    })
}

/// Translated string for `key`; unknown keys return the key itself.
pub fn t(key: &'static str) -> &'static str {
    match pair(key) {
        Some((en, tr)) => if lang() == Lang::Tr { tr } else { en },
        None => key,
    }
}

pub fn months_short() -> [&'static str; 12] {
    match lang() {
        Lang::En => ["JAN", "FEB", "MAR", "APR", "MAY", "JUN", "JUL", "AUG", "SEP", "OCT", "NOV", "DEC"],
        Lang::Tr => ["OCA", "ŞUB", "MAR", "NİS", "MAY", "HAZ", "TEM", "AĞU", "EYL", "EKİ", "KAS", "ARA"],
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_key_has_both_languages() {
        for k in ["close", "pin", "unpin", "files", "copy", "copied", "updated", "today", "gone", "usage", "title"] {
            let (en, tr) = super::pair(k).unwrap_or_else(|| panic!("{k}"));
            assert!(!en.is_empty() && !tr.is_empty(), "{k}");
        }
    }
}
