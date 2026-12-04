//! UI string table. Code is English; every user-visible string goes through `t(key)`.
//! Icon-only controls use their string as the tooltip. Labels are uppercase mono (Turkish-aware);
//! names and placeholders the user reads as prose stay in sentence case.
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
        // Places
        "places" => ("PLACES", "YERLER"),
        "drives" => ("DRIVES", "SÜRÜCÜLER"),
        "home" => ("Home", "Ev"),
        "desktop" => ("Desktop", "Masaüstü"),
        "documents" => ("Documents", "Belgeler"),
        "downloads" => ("Downloads", "İndirilenler"),
        "pictures" => ("Pictures", "Resimler"),
        "videos" => ("Videos", "Videolar"),
        "music" => ("Music", "Müzik"),
        "artifacts" => ("Artifacts", "Eserler"),
        "recent" => ("Recent", "Son kullanılanlar"),
        "trash" => ("Trash", "Çöp kutusu"),
        "root" => ("Computer", "Bilgisayar"),
        // Toolbar tooltips
        "back" => ("BACK", "GERİ"),
        "forward" => ("FORWARD", "İLERİ"),
        "up" => ("PARENT FOLDER", "ÜST KLASÖR"),
        "search" => ("SEARCH", "ARA"),
        "view_list" => ("LIST VIEW", "LİSTE GÖRÜNÜMÜ"),
        "view_grid" => ("GRID VIEW", "IZGARA GÖRÜNÜMÜ"),
        "sort" => ("SORT", "SIRALA"),
        "hidden_files" => ("HIDDEN FILES", "GİZLİ DOSYALAR"),
        "preview" => ("QUICK LOOK", "HIZLI BAKIŞ"),
        "key_space" => ("SPACE", "BOŞLUK"),
        "agent" => ("AGENT", "AJAN"),
        "more" => ("MORE", "DAHA FAZLA"),
        "path" => ("PATH", "YOL"),
        "search_names" => ("SEARCHING NAMES, TAB FOR CONTENTS", "ADLARDA ARANIYOR, İÇERİK İÇİN TAB"),
        "search_content" => ("SEARCHING CONTENTS, TAB FOR NAMES", "İÇERİKTE ARANIYOR, ADLAR İÇİN TAB"),
        "close_search" => ("CLOSE SEARCH", "ARAMAYI KAPAT"),
        "in" => ("in", "içinde:"),
        // Placeholders
        "ph_path" => ("Type a path", "Bir yol yazın"),
        "ph_rename" => ("Name", "Ad"),
        "ph_search" => ("Search names", "Adlarda ara"),
        "ph_ask" => ("Ask the agent", "Ajana sorun"),
        // Columns and details
        "name" => ("NAME", "AD"),
        "size" => ("SIZE", "BOYUT"),
        "modified" => ("MODIFIED", "DEĞİŞTİRİLME"),
        "mime" => ("MIME TYPE", "MIME TÜRÜ"),
        "kind" => ("KIND", "TÜR"),
        "created" => ("CREATED", "OLUŞTURULMA"),
        "accessed" => ("OPENED", "AÇILMA"),
        "permissions" => ("PERMISSIONS", "İZİNLER"),
        "owner" => ("OWNER", "SAHİP"),
        "opens_with" => ("OPENS WITH", "AÇAN UYGULAMA"),
        "link_to" => ("LINK TO", "BAĞLANTI"),
        "selection" => ("SELECTION", "SEÇİM"),
        "items_word" => ("ITEMS", "ÖĞE"),
        "empty_file" => ("EMPTY FILE", "BOŞ DOSYA"),
        "truncated" => ("(TRUNCATED)", "(KISALTILDI)"),
        "no_access" => ("NO ACCESS", "ERİŞİM YOK"),
        "dimensions" => ("DIMENSIONS", "ÇÖZÜNÜRLÜK"),
        "just_now" => ("JUST NOW", "AZ ÖNCE"),
        "ago_min" => ("{} MIN AGO", "{} DK ÖNCE"),
        "ago_hour" => ("{} H AGO", "{} SA ÖNCE"),
        "ago_day" => ("{} D AGO", "{} GÜN ÖNCE"),
        // Counts
        "n_items" => ("{} ITEMS", "{} ÖĞE"),
        "n_items_short" => ("{} ITEMS", "{} ÖĞE"),
        "n_files" => ("{} FILES", "{} DOSYA"),
        "n_folders" => ("{} FOLDERS", "{} KLASÖR"),
        "n_entries" => ("{} ENTRIES", "{} GİRDİ"),
        "n_lines" => ("FIRST {} LINES", "İLK {} SATIR"),
        "n_of_m_selected" => ("{} SELECTED", "{} SEÇİLİ"),
        "in_clipboard" => ("{} IN CLIPBOARD", "PANODA {}"),
        "limit" => ("FIRST {} SHOWN", "İLK {} GÖSTERİLİYOR"),
        // Kinds
        "k_folder" => ("FOLDER", "KLASÖR"),
        "k_text" => ("TEXT", "METİN"),
        "k_pdf" => ("PDF", "PDF"),
        "k_image" => ("IMAGE", "GÖRSEL"),
        "k_video" => ("VIDEO", "VİDEO"),
        "k_audio" => ("AUDIO", "SES"),
        "k_code" => ("CODE", "KOD"),
        "k_archive" => ("ARCHIVE", "ARŞİV"),
        "k_exec" => ("PROGRAM", "PROGRAM"),
        "k_other" => ("FILE", "DOSYA"),
        "k_binary" => ("BINARY", "İKİLİ DOSYA"),
        // Menus
        "m_open" => ("OPEN", "AÇ"),
        "m_open_with" => ("OPEN WITH", "BİRLİKTE AÇ"),
        "m_reveal" => ("SHOW IN FOLDER", "KLASÖRDE GÖSTER"),
        "m_terminal" => ("OPEN TERMINAL HERE", "BURADA TERMİNAL AÇ"),
        "m_copy" => ("COPY", "KOPYALA"),
        "m_cut" => ("CUT", "KES"),
        "m_paste" => ("PASTE", "YAPIŞTIR"),
        "m_copy_path" => ("COPY PATH", "YOLU KOPYALA"),
        "m_rename" => ("RENAME", "YENİDEN ADLANDIR"),
        "m_new_folder" => ("NEW FOLDER", "YENİ KLASÖR"),
        "m_new_file" => ("NEW FILE", "YENİ DOSYA"),
        "m_trash" => ("MOVE TO TRASH", "ÇÖPE TAŞI"),
        "m_restore" => ("RESTORE", "GERİ YÜKLE"),
        "m_delete_forever" => ("DELETE FOREVER", "KALICI OLARAK SİL"),
        "m_empty_trash" => ("EMPTY TRASH", "ÇÖPÜ BOŞALT"),
        "m_hidden" => ("SHOW HIDDEN FILES", "GİZLİ DOSYALARI GÖSTER"),
        "m_undo" => ("UNDO", "GERİ AL"),
        "m_attach" => ("ADD TO ORB", "ORB'A EKLE"),
        "m_ask" => ("ASK ABOUT THIS", "BUNU SOR"),
        "m_summarize" => ("SUMMARIZE", "ÖZETLE"),
        "m_organize" => ("ORGANIZE THIS FOLDER", "BU KLASÖRÜ DÜZENLE"),
        "m_ai_rename" => ("RENAME WITH AI", "YZ İLE ADLANDIR"),
        "no_apps" => ("NO OTHER APP, OPEN", "BAŞKA UYGULAMA YOK, AÇ"),
        // Dialogs
        "confirm_delete" => ("DELETE FOREVER? THIS CAN'T BE UNDONE", "KALICI OLARAK SİLİNSİN Mİ? GERİ ALINAMAZ"),
        "confirm_empty" => ("EMPTY THE TRASH?", "ÇÖP KUTUSU BOŞALTILSIN MI?"),
        "cant_undo" => ("Everything in the trash is deleted for good.", "Çöp kutusundaki her şey kalıcı olarak silinir."),
        "delete" => ("DELETE", "SİL"),
        "cancel" => ("CANCEL", "VAZGEÇ"),
        "conflict" => ("ALREADY THERE", "ZATEN VAR"),
        "skip" => ("SKIP", "ATLA"),
        "replace" => ("REPLACE", "DEĞİŞTİR"),
        "keep_both" => ("KEEP BOTH", "İKİSİNİ DE TUT"),
        "ask_about" => ("ASK ABOUT", "SOR"),
        // Empty states
        "empty" => ("EMPTY FOLDER", "BOŞ KLASÖR"),
        "no_match" => ("NOTHING MATCHES", "EŞLEŞEN YOK"),
        "trash_empty" => ("THE TRASH IS EMPTY", "ÇÖP KUTUSU BOŞ"),
        "cant_read" => ("CAN'T READ THIS FOLDER", "BU KLASÖR OKUNAMIYOR"),
        "loading" => ("READING", "OKUNUYOR"),
        "search_hint" => ("TYPE TO SEARCH THIS FOLDER AND BELOW", "BU KLASÖRDE VE ALTINDA ARAMAK İÇİN YAZIN"),
        "searching" => ("SEARCHING", "ARANIYOR"),
        "no_results" => ("NO RESULTS", "SONUÇ YOK"),
        // Status
        "opening" => ("OPENING", "AÇILIYOR"),
        "opening_n" => ("OPENING {} FILES", "{} DOSYA AÇILIYOR"),
        "copied_n" => ("{} COPIED, CTRL V TO PASTE", "{} KOPYALANDI, YAPIŞTIRMAK İÇİN CTRL V"),
        "cut_n" => ("{} CUT, CTRL V TO MOVE", "{} KESİLDİ, TAŞIMAK İÇİN CTRL V"),
        "copied_path" => ("PATH COPIED", "YOL KOPYALANDI"),
        "copied_done" => ("{} COPIED", "{} KOPYALANDI"),
        "moved_done" => ("{} MOVED", "{} TAŞINDI"),
        "copying_n" => ("COPYING {}", "{} KOPYALANIYOR"),
        "moving_n" => ("MOVING {}", "{} TAŞINIYOR"),
        "trashed_n" => ("{} MOVED TO TRASH, CTRL Z UNDOES", "{} ÇÖPE TAŞINDI, CTRL Z GERİ ALIR"),
        "restored_n" => ("{} RESTORED", "{} GERİ YÜKLENDİ"),
        "deleted_n" => ("{} DELETED", "{} SİLİNDİ"),
        "trash_emptied" => ("TRASH EMPTIED", "ÇÖP BOŞALTILDI"),
        "undone" => ("UNDONE", "GERİ ALINDI"),
        "nothing_to_undo" => ("NOTHING TO UNDO", "GERİ ALINACAK BİR ŞEY YOK"),
        "canceled" => ("CANCELED", "İPTAL EDİLDİ"),
        "busy" => ("WAIT FOR THE CURRENT COPY", "SÜREN KOPYALAMAYI BEKLEYİN"),
        "into_itself" => ("can't go inside itself", "kendi içine taşınamaz"),
        "restore_first" => ("RESTORE IT FIRST", "ÖNCE GERİ YÜKLEYİN"),
        "sent_agent" => ("SENT TO THE AGENT", "AJANA GÖNDERİLDİ"),
        "attached_n" => ("{} ADDED TO THE ORB", "{} ORB'A EKLENDİ"),
        "renamed" => ("RENAMED", "YENİDEN ADLANDIRILDI"),
        "error" => ("ERROR", "HATA"),
        "exists" => ("NAME ALREADY EXISTS", "BU AD ZATEN VAR"),
        "bad_name" => ("INVALID NAME", "GEÇERSİZ AD"),
        "no_such" => ("NOT FOUND", "BULUNAMADI"),
        "no_udisks" => ("MOUNTING NEEDS UDISKS2", "BAĞLAMAK İÇİN UDISKS2 GEREKLİ"),
        "new_folder_name" => ("New folder", "Yeni klasör"),
        "new_file_name" => ("New file.txt", "Yeni dosya.txt"),
        _ => (key, key),
    };
    match lang() {
        Lang::En => en,
        Lang::Tr => tr,
    }
}

