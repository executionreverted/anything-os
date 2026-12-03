//! UI string table. Code is English; every user-visible string goes through `t(key)`.
//! Language: OS_LANG env ("en" | "tr") or ~/.config/os/settings.json {"lang": "tr"}; default English.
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
            let path = crate::fsops::home().join(".config/os/settings.json");
            let text = std::fs::read_to_string(path).ok()?;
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
        "files" => ("FILES", "DOSYALAR"),
        "places" => ("PLACES", "YERLER"),
        "home" => ("HOME", "EV"),
        "desktop" => ("DESKTOP", "MASAÜSTÜ"),
        "documents" => ("DOCUMENTS", "BELGELER"),
        "downloads" => ("DOWNLOADS", "İNDİRİLENLER"),
        "artifacts" => ("ARTIFACTS", "ESERLER"),
        "attic" => ("ATTIC", "TAVAN ARASI"),
        "root" => ("ROOT", "KÖK"),
        "list" => ("LIST", "LİSTE"),
        "grid" => ("GRID", "IZGARA"),
        "items" => ("{} ITEMS", "{} ÖĞE"),
        "item_one" => ("1 ITEM", "1 ÖĞE"),
        "name" => ("NAME", "AD"),
        "size" => ("SIZE", "BOYUT"),
        "modified" => ("MODIFIED", "DEĞİŞTİRİLME"),
        "hidden" => ("HIDDEN", "GİZLİ"),
        "on" => ("ON", "AÇIK"),
        "off" => ("OFF", "KAPALI"),
        "filter" => ("FILTER", "SÜZGEÇ"),
        "empty" => ("EMPTY FOLDER", "BOŞ KLASÖR"),
        "no_match" => ("NOTHING MATCHES", "EŞLEŞEN YOK"),
        "cant_read" => ("CAN'T READ THIS FOLDER", "BU KLASÖR OKUNAMIYOR"),
        "folder" => ("FOLDER", "KLASÖR"),
        // Context menu
        "m_open" => ("OPEN", "AÇ"),
        "m_terminal" => ("OPEN TERMINAL HERE", "BURADA TERMİNAL AÇ"),
        "m_copy_path" => ("COPY PATH", "YOLU KOPYALA"),
        "m_rename" => ("RENAME", "YENİDEN ADLANDIR"),
        "m_new_folder" => ("NEW FOLDER", "YENİ KLASÖR"),
        "m_ask" => ("ASK AGENT ABOUT THIS", "AJANA BUNU SOR"),
        "m_attach" => ("ADD TO ORB", "ORB'A EKLE"),
        "m_attic" => ("MOVE TO ATTIC", "TAVAN ARASINA TAŞI"),
        // Status messages
        "copied" => ("PATH COPIED", "YOL KOPYALANDI"),
        "sent_agent" => ("SENT TO THE AGENT", "AJANA GÖNDERİLDİ"),
        "attached_orb" => ("ADDED TO THE ORB", "ORB'A EKLENDİ"),
        "moved_attic" => ("MOVED TO ATTIC", "TAVAN ARASINA TAŞINDI"),
        "opening" => ("OPENING", "AÇILIYOR"),
        "renamed" => ("RENAMED", "YENİDEN ADLANDIRILDI"),
        "error" => ("ERROR", "HATA"),
        "exists" => ("NAME ALREADY EXISTS", "BU AD ZATEN VAR"),
        "bad_name" => ("INVALID NAME", "GEÇERSİZ AD"),
        "new_folder_name" => ("New folder", "Yeni klasör"),
        // Detail panel
        "details" => ("DETAILS", "AYRINTILAR"),
        "created" => ("CREATED", "OLUŞTURULMA"),
        "permissions" => ("PERMISSIONS", "İZİNLER"),
        "path_copy" => ("PATH · CLICK TO COPY", "YOL · KOPYALAMAK İÇİN TIKLA"),
        "items_word" => ("ITEMS", "ÖĞE"),
        "empty_file" => ("EMPTY FILE", "BOŞ DOSYA"),
        "k_ask" => ("ASK AGENT", "AJANA SOR"),
        "k_attach" => ("ADD TO ORB", "ORB'A EKLE"),
        "k_folder" => ("FOLDER", "KLASÖR"),
        "k_text" => ("TEXT", "METİN"),
        "k_image" => ("IMAGE", "GÖRSEL"),
        "k_code" => ("CODE", "KOD"),
        "k_archive" => ("ARCHIVE", "ARŞİV"),
        "k_exec" => ("EXECUTABLE", "ÇALIŞTIRILABİLİR"),
        "k_other" => ("FILE", "DOSYA"),
        "rename_hint" => ("ENTER SAVE · ESC CANCEL", "ENTER KAYDET · ESC İPTAL"),
        _ => (key, key),
    };
    match lang() {
        Lang::En => en,
        Lang::Tr => tr,
    }
}

pub fn tf(key: &'static str, arg: impl std::fmt::Display) -> String {
    t(key).replacen("{}", &arg.to_string(), 1)
}

/// Uppercase that respects the UI language (Turkish: i -> İ, ı -> I).
pub trait Upper {
    fn upper(&self) -> String;
}

impl Upper for str {
    fn upper(&self) -> String {
        if lang() == Lang::Tr {
            self.chars()
                .map(|c| match c {
                    'i' => "İ".to_string(),
                    'ı' => "I".to_string(),
                    c => c.to_uppercase().to_string(),
                })
                .collect()
        } else {
            self.to_uppercase()
        }
    }
}
