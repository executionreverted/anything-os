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
        "back" => ("BACK", "GERİ"),
        "obsidian" => ("OPEN IN OBSIDIAN", "OBSIDIAN'DA AÇ"),
        "close" => ("CLOSE", "KAPAT"),
        "backlinks" => ("LINKED FROM", "BAĞLANTI VERENLER"),
        "missing" => ("No such note yet. Press the new-file key to write it.", "Böyle bir not yok. Yazmak için yeni dosya tuşuna bas."),
        "create" => ("WRITE THIS NOTE", "BU NOTU YAZ"),
        "empty" => ("This note is empty.", "Bu not boş."),
        "no_vault" => ("There is no notes vault yet.", "Henüz bir not kasası yok."),
        "usage" => ("usage: os-note <note path or name>", "kullanım: os-note <not yolu veya adı>"),
        "title" => ("Note", "Not"),
        _ => return None,
    })
}

/// Translated string for `key`; unknown keys return the key itself.
pub fn t(key: &'static str) -> &'static str {
    match pair(key) {
        Some((en, tr)) => {
            if lang() == Lang::Tr {
                tr
            } else {
                en
            }
        }
        None => key,
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_key_has_both_languages() {
        for k in ["back", "obsidian", "close", "backlinks", "missing", "create", "empty", "no_vault", "usage", "title"] {
            let (en, tr) = super::pair(k).unwrap_or_else(|| panic!("{k}"));
            assert!(!en.is_empty() && !tr.is_empty(), "{k}");
        }
    }
}
