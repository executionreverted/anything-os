//! UI strings: English, with the Turkish next to each (one table). Icon-only keys use theirs as the
//! tooltip. Language: OS_LANG ("en" | "tr") or ~/.config/os/settings.json {"lang": "tr"}.
use std::sync::OnceLock;

#[derive(Clone, Copy, PartialEq)]
pub enum Lang {
    En,
    Tr,
}

static LANG: OnceLock<Lang> = OnceLock::new();

pub fn lang() -> Lang {
    *LANG.get_or_init(|| {
        let from_env = std::env::var("OS_LANG").ok().filter(|s| !s.is_empty());
        let from_file = || {
            let text = std::fs::read_to_string(crate::fsops::home().join(".config/os/settings.json")).ok()?;
            let v: serde_json::Value = serde_json::from_str(&text).ok()?;
            v["lang"].as_str().map(str::to_string)
        };
        match from_env.or_else(from_file).as_deref() {
            Some(l) if l.starts_with("tr") => Lang::Tr,
            _ => Lang::En,
        }
    })
}

pub fn t(key: &'static str) -> &'static str {
    let (en, tr) = match key {
        "prev" => ("Previous", "Önceki"),
        "next" => ("Next", "Sonraki"),
        "zoom_in" => ("Zoom in", "Yakınlaştır"),
        "zoom_out" => ("Zoom out", "Uzaklaştır"),
        "fit" => ("Fit", "Sığdır"),
        "actual" => ("Actual size", "Gerçek boyut"),
        "rotate_left" => ("Rotate left", "Sola döndür"),
        "rotate_right" => ("Rotate right", "Sağa döndür"),
        "info" => ("Info", "Bilgi"),
        "wallpaper" => ("Set as wallpaper", "Duvar kağıdı yap"),
        "trash" => ("Move to trash", "Çöpe taşı"),
        "ask" => ("Ask the agent", "Ajana sor"),
        "open" => ("Open", "Aç"),
        "edit" => ("Edit picture", "Resmi düzenle"),
        "ph_ask" => ("What is in this image?", "Bu resimde ne var?"),
        "ask_about" => ("Ask about", "Sor:"),
        "empty" => ("No pictures here", "Burada resim yok"),
        "empty_hint" => ("Open a picture or a folder, or drop one here", "Bir resim ya da klasör açın veya buraya bırakın"),
        "pictures" => ("Pictures", "Resimler"),
        "opening" => ("Opening", "Açılıyor"),
        "cant_open" =>("Can't open this picture", "Bu resim açılamıyor"),
        "trashed" => ("Moved to trash. Ctrl+Z puts it back", "Çöpe taşındı. Ctrl+Z geri getirir"),
        "restored" => ("Put back", "Geri getirildi"),
        "wallpaper_set" => ("Set as wallpaper", "Duvar kağıdı yapıldı"),
        "sent_agent" => ("Sent to the agent", "Ajana gönderildi"),
        _ => (key, key),
    };
    match lang() {
        Lang::En => en,
        Lang::Tr => tr,
    }
}
