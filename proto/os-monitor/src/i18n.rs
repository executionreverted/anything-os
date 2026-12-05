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
        "title" => ("System", "Sistem"),
        "cpu" => ("CPU", "İŞLEMCİ"),
        "memory" => ("MEMORY", "BELLEK"),
        "swap" => ("SWAP", "TAKAS"),
        "disk" => ("DISK", "DİSK"),
        "network" => ("NETWORK", "AĞ"),
        "temps" => ("TEMPERATURE", "SICAKLIK"),
        "gpu" => ("GPU", "GPU"),
        "battery" => ("BATTERY", "PİL"),
        "read" => ("READ", "OKUMA"),
        "write" => ("WRITE", "YAZMA"),
        "down" => ("DOWN", "İNEN"),
        "up" => ("UP", "GİDEN"),
        "load" => ("LOAD", "YÜK"),
        "vram" => ("VRAM", "VRAM"),
        "charging" => ("CHARGING", "ŞARJ OLUYOR"),
        "on_battery" => ("ON BATTERY", "PİLDE"),
        "no_sensors" => ("No sensors", "Sensör yok"),
        "col_name" => ("NAME", "AD"),
        "col_user" => ("USER", "KULLANICI"),
        "col_pid" => ("PID", "PID"),
        "col_cpu" => ("CPU", "CPU"),
        "col_mem" => ("MEM", "BELLEK"),
        "ph_filter" => ("Filter processes", "İşlemleri süz"),
        "pause" => ("PAUSE", "DURAKLAT"),
        "resume" => ("RESUME", "SÜRDÜR"),
        "ask" => ("ASK THE AGENT ABOUT THIS", "BUNU AJANA SOR"),
        "end" => ("END PROCESS", "İŞLEMİ SONLANDIR"),
        "end_short" => ("END", "SONLANDIR"),
        "force_short" => ("FORCE", "ZORLA"),
        "cancel" => ("CANCEL", "VAZGEÇ"),
        "ask_end" => ("End", "Sonlandırılsın mı:"),
        "ask_force" => ("Still running. Force quit", "Hâlâ çalışıyor. Zorla kapatılsın mı:"),
        "protected" => ("This process can't be ended here", "Bu işlem buradan sonlandırılamaz"),
        "kernel" => ("A kernel thread can't be ended", "Çekirdek iş parçacığı sonlandırılamaz"),
        "ended" => ("Ended", "Sonlandırıldı"),
        "sent_agent" => ("Sent to the agent", "Ajana gönderildi"),
        "no_match" => ("No process matches", "Eşleşen işlem yok"),
        _ => (key, key),
    };
    match lang() {
        Lang::En => en,
        Lang::Tr => tr,
    }
}