/// `t(key)` with `{}` filled in. A count of exactly 1 takes the key's singular form where English
/// has one (Turkish counts are singular already).
pub fn tf(key: &'static str, arg: impl std::fmt::Display) -> String {
    let arg = arg.to_string();
    let text = match (arg.as_str(), lang()) {
        ("1", Lang::En) => singular(key).unwrap_or_else(|| t(key)),
        _ => t(key),
    };
    text.replacen("{}", &arg, 1)
}

fn singular(key: &str) -> Option<&'static str> {
    Some(match key {
        "n_items" | "n_items_short" => "{} ITEM",
        "n_files" => "{} FILE",
        "n_folders" => "{} FOLDER",
        "n_entries" => "{} ENTRY",
        _ => return None,
    })
}

/// The word after a big count: ITEM for one, ITEMS otherwise.
pub fn items_word(n: usize) -> &'static str {
    match (n, lang()) {
        (1, Lang::En) => "ITEM",
        _ => t("items_word"),
    }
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

#[cfg(test)]
mod tests {
    #[test]
    fn every_used_key_has_both_languages() {
        // Keys that reach `t` from the code; an unknown key falls through as itself.
        let src: String = ["main.rs", "menu.rs", "panel.rs", "ui.rs", "fsops.rs", "places.rs", "jobs.rs"]
            .iter()
            .map(|f| std::fs::read_to_string(format!("{}/src/{f}", env!("CARGO_MANIFEST_DIR"))).unwrap())
            .collect();
        let mut missing = Vec::new();
        for (i, _) in src.match_indices('"') {
            let rest = &src[i + 1..];
            let Some(end) = rest.find('"') else { continue };
            let key = &rest[..end];
            let looks_like_key = key.len() > 1 && key.chars().all(|c| c.is_ascii_lowercase() || c == '_') && key.contains('_');
            let prefixed = ["m_", "k_", "ph_", "n_"].iter().any(|p| key.starts_with(p));
            if (looks_like_key || prefixed) && super::t(Box::leak(key.to_string().into_boxed_str())) == key {
                missing.push(key.to_string());
            }
        }
        missing.sort();
        missing.dedup();
        // Non-UI identifiers that look like keys.
        missing.retain(|k| !["os_text_input", "files_json", "search_mode"].contains(&k.as_str()));
        assert!(missing.is_empty(), "keys without strings: {missing:?}");
    }

    #[test]
    fn a_count_of_one_is_singular() {
        if super::lang() != super::Lang::En {
            return;
        }
        assert_eq!(super::tf("n_items", 1), "1 ITEM");
        assert_eq!(super::tf("n_items", 2), "2 ITEMS");
        assert_eq!(super::tf("n_files", 1), "1 FILE");
        assert_eq!(super::tf("n_folders", 0), "0 FOLDERS");
        assert_eq!(super::tf("n_entries", 1), "1 ENTRY");
        assert_eq!(super::items_word(1), "ITEM");
        assert_eq!(super::items_word(3), "ITEMS");
    }
}
