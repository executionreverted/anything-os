//! UI string table. Code is English; every user-visible string goes through `t(key)`.
//! Language: OS_LANG env ("en" | "tr") or ~/.config/os/settings.json {"lang": "tr"}; default English.
//! Unlike the shell, the language can change at runtime (the LANGUAGE section switches it live).
use std::sync::atomic::{AtomicU8, Ordering};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Lang {
    En,
    Tr,
}

impl Lang {
    pub fn code(self) -> &'static str {
        match self {
            Lang::En => "en",
            Lang::Tr => "tr",
        }
    }

    pub fn from_code(s: &str) -> Lang {
        if s.starts_with("tr") {
            Lang::Tr
        } else {
            Lang::En
        }
    }
}

// 0 = not initialised, 1 = en, 2 = tr
static LANG: AtomicU8 = AtomicU8::new(0);

pub fn lang() -> Lang {
    match LANG.load(Ordering::Relaxed) {
        1 => Lang::En,
        2 => Lang::Tr,
        _ => {
            let l = std::env::var("OS_LANG")
                .ok()
                .or_else(|| crate::sys::read_json(&crate::sys::settings_path()).ok().and_then(|v| v["lang"].as_str().map(str::to_string)))
                .map(|s| Lang::from_code(&s))
                .unwrap_or(Lang::En);
            set_lang(l);
            l
        }
    }
}

pub fn set_lang(l: Lang) {
    LANG.store(if l == Lang::Tr { 2 } else { 1 }, Ordering::Relaxed);
}

