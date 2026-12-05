//! UI string table. Code is English; every user-visible string goes through `t(key)`.
//! Icon-only controls use their string as the tooltip. Labels are mono, sentence case;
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
        "places" => ("Places", "Yerler"),
        "drives" => ("Drives", "Sürücüler"),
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
        "back" => ("Back", "Geri"),
        "forward" => ("Forward", "İleri"),
        "up" => ("Parent folder", "Üst klasör"),
        "search" => ("Search", "Ara"),
        "view_list" => ("List view", "Liste görünümü"),
        "view_grid" => ("Grid view", "Izgara görünümü"),
        "sort" => ("Sort", "Sırala"),
        "hidden_files" => ("Hidden files", "Gizli dosyalar"),
        "preview" => ("Quick look", "Hızlı bakış"),
        "key_space" => ("Space", "Boşluk"),
        "agent" => ("Agent", "Ajan"),
        "more" => ("More", "Daha fazla"),
        "path" => ("Path", "Yol"),
        "search_names" => ("Searching names, TAB for contents", "Adlarda aranıyor, içerik için TAB"),
        "search_content" => ("Searching contents, TAB for names", "İçerikte aranıyor, adlar için TAB"),
        "close_search" => ("Close search", "Aramayı kapat"),
        "in" => ("in", "içinde:"),
        // Placeholders
        "ph_path" => ("Type a path", "Bir yol yazın"),
        "ph_rename" => ("Name", "Ad"),
        "ph_search" => ("Search names", "Adlarda ara"),
        "ph_ask" => ("Ask the agent", "Ajana sorun"),
        // Columns and details
        "name" => ("Name", "Ad"),
        "size" => ("Size", "Boyut"),
        "modified" => ("Modified", "Değiştirilme"),
        "mime" => ("Mime type", "Mıme türü"),
        "kind" => ("Kind", "Tür"),
        "created" => ("Created", "Oluşturulma"),
        "accessed" => ("Opened", "Açılma"),
        "permissions" => ("Permissions", "İzinler"),
        "owner" => ("Owner", "Sahip"),
        "opens_with" => ("Opens with", "Açan uygulama"),
        "link_to" => ("Link to", "Bağlantı"),
        "selection" => ("Selection", "Seçim"),
        "items_word" => ("Items", "Öğe"),
        "empty_file" => ("Empty file", "Boş dosya"),
        "truncated" => ("(Truncated)", "(Kısaltıldı)"),
        "no_access" => ("No access", "Erişim yok"),
        "dimensions" => ("Dimensions", "Çözünürlük"),
        "just_now" => ("Just now", "Az önce"),
        "ago_min" => ("{} min ago", "{} dk önce"),
        "ago_hour" => ("{} h ago", "{} sa önce"),
        "ago_day" => ("{} d ago", "{} gün önce"),
        // Counts
        "n_items" => ("{} items", "{} öğe"),
        "n_items_short" => ("{} items", "{} öğe"),
        "n_files" => ("{} files", "{} dosya"),
        "n_folders" => ("{} folders", "{} klasör"),
        "n_entries" => ("{} entries", "{} girdi"),
        "n_lines" => ("First {} lines", "İlk {} satır"),
        "n_of_m_selected" => ("{} selected", "{} seçili"),
        "in_clipboard" => ("{} in clipboard", "Panoda {}"),
        "limit" => ("First {} shown", "İlk {} gösteriliyor"),
        // Kinds
        "k_folder" => ("Folder", "Klasör"),
        "k_text" => ("Text", "Metin"),
        "k_pdf" => ("PDF", "PDF"),
        "k_image" => ("Image", "Görsel"),
        "k_video" => ("Video", "Video"),
        "k_audio" => ("Audio", "Ses"),
        "k_code" => ("Code", "Kod"),
        "k_archive" => ("Archive", "Arşiv"),
        "k_exec" => ("Program", "Program"),
        "k_other" => ("File", "Dosya"),
        "k_binary" => ("Binary", "İkili dosya"),
        // Menus
        "m_open" => ("Open", "Aç"),
        "m_open_with" => ("Open with", "Birlikte aç"),
        "m_edit_video" => ("Edit video", "Videoyu düzenle"),
        "m_edit_picture" => ("Edit picture", "Resmi düzenle"),
        "m_open_gimp" => ("Open in GIMP", "GIMP'te aç"),
        "m_reveal" => ("Show in folder", "Klasörde göster"),
        "m_terminal" => ("Open terminal here", "Burada terminal aç"),
        "m_copy" => ("Copy", "Kopyala"),
        "m_cut" => ("Cut", "Kes"),
        "m_paste" => ("Paste", "Yapıştır"),
        "m_copy_path" => ("Copy path", "Yolu kopyala"),
        "m_rename" => ("Rename", "Yeniden adlandır"),
        "m_new_folder" => ("New folder", "Yeni klasör"),
        "m_new_file" => ("New file", "Yeni dosya"),
        "m_trash" => ("Move to trash", "Çöpe taşı"),
        "m_restore" => ("Restore", "Geri yükle"),
        "m_delete_forever" => ("Delete forever", "Kalıcı olarak sil"),
        "m_empty_trash" => ("Empty trash", "Çöpü boşalt"),
        "m_hidden" => ("Show hidden files", "Gizli dosyaları göster"),
        "m_undo" => ("Undo", "Geri al"),
        "m_attach" => ("Add to orb", "Orb'a ekle"),
        "m_ask" => ("Ask about this", "Bunu sor"),
        "m_summarize" => ("Summarize", "Özetle"),
        "m_organize" => ("Organize this folder", "Bu klasörü düzenle"),
        "m_ai_rename" => ("Rename with AI", "Yz ile adlandır"),
        "no_apps" => ("No other app, open", "Başka uygulama yok, aç"),
        "m_run" => ("Run", "Çalıştır"),
        "m_run_terminal" => ("Run in terminal", "Terminalde çalıştır"),
        "m_extract_here" => ("Extract here", "Buraya çıkar"),
        "m_compress" => ("Compress", "Sıkıştır"),
        // Dialogs
        "confirm_delete" => ("Delete forever? This can't be undone", "Kalıcı olarak silinsin mi? Geri alınamaz"),
        "confirm_empty" => ("Empty the trash?", "Çöp kutusu boşaltılsın mı?"),
        "confirm_run" => (
            "This file is a program downloaded from the internet. Make it executable and run?",
            "Bu dosya internetten indirilmiş bir program. Çalıştırılabilir yapılıp çalıştırılsın mı?",
        ),
        "cant_undo" => ("Everything in the trash is deleted for good.", "Çöp kutusundaki her şey kalıcı olarak silinir."),
        "delete" => ("Delete", "Sil"),
        "cancel" => ("Cancel", "Vazgeç"),
        "conflict" => ("Already there", "Zaten var"),
        "skip" => ("Skip", "Atla"),
        "replace" => ("Replace", "Değiştir"),
        "keep_both" => ("Keep both", "İkisini de tut"),
        "ask_about" => ("Ask about", "Sor"),
        // Empty states
        "empty" => ("Empty folder", "Boş klasör"),
        "empty_hint" => ("Drop files here, or make a folder with the new folder key", "Dosyaları buraya bırakın ya da yeni klasör tuşuyla bir klasör açın"),
        "no_match" => ("Nothing matches", "Eşleşen yok"),
        "no_match_hint" => ("Esc clears the filter", "Esc süzgeci temizler"),
        "trash_empty" => ("The trash is empty", "Çöp kutusu boş"),
        "trash_empty_hint" => ("What you delete waits here until you empty it", "Sildikleriniz siz boşaltana kadar burada bekler"),
        "cant_read" => ("Can't read this folder", "Bu klasör okunamıyor"),
        "loading" => ("Reading", "Okunuyor"),
        "search_hint" => ("Type to search this folder and below", "Bu klasörde ve altında aramak için yazın"),
        "searching" => ("Searching", "Aranıyor"),
        "no_results" => ("No results", "Sonuç yok"),
        "no_results_hint" => ("Try fewer letters, or search inside the files too", "Daha az harf deneyin ya da dosyaların içinde de arayın"),
        // Status
        "opening" => ("Opening", "Açılıyor"),
        "opening_n" => ("Opening {} files", "{} dosya açılıyor"),
        "copied_n" => ("{} copied, CTRL v to paste", "{} kopyalandı, yapıştırmak için CTRL v"),
        "cut_n" => ("{} cut, CTRL v to move", "{} kesildi, taşımak için CTRL v"),
        "copied_path" => ("Path copied", "Yol kopyalandı"),
        "copied_done" => ("{} copied", "{} kopyalandı"),
        "moved_done" => ("{} moved", "{} taşındı"),
        "copying_n" => ("Copying {}", "{} kopyalanıyor"),
        "moving_n" => ("Moving {}", "{} taşınıyor"),
        "trashed_n" => ("{} moved to trash, CTRL z undoes", "{} çöpe taşındı, CTRL z geri alır"),
        "restored_n" => ("{} restored", "{} geri yüklendi"),
        "deleted_n" => ("{} deleted", "{} silindi"),
        "trash_emptied" => ("Trash emptied", "Çöp boşaltıldı"),
        "undone" => ("Undone", "Geri alındı"),
        "nothing_to_undo" => ("Nothing to undo", "Geri alınacak bir şey yok"),
        "canceled" => ("Canceled", "İptal edildi"),
        "busy" => ("Wait for the running job", "Süren işi bekleyin"),
        "extracting_n" => ("Extracting", "Çıkarılıyor"),
        "compressing_n" => ("Compressing {}", "{} sıkıştırılıyor"),
        "extracted_done" => ("Extracted", "Çıkarıldı"),
        "compressed_done" => ("Zip created", "Zip oluşturuldu"),
        "links_dropped" => ("{} links pointing outside left out", "dışarıyı gösteren {} bağlantı alınmadı"),
        "unsafe_entry" => ("refused, a path leaves the folder:", "reddedildi, bir yol klasörün dışına çıkıyor:"),
        "no_bsdtar" => ("Archives need bsdtar (libarchive)", "Arşivler için bsdtar (libarchive) gerekli"),
        "archive_failed" => ("The archive could not be read", "Arşiv okunamadı"),
        "archive_name" => ("Archive", "Arşiv"),
        "running" => ("Running", "Çalıştırılıyor"),
        "not_program" => ("not a program", "program değil"),
        "exited_with" => ("Exited with code", "Çıkış kodu"),
        "enter_closes" => ("Enter closes", "Enter kapatır"),
        "no_app_for" => ("No app opens {}", "{} açacak uygulama yok"),
        "into_itself" => ("can't go inside itself", "kendi içine taşınamaz"),
        "restore_first" => ("Restore it first", "Önce geri yükleyin"),
        "sent_agent" => ("Sent to the agent", "Ajana gönderildi"),
        "attached_n" => ("{} added to the orb", "{} orb'a eklendi"),
        "renamed" => ("Renamed", "Yeniden adlandırıldı"),
        "error" => ("Error", "Hata"),
        "exists" => ("Name already exists", "Bu ad zaten var"),
        "bad_name" => ("Invalid name", "Geçersiz ad"),
        "no_such" => ("Not found", "Bulunamadı"),
        "no_udisks" => ("Mounting needs udisks2", "Bağlamak için udısks2 gerekli"),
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
        "n_items" | "n_items_short" => "{} item",
        "n_files" => "{} file",
        "n_folders" => "{} folder",
        "n_entries" => "{} entry",
        _ => return None,
    })
}

