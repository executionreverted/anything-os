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
        "prev" => ("PREVIOUS", "ÖNCEKİ"),
        "next" => ("NEXT", "SONRAKİ"),
        "zoom_in" => ("ZOOM IN", "YAKINLAŞTIR"),
        "zoom_out" => ("ZOOM OUT", "UZAKLAŞTIR"),
        "fit" => ("FIT", "SIĞDIR"),
        "actual" => ("ACTUAL SIZE", "GERÇEK BOYUT"),
        "rotate_left" => ("ROTATE LEFT", "SOLA DÖNDÜR"),
        "rotate_right" => ("ROTATE RIGHT", "SAĞA DÖNDÜR"),
        "info" => ("INFO", "BİLGİ"),
        "wallpaper" => ("SET AS WALLPAPER", "DUVAR KAĞIDI YAP"),
        "trash" => ("MOVE TO TRASH", "ÇÖPE TAŞI"),
        "ask" => ("ASK THE AGENT", "AJANA SOR"),
        "open" => ("OPEN", "AÇ"),
        "ph_ask" => ("What is in this image?", "Bu resimde ne var?"),
        "ask_about" => ("ASK ABOUT", "SOR:"),
        "empty" => ("No pictures here", "Burada resim yok"),
        "empty_hint" => ("Open a picture or a folder, or drop one here", "Bir resim ya da klasör açın veya buraya bırakın"),
        "cant_open" => ("Can't open this picture", "Bu resim açılamıyor"),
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
