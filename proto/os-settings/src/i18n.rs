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
        // Frame
        "settings" => ("SETTINGS", "AYARLAR"),
        "sec_language" => ("LANGUAGE", "DİL"),
        "sec_display" => ("DISPLAY", "EKRAN"),
        "sec_sound" => ("SOUND", "SES"),
        "sec_network" => ("NETWORK", "AĞ"),
        "sec_bluetooth" => ("BLUETOOTH", "BLUETOOTH"),
        "sec_agent" => ("AGENT", "AJAN"),
        "sec_data" => ("DATA", "VERİ"),
        "sec_about" => ("ABOUT", "HAKKINDA"),
        "title_language" => ("Language", "Dil"),
        "title_display" => ("Display", "Ekran"),
        "title_sound" => ("Sound", "Ses"),
        "title_network" => ("Network", "Ağ"),
        "title_bluetooth" => ("Bluetooth", "Bluetooth"),
        "title_agent" => ("Agent", "Ajan"),
        "title_data" => ("Data", "Veri"),
        "title_about" => ("About", "Hakkında"),
        "nav_hint" => ("↑↓ 1–8 SECTION", "↑↓ 1–8 BÖLÜM"),
        "loading" => ("LOADING…", "YÜKLENİYOR…"),
        "refresh" => ("REFRESH", "YENİLE"),
        "not_available" => ("NOT AVAILABLE", "KULLANILAMIYOR"),
        "saved" => ("SAVED", "KAYDEDİLDİ"),
        "save" => ("SAVE", "KAYDET"),
        "apply" => ("APPLY", "UYGULA"),
        "cancel" => ("CANCEL", "VAZGEÇ"),
        "error" => ("ERROR", "HATA"),
        "missing_cmd" => ("{} IS NOT INSTALLED", "{} KURULU DEĞİL"),
        "timed_out" => ("{} DID NOT ANSWER IN TIME", "{} ZAMANINDA YANIT VERMEDİ"),
        "press_again" => ("PRESS AGAIN", "TEKRAR BAS"),
        "present" => ("PRESENT", "VAR"),
        "absent" => ("MISSING", "YOK"),
        "forget" => ("FORGET", "UNUT"),
        "forgotten" => ("FORGOTTEN · {}", "UNUTULDU · {}"),
        "disconnect" => ("DISCONNECT", "BAĞLANTIYI KES"),
        "disconnected_from" => ("DISCONNECTED · {}", "BAĞLANTI KESİLDİ · {}"),
        "name" => ("NAME", "AD"),
        // Language
        "ui_language" => ("INTERFACE LANGUAGE", "ARAYÜZ DİLİ"),
        "lang_note" => (
            "This window switches right away. The desktop and the agent pick up the new language after the shell restarts.",
            "Bu pencere hemen değişir. Masaüstü ve ajan yeni dili kabuk yeniden başlayınca kullanır.",
        ),
        "restart_shell" => ("RESTART SHELL", "KABUĞU YENİDEN BAŞLAT"),
        "restart_done" => ("SHELL RESTARTING", "KABUK YENİDEN BAŞLIYOR"),
        "restart_none" => ("THE SHELL IS NOT RUNNING", "KABUK ÇALIŞMIYOR"),
        "lang_saved" => ("LANGUAGE SAVED · {}", "DİL KAYDEDİLDİ · {}"),
        "env_override" => ("OS_LANG IS SET IN THE ENVIRONMENT AND OVERRIDES THIS", "ORTAMDA OS_LANG AYARLI VE BUNU GEÇERSİZ KILIYOR"),
        // Display
        "monitor" => ("MONITOR", "MONİTÖR"),
        "current" => ("CURRENT", "ŞU AN"),
        "resolution" => ("RESOLUTION", "ÇÖZÜNÜRLÜK"),
        "refresh_rate" => ("REFRESH RATE", "YENİLEME HIZI"),
        "scale" => ("SCALE", "ÖLÇEK"),
        "no_monitors" => ("NO MONITORS REPORTED", "MONİTÖR BULUNAMADI"),
        "display_applied" => ("APPLIED AND SAVED · {}", "UYGULANDI VE KAYDEDİLDİ · {}"),
        "display_note" => (
            "Saved to ~/.config/os/monitors.conf and display.lua; Hyprland loads it at start.",
            "~/.config/os/monitors.conf ve display.lua dosyasına kaydedilir; Hyprland açılışta yükler.",
        ),
        // Sound
        "audio_server" => ("AUDIO SERVER", "SES SUNUCUSU"),
        "controls" => ("CONTROLS", "DENETİM"),
        "output" => ("OUTPUT", "ÇIKIŞ"),
        "input" => ("INPUT", "GİRİŞ"),
        "volume" => ("VOLUME · DEFAULT OUTPUT", "SES DÜZEYİ · VARSAYILAN ÇIKIŞ"),
        "input_level" => ("INPUT LEVEL · DEFAULT MICROPHONE", "GİRİŞ DÜZEYİ · VARSAYILAN MİKROFON"),
        "no_outputs" => ("NO OUTPUT DEVICES", "ÇIKIŞ AYGITI YOK"),
        "no_inputs" => ("NO INPUT DEVICES", "GİRİŞ AYGITI YOK"),
        "devices_pick" => ("DEVICES · CLICK A NAME TO MAKE IT THE DEFAULT", "AYGITLAR · VARSAYILAN YAPMAK İÇİN ADA TIKLA"),
        "applications" => ("APPLICATIONS", "UYGULAMALAR"),
        "nothing_playing" => ("NOTHING IS PLAYING OR RECORDING", "ÇALAN YA DA KAYDEDEN YOK"),
        "rec" => ("REC", "KAYIT"),
        "mute" => ("MUTE", "SESSİZ"),
        "unmute" => ("UNMUTE", "SESİ AÇ"),
        "muted" => ("MUTED", "SESSİZDE"),
        "sound_live" => ("LIVE · DEVICES AND APPS APPEAR BY THEMSELVES", "CANLI · AYGITLAR VE UYGULAMALAR KENDİLİĞİNDEN GÖRÜNÜR"),
        "sound_missing" => (
            "No audio server answered. The OS uses PipeWire: install pipewire, wireplumber and pipewire-pulse, then start them (systemctl --user start pipewire wireplumber pipewire-pulse).",
            "Ses sunucusu yanıt vermedi. Sistem PipeWire kullanır: pipewire, wireplumber ve pipewire-pulse kurulup başlatılmalı (systemctl --user start pipewire wireplumber pipewire-pulse).",
        ),
        // Network
        "connection" => ("CONNECTION", "BAĞLANTI"),
        "wifi" => ("WI-FI", "WI-FI"),
        "no_connection" => ("NOT CONNECTED", "BAĞLI DEĞİL"),
        "no_wifi" => ("NO WI-FI NETWORKS FOUND", "WI-FI AĞI BULUNAMADI"),
        "no_wifi_device" => ("NO WI-FI DEVICE", "WI-FI AYGITI YOK"),
        "rescan" => ("RESCAN", "YENİDEN TARA"),
        "connect" => ("CONNECT", "BAĞLAN"),
        "connecting" => ("CONNECTING…", "BAĞLANIYOR…"),
        "connected_to" => ("CONNECTED · {}", "BAĞLANDI · {}"),
        "password" => ("PASSWORD", "ŞİFRE"),
        "password_hint" => ("CLICK AND TYPE · ENTER CONNECTS · ESC CANCELS", "TIKLA VE YAZ · ENTER BAĞLANIR · ESC VAZGEÇER"),
        "open_network" => ("OPEN NETWORK", "AÇIK AĞ"),
        "nmcli_missing" => ("NetworkManager (nmcli) is not installed or not running.", "NetworkManager (nmcli) kurulu değil ya da çalışmıyor."),
        "gateway" => ("GATEWAY", "AĞ GEÇİDİ"),
        "radio_on" => ("WI-FI ON", "WI-FI AÇIK"),
        "radio_off" => ("WI-FI OFF", "WI-FI KAPALI"),
        "wifi_off" => ("WI-FI IS OFF", "WI-FI KAPALI"),
        "radio_hw_missing" => ("NO WI-FI HARDWARE, OR IT IS BLOCKED (RFKILL)", "WI-FI DONANIMI YOK YA DA ENGELLİ (RFKILL)"),
        "hidden_network" => ("HIDDEN NETWORK", "GİZLİ AĞ"),
        "network_name" => ("NETWORK NAME (SSID)", "AĞ ADI (SSID)"),
        "hidden_hint" => ("TAB SWITCHES FIELDS · LEAVE THE PASSWORD EMPTY FOR AN OPEN NETWORK", "TAB ALAN DEĞİŞTİRİR · AÇIK AĞ İÇİN ŞİFREYİ BOŞ BIRAK"),
        "saved_tag" => ("SAVED", "KAYITLI"),
        "signal" => ("SIGNAL", "SİNYAL"),
        "security" => ("SECURITY", "GÜVENLİK"),
        "channel" => ("CHANNEL · RATE", "KANAL · HIZ"),
        "saved_networks" => ("SAVED NETWORKS", "KAYITLI AĞLAR"),
        "no_saved" => ("NO SAVED WI-FI NETWORKS", "KAYITLI WI-FI AĞI YOK"),
        "autoconnect" => ("AUTO", "OTOMATİK"),
        "manual" => ("MANUAL", "ELLE"),
        "forget_hint" => ("FORGET DELETES THE PROFILE AND ITS STORED PASSWORD", "UNUT, PROFİLİ VE KAYITLI ŞİFRESİNİ SİLER"),
        // Bluetooth
        "adapter" => ("ADAPTER", "ADAPTÖR"),
        "address" => ("ADDRESS", "ADRES"),
        "visibility" => ("VISIBILITY", "GÖRÜNÜRLÜK"),
        "power_on" => ("BLUETOOTH ON", "BLUETOOTH AÇIK"),
        "power_off" => ("BLUETOOTH OFF", "BLUETOOTH KAPALI"),
        "discoverable" => ("DISCOVERABLE", "GÖRÜNÜR"),
        "visible_to_others" => ("VISIBLE TO OTHER DEVICES", "DİĞER AYGITLARA GÖRÜNÜR"),
        "hidden_from_others" => ("HIDDEN FROM OTHER DEVICES", "DİĞER AYGITLARDAN GİZLİ"),
        "scan" => ("SCAN", "TARA"),
        "scanning" => ("SCANNING…", "TARANIYOR…"),
        "scanning_for" => ("SEARCHING FOR {} SECONDS · NEW DEVICES APPEAR BELOW", "{} SANİYE ARANIYOR · YENİ AYGITLAR AŞAĞIDA GÖRÜNÜR"),
        "scan_done" => ("SCAN FINISHED", "TARAMA BİTTİ"),
        "paired_devices" => ("PAIRED DEVICES", "EŞLENMİŞ AYGITLAR"),
        "nearby_devices" => ("NEARBY DEVICES", "YAKINDAKİ AYGITLAR"),
        "no_paired" => ("NO PAIRED DEVICES", "EŞLENMİŞ AYGIT YOK"),
        "no_nearby" => ("NONE FOUND · PRESS SCAN", "BULUNAMADI · TARA TUŞUNA BAS"),
        "bt_off" => ("BLUETOOTH IS OFF", "BLUETOOTH KAPALI"),
        "pair" => ("PAIR", "EŞLE"),
        "paired_with" => ("PAIRED · {}", "EŞLENDİ · {}"),
        "working" => ("WORKING…", "ÇALIŞIYOR…"),
        "battery" => ("BATTERY {}", "PİL {}"),
        "pair_hint" => (
            "PUT THE DEVICE IN PAIRING MODE FIRST · DEVICES THAT ASK FOR A PIN ARE NOT SUPPORTED YET",
            "ÖNCE AYGITI EŞLEME KİPİNE AL · PIN İSTEYEN AYGITLAR HENÜZ DESTEKLENMİYOR",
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
        "bt_computer" => ("COMPUTER", "BİLGİSAYAR"),
        "bt_device" => ("DEVICE", "AYGIT"),
        // Agent
        "harness" => ("HARNESS", "HARNESS"),
        "found" => ("✓", "✓"),
        "use" => ("USE", "KULLAN"),
        "in_use" => ("IN USE", "KULLANIMDA"),
        "not_installed" => ("NOT INSTALLED", "KURULU DEĞİL"),
        "harness_note" => ("CLI = LOGIN AND MODELS · ACP = WHAT THE SHELL TALKS TO", "CLI = GİRİŞ VE MODELLER · ACP = KABUĞUN KONUŞTUĞU PROGRAM"),
        "acp_command" => ("ACP COMMAND", "ACP KOMUTU"),
        "harness_hint" => ("CLICK TO EDIT · ENTER SAVES", "DÜZENLEMEK İÇİN TIKLA · ENTER KAYDEDER"),
        "default" => ("DEFAULT", "VARSAYILAN"),
        "approvals" => ("APPROVALS", "ONAYLAR"),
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
        "approvals_hint" => (
            "APPLIES RIGHT AWAY · THE SHELL READS IT ON EVERY REQUEST, NO RESTART NEEDED",
            "HEMEN GEÇERLİ · KABUK HER İSTEKTE OKUR, YENİDEN BAŞLATMA GEREKMEZ",
        ),
        "forget_approvals" => ("FORGET SESSION APPROVALS", "OTURUM ONAYLARINI UNUT"),
        "approvals_forgotten" => ("SESSION APPROVALS FORGOTTEN", "OTURUM ONAYLARI UNUTULDU"),
        "heartbeat" => ("HEARTBEAT", "KALP ATIŞI"),
        "heartbeat_hint" => ("HOW OFTEN THE AGENT REVIEWS THE DESKTOP", "AJANIN MASAÜSTÜNÜ NE SIKLIKLA GÖZDEN GEÇİRDİĞİ"),
        "min" => ("MIN", "DK"),
        "model_options" => ("MODEL & THINKING", "MODEL VE DÜŞÜNME"),
        "no_prefs" => ("NOTHING SAVED · THE HARNESS DEFAULTS APPLY", "KAYIT YOK · HARNESS VARSAYILANLARI GEÇERLİ"),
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
        "key_hint" => ("PASTE OR TYPE THE KEY · ENTER SAVES · ESC CANCELS", "ANAHTARI YAPIŞTIR YA DA YAZ · ENTER KAYDEDER · ESC VAZGEÇER"),
        "key_saved" => ("SAVED · {}", "KAYDEDİLDİ · {}"),
        "key_cleared" => ("CLEARED · {}", "SİLİNDİ · {}"),
        "key_invalid" => ("THE KEY MUST BE ONE LINE", "ANAHTAR TEK SATIR OLMALI"),
        "secrets_open" => (
            "SECRETS.ENV IS READABLE BY OTHERS (MODE {}) · SAVING A KEY SETS 600",
            "SECRETS.ENV BAŞKALARINCA OKUNABİLİR (MOD {}) · ANAHTAR KAYDETMEK 600 YAPAR",
        ),
        "keys_note" => (
            "Values are never shown. Keys are loaded when you log in: log out and in again for the agent to see a change.",
            "Değerler hiç gösterilmez. Anahtarlar oturum açılırken yüklenir: ajanın değişikliği görmesi için çıkış yapıp yeniden gir.",
        ),
        "restart" => ("RESTART", "YENİDEN BAŞLAT"),
        "restart_agent" => ("RESTART AGENT", "AJANI YENİDEN BAŞLAT"),
        "agent_restarting" => ("AGENT RECONNECTING", "AJAN YENİDEN BAĞLANIYOR"),
        "shell_running" => ("SHELL RUNNING", "KABUK ÇALIŞIYOR"),
        "restart_note" => (
            "Restart agent reconnects it with the same command. A new harness, command or heartbeat needs a shell restart.",
            "Ajanı yeniden başlat, aynı komutla yeniden bağlar. Yeni harness, komut ya da kalp atışı için kabuk yeniden başlamalı.",
        ),
        "saved_restart" => ("SAVED · APPLIES AFTER A SHELL RESTART", "KAYDEDİLDİ · KABUK YENİDEN BAŞLAYINCA GEÇERLİ"),
        "env_agent_override" => ("OS_AGENT_CMD IS SET IN THE ENVIRONMENT", "ORTAMDA OS_AGENT_CMD AYARLI"),
        // Data
        "attic" => ("ATTIC", "ÇATI"),
        "attic_days" => ("KEEP DISCARDED ITEMS", "ATILANLARI SAKLA"),
        "days" => ("DAYS", "GÜN"),
        "attic_note" => ("Older entries are purged by the shell.", "Daha eski girdiler kabuk tarafından silinir."),
        "entries" => ("ENTRIES", "GİRDİ"),
        "size" => ("SIZE", "BOYUT"),
        "open_attic" => ("OPEN ATTIC", "ÇATIYI AÇ"),
        "artifacts" => ("ARTIFACTS", "ESERLER"),
        "files" => ("FILES", "DOSYA"),
        "folder_missing" => ("FOLDER DOES NOT EXIST YET", "KLASÖR HENÜZ YOK"),
        "env_attic_override" => ("OS_ATTIC_DAYS IS SET IN THE ENVIRONMENT", "ORTAMDA OS_ATTIC_DAYS AYARLI"),
        // About
        "system" => ("SYSTEM", "SİSTEM"),
        "hostname" => ("HOSTNAME", "MAKİNE ADI"),
        "kernel" => ("KERNEL", "ÇEKİRDEK"),
        "uptime" => ("UPTIME", "ÇALIŞMA SÜRESİ"),
        "cpu" => ("CPU", "İŞLEMCİ"),
        "memory" => ("MEMORY", "BELLEK"),
        "gpu" => ("GPU", "GPU"),
        "cores" => ("{} CORES", "{} ÇEKİRDEK"),
        "mem_fmt" => ("{} USED", "{} KULLANILIYOR"),
        "unknown" => ("UNKNOWN", "BİLİNMİYOR"),
        "software_render" => ("SOFTWARE RENDERING", "YAZILIMLA ÇİZİM"),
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
