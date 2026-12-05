//! The picker's words: English, with the Turkish next to each (one table). Icon-only keys use theirs
//! as the tooltip. Language: OS_LANG ("en" | "tr") or ~/.config/os/settings.json {"lang": "tr"}, as
//! in every app.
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
            let home = std::env::var_os("HOME")?;
            let text = std::fs::read_to_string(std::path::Path::new(&home).join(".config/os/settings.json")).ok()?;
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
        // titles
        "t_open" => ("Open a file", "Dosya aç"),
        "t_open_many" => ("Open files", "Dosyaları aç"),
        "t_folder" => ("Choose a folder", "Klasör seç"),
        "t_save" => ("Save as", "Farklı kaydet"),
        // places
        "places" => ("Places", "Yerler"),
        "drives" => ("Drives", "Sürücüler"),
        "recent" => ("Recent folders", "Son klasörler"),
        "home" => ("Home", "Ev"),
        "desktop" => ("Desktop", "Masaüstü"),
        "documents" => ("Documents", "Belgeler"),
        "downloads" => ("Downloads", "İndirilenler"),
        "pictures" => ("Pictures", "Resimler"),
        "videos" => ("Videos", "Videolar"),
        "music" => ("Music", "Müzik"),
        "root" => ("File system", "Dosya sistemi"),
        // keys
        "up" => ("Up one folder", "Bir üst klasör"),
        "path" => ("Type a path", "Yol yazın"),
        "show_hidden" => ("Show hidden files", "Gizli dosyaları göster"),
        "hide_hidden" => ("Hide hidden files", "Gizli dosyaları gizle"),
        "close" => ("Close", "Kapat"),
        "cancel" => ("Cancel", "Vazgeç"),
        "open" => ("Open", "Aç"),
        "save" => ("Save", "Kaydet"),
        "replace" => ("Replace", "Değiştir"),
        "choose_here" => ("Choose this folder", "Bu klasörü seç"),
        "choose" => ("Choose", "Seç"),
        "clear_filter" => ("Clear the filter", "Süzgeci temizle"),
        // columns
        "name" => ("Name", "Ad"),
        "size" => ("Size", "Boyut"),
        "modified" => ("Modified", "Değiştirilme"),
        // filters
        "f_all" => ("All files", "Tüm dosyalar"),
        "f_video" => ("Videos", "Videolar"),
        "f_audio" => ("Sound", "Ses"),
        "f_image" => ("Pictures", "Resimler"),
        "f_gguf" => ("GGUF models", "GGUF modelleri"),
        // fields and states
        "ph_path" => ("A path, like ~/Videos", "Bir yol, örneğin ~/Videos"),
        "ph_name" => ("File name", "Dosya adı"),
        "file_name" => ("Name", "Ad"),
        "loading" => ("Reading the folder", "Klasör okunuyor"),
        "empty" => ("Nothing here", "Burada bir şey yok"),
        "empty_hint" => ("No file here matches this filter.", "Burada bu süzgece uyan dosya yok."),
        "empty_folder_hint" => ("This folder has no folders inside.", "Bu klasörün içinde klasör yok."),
        "no_match" => ("No name matches", "Eşleşen ad yok"),
        "no_match_hint" => ("Backspace removes a letter, Esc clears the filter.", "Backspace bir harf siler, Esc süzgeci temizler."),
        "unreadable" => ("Can't read this folder", "Bu klasör okunamıyor"),
        "no_folder" => ("No such folder", "Böyle bir klasör yok"),
        "bad_name" => ("That name can't be used", "Bu ad kullanılamaz"),
        "not_matching" => ("This file isn't one of the kinds asked for", "Bu dosya istenen türlerden değil"),
        "exists" => ("already exists. Replace it?", "zaten var. Değiştirilsin mi?"),
        "n_selected" => ("{} selected", "{} seçili"),
        "n_items" => ("{} items", "{} öğe"),
        "filter" => ("Filter", "Süzgeç"),
        _ => (key, key),
    };
    match lang() {
        Lang::En => en,
        Lang::Tr => tr,
    }
}

/// `t(key)` with its `{}` filled.
pub fn tf(key: &'static str, v: impl std::fmt::Display) -> String {
    t(key).replacen("{}", &v.to_string(), 1)
}