fn pair(key: &str) -> Option<(&'static str, &'static str)> {
    Some(match key {
        "settings" => ("SETTINGS", "AYARLAR"),
        "ws_prompts" => ("COMPOSE PROMPTS PER DAY", "GÜNLÜK DÜZENLEME İSTEMİ"),
        "ws_prompts_note" => (
            "How many times a day the agent may prepare a workspace's tiles. Each one is a model request.",
            "Ajanın bir çalışma alanının kutucuklarını günde kaç kez hazırlayabileceği. Her biri bir model isteğidir."
        ),
        "ws_consent_where" => (
            "Turning workspaces, background refresh, browser tabs and learning on or off is in the orb's settings.",
            "Çalışma alanlarını, arka planda yenilemeyi, tarayıcı sekmelerini ve öğrenmeyi açıp kapatmak kürenin ayarlarındadır."
        ),
        "ws_list" => ("WORKSPACES", "ÇALIŞMA ALANLARI"),
        "ws_open_folder" => ("OPEN WORKSPACE FOLDER", "ÇALIŞMA ALANI KLASÖRÜNÜ AÇ"),
        "ws_none" => ("NO WORKSPACES", "ÇALIŞMA ALANI YOK"),
        "ws_unreadable" => ("THIS DEFINITION CANNOT BE READ", "BU TANIM OKUNAMIYOR"),
        "ws_label_en" => ("LABEL IN ENGLISH", "AD (İNGİLİZCE)"),
        "ws_label_tr" => ("LABEL IN TURKISH", "AD (TÜRKÇE)"),
        "ws_brief" => ("WHAT IT IS FOR", "NE İÇİN"),
        "ws_hints" => ("TILE HINTS, SEPARATED BY ;", "KUTUCUK İPUÇLARI (; İLE AYIRIN)"),
        "ws_urls" => ("BROWSER URLS, SEPARATED BY ;", "TARAYICI ADRESLERİ (; İLE AYIRIN)"),
        "ws_apps" => ("APPS", "UYGULAMALAR"),
        "ws_data" => ("DATA THE AGENT MAY USE", "AJANIN KULLANABİLECEĞİ VERİ"),
        "ws_web" => ("WEB", "WEB"),
        "ws_local" => ("LOCAL: {}", "YEREL: {}"),
        "ws_refresh" => ("REFRESH", "YENİLEME"),
        "ws_manual" => ("ONLY WHEN I ASK", "YALNIZCA BEN İSTEYİNCE"),
        "ws_enabled" => ("ENABLED", "ETKİN"),
        "loading" => ("LOADING…", "YÜKLENİYOR…"),
        "not_available" => ("NOT AVAILABLE", "KULLANILAMIYOR"),
        "saved" => ("SAVED", "KAYDEDİLDİ"),
        "save" => ("SAVE", "KAYDET"),
        "cancel" => ("CANCEL", "VAZGEÇ"),
        "missing_cmd" => ("{} IS NOT INSTALLED", "{} KURULU DEĞİL"),
        "timed_out" => ("{} DID NOT ANSWER IN TIME", "{} ZAMANINDA YANIT VERMEDİ"),
        "press_again" => ("PRESS AGAIN", "TEKRAR BAS"),
        "present" => ("PRESENT", "VAR"),
        "absent" => ("MISSING", "YOK"),
        "forget" => ("FORGET", "UNUT"),
        "forgotten" => ("FORGOTTEN: {}", "UNUTULDU: {}"),
        "disconnect" => ("DISCONNECT", "BAĞLANTIYI KES"),
        "disconnected_from" => ("DISCONNECTED: {}", "BAĞLANTI KESİLDİ: {}"),
        "name" => ("NAME", "AD"),
        "restart_done" => ("SHELL RESTARTING", "KABUK YENİDEN BAŞLIYOR"),
        "restart_none" => ("THE SHELL IS NOT RUNNING", "KABUK ÇALIŞMIYOR"),
        "lang_saved" => ("LANGUAGE SAVED: {}", "DİL KAYDEDİLDİ: {}"),
        "env_override" => ("OS_LANG IS SET IN THE ENVIRONMENT AND OVERRIDES THIS", "ORTAMDA OS_LANG AYARLI VE BUNU GEÇERSİZ KILIYOR"),
        "monitor" => ("MONITOR", "MONİTÖR"),
        "resolution" => ("RESOLUTION", "ÇÖZÜNÜRLÜK"),
        "refresh_rate" => ("REFRESH RATE", "YENİLEME HIZI"),
        "scale" => ("SCALE", "ÖLÇEK"),
        "no_monitors" => ("NO MONITORS REPORTED", "MONİTÖR BULUNAMADI"),
        "audio_server" => ("AUDIO SERVER", "SES SUNUCUSU"),
        "output" => ("OUTPUT", "ÇIKIŞ"),
        "input" => ("INPUT", "GİRİŞ"),
        "no_outputs" => ("NO OUTPUT DEVICES", "ÇIKIŞ AYGITI YOK"),
        "no_inputs" => ("NO INPUT DEVICES", "GİRİŞ AYGITI YOK"),
        "applications" => ("APPLICATIONS", "UYGULAMALAR"),
        "nothing_playing" => ("NOTHING IS PLAYING OR RECORDING", "ÇALAN YA DA KAYDEDEN YOK"),
        "rec" => ("REC", "KAYIT"),
        "mute" => ("MUTE", "SESSİZ"),
        "unmute" => ("UNMUTE", "SESİ AÇ"),
        "muted" => ("MUTED", "SESSİZDE"),
        "sound_missing" => (
            "No audio server answered. The OS uses PipeWire: install pipewire, wireplumber and pipewire-pulse, then start them (systemctl --user start pipewire wireplumber pipewire-pulse).",
            "Ses sunucusu yanıt vermedi. Sistem PipeWire kullanır: pipewire, wireplumber ve pipewire-pulse kurulup başlatılmalı (systemctl --user start pipewire wireplumber pipewire-pulse).",
        ),
        "connection" => ("CONNECTION", "BAĞLANTI"),
        "no_connection" => ("NOT CONNECTED", "BAĞLI DEĞİL"),
        "no_wifi" => ("NO WI-FI NETWORKS FOUND", "WI-FI AĞI BULUNAMADI"),
        "no_wifi_device" => ("NO WI-FI DEVICE", "WI-FI AYGITI YOK"),
        "rescan" => ("RESCAN", "YENİDEN TARA"),
        "connect" => ("CONNECT", "BAĞLAN"),
        "connecting" => ("CONNECTING…", "BAĞLANIYOR…"),
        "connected_to" => ("CONNECTED TO {}", "BAĞLANDI: {}"),
        "password" => ("PASSWORD", "ŞİFRE"),
        "password_hint" => ("ENTER CONNECTS, ESC CANCELS", "ENTER BAĞLANIR, ESC VAZGEÇER"),
        "open_network" => ("OPEN NETWORK", "AÇIK AĞ"),
        "nmcli_missing" => ("NetworkManager (nmcli) is not installed or not running.", "NetworkManager (nmcli) kurulu değil ya da çalışmıyor."),
        "gateway" => ("GATEWAY", "AĞ GEÇİDİ"),
        "radio_on" => ("WI-FI ON", "WI-FI AÇIK"),
        "radio_off" => ("WI-FI OFF", "WI-FI KAPALI"),
        "radio_hw_missing" => ("NO WI-FI HARDWARE, OR IT IS BLOCKED (RFKILL)", "WI-FI DONANIMI YOK YA DA ENGELLİ (RFKILL)"),
        "hidden_network" => ("HIDDEN NETWORK", "GİZLİ AĞ"),
        "network_name" => ("NETWORK NAME (SSID)", "AĞ ADI (SSID)"),
        "hidden_hint" => ("TAB SWITCHES FIELDS. LEAVE THE PASSWORD EMPTY FOR AN OPEN NETWORK", "TAB ALAN DEĞİŞTİRİR. AÇIK AĞ İÇİN ŞİFREYİ BOŞ BIRAK"),
        "saved_tag" => ("SAVED", "KAYITLI"),
        "signal" => ("SIGNAL", "SİNYAL"),
        "security" => ("SECURITY", "GÜVENLİK"),
        "channel" => ("CHANNEL AND RATE", "KANAL VE HIZ"),
        "saved_networks" => ("SAVED NETWORKS", "KAYITLI AĞLAR"),
        "no_saved" => ("NO SAVED WI-FI NETWORKS", "KAYITLI WI-FI AĞI YOK"),
        "autoconnect" => ("AUTO", "OTOMATİK"),
        "manual" => ("MANUAL", "ELLE"),
        "forget_hint" => ("FORGET DELETES THE PROFILE AND ITS STORED PASSWORD", "UNUT, PROFİLİ VE KAYITLI ŞİFRESİNİ SİLER"),
        "adapter" => ("ADAPTER", "ADAPTÖR"),
        "address" => ("ADDRESS", "ADRES"),
        "power_on" => ("BLUETOOTH ON", "BLUETOOTH AÇIK"),
        "power_off" => ("BLUETOOTH OFF", "BLUETOOTH KAPALI"),
        "visible_to_others" => ("VISIBLE TO OTHER DEVICES", "DİĞER AYGITLARA GÖRÜNÜR"),
        "hidden_from_others" => ("HIDDEN FROM OTHER DEVICES", "DİĞER AYGITLARDAN GİZLİ"),
        "scan" => ("SCAN", "TARA"),
        "scanning" => ("SCANNING…", "TARANIYOR…"),
        "scanning_for" => ("SEARCHING FOR {} SECONDS. NEW DEVICES APPEAR BELOW", "{} SANİYE ARANIYOR. YENİ AYGITLAR AŞAĞIDA GÖRÜNÜR"),
        "scan_done" => ("SCAN FINISHED", "TARAMA BİTTİ"),
        "paired_devices" => ("PAIRED DEVICES", "EŞLENMİŞ AYGITLAR"),
        "nearby_devices" => ("NEARBY DEVICES", "YAKINDAKİ AYGITLAR"),
        "no_paired" => ("NO PAIRED DEVICES", "EŞLENMİŞ AYGIT YOK"),
        "no_nearby" => ("NONE FOUND. PRESS SCAN", "BULUNAMADI. TARA TUŞUNA BAS"),
        "bt_off" => ("BLUETOOTH IS OFF", "BLUETOOTH KAPALI"),
        "pair" => ("PAIR", "EŞLE"),
        "paired_with" => ("PAIRED: {}", "EŞLENDİ: {}"),
        "working" => ("WORKING…", "ÇALIŞIYOR…"),
        "battery" => ("BATTERY {}", "PİL {}"),
        "pair_hint" => (
            "PUT THE DEVICE IN PAIRING MODE FIRST. DEVICES THAT ASK FOR A PIN ARE NOT SUPPORTED YET",
            "ÖNCE AYGITI EŞLEME KİPİNE AL. PIN İSTEYEN AYGITLAR HENÜZ DESTEKLENMİYOR",
        ),
        "bt_missing" => (
            "Bluetooth is not available: the BlueZ service is not installed or not running.",
            "Bluetooth kullanılamıyor: BlueZ hizmeti kurulu değil ya da çalışmıyor.",
        ),
        "bt_no_adapter" => ("No Bluetooth adapter was found on this machine.", "Bu makinede Bluetooth adaptörü bulunamadı."),
        "bt_packages" => (
            "Needs the packages bluez and bluez-utils, and the service: systemctl enable --now bluetooth.",
            "bluez ve bluez-utils paketleri ile hizmet gerekir: systemctl enable --now bluetooth.",
        ),
        "bt_headphones" => ("HEADPHONES", "KULAKLIK"),
        "bt_speaker" => ("AUDIO", "SES"),
        "bt_keyboard" => ("KEYBOARD", "KLAVYE"),
        "bt_mouse" => ("MOUSE", "FARE"),
        "bt_gamepad" => ("GAMEPAD", "OYUN KUMANDASI"),
        "bt_phone" => ("PHONE", "TELEFON"),
        "bt_device" => ("DEVICE", "AYGIT"),
        "harness" => ("HARNESS", "HARNESS"),
        "found" => ("✓", "✓"),
        "use" => ("USE", "KULLAN"),
        "in_use" => ("IN USE", "KULLANIMDA"),
        "not_installed" => ("NOT INSTALLED", "KURULU DEĞİL"),
        "harness_note" => ("CLI: LOGIN AND MODELS. ACP: WHAT THE SHELL TALKS TO", "CLI: GİRİŞ VE MODELLER. ACP: KABUĞUN KONUŞTUĞU PROGRAM"),
        "acp_command" => ("ACP COMMAND", "ACP KOMUTU"),
        "harness_hint" => ("CLICK TO EDIT, ENTER SAVES", "DÜZENLEMEK İÇİN TIKLA, ENTER KAYDEDER"),
        "default" => ("DEFAULT", "VARSAYILAN"),
        "approve_ask" => ("ASK EVERY TIME", "HER SEFERİNDE SOR"),
        "approve_session" => ("ASK ONCE PER COMMAND", "KOMUT BAŞINA BİR KEZ SOR"),
        "approve_all" => ("ALLOW EVERYTHING", "HER ŞEYE İZİN VER"),
        "approve_ask_desc" => ("Every command that needs permission asks you first.", "İzin gerektiren her komut önce sana sorulur."),
        "approve_session_desc" => (
            "After you allow a command once, the same command runs without asking until the agent session restarts.",
            "Bir komuta bir kez izin verdikten sonra aynı komut, ajan oturumu yeniden başlayana kadar sormadan çalışır.",
        ),
        "approve_all_desc" => ("No prompts at all: the agent runs whatever it decides to.", "Hiç sorulmaz: ajan karar verdiği her şeyi çalıştırır."),
        "approve_all_warning" => (
            "ALLOW EVERYTHING LETS THE AGENT RUN DESTRUCTIVE COMMANDS (RM, SUDO, PACMAN) WITHOUT ASKING",
            "HER ŞEYE İZİN VER, AJANIN YIKICI KOMUTLARI (RM, SUDO, PACMAN) SORMADAN ÇALIŞTIRMASINA İZİN VERİR",
        ),
        "approvals_forgotten" => ("SESSION APPROVALS FORGOTTEN", "OTURUM ONAYLARI UNUTULDU"),
        "min" => ("MIN", "DK"),
        "model_options" => ("MODEL & THINKING", "MODEL VE DÜŞÜNME"),
        "no_prefs" => ("NOTHING SAVED, THE HARNESS DEFAULTS APPLY", "KAYIT YOK, HARNESS VARSAYILANLARI GEÇERLİ"),
        "reset" => ("RESET", "SIFIRLA"),
        "agent_note" => (
            "These are chosen on the orb: right-click it and choose Settings, where every option the harness offers is listed. Reset returns to the harness default in the next session.",
            "Bunlar orb'dan seçilir: sağ tıklayıp Ayarlar'ı seç; harness'ın sunduğu tüm seçenekler orada listelenir. Sıfırla, sonraki oturumda harness varsayılanına döner.",
        ),
        "api_keys" => ("API KEYS", "API ANAHTARLARI"),
        "key_set" => ("SET", "AYARLI"),
        "key_not_set" => ("NOT SET", "AYARSIZ"),
        "set_key" => ("ENTER", "GİR"),
        "change" => ("CHANGE", "DEĞİŞTİR"),
        "clear" => ("CLEAR", "SİL"),
        "key_hint" => ("PASTE OR TYPE THE KEY. ENTER SAVES, ESC CANCELS", "ANAHTARI YAPIŞTIR YA DA YAZ. ENTER KAYDEDER, ESC VAZGEÇER"),
        "key_saved" => ("SAVED: {}", "KAYDEDİLDİ: {}"),
        "key_cleared" => ("CLEARED: {}", "SİLİNDİ: {}"),
        "key_invalid" => ("THE KEY MUST BE ONE LINE", "ANAHTAR TEK SATIR OLMALI"),
        "secrets_open" => (
            "SECRETS.ENV IS READABLE BY OTHERS (MODE {}). SAVING A KEY SETS 600",
            "SECRETS.ENV BAŞKALARINCA OKUNABİLİR (MOD {}). ANAHTAR KAYDETMEK 600 YAPAR",
        ),
        "keys_note" => (
            "Values are never shown. Keys are loaded when you log in: log out and in again for the agent to see a change.",
            "Değerler hiç gösterilmez. Anahtarlar oturum açılırken yüklenir: ajanın değişikliği görmesi için çıkış yapıp yeniden gir.",
        ),
        "restart" => ("RESTART", "YENİDEN BAŞLAT"),
        "agent_restarting" => ("AGENT RECONNECTING", "AJAN YENİDEN BAĞLANIYOR"),
        "saved_restart" => ("SAVED, APPLIES AFTER A SHELL RESTART", "KAYDEDİLDİ, KABUK YENİDEN BAŞLAYINCA GEÇERLİ"),
        "env_agent_override" => ("OS_AGENT_CMD IS SET IN THE ENVIRONMENT", "ORTAMDA OS_AGENT_CMD AYARLI"),
        "folder_missing" => ("FOLDER DOES NOT EXIST YET", "KLASÖR HENÜZ YOK"),
        "env_attic_override" => ("OS_ATTIC_DAYS IS SET IN THE ENVIRONMENT", "ORTAMDA OS_ATTIC_DAYS AYARLI"),
        "cores" => ("{} CORES", "{} ÇEKİRDEK"),
        "unknown" => ("UNKNOWN", "BİLİNMİYOR"),
        "software_render" => ("SOFTWARE RENDERING", "YAZILIMLA ÇİZİM"),
        // Home
        "back" => ("Back", "Geri"),
        "search_placeholder" => ("TYPE TO SEARCH SETTINGS", "AYARLARDA ARAMAK İÇİN YAZ"),
        "no_results" => ("NOTHING MATCHES", "EŞLEŞEN YOK"),
        "on" => ("ON", "AÇIK"),
        "off" => ("OFF", "KAPALI"),
        "open" => ("Open", "Aç"),
        "previous" => ("Previous", "Önceki"),
        "next" => ("Next", "Sonraki"),
        "less" => ("Less", "Azalt"),
        "more" => ("More", "Artır"),
        "ask" => ("Ask the agent", "Ajana sor"),
        "ask_prompt" => ("Help me with {} (Settings, {}).", "{} ayarında bana yardım et (Ayarlar, {})."),
        "ask_now" => ("It is now {}.", "Şu an: {}."),
        "asked" => ("SENT TO THE AGENT", "AJANA GÖNDERİLDİ"),
        "opened_terminal" => ("OPENED IN A TERMINAL", "TERMİNALDE AÇILDI"),
        "press_enter" => ("Press Enter to close.", "Kapatmak için Enter'a bas."),
        "never" => ("NEVER", "ASLA"),
        "hour_short" => ("H", "SA"),
        "applying" => ("APPLYING…", "UYGULANIYOR…"),
        "not_found" => ("NOT FOUND", "YOK"),
        "count_workspaces" => ("{} WORKSPACES", "{} ÇALIŞMA ALANI"),
        "count_connected" => ("{} CONNECTED", "{} BAĞLI"),
        "count_set" => ("{} SET", "{} AYARLI"),
        "n_days" => ("{} DAYS", "{} GÜN"),
        "n_files" => ("{} FILES", "{} DOSYA"),
        "n_items" => ("{} ITEMS", "{} ÖĞE"),
        // Sections
        "sec_network" => ("Network", "Ağ"),
        "sec_bluetooth" => ("Bluetooth", "Bluetooth"),
        "sec_display" => ("Display", "Ekran"),
        "sec_sound" => ("Sound", "Ses"),
        "sec_uisounds" => ("Interface sounds", "Arayüz sesleri"),
        "sec_appearance" => ("Appearance", "Görünüm"),
        "sec_input" => ("Keyboard and mouse", "Klavye ve fare"),
        "sec_power" => ("Power and lock", "Güç ve kilit"),
        "sec_notifications" => ("Notifications", "Bildirimler"),
        "sec_datetime" => ("Date and time", "Tarih ve saat"),
        "sec_language" => ("Language", "Dil"),
        "sec_apps" => ("Default apps", "Varsayılan uygulamalar"),
        "sec_workspaces" => ("Workspaces", "Çalışma alanları"),
        "sec_agent" => ("Agent", "Ajan"),
        "sec_permissions" => ("Agent permissions", "Ajan izinleri"),
        "sec_user" => ("User", "Kullanıcı"),
        "sec_data" => ("Data", "Veri"),
        "sec_updates" => ("Updates", "Güncellemeler"),
        "sec_about" => ("About", "Hakkında"),
        // Groups
        "grp_effects" => ("MOTION AND EFFECTS", "HAREKET VE EFEKTLER"),
        "grp_text" => ("TEXT AND POINTER", "YAZI VE İMLEÇ"),
        "grp_windows" => ("WINDOWS", "PENCERELER"),
        "grp_idle" => ("WHEN IDLE", "BOŞTAYKEN"),
        "grp_keyboard" => ("KEYBOARD", "KLAVYE"),
        "grp_pointer" => ("MOUSE", "FARE"),
        "grp_touchpad" => ("TOUCHPAD", "DOKUNMATİK YÜZEY"),
        "grp_night" => ("NIGHT LIGHT", "GECE IŞIĞI"),
        "grp_firewall" => ("FIREWALL", "GÜVENLİK DUVARI"),
        // Setting labels and hints
        "l_wifi" => ("Wi-Fi", "Wi-Fi"),
        "h_wifi" => ("Turns the wireless radio on or off.", "Kablosuz radyoyu açar ya da kapatır."),
        "l_wifi_networks" => ("Wi-Fi networks", "Wi-Fi ağları"),
        "l_saved_networks" => ("Saved networks", "Kayıtlı ağlar"),
        "l_bt_power" => ("Bluetooth", "Bluetooth"),
        "l_bt_visible" => ("Visible to other devices", "Diğer aygıtlara görünür"),
        "h_bt_visible" => ("Lets new devices find this computer to pair.", "Yeni aygıtların eşleşmek için bu bilgisayarı bulmasını sağlar."),
        "l_bt_devices" => ("Bluetooth devices", "Bluetooth aygıtları"),
        "l_display_mode" => ("Resolution and refresh rate", "Çözünürlük ve yenileme hızı"),
        "l_display_scale" => ("Display scale", "Ekran ölçeği"),
        "l_volume" => ("Volume", "Ses düzeyi"),
        "l_mute" => ("Mute", "Sessiz"),
        "l_mic" => ("Microphone level", "Mikrofon düzeyi"),
        "l_mic_mute" => ("Mute the microphone", "Mikrofonu sustur"),
        "l_sound_devices" => ("Sound devices", "Ses aygıtları"),
        "l_sound_apps" => ("Apps playing or recording", "Çalan ya da kaydeden uygulamalar"),
        "l_ui_sounds" => ("Interface sounds", "Arayüz sesleri"),
        "h_ui_sounds" => ("Quiet plays few and soft cues; Full plays them all.", "Hafif az ve yumuşak ses çalar; Tam hepsini çalar."),
        "l_ui_sound_level" => ("Interface sound level", "Arayüz ses düzeyi"),
        "l_key_clicks" => ("Key clicks", "Tuş tıklamaları"),
        "h_key_clicks" => ("A soft click for each key typed in OS windows.", "OS pencerelerinde basılan her tuş için yumuşak bir tık."),
        "l_sound_preview" => ("Preview", "Dinle"),
        "l_look" => ("Visual effects", "Görsel efektler"),
        "h_look" => ("Lean drops blur and glow for slower machines; Auto picks by hardware.", "Sade, yavaş makineler için bulanıklık ve parıltıyı kapatır; Otomatik donanıma göre seçer."),
        "l_reduce_motion" => ("Reduce motion", "Hareketi azalt"),
        "h_reduce_motion" => ("Panels appear at once instead of moving.", "Paneller hareket etmeden hemen belirir."),
        "l_font_size" => ("Text size", "Yazı boyutu"),
        "h_font_size" => ("Interface and app text.", "Arayüz ve uygulama yazıları."),
        "l_font_mono_size" => ("Monospace text size", "Eş aralıklı yazı boyutu"),
        "l_cursor_size" => ("Pointer size", "İmleç boyutu"),
        "l_gaps_in" => ("Gap between windows", "Pencereler arası boşluk"),
        "l_gaps_out" => ("Gap at the screen edges", "Ekran kenarı boşluğu"),
        "l_radius" => ("Corner rounding", "Köşe yuvarlaklığı"),
        "l_border" => ("Window border", "Pencere kenarlığı"),
        "l_theme_reset" => ("Reset appearance", "Görünümü sıfırla"),
        "h_theme_reset" => ("Returns sizes and shapes to the defaults.", "Boyutları ve biçimleri varsayılana döndürür."),
        "l_kb_layouts" => ("Keyboard layouts", "Klavye düzenleri"),
        "l_kb_switch" => ("Switch layouts with", "Düzen değiştirme tuşu"),
        "h_kb_switch" => ("Used when more than one layout is set.", "Birden çok düzen varken kullanılır."),
        "l_repeat_rate" => ("Key repeat rate", "Tuş tekrar hızı"),
        "l_repeat_delay" => ("Delay before repeat", "Tekrar gecikmesi"),
        "l_sensitivity" => ("Pointer speed", "İmleç hızı"),
        "l_natural_scroll" => ("Natural scrolling (mouse)", "Doğal kaydırma (fare)"),
        "h_natural_scroll" => ("Content follows your fingers.", "İçerik parmaklarını izler."),
        "l_tp_natural_scroll" => ("Natural scrolling (touchpad)", "Doğal kaydırma (dokunmatik yüzey)"),
        "l_tap_to_click" => ("Tap to click", "Dokunarak tıkla"),
        "l_dwt" => ("Ignore the touchpad while typing", "Yazarken dokunmatik yüzeyi yoksay"),
        "l_battery" => ("Battery", "Pil"),
        "l_power_profile" => ("Power mode", "Güç kipi"),
        "h_power_profile" => ("Performance uses more energy; Power saver lasts longer.", "Performans daha çok enerji harcar; Güç tasarrufu daha uzun dayanır."),
        "l_idle_lock" => ("Lock after", "Kilitleme süresi"),
        "l_idle_dim" => ("Dim the screen after", "Ekranı karartma süresi"),
        "l_idle_screen_off" => ("Turn the screen off after", "Ekranı kapatma süresi"),
        "l_idle_suspend" => ("Sleep on battery after", "Pildeyken uyku süresi"),
        "h_idle_suspend" => ("Only on battery; plugged in, the computer stays awake. Closing the lid on battery sleeps too.", "Yalnızca pildeyken; prize takılıyken bilgisayar uyanık kalır. Pildeyken kapağı kapatmak da uyutur."),
        "l_night_light" => ("Night light", "Gece ışığı"),
        "h_night_light" => ("Warmer colours in the evening, on a schedule.", "Akşamları zamanlamayla daha sıcak renkler."),
        "l_night_temp" => ("Warmth", "Sıcaklık"),
        "l_night_start" => ("From", "Başlangıç"),
        "l_night_end" => ("Until", "Bitiş"),
        "sunset" => ("SUNSET", "GÜN BATIMI"),
        "sunrise" => ("SUNRISE", "GÜN DOĞUMU"),
        "l_ssh_access" => ("Remote login (SSH)", "Uzaktan giriş (SSH)"),
        "h_ssh_access" => ("Lets other computers sign in with a key. Every other incoming connection stays blocked.", "Diğer bilgisayarların anahtarla girmesine izin verir. Gelen diğer tüm bağlantılar engelli kalır."),
        "firewall_missing" => ("THE FIREWALL IS NOT SET UP", "GÜVENLİK DUVARI KURULU DEĞİL"),
        "firewall_off" => ("THE FIREWALL IS OFF", "GÜVENLİK DUVARI KAPALI"),
        "l_snapshots" => ("System snapshots", "Sistem anlık görüntüleri"),
        "snap_note" => ("Taken before and after every package change; the newest ten are kept. Browse one to copy a file back. Your home folder is not included. Rolling the whole system back is advanced: the agent can walk you through it.", "Her paket değişikliğinden önce ve sonra alınır; en yeni on tanesi saklanır. Bir dosyayı geri kopyalamak için birine göz at. Ev klasörün dahil değildir. Tüm sistemi geri almak ileri düzeydir: ajan sana adım adım yardım edebilir."),
        "snap_rollback" => ("ROLL BACK WITH THE AGENT", "AJANLA GERİ AL"),
        "snap_none" => ("NO SNAPSHOTS YET: THE NEXT PACKAGE CHANGE TAKES ONE", "HENÜZ ANLIK GÖRÜNTÜ YOK: SONRAKİ PAKET DEĞİŞİKLİĞİ ALACAK"),
        "snap_pre" => ("BEFORE", "ÖNCE"),
        "snap_post" => ("AFTER", "SONRA"),
        "browse" => ("BROWSE", "GÖZ AT"),
        "l_lock_now" => ("Lock now", "Şimdi kilitle"),
        "l_dnd" => ("Do not disturb", "Rahatsız etme"),
        "h_dnd" => ("Notifications are kept quietly and not shown.", "Bildirimler sessizce tutulur, gösterilmez."),
        "l_notif_dismiss" => ("Close all notifications", "Tüm bildirimleri kapat"),
        "l_timezone" => ("Time zone", "Saat dilimi"),
        "l_ntp" => ("Set the time automatically", "Saati otomatik ayarla"),
        "h_ntp" => ("Syncs the clock over the network (NTP).", "Saati ağ üzerinden eşitler (NTP)."),
        "l_lang" => ("Language", "Dil"),
        "h_lang" => ("This window switches at once; the desktop after a shell restart.", "Bu pencere hemen değişir; masaüstü kabuk yeniden başlayınca."),
        "l_restart_shell" => ("Restart the shell", "Kabuğu yeniden başlat"),
        "h_restart_shell" => ("Closes open panels and the agent session.", "Açık panelleri ve ajan oturumunu kapatır."),
        "l_app_browser" => ("Web browser", "Web tarayıcı"),
        "l_app_image" => ("Images", "Görseller"),
        "l_app_video" => ("Videos", "Videolar"),
        "l_app_audio" => ("Music and audio", "Müzik ve ses"),
        "l_app_pdf" => ("PDF documents", "PDF belgeleri"),
        "l_app_text" => ("Text files", "Metin dosyaları"),
        "l_app_folder" => ("Folders", "Klasörler"),
        "l_ws_list" => ("Workspaces", "Çalışma alanları"),
        "l_ws_prompts" => ("Compose prompts per day", "Günlük düzenleme istemi"),
        "l_harness" => ("Agent harness", "Ajan harness"),
        "l_agent_cmd" => ("ACP command", "ACP komutu"),
        "l_heartbeat" => ("Heartbeat", "Kalp atışı"),
        "h_heartbeat" => ("How often the agent reviews the desktop.", "Ajanın masaüstünü ne sıklıkla gözden geçirdiği."),
        "l_model_prefs" => ("Model and thinking", "Model ve düşünme"),
        "l_api_keys" => ("API keys", "API anahtarları"),
        "l_restart_agent" => ("Restart the agent", "Ajanı yeniden başlat"),
        "l_approvals" => ("Permission requests", "İzin istekleri"),
        "l_forget_approvals" => ("Forget this session's approvals", "Bu oturumun onaylarını unut"),
        "l_grants" => ("Standing grants", "Kalıcı izinler"),
        "l_user_name" => ("Signed in as", "Oturum açan"),
        "l_password" => ("Password", "Şifre"),
        "h_password" => ("Unlocks the lock screen; a short PIN is fine. Set in a terminal, so it never passes through Settings.", "Ekran kilidini açar; kısa bir PIN de olur. Terminalde belirlenir, Ayarlar'dan hiç geçmez."),
        "set_password" => ("SET", "BELİRLE"),
        "no_password" => ("NOT SET: THE LOCK OPENS WITH ENTER", "YOK: KİLİT ENTER İLE AÇILIR"),
        "l_attic_days" => ("Keep discarded items", "Atılanları sakla"),
        "h_attic_days" => ("Older entries in ~/attic are removed.", "~/attic içindeki daha eski girdiler silinir."),
        "l_desktop_cleanup" => ("Desktop cleanup", "Masaüstü temizliği"),
        "h_desktop_cleanup" => (
            "Tiles nobody uses or updates for this long fade into the attic, with an Undo. Pinned tiles stay.",
            "Bu kadar süre kullanılmayan ya da güncellenmeyen karolar Geri al ile çatıya geçer. Sabitlenen karolar kalır.",
        ),
        "l_cleanup_days" => ("Clean up after", "Şu kadar sonra temizle"),
        "cleanup_off" => ("OFF", "KAPALI"),
        "cleanup_daily" => ("DAILY", "GÜNLÜK"),
        "cleanup_weekly" => ("WEEKLY", "HAFTALIK"),
        "cleanup_custom" => ("CUSTOM", "ÖZEL"),
        "l_open_attic" => ("Attic", "Çatı"),
        "l_artifacts" => ("Artifacts", "Eserler"),
        "l_clip_history" => ("Clipboard history", "Pano geçmişi"),
        "h_clip_history" => (
            "Keeps the last 200 copied texts and images for Super+Ctrl+V. Passwords from password managers are never kept.",
            "Kopyalanan son 200 metni ve resmi Super+Ctrl+V için saklar. Parola yöneticilerinden gelen parolalar hiç saklanmaz.",
        ),
        "l_clip_clear" => ("Clear clipboard history", "Pano geçmişini sil"),
        "clip_cleared" => ("Cleared", "Silindi"),
        "l_updates_check" => ("Pending updates", "Bekleyen güncellemeler"),
        "h_updates_check" => ("Checks without touching the system (checkupdates).", "Sisteme dokunmadan denetler (checkupdates)."),
        "l_updates_run" => ("Update the system", "Sistemi güncelle"),
        "h_updates_run" => ("Opens a terminal running sudo pacman -Syu.", "sudo pacman -Syu çalıştıran bir terminal açar."),
        "l_hostname" => ("Computer name", "Bilgisayar adı"),
        "l_kernel" => ("Kernel", "Çekirdek"),
        "l_cpu" => ("Processor", "İşlemci"),
        "l_memory" => ("Memory", "Bellek"),
        "l_gpu" => ("Graphics", "Grafik"),
        "l_uptime" => ("Up for", "Açık kalma süresi"),
        // Values
        "look_auto" => ("AUTO", "OTOMATİK"),
        "look_full" => ("FULL", "TAM"),
        "look_lean" => ("LEAN", "SADE"),
        "theme_reset_done" => ("APPEARANCE BACK TO DEFAULTS", "GÖRÜNÜM VARSAYILANA DÖNDÜ"),
        "sounds_quiet" => ("QUIET", "HAFİF"),
        "sounds_full" => ("FULL", "TAM"),
        "sounds_off" => ("OFF", "KAPALI"),
        "sounds_are_off" => ("INTERFACE SOUNDS ARE OFF", "ARAYÜZ SESLERİ KAPALI"),
        "preview" => ("PLAY", "ÇAL"),
        "layout_search" => ("SEARCH LAYOUTS", "DÜZEN ARA"),
        "zone_search" => ("SEARCH TIME ZONES", "SAAT DİLİMİ ARA"),
        "add_layout" => ("ADD LAYOUT", "DÜZEN EKLE"),
        "picker_hint" => ("↑↓ MOVE, ENTER PICKS, ESC CLOSES", "↑↓ GEZ, ENTER SEÇER, ESC KAPATIR"),
        "make_default" => ("MAKE DEFAULT", "VARSAYILAN YAP"),
        "remove" => ("REMOVE", "KALDIR"),
        "per_sec" => ("{} / S", "{} / SN"),
        "switch_none" => ("NONE", "YOK"),
        "switch_alt_shift" => ("ALT+SHIFT", "ALT+SHIFT"),
        "switch_super_space" => ("SUPER+SPACE", "SUPER+BOŞLUK"),
        "switch_ctrl_shift" => ("CTRL+SHIFT", "CTRL+SHIFT"),
        "switch_caps" => ("CAPS LOCK", "CAPS LOCK"),
        "profile_performance" => ("PERFORMANCE", "PERFORMANS"),
        "profile_balanced" => ("BALANCED", "DENGELİ"),
        "profile_saver" => ("POWER SAVER", "GÜÇ TASARRUFU"),
        "ppd_missing" => ("POWER-PROFILES-DAEMON IS NOT INSTALLED", "POWER-PROFILES-DAEMON KURULU DEĞİL"),
        "charging" => ("CHARGING", "ŞARJ OLUYOR"),
        "plugged_in" => ("PLUGGED IN", "FİŞE TAKILI"),
        "on_battery" => ("ON BATTERY", "PİLDE"),
        "lock" => ("LOCK", "KİLİTLE"),
        "mako_missing" => ("MAKO IS NOT INSTALLED", "MAKO KURULU DEĞİL"),
        "mako_not_running" => ("THE NOTIFICATION DAEMON IS NOT RUNNING", "BİLDİRİM SERVİSİ ÇALIŞMIYOR"),
        "dismiss_all" => ("CLOSE ALL", "HEPSİNİ KAPAT"),
        "dismissed" => ("CLOSED", "KAPATILDI"),
        "in_history" => ("{} IN HISTORY", "GEÇMİŞTE {}"),
        "ntp_unavailable" => ("TIMEDATECTL CANNOT SYNC THE TIME HERE", "TIMEDATECTL BURADA SAATİ EŞİTLEYEMİYOR"),
        "no_apps" => ("NO APP FOR THIS", "BUNUN İÇİN UYGULAMA YOK"),
        "keep" => ("KEEP", "KORU"),
        "revert" => ("GO BACK", "GERİ DÖN"),
        "keep_question" => ("Keep this display mode? It goes back by itself in {} s.", "Bu ekran kipi kalsın mı? {} sn içinde kendiliğinden geri döner."),
        "use_default" => ("USE DEFAULT", "VARSAYILANI KULLAN"),
        "reconnect" => ("RECONNECT", "YENİDEN BAĞLAN"),
        "grants_note" => ("Permissions the agent keeps between sessions. Revoking one makes it ask again.", "Ajanın oturumlar arasında koruduğu izinler. Birini iptal etmek yeniden sormasını sağlar."),
        "no_grants" => ("NO STANDING GRANTS", "KALICI İZİN YOK"),
        "revoke" => ("REVOKE", "İPTAL ET"),
        "revoked" => ("REVOKED: {}", "İPTAL EDİLDİ: {}"),
        "administrator" => ("ADMINISTRATOR", "YÖNETİCİ"),
        "standard_user" => ("STANDARD USER", "STANDART KULLANICI"),
        "check" => ("CHECK", "DENETLE"),
        "update" => ("UPDATE", "GÜNCELLE"),
        "up_to_date" => ("UP TO DATE", "GÜNCEL"),
        "n_pending" => ("{} PENDING", "{} BEKLEYEN"),
        _ => return None,
    })
}

/// Both translations of `key` (search matches either language); unknown keys give the key twice.
pub fn both(key: &'static str) -> (&'static str, &'static str) {
    pair(key).unwrap_or((key, key))
}

/// The table has `key`.
#[cfg(test)]
pub fn has(key: &str) -> bool {
    pair(key).is_some()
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

/// `t` with a single `{}` placeholder.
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
