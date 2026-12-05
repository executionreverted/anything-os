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
        "back" => ("Back", "Geri"),
        "obsidian" => ("Open in Obsidian", "Obsidian'da aç"),
        "close" => ("Close", "Kapat"),
        "backlinks" => ("Linked from", "Bağlantı verenler"),
        "missing" => ("No such note yet", "Böyle bir not yok"),
        "missing_hint" => ("Writing it adds the file to your vault", "Yazınca dosya kasana eklenir"),
        "create" => ("Write this note", "Bu notu yaz"),
        "empty" => ("This note is empty", "Bu not boş"),
        "empty_hint" => ("Write in it there; it shows here as you save", "Orada yaz; kaydettikçe burada görünür"),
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
        for k in ["back", "obsidian", "close", "backlinks", "missing", "missing_hint", "create", "empty", "empty_hint", "no_vault", "usage", "title"] {
            let (en, tr) = super::pair(k).unwrap_or_else(|| panic!("{k}"));
            assert!(!en.is_empty() && !tr.is_empty(), "{k}");
        }
    }
}
