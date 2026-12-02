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
        "sec_agent" => ("AGENT", "AJAN"),
        "sec_data" => ("DATA", "VERİ"),
        "sec_about" => ("ABOUT", "HAKKINDA"),
        "title_language" => ("Language", "Dil"),
        "title_display" => ("Display", "Ekran"),
        "title_sound" => ("Sound", "Ses"),
        "title_network" => ("Network", "Ağ"),
        "title_agent" => ("Agent", "Ajan"),
        "title_data" => ("Data", "Veri"),
        "title_about" => ("About", "Hakkında"),
        "nav_hint" => ("↑↓ SECTION", "↑↓ BÖLÜM"),
        "loading" => ("LOADING…", "YÜKLENİYOR…"),
        "refresh" => ("REFRESH", "YENİLE"),
        "not_available" => ("NOT AVAILABLE", "KULLANILAMIYOR"),
        "saved" => ("SAVED", "KAYDEDİLDİ"),
        "save" => ("SAVE", "KAYDET"),
        "apply" => ("APPLY", "UYGULA"),
        "cancel" => ("CANCEL", "VAZGEÇ"),
        "error" => ("ERROR", "HATA"),
        "missing_cmd" => ("{} IS NOT INSTALLED", "{} KURULU DEĞİL"),
        // Language
        "ui_language" => ("INTERFACE LANGUAGE", "ARAYÜZ DİLİ"),
        "lang_note" => (
            "This window switches right away. The desktop and the agent pick up the new language after the shell restarts.",
            "Bu pencere hemen değişir. Masaüstü ve ajan yeni dili kabuk yeniden başlayınca kullanır.",
        ),
        "restart_shell" => ("RESTART SHELL", "KABUĞU YENİDEN BAŞLAT"),
        "restart_confirm" => ("PRESS AGAIN TO RESTART", "YENİDEN BAŞLATMAK İÇİN TEKRAR BAS"),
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
        "output_volume" => ("OUTPUT VOLUME", "ÇIKIŞ SESİ"),
        "mute" => ("MUTE", "SESSİZ"),
        "unmute" => ("UNMUTE", "SESİ AÇ"),
        "muted" => ("MUTED", "SESSİZDE"),
        "sound_missing" => (
            "No audio server answered (wpctl / pactl). Install pipewire + wireplumber.",
            "Ses sunucusu yanıt vermedi (wpctl / pactl). pipewire + wireplumber kurulmalı.",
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
        "nmcli_missing" => ("NetworkManager (nmcli) is not installed.", "NetworkManager (nmcli) kurulu değil."),
        // Agent
        "harness" => ("HARNESS COMMAND", "HARNESS KOMUTU"),
        "harness_hint" => ("CLICK TO EDIT · ENTER SAVES", "DÜZENLEMEK İÇİN TIKLA · ENTER KAYDEDER"),
        "default" => ("DEFAULT", "VARSAYILAN"),
        "heartbeat" => ("HEARTBEAT", "KALP ATIŞI"),
        "heartbeat_hint" => ("HOW OFTEN THE AGENT REVIEWS THE DESKTOP", "AJANIN MASAÜSTÜNÜ NE SIKLIKLA GÖZDEN GEÇİRDİĞİ"),
        "min" => ("MIN", "DK"),
        "agent_note" => (
            "Model, thinking and mode live on the orb: right-click it and choose Settings. Changes here apply after the shell restarts.",
            "Model, düşünme ve mod seçenekleri orb'da: sağ tıklayıp Ayarlar'ı seç. Buradaki değişiklikler kabuk yeniden başlayınca geçerli olur.",
        ),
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
