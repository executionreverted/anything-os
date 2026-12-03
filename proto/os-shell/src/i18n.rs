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
        "empty_line" => ("NO TILES YET, ASK THE ORB", "HENÜZ KARO YOK, ORB'A SOR"),
        "new_building" => ("BUILDING", "YAPILIYOR"),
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
        "capture_open" => ("Open", "Aç"),
        "capture_annotate" => ("Annotate", "Üzerine çiz"),
        "capture_ask" => ("Ask the agent about it", "Ajana sor"),
        "capture_delete" => ("Delete", "Sil"),
        "rec_stop" => ("Stop recording", "Kaydı durdur"),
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
        "m_new_window" => ("New window", "Yeni pencere"),
        "m_copied" => ("COPIED", "KOPYALANDI"),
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
        "ws_activity" => ("Activity", "Etkinlik"),
        "ws_activity_empty" => ("Nothing prepared yet", "Henüz hazırlanan bir şey yok"),
        "ws_consent_mismatch" => (
            "Workspace permissions were changed outside Settings; the lower setting applies",
            "Çalışma alanı izinleri Ayarlar dışında değiştirildi; düşük olan ayar geçerli",
        ),
        "ws_no_change" => ("No change", "Değişiklik yok"),
        "ws_turn_failed" => ("Failed ({})", "Başarısız ({})"),
        "ws_tools" => ("{} tool call(s)", "{} araç çağrısı"),
        // The OSD (osd.rs)
        "osd_muted" => ("MUTED", "SESSİZ"),
        "osd_mic_on" => ("MICROPHONE ON", "MİKROFON AÇIK"),
        "osd_mic_off" => ("MICROPHONE OFF", "MİKROFON KAPALI"),
        // The keyboard shortcuts sheet (keysheet.rs): its groups and the binds of hyprland.lua
        "keys_title" => ("SHORTCUTS", "KISAYOLLAR"),
        "keys_filter" => ("TYPE TO FILTER", "SÜZMEK İÇİN YAZ"),
        "keys_none" => ("NO MATCHING SHORTCUT", "EŞLEŞEN KISAYOL YOK"),
        "keys_g_apps" => ("APPS", "UYGULAMALAR"),
        "keys_g_window" => ("WINDOWS", "PENCERELER"),
        "keys_g_workspace" => ("WORKSPACES", "ÇALIŞMA ALANLARI"),
        "keys_g_media" => ("MEDIA AND HARDWARE", "MEDYA VE DONANIM"),
        "keys_g_capture" => ("CAPTURE", "YAKALAMA"),
        "keys_g_system" => ("SYSTEM", "SİSTEM"),
        "keys_g_other" => ("OTHER", "DİĞER"),
        "bind_apps_terminal" => ("Terminal", "Terminal"),
        "bind_apps_browser" => ("Browser", "Tarayıcı"),
        "bind_apps_launcher" => ("App launcher", "Uygulama başlatıcı"),
        "bind_apps_settings" => ("Shell settings", "Kabuk ayarları"),
        "bind_apps_keys" => ("Keyboard shortcuts", "Klavye kısayolları"),
        "bind_capture_ask" => ("Ask about the selection or a region", "Seçimi ya da bir alanı sor"),
        "bind_capture_shot_region" => ("Screenshot of a region", "Bir alanın ekran görüntüsü"),
        "bind_capture_shot_full" => ("Screenshot of the screen", "Ekranın görüntüsü"),
        "bind_capture_shot_window" => ("Screenshot of the active window", "Etkin pencerenin görüntüsü"),
        "bind_capture_record" => ("Start or stop recording the screen", "Ekran kaydını başlat ya da durdur"),
        "bind_capture_clipboard" => ("Clipboard history", "Pano geçmişi"),
        "bind_capture_emoji" => ("Emoji and symbols", "Emoji ve semboller"),
        "bind_window_close" => ("Close window", "Pencereyi kapat"),
        "bind_window_fullscreen" => ("Fullscreen", "Tam ekran"),
        "bind_window_float" => ("Float or tile", "Yüzdür ya da döşe"),
        "bind_window_focus" => ("Move focus", "Odağı taşı"),
        "bind_window_move" => ("Move window", "Pencereyi taşı"),
        "bind_window_resize" => ("Resize window", "Pencereyi boyutlandır"),
        "bind_window_minimize" => ("Minimize to the shelf", "Rafa küçült"),
        "bind_window_switch" => ("Switch windows", "Pencereler arasında geç"),
        "bind_window_drag" => ("Drag window", "Pencereyi sürükle"),
        "bind_window_drag_resize" => ("Resize with the mouse", "Fareyle boyutlandır"),
        "bind_workspace_go" => ("Go to workspace", "Çalışma alanına git"),
        "bind_workspace_send" => ("Send window to workspace", "Pencereyi çalışma alanına gönder"),
        "bind_media_volume_up" => ("Volume up", "Sesi aç"),
        "bind_media_volume_down" => ("Volume down", "Sesi kıs"),
        "bind_media_mute" => ("Mute", "Sessize al"),
        "bind_media_mic" => ("Microphone on or off", "Mikrofonu aç ya da kapat"),
        "bind_media_brightness_up" => ("Brighter", "Parlaklığı artır"),
        "bind_media_brightness_down" => ("Dimmer", "Parlaklığı azalt"),
        "bind_media_play" => ("Play or pause", "Oynat ya da duraklat"),
        "bind_media_next" => ("Next track", "Sonraki parça"),
        "bind_media_prev" => ("Previous track", "Önceki parça"),
        "bind_system_lock" => ("Lock screen", "Ekranı kilitle"),
        "bind_system_power" => ("Power menu", "Güç menüsü"),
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

/// The translation of a key built at run time (None when there is none).
pub fn lookup(key: &str) -> Option<&'static str> {
    pair(key).map(|(en, tr)| if lang() == Lang::Tr { tr } else { en })
}

/// Caption verb for a tool call title (raw tool names stay out of the UI).
pub fn tool_verb(title: &str) -> &'static str {
    let t = title.to_lowercase();
    let key = if t.contains("render_ui") {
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
