//! UI string table. Code is English; every user-visible string goes through `t(key)`.
//! Language: OS_LANG env ("en" | "tr") or ~/.config/os/settings.json {"lang": "tr"}; default English.
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::OnceLock;

#[derive(Clone, Copy, PartialEq)]
pub enum Lang {
    En,
    Tr,
}

static LANG: OnceLock<Lang> = OnceLock::new();
/// A language picked while the shell runs (first-run setup): 0 none, 1 English, 2 Turkish.
static PICKED: AtomicU8 = AtomicU8::new(0);

/// Switches the UI language at once (every string goes through `t`); setup saves it to settings.json.
pub fn set_lang(l: Lang) {
    PICKED.store(if l == Lang::Tr { 2 } else { 1 }, Ordering::Relaxed);
}

pub fn lang() -> Lang {
    match PICKED.load(Ordering::Relaxed) {
        1 => return Lang::En,
        2 => return Lang::Tr,
        _ => {}
    }
    *LANG.get_or_init(|| {
        let from_env = std::env::var("OS_LANG").ok();
        let from_file = || {
            let path = crate::home_dir().join(".config/os/settings.json");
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

/// Language name used in agent instructions ("reply in ...").
pub fn lang_name() -> &'static str {
    match lang() {
        Lang::En => "English",
        Lang::Tr => "Turkish",
    }
}

fn pair(key: &str) -> Option<(&'static str, &'static str)> {
    Some(match key {
        // Desktop / top bar
        "empty_line" => ("EMPTY DESKTOP, ADD A TILE", "MASAÜSTÜ BOŞ, BİR KARO EKLE"),
        "new_building" => ("BUILDING", "YAPILIYOR"),
        "tile_not_placed" => ("TILE NOT PLACED", "KARO YERLEŞTİRİLMEDİ"),
        "retry" => ("RETRY", "TEKRAR"),
        "state_idle" => ("IDLE", "BOŞTA"),
        "state_thinking" => ("THINKING", "DÜŞÜNÜYOR"),
        "state_connecting" => ("CONNECTING", "BAĞLANIYOR"),
        "state_alert" => ("ALERT", "UYARI"),
        "state_offline" => ("OFFLINE", "ÇEVRİMDIŞI"),
        "edit" => ("EDIT", "DÜZENLE"),
        "done" => ("DONE", "BİTTİ"),
        "delete" => ("DELETE", "SİL"),
        "ask" => ("ASK", "SOR"),
        "refresh" => ("REFRESH", "YENİLE"),
        "close" => ("CLOSE", "KAPAT"),
        "updated_ago" => ("{} AGO", "{} ÖNCE"),
        "updated_now" => ("JUST NOW", "AZ ÖNCE"),
        "source_error" => ("SOURCE ERROR", "KAYNAK HATASI"),
        "source_needs_allow" => ("WAITING FOR YOU", "ONAYINIZI BEKLİYOR"),
        "allow_cmd" => ("ALLOW", "İZİN VER"),
        "allow_cmd_line" => ("This tile wants to run a command on your computer:", "Bu karo bilgisayarınızda bir komut çalıştırmak istiyor:"),
        "source_unreachable" => ("Couldn't load this tile's data", "Bu karonun verisi yüklenemedi"),
        "live" => ("LIVE", "CANLI"),
        // The media data source (media.rs): values a now-playing tile binds to.
        "media_playing" => ("Playing", "Çalıyor"),
        "media_paused" => ("Paused", "Duraklatıldı"),
        "media_stopped" => ("Stopped", "Durduruldu"),
        "media_nothing" => ("Nothing playing", "Çalan yok"),
        "media_play" => ("Play", "Çal"),
        "media_pause" => ("Pause", "Duraklat"),
        // Dock / prompt
        "prompt_placeholder" => ("WHAT DO YOU NEED?", "NE İSTİYORSUN?"),
        "voice" => ("VOICE", "SES"),
        "voice_missing" => ("Voice input isn't available yet. Press any key to type.", "Ses girişi henüz yok. Yazmak için herhangi bir tuşa bas."),
        "key_catalog" => ("CATALOG", "KATALOG"),
        "key_terminal" => ("TERM", "TERM"),
        "key_browser" => ("WEB", "WEB"),
        "key_files" => ("FILES", "DOSYA"),
        "key_settings" => ("SET", "AYAR"),
        "key_agents" => ("AGENTS", "AJANLAR"),
        "app_catalog" => ("CATALOG", "KATALOG"),
        "app_terminal" => ("TERMINAL", "TERMİNAL"),
        "app_browser" => ("BROWSER", "TARAYICI"),
        "app_files" => ("FILES", "DOSYALAR"),
        "app_settings" => ("SETTINGS", "AYARLAR"),
        "app_agents" => ("AGENTS", "AJANLAR"),
        // Captions
        "agent" => ("AGENT", "AJAN"),
        "heartbeat" => ("HEARTBEAT", "KALP ATIŞI"),
        "heartbeat_reviewing" => ("Reviewing the desktop…", "Masaüstünü gözden geçiriyorum…"),
        "you" => ("YOU", "SEN"),
        "queued" => ("QUEUED", "SIRADA"),
        "error" => ("ERROR", "HATA"),
        "agent_start_failed" => ("Couldn't start the agent: {}", "Ajan başlatılamadı: {}"),
        // The permission ask's keys (Island).
        "perm_allow" => ("ALLOW", "İZİN VER"),
        "perm_command" => ("THIS COMMAND FOR THE SESSION", "BU KOMUTA OTURUM BOYU"),
        "perm_all" => ("ALL FOR THE SESSION", "HEPSİNE OTURUM BOYU"),
        "perm_deny" => ("DENY", "REDDET"),
        // The launcher (Island).
        "launcher_placeholder" => ("SEARCH APPS", "UYGULAMA ARA"),
        "launcher_ask" => ("Ask the agent: {}", "Ajana sor: {}"),
        "launcher_ask_empty" => ("Ask the agent", "Ajana sor"),
        "launcher_clip_placeholder" => ("SEARCH CLIPBOARD", "PANODA ARA"),
        "launcher_emoji_placeholder" => ("SEARCH EMOJI AND SYMBOLS", "EMOJİ VE SEMBOL ARA"),
        "launcher_no_match" => ("No match", "Eşleşme yok"),
        "clip_off" => ("Clipboard history is off (Settings, Data)", "Pano geçmişi kapalı (Ayarlar, Veri)"),
        "clip_empty" => ("Nothing copied yet", "Henüz bir şey kopyalanmadı"),
        "clip_now" => ("now", "şimdi"),
        // Screenshots and recordings (capture.rs, the top bar).
        "capture_shot" => ("SCREENSHOT SAVED", "EKRAN GÖRÜNTÜSÜ KAYDEDİLDİ"),
        "capture_recording" => ("RECORDING SAVED", "KAYIT KAYDEDİLDİ"),
        "capture_copy" => ("Copy", "Kopyala"),
        "capture_save_as" => ("Save as…", "Farklı kaydet…"),
        "capture_folder" => ("Show in folder", "Klasörde göster"),
        "capture_saved" => ("SAVED", "KAYDEDİLDİ"),
        "capture_trashed" => ("MOVED TO THE TRASH", "ÇÖP KUTUSUNA TAŞINDI"),
        "capture_deleted" => ("DELETED", "SİLİNDİ"),
        "capture_annotate" => ("Annotate", "Üzerine çiz"),
        "capture_ask" => ("Ask the agent about it", "Ajana sor"),
        "capture_delete" => ("Delete", "Sil"),
        "rec_stop" => ("Stop recording", "Kaydı durdur"),
        // Capture failures (capture.rs `/capture-error`).
        "cap_err" => ("CAPTURE", "YAKALAMA"),
        "cap_err_locked" => ("Nothing is captured while the screen is locked", "Ekran kilitliyken hiçbir şey yakalanmaz"),
        "cap_err_disk_full" => ("The disk is full: nothing was saved", "Disk dolu: hiçbir şey kaydedilmedi"),
        "cap_err_no_folder" => ("The folder can't be written to", "Klasöre yazılamıyor"),
        "cap_err_no_grim" => ("Screenshots need grim, which isn't installed", "Ekran görüntüsü için grim gerekli, kurulu değil"),
        "cap_err_no_recorder" => ("Recording needs wf-recorder, which isn't installed", "Kayıt için wf-recorder gerekli, kurulu değil"),
        "cap_err_no_window" => ("No window to capture", "Yakalanacak pencere yok"),
        "cap_err_rec_failed" => ("The recorder didn't start", "Kaydedici başlamadı"),
        "cap_err_rec_died" => ("The recording stopped by itself; what it got is saved", "Kayıt kendiliğinden durdu; alınan kısım kaydedildi"),
        "cap_err_rec_empty" => ("The recording was empty", "Kayıt boştu"),
        "cap_err_rec_join" => ("The parts couldn't be joined; the first one is saved", "Parçalar birleştirilemedi; ilki kaydedildi"),
        "cap_err_rec_busy" => ("A recording is still being saved", "Bir kayıt hâlâ kaydediliyor"),
        "cap_err_shot_failed" => ("The screen couldn't be captured", "Ekran yakalanamadı"),
        // The capture picker (grab.rs).
        "grab_region" => ("REGION", "ALAN"),
        "grab_window" => ("WINDOW", "PENCERE"),
        "grab_screen" => ("SCREEN", "EKRAN"),
        "grab_shot" => ("SHOT", "GÖRÜNTÜ"),
        "grab_video" => ("VIDEO", "VİDEO"),
        "grab_audio" => ("SOUND {}", "SES {}"),
        "grab_audio_off" => ("OFF", "KAPALI"),
        "grab_audio_mic" => ("MIC", "MİKROFON"),
        "grab_audio_system" => ("SYSTEM", "SİSTEM"),
        "grab_cancel" => ("CANCEL", "VAZGEÇ"),
        "grab_take_shot" => ("CAPTURE", "YAKALA"),
        "grab_take_rec" => ("RECORD", "KAYDET"),
        "grab_take_ask" => ("ASK", "SOR"),
        "agent_no_images" => ("This agent can't see images: it got the file path", "Bu ajan görsel göremiyor: dosya yolunu aldı"),
        // Choice chips os-mcp offers by key (decks, arrange).
        "choice_build" => ("Build", "Oluştur"),
        "choice_shorter" => ("Shorter", "Daha kısa"),
        "choice_more_data" => ("More data", "Daha çok veri"),
        "choice_change_angle" => ("Change angle", "Açıyı değiştir"),
        "choice_present" => ("Present", "Sun"),
        "choice_export_pdf" => ("Export PDF", "PDF olarak aktar"),
        "choice_edit_tone" => ("Edit tone", "Tonu düzenle"),
        "choice_keep" => ("Keep", "Kalsın"),
        "choice_revert" => ("Revert", "Geri al"),
        "auto_allowed" => ("AUTO-ALLOWED", "OTOMATİK İZİN"),
        "approvals_reset" => ("SESSION APPROVALS FORGOTTEN", "OTURUM İZİNLERİ UNUTULDU"),
        "allowed" => ("ALLOWED", "İZİN VERİLDİ"),
        "denied" => ("DENIED", "REDDEDİLDİ"),
        "offline" => ("NO CONNECTION", "BAĞLANTI YOK"),
        "agent_exited" => ("The agent stopped.", "Ajan durdu."),
        "new_session" => ("NEW SESSION", "YENİ OTURUM"),
        "new_session_text" => ("Conversation reset; memory and desktop are kept.", "Sohbet sıfırlandı, hafıza ve masaüstü korunuyor."),
        "timeout_title" => ("AGENT NOT RESPONDING", "AJAN CEVAP VERMİYOR"),
        "timeout_text" => ("No reply for 90 s. Check the model or its quota.", "90 sn'dir yanıt yok. Modeli ya da kotasını kontrol et."),
        "choice_switch_model" => ("Switch model", "Modeli değiştir"),
        "choice_reconnect" => ("Reconnect", "Yeniden bağlan"),
        // The agent offline state (offline.rs).
        "offline_title" => ("OFFLINE", "ÇEVRİMDIŞI"),
        "offline_quota" => ("QUOTA", "KOTA"),
        "offline_balance" => ("BALANCE", "BAKİYE"),
        "offline_auth" => ("AUTH", "GİRİŞ"),
        "offline_server" => ("SERVER", "SUNUCU"),
        "offline_all_failed" => ("Every provider failed", "Tüm sağlayıcılar başarısız"),
        // The provider fallback (fallback.rs): the model switched to, then the one that failed.
        "fallback_quota" => ("Switched to {} ({} ran out)", "{} modeline geçildi ({} kotası bitti)"),
        "fallback_balance" => ("Switched to {} ({} is out of credit)", "{} modeline geçildi ({} bakiyesi bitti)"),
        "fallback_auth" => ("Switched to {} ({} refused the key)", "{} modeline geçildi ({} anahtarı reddetti)"),
        "fallback_server" => ("Switched to {} ({} is not responding)", "{} modeline geçildi ({} yanıt vermiyor)"),
        "fallback_back" => ("Back to {}", "Yeniden {}"),
        // A turn other than the user's skipped for want of a free model (fallback.rs, filed in the history).
        "task_name_chat" => ("Conversation", "Sohbet"),
        "task_name_system" => ("System message", "Sistem mesajı"),
        "task_name_background" => ("Background review", "Arka plan incelemesi"),
        "task_name_composer" => ("Workspace update", "Çalışma alanı güncellemesi"),
        "task_name_automation" => ("Automation", "Otomasyon"),
        // Automations (rules.rs): the caption of a rule's agent turn, its notifications.
        "automation" => ("AUTOMATION", "OTOMASYON"),
        "rules_app" => ("Automations", "Otomasyonlar"),
        "rule_failed" => ("Did not finish: {}", "Tamamlanamadı: {}"),
        "rule_stopped" => (
            "Turned off: it ran {} times within minutes, which looks like a loop. Check it in Settings > Automations",
            "Kapatıldı: birkaç dakikada {} kez çalıştı, döngü gibi görünüyor. Ayarlar > Otomasyonlar'dan bak",
        ),
        // Scheduled jobs (jobs.rs).
        "job_saved_note" => ("Saved to {}", "{} dosyasına kaydedildi"),
        "job_note_failed" => ("A scheduled job could not save its note: {}", "Zamanlanmış iş notunu kaydedemedi: {}"),
        "job_capped" => (
            "Scheduled jobs paused for today: the daily limit of {} agent runs is reached. Settings > Automations changes it",
            "Zamanlanmış işler bugünlük durdu: günlük {} ajan çalıştırma sınırı doldu. Ayarlar > Otomasyonlar'dan değiştirilir",
        ),
        "skipped_none" => ("{} skipped: no free model available", "{} atlandı: ücretsiz model yok"),
        "skipped_resting" => ("{} skipped: {}, free models back at {}", "{} atlandı: {}, ücretsiz modeller {} itibarıyla geri"),
        "cool_until" => ("UNTIL {}", "TEKRAR {}"),
        // The notification center (notices.rs, bar/bell.rs).
        "agent_app" => ("Agent", "Ajan"),
        "notif_system" => ("SYSTEM", "SİSTEM"),
        "notif_title" => ("NOTIFICATIONS", "BİLDİRİMLER"),
        "notif_dnd" => ("DO NOT DISTURB", "RAHATSIZ ETME"),
        "notif_dnd_tip" => ("Hold everything but critical notifications", "Kritik olanlar dışındaki bildirimleri beklet"),
        "notif_clear" => ("CLEAR ALL", "HEPSİNİ TEMİZLE"),
        "notif_empty" => ("NO NOTIFICATIONS", "BİLDİRİM YOK"),
        "notif_held" => ("{} HELD", "{} BEKLEYEN"),
        "notif_unread" => ("{} UNREAD", "{} OKUNMAMIŞ"),
        "notif_digest" => ("SUMMARIZE NOTIFICATIONS", "BİLDİRİMLERİ ÖZETLE"),
        // The activity ledger (ledger.rs, bar/ledger.rs).
        "ledger_tab" => ("TODAY", "BUGÜN"),
        "ledger_empty" => ("NOTHING YET TODAY", "BUGÜN HENÜZ BİR ŞEY YOK"),
        "act_undo" => ("Undo", "Geri al"),
        "act_undone" => ("UNDONE", "GERİ ALINDI"),
        "act_not_undone" => ("NOT UNDONE", "GERİ ALINMADI"),
        "act_tile_created" => ("Tile created", "Karo oluşturuldu"),
        "act_tile_updated" => ("Tile updated", "Karo güncellendi"),
        "act_tile_removed" => ("Tile removed", "Karo kaldırıldı"),
        "act_tiles" => ("Tiles changed", "Karolar değişti"),
        "act_attic" => ("Moved to the attic", "Çatıya taşındı"),
        "act_restored" => ("Restored from the attic", "Çatıdan geri getirildi"),
        "act_file_written" => ("File written", "Dosya yazıldı"),
        "act_file_deleted" => ("File removed", "Dosya kaldırıldı"),
        "act_command" => ("Command run", "Komut çalıştırıldı"),
        "act_opened" => ("Opened", "Açıldı"),
        "act_setting" => ("Setting changed", "Ayar değişti"),
        "act_window" => ("Window", "Pencere"),
        "act_reminder" => ("Reminder", "Hatırlatıcı"),
        "act_workspace" => ("Workspace", "Çalışma alanı"),
        "act_prepared" => ("Prepared", "Hazırlandı"),
        "act_clipboard" => ("Copied", "Kopyalandı"),
        "act_remembered" => ("Remembered", "Hatırlandı"),
        "act_forgot" => ("Forgot", "Unutuldu"),
        "act_collection" => ("Collection", "Koleksiyon"),
        "act_record_saved" => ("Record saved", "Kayıt kaydedildi"),
        "act_record_deleted" => ("Record deleted", "Kayıt silindi"),
        "act_automation" => ("Automation", "Otomasyon"),
        "voice_latest" => ("LATEST", "EN SON"),
        "setting" => ("SETTING", "AYAR"),
        // Settings panel
        "esc_close" => ("ESC CLOSE", "ESC KAPAT"),
        "no_settings" => ("This harness offers no settings, or the session isn't open yet.", "Bu harness ayar sunmuyor ya da oturum henüz açılmadı."),
        "type_to_filter" => ("TYPE TO FILTER", "YAZARAK FİLTRELE"),
        "filter" => ("FILTER: {}", "FİLTRE: {}"),
        // Context menus
        "m_open" => ("Open", "Aç"),
        "m_ask_about" => ("Ask about this", "Bunu sor"),
        "m_ask_selection" => ("Ask the agent about this", "Ajana bunu sor"),
        "m_refer" => ("Refer in chat", "Sohbette referans ver"),
        "m_refresh_now" => ("Refresh now", "Şimdi yenile"),
        "m_refresh_agent" => ("Ask agent to refresh", "Ajana yeniletmek"),
        "m_make_live" => ("Make it live", "Canlı yap"),
        "m_resize" => ("Resize to {}", "Boyut {}"),
        "m_edit_layout" => ("Edit layout", "Düzeni düzenle"),
        "m_done_edit" => ("Finish editing", "Düzenlemeyi bitir"),
        "m_remove" => ("Move to attic", "Çatıya taşı"),
        "m_new_tile" => ("New tile…", "Yeni karo…"),
        "m_new_tile_prefill" => ("Make a tile: ", "Bir karo yap: "),
        "m_talk" => ("Talk to agent", "Ajanla konuş"),
        "m_effort" => ("Effort:", "Efor:"),
        "m_heartbeat" => ("Run heartbeat now", "Heartbeat'i şimdi çalıştır"),
        "m_desktop" => ("Desktop", "Masaüstü"),
        "m_new_session" => ("New session", "Yeni oturum"),
        // The recent conversations (sessions.rs)
        "m_sessions" => ("Recent conversations", "Son konuşmalar"),
        "sessions_find" => ("FIND A CONVERSATION", "BİR KONUŞMA BUL"),
        "sessions_new" => ("New conversation", "Yeni konuşma"),
        "sessions_new_hint" => ("A fresh conversation. Memory and the desktop stay.", "Yeni bir konuşma. Hafıza ve masaüstü kalır."),
        "sessions_none" => ("No earlier conversations yet", "Henüz önceki konuşma yok"),
        "sessions_busy" => ("Finish or stop the current turn first", "Önce şu anki turu bitir ya da durdur"),
        "sessions_offline" => ("The agent is not connected", "Ajan bağlı değil"),
        "sessions_no_load" => ("This agent cannot open earlier conversations", "Bu ajan önceki konuşmaları açamıyor"),
        "sessions_no_delete" => ("This agent cannot delete conversations", "Bu ajan konuşma silemiyor"),
        // The timeline (timeline_ui.rs) and the desktop time scrubber (scrub.rs).
        "tl_find" => ("WHAT WAS I DOING… PDF TUESDAY AFTERNOON", "NE YAPIYORDUM… PDF SALI ÖĞLEDEN SONRA"),
        "tl_paused" => ("PAUSED", "DURAKLATILDI"),
        "tl_empty" => ("Nothing recorded yet: the timeline fills as you work", "Henüz kayıt yok: zaman çizelgesi siz çalıştıkça dolar"),
        "tl_gone" => ("FILE IS GONE", "DOSYA YOK"),
        "tl_no_app" => ("APP NOT FOUND", "UYGULAMA BULUNAMADI"),
        "tl_min" => ("M", "DK"),
        "tl_today" => ("TODAY", "BUGÜN"),
        "tl_yesterday" => ("YESTERDAY", "DÜN"),
        "scrub_title" => ("DESKTOP AT", "MASAÜSTÜ"),
        "scrub_now" => ("now", "şimdi"),
        "scrub_keys" => ("← → STEP · DRAG THE STRIP", "← → ADIM · ŞERİDİ SÜRÜKLE"),
        "scrub_restoring" => ("RESTORING…", "GERİ YÜKLENİYOR…"),
        "scrub_cancel" => ("CANCEL", "VAZGEÇ"),
        "scrub_restore" => ("RESTORE", "GERİ YÜKLE"),
        "scrub_restored" => ("Desktop restored to", "Masaüstü geri yüklendi:"),
        "scrub_failed" => ("The desktop could not be restored", "Masaüstü geri yüklenemedi"),
        "scrub_arrange" => ("before an arrangement", "bir düzenlemeden önce"),
        "scrub_before_restore" => ("before a restore", "bir geri yüklemeden önce"),
        "sessions_no_preview" => ("No preview yet; open it to read it", "Henüz önizleme yok; okumak için aç"),
        "sessions_msgs" => ("{} MSG", "{} MESAJ"),
        "sessions_untitled" => ("Conversation of {}", "{} konuşması"),
        "sessions_rename" => ("RENAME", "ADLANDIR"),
        "sessions_delete" => ("DELETE", "SİL"),
        "sessions_delete_again" => ("DELETE?", "SİLİNSİN Mİ?"),
        "sessions_agents" => ("AGENTS", "AJANLAR"),
        "sessions_armed" => ("Press DELETE again to remove it for good", "Kalıcı olarak silmek için SİL'e yeniden bas"),
        "sessions_rename_hint" => ("Enter saves, Esc cancels; empty brings the title back", "Enter kaydeder, Esc vazgeçer; boş bırakırsan başlık geri gelir"),
        "sessions_delete_failed" => ("Could not delete that conversation", "Bu konuşma silinemedi"),
        "sessions_switched" => ("CONVERSATION", "KONUŞMA"),
        "sessions_load_failed" => ("Could not open that conversation: {}", "Bu konuşma açılamadı: {}"),
        "m_new_window" => ("New window", "Yeni pencere"),
        "m_copied" => ("COPIED", "KOPYALANDI"),
        "m_not_saved" => ("NOT SAVED", "KAYDEDİLMEDİ"),
        "tile_stopped" => ("TILE STOPPED", "KUTUCUK DURDU"),
        "tile_write_ask" => ("Add to {}?", "{} dosyasına eklensin mi?"),
        "tile_write_allow" => ("ALLOW", "İZİN VER"),
        "m_tell_more" => ("Tell me more", "Daha fazla anlat"),
        "m_copy" => ("Copy", "Kopyala"),
        "m_info" => ("Info", "Bilgi"),
        "m_pin" => ("Pin", "Sabitle"),
        "m_unpin" => ("Unpin", "Sabitlemeyi kaldır"),
        "pinned" => ("PINNED", "SABİT"),
        "confirm_yes" => ("Yes", "Evet"),
        "cancel" => ("Cancel", "Vazgeç"),
        // Ephemeral tiles (keep.rs) and a tile's Info view (info.rs)
        "cleanup_done" => ("Unused, moved to the attic: {}", "Kullanılmadığı için çatıya taşındı: {}"),
        "cleanup_more" => (" and {} more", " ve {} tane daha"),
        "info_why" => ("Why it's here", "Neden burada"),
        "info_sources" => ("Sources", "Kaynaklar"),
        "info_updated" => ("Updated", "Güncellendi"),
        "info_agent" => ("Agent", "Ajan"),
        "info_kept" => ("Stays", "Kalıcılık"),
        "info_history" => ("History", "Geçmiş"),
        "info_restore" => ("RESTORE THIS VERSION", "BU SÜRÜME DÖN"),
        "info_made" => ("MADE {}", "{} YAPILDI"),
        "info_every" => ("EVERY {}", "HER {}"),
        "info_next_in" => ("NEXT IN {}", "SONRAKİ {} SONRA"),
        "info_next_heartbeat" => ("HEARTBEAT REVIEW IN {}", "KALP ATIŞI {} SONRA"),
        "info_recipe" => ("RECIPE {}", "TARİF {}"),
        "gen_kit" => ("KIT {}", "KİT {}"),
        "gen_patch" => ("PATCH", "YAMA"),
        "gen_spec" => ("SPEC", "SPEC"),
        "gen_secs" => ("{} S", "{} SN"),
        "gen_calls" => ("{} CALLS", "{} ÇAĞRI"),
        "info_no_sources" => ("None: it shows what the agent wrote.", "Yok: ajanın yazdığını gösteriyor."),
        "info_no_history" => ("No earlier versions.", "Önceki sürüm yok."),
        "info_owner_unknown" => ("Not recorded", "Kaydedilmemiş"),
        "why_heartbeat" => ("The agent added it during a heartbeat review.", "Ajan bir kalp atışı gözden geçirmesinde ekledi."),
        "why_os" => ("The agent added it on its own after a start.", "Ajan bir açılıştan sonra kendiliğinden ekledi."),
        "why_compose" => ("Composed for the {} workspace.", "{} çalışma alanı için hazırlandı."),
        "why_agent" => ("The agent added it.", "Ajan ekledi."),
        "why_unknown" => ("Made before the OS kept a record of it.", "İşletim sistemi kayıt tutmadan önce yapıldı."),
        "kept_pinned" => ("Pinned: it stays.", "Sabit: kalır."),
        "kept_days" => ("Goes to the attic after {} days without use or updates. Pin it to keep it.", "{} gün kullanılmaz ya da güncellenmezse çatıya gider. Tutmak için sabitle."),
        "kept_off" => ("Stays: desktop cleanup is off.", "Kalır: masaüstü temizliği kapalı."),
        "kept_ws" => ("Belongs to its workspace.", "Çalışma alanına ait."),
        "kept_deck" => ("A deck: it stays.", "Bir sunum: kalır."),
        "hist_heartbeat" => ("Heartbeat review", "Kalp atışı gözden geçirmesi"),
        "hist_os" => ("After a start", "Açılıştan sonra"),
        "hist_compose" => ("Workspace compose", "Çalışma alanı hazırlığı"),
        "hist_import" => ("Imported from {}", "{} dosyasından içe aktarıldı"),
        "why_import" => ("Imported from {}.", "{} dosyasından içe aktarıldı."),
        // A version's difference from the tile as it is now (info.rs diff_line).
        "diff_same" => ("SAME AS NOW", "ŞİMDİKİYLE AYNI"),
        "diff_size" => ("WAS {}", "ÖNCE {}"),
        "diff_title" => ("TITLE “{}”", "BAŞLIK “{}”"),
        "diff_plate" => ("PLATE {}", "PLAKA {}"),
        "diff_no_plate" => ("NO PLATE", "PLAKASIZ"),
        "diff_more" => ("{} MORE ELEMENTS", "{} ÖĞE FAZLA"),
        "diff_fewer" => ("{} FEWER ELEMENTS", "{} ÖĞE EKSİK"),
        "diff_content" => ("OTHER CONTENT", "FARKLI İÇERİK"),
        "diff_source" => ("OTHER SOURCE", "FARKLI KAYNAK"),
        // Portable tiles (portable.rs): Export… and importing a .tile file.
        "m_export" => ("Export…", "Dışa aktar…"),
        "tile_export" => ("EXPORTING", "DIŞA AKTARILIYOR"),
        "tile_exported" => ("EXPORTED", "DIŞA AKTARILDI"),
        "tile_export_failed" => ("EXPORT FAILED", "DIŞA AKTARILAMADI"),
        "tile_import" => ("IMPORTING", "İÇE AKTARILIYOR"),
        "tile_imported" => ("IMPORTED", "İÇE AKTARILDI"),
        "tile_import_failed" => ("IMPORT FAILED", "İÇE AKTARILAMADI"),
        "tile_import_refused" => ("CAN'T IMPORT “{}”", "“{}” İÇE AKTARILAMAZ"),
        "tile_import_what" => ("IMPORT “{}”?", "“{}” İÇE AKTARILSIN MI?"),
        "tile_import_ask" => ("Import tile?", "Karo içe aktarılsın mı?"),
        "tile_import_yes" => ("Import", "İçe aktar"),
        "tile_import_changed" => ("The file changed after you were asked; open it again to see what it does now", "Dosya sorulduktan sonra değişti; şimdi ne yaptığını görmek için yeniden açın"),
        "tile_import_bad_path" => ("The file name has a control character; rename the file first", "Dosya adında denetim karakteri var; önce dosyayı yeniden adlandırın"),
        "tile_reads" => ("READS", "OKUR"),
        "tile_does" => ("DOES", "YAPAR"),
        "tile_writes" => ("WRITES", "YAZAR"),
        "tile_self_contained" => ("Reads nothing outside the tile and changes nothing else.", "Karonun dışından bir şey okumaz, başka bir şeyi değiştirmez."),
        "span_min" => ("{} MIN", "{} DK"),
        "span_h" => ("{} H", "{} SA"),
        "span_d" => ("{} D", "{} GÜN"),
        "clear" => ("CLEAR", "TEMİZLE"),
        "tool_building" => ("BUILDING TILE", "KARO YAPILIYOR"),
        "tool_removing" => ("REMOVING TILE", "KARO KALDIRILIYOR"),
        "tool_looking" => ("LOOKING AT THE DESKTOP", "MASAÜSTÜNE BAKILIYOR"),
        "tool_checking" => ("CHECKING THE SYSTEM", "SİSTEM KONTROL EDİLİYOR"),
        "tool_reading" => ("READING", "OKUNUYOR"),
        "tool_running" => ("RUNNING A COMMAND", "KOMUT ÇALIŞIYOR"),
        "tool_attic" => ("TIDYING UP", "TOPARLANIYOR"),
        "tool_working" => ("WORKING", "ÇALIŞIYOR"),
        "mention_hint" => ("TAB OR ENTER TO ATTACH", "EKLEMEK İÇİN TAB YA DA ENTER"),
        "mention_hint_dir" => ("TAB OPENS THE FOLDER, ENTER ATTACHES IT", "TAB KLASÖRÜ AÇAR, ENTER EKLER"),
        "skill_hint" => ("TAB OR ENTER TO USE THE SKILL", "BECERİYİ KULLANMAK İÇİN TAB YA DA ENTER"),
        // Agent moments: caption tab, permission keys, choices, clipboard
        "thinking" => ("THINKING", "DÜŞÜNÜYOR"),
        "open_tile" => ("OPEN", "AÇIK"),
        "allow_prompt" => ("ALLOW?", "İZİN?"),
        "allow_once" => ("ALLOW ONCE", "BİR KEZ İZİN VER"),
        "allow_always" => ("ALWAYS", "HER ZAMAN"),
        "deny" => ("DENY", "REDDET"),
        "keep" => ("KEEP", "KORU"),
        "revert" => ("REVERT", "GERİ AL"),
        "copied" => ("COPIED", "KOPYALANDI"),
        "reminder" => ("REMINDER", "HATIRLATMA"),
        // Reminder delivery (reminders.rs).
        "reminder_snooze" => ("SNOOZE 10 MIN", "10 DK ERTELE"),
        "reminder_missed" => ("MISSED REMINDER: {}", "KAÇAN HATIRLATMA: {}"),
        "reminders_broken" => ("THE REMINDER LIST IS DAMAGED; IT WAS LEFT AS IT IS", "HATIRLATMA LİSTESİ BOZUK; OLDUĞU GİBİ BIRAKILDI"),
        // Action chips (sense.rs): the label keys of os-sense.
        "sense.action.add_to_calendar" => ("ADD TO CALENDAR", "TAKVİME EKLE"),
        "sense.action.remind" => ("REMIND ME", "HATIRLAT"),
        "sense.action.copy_code" => ("COPY CODE", "KODU KOPYALA"),
        "sense.action.open_url" => ("OPEN LINK", "BAĞLANTIYI AÇ"),
        "sense.action.email" => ("EMAIL", "E-POSTA GÖNDER"),
        "sense.action.call" => ("CALL", "ARA"),
        "sense.action.convert_currency" => ("CONVERT", "ÇEVİR"),
        "sense.action.track_package" => ("TRACK PACKAGE", "KARGOYU TAKİP ET"),
        "sense.action.open_path" => ("OPEN", "AÇ"),
        "sense.action.compute" => ("CALCULATE", "HESAPLA"),
        "sense_added" => ("ADDED TO CALENDAR", "TAKVİME EKLENDİ"),
        "sense_reminder" => ("REMINDER SET", "HATIRLATMA KURULDU"),
        "sense_guess" => ("GUESS", "TAHMİN"),
        // Decks and the presentation stage
        "present" => ("PRESENT", "SUNUMU BAŞLAT"),
        "export_pdf" => ("EXPORT PDF", "PDF DIŞA AKTAR"),
        "edit_tone" => ("EDIT TONE", "TONU DÜZENLE"),
        "build" => ("BUILD", "OLUŞTUR"),
        "shorter" => ("SHORTER", "DAHA KISA"),
        "more_data" => ("MORE DATA", "DAHA FAZLA VERİ"),
        "change_angle" => ("CHANGE ANGLE", "AÇIYI DEĞİŞTİR"),
        "slides_n" => ("{} SLIDES", "{} SLAYT"),
        "notes" => ("NOTES", "NOTLAR"),
        "overview" => ("OVERVIEW", "GENEL BAKIŞ"),
        "next_slide" => ("NEXT", "SONRAKİ"),
        "prev_slide" => ("PREV", "ÖNCEKİ"),
        "ask_slide" => ("ASK ABOUT THIS SLIDE", "SLAYT HAKKINDA SOR"),
        "deck" => ("DECK", "SUNUM"),
        "outline" => ("OUTLINE", "TASLAK"),
        // Light presets
        "light_rest" => ("REST", "DİNLENME"),
        "light_key_left" => ("KEY LEFT", "SOL IŞIK"),
        "light_top" => ("TOP", "ÜST"),
        "light_right" => ("RIGHT", "SAĞ"),
        "light_low" => ("LOW", "ALÇAK"),
        "light_center" => ("CENTER", "MERKEZ"),
        "light_stage" => ("STAGE", "SAHNE"),
        // Sound, look, motion and agent permissions (os-settings keeps its own copies)
        "ui_sounds" => ("UI SOUNDS", "ARAYÜZ SESLERİ"),
        "sound_full" => ("FULL", "TAM"),
        "sound_quiet" => ("QUIET", "SESSİZ"),
        "sound_off" => ("OFF", "KAPALI"),
        "sound_keys" => ("KEY CLICKS", "TUŞ SESLERİ"),
        "sound_preview" => ("PREVIEW", "DİNLE"),
        "look" => ("LOOK", "GÖRÜNÜM"),
        "look_auto" => ("AUTO", "OTOMATİK"),
        "look_full" => ("FULL", "TAM"),
        "look_lean" => ("LEAN", "HAFİF"),
        "reduce_motion" => ("REDUCE MOTION", "HAREKETİ AZALT"),
        "perm_always_list" => ("AGENT PERMISSIONS", "AJAN İZİNLERİ"),
        "perm_revoke" => ("REVOKE", "GERİ AL"),
        "screen_sharing" => ("SCREEN SHARING: SENT TO {}", "EKRAN PAYLAŞIMI: {} SUNUCUSUNA GİDER"),
        // Intent workspaces (docs/workspaces.md 9.7)
        "workspace" => ("WORKSPACE", "ÇALIŞMA ALANI"),
        "ws_c_enabled" => ("AGENT WORKSPACES", "AJAN ÇALIŞMA ALANLARI"),
        "ws_c_background" => ("BACKGROUND REFRESH", "ARKA PLANDA YENİLEME"),
        "ws_c_browser" => ("BROWSER TABS", "TARAYICI SEKMELERİ"),
        "ws_c_learning" => ("LEARN HABITS", "ALIŞKANLIK ÖĞRENME"),
        "ws_v_off" => ("off", "kapalı"),
        "ws_v_on" => ("on", "açık"),
        "ws_v_tabs" => ("tabs", "sekmeler"),
        "ws_v_agent" => ("agent", "ajan"),
        "ws_v_paused" => ("paused", "duraklatıldı"),
        "workspace_composing" => ("Preparing this workspace…", "Bu çalışma alanı hazırlanıyor…"),
        "workspace_refresh" => ("Refresh this workspace", "Bu çalışma alanını yenile"),
        "workspace_budget" => ("Workspace budget reached for today", "Bugünkü çalışma alanı bütçesi doldu"),
        "ws_prepared" => ("{name} prepared: {items}", "{name} hazırlandı: {items}"),
        "ws_apps" => ("{} app(s)", "{} uygulama"),
        "ws_tabs" => ("{} tab(s)", "{} sekme"),
        "ws_undo" => ("Undo", "Geri al"),
        "ws_dont" => ("Don't do this", "Bunu yapma"),
        "ws_changed_outside" => ("{name} was changed outside Settings", "{name} Ayarlar dışında değiştirildi"),
        "ws_review" => ("Review", "İncele"),
        "ws_keep" => ("Keep", "Koru"),
        "ws_proposal" => ("The agent suggests a change to {name}", "Ajan {name} için bir değişiklik öneriyor"),
        "ws_accept" => ("Accept", "Kabul et"),
        "ws_reject" => ("Reject", "Reddet"),
        "ws_open_host" => ("Open {host}?", "{host} açılsın mı?"),
        "ws_consent_mismatch" => (
            "Workspace permissions were changed outside Settings; the lower setting applies",
            "Çalışma alanı izinleri Ayarlar dışında değiştirildi; düşük olan ayar geçerli",
        ),
        "ws_no_change" => ("No change", "Değişiklik yok"),
        "ws_turn_failed" => ("Failed ({})", "Başarısız ({})"),
        "ws_tiles" => ("{} tile(s)", "{} karo"),
        // The OSD (osd.rs)
        "osd_muted" => ("MUTED", "SESSİZ"),
        "osd_mic_on" => ("MICROPHONE ON", "MİKROFON AÇIK"),
        "osd_mic_off" => ("MICROPHONE OFF", "MİKROFON KAPALI"),
        // Workspace window counts (bar/wstabs.rs peek, osd.rs switch hint)
        "ws_n_windows" => ("{} WINDOWS", "{} PENCERE"),
        "ws_one_window" => ("1 WINDOW", "1 PENCERE"),
        "ws_n_tiles" => ("{} TILES", "{} KARO"),
        "ws_one_tile" => ("1 TILE", "1 KARO"),
        "ws_empty" => ("EMPTY", "BOŞ"),
        "ws_peek_hint" => ("CLICK A WINDOW TO GO THERE", "GİTMEK İÇİN BİR PENCEREYE TIKLA"),
        // Contextual bar modules (bar/context.rs)
        "ctx_mic" => ("Microphone in use", "Mikrofon kullanımda"),
        "ctx_camera" => ("Camera in use", "Kamera kullanımda"),
        "ctx_screen" => ("Screen is being shared", "Ekran paylaşılıyor"),
        "ctx_window" => ("A window is being shared", "Bir pencere paylaşılıyor"),
        "ctx_layout" => ("Keyboard layout: click for the next", "Klavye düzeni: sonraki için tıkla"),
        "ctx_awake" => ("Kept awake: click to allow sleep", "Uyanık tutuluyor: uykuya izin vermek için tıkla"),
        "ctx_awake_key" => ("KEEP AWAKE", "UYANIK TUT"),
        // The tile catalog (catalog.rs)
        "cat_search" => ("SEARCH TILES", "KARO ARA"),
        "cat_all" => ("All", "Tümü"),
        "cat_loading" => ("Reading the catalog…", "Katalog okunuyor…"),
        "cat_empty" => ("Nothing here yet", "Burada henüz bir şey yok"),
        "cat_none" => ("Nothing for \"{}\": Enter asks the agent to make it", "\"{}\" için bir şey yok: Enter ile ajan yapsın"),
        "cat_live" => ("LIVE", "CANLI"),
        "cat_k_cat" => ("CATEGORY", "KATEGORİ"),
        "cat_k_pick" => ("TILE", "KARO"),
        "cat_k_size" => ("SIZE", "BOYUT"),
        "cat_k_add" => ("ADD", "EKLE"),
        "cat_k_close" => ("CLOSE", "KAPAT"),
        "cat_k_drag" => ("DRAG ONTO THE DESKTOP TO PLACE", "YERLEŞTİRMEK İÇİN MASAÜSTÜNE SÜRÜKLE"),
        // The keyboard shortcuts sheet (keysheet.rs): its groups and the binds of hyprland.lua
        "keys_title" => ("SHORTCUTS", "KISAYOLLAR"),
        "keys_filter" => ("TYPE TO FILTER", "SÜZMEK İÇİN YAZ"),
        "keys_none" => ("NO MATCHING SHORTCUT", "EŞLEŞEN KISAYOL YOK"),
        // The workspace overview (overview.rs)
        "overview_filter" => ("Type to filter windows", "Pencereleri süzmek için yaz"),
        "overview_windows" => ("{} windows", "{} pencere"),
        "overview_ws" => ("Workspace {}", "Çalışma alanı {}"),
        "overview_hint" => (
            "Esc close   Enter go   Arrows move   Drag a window onto another workspace",
            "Esc kapat   Enter git   Oklar gez   Pencereyi başka bir çalışma alanına sürükle",
        ),
        "overview_new" => ("Describe a new workspace…", "Yeni bir çalışma alanı tarif et…"),
        "overview_new_example" => ("e.g. Write the grant proposal", "ör. Hibe başvurusunu yaz"),
        "overview_new_keys" => ("Enter: the agent builds it   Esc: back", "Enter: ajan kursun   Esc: geri"),
        "overview_new_prefix" => ("New workspace", "Yeni çalışma alanı"),
        "overview_pin" => ("Pin to all workspaces", "Tüm çalışma alanlarına sabitle"),
        "overview_unpin" => ("Unpin", "Sabitlemeyi kaldır"),
        "overview_close_window" => ("Close window", "Pencereyi kapat"),
        // Live Activities in the Island (activity.rs)
        "act_timer" => ("TIMER", "ZAMANLAYICI"),
        "act_progress" => ("PROGRESS", "İLERLEME"),
        "act_media" => ("PLAYING", "ÇALIYOR"),
        "act_call" => ("CALL", "ARAMA"),
        "act_build" => ("BUILD", "DERLEME"),
        "act_download" => ("DOWNLOAD", "İNDİRME"),
        "act_recording" => ("REC", "KAYIT"),
        "act_custom" => ("LIVE", "CANLI"),
        "act_done" => ("DONE", "BİTTİ"),
        "act_end" => ("END", "BİTİR"),
        "act_stop" => ("STOP", "DURDUR"),
        "act_open" => ("OPEN", "AÇ"),
        "act_screen" => ("Screen recording", "Ekran kaydı"),
        // First-run setup (onboardui.rs)
        "ob_setup" => ("Setup", "Kurulum"),
        "ob_skip_all" => ("Skip setup", "Kurulumu geç"),
        "ob_back" => ("Back", "Geri"),
        "ob_skip" => ("Skip", "Geç"),
        "ob_continue" => ("Continue", "Devam"),
        "ob_save" => ("Save", "Kaydet"),
        "ob_dont_save" => ("Don't save", "Kaydetme"),
        "ob_test" => ("Save and test", "Kaydet ve dene"),
        "ob_make" => ("Make them", "Oluştur"),
        "ob_done" => ("Done", "Bitti"),
        "ob_skip_key" => ("Skip this key", "Bu tuşu geç"),
        "ob_lang_title" => ("Hello. Merhaba.", "Merhaba. Hello."),
        "ob_lang_text" => ("Pick the language the OS and its agent speak. You can change it later in Settings.", "İşletim sisteminin ve ajanının konuşacağı dili seç. Sonra Ayarlar'dan değiştirebilirsin."),
        "ob_theme_title" => ("Choose a look", "Bir görünüm seç"),
        "ob_theme_text" => ("Paper is light, Graphite is dark, Signal is dark with bright accents. It changes as you pick.", "Paper açık, Graphite koyu, Signal parlak vurgulu koyu. Seçtikçe değişir."),
        "ob_name_title" => ("What should I call you?", "Sana nasıl hitap edeyim?"),
        "ob_name_text" => ("A first name or a nickname is enough.", "Bir ad ya da takma ad yeter."),
        "ob_name_hint" => ("Your name", "Adın"),
        "ob_name_consent" => ("Save keeps it as a pinned memory the agent sees in every conversation. It stays on this computer; Settings > Memory shows and deletes it.", "Kaydet, onu ajanın her konuşmada gördüğü sabit bir anı yapar. Bu bilgisayarda kalır; Ayarlar > Hafıza'da görünür ve silinir."),
        "ob_memory_off" => ("Memory is off (Settings > Memory), so nothing was saved.", "Hafıza kapalı (Ayarlar > Hafıza), hiçbir şey kaydedilmedi."),
        "ob_agent_title" => ("Your agent", "Ajanın"),
        "ob_agent_text" => ("Free models work right away; your own key unlocks stronger ones.", "Ücretsiz modeller hemen çalışır; kendi anahtarın daha güçlü modeller açar."),
        "ob_speed_title" => ("How should it run?", "Nasıl çalışsın?"),
        "ob_speed_text" => ("Turbo drops animation, blur and the moving light for older machines. Settings > Appearance changes it later.", "Turbo, eski makineler için animasyonu, bulanıklığı ve hareketli ışığı kapatır. Sonra Ayarlar > Görünüm'den değişir."),
        "ob_balanced_tag" => ("Balanced · default", "Dengeli · varsayılan"),
        "ob_balanced_title" => ("Balanced", "Dengeli"),
        "ob_balanced_text" => ("Motion, glass and the light field, tuned to this machine.", "Hareket, cam ve ışık alanı, bu makineye göre ayarlı."),
        "ob_turbo_tag" => ("Old machines", "Eski makineler"),
        "ob_turbo_title" => ("Turbo", "Turbo"),
        "ob_turbo_text" => ("No animation or blur, a still background, fewer frames.", "Animasyon ve bulanıklık yok, sabit arka plan, daha az kare."),
        "ob_speed_slow" => ("This machine looks slow, so Turbo is picked. Enter keeps it.", "Bu makine yavaş görünüyor, bu yüzden Turbo seçili. Enter ile kalır."),
        "ob_speed_later" => ("You can switch any time in Settings > Appearance.", "İstediğin zaman Ayarlar > Görünüm'den değiştirebilirsin."),
        "ob_free_tag" => ("Free · default", "Ücretsiz · varsayılan"),
        "ob_free_title" => ("OpenCode Zen free models", "OpenCode Zen ücretsiz modelleri"),
        "ob_free_text" => ("No key, nothing to pay. Busy hours can be slower.", "Anahtar yok, ödeme yok. Yoğun saatlerde yavaşlayabilir."),
        "act_screen_paused" => ("Recording paused", "Kayıt duraklatıldı"),
        "act_pause" => ("PAUSE", "DURAKLAT"),
        "act_resume" => ("RESUME", "SÜRDÜR"),
        "ob_paid_tag" => ("Your key", "Kendi anahtarın"),
        "ob_paid_title" => ("Anthropic, OpenAI and more", "Anthropic, OpenAI ve diğerleri"),
        "ob_paid_text" => ("Chat uses your account's models; the provider bills you.", "Sohbet hesabının modelleriyle; ücreti sağlayıcı alır."),
        "ob_background_free" => ("Background work (reviews, workspaces, automations) always uses free models.", "Arka plan işleri (gözden geçirme, çalışma alanları, otomasyonlar) hep ücretsiz modelleri kullanır."),
        "ob_key_title" => ("Paste your key", "Anahtarını yapıştır"),
        "ob_key_text" => ("Pick the provider, then Ctrl+V. Tab moves between providers.", "Sağlayıcıyı seç, sonra Ctrl+V. Tab sağlayıcılar arasında gezer."),
        "ob_key_hint" => ("Ctrl+V pastes the key", "Ctrl+V anahtarı yapıştırır"),
        "ob_key_len" => ("{} CHARACTERS", "{} KARAKTER"),
        "ob_key_where" => ("It goes to ~/.config/os/secrets.env, readable only by you. It is never shown again.", "~/.config/os/secrets.env dosyasına gider, yalnız sen okuyabilirsin. Bir daha gösterilmez."),
        "ob_key_saving" => ("Saving the key…", "Anahtar kaydediliyor…"),
        "ob_key_testing" => ("Saved. Asking the provider for one short answer…", "Kaydedildi. Sağlayıcıdan kısa bir yanıt isteniyor…"),
        "ob_key_works" => ("It works: the provider answered in {} ms.", "Çalışıyor: sağlayıcı {} ms'de yanıt verdi."),
        "ob_key_failed" => ("Saved, but the test failed: {}", "Kaydedildi ama deneme başarısız: {}"),
        "ob_intents_title" => ("What do you do?", "Ne yaparsın?"),
        "ob_intents_text" => ("Pick up to two. Each becomes a workspace with starter tiles the agent can change.", "En fazla iki tane seç. Her biri hazır karolarla bir çalışma alanı olur."),
        "ob_intents_none" => ("Space or a click picks one. Nothing picked: Continue makes nothing.", "Boşluk ya da tıklama seçer. Seçim yoksa Devam hiçbir şey oluşturmaz."),
        "ob_making" => ("Making the workspaces…", "Çalışma alanları oluşturuluyor…"),
        "ob_made" => ("Made {}.", "Oluşturuldu: {}."),
        "ob_tiles" => ("{} tiles", "{} karo"),
        "ob_made_rule" => (" Example automation \"{}\" is off (Settings > Automations).", " Örnek otomasyon \"{}\" kapalı (Ayarlar > Otomasyonlar)."),
        "ob_make_failed" => ("Could not make them: {}", "Oluşturulamadı: {}"),
        "ob_t_launcher" => ("Open anything", "Her şeyi aç"),
        "ob_t_launcher_text" => ("The launcher finds apps, files and settings. Press it now; Esc closes it.", "Başlatıcı uygulamaları, dosyaları ve ayarları bulur. Şimdi bas; Esc kapatır."),
        "ob_t_ask" => ("Ask about anything", "Her şeyi sor"),
        "ob_t_ask_text" => ("Ask the agent about a selection or part of the screen. Esc just opens the input.", "Ajana bir seçimi ya da ekranın bir parçasını sor. Esc yalnız girişi açar."),
        "ob_t_overview" => ("See everything", "Hepsini gör"),
        "ob_t_overview_text" => ("Every workspace and its windows at once. The key left of 1.", "Tüm çalışma alanları ve pencereleri bir arada. 1'in solundaki tuş."),
        "ob_t_workspaces" => ("Next workspace", "Sonraki çalışma alanı"),
        "ob_t_workspaces_text" => ("Workspaces keep each activity apart. Super+1 to 9 goes straight to one.", "Çalışma alanları her işi ayrı tutar. Super+1-9 doğrudan birine gider."),
        "ob_t_sessions" => ("Your conversations", "Konuşmaların"),
        "ob_t_sessions_text" => ("Earlier conversations with the agent, to pick up where you left off.", "Ajanla önceki konuşmalar; kaldığın yerden devam etmek için."),
        "ob_t_press" => ("Press it now", "Şimdi bas"),
        "ob_t_done" => ("That's it", "İşte bu"),
        "ob_finish_title" => ("You're set.", "Hazırsın."),
        "ob_finish_title_name" => ("You're set, {}.", "Hazırsın, {}."),
        "ob_finish_text" => ("The orb is your agent. Ask it for anything; it answers on the desktop.", "Küre ajanın. Ondan her şeyi iste; masaüstünde yanıtlar."),
        "ob_finish_made" => ("Your workspaces: {}", "Çalışma alanların: {}"),
        "ob_finish_brief" => ("Morning brief on weekdays at {}", "Sabah özeti hafta içi {}"),
        "ob_pw_title" => ("A password?", "Parola ister misin?"),
        "ob_pw_text" => ("Optional. Without one, anyone at this computer opens it with Enter.", "İsteğe bağlı. Parola yoksa bu bilgisayardaki herkes Enter ile açar."),
        "ob_pw_lock" => ("It locks the screen: the lock asks for it.", "Ekranı kilitler: kilit ekranı onu sorar."),
        "ob_pw_admin" => ("System changes that ask for an administrator ask for it.", "Yönetici isteyen sistem değişiklikleri onu sorar."),
        "ob_pw_none" => ("Set it in a terminal: type it twice, nothing shows while you type. It is kept only by the system.", "Bir terminalde belirle: iki kez yaz, yazarken bir şey görünmez. Yalnızca sistem saklar."),
        "ob_pw_has" => ("This account has a password. Change it any time in Settings > User.", "Bu hesabın parolası var. Ayarlar > Kullanıcı'dan istediğin zaman değiştir."),
        "ob_pw_opened" => ("The terminal is open. Set the password there, then press Continue.", "Terminal açık. Parolayı orada belirle, sonra Devam'a bas."),
        "ob_pw_set" => ("Set password", "Parola belirle"),
        "ob_pw_press_enter" => ("Press Enter to close.", "Kapatmak için Enter'a bas."),
        "ob_brief_title" => ("A morning brief?", "Sabah özeti ister misin?"),
        "ob_brief_text" => (
            "On weekday mornings the agent reads your day and sends you a few lines.",
            "Hafta içi sabahları ajan gününe bakar ve sana birkaç satır yollar.",
        ),
        "ob_brief_yes" => ("Yes", "Evet"),
        "ob_brief_weekdays" => ("Weekdays at", "Hafta içi saat"),
        "ob_brief_what" => (
            "Calendar, reminders, notifications that waited, the weather. ↑ ↓ move the time.",
            "Takvim, hatırlatıcılar, bekleyen bildirimler, hava durumu. ↑ ↓ saati değiştirir.",
        ),
        "ob_brief_no" => ("No", "Hayır"),
        "ob_brief_no_title" => ("No brief", "Özet yok"),
        "ob_brief_later" => ("Add it any time in Settings > Automations.", "Sonra Otomasyonlar'dan eklenir."),
        "ob_brief_note" => (
            "A scheduled job on free models. Its words, time and where it lands are yours to change in Settings > Automations.",
            "Ücretsiz modellerle çalışan zamanlanmış bir iş. Sözleri, saati ve nereye düşeceği Ayarlar > Otomasyonlar'dan değişir.",
        ),
        "ob_finish_orb" => ("The orb says hello once and points at one thing to try.", "Küre bir kez merhaba der ve denenecek bir şey gösterir."),
        "ob_finish_again" => ("Settings > About runs this setup again.", "Ayarlar > Hakkında bu kurulumu yeniden çalıştırır."),
        // The away card (away.rs).
        "away_title" => ("WHILE YOU WERE AWAY", "SEN YOKKEN"),
        "away_min" => ("{} MIN", "{} DK"),
        "away_hours" => ("{} H", "{} SA"),
        "away_summarise" => ("SUMMARISE", "ÖZETLE"),
        "away_summarising" => ("SUMMARISING…", "ÖZETLENİYOR…"),
        "away_ai" => ("AI-WRITTEN", "YZ YAZDI"),
        "away_c_notes" => ("NOTIFICATIONS", "BİLDİRİM"),
        "away_c_needs" => ("NEEDS YOU", "SENİ BEKLİYOR"),
        "away_c_done" => ("DONE", "BİTTİ"),
        "away_c_reminders" => ("REMINDERS", "HATIRLATICI"),
        "away_c_rules" => ("AUTOMATIONS", "OTOMASYON"),
        "away_c_agent" => ("AGENT", "AJAN"),
        "away_c_day" => ("DAY NOTES", "GÜN NOTU"),
        "away_finished" => ("FINISHED", "BİTTİ"),
        "away_reminder" => ("REMINDER", "HATIRLATICI"),
        "away_left" => ("{} MIN LEFT", "{} DK KALDI"),
        "away_battery" => ("BATTERY {}%", "PİL %{}"),
        "away_charging" => ("CHARGING", "ŞARJ OLUYOR"),
        "away_wired" => ("WIRED", "KABLOLU"),
        "away_no_net" => ("OFFLINE", "ÇEVRİMDIŞI"),
        "away_tomorrow" => ("TOMORROW", "YARIN"),
        // The ambient face (ambient.rs).
        "face_next" => ("NEXT", "SIRADA"),
        "face_reminder" => ("REMINDER", "HATIRLATICI"),
        "face_now" => ("NOW", "ŞİMDİ"),
        "face_weather" => ("WEATHER", "HAVA"),
        "face_waiting" => ("WAITING", "BEKLEYEN"),
        "face_one" => ("1 NOTIFICATION", "1 BİLDİRİM"),
        "face_many" => ("{} NOTIFICATIONS", "{} BİLDİRİM"),
        _ => return None,
    })
}

/// Translated string for `key`; unknown keys return the key itself.
pub fn t(key: &'static str) -> &'static str {
    match pair(key) {
        Some((en, tr)) => match lang() {
            Lang::En => en,
            Lang::Tr => tr,
        },
        None => key,
    }
}

/// Caption verb for a tool call title (raw tool names stay out of the UI).
pub fn tool_verb(title: &str) -> &'static str {
    let t = title.to_lowercase();
    let key = if t.contains("render_ui") || t.contains("tile_kit") || t.contains("tile_patch") {
        "tool_building"
    } else if t.contains("remove_ui") {
        "tool_removing"
    } else if t.contains("list_ui") {
        "tool_looking"
    } else if t.contains("health") {
        "tool_checking"
    } else if t.contains("discard") || t.contains("attic") || t.contains("restore") {
        "tool_attic"
    } else if t.contains("fetch") || t.contains("web") || t.contains("read") || t.contains("http") {
        "tool_reading"
    } else if t.contains("bash") || t.contains("shell") || t.contains("command") {
        "tool_running"
    } else {
        "tool_working"
    };
    self::t(key)
}

/// Uppercase that respects the UI language (Turkish: i -> İ, ı -> I).
pub trait Upper {
    fn upper(&self) -> String;
}

impl Upper for str {
    fn upper(&self) -> String {
        if lang() == Lang::Tr {
            self.chars().map(|c| match c {
                'i' => "İ".to_string(),
                'ı' => "I".to_string(),
                c => c.to_uppercase().to_string(),
            }).collect()
        } else {
            self.to_uppercase()
        }
    }
}

/// Lowercase that respects the UI language (Turkish: I -> ı, İ -> i), for case-insensitive filters.
pub fn lower(text: &str) -> String {
    if lang() == Lang::Tr {
        text.chars().map(|c| match c {
            'I' => "ı".to_string(),
            'İ' => "i".to_string(),
            c => c.to_lowercase().to_string(),
        }).collect()
    } else {
        text.to_lowercase()
    }
}

pub fn tf(key: &'static str, arg: impl std::fmt::Display) -> String {
    t(key).replacen("{}", &arg.to_string(), 1)
}

pub fn weekdays_short() -> [&'static str; 7] {
    match lang() {
        Lang::En => ["MON", "TUE", "WED", "THU", "FRI", "SAT", "SUN"],
        Lang::Tr => ["PZT", "SAL", "ÇAR", "PER", "CUM", "CMT", "PAZ"],
    }
}

pub fn months_short() -> [&'static str; 12] {
    match lang() {
        Lang::En => ["JAN", "FEB", "MAR", "APR", "MAY", "JUN", "JUL", "AUG", "SEP", "OCT", "NOV", "DEC"],
        Lang::Tr => ["OCA", "ŞUB", "MAR", "NİS", "MAY", "HAZ", "TEM", "AĞU", "EYL", "EKİ", "KAS", "ARA"],
    }
}
