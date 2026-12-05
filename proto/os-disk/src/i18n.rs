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
        "title" => ("Disk", "Disk"),
        "places" => ("Places", "Yerler"),
        "used" => ("used", "dolu"),
        "free" => ("free", "boş"),
        "read_only" => ("Read only", "Salt okunur"),
        "view_map" => ("Treemap", "Ağaç haritası"),
        "view_ring" => ("Ring", "Halka"),
        "view_top" => ("Largest files and folders", "En büyük dosya ve klasörler"),
        "view_clean" => ("Reclaimable space", "Geri kazanılabilir alan"),
        "rescan" => ("Scan again", "Yeniden tara"),
        "stop" => ("Stop the scan", "Taramayı durdur"),
        "ask" => ("Ask the agent about this", "Bunu ajana sor"),
        "up" => ("Up one level", "Bir üst düzey"),
        "scanning" => ("Scanning", "Taranıyor"),
        "files" => ("files", "dosya"),
        "items" => ("items", "öğe"),
        "per_s" => ("files/s", "dosya/sn"),
        "unreadable" => ("not readable", "okunamadı"),
        "stopped" => ("Stopped, partial", "Durduruldu, eksik"),
        "scanned" => ("Scanned", "Tarandı"),
        "from_cache" => ("Last scan", "Son tarama"),
        "no_scan" => ("Not scanned yet", "Henüz taranmadı"),
        "scan_this" => ("Scan this filesystem", "Bu dosya sistemini tara"),
        "scan" => ("Scan", "Tara"),
        "empty" => ("Nothing here", "Burada bir şey yok"),
        "largest_files" => ("Largest files", "En büyük dosyalar"),
        "largest_dirs" => ("Largest folders", "En büyük klasörler"),
        "types" => ("By type", "Türe göre"),
        "k_video" => ("Video", "Video"),
        "k_image" => ("Images", "Görseller"),
        "k_audio" => ("Audio", "Ses"),
        "k_document" => ("Documents", "Belgeler"),
        "k_code" => ("Code", "Kod"),
        "k_archive" => ("Archives", "Arşivler"),
        "k_package" => ("Packages", "Paketler"),
        "k_cache" => ("Caches", "Önbellekler"),
        "k_other" => ("Other", "Diğer"),
        "folder" => ("Folder", "Klasör"),
        "mount" => ("Another filesystem", "Başka dosya sistemi"),
        "denied" => ("Not readable", "Okunamıyor"),
        "reclaimable" => ("Reclaimable", "Geri kazanılabilir"),
        "measuring" => ("Measuring", "Ölçülüyor"),
        "needs_root" => ("Needs root to measure", "Ölçmek için root gerekir"),
        "c_pacman" => ("Package cache", "Paket önbelleği"),
        "n_pacman" => ("Pacman keeps every version it downloaded; paccache keeps the last two", "Pacman indirdiği her sürümü saklar; paccache son ikisini tutar"),
        "c_cache" => ("Your cache", "Önbelleğin"),
        "n_cache" => ("Programs rebuild what they need from ~/.cache", "Programlar gerekeni ~/.cache içinde yeniden oluşturur"),
        "c_trash" => ("Trash", "Çöp"),
        "n_trash" => ("Emptying the trash deletes for good", "Çöpü boşaltmak kalıcı olarak siler"),
        "c_journal" => ("System journal", "Sistem günlüğü"),
        "n_journal" => ("Old logs; vacuuming keeps the newest 200 MB", "Eski kayıtlar; temizlik en yeni 200 MB'ı tutar"),
        "c_cargo" => ("Cargo cache", "Cargo önbelleği"),
        "n_cargo" => ("Downloaded crates; cargo fetches them again when needed", "İndirilen crate'ler; cargo gerekince yeniden indirir"),
        "c_npm" => ("npm cache", "npm önbelleği"),
        "n_npm" => ("Downloaded packages; npm fetches them again when needed", "İndirilen paketler; npm gerekince yeniden indirir"),
        "c_pip" => ("pip cache", "pip önbelleği"),
        "n_pip" => ("Part of your cache; downloaded wheels", "Önbelleğinin parçası; indirilen wheel'lar"),
        "c_targets" => ("Old Rust build folders", "Eski Rust derleme klasörleri"),
        "n_targets" => ("target folders not built in two weeks", "İki haftadır derlenmeyen target klasörleri"),
        "c_docker" => ("Docker", "Docker"),
        "n_docker" => ("Stopped containers, unused images and build cache", "Durmuş kapsayıcılar, kullanılmayan imajlar ve derleme önbelleği"),
        "to_trash" => ("Move to the trash", "Çöpe taşı"),
        "empty_trash" => ("Empty the trash", "Çöpü boşalt"),
        "copy_cmd" => ("Copy the command", "Komutu kopyala"),
        "copied" => ("Copied", "Kopyalandı"),
        "ask_trash" => ("Move to the trash:", "Çöpe taşınsın mı:"),
        "ask_forever" => ("Delete for good:", "Kalıcı olarak silinsin mi:"),
        "ask_forever_2" => ("This can't be undone. Delete for good:", "Bu geri alınamaz. Kalıcı olarak silinsin mi:"),
        "ask_empty" => ("Empty the trash for good:", "Çöp kalıcı olarak boşaltılsın mı:"),
        "trash_short" => ("Trash", "Çöpe at"),
        "delete_short" => ("Delete", "Sil"),
        "cancel" => ("Cancel", "Vazgeç"),
        "trashed" => ("Moved to the trash", "Çöpe taşındı"),
        "deleted" => ("Deleted", "Silindi"),
        "sent_agent" => ("Sent to the agent", "Ajana gönderildi"),
        "m_open" => ("Open", "Aç"),
        "m_scan_folder" => ("Scan this folder", "Bu klasörü tara"),
        "m_copy_path" => ("Copy path", "Yolu kopyala"),
        "copied_path" => ("Path copied", "Yol kopyalandı"),
        "m_ask" => ("Ask the agent about this", "Ajana bunu sor"),
        "m_delete" => ("Delete permanently", "Kalıcı olarak sil"),
        "m_add_place" => ("Add to places", "Yerlere ekle"),
        "m_remove_place" => ("Remove from list", "Listeden kaldır"),
        "add_folder" => ("Add folder", "Klasör ekle"),
        "pick_folder" => ("Choose a folder…", "Klasör seç…"),
        "ph_folder" => ("Folder path, like ~/Music", "Klasör yolu, örneğin ~/Music"),
        "add_hint" => ("Enter adds, Tab completes, Esc cancels", "Enter ekler, Tab tamamlar, Esc vazgeçer"),
        "no_files" => ("Files is not installed", "Dosyalar yüklü değil"),
        "e_empty" => ("Type a folder path", "Bir klasör yolu yaz"),
        "e_relative" => ("Use a full path, like /mnt/data or ~/Music", "Tam yol kullan, örneğin /mnt/data veya ~/Music"),
        "e_missing" => ("That folder does not exist", "Böyle bir klasör yok"),
        "e_not_dir" => ("That is a file, not a folder", "Bu bir dosya, klasör değil"),
        "e_root" => ("/ is always listed", "/ her zaman listede"),
        "e_dup" => ("Already in the list", "Zaten listede"),
        "r_root" => ("The root folder is never deleted", "Kök klasör asla silinmez"),
        "r_mount" => ("A filesystem's own folder is never deleted", "Bir dosya sisteminin kendi klasörü asla silinmez"),
        "r_home" => ("Your home folder is never deleted", "Ev klasörün asla silinmez"),
        "r_system" => ("System files stay: deleting them can break the system", "Sistem dosyaları kalır: silmek sistemi bozabilir"),
        "r_relative" => ("Not a full path", "Tam yol değil"),
        "open_files" => ("Show in Files", "Dosyalar'da göster"),
        "ph_size" => ("Size", "Boyut"),
        _ => (key, key),
    };
    match lang() {
        Lang::En => en,
        Lang::Tr => tr,
    }
}