/// The word after a big count: Item for one, Items otherwise.
pub fn items_word(n: usize) -> &'static str {
    match (n, lang()) {
        (1, Lang::En) => "Item",
        _ => t("items_word"),
    }
}

/// Sentence case for display: the first letter capital (Turkish: i -> İ, ı -> I), the rest as written.
pub trait Sentence {
    fn sentence(&self) -> String;
}

impl Sentence for str {
    fn sentence(&self) -> String {
        let mut chars = self.chars();
        let Some(first) = chars.next() else { return String::new() };
        let head = match first {
            'i' if lang() == Lang::Tr => "İ".to_string(),
            'ı' => "I".to_string(),
            c => c.to_uppercase().to_string(),
        };
        head + chars.as_str()
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_used_key_has_both_languages() {
        // Keys that reach `t` from the code; an unknown key falls through as itself.
        let src: String = ["main.rs", "menu.rs", "panel.rs", "ui.rs", "fsops.rs", "places.rs", "jobs.rs", "archive.rs", "program.rs"]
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
        assert_eq!(super::tf("n_items", 1), "1 item");
        assert_eq!(super::tf("n_items", 2), "2 items");
        assert_eq!(super::tf("n_files", 1), "1 file");
        assert_eq!(super::tf("n_folders", 0), "0 folders");
        assert_eq!(super::tf("n_entries", 1), "1 entry");
        assert_eq!(super::items_word(1), "Item");
        assert_eq!(super::items_word(3), "Items");
    }
}
